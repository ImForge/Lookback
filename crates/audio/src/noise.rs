use nnnoiseless::DenoiseState;

use crate::{
    Block,
    timeline::{BLOCK_FRAMES, CHANNELS, to_frames, to_time},
};

/// The network always works on this many frames at a time, 10 ms.
const STEP: usize = DenoiseState::FRAME_SIZE;

/// Takes fans, keyboards and other noise out of a voice.
///
/// This is RNNoise, a small neural network that knows what speech sounds like.
/// It runs on the processor and on this PC only. The result is the same in both
/// channels, because a voice comes from one place.
pub struct Denoiser {
    network: Box<DenoiseState<'static>>,
    waiting: Vec<f32>,
    /// Finished frames that do not fill a block yet.
    clean: Vec<i16>,
    /// The position of the first clean frame, counted from time zero.
    start: u64,
    /// Where the next block has to begin.
    next: Option<u64>,
    /// The network answers one step late. Leaving out its first answer puts
    /// the voice back in its place.
    first: bool,
}

impl Default for Denoiser {
    fn default() -> Self {
        Self {
            network: DenoiseState::new(),
            waiting: Vec::new(),
            clean: Vec::new(),
            start: 0,
            next: None,
            first: true,
        }
    }
}

impl Denoiser {
    /// Adds the next block of a [`Timeline`](crate::Timeline).
    pub fn add(&mut self, block: &Block) {
        let at = to_frames(block.time);
        if self.next != Some(at) {
            // The first block, or the PC slept.
            *self = Self {
                start: at,
                ..Self::default()
            };
        }
        self.next = Some(at + (block.samples.len() / CHANNELS) as u64);
        let mono = |frame: &[i16; CHANNELS]| {
            frame.iter().map(|&s| f32::from(s)).sum::<f32>() / CHANNELS as f32
        };
        self.waiting
            .extend(block.samples.as_chunks::<CHANNELS>().0.iter().map(mono));

        let mut answer = [0.0; STEP];
        let whole = self.waiting.len() / STEP * STEP;
        for step in self.waiting[..whole].as_chunks::<STEP>().0 {
            self.network.process_frame(&mut answer, step);
            if !std::mem::take(&mut self.first) {
                // Turning into 16 bits makes too loud as loud as possible.
                let both = |&sample: &f32| [sample.round() as i16; CHANNELS];
                self.clean.extend(answer.iter().flat_map(both));
            }
        }
        self.waiting.drain(..whole);
    }

    /// Takes the next full block, if there is one.
    pub fn next_block(&mut self) -> Option<Block> {
        let length = BLOCK_FRAMES * CHANNELS;
        if self.clean.len() < length {
            return None;
        }
        let samples = self.clean.drain(..length).collect();
        let time = to_time(self.start);
        self.start += BLOCK_FRAMES as u64;
        Some(Block { time, samples })
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::SAMPLE_RATE;

    /// One number per frame, cut into blocks that begin at `start`.
    fn blocks(start: u64, mono: &[f32]) -> Vec<Block> {
        let number = |i: usize| start + (i * BLOCK_FRAMES) as u64;
        mono.as_chunks::<BLOCK_FRAMES>()
            .0
            .iter()
            .enumerate()
            .map(|(i, part)| Block {
                time: to_time(number(i)),
                samples: part.iter().flat_map(|&s| [s as i16; CHANNELS]).collect(),
            })
            .collect()
    }

    fn clean(denoiser: &mut Denoiser, blocks: &[Block]) -> Vec<Block> {
        let mut result = Vec::new();
        for block in blocks {
            denoiser.add(block);
            result.extend(std::iter::from_fn(|| denoiser.next_block()));
        }
        result
    }

    fn mono(blocks: &[Block]) -> Vec<f32> {
        let samples = blocks.iter().flat_map(|b| &b.samples);
        samples.step_by(CHANNELS).map(|&s| f32::from(s)).collect()
    }

    fn loudness(sound: &[f32]) -> f32 {
        (sound.iter().map(|s| s * s).sum::<f32>() / sound.len() as f32).sqrt()
    }

    /// Something like a fan: noise that is stronger in low tones, and the same in
    /// every run.
    fn noise(seconds: u32, loud: f32) -> Vec<f32> {
        let (mut seed, mut low) = (1u32, 0.0);
        (0..SAMPLE_RATE * seconds)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                low += 0.1 * ((seed >> 16) as f32 / 32_768.0 - 1.0 - low);
                low * loud
            })
            .collect()
    }

    /// Something like a vowel: a low tone with many higher ones on top, which
    /// gets louder and quieter four times a second, as syllables do.
    fn voice(seconds: u32) -> Vec<f32> {
        (0..SAMPLE_RATE * seconds)
            .map(|n| {
                let turn = n as f32 / SAMPLE_RATE as f32 * std::f32::consts::TAU;
                let tones = (1..20).map(|k| (turn * 140.0 * k as f32).sin() / k as f32);
                tones.sum::<f32>() * 4000.0 * (0.5 - 0.5 * (turn * 4.0).cos())
            })
            .collect()
    }

    #[test]
    fn noise_goes_and_a_voice_stays_in_its_place() {
        let noise = noise(4, 5000.0);
        let quiet = mono(&clean(&mut Denoiser::default(), &blocks(0, &noise)));
        let second = SAMPLE_RATE as usize;
        let (before, after) = (loudness(&noise[second..]), loudness(&quiet[second..]));
        println!("noise from {before} to {after}");
        assert!(after < before / 5.0);

        let voice = voice(4);
        let kept = mono(&clean(&mut Denoiser::default(), &blocks(0, &voice)));
        // How well both fit on top of each other when one is moved.
        let fit = |by: usize| -> f32 {
            let pairs = voice[second..].iter().zip(&kept[second + by - 960..]);
            pairs.take(second).map(|(a, b)| a * b).sum()
        };
        let best = (0..1920)
            .max_by(|&a, &b| fit(a).total_cmp(&fit(b)))
            .unwrap();
        println!(
            "voice from {} to {}, moved by {} frames",
            loudness(&voice[second..]),
            loudness(&kept[second..]),
            best as i32 - 960
        );
        assert!(best.abs_diff(960) < 48, "less than a millisecond");
        assert!(loudness(&kept[second..]) > loudness(&voice[second..]) / 2.0);
    }

    #[test]
    fn blocks_follow_each_other_also_after_a_long_sleep() {
        let mut denoiser = Denoiser::default();
        let sound = noise(1, 100.0);
        let morning = u64::from(SAMPLE_RATE) * 8 * 3600;
        for start in [512, morning] {
            let result = clean(&mut denoiser, &blocks(start, &sound));
            assert!(result.len() >= 44);
            for (i, block) in (0..).zip(&result) {
                assert_eq!(to_frames(block.time), start + i * BLOCK_FRAMES as u64);
                assert_eq!(block.samples.len(), BLOCK_FRAMES * CHANNELS);
            }
        }
    }

    #[test]
    fn is_much_faster_than_the_sound_plays() {
        let sound = blocks(0, &noise(5, 1500.0));
        let began = Instant::now();
        clean(&mut Denoiser::default(), &sound);
        let took = began.elapsed();
        println!("5 seconds of sound took {took:?}");
        // Even without optimizing, and on a slow test machine.
        assert!(took < Duration::from_secs(5));
    }
}
