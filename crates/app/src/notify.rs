//! Tells the person what happened while they look at something else.

use std::{fmt::Write, path::Path};

use lookback_config::Notifications;
use windows::{
    Data::Xml::Dom::XmlDocument,
    UI::Notifications::{ToastNotification, ToastNotificationManager},
    Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT},
    core::{HSTRING, PCWSTR},
};
use windows_registry::CURRENT_USER;

/// Windows shows notifications only for programs it knows by a name like this.
const APP_ID: &str = "ImForge.Lookback";

static SAVED: &[u8] = include_bytes!("../assets/saved.wav");
static PROBLEM: &[u8] = include_bytes!("../assets/problem.wav");

/// Tells Windows the name to show above notifications.
pub fn set_up() {
    let result = CURRENT_USER
        .create(format!(r"Software\Classes\AppUserModelId\{APP_ID}"))
        .and_then(|key| key.set_string("DisplayName", "Lookback"));
    if let Err(error) = result {
        tracing::warn!(%error, "notifications may not work");
    }
}

/// Clicking the notification plays the clip. `None` for a clip that is on its
/// way to a cloud, and may be gone from this PC by then.
pub fn saved(settings: &Notifications, title: &str, text: &str, clip: Option<&Path>) {
    let address = clip.map(file_address);
    tell(settings, SAVED, title, text, address.as_deref());
}

/// Clicking the notification opens the web page. Without a sound, because there
/// was one when the clip was saved.
pub fn uploaded(settings: &Notifications, title: &str, text: &str, page: Option<&str>) {
    let settings = Notifications {
        sound: false,
        ..settings.clone()
    };
    // The address comes from the internet, so only let it be a web page.
    let page = page.filter(|page| page.starts_with("https://"));
    tell(&settings, SAVED, title, text, page);
}

pub fn problem(settings: &Notifications, title: &str, text: &str) {
    tracing::warn!("{title}: {text}");
    tell(settings, PROBLEM, title, text, None);
}

/// Without a sound, because it would end up in clips.
pub fn quietly(settings: &Notifications, title: &str, text: &str) {
    let settings = Notifications {
        sound: false,
        ..settings.clone()
    };
    tell(&settings, SAVED, title, text, None);
}

fn tell(
    settings: &Notifications,
    sound: &'static [u8],
    title: &str,
    text: &str,
    open: Option<&str>,
) {
    if settings.sound {
        // SAFETY: with SND_MEMORY, the pointer is to a WAV file in memory. It
        // must stay valid while the sound plays, and this one always does.
        let played = unsafe {
            PlaySoundW(
                PCWSTR(sound.as_ptr().cast()),
                None,
                SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
            )
        };
        if !played.as_bool() {
            tracing::warn!("could not play a sound");
        }
    }
    if settings.show
        && let Err(error) = show(title, text, open)
    {
        tracing::warn!(%error, "could not show a notification");
    }
}

fn show(title: &str, text: &str, open: Option<&str>) -> windows::core::Result<()> {
    let document = XmlDocument::new()?;
    document.LoadXml(&HSTRING::from(content(title, text, open)))?;
    let toast = ToastNotification::CreateToastNotification(&document)?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?.Show(&toast)
}

fn content(title: &str, text: &str, open: Option<&str>) -> String {
    let launch = open.map_or_else(String::new, |address| {
        let address = escape(address);
        format!(r#" activationType="protocol" launch="{address}""#)
    });
    format!(
        r#"<toast{launch}><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual><audio silent="true"/></toast>"#,
        escape(title),
        escape(text)
    )
}

fn escape(text: &str) -> String {
    text.chars()
        // XML has no way to write these.
        .filter(|c| !c.is_control() || *c == '\n')
        .fold(String::new(), |mut out, c| {
            match c {
                '&' => out += "&amp;",
                '<' => out += "&lt;",
                '>' => out += "&gt;",
                '"' => out += "&quot;",
                c => out.push(c),
            }
            out
        })
}

/// `C:\My clips\a.mp4` becomes `file:///C:/My%20clips/a.mp4`.
fn file_address(path: &Path) -> String {
    let path = path.to_string_lossy().replace('\\', "/");
    // Network folders already start with two slashes.
    let start = if path.starts_with("//") {
        "file:"
    } else {
        "file:///"
    };
    path.bytes().fold(start.to_owned(), |mut out, byte| {
        if byte.is_ascii_alphanumeric() || b"/:-_.()".contains(&byte) {
            out.push(byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_title_gives_valid_xml() {
        for title in [
            "Baldur's Gate 3",
            "<b>&\"quoted\"",
            "a\u{0}b\u{1b}",
            "日本 🎮",
        ] {
            let path = Path::new(r"C:\My & clips\100% <1>.mp4");
            let text = content(title, "Saved", Some(&file_address(path)));
            let document = XmlDocument::new().unwrap();
            document.LoadXml(&HSTRING::from(&text)).expect(&text);
        }
    }

    #[test]
    fn addresses_open_the_right_file() {
        for (path, expected) in [
            (r"C:\My clips\a 1.mp4", "file:///C:/My%20clips/a%201.mp4"),
            (r"C:\100%#1.mp4", "file:///C:/100%25%231.mp4"),
            (r"\\nas\clips\é.mp4", "file://nas/clips/%C3%A9.mp4"),
        ] {
            assert_eq!(file_address(Path::new(path)), expected);
        }
    }
}
