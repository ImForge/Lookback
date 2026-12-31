use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, sync_channel},
    },
    time::{Duration, Instant},
};

use windows::{
    Foundation::TypedEventHandler,
    Graphics::{
        Capture::{
            Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem,
            GraphicsCaptureSession,
        },
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::HWND,
        Graphics::{
            Direct3D11::{D3D11_TEXTURE2D_DESC, ID3D11Texture2D},
            Gdi::HMONITOR,
        },
        System::WinRT::{
            Direct3D11::IDirect3DDxgiInterfaceAccess,
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
        UI::WindowsAndMessaging::{IsIconic, IsWindow},
    },
    core::{Interface, factory},
};

use super::{
    Gpu, Screen, WindowInfo,
    full_screen::FullScreen,
    hdr::{DisplayWatch, InUse, ToneMapper},
};
use crate::{Error, Image, Result};

/// The range of a normal screen, and light without a limit.
const NORMAL: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
const HDR: DirectXPixelFormat = DirectXPixelFormat::R16G16B16A16Float;

/// One frame that is being shown, one that is waiting for us, and one for
/// Windows to draw into.
const FRAMES_IN_POOL: i32 = 3;

#[derive(Debug, Clone, Copy)]
pub struct CaptureOptions {
    /// Draw the mouse cursor into the frames.
    pub cursor: bool,
}

impl Default for CaptureOptions {
    fn default() -> Self {
        Self { cursor: true }
    }
}

/// What to capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Window(WindowInfo),
    /// Everything on a monitor, whatever it is.
    Screen(Screen),
}

/// A running capture of one window or screen. Capture stops when this is dropped.
pub struct CaptureSession {
    gpu: Gpu,
    device: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    /// Kept because Windows forgets our `Closed` handler once this is gone.
    _item: GraphicsCaptureItem,
    /// `None` for a screen.
    window: Option<HWND>,
    frame_ready: Receiver<()>,
    closed: Arc<AtomicBool>,
    pool_size: SizeInt32,
    display: DisplayWatch,
    /// Only for HDR screens.
    tone_mapper: Option<ToneMapper>,
    /// Only for windows.
    full_screen: Option<FullScreen>,
}

impl CaptureSession {
    pub fn start(gpu: &Gpu, target: &Target, options: CaptureOptions) -> Result<Self> {
        if !GraphicsCaptureSession::IsSupported()? {
            return Err(Error::Unsupported);
        }

        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        // SAFETY: Windows checks the handles and returns an error if the window
        // or screen is gone.
        let (item, window): (GraphicsCaptureItem, _) = unsafe {
            match target {
                Target::Window(window) => {
                    let window = HWND(window.handle as *mut _);
                    (interop.CreateForWindow(window)?, Some(window))
                }
                Target::Screen(screen) => {
                    let monitor = HMONITOR(screen.handle as *mut _);
                    (interop.CreateForMonitor(monitor)?, None)
                }
            }
        };

        let closed = Arc::new(AtomicBool::new(false));
        let on_close = closed.clone();
        item.Closed(&TypedEventHandler::new(move |_, _| {
            on_close.store(true, Ordering::Relaxed);
            Ok(())
        }))?;

        // The pool is a small set of textures that Windows draws into in turn.
        // "Free threaded" means it does not need a window message loop.
        let device = gpu.winrt_device()?;
        let pool_size = item.Size()?;
        let display = match target {
            Target::Screen(screen) => DisplayWatch::screen(HMONITOR(screen.handle as *mut _)),
            Target::Window(window) => DisplayWatch::window(HWND(window.handle as *mut _)),
        };
        let tone_mapper = tone_mapper(gpu, &display);
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &device,
            pixel_format(&tone_mapper),
            FRAMES_IN_POOL,
            pool_size,
        )?;

