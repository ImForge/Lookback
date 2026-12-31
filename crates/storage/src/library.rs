use std::{
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{Error, Result, Rules, Stored, decide};

/// What is stored next to each clip, in a small file with the same name that
/// ends in `.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Details {
    /// The game or window that was recorded.
    pub title: String,
    /// Milliseconds since 1970.
    pub saved_at: u64,
    pub length_seconds: f32,
    /// Never deleted to make room.
    #[serde(default)]
    pub favorite: bool,
    /// The cloud that this clip still has to go to. It is on this PC only until
    /// then, and nothing but a complete upload may delete it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upload_to: Option<String>,
}

/// A video in the clips folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    pub path: PathBuf,
    pub bytes: u64,
    /// `None` for videos that Lookback did not make. Those count towards the
    /// limit but are never deleted.
    pub details: Option<Details>,
}

impl Clip {
    /// The video and the small file that belongs to it.
    pub fn files(&self) -> Vec<PathBuf> {
        let details = details_path(&self.path);
        let mut files = vec![self.path.clone()];
        if self.details.is_some() || details.exists() {
            files.push(details);
        }
        files
    }

    /// The cloud that this clip still has to go to.
    pub fn upload_to(&self) -> Option<&str> {
        self.details.as_ref()?.upload_to.as_deref()
    }

    fn stored(&self) -> Stored {
        Stored {
            bytes: self.bytes,
            saved_at: self.details.as_ref().map_or(0, |d| d.saved_at),
            protected: self
                .details
                .as_ref()
                .is_none_or(|d| d.favorite || d.upload_to.is_some()),
        }
    }
}

/// A recording that is written while it goes on. Until it is complete, it has
/// another ending, so that nobody takes it for a clip.
#[derive(Debug)]
pub struct LongClip {
    path: PathBuf,
    details: Details,
    /// The most that it may take.
    pub max_bytes: u64,
}

impl LongClip {
    /// The file to write to.
    pub fn unfinished(&self) -> PathBuf {
        unfinished_path(&self.path)
    }
}

/// Less room than this is not worth starting a long recording for.
const LEAST_ROOM: u64 = 100_000_000;

/// The folder with saved clips.
pub struct Library {
    folder: PathBuf,
    rules: Rules,
}

