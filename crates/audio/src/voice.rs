//! Tells apart who somebody is talking to.
//!
//! A game and a chat app get the same sound from the microphone, and Windows
//! does not say which of them sends it on. The keys that people talk with do.

use std::{collections::VecDeque, time::Duration};

use crate::{Block, CHANNELS, timeline::to_frames, timeline::to_time};

/// People let go of the key a little before their last word is over.
const LAST_WORD: Duration = Duration::from_millis(300);

/// When a program hears the microphone. The numbers are Windows' numbers of
/// keys. Without any, it is always heard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Talk {
    Always,
    /// While one of the keys is held.
    Hold(Vec<u16>),
    /// The first press turns it on and the next one off.
    Toggle(Vec<u16>),
    /// The first press turns it off and the next one on.
    Mute(Vec<u16>),
}

/// Which voice to record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Record {
    Both,
    Game,
    Chat,
}

/// How the microphone is recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Voice {
    /// All on one track.
    Together(Talk),
    /// What is said in the game and what is said in voice chat, each on a track
    /// of its own.
    Apart {
        game: Talk,
        chat: Talk,
        record: Record,
        /// Normally a held key wins against a microphone that is just open, so
        /// that a call to the team is not on the voice chat track too. With
        /// this, it is on both, as the friends in voice chat heard it.
        overlap: bool,
    },
}

/// What can be on one track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// All that is recorded of the voice, once.
    All,
    Game,
    Chat,
}

pub const GAME_VOICE: &str = "Microphone: game";
pub const CHAT_VOICE: &str = "Microphone: voice chat";

impl Voice {
    /// The tracks that this needs, and their names.
    pub fn tracks(&self) -> &'static [(Part, &'static str)] {
        const GAME: (Part, &str) = (Part::Game, GAME_VOICE);
        const CHAT: (Part, &str) = (Part::Chat, CHAT_VOICE);
        match self {
            Self::Together(_) => &[(Part::All, "Microphone")],
            Self::Apart { record, .. } => match record {
                Record::Both => &[GAME, CHAT],
                Record::Game => &[GAME],
                Record::Chat => &[CHAT],
            },
        }
    }
}

/// Follows the keys, and remembers for a moment who heard the microphone.
/// Sound arrives later than keys do.
pub struct Listeners<'a> {
    voice: &'a Voice,
    game: Follow<'a>,
    chat: Option<Follow<'a>>,
    /// Who heard it from each moment on.
    history: VecDeque<(Duration, Heard)>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Heard {
    game: bool,
    chat: bool,
}

impl<'a> Listeners<'a> {
    pub fn new(voice: &'a Voice) -> Self {
        let (game, chat) = match voice {
            Voice::Together(talk) => (talk, None),
            Voice::Apart { game, chat, .. } => (game, Some(chat)),
        };
        Self {
            voice,
            game: Follow::new(game),
            chat: chat.map(Follow::new),
            history: VecDeque::new(),
        }
    }

    /// Looks which keys are held. Call this often.
    pub fn look(&mut self, now: Duration, is_held: impl Fn(u16) -> bool) {
        let mut game = self.game.look(now, &is_held);
        let mut chat = self.chat.as_mut().and_then(|c| c.look(now, &is_held));
        if let Voice::Apart {
            record, overlap, ..
        } = self.voice
        {
            if let (Some(g), Some(c), false) = (game, chat, overlap) {
                game = (g >= c).then_some(g);
                chat = (c >= g).then_some(c);
            }
            // Only now, because the key for one also keeps the other clean.
            match record {
                Record::Both => {}
                Record::Game => chat = None,
                Record::Chat => game = None,
            }
        }
        let heard = Heard {
            game: game.is_some(),
            chat: chat.is_some(),
        };
        if self.history.back().is_none_or(|(_, last)| *last != heard) {
            self.history.push_back((now, heard));
        }
    }

