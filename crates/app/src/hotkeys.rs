use anyhow::Context;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use lookback_config::Config;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE,
    PeekMessageW, QS_ALLINPUT, TranslateMessage,
};

/// The longest that [`wait_for_messages`] takes.
const WAIT_MS: u32 = 500;

/// What some keys are for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Save this many seconds.
    Save(u64),
    Session,
    Microphone,
}

/// The keys that Lookback listens to. They work while a game has the keyboard.
pub struct Hotkeys {
    manager: GlobalHotKeyManager,
    hotkeys: Vec<(HotKey, Purpose)>,
}

impl Hotkeys {
    /// Asks Windows for all keys in the settings. Those that do not work go to
    /// `problem`, and the others still work.
    pub fn new(config: &Config, mut problem: impl FnMut(anyhow::Error)) -> anyhow::Result<Self> {
        let mut hotkeys = Self {
            manager: GlobalHotKeyManager::new()?,
            hotkeys: Vec::new(),
        };
        let lengths = config.clip.lengths.iter();
        let all = lengths
            .map(|length| (&length.hotkey, Purpose::Save(length.seconds)))
            .chain([
                (&config.session.hotkey, Purpose::Session),
                (&config.audio.microphone_hotkey, Purpose::Microphone),
            ]);
        for (keys, purpose) in all {
            if !keys.is_empty()
                && let Err(error) = hotkeys.add(keys, purpose)
            {
                problem(error);
            }
        }
        Ok(hotkeys)
    }

    fn add(&mut self, keys: &str, purpose: Purpose) -> anyhow::Result<()> {
        let hotkey: HotKey = keys
            .parse()
            .with_context(|| format!("\"{keys}\" is not a valid hotkey"))?;
        self.manager.register(hotkey).with_context(|| {
            format!("{keys} does not work, probably because another program uses it")
        })?;
        self.hotkeys.push((hotkey, purpose));
        Ok(())
    }

    /// Gives all keys back to Windows.
    pub fn clear(&mut self) {
        for hotkey in self.hotkeys.drain(..) {
            if let Err(error) = self.manager.unregister(hotkey.0) {
                tracing::warn!(%error, "could not give a hotkey back");
            }
        }
    }

    /// The keys that were pressed (true) or let go (false) since the last call.
    pub fn changes(&self) -> Vec<(Purpose, bool)> {
        GlobalHotKeyEvent::receiver()
            .try_iter()
            .filter_map(|event| {
                let mut hotkeys = self.hotkeys.iter();
                let (_, purpose) = hotkeys.find(|(hotkey, _)| hotkey.id() == event.id)?;
                Some((*purpose, event.state == HotKeyState::Pressed))
            })
            .collect()
    }
}

/// Waits a moment, or less if something happens.
///
/// Hotkeys and clicks on the tray icon arrive as window messages, which Windows
/// only delivers to a thread that asks for them.
pub fn wait_for_messages() {
    // SAFETY: `message` is a valid place for Windows to write to.
    unsafe {
        MsgWaitForMultipleObjectsEx(None, WAIT_MS, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        let mut message = MSG::default();
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}