        // Windows calls the handler on its own thread. It only passes on a
        // "frame ready" signal. If a signal is already waiting, a second one
        // adds nothing, so a full channel is fine.
        let (signal, frame_ready) = sync_channel(1);
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            let _ = signal.try_send(());
            Ok(())
        }))?;

        let session = pool.CreateCaptureSession(&item)?;
        // Older versions of Windows 10 lack these two settings. Capture still
        // works without them, so errors are ignored.
        let _ = session.SetIsCursorCaptureEnabled(options.cursor);
        let _ = session.SetIsBorderRequired(false);
        session.StartCapture()?;

        Ok(Self {
            gpu: gpu.clone(),
            device,
            pool,
            session,
            _item: item,
            window,
            frame_ready,
            closed,
            pool_size,
            display,
            tone_mapper,
            full_screen: window.map(FullScreen::new),
        })
    }

    /// Whether the window has been closed or the screen disconnected. No more frames will come.
    pub fn is_closed(&self) -> bool {
        // SAFETY: this accepts any handle, including one that is gone.
        let exists = |window| unsafe { IsWindow(Some(window)) }.as_bool();
        !self.window.is_none_or(exists) || self.closed.load(Ordering::Relaxed)
    }

    /// The size of the window's picture. After a resize this can change before
    /// there is a frame of the new size, and a window that stands still may
    /// never send one.
    pub fn size(&self) -> (u32, u32) {
        let SizeInt32 { Width, Height } = self.pool_size;
        (Width.max(0) as u32, Height.max(0) as u32)
    }

    /// The newest frame that has arrived since the last call, if any. Older
    /// ones are thrown away. This never waits.
    pub fn latest_frame(&mut self) -> Result<Option<GpuFrame>> {
        let mut latest = None;
        while let Some(frame) = self.take_frame()? {
            latest = Some(frame);
        }
        if let Some(full_screen) = &mut self.full_screen {
            full_screen.follow(&self.gpu, latest.is_some());
            if full_screen.is_active() {
                return Ok(self.screen_frame());
            }
        }
        latest.map(|frame| self.prepare(frame)).transpose()
    }

    /// Whether the window is minimized. Windows does not draw it then, so
    /// there is nothing to see until it is back.
    pub fn is_minimized(&self) -> bool {
        // SAFETY: this accepts any handle, including one that is gone.
        self.window
            .is_some_and(|window| unsafe { IsIconic(window) }.as_bool())
    }

    /// Whether the window stands still while its game is in full screen, so
    /// that pictures come from the screen now.
    pub fn is_from_screen(&self) -> bool {
        self.full_screen.as_ref().is_some_and(FullScreen::is_active)
    }

    /// Whether the same happens, but the screen cannot be copied either. The
    /// picture then really stands still.
    pub fn is_stuck(&self) -> bool {
        self.full_screen
            .as_ref()
            .is_some_and(FullScreen::has_failed)
    }

    fn screen_frame(&mut self) -> Option<GpuFrame> {
        let (texture, (width, height), in_use) = self.full_screen.as_mut()?.picture()?;
        Some(GpuFrame {
            gpu: self.gpu.clone(),
            texture,
            width,
            height,
            _owner: Owner::Us(in_use),
        })
    }

    /// Waits for the next frame.
    ///
    /// Windows only sends a frame when the window's content changes, so a
    /// window that stands still gives [`Error::NoFrame`] after its first one.
    pub fn next_frame(&mut self, timeout: Duration) -> Result<GpuFrame> {
        // A game that is in full screen already may give nothing at all.
        const LOOK_EVERY: Duration = Duration::from_millis(100);
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(frame) = self.latest_frame()? {
                return Ok(frame);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            let _ = self.frame_ready.recv_timeout(left.min(LOOK_EVERY));
            if left.is_zero() {
                return Err(Error::NoFrame(timeout));
            }
        }
    }

    fn take_frame(&mut self) -> Result<Option<CloseOnDrop>> {
        if self.display.look() {
            self.tone_mapper = tone_mapper(&self.gpu, &self.display);
            self.rebuild_pool(self.pool_size)?;
        }

        let frame = match self.pool.TryGetNextFrame() {
            Ok(frame) => CloseOnDrop(frame),
            // An "error" with a success code means there was no frame.
            Err(error) if error.code().is_ok() => return Ok(None),
            Err(error) => return Err(error.into()),
        };

        // After a resize, frames keep the old texture size until the pool is
        // rebuilt. Skip this frame, because part of it may be cut off. While a
        // window grows step by step, as when it comes back from minimized, a
        // frame with an old texture can still arrive after the rebuild, so
        // look at the texture too.
        let size = frame.0.ContentSize()?;
        let (width, height) = texture_size(&frame.texture()?);
        let cut_off = size.Width > width || size.Height > height;
        if (size != self.pool_size || cut_off) && size.Width > 0 && size.Height > 0 {
            drop(frame);
            self.rebuild_pool(size)?;
            return Ok(None);
        }
        Ok(Some(frame))
    }

    fn rebuild_pool(&mut self, size: SizeInt32) -> Result<()> {
        let format = pixel_format(&self.tone_mapper);
        self.pool
            .Recreate(&self.device, format, FRAMES_IN_POOL, size)?;
        self.pool_size = size;
        Ok(())
    }

    fn prepare(&mut self, frame: CloseOnDrop) -> Result<GpuFrame> {
        let texture = frame.texture()?;
        // Never promise more than the texture holds: whoever reads the pixels
        // relies on it. The pool may have a newer size than this frame.
        let size = frame.0.ContentSize()?;
        let (texture_width, texture_height) = texture_size(&texture);
        let width = size.Width.clamp(0, texture_width) as u32;
        let height = size.Height.clamp(0, texture_height) as u32;

        let (texture, owner) = match &mut self.tone_mapper {
            Some(mapper) => {
                let (texture, in_use) = mapper.map(&texture, (width, height))?;
                (texture, Owner::Us(in_use))
            }
            None => (texture, Owner::Windows(frame)),
        };
        Ok(GpuFrame {
            gpu: self.gpu.clone(),
            texture,
            width,
            height,
            _owner: owner,
        })
    }
}

