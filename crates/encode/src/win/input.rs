use std::time::Duration;

use lookback_capture::{Gpu, GpuFrame};
use windows::{
    Win32::{
        Graphics::Direct3D11::{D3D11_BIND_RENDER_TARGET, ID3D11Texture2D},
        Media::MediaFoundation::*,
    },
    core::Interface,
};

use super::{
    converter::{Converter, fit},
    nv12::{self, Bgra},
    transform::to_ticks,
};
use crate::{Result, VideoSettings};

/// Frames that can be inside the encoder at the same time.
const MAX_FRAMES: u32 = 16;

/// Prepares captured frames for the encoder.
pub enum Input {
    /// The normal way: the frame never leaves the graphics card.
    Gpu {
        converter: Converter,
        /// Hands out textures and takes them back when the encoder is done.
        textures: IMFVideoSampleAllocatorEx,
    },
    /// For machines without video hardware, such as virtual machines.
    Cpu(VideoSettings),
}

impl Input {
    pub fn on_gpu(
        gpu: &Gpu,
        manager: &IMFDXGIDeviceManager,
        format: &IMFMediaType,
        settings: VideoSettings,
    ) -> Result<Self> {
        Ok(Self::Gpu {
            converter: Converter::new(gpu, settings)?,
            textures: texture_allocator(manager, format)?,
        })
    }

    /// Returns `None` if the encoder still holds every texture.
    pub fn prepare(&mut self, frame: &GpuFrame, time: Duration) -> Result<Option<IMFSample>> {
        let sample = match self {
            Self::Gpu {
                converter,
                textures,
            } => draw(converter, textures, frame)?,
            Self::Cpu(settings) => Some(copy(*settings, frame)?),
        };
        if let Some(sample) = &sample {
            // SAFETY: plain call on a valid object.
            unsafe { sample.SetSampleTime(to_ticks(time))? };
        }
        Ok(sample)
    }
}

fn draw(
    converter: &mut Converter,
    textures: &IMFVideoSampleAllocatorEx,
    frame: &GpuFrame,
) -> Result<Option<IMFSample>> {
    // SAFETY: the allocator was set up for D3D11 textures, so each sample holds
    // one buffer that is a layer of such a texture.
    unsafe {
        let sample = match textures.AllocateSample() {
            Ok(sample) => sample,
            Err(error) if error.code() == MF_E_SAMPLEALLOCATOR_EMPTY => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let buffer: IMFDXGIBuffer = sample.GetBufferByIndex(0)?.cast()?;
        let mut texture = std::ptr::null_mut();
        buffer.GetResource(&ID3D11Texture2D::IID, &mut texture)?;
        let texture = ID3D11Texture2D::from_raw(texture);
        converter.convert(frame, &texture, buffer.GetSubresourceIndex()?)?;
        Ok(Some(sample))
    }
}

fn copy(settings: VideoSettings, frame: &GpuFrame) -> Result<IMFSample> {
    let size = settings.width * settings.height * 3 / 2;
    let area = fit(
        (frame.width(), frame.height()),
        (settings.width, settings.height),
    );
    // SAFETY: the buffer is `size` bytes, and is only used while locked. It is
    // zeroed first, because Windows does not promise that.
    unsafe {
        let buffer = MFCreateMemoryBuffer(size)?;
        let mut start = std::ptr::null_mut();
        buffer.Lock(&mut start, None, None)?;
        start.write_bytes(0, size as usize);
        let out = std::slice::from_raw_parts_mut(start, size as usize);
        let result = frame.read(|data, row_pitch| {
            let picture = Bgra {
                data,
                row_pitch,
                width: frame.width() as usize,
                height: frame.height() as usize,
            };
            nv12::from_bgra(&picture, area, settings.width as usize, out);
        });
        buffer.Unlock()?;
        result?;
        buffer.SetCurrentLength(size)?;

        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        Ok(sample)
    }
}

fn texture_allocator(
    manager: &IMFDXGIDeviceManager,
    format: &IMFMediaType,
) -> Result<IMFVideoSampleAllocatorEx> {
    // SAFETY: the interface asked for is the type that is returned, and all
    // arguments are valid objects.
    unsafe {
        let mut allocator = std::ptr::null_mut();
        MFCreateVideoSampleAllocatorEx(&IMFVideoSampleAllocatorEx::IID, &mut allocator)?;
        let allocator = IMFVideoSampleAllocatorEx::from_raw(allocator);
        allocator.SetDirectXManager(manager)?;

        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 1)?;
        let attributes = attributes.expect("set when the call succeeds");
        // The converter draws into these textures.
        attributes.SetUINT32(&MF_SA_D3D11_BINDFLAGS, D3D11_BIND_RENDER_TARGET.0 as u32)?;
        allocator.InitializeSampleAllocatorEx(1, MAX_FRAMES, &attributes, format)?;
        Ok(allocator)
    }
}
