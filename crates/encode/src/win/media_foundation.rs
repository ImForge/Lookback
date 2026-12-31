use std::{mem::ManuallyDrop, time::Duration};

use lookback_buffer::Packet;
use lookback_capture::{Gpu, GpuFrame};
use windows::{
    Win32::{
        Graphics::Direct3D11::{D3D11_BIND_RENDER_TARGET, ID3D11Texture2D},
        Media::MediaFoundation::*,
        System::{
            Com::{CoIncrementMTAUsage, CoTaskMemFree},
            Variant::{VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_BOOL, VT_UI4},
        },
    },
    core::{GUID, Interface},
};

use super::{
    converter::Converter,
    transform::{Transform, to_ticks},
};
use crate::{Error, Result, VideoEncoder, VideoSettings};

/// Frames that can be inside the encoder at the same time.
const MAX_FRAMES: u32 = 16;

/// An H.264 encoder that is part of Windows or of the graphics driver.
pub struct MediaFoundation {
    name: String,
    transform: Transform,
    converter: Converter,
    /// Hands out NV12 textures and takes them back when the encoder is done.
    textures: IMFVideoSampleAllocatorEx,
    frame_duration: Duration,
    // Dropped last, because everything above needs it.
    _runtime: Runtime,
}

impl MediaFoundation {
    /// Tries the graphics card's encoders first, then the software one.
    pub fn new(gpu: &Gpu, settings: VideoSettings) -> Result<Self> {
        let _runtime = Runtime::start()?;
        for (flags, hardware) in [
            (MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER, true),
            (MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER, false),
        ] {
            for candidate in find_encoders(flags)? {
                let name = friendly_name(&candidate);
                match Self::open(gpu, settings, &candidate, name.clone()) {
                    Ok(encoder) => {
                        tracing::info!(encoder = name, hardware, "encoder ready");
                        return Ok(encoder);
                    }
                    // Normal on PCs with two graphics cards: one card's
                    // encoder cannot use the other card's frames.
                    Err(error) => tracing::warn!(encoder = name, %error, "encoder skipped"),
                }
            }
        }
        Err(Error::NoEncoder)
    }

    fn open(
        gpu: &Gpu,
        settings: VideoSettings,
        candidate: &IMFActivate,
        name: String,
    ) -> Result<Self> {
        // SAFETY: plain calls on valid objects. `manager` stays alive for as
        // long as the raw pointer to it is used, because the transform keeps
        // its own reference.
        unsafe {
            let transform: IMFTransform = candidate.ActivateObject()?;
            let attributes = transform.GetAttributes().ok();
            let flag = |key: &GUID| {
                attributes
                    .as_ref()
                    .is_some_and(|a| a.GetUINT32(key).unwrap_or(0) != 0)
            };

            let asynchronous = flag(&MF_TRANSFORM_ASYNC);
            if let Some(attributes) = attributes.as_ref().filter(|_| asynchronous) {
                attributes.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
            }

            // The manager lets the encoder read our textures directly.
            let manager = device_manager(gpu)?;
            if flag(&MF_SA_D3D11_AWARE) {
                transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)?;
            }

            configure(&transform.cast()?, settings)?;
            // Encoders need to know the output before the input.
            transform.SetOutputType(0, &output_format(settings)?, 0)?;
            let input = input_format(settings)?;
            transform.SetInputType(0, &input, 0)?;

            Ok(Self {
                name,
                converter: Converter::new(gpu, settings)?,
                textures: texture_allocator(&manager, &input)?,
                transform: Transform::start(transform, asynchronous)?,
                frame_duration: Duration::from_secs(1) / settings.fps,
                _runtime: Runtime::start()?,
            })
        }
    }
}

impl VideoEncoder for MediaFoundation {
    fn name(&self) -> &str {
        &self.name
    }

    fn encode(
        &mut self,
        frame: &GpuFrame,
        time: Duration,
        packets: &mut Vec<Packet>,
    ) -> Result<bool> {
        if !self.transform.wait_until_ready(packets)? {
            return Ok(false);
        }

        // SAFETY: the allocator was set up for D3D11 textures, so each sample
        // holds one buffer that is a layer of such a texture.
        let sample = unsafe {
            let sample = match self.textures.AllocateSample() {
                Ok(sample) => sample,
                // The encoder still holds every texture.
                Err(error) if error.code() == MF_E_SAMPLEALLOCATOR_EMPTY => return Ok(false),
                Err(error) => return Err(error.into()),
            };
            let buffer: IMFDXGIBuffer = sample.GetBufferByIndex(0)?.cast()?;
            let mut texture = std::ptr::null_mut();
            buffer.GetResource(&ID3D11Texture2D::IID, &mut texture)?;
            let texture = ID3D11Texture2D::from_raw(texture);
            self.converter
                .convert(frame, &texture, buffer.GetSubresourceIndex()?)?;
            sample.SetSampleTime(to_ticks(time))?;
            sample.SetSampleDuration(to_ticks(self.frame_duration))?;
            sample
        };
        self.transform.push(&sample, packets)?;
        Ok(true)
    }

