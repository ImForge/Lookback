use crate::{
    Block,
    timeline::{BLOCK_FRAMES, CHANNELS, LONGEST_FILL, SAMPLE_RATE, to_frames, to_time},
};

/// When one input falls this far behind the other, it has stopped. The mix
/// then goes on without it.
const STOPPED_AFTER: u64 = SAMPLE_RATE as u64;

/// Adds two streams of sound together, such as a game and a voice.
///
/// Each stream comes from its own [`Timeline`](crate::Timeline), on its own
/// thread, so one is always a little ahead of the other. The mix is ready up
/// to the moment that both have reached.
#[derive(Default)]
pub struct Mixer {
    /// Sums can be louder than 16 bits allow until both streams are in.
    sums: Vec<i32>,
    /// The position of the first sum, counted from time zero.
    start: u64,
    /// How far each input has come.
    ends: [u64; 2],
}

impl Mixer {
    /// Adds a block of input 0 or 1.
    pub fn add(&mut self, input: usize, block: &Block) {
        let at = to_frames(block.time);
        let end = self.start + (self.sums.len() / CHANNELS) as u64;
        if at > end + LONGEST_FILL {
            // The PC slept, so the streams start again at a new time.
            self.sums.clear();
            self.start = at;
            self.ends = [at; 2];
        }
        // What comes too late for the mix is cut off.
        let skip = self.start.saturating_sub(at) as usize * CHANNELS;
        let samples = block.samples.get(skip..).unwrap_or_default();
        let from = at.saturating_sub(self.start) as usize * CHANNELS;
        let to = from + samples.len();
        if self.sums.len() < to {
            self.sums.resize(to, 0);
        }
        for (sum, sample) in self.sums[from..to].iter_mut().zip(samples) {
            *sum += i32::from(*sample);
        }
        let reached = at + (block.samples.len() / CHANNELS) as u64;
        self.ends[input] = self.ends[input].max(reached);
    }

    /// Takes the next full block, if there is one.
    pub fn next_block(&mut self) -> Option<Block> {
        let [a, b] = self.ends;
        let ready = a.min(b).max(a.max(b).saturating_sub(STOPPED_AFTER));
        if ready < self.start + BLOCK_FRAMES as u64 {
            return None;
        }
        let samples = self
            .sums
            .drain(..BLOCK_FRAMES * CHANNELS)
            // Too loud becomes as loud as possible.
            .map(|sum| sum.clamp(i16::MIN.into(), i16::MAX.into()) as i16)
            .collect();
        let time = to_time(self.start);
        self.start += BLOCK_FRAMES as u64;
        Some(Block { time, samples })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn block(number: u64, value: i16) -> Block {
        block_at(number * BLOCK_FRAMES as u64, value)
    }

    fn block_at(frame: u64, value: i16) -> Block {
        Block {
            time: to_time(frame),
            samples: vec![value; BLOCK_FRAMES * CHANNELS],
        }
    }

    #[test]
    fn waits_for_both_and_adds_them() {
        let mut mixer = Mixer::default();
        mixer.add(0, &block(0, 100));
        mixer.add(0, &block(1, 100));
        assert_eq!(mixer.next_block(), None);
        mixer.add(1, &block(0, 23));
        assert_eq!(mixer.next_block(), Some(block(0, 123)));
        assert_eq!(mixer.next_block(), None);
        mixer.add(1, &block(1, -200));
        assert_eq!(mixer.next_block(), Some(block(1, -100)));
    }

    #[test]
    fn too_loud_never_wraps_around() {
        let mut mixer = Mixer::default();
        mixer.add(0, &block(0, 30_000));
        mixer.add(1, &block(0, 30_000));
        assert_eq!(mixer.next_block(), Some(block(0, i16::MAX)));
    }

    #[test]
    fn goes_on_when_one_input_stops() {
        let mut mixer = Mixer::default();
        for number in 0..100 {
            mixer.add(1, &block(number, 5));
        }
        let blocks: Vec<_> = std::iter::from_fn(|| mixer.next_block()).collect();
        assert_eq!(blocks[0], block(0, 5));
        // All but the last second.
        assert_eq!(blocks.len(), 53);
        // The part that comes back too late does not shift the rest.
        mixer.add(0, &block(10, 7));
        mixer.add(0, &block(53, 7));
        assert_eq!(mixer.next_block(), Some(block(53, 12)));
    }

    #[test]
    fn restarts_after_a_long_sleep() {
        let mut mixer = Mixer::default();
        mixer.add(0, &block(0, 1));
        // The two streams wake up at slightly different moments.
        let morning = to_frames(Duration::from_secs(8 * 3600));
        mixer.add(0, &block_at(morning, 1));
        mixer.add(1, &block_at(morning - 100, 2));
        assert_eq!(mixer.next_block(), None);
        mixer.add(1, &block_at(morning + 924, 2));
        assert_eq!(mixer.next_block(), Some(block_at(morning, 3)));
    }
}
