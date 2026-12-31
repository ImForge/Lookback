//! Small pictures of videos, made by Windows. It is the same picture that
//! Explorer shows, and Windows remembers it for the next time.

use std::path::Path;

use lookback_ui::Picture;
use windows::{
    Win32::{
        Foundation::SIZE,
        Graphics::Gdi::{
            BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC,
            GetDIBits, GetObjectW, HBITMAP, HGDIOBJ, ReleaseDC,
        },
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
        UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_THUMBNAILONLY},
    },
    core::HSTRING,
};

/// The largest size to ask for, enough for a card on a sharp screen.
const SIZE: SIZE = SIZE { cx: 480, cy: 270 };

pub fn make(video: &Path) -> Option<Picture> {
    // SAFETY: the path is valid text. Calling CoInitializeEx again on the same
    // thread is allowed. The bitmap is ours to delete.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(video), None)
            .inspect_err(|error| tracing::warn!(%error, "no picture of a clip"))
            .ok()?;
        let bitmap = item
            .GetImage(SIZE, SIIGBF_THUMBNAILONLY)
            .inspect_err(|error| tracing::warn!(%error, "no picture of a clip"))
            .ok()?;
        let picture = read(bitmap);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        picture
    }
}

/// # Safety
///
/// `bitmap` must be a valid bitmap.
unsafe fn read(bitmap: HBITMAP) -> Option<Picture> {
    let mut about = BITMAP::default();
    // SAFETY: `about` has the size that is passed along.
    let known = unsafe {
        GetObjectW(
            HGDIOBJ(bitmap.0),
            size_of::<BITMAP>() as i32,
            Some((&raw mut about).cast()),
        )
    };
    if known == 0 || about.bmWidth <= 0 || about.bmHeight <= 0 {
        return None;
    }
    let (width, height) = (about.bmWidth as usize, about.bmHeight as usize);
    let mut format = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: about.bmWidth,
            // Negative means that the first row is at the top.
            biHeight: -about.bmHeight,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pixels = vec![0_u8; width * height * 4];
    // SAFETY: `pixels` has room for every row in the asked format, which is
    // four bytes for each pixel.
    let rows = unsafe {
        let screen = GetDC(None);
        let rows = GetDIBits(
            screen,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut format,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, screen);
        rows
    };
    if rows == 0 {
        return None;
    }
    // Windows gives blue first, and no useful alpha for videos.
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    Some(Picture {
        width,
        height,
        rgba: pixels,
    })
}