    /// Whether this part has any of the block. Blocks must be asked for in
    /// order.
    pub fn heard(&mut self, block: &Block, part: Part) -> bool {
        let frames = (block.samples.len() / CHANNELS) as u64;
        let end = to_time(to_frames(block.time) + frames);
        // What was true before this block does not matter any more.
        while self.history.get(1).is_some_and(|(at, _)| *at <= block.time) {
            self.history.pop_front();
        }
        self.history
            .iter()
            .take_while(|(at, _)| *at < end)
            .any(|(_, heard)| match part {
                Part::All => heard.game || heard.chat,
                Part::Game => heard.game,
                Part::Chat => heard.chat,
            })
    }
}

/// How sure it is that somebody means to talk there. The surer one wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Sure {
    /// The microphone is just open.
    Open,
    TurnedOn,
    Held,
}

struct Follow<'a> {
    talk: &'a Talk,
    was_down: bool,
    presses: usize,
    held_at: Option<Duration>,
}

impl<'a> Follow<'a> {
    fn new(talk: &'a Talk) -> Self {
        Self {
            talk,
            was_down: false,
            presses: 0,
            held_at: None,
        }
    }

    fn look(&mut self, now: Duration, is_held: impl Fn(u16) -> bool) -> Option<Sure> {
        let (Talk::Hold(keys) | Talk::Toggle(keys) | Talk::Mute(keys)) = self.talk else {
            return Some(Sure::Open);
        };
        if keys.is_empty() {
            return Some(Sure::Open);
        }
        let down = keys.iter().any(|&key| is_held(key));
        self.presses += usize::from(down && !self.was_down);
        self.was_down = down;
        if down {
            self.held_at = Some(now);
        }
        let pressed_once = self.presses % 2 == 1;
        match self.talk {
            Talk::Toggle(_) => pressed_once.then_some(Sure::TurnedOn),
            Talk::Mute(_) => (!pressed_once).then_some(Sure::Open),
            _ => self
                .held_at
                .is_some_and(|at| now.saturating_sub(at) < LAST_WORD)
                .then_some(Sure::Held),
        }
    }
}

