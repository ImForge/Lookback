//! Keeps the most recent seconds of encoded video or sound in memory.
//!
//! Compressed video is mostly made of small "what changed" frames. Only a
//! *keyframe* holds a complete picture, so a clip has to start on one or the
//! player has nothing to apply the changes to. This buffer therefore stores
//! and throws away packets in groups, each starting with a keyframe.
//!
//! Every packet of sound can start a clip, so there each one is a keyframe.

mod pause;

use std::{collections::VecDeque, sync::Arc, time::Duration};

pub use pause::Pause;

/// One encoded video frame, or one encoded block of sound.
///
/// Cloning is cheap: the bytes are shared, not copied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    /// H.264 with a start code before each unit ("Annex B"), or plain AAC.
    pub data: Arc<[u8]>,
    /// When it is shown or heard, counted from the start of the recording.
    pub time: Duration,
    pub keyframe: bool,
}

/// A keyframe and the packets that depend on it. Never empty.
type Group = Vec<Packet>;

pub struct RingBuffer {
    window: Duration,
    max_bytes: usize,
    groups: VecDeque<Group>,
    bytes: usize,
}

impl RingBuffer {
    /// Makes a buffer that can give back clips of up to `window` long, or
    /// shorter ones if that would take more than `max_bytes`.
    pub fn new(window: Duration, max_bytes: usize) -> Self {
        Self {
            window,
            max_bytes,
            groups: VecDeque::new(),
            bytes: 0,
        }
    }

    /// Adds the newest packet and drops groups that are no longer needed.
    ///
    /// Packets that arrive before the first keyframe are ignored, because
    /// nothing could play them.
    pub fn push(&mut self, packet: Packet) {
        let now = packet.time;
        if packet.keyframe {
            self.bytes += packet.data.len();
            self.groups.push_back(vec![packet]);
        } else if let Some(group) = self.groups.back_mut() {
            self.bytes += packet.data.len();
            group.push(packet);
        }

        // The oldest group can go once the group after it covers the window. It
        // has to go when memory runs out.
        while let Some(second) = self.groups.get(1)
            && (now.saturating_sub(second[0].time) >= self.window || self.bytes > self.max_bytes)
        {
            let oldest = self.groups.pop_front().unwrap_or_default();
            self.bytes -= oldest.iter().map(|p| p.data.len()).sum::<usize>();
        }
    }

    /// The packets for a clip of the last `length`.
    ///
    /// The clip starts on the last keyframe that is at least `length` old, so
    /// it is never too short; with one keyframe per second it is less than a
    /// second too long. If less has been recorded, this returns all of it.
    pub fn clip(&self, length: Duration) -> Vec<Packet> {
        let Some(newest) = self.groups.back().and_then(|group| group.last()) else {
            return Vec::new();
        };
        self.clip_from(newest.time.saturating_sub(length))
    }

    /// The packets from `time` until now, starting on the last keyframe that
    /// is not later than `time`. Used to cut sound to match a video clip.
    pub fn clip_from(&self, time: Duration) -> Vec<Packet> {
        let start = self
            .groups
            .iter()
            .rposition(|group| group[0].time <= time)
            .unwrap_or(0);
        self.groups.range(start..).flatten().cloned().collect()
    }

    /// How much memory the packets use.
    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FPS: u32 = 10;

    /// Packet number `n` of a 10 fps video with a keyframe every second.
    fn packet(n: u32) -> Packet {
        Packet {
            data: vec![0; 100].into(),
            time: Duration::from_secs(1) * n / FPS,
            keyframe: n.is_multiple_of(FPS),
        }
    }

    #[test]
    fn holds_for_every_moment_of_a_long_recording() {
        let window = Duration::from_secs(3);
        let mut buffer = RingBuffer::new(window, usize::MAX);
        for n in 0..200 {
            buffer.push(packet(n));
            let clip = buffer.clip(window);

            assert!(clip[0].keyframe, "a clip starts on a keyframe");
            assert_eq!(*clip.last().unwrap(), packet(n), "it ends right now");
            assert!(
                clip.windows(2)
                    .all(|pair| pair[1].time - pair[0].time == Duration::from_millis(100)),
                "packets stay in order with none missing"
            );
            let length = packet(n).time - clip[0].time;
            assert!(length >= window.min(packet(n).time), "never too short");
            assert!(length < window + Duration::from_secs(1), "never far over");
            assert_eq!(buffer.bytes(), clip.len() * 100, "old packets are freed");
        }
    }

    #[test]
    fn never_uses_more_memory_than_allowed() {
        // A second of video is 1000 bytes here.
        let mut buffer = RingBuffer::new(Duration::from_secs(60), 5000);
        for n in 0..300 {
            buffer.push(packet(n));
            assert!(buffer.bytes() <= 5000);
        }
        let clip = buffer.clip(Duration::from_secs(60));
        assert!(clip[0].keyframe);
        assert!(clip.len() >= 40, "{}", clip.len());
    }

    #[test]
    fn can_cut_a_shorter_clip() {
        let mut buffer = RingBuffer::new(Duration::from_secs(5), usize::MAX);
        (0..=80).for_each(|n| buffer.push(packet(n)));
        let clip = buffer.clip(Duration::from_secs(2));
        assert_eq!(clip[0].time, Duration::from_secs(6));

        let clip = buffer.clip_from(Duration::from_millis(7900));
        assert_eq!(clip[0].time, Duration::from_secs(7));
    }

    #[test]
    fn ignores_packets_before_the_first_keyframe() {
        let mut buffer = RingBuffer::new(Duration::from_secs(3), usize::MAX);
        buffer.push(packet(1));
        assert!(buffer.clip(Duration::from_secs(3)).is_empty());
        assert_eq!(buffer.bytes(), 0);
    }
}
