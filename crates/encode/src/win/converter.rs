use std::mem::ManuallyDrop;

use lookback_capture::{Gpu, GpuFrame};
use windows::{
    Win32::{
        Foundation::RECT,
        Graphics::{Direct3D11::*, Dxgi::Common::*},
    },
    core::Interface,
};

use super::nv12::Area;
use crate::{Result, VideoSettings};

/// Turns captured frames into the format encoders want, on the GPU.
///
/// Screens use red, green and blue for every pixel. Video encoders want
/// "NV12": full size brightness plus colour at half size, since the eye barely
/// notices colour detail. Scaling to the video size happens in the same step.
pub struct Converter {
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext1,
    settings: VideoSettings,
    /// Set up for one input size, and rebuilt when the window is resized.
    processor: Option<Processor>,
}

struct Processor {
    input_size: (u32, u32),
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
}

impl Converter {
    pub fn new(gpu: &Gpu, settings: VideoSettings) -> Result<Self> {
        Ok(Self {
            video_device: gpu.device().cast()?,
            video_context: gpu.context().cast()?,
            settings,
            processor: None,
        })
    }

    /// Draws `frame` into layer `layer` of the NV12 texture `output`.
    pub fn convert(
        &mut self,
        frame: &GpuFrame,
        output: &ID3D11Texture2D,
        layer: u32,
    ) -> Result<()> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: `desc` is a valid output pointer.
        unsafe { frame.texture().GetDesc(&mut desc) };
        let input_size = (desc.Width, desc.Height);

        let current = match self.processor.take() {
            Some(current) if current.input_size == input_size => current,
            _ => self.build(input_size)?,
        };
        let Processor {
            enumerator,
            processor,
            ..
        } = self.processor.insert(current);

        let picture = RECT {
            left: 0,
            top: 0,
            right: frame.width().min(desc.Width) as i32,
            bottom: frame.height().min(desc.Height) as i32,
        };
        let target = to_rect(fit(
            (frame.width(), frame.height()),
            (self.settings.width, self.settings.height),
        ));

        let input_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let output_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2DARRAY,
            Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                Texture2DArray: D3D11_TEX2D_ARRAY_VPOV {
                    MipSlice: 0,
                    FirstArraySlice: layer,
                    ArraySize: 1,
                },
            },
        };

        // SAFETY: all objects belong to the same device, the pointers are to
        // live values, and the stream's view is released right after its use.
        unsafe {
            let mut input_view = None;
            self.video_device.CreateVideoProcessorInputView(
                frame.texture(),
                &*enumerator,
                &input_desc,
                Some(&mut input_view),
            )?;
            let mut output_view = None;
            self.video_device.CreateVideoProcessorOutputView(
                output,
                &*enumerator,
                &output_desc,
                Some(&mut output_view),
            )?;

            let context = &self.video_context;
            context.VideoProcessorSetStreamSourceRect(&*processor, 0, true, Some(&picture));
            context.VideoProcessorSetStreamDestRect(&*processor, 0, true, Some(&target));

            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(input_view),
                ..Default::default()
            };
            let result = context.VideoProcessorBlt(
                &*processor,
                output_view.as_ref(),
                0,
                std::slice::from_ref(&stream),
            );
            ManuallyDrop::drop(&mut stream.pInputSurface);
            result?;
        }
        Ok(())
    }

    fn build(&self, input_size: (u32, u32)) -> Result<Processor> {
        let rate = DXGI_RATIONAL {
            Numerator: self.settings.fps,
            Denominator: 1,
        };
        let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: input_size.0,
            InputHeight: input_size.1,
            OutputFrameRate: rate,
            OutputWidth: self.settings.width,
            OutputHeight: self.settings.height,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        // SAFETY: plain calls on valid objects, with `desc` alive throughout.
        unsafe {
            let enumerator = self.video_device.CreateVideoProcessorEnumerator(&desc)?;
            let processor = self.video_device.CreateVideoProcessor(&enumerator, 0)?;

            let context = &self.video_context;
            // Drivers may "improve" video, for example by sharpening it. Off.
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            // Full range screen colours in, HD video colours out.
            context.VideoProcessorSetStreamColorSpace1(
                &processor,
                0,
                DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
            );
            context.VideoProcessorSetOutputColorSpace1(
                &processor,
                DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
            );
            Ok(Processor {
                input_size,
                enumerator,
                processor,
            })
        }
    }
}

/// The largest centred area of `outer` with the shape of `inner`.
pub fn fit(inner: (u32, u32), outer: (u32, u32)) -> Area {
    let (inner_w, inner_h) = (u64::from(inner.0.max(1)), u64::from(inner.1.max(1)));
    let (outer_w, outer_h) = (u64::from(outer.0), u64::from(outer.1));
    let (width, height) = if inner_w * outer_h > outer_w * inner_h {
        (outer_w, outer_w * inner_h / inner_w)
    } else {
        (outer_h * inner_w / inner_h, outer_h)
    };
    Area {
        // NV12 stores colour for blocks of 2x2 pixels, so start on even ones.
        left: (((outer_w - width) / 2) & !1) as usize,
        top: (((outer_h - height) / 2) & !1) as usize,
        width: width.max(1) as usize,
        height: height.max(1) as usize,
    }
}

fn to_rect(area: Area) -> RECT {
    RECT {
        left: area.left as i32,
        top: area.top as i32,
        right: (area.left + area.width) as i32,
        bottom: (area.top + area.height) as i32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_shape_and_centres() {
        let area = |left, top, width, height| Area {
            left,
            top,
            width,
            height,
        };
        assert_eq!(fit((1920, 1080), (1280, 720)), area(0, 0, 1280, 720));
        assert_eq!(fit((800, 600), (1920, 1080)), area(240, 0, 1440, 1080));
        assert_eq!(fit((2000, 500), (1000, 1000)), area(0, 374, 1000, 250));
        assert_eq!(fit((1, 5000), (100, 100)), area(50, 0, 1, 100));
    }
}