    fn finish(&mut self, packets: &mut Vec<Packet>) -> Result<()> {
        self.transform.finish(packets)
    }

    fn parameter_sets(&self) -> Vec<u8> {
        self.transform.parameter_sets()
    }
}

/// Keeps Media Foundation running. Windows counts starts and stops.
struct Runtime;

impl Runtime {
    fn start() -> Result<Self> {
        // SAFETY: both calls may be made at any time, from any thread. The
        // first lets every thread use COM, which encoders are built on.
        unsafe {
            CoIncrementMTAUsage()?;
            MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
        }
        Ok(Self)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // SAFETY: matches the MFStartup in `start`.
        let _ = unsafe { MFShutdown() };
    }
}

fn find_encoders(flags: MFT_ENUM_FLAG) -> Result<Vec<IMFActivate>> {
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let mut list = std::ptr::null_mut();
    let mut count = 0;
    // SAFETY: Windows returns an array of `count` objects. Each one is moved
    // out once, and then the array itself is freed as the API asks.
    unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            flags,
            None,
            Some(&output),
            &mut list,
            &mut count,
        )?;
        let encoders = (0..count as usize)
            .filter_map(|i| list.add(i).read())
            .collect();
        CoTaskMemFree(Some(list.cast()));
        Ok(encoders)
    }
}

fn friendly_name(encoder: &IMFActivate) -> String {
    let mut text = [0; 256];
    let mut length = 0;
    // SAFETY: Windows writes at most `text.len()` characters.
    let result =
        unsafe { encoder.GetString(&MFT_FRIENDLY_NAME_Attribute, &mut text, Some(&mut length)) };
    match result {
        Ok(()) => String::from_utf16_lossy(&text[..length as usize]),
        Err(_) => "unnamed encoder".to_owned(),
    }
}

fn device_manager(gpu: &Gpu) -> Result<IMFDXGIDeviceManager> {
    let mut token = 0;
    let mut manager = None;
    // SAFETY: both output pointers are valid.
    unsafe {
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.expect("set when the call succeeds");
        manager.ResetDevice(gpu.device(), token)?;
        Ok(manager)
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

/// Settings that are not part of the video format. Drivers may ignore those
/// they do not know, except for the keyframe distance, which clips rely on.
fn configure(codec: &ICodecAPI, settings: VideoSettings) -> Result<()> {
    let number = |value| variant(VT_UI4, VARIANT_0_0_0 { ulVal: value });
    let yes = variant(
        VT_BOOL,
        VARIANT_0_0_0 {
            boolVal: true.into(),
        },
    );
    let rate_control = number(eAVEncCommonRateControlMode_CBR.0 as u32);
    // SAFETY: each value has the type its setting is documented to take.
    unsafe {
        let _ = codec.SetValue(&CODECAPI_AVEncCommonRateControlMode, &rate_control);
        let _ = codec.SetValue(
            &CODECAPI_AVEncCommonMeanBitRate,
            &number(settings.bits_per_second),
        );
        let _ = codec.SetValue(&CODECAPI_AVLowLatencyMode, &yes);
        // "B frames" are stored out of order, which would complicate cutting.
        let _ = codec.SetValue(&CODECAPI_AVEncMPVDefaultBPictureCount, &number(0));
        codec.SetValue(&CODECAPI_AVEncMPVGOPSize, &number(settings.fps))?;
    }
    Ok(())
}

/// Builds the "any type" value that Windows settings use.
fn variant(kind: windows::Win32::System::Variant::VARENUM, value: VARIANT_0_0_0) -> VARIANT {
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                vt: kind,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: value,
            }),
        },
    }
}

fn output_format(settings: VideoSettings) -> Result<IMFMediaType> {
    let format = video_format(settings, &MFVideoFormat_H264)?;
    // SAFETY: plain calls on a valid object.
    unsafe {
        format.SetUINT32(&MF_MT_AVG_BITRATE, settings.bits_per_second)?;
        format.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
    }
    Ok(format)
}

fn input_format(settings: VideoSettings) -> Result<IMFMediaType> {
    video_format(settings, &MFVideoFormat_NV12)
}

fn video_format(settings: VideoSettings, kind: &GUID) -> Result<IMFMediaType> {
    // Two numbers packed into one, the first in the high half.
    let pair = |a: u32, b: u32| u64::from(a) << 32 | u64::from(b);
    // SAFETY: plain calls on a valid object.
    unsafe {
        let format = MFCreateMediaType()?;
        format.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        format.SetGUID(&MF_MT_SUBTYPE, kind)?;
        format.SetUINT64(&MF_MT_FRAME_SIZE, pair(settings.width, settings.height))?;
        format.SetUINT64(&MF_MT_FRAME_RATE, pair(settings.fps, 1))?;
        format.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        format.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        // BT.709 with the limited range, the HD standard.
        format.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        format.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        format.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        format.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        Ok(format)
    }
}
