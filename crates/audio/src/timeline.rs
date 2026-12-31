use std::time::Duration;

/// Sound is stored as 48000 *frames* per second. One frame is one 16 bit
/// number for each channel, left then right.
pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;

/// AAC always compresses this many frames at a time, about 21 ms.
pub const BLOCK_FRAMES: usize = 1024;

/// Timestamps wobble a little. Correcting every wobble would be heard as
/// crackling, so only act when sound is off by more than this many frames
/// (20 ms). This also catches a sound card whose clock is slightly fast or
/// slow.
const TOLERANCE: u64 = SAMPLE_RATE as u64 / 50;

/// After a longer pause, such as when the PC slept, start again at the new
/// time instead of making up hours of silence.
pub(crate) const LONGEST_FILL: u64 = SAMPLE_RATE as u64 * 5;

/// [`BLOCK_FRAMES`] frames of sound, ready to compress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    /// When the first frame is heard.
    pub time: Duration,
    pub samples: Vec<i16>,
}

/// Joins pieces of sound into one stream, with silence where there was none.
#[derive(Default)]
pub struct Timeline {
    /// Frames that do not fill a block yet.
    waiting: Vec<i16>,
    /// The position of the first waiting frame, counted from time zero.
    start: u64,
}

impl Timeline {
    /// Adds a piece of sound that was heard at `time`.
    pub fn push(&mut self, time: Duration, samples: &[i16]) {
        let at = to_frames(time);
        self.fill_until(at, TOLERANCE);
        // Sound that covers a moment we already have is cut off.
        let early = self.end().saturating_sub(at);
        let skip = if early > TOLERANCE { early as usize } else { 0 };
        let samples = samples.get(skip * CHANNELS..).unwrap_or_default();
        self.waiting.extend_from_slice(samples);
    }

    /// Says that no more sound will come from before `time`, so any hole up to
    /// there is silence.
    pub fn silence_until(&mut self, time: Duration) {
        self.fill_until(to_frames(time), 0);
    }

    /// Takes the next full block, if there is one.
    pub fn next_block(&mut self) -> Option<Block> {
        let length = BLOCK_FRAMES * CHANNELS;
        if self.waiting.len() < length {
            return None;
        }
        let rest = self.waiting.split_off(length);
        let samples = std::mem::replace(&mut self.waiting, rest);
        let time = to_time(self.start);
        self.start += BLOCK_FRAMES as u64;
        Some(Block { time, samples })
    }

    fn end(&self) -> u64 {
        self.start + (self.waiting.len() / CHANNELS) as u64
    }

    fn fill_until(&mut self, position: u64, tolerance: u64) {
        let gap = position.saturating_sub(self.end());
        if gap > LONGEST_FILL {
            self.waiting.clear();
            self.start = position;
        } else if gap > tolerance {
            let length = self.waiting.len() + gap as usize * CHANNELS;
            self.waiting.resize(length, 0);
        }
    }
}

/// Rounded to the nearest frame.
pub(crate) fn to_frames(time: Duration) -> u64 {
    ((time.as_nanos() * u128::from(SAMPLE_RATE) + 500_000_000) / 1_000_000_000) as u64
}

pub(crate) fn to_time(frames: u64) -> Duration {
    Duration::from_nanos((u128::from(frames) * 1_000_000_000 / u128::from(SAMPLE_RATE)) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    /// `millis` of sound where every number is `value`.
    fn sound(millis: usize, value: i16) -> Vec<i16> {
        vec![value; millis * 48 * CHANNELS]
    }

    /// All blocks joined, as one value per frame.
    fn drain(timeline: &mut Timeline) -> Vec<i16> {
        std::iter::from_fn(|| timeline.next_block())
            .flat_map(|block| block.samples)
            .step_by(CHANNELS)
            .collect()
    }

    #[test]
    fn puts_silence_where_nothing_played() {
        let mut timeline = Timeline::default();
        timeline.push(ms(100), &sound(50, 7));
        timeline.silence_until(ms(300));

        let frames = drain(&mut timeline);
        assert!(frames[..4800].iter().all(|&s| s == 0));
        assert!(frames[4800..7200].iter().all(|&s| s == 7));
        assert!(frames[7200..].iter().all(|&s| s == 0));
    }

    #[test]
    fn blocks_follow_each_other_exactly() {
        let mut timeline = Timeline::default();
        timeline.silence_until(Duration::from_secs(1));
        let times: Vec<_> = std::iter::from_fn(|| timeline.next_block())
            .map(|block| to_frames(block.time))
            .collect();
        let expected: Vec<_> = (0..46).map(|n| n * 1024).collect();
        assert_eq!(times, expected);
    }

    #[test]
    fn ignores_small_wobbles_but_not_drift() {
        // A sound card that is 1% slow: each 10 ms piece arrives 10.1 ms after
        // the last one.
        let mut timeline = Timeline::default();
        for n in 0..1000 {
            timeline.push(Duration::from_micros(n * 10_100), &sound(10, 7));
            let off_by =
                to_frames(Duration::from_micros(n * 10_100 + 10_000)).abs_diff(timeline.end());
            assert!(off_by <= TOLERANCE, "off by {off_by} frames");
            while timeline.next_block().is_some() {}
        }

        // The same for one that is too fast.
        let mut timeline = Timeline::default();
        for n in 0..1000 {
            timeline.push(Duration::from_micros(n * 9_900), &sound(10, 7));
            let off_by =
                to_frames(Duration::from_micros(n * 9_900 + 10_000)).abs_diff(timeline.end());
            assert!(off_by <= TOLERANCE, "off by {off_by} frames");
            while timeline.next_block().is_some() {}
        }
    }

    #[test]
    fn restarts_after_a_long_sleep() {
        let mut timeline = Timeline::default();
        timeline.push(ms(0), &sound(10, 7));
        let morning = Duration::from_secs(8 * 3600);
        timeline.push(morning, &sound(30, 7));
        assert_eq!(timeline.next_block().unwrap().time, morning);
    }
}
