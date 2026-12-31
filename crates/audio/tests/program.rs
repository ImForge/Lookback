//! Plays a quiet tone, and checks that the sound of this program can be told
//! apart from everything else that plays on the PC.
#![cfg(windows)]

use std::{
    thread,
    time::{Duration, Instant},
};

use lookback_audio::{CHANNELS, Capture, SAMPLE_RATE, Source};
use windows::{
    Win32::{
        Media::Audio::*,
        System::Com::{CLSCTX_ALL, CoCreateInstance, CoIncrementMTAUsage},
    },
    core::Result,
};

/// In Hz. Unlikely to be in anything else that plays right now.
const TONE: f32 = 3137.0;

fn turn(frame: usize) -> f32 {
    (frame as f32 * TONE / SAMPLE_RATE as f32).fract() * std::f32::consts::TAU
}

/// Starts to play one second of the tone.
fn play() -> Result<IAudioClient> {
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 2,
        nSamplesPerSec: SAMPLE_RATE,
        nAvgBytesPerSec: SAMPLE_RATE * 4,
        nBlockAlign: 4,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    // SAFETY: Windows lends us room for as many frames as we ask for.
    unsafe {
        CoIncrementMTAUsage()?;
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            10_000_000,
            0,
            &format,
            None,
        )?;
        let frames = client.GetBufferSize()?;
        let writer: IAudioRenderClient = client.GetService()?;
        let samples = std::slice::from_raw_parts_mut(
            writer.GetBuffer(frames)?.cast::<[i16; 2]>(),
            frames as usize,
        );
        for (n, sample) in samples.iter_mut().enumerate() {
            *sample = [(turn(n).sin() * 300.0) as i16; 2];
        }
        writer.ReleaseBuffer(frames, 0)?;
        client.Start()?;
        Ok(client)
    }
}

/// How loud the tone is in some sound, where 300 is as loud as it was played.
fn loudness(samples: &[i16]) -> f32 {
    let (mut a, mut b) = (0.0, 0.0);
    for (n, frame) in samples.chunks(CHANNELS).enumerate() {
        a += f32::from(frame[0]) * turn(n).sin();
        b += f32::from(frame[0]) * turn(n).cos();
    }
    a.hypot(b) * 2.0 / (SAMPLE_RATE as f32 / 2.0)
}

#[test]
fn one_program_can_be_told_apart() {
    let this = std::process::id();
    let mut captures = [Source::Program(this), Source::AllExcept(this)]
        .map(|source| (Capture::start(source).unwrap(), Vec::new()));
    let player = match play() {
        Ok(player) => player,
        Err(error) => {
            println!("nothing to check, because this PC cannot play sound: {error}");
            return;
        }
    };
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(1100) {
        thread::sleep(Duration::from_millis(20));
        for (capture, heard) in &mut captures {
            capture
                .read(|_, samples| heard.extend_from_slice(samples))
                .unwrap();
        }
    }
    // SAFETY: plain call on a valid object.
    unsafe { player.Stop().unwrap() };

    // Half a second from the middle.
    let [this, rest] = captures.map(|(_, heard)| {
        let half = SAMPLE_RATE as usize / 2 * CHANNELS;
        let from = heard.len().saturating_sub(half) / 2 / CHANNELS * CHANNELS;
        loudness(&heard[from..(from + half).min(heard.len())])
    });
    println!("this program: {this}, the rest: {rest}");
    assert!(this > 30.0, "this program is heard");
    assert!(rest < this / 10.0, "the rest does not have it");
}