/// Without one, HDR pictures still work, but bright parts are plain white.
fn tone_mapper(gpu: &Gpu, display: &DisplayWatch) -> Option<ToneMapper> {
    ToneMapper::new(gpu, display.white()?).ok()
}

fn pixel_format(tone_mapper: &Option<ToneMapper>) -> DirectXPixelFormat {
    if tone_mapper.is_some() { HDR } else { NORMAL }
}

impl Drop for CaptureSession {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

/// A captured frame that is still in graphics memory.
///
/// Drop it soon: Windows reuses its texture for a later frame, and stops
/// sending frames while every texture in the pool is taken.
pub struct GpuFrame {
    gpu: Gpu,
    texture: ID3D11Texture2D,
    width: u32,
    height: u32,
    _owner: Owner,
}

/// Whoever may draw into the frame's texture again once this is dropped.
enum Owner {
    Windows(#[expect(dead_code, reason = "only kept")] CloseOnDrop),
    Us(#[expect(dead_code, reason = "only kept")] InUse),
}

impl GpuFrame {
    /// The texture, which can be larger than the picture inside it. The
    /// picture is the top left [`width`](Self::width) x [`height`](Self::height).
    pub fn texture(&self) -> &ID3D11Texture2D {
        &self.texture
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Copies the frame into normal memory. This waits for the GPU, so it
    /// suits screenshots and not recording.
    pub fn to_image(&self) -> Result<Image> {
        self.read(|data, row_pitch| Image::from_bgra(self.width, self.height, row_pitch, data))?
    }

    /// Whether the picture is completely black, judged by a few rows of it.
    pub fn is_black(&self) -> Result<bool> {
        const ROWS: u32 = 9;
        // Nearly black counts too, because some games never draw pure black.
        const DARKEST: u8 = 4;
        let size = (self.width, self.height);
        let row_bytes = self.width as usize * 4;
        self.gpu
            .read_some_rows(&self.texture, size, ROWS, |data, row_pitch| {
                data.chunks(row_pitch).all(|row| {
                    // The fourth byte of a pixel is not a colour.
                    row[..row_bytes.min(row.len())]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .all(|pixel| pixel[..3].iter().all(|&value| value <= DARKEST))
                })
            })
    }

    /// Passes the frame's bytes to `use_bytes`, together with the number of
    /// bytes from one row to the next. Pixels are blue, green, red, alpha.
    /// Slow for the same reason as [`to_image`](Self::to_image).
    pub fn read<T>(&self, use_bytes: impl FnOnce(&[u8], usize) -> T) -> Result<T> {
        self.gpu.read_texture(&self.texture, use_bytes)
    }
}

/// Gives the frame's texture back to Windows when dropped.
struct CloseOnDrop(Direct3D11CaptureFrame);

impl CloseOnDrop {
    fn texture(&self) -> Result<ID3D11Texture2D> {
        let access: IDirect3DDxgiInterfaceAccess = self.0.Surface()?.cast()?;
        // SAFETY: a captured surface is always backed by a D3D11 texture.
        Ok(unsafe { access.GetInterface()? })
    }
}

fn texture_size(texture: &ID3D11Texture2D) -> (i32, i32) {
    let mut about = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: the output pointer is valid.
    unsafe { texture.GetDesc(&mut about) };
    (about.Width as i32, about.Height as i32)
}

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}