/// Makes a block louder or quieter, evenly from its start to its end. Sudden
/// changes would be heard as a click.
pub fn fade(block: &Block, from: f32, to: f32) -> Block {
    let frames = (block.samples.len() / CHANNELS) as f32;
    let samples = block.samples.chunks(CHANNELS).enumerate();
    let samples = samples.flat_map(|(i, frame)| {
        let volume = from + (to - from) * i as f32 / frames;
        // Turning into 16 bits makes too loud as loud as possible.
        frame.iter().map(move |&s| (f32::from(s) * volume) as i16)
    });
    Block {
        time: block.time,
        samples: samples.collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BLOCK_FRAMES;

    const V: u16 = 0x56;
    const B: u16 = 0x42;

    const fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    fn apart(game: Talk, chat: Talk) -> Voice {
        Voice::Apart {
            game,
            chat,
            record: Record::Both,
            overlap: false,
        }
    }

    /// Who hears each second, as `g`, `c`, `gc` or `-`, when these keys are held
    /// for the first half of it.
    fn who(voice: &Voice, seconds: &[&[u16]]) -> Vec<&'static str> {
        let mut listeners = Listeners::new(voice);
        let mut result = Vec::new();
        for (second, held) in (0..).zip(seconds) {
            for part in (0..1000).step_by(20) {
                let is_held = |key| part < 500 && held.contains(&key);
                listeners.look(ms(second * 1000 + part), is_held);
            }
            let block = Block {
                time: ms(second * 1000 + 250),
                samples: vec![0; BLOCK_FRAMES * CHANNELS],
            };
            let game = listeners.heard(&block, Part::Game);
            let chat = listeners.heard(&block, Part::Chat);
            assert_eq!(listeners.heard(&block, Part::All), game || chat);
            result.push(match (game, chat) {
                (true, true) => "gc",
                (true, false) => "g",
                (false, true) => "c",
                (false, false) => "-",
            });
        }
        result
    }

    #[test]
    fn a_held_key_wins_against_an_open_microphone() {
        let open_chat = apart(Talk::Hold(vec![V]), Talk::Always);
        assert_eq!(
            who(&open_chat, &[&[], &[V], &[B], &[V]]),
            ["c", "g", "c", "g"]
        );
        let open_game = apart(Talk::Always, Talk::Hold(vec![B]));
        assert_eq!(who(&open_game, &[&[], &[V], &[B]]), ["g", "g", "c"]);
        assert_eq!(who(&apart(Talk::Always, Talk::Always), &[&[]]), ["gc"]);
    }

    #[test]
    fn overlap_keeps_what_friends_in_voice_chat_heard() {
        let voice = Voice::Apart {
            game: Talk::Hold(vec![V]),
            chat: Talk::Always,
            record: Record::Both,
            overlap: true,
        };
        assert_eq!(who(&voice, &[&[], &[V]]), ["c", "gc"]);
    }

    #[test]
    fn two_keys_are_two_places() {
        let voice = apart(Talk::Hold(vec![V]), Talk::Hold(vec![B]));
        let seconds: [&[u16]; 4] = [&[], &[V], &[B], &[V, B]];
        assert_eq!(who(&voice, &seconds), ["-", "g", "c", "gc"]);
    }

    #[test]
    fn a_press_can_turn_it_on_or_off() {
        let voice = apart(Talk::Toggle(vec![V]), Talk::Always);
        let seconds: [&[u16]; 4] = [&[], &[V], &[], &[V]];
        assert_eq!(who(&voice, &seconds), ["c", "g", "g", "c"]);
        let voice = apart(Talk::Hold(vec![V]), Talk::Mute(vec![B]));
        let seconds: [&[u16]; 5] = [&[], &[B], &[], &[V], &[B]];
        assert_eq!(who(&voice, &seconds), ["c", "-", "-", "g", "c"]);
    }

    #[test]
    fn one_of_them_can_be_left_out() {
        let voice = |record| Voice::Apart {
            game: Talk::Hold(vec![V]),
            chat: Talk::Always,
            record,
            overlap: false,
        };
        assert_eq!(who(&voice(Record::Game), &[&[], &[V]]), ["-", "g"]);
        assert_eq!(who(&voice(Record::Chat), &[&[], &[V]]), ["c", "-"]);
        assert_eq!(voice(Record::Chat).tracks(), [(Part::Chat, CHAT_VOICE)]);
    }

    #[test]
    fn a_key_without_a_name_yet_leaves_nothing_out() {
        for talk in [Talk::Hold(vec![]), Talk::Toggle(vec![]), Talk::Mute(vec![])] {
            assert_eq!(who(&Voice::Together(talk), &[&[], &[V]]), ["g", "g"]);
        }
    }

    #[test]
    fn the_last_word_is_kept_and_late_sound_finds_its_moment() {
        let voice = Voice::Together(Talk::Hold(vec![V]));
        let mut listeners = Listeners::new(&voice);
        // Held from 1.0 to 1.2 seconds, and only then the sound arrives.
        for now in (0..3000).step_by(20) {
            listeners.look(ms(now), |_| (1000..1200).contains(&now));
        }
        let mut on = Vec::new();
        for time in (0..3000).step_by(50) {
            let block = Block {
                time: ms(time),
                samples: vec![0; BLOCK_FRAMES * CHANNELS],
            };
            if listeners.heard(&block, Part::All) {
                on.push(time);
            }
        }
        assert_eq!((on[0], on[on.len() - 1]), (1000, 1450));
    }

    #[test]
    fn volume_changes_evenly_and_never_wraps_around() {
        let block = |samples: &[i16]| Block {
            time: ms(0),
            samples: samples.to_vec(),
        };
        let sound = block(&[100, -100, 20_000, i16::MIN]);
        assert_eq!(fade(&sound, 1.0, 1.0), sound);
        assert_eq!(fade(&sound, 0.0, 0.0), block(&[0; 4]));
        assert_eq!(
            fade(&sound, 4.0, 4.0),
            block(&[400, -400, i16::MAX, i16::MIN])
        );
        assert_eq!(
            fade(&block(&[100; 8]), 0.0, 1.0),
            block(&[0, 0, 25, 25, 50, 50, 75, 75])
        );
    }
}
