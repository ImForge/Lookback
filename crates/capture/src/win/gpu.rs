use windows::{
    Graphics::DirectX::Direct3D11::IDirect3DDevice,
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
            Direct3D11::*,
            Dxgi::IDXGIDevice,
        },
        System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice,
    },
    core::Interface,
};

use crate::Result;

/// A connection to the graphics card.
///
/// Captured frames are textures that live in this device's memory. Cloning is
/// cheap: every clone refers to the same device.
#[derive(Clone)]
pub struct Gpu {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
}

impl Gpu {
    /// Opens the default graphics card, or Windows' software renderer (WARP)
    /// on machines that have none, such as virtual machines.
    pub fn new() -> Result<Self> {
        // BGRA support is needed for capture, video support for encoding.
        let capture = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
        let video = capture | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
        Ok(Self::open(D3D_DRIVER_TYPE_HARDWARE, video)
            .or_else(|_| Self::open(D3D_DRIVER_TYPE_WARP, video))
            .or_else(|_| Self::open(D3D_DRIVER_TYPE_WARP, capture))?)
    }

    fn open(
        driver: D3D_DRIVER_TYPE,
        flags: D3D11_CREATE_DEVICE_FLAG,
    ) -> windows::core::Result<Self> {
        let mut device = None;
        let mut context = None;
        // SAFETY: both output pointers are valid for the whole call.
        unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let device: ID3D11Device = device.expect("device is set when the call succeeds");
        let context: ID3D11DeviceContext = context.expect("context is set when the call succeeds");

        // Capture and encoding use the device from their own threads, so ask
        // D3D11 to lock.
        let threading: ID3D11Multithread = context.cast()?;
        // SAFETY: plain method call on a valid object.
        let _ = unsafe { threading.SetMultithreadProtected(true) };

        Ok(Self { device, context })
    }

    pub fn device(&self) -> &ID3D11Device {
        &self.device
    }

    pub fn context(&self) -> &ID3D11DeviceContext {
        &self.context
    }

    /// The same device, wrapped in the type the capture API expects.
    pub(super) fn winrt_device(&self) -> Result<IDirect3DDevice> {
        let dxgi: IDXGIDevice = self.device.cast()?;
        // SAFETY: `dxgi` is a valid device.
        Ok(unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }?.cast()?)
    }

    /// Copies a texture into normal memory and passes its bytes to `use_bytes`,
    /// together with the number of bytes from one row to the next.
    ///
    /// This is slow, because it waits for the GPU.
    pub(super) fn read_texture<T>(
        &self,
        texture: &ID3D11Texture2D,
        use_bytes: impl FnOnce(&[u8], usize) -> T,
    ) -> Result<T> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: `desc` is a valid output pointer.
        unsafe { texture.GetDesc(&mut desc) };
        let copy = |staging: &ID3D11Texture2D| {
            // SAFETY: both have the same size and format, which this needs.
            unsafe { self.context.CopyResource(staging, texture) };
        };
        self.read_copy(desc, copy, use_bytes)
    }

    /// Like [`read_texture`](Self::read_texture), but for only `rows` rows,
    /// spread evenly over the top left `width` x `height` pixels. Copying so
    /// little is quick enough to do while recording.
    pub(super) fn read_some_rows<T>(
        &self,
        texture: &ID3D11Texture2D,
        (width, height): (u32, u32),
        rows: u32,
        use_bytes: impl FnOnce(&[u8], usize) -> T,
    ) -> Result<T> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: `desc` is a valid output pointer.
        unsafe { texture.GetDesc(&mut desc) };
        let (width, height) = (width.min(desc.Width), height.min(desc.Height));
        desc.Width = width;
        desc.Height = rows;
        let copy = |staging: &ID3D11Texture2D| {
            for row in 0..rows {
                let from = height * (2 * row + 1) / (2 * rows);
                let area = D3D11_BOX {
                    left: 0,
                    top: from,
                    front: 0,
                    right: width,
                    bottom: from + 1,
                    back: 1,
                };
                // SAFETY: the area is inside `texture`, and `staging` has the
                // same format and room for a row of this width at `row`.
                unsafe {
                    self.context.CopySubresourceRegion(
                        staging,
                        0,
                        0,
                        row,
                        0,
                        texture,
                        0,
                        Some(&area),
                    );
                }
            }
        };
        self.read_copy(desc, copy, use_bytes)
    }

    /// Lets `copy` fill a texture like `desc` that the CPU can read, and passes
    /// its bytes to `use_bytes`.
    fn read_copy<T>(
        &self,
        mut desc: D3D11_TEXTURE2D_DESC,
        copy: impl FnOnce(&ID3D11Texture2D),
        use_bytes: impl FnOnce(&[u8], usize) -> T,
    ) -> Result<T> {
        // The CPU cannot read a normal texture. A "staging" texture is a copy
        // that it can read.
        desc.Usage = D3D11_USAGE_STAGING;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        desc.BindFlags = 0;
        desc.MiscFlags = 0;

        let mut staging = None;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: all pointers are to live values. Map waits until the copy has
        // finished.
        let staging = unsafe {
            self.device
                .CreateTexture2D(&desc, None, Some(&mut staging))?;
            let staging: ID3D11Texture2D = staging.expect("set when the call succeeds");
            copy(&staging);
            self.context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            staging
        };

        let row_pitch = mapped.RowPitch as usize;
        // SAFETY: a mapped texture is `RowPitch * Height` readable bytes, and
        // it stays mapped until Unmap below.
        let pixels = unsafe {
            std::slice::from_raw_parts(mapped.pData.cast::<u8>(), row_pitch * desc.Height as usize)
        };
        let result = use_bytes(pixels, row_pitch);
        // SAFETY: mapped above, and `pixels` is not used after this.
        unsafe { self.context.Unmap(&staging, 0) };
        Ok(result)
    }
}
