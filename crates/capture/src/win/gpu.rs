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

use crate::{Image, Result};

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

    /// Copies the top left `width` x `height` pixels of a texture into normal
    /// memory.
    ///
    /// This is slow because it waits for the GPU. It is meant for screenshots,
    /// not for recording.
    pub(super) fn read_texture(
        &self,
        texture: &ID3D11Texture2D,
        width: u32,
        height: u32,
    ) -> Result<Image> {
        // The CPU cannot read a normal texture. A "staging" texture is a copy
        // that it can read.
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: `desc` is a valid output pointer.
        unsafe { texture.GetDesc(&mut desc) };
        desc.Usage = D3D11_USAGE_STAGING;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        desc.BindFlags = 0;
        desc.MiscFlags = 0;

        let mut staging = None;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: `staging` has the same size and format as `texture`, which
        // CopyResource needs. Map waits until the copy has finished.
        let staging = unsafe {
            self.device
                .CreateTexture2D(&desc, None, Some(&mut staging))?;
            let staging: ID3D11Texture2D = staging.expect("set when the call succeeds");
            self.context.CopyResource(&staging, texture);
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
        let image = Image::from_bgra(
            width.min(desc.Width),
            height.min(desc.Height),
            row_pitch,
            pixels,
        );
        // SAFETY: mapped above, and `pixels` is not used after this.
        unsafe { self.context.Unmap(&staging, 0) };
        image
    }
}
