//! Shrinks a small video and reads the result with Windows' own reader.
#![cfg(windows)]

use std::path::Path;

use lookback_encode::{Error, length, shrink};

/// Four seconds of a test picture, with two sound tracks.
const CLIP: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/clip.mp4");

#[test]
fn the_copy_fits_and_lasts_as_long() {
    let folder = tempfile::tempdir().unwrap();
    let copy = folder.path().join("copy.mp4.part");
    let max_bytes = 250_000;
    let mut parts = Vec::new();
    shrink(Path::new(CLIP), &[0, 1], &copy, max_bytes, &mut |part| {
        parts.push(part);
        true
    })
    .unwrap();
    let bytes = copy.metadata().unwrap().len();
    println!("{bytes} bytes");
    assert!((50_000..=max_bytes).contains(&bytes));
    assert!(*parts.last().unwrap() > 0.9);
    let seconds = length(&copy).unwrap().as_secs_f64();
    assert!((3.8..4.3).contains(&seconds), "{seconds}");
}

#[test]
fn it_can_be_stopped_and_refuses_the_impossible() {
    let folder = tempfile::tempdir().unwrap();
    let copy = folder.path().join("copy.mp4.part");
    let stopped = shrink(Path::new(CLIP), &[], &copy, 250_000, &mut |_| false);
    assert!(matches!(stopped, Err(Error::Cancelled)), "{stopped:?}");
    let tiny = shrink(Path::new(CLIP), &[0], &copy, 1000, &mut |_| true);
    assert!(matches!(tiny, Err(Error::TooLong)), "{tiny:?}");
}
