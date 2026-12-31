//! Turns pressed keys into the text that the settings file uses.

use eframe::egui::{Event, InputState, Key, Modifiers, PointerButton};
use lookback_config::talk_key;

pub enum Pressed {
    Hotkey(String),
    Cancel,
}

/// What was pressed since the last frame, if it can be used.
pub fn pressed(input: &InputState) -> Option<Pressed> {
    input.events.iter().find_map(|event| match event {
        Event::Key {
            key: Key::Escape,
            pressed: true,
            ..
        } => Some(Pressed::Cancel),
        Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } => hotkey(*key, *modifiers).map(Pressed::Hotkey),
        _ => None,
    })
}

/// The name of a key or mouse button that was pressed since the last frame, for
/// talking. These are only watched, so any key will do.
pub fn pressed_to_talk(input: &InputState) -> Option<Pressed> {
    let modifiers = input.modifiers;
    let held = [
        (modifiers.ctrl, "Ctrl"),
        (modifiers.shift, "Shift"),
        (modifiers.alt, "Alt"),
    ];
    let modifier = held.into_iter().find(|(held, _)| *held);
    let key = input.events.iter().find_map(|event| match event {
        Event::Key {
            key: Key::Escape,
            pressed: true,
            ..
        } => Some(Pressed::Cancel),
        Event::Key {
            key, pressed: true, ..
        } => Some(key.name().to_owned())
            .filter(|name| talk_key(name).is_some())
            .map(Pressed::Hotkey),
        Event::PointerButton {
            button,
            pressed: true,
            ..
        } => match button {
            PointerButton::Middle => Some("Middle mouse button"),
            PointerButton::Extra1 => Some("Mouse button 4"),
            PointerButton::Extra2 => Some("Mouse button 5"),
            _ => None,
        }
        .map(|name| Pressed::Hotkey(name.to_owned())),
        _ => None,
    });
    key.or_else(|| modifier.map(|(_, name)| Pressed::Hotkey(name.to_owned())))
}

/// A hotkey is taken away from every other program. So keys that people type
/// with are only allowed together with Ctrl or Alt.
fn hotkey(key: Key, modifiers: Modifiers) -> Option<String> {
    let name = key.name();
    let function_key = name.len() > 1 && name.starts_with('F') && name[1..].parse::<u8>().is_ok();
    let typing_key = name.len() == 1 && name.as_bytes()[0].is_ascii_alphanumeric();
    let other_key = matches!(
        key,
        Key::Insert
            | Key::Delete
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown
            | Key::ArrowUp
            | Key::ArrowDown
            | Key::ArrowLeft
            | Key::ArrowRight
            | Key::Space
    );
    let allowed = function_key || ((typing_key || other_key) && (modifiers.ctrl || modifiers.alt));
    if !allowed {
        return None;
    }
    let mut text = String::new();
    for (held, modifier) in [
        (modifiers.ctrl, "Ctrl+"),
        (modifiers.alt, "Alt+"),
        (modifiers.shift, "Shift+"),
    ] {
        if held {
            text += modifier;
        }
    }
    Some(text + name)
}

#[cfg(test)]
mod tests {
    use global_hotkey::hotkey::HotKey;

    use super::*;

    #[test]
    fn every_key_that_can_be_chosen_works_as_a_hotkey() {
        let mut count = 0;
        for &key in Key::ALL {
            if let Some(text) = hotkey(key, Modifiers::CTRL | Modifiers::SHIFT) {
                assert!(text.parse::<HotKey>().is_ok(), "{text}");
                count += 1;
            }
        }
        assert!(count >= 26 + 10 + 24 + 11, "only {count} keys");
    }

    #[test]
    fn most_keys_can_be_talked_with() {
        let unknown: Vec<_> = Key::ALL
            .iter()
            .map(|key| key.name())
            .filter(|name| talk_key(name).is_none())
            .collect();
        println!("unknown: {unknown:?}");
        assert!(Key::ALL.len() - unknown.len() >= 26 + 10 + 24 + 20);
    }

    #[test]
    fn typing_is_never_blocked() {
        assert_eq!(hotkey(Key::A, Modifiers::NONE), None);
        assert_eq!(hotkey(Key::A, Modifiers::SHIFT), None);
        assert_eq!(hotkey(Key::Space, Modifiers::NONE), None);
        assert_eq!(hotkey(Key::F9, Modifiers::NONE).as_deref(), Some("F9"));
        assert_eq!(hotkey(Key::A, Modifiers::ALT).as_deref(), Some("Alt+A"));
    }
}
