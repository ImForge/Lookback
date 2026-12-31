use std::time::Duration;

use crate::Packet;

/// Takes the time that a recording was paused out of it, so that what came
/// before and after follow each other directly.
///
/// Later video needs all video since its keyframe. So whole groups are left
/// out, and the group in which the recording goes on is kept back until then.
/// Up to one group of the pause therefore stays in on both sides.
///
/// Track 0 is the video. The others are sound, which arrives a little later
/// than the video of the same moment.
#[derive(Default)]
pub struct Pause {
    paused: bool,
    /// How much time was left out until now.
    left_out: Duration,
    /// When the part that is being left out began, on the clock of the packets.
    since: Option<Duration>,
    /// What to go on with: the newest group of video, and the sound with it.
    held: Vec<(usize, Packet)>,
    /// Sound from before this moment came too late for the last pause.
    resumed_at: Duration,
}

impl Pause {
    /// Says whether the packets from now on are part of a pause.
    pub fn set(&mut self, paused: bool) {
        self.paused = paused;
    }

    /// Passes on `packet`, and maybe others, with their new times.
    pub fn push(&mut self, track: usize, packet: Packet, mut pass_on: impl FnMut(usize, Packet)) {
        let is_group = track == 0 && packet.keyframe;
        let Some(since) = self.since else {
            if is_group && self.paused {
                self.since = Some(packet.time);
                self.held.push((track, packet));
            } else if packet.time >= self.resumed_at {
                pass_on(track, self.moved(packet));
            }
            return;
        };

        if packet.time < since {
            // Sound from just before the pause.
            if packet.time >= self.resumed_at {
                pass_on(track, self.moved(packet));
            }
            return;
        }
        if is_group {
            self.held
                .retain(|(track, held)| *track > 0 && held.time >= packet.time);
        }
        let start = match self.held.iter().find(|(track, _)| *track == 0) {
            Some((_, video)) if !is_group => video.time,
            _ => packet.time,
        };
        if packet.time >= start {
            self.held.push((track, packet));
        }
        if !self.paused {
            self.left_out += start - since;
            self.resumed_at = start;
            self.since = None;
            for (track, packet) in std::mem::take(&mut self.held) {
                pass_on(track, self.moved(packet));
            }
        }
    }

    fn moved(&self, packet: Packet) -> Packet {
        Packet {
            time: packet.time.saturating_sub(self.left_out),
            ..packet
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOUND: Duration = Duration::from_micros(21_333);

    fn packet(time: Duration, keyframe: bool) -> Packet {
        Packet {
            data: vec![].into(),
            time,
            keyframe,
        }
    }

    /// Ten seconds at 60 fps, with sound that arrives 0.3 s late, paused as
    /// `is_paused` says for each moment.
    fn record(is_paused: impl Fn(Duration) -> bool) -> [Vec<Packet>; 2] {
        let mut pause = Pause::default();
        let mut tracks = [Vec::new(), Vec::new()];
        let mut heard = Duration::ZERO;
        for frame in 0..600 {
            let now = Duration::from_secs(1) * frame / 60;
            pause.set(is_paused(now));
            let video = packet(now, frame % 60 == 0);
            pause.push(0, video, |track, packet| tracks[track].push(packet));
            while heard + Duration::from_millis(300) <= now {
                let sound = packet(heard, true);
                pause.push(1, sound, |track, packet| tracks[track].push(packet));
                heard += SOUND;
            }
        }
        tracks
    }

    /// Checks that nothing is missing or there twice.
    fn check(packets: &[Packet], length: Duration, wobble: Duration) {
        for pair in packets.windows(2) {
            let step = pair[1].time.checked_sub(pair[0].time);
            let step = step.expect("time never goes back");
            assert!(step.abs_diff(length) <= wobble, "{step:?} at {:?}", pair[0]);
        }
    }

    #[test]
    fn changes_nothing_without_a_pause() {
        let [video, sound] = record(|_| false);
        assert_eq!(video.len(), 600);
        assert_eq!(video[599].time, Duration::from_secs(1) * 599 / 60);
        check(&sound, SOUND, Duration::ZERO);
    }

    #[test]
    fn joins_what_was_before_and_after() {
        let seconds = Duration::from_secs_f32;
        let [video, sound] = record(|now| now >= seconds(3.4) && now < seconds(7.6));
        // From the first keyframe in the pause to the last one: 4 s until 7 s.
        assert_eq!(video.len(), 600 - 180);
        let frame = Duration::from_secs(1) / 60;
        check(&video, frame, Duration::from_nanos(1));
        assert!(video[240].keyframe);
        check(&sound, SOUND, SOUND);
        // The sound still belongs to the same moment of the video.
        let end = sound.last().unwrap().time;
        assert!(
            video[419].time - end < Duration::from_millis(330),
            "{end:?}"
        );
    }

    #[test]
    fn a_short_pause_leaves_nothing_out() {
        let seconds = Duration::from_secs_f32;
        let [video, sound] = record(|now| now >= seconds(3.9) && now < seconds(4.5));
        assert_eq!(video.len(), 600);
        check(&sound, SOUND, Duration::ZERO);
    }

    #[test]
    fn can_pause_again_and_from_the_start() {
        let [video, sound] = record(|now| now.as_secs() % 4 < 2);
        check(&video, Duration::from_secs(1) / 60, Duration::from_nanos(1));
        check(&sound, SOUND, SOUND);
        assert!(video.len() < 500, "{}", video.len());
    }
}