impl Library {
    /// Opens the folder, and creates it if needed.
    pub fn open(folder: PathBuf, rules: Rules) -> Result<Self> {
        fs::create_dir_all(&folder)?;
        Ok(Self { folder, rules })
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn rules(&self) -> &Rules {
        &self.rules
    }

    /// All clips, oldest first. Looks in the folder and the folders inside it.
    pub fn clips(&self) -> Result<Vec<Clip>> {
        let mut clips = Vec::new();
        for entry in self.files()? {
            clips.extend(read_clip(&entry)?);
        }
        clips.sort_by_key(|clip| clip.stored().saved_at);
        Ok(clips)
    }

    /// Every file in the folder and the folders inside it.
    fn files(&self) -> io::Result<Vec<fs::DirEntry>> {
        let mut files = Vec::new();
        for entry in fs::read_dir(&self.folder)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                for entry in fs::read_dir(entry.path())? {
                    files.push(entry?);
                }
            } else {
                files.push(entry);
            }
        }
        Ok(files)
    }

    /// Recordings that are not complete, and how much they take.
    fn unfinished(&self) -> io::Result<Vec<(PathBuf, u64)>> {
        let files = self.files()?.into_iter();
        files
            .filter(|file| file.path().extension().is_some_and(|e| e == UNFINISHED))
            .map(|file| Ok((file.path(), file.metadata()?.len())))
            .collect()
    }

    /// What counts towards the limit. A recording that still goes on is never
    /// deleted.
    fn stored(&self, clips: &[Clip]) -> io::Result<Vec<Stored>> {
        let unfinished = self.unfinished()?.into_iter().map(|(_, bytes)| Stored {
            bytes,
            saved_at: u64::MAX,
            protected: true,
        });
        Ok(clips.iter().map(Clip::stored).chain(unfinished).collect())
    }

    /// The rules for a new clip, and what counts towards the limit with it.
    ///
    /// A clip that leaves again soon must not push out clips that stay, or be
    /// refused because of them. So only others that wait count.
    fn rules_for(&self, new: &Details, clips: &[Clip]) -> io::Result<(Rules, Vec<Stored>)> {
        if new.upload_to.is_none() {
            return Ok((self.rules, self.stored(clips)?));
        }
        let waiting = clips.iter().filter(|clip| clip.upload_to().is_some());
        let waiting: Vec<_> = waiting.cloned().collect();
        let rules = Rules {
            overwrite_oldest: false,
            ..self.rules
        };
        Ok((rules, self.stored(&waiting)?))
    }

    /// Prepares a recording that will be written while it goes on. It may take
    /// all the room that is left. Nothing is deleted to make more.
    pub fn start_long(&self, name: &str, details: Details) -> Result<LongClip> {
        let (rules, stored) = self.rules_for(&details, &self.clips()?)?;
        let free = fs4::available_space(&self.folder)?;
        let rules = Rules {
            overwrite_oldest: false,
            ..rules
        };
        decide(&rules, &stored, free, LEAST_ROOM)?;
        let used: u64 = stored.iter().map(|stored| stored.bytes).sum();
        let folder = self.folder.join(file_name(&details.title));
        fs::create_dir_all(&folder)?;
        let path = free_path(&folder, name);
        write_details(&path, &details)?;
        Ok(LongClip {
            path,
            details,
            max_bytes: (rules.max_bytes - used).min(free - rules.min_free_bytes),
        })
    }

    /// Makes a complete recording a clip. Returns it, and whether to warn that
    /// storage is filling up.
    pub fn finish_long(&self, long: LongClip, length_seconds: f32) -> Result<(Clip, bool)> {
        let mut details = long.details;
        details.length_seconds = length_seconds;
        write_details(&long.path, &details)?;
        fs::rename(unfinished_path(&long.path), &long.path)?;
        let clip = Clip {
            bytes: fs::metadata(&long.path)?.len(),
            path: long.path,
            details: Some(details),
        };
        let clips = self.clips()?;
        // The same clips as for the limit.
        let counts = |other: &&Clip| clip.upload_to().is_none() || other.upload_to().is_some();
        let used: u64 = clips.iter().filter(counts).map(|clip| clip.bytes).sum();
        let level = u128::from(self.rules.max_bytes) * u128::from(self.rules.warn_at_percent);
        let reached = |used: u64| u128::from(used) * 100 >= level;
        Ok((clip.clone(), reached(used) && !reached(used - clip.bytes)))
    }

    /// Forgets a recording that has nothing in it.
    pub fn drop_long(&self, long: &LongClip) {
        let _ = fs::remove_file(long.unfinished());
        let _ = fs::remove_file(details_path(&long.path));
    }

    /// Looks for recordings that were cut short by a crash. `repair` makes such
    /// a file complete and returns its length in seconds, or `None` if that is
    /// not possible. Returns the clips that were saved this way.
    pub fn recover_long(&self, repair: impl Fn(&Path) -> Option<f32>) -> Result<Vec<Clip>> {
        let mut clips = Vec::new();
        for (unfinished, _) in self.unfinished()? {
            let path = unfinished.with_extension("");
            let details = fs::read(details_path(&path))
                .ok()
                .and_then(|json| serde_json::from_slice(&json).ok());
            // Without details, it is not ours to change.
            let Some(details) = details else { continue };
            if let Some(length) = repair(&unfinished) {
                let long = LongClip {
                    path,
                    details,
                    max_bytes: 0,
                };
                clips.push(self.finish_long(long, length)?.0);
            }
        }
        Ok(clips)
    }

    /// Saves a clip if the rules allow it.
    ///
    /// It goes in a folder named after its title, such as the game.
    /// `max_bytes` is the most that `write` will write. The clip gets its real
    /// name only once it is complete, and old clips are deleted only after
    /// that, so a failure at any point loses nothing.
    ///
    /// Returns the clip, and whether to warn that storage is filling up.
    pub fn save<E>(
        &self,
        name: &str,
        details: Details,
        max_bytes: u64,
        write: impl FnOnce(&Path) -> std::result::Result<(), E>,
    ) -> Result<(Clip, bool)>
    where
        E: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        let clips = self.clips()?;
        let (rules, stored) = self.rules_for(&details, &clips)?;
        let free = fs4::available_space(&self.folder)?;
        let plan = decide(&rules, &stored, free, max_bytes)?;

        let folder = self.folder.join(file_name(&details.title));
        fs::create_dir_all(&folder)?;
        let path = free_path(&folder, name);
        let unfinished = path.with_extension("mp4.part");
        let finish = || {
            write(&unfinished).map_err(|error| Error::Write(error.into()))?;
            // The details go first: a clip without them counts as not ours.
            write_details(&path, &details)?;
            fs::rename(&unfinished, &path)?;
            Ok(fs::metadata(&path)?.len())
        };
        let bytes = finish().inspect_err(|_: &Error| {
            let _ = fs::remove_file(&unfinished);
            let _ = fs::remove_file(details_path(&path));
        })?;

        for clip in plan.delete.into_iter().map(|i| &clips[i]) {
            match delete(clip) {
                Ok(()) => tracing::info!(path = %clip.path.display(), "deleted to make room"),
                // For example because it is open in a video player.
                Err(error) => {
                    tracing::warn!(path = %clip.path.display(), %error, "could not delete");
                }
            }
        }
        let clip = Clip {
            path,
            bytes,
            details: Some(details),
        };
        Ok((clip, plan.warn))
    }

    /// Writes what will replace `clip`, next to it. Pass the returned file to
    /// [`finish_replacement`](Self::finish_replacement) once the old one is
    /// gone. Until then nothing changes.
    pub fn write_replacement<E>(
        &self,
        clip: &Clip,
        write: impl FnOnce(&Path) -> std::result::Result<(), E>,
    ) -> Result<PathBuf>
    where
        E: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        let unfinished = clip.path.with_extension("mp4.part");
        match write(&unfinished) {
            Ok(()) => Ok(unfinished),
            Err(error) => {
                let _ = fs::remove_file(&unfinished);
                Err(Error::Write(error.into()))
            }
        }
    }

    /// Gives a replacement the name and the details of the clip that it
    /// replaces.
    pub fn finish_replacement(&self, new: &Path, old: &Clip, length_seconds: f32) -> Result<()> {
        if let Some(details) = &old.details {
            let details = Details {
                length_seconds,
                ..details.clone()
            };
            write_details(&old.path, &details)?;
        }
        Ok(fs::rename(new, &old.path)?)
    }

    /// Marks or unmarks the newest clip as a favorite, and returns it.
    pub fn set_newest_favorite(&self, favorite: bool) -> Result<Option<Clip>> {
        let newest = self
            .clips()?
            .into_iter()
            .rev()
            .find(|clip| clip.details.is_some());
        let Some(mut clip) = newest else {
            return Ok(None);
        };
        self.set_favorite(&mut clip, favorite)?;
        Ok(Some(clip))
    }

    /// Marks or unmarks a clip. Videos that Lookback did not make cannot be
    /// favorites, and do not need to be: they are never deleted.
    pub fn set_favorite(&self, clip: &mut Clip, favorite: bool) -> Result<()> {
        if let Some(details) = &mut clip.details {
            details.favorite = favorite;
            write_details(&clip.path, details)?;
        }
        Ok(())
    }

    /// Clips that still have to go to a cloud, oldest first.
    pub fn waiting(&self) -> Result<Vec<Clip>> {
        let mut clips = self.clips()?;
        clips.retain(|clip| clip.upload_to().is_some());
        Ok(clips)
    }

    /// Lets a clip stay on this PC instead of going to a cloud.
    pub fn keep_here(&self, clip: &mut Clip) -> Result<()> {
        if let Some(details) = &mut clip.details {
            details.upload_to = None;
            write_details(&clip.path, details)?;
        }
        Ok(())
    }

    /// Deletes a clip whose upload is complete. Returns false if it stays,
    /// because the person changed it or decided to keep it meanwhile.
    pub fn finish_upload(&self, uploaded: &Clip) -> Result<bool> {
        let clips = self.clips()?;
        let now = clips.iter().find(|clip| clip.path == uploaded.path);
        let same =
            |now: &&Clip| now.bytes == uploaded.bytes && now.upload_to() == uploaded.upload_to();
        let Some(clip) = now.filter(same).filter(|clip| clip.upload_to().is_some()) else {
            return Ok(false);
        };
        delete(clip)?;
        // The folder of the game, if nothing else is in it.
        if let Some(folder) = clip.path.parent().filter(|folder| *folder != self.folder) {
            let _ = fs::remove_dir(folder);
        }
        Ok(true)
    }

    /// Gives a clip another file name, without `.mp4`. Adds a number if there
    /// is one with that name already.
    pub fn rename(&self, clip: &mut Clip, name: &str) -> Result<()> {
        let name = file_name(name);
        if clip
            .path
            .file_stem()
            .is_some_and(|old| old == name.as_str())
        {
            return Ok(());
        }
        let folder = clip.path.parent().unwrap_or(&self.folder);
        let path = free_path(folder, &name);
        // The details go first: a clip without them counts as not ours.
        if let Some(details) = &clip.details {
            write_details(&path, details)?;
        }
        if let Err(error) = fs::rename(&clip.path, &path) {
            let _ = fs::remove_file(details_path(&path));
            return Err(error.into());
        }
        let _ = fs::remove_file(details_path(&clip.path));
        clip.path = path;
        Ok(())
    }
}

