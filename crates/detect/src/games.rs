use std::{fs, io, path::Path};

use serde::Deserialize;

const BUILT_IN: &str = include_str!("../games.toml");

const OWN_LIST: &str = r#"# Your own games. Lookback also has a built-in list with many popular games.
# Entries here win over the built-in ones.
#
# To add a game, remove the # signs below and fill in its details. To find the
# program file, right click the game in Task Manager and pick "Go to details".

# [[game]]
# name = "My Game"
# exe = "MyGame.exe"
"#;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not read or create the games list: {0}")]
    Io(#[from] io::Error),

    #[error("there is a mistake in the games list:\n{0}")]
    Invalid(#[from] toml::de::Error),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct List {
    #[serde(default)]
    game: Vec<Game>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Game {
    name: String,
    exe: Names,
    #[serde(default)]
    title: String,
}

/// Lets a list with a single name be written without brackets.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Names {
    One(String),
    Many(Vec<String>),
}

impl Names {
    fn contains(&self, exe: &str) -> bool {
        let names = match self {
            Self::One(name) => std::slice::from_ref(name),
            Self::Many(names) => names,
        };
        names.iter().any(|name| name.eq_ignore_ascii_case(exe))
    }
}

/// The games that can be recognised.
#[derive(Debug)]
pub struct Games(Vec<Game>);

impl Games {
    /// Reads the person's own list at `path`, and adds the built-in one. An
    /// empty list with instructions is created if there is none.
    pub fn load(path: &Path) -> Result<Self, Error> {
        let own = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if let Some(folder) = path.parent() {
                    fs::create_dir_all(folder)?;
                }
                fs::write(path, OWN_LIST)?;
                String::new()
            }
            Err(error) => return Err(error.into()),
        };
        Ok(Self::parse(&own)?)
    }

    /// Adds a game to the person's own list at `path`, and keeps everything
    /// that is there already.
    pub fn add(path: &Path, name: &str, exe: &str) -> Result<(), Error> {
        Self::load(path)?;
        let mut text = fs::read_to_string(path)?;
        if !text.ends_with('\n') {
            text.push('\n');
        }
        let quoted = |text: &str| toml::Value::from(text.trim()).to_string();
        text += &format!(
            "\n[[game]]\nname = {}\nexe = {}\n",
            quoted(name),
            quoted(exe)
        );
        Self::parse(&text)?;
        // In one step, so a crash cannot leave half of the list.
        let unfinished = path.with_extension("toml.part");
        fs::write(&unfinished, text)?;
        Ok(fs::rename(unfinished, path)?)
    }

    fn parse(own: &str) -> Result<Self, toml::de::Error> {
        let mut games = toml::from_str::<List>(own)?.game;
        games.extend(toml::from_str::<List>(BUILT_IN)?.game);
        Ok(Self(games))
    }

    /// The names of all games, sorted.
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = self.0.iter().map(|game| game.name.clone()).collect();
        names.sort_by_key(|name| name.to_lowercase());
        names.dedup();
        names
    }

    /// The name of the game that a window belongs to, if it is a known one.
    pub fn recognise(&self, exe: &str, title: &str) -> Option<&str> {
        let title = title.to_lowercase();
        self.0
            .iter()
            .find(|game| game.exe.contains(exe) && title.contains(&game.title.to_lowercase()))
            .map(|game| game.name.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_games_by_program_and_title() {
        let games = Games::parse("").unwrap();
        for (exe, title, expected) in [
            ("cs2.exe", "Counter-Strike 2", Some("Counter-Strike 2")),
            ("CS2.EXE", "", Some("Counter-Strike 2")),
            ("r5apex_dx12.exe", "Apex", Some("Apex Legends")),
            ("javaw.exe", "Minecraft 1.21", Some("Minecraft")),
            ("javaw.exe", "Some other Java program", None),
            ("notepad.exe", "cs2.exe - Notepad", None),
            ("mycs2.exe", "", None),
        ] {
            assert_eq!(games.recognise(exe, title), expected, "{exe} {title}");
        }
    }

    #[test]
    fn own_games_come_first() {
        let own = "[[game]]\nname = \"CS\"\nexe = \"cs2.exe\"";
        let games = Games::parse(own).unwrap();
        assert_eq!(games.recognise("cs2.exe", ""), Some("CS"));
        assert_eq!(games.recognise("dota2.exe", ""), Some("Dota 2"));
    }

    #[test]
    fn games_can_be_added_to_the_own_list() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("games.toml");
        Games::add(&path, "Say \"hi\"", "Hi.exe").unwrap();
        fs::write(&path, fs::read_to_string(&path).unwrap() + "# mine").unwrap();
        Games::add(&path, " Second ", "second.exe").unwrap();
        let games = Games::load(&path).unwrap();
        assert_eq!(games.recognise("hi.exe", ""), Some("Say \"hi\""));
        assert_eq!(games.recognise("second.exe", ""), Some("Second"));
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(OWN_LIST) && text.contains("\n# mine\n"));
    }

    #[test]
    fn built_in_list_is_sorted() {
        let list: List = toml::from_str(BUILT_IN).unwrap();
        let names = || list.game.iter().map(|game| game.name.to_lowercase());
        assert!(names().is_sorted(), "keep games.toml sorted by name");
        assert!(list.game.iter().all(|game| !game.exe.contains("")));
    }

    #[test]
    fn new_own_list_is_valid() {
        let folder = std::env::temp_dir().join(format!("lookback-games-{}", std::process::id()));
        let path = folder.join("games.toml");
        Games::load(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), OWN_LIST);
        Games::load(&path).unwrap();
        // The example must work once the # signs are gone.
        let example = OWN_LIST
            .lines()
            .skip_while(|line| *line != "# [[game]]")
            .map(|line| line.trim_start_matches("# "))
            .collect::<Vec<_>>()
            .join("\n");
        let games = Games::parse(&example).unwrap();
        assert_eq!(games.recognise("mygame.exe", ""), Some("My Game"));
        fs::remove_dir_all(folder).unwrap();
    }
}
