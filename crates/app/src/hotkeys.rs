use anyhow::Context;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use lookback_config::Length;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE,
    PeekMessageW, QS_ALLINPUT, TranslateMessage,
};

/// The longest that [`wait_for_messages`] takes.
const WAIT_MS: u32 = 500;

/// The keys that save clips. They work while a game has the keyboard.
pub struct Hotkeys {
    manager: GlobalHotKeyManager,
    /// Each hotkey and how many seconds it saves.
    hotkeys: Vec<(HotKey, u64)>,
}

impl Hotkeys {
    pub fn new() -> anyhow::Result<Self> {
        Ok(Self {
            manager: GlobalHotKeyManager::new()?,
            hotkeys: Vec::new(),
        })
    }

    /// Asks Windows for the keys of one clip length.
    pub fn add(&mut self, length: &Length) -> anyhow::Result<()> {
        let keys = &length.hotkey;
        let hotkey: HotKey = keys
            .parse()
            .with_context(|| format!("\"{keys}\" is not a valid hotkey"))?;
        self.manager.register(hotkey).with_context(|| {
            format!("{keys} does not work, probably because another program uses it")
        })?;
        self.hotkeys.push((hotkey, length.seconds));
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

    /// The clip lengths whose keys were pressed since the last call.
    pub fn pressed(&self) -> Vec<u64> {
        GlobalHotKeyEvent::receiver()
            .try_iter()
            .filter(|event| event.state == HotKeyState::Pressed)
            .filter_map(|event| {
                let mut hotkeys = self.hotkeys.iter();
                hotkeys.find(|(hotkey, _)| hotkey.id() == event.id)
            })
            .map(|(_, seconds)| *seconds)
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