fn read_clip(entry: &fs::DirEntry) -> Result<Option<Clip>> {
    let path = entry.path();
    let is_video = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("mp4"));
    if !is_video || !entry.file_type()?.is_file() {
        return Ok(None);
    }
    // Damaged details count as none, which protects the clip.
    let details = fs::read(details_path(&path))
        .ok()
        .and_then(|json| serde_json::from_slice(&json).ok());
    Ok(Some(Clip {
        bytes: entry.metadata()?.len(),
        path,
        details,
    }))
}

/// The ending of recordings that still go on, after `.mp4`.
const UNFINISHED: &str = "recording";

fn unfinished_path(clip: &Path) -> PathBuf {
    clip.with_extension(format!("mp4.{UNFINISHED}"))
}

fn details_path(clip: &Path) -> PathBuf {
    clip.with_extension("json")
}

/// Replaces the details in one step, so a crash cannot leave half a file.
fn write_details(clip: &Path, details: &Details) -> io::Result<()> {
    let path = details_path(clip);
    let unfinished = path.with_extension("json.part");
    fs::write(&unfinished, serde_json::to_vec_pretty(details)?)?;
    fs::rename(unfinished, path)
}

fn delete(clip: &Clip) -> io::Result<()> {
    fs::remove_file(&clip.path)?;
    match fs::remove_file(details_path(&clip.path)) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Changes any text into something Windows accepts as a name for a file or
/// folder.
fn file_name(title: &str) -> String {
    let allowed = |c: char| !c.is_control() && !r#"<>:"/\|?*"#.contains(c);
    let clean: String = title
        .chars()
        .map(|c| if allowed(c) { c } else { ' ' })
        .take(80)
        .collect();
    let words: Vec<&str> = clean.split_whitespace().collect();
    let name = words.join(" ");
    // Names cannot end in a dot, and a leading one hides or escapes folders.
    let name = name.trim_matches(['.', ' ']);

    // Windows still reserves a few names from the 1980s for devices.
    let base = name.split('.').next().unwrap_or_default().trim();
    let device = |prefix: &str| {
        base.get(..3)
            .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
            && base.len() == 4
            && base.ends_with(|c: char| c.is_ascii_digit())
    };
    let reserved = ["con", "prn", "aux", "nul"]
        .iter()
        .any(|word| base.eq_ignore_ascii_case(word))
        || device("com")
        || device("lpt");

    match name {
        "" => "Other".to_owned(),
        _ if reserved => format!("{name} clips"),
        _ => name.to_owned(),
    }
}

/// Adds a number if the name is taken.
fn free_path(folder: &Path, name: &str) -> PathBuf {
    let first = folder.join(format!("{name}.mp4"));
    let others = (2..).map(|n| folder.join(format!("{name} ({n}).mp4")));
    std::iter::once(first)
        .chain(others)
        .find(|path| !path.exists() && !unfinished_path(path).exists())
        .expect("the list of names never ends")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_safe() {
        for (title, expected) in [
            ("Baldur's Gate 3", "Baldur's Gate 3"),
            ("NieR:Automata™", "NieR Automata™"),
            ("a/b\\c - Notepad", "a b c - Notepad"),
            ("..", "Other"),
            ("../../Windows", "Windows"),
            ("Vampire Survivors.", "Vampire Survivors"),
            ("", "Other"),
            ("Con", "Con clips"),
            ("com1.txt", "com1.txt clips"),
            ("Control", "Control"),
        ] {
            assert_eq!(file_name(title), expected);
        }
    }
}
