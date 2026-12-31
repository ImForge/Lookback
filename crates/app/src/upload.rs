//! Brings clips to Google Drive or OneDrive in the background.
//!
//! What still has to go is written in the details of each clip, so nothing is
//! forgotten when Lookback or the PC stops. A clip leaves this PC only after
//! the service confirmed that all of it arrived.

use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    thread,
    time::{Duration, Instant},
};

use lookback_cloud::{Account, Error, Unfinished, Uploaded};
use lookback_config::{Cloud, Config};
use lookback_storage::{Clip, Library};
use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

use crate::{account, files::Files, library, session::destination};

/// How often to look for clips that another program saved, such as the window
/// after cutting one.
const LOOK_EVERY: Duration = Duration::from_secs(60);

/// How soon to look again while a clip waits for something, such as the person
/// to sign in.
const LOOK_SOON: Duration = Duration::from_secs(5);

/// How long to wait after the internet did not work. It gets longer each time.
const FIRST_RETRY: Duration = Duration::from_secs(10);
const LAST_RETRY: Duration = Duration::from_secs(300);

/// How long to leave one clip alone after a problem that is only about it.
const SKIP: Duration = Duration::from_secs(600);

/// What the thread needs to know.
struct Order {
    config: Config,
    playing: bool,
}

impl Order {
    fn must_wait(&self) -> bool {
        self.playing && self.config.storage.upload_after_game
    }
}

/// Something to tell the person.
pub enum News {
    Uploaded {
        cloud: Cloud,
        name: String,
        link: Option<String>,
    },
    Problem {
        title: String,
        text: String,
    },
}

/// The thread that uploads. It ends together with Lookback.
pub struct Uploader {
    orders: Sender<Order>,
    news: Receiver<News>,
}

impl Uploader {
    pub fn start(files: &Files) -> Self {
        let (orders, receive) = channel();
        let (tell, news) = channel();
        let files = files.clone();
        thread::spawn(move || {
            let mut work = Work::new(files, tell);
            work.run(&receive);
        });
        Self { orders, news }
    }

    /// Call this after a clip was saved, and when anything here changed.
    pub fn follow(&self, config: &Config, playing: bool) {
        let config = config.clone();
        let _ = self.orders.send(Order { config, playing });
    }

    pub fn news(&self) -> impl Iterator<Item = News> {
        self.news.try_iter()
    }
}

struct Work {
    files: Files,
    tell: Sender<News>,
    accounts: HashMap<Cloud, Account>,
    /// Uploads that stopped halfway.
    unfinished: HashMap<PathBuf, Unfinished>,
    /// Clips to leave alone until then.
    skip: HashMap<PathBuf, Instant>,
    /// Clips that arrived, but could not be deleted here yet.
    arrived: Vec<PathBuf>,
    /// Problems the person heard about, to say each only once.
    told: Vec<(Cloud, Error)>,
    /// How often in a row a service could not be reached.
    failures: u32,
}

impl Work {
    fn new(files: Files, tell: Sender<News>) -> Self {
        let accounts = Cloud::ALL.into_iter();
        let accounts = accounts.filter_map(|c| Some((c, account::account(&files, c)?)));
        Self {
            accounts: accounts.collect(),
            files,
            tell,
            unfinished: HashMap::new(),
            skip: HashMap::new(),
            arrived: Vec::new(),
            told: Vec::new(),
            failures: 0,
        }
    }

    fn run(&mut self, orders: &Receiver<Order>) {
        self.show(None, 0.0, "");
        let Ok(mut order) = orders.recv() else {
            return;
        };
        loop {
            let wait = self.work(&mut order, orders);
            match orders.recv_timeout(wait) {
                Ok(new) => order = orders.try_iter().last().unwrap_or(new),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// Uploads one clip, if there is one. Returns how long to wait before
    /// calling this again.
    fn work(&mut self, order: &mut Order, orders: &Receiver<Order>) -> Duration {
        let library = library::open(&order.config);
        let waiting = library.and_then(|library| Ok((library.waiting()?, library)));
        let (waiting, library) = match waiting {
            Ok(found) => found,
            Err(error) => {
                tracing::warn!("could not look for clips to upload: {error:#}");
                return LOOK_EVERY;
            }
        };
        if waiting.is_empty() {
            self.show(None, 0.0, "");
            return LOOK_EVERY;
        }
        if order.must_wait() {
            self.show(None, 0.0, "Uploads wait until you close the game.");
            return LOOK_EVERY;
        }
        self.skip.retain(|_, until| *until > Instant::now());
        let next = waiting.iter().find_map(|clip| {
            let cloud = destination(clip)?;
            let ready = account::is_signed_in(&self.files, cloud);
            (ready && !self.skip.contains_key(&clip.path)).then_some((clip, cloud))
        });
        let Some((clip, cloud)) = next else {
            let cloud = waiting.iter().filter_map(destination);
            let mut signed_out = cloud.filter(|c| !account::is_signed_in(&self.files, *c));
            if let Some(cloud) = signed_out.next() {
                let text = format!("Clips wait here until you sign in to {}.", cloud.name());
                self.show(None, 0.0, &text);
            }
            return LOOK_SOON;
        };
        let mut file = match open(&clip.path) {
            Ok(file) => file,
            Err(error) => {
                // For example because it is being cut. That will not take long.
                tracing::info!(path = %clip.path.display(), %error, "not uploaded yet");
                self.skip
                    .insert(clip.path.clone(), Instant::now() + LOOK_EVERY);
                return LOOK_SOON;
            }
        };
        let result = self.upload(clip, &mut file, cloud, order, orders);
        // Our own hold on it would keep the clip from being deleted.
        drop(file);
        self.finish(clip, cloud, result, &library)
    }

    fn upload(
        &mut self,
        clip: &Clip,
        file: &mut File,
        cloud: Cloud,
        order: &mut Order,
        orders: &Receiver<Order>,
    ) -> Result<Uploaded, Error> {
        // The folder has the name of the game, without what files cannot have.
        let game = clip.path.parent().and_then(Path::file_name);
        let game = game.unwrap_or_default().to_string_lossy();
        let name = clip.path.file_name().unwrap_or_default().to_string_lossy();
        let mut unfinished = self.unfinished.remove(&clip.path);
        let account = self.accounts.get_mut(&cloud).ok_or(Error::SignInNeeded)?;
        let uploads = self.files.uploads();
        let mut shown = Instant::now();
        write_status(&uploads, Some(&clip.path), 0.0, "");
        let mut progress = |part: f32| {
            if shown.elapsed() > Duration::from_secs(1) {
                shown = Instant::now();
                write_status(&uploads, Some(&clip.path), part, "");
            }
            if let Some(new) = orders.try_iter().last() {
                *order = new;
            }
            !order.must_wait()
        };
        let result = account.upload(file, &game, &name, &mut unfinished, &mut progress);
        if let Some(unfinished) = unfinished {
            self.unfinished.insert(clip.path.clone(), unfinished);
        }
        result
    }

    /// Returns how long to wait before the next clip.
    fn finish(
        &mut self,
        clip: &Clip,
        cloud: Cloud,
        result: Result<Uploaded, Error>,
        library: &Library,
    ) -> Duration {
        let name = clip.path.file_stem().unwrap_or_default();
        let name = name.to_string_lossy().into_owned();
        let error = match result {
            Ok(uploaded) => {
                self.failures = 0;
                self.told.retain(|(about, _)| *about != cloud);
                self.arrived(clip, cloud, name, uploaded, library);
                return Duration::ZERO;
            }
            // A game started. The loop finds out what to do.
            Err(Error::Stopped) => return Duration::ZERO,
            Err(error) => error,
        };
        tracing::warn!(cloud = cloud.name(), clip = name, "not uploaded: {error}");
        let place = cloud.name();
        let (title, text, wait) = match &error {
            Error::Unreachable(_) => {
                let wait = FIRST_RETRY * 2_u32.pow(self.failures.min(5));
                self.failures += 1;
                let text = format!("{place} cannot be reached. Lookback tries again soon.");
                self.show(None, 0.0, &text);
                // Nothing is lost and nothing needs to be done, so do not
                // disturb anyone.
                return wait.min(LAST_RETRY);
            }
            Error::SignInNeeded => (
                format!("Sign in to {place} again"),
                "Open Lookback and go to Storage. Your clips wait on this PC until then."
                    .to_owned(),
                LOOK_SOON,
            ),
            Error::Full => (
                format!("Your {place} is full"),
                "Clips stay on this PC until there is room again.".to_owned(),
                LAST_RETRY,
            ),
            Error::Refused(why) => {
                self.skip.insert(clip.path.clone(), Instant::now() + SKIP);
                let text = format!("It stays on this PC for now. {why}");
                (format!("{name} was not uploaded"), text, Duration::ZERO)
            }
            Error::Stopped => unreachable!("handled above"),
        };
        self.show(None, 0.0, &format!("{title}. {text}"));
        if !self.told.contains(&(cloud, error.clone())) {
            self.told.push((cloud, error));
            let _ = self.tell.send(News::Problem { title, text });
        }
        wait
    }

    fn arrived(
        &mut self,
        clip: &Clip,
        cloud: Cloud,
        name: String,
        uploaded: Uploaded,
        library: &Library,
    ) {
        if let Err(error) = fs::write(self.files.cloud_folder(cloud), &uploaded.folder) {
            tracing::warn!(%error, "the window cannot open the folder in {}", cloud.name());
        }
        let first = !self.arrived.contains(&clip.path);
        match library.finish_upload(clip) {
            Ok(deleted) => {
                self.arrived.retain(|path| *path != clip.path);
                tracing::info!(clip = name, deleted, "uploaded to {}", cloud.name());
            }
            Err(error) => {
                // For example because it is open in a video player. The next
                // try finds that it was uploaded already.
                tracing::warn!(clip = name, %error, "uploaded, but could not delete it here");
                self.skip
                    .insert(clip.path.clone(), Instant::now() + LOOK_EVERY);
                if first {
                    self.arrived.push(clip.path.clone());
                }
            }
        }
        if first {
            let link = uploaded.link;
            let _ = self.tell.send(News::Uploaded { cloud, name, link });
        }
    }

    fn show(&self, clip: Option<&Path>, part: f32, text: &str) {
        write_status(&self.files.uploads(), clip, part, text);
    }
}

/// Opens a clip so that nobody can change, rename or delete it meanwhile.
fn open(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).share_mode(FILE_SHARE_READ.0).open(path)
}

/// Tells the window what is going on.
fn write_status(file: &Path, clip: Option<&Path>, part: f32, text: &str) {
    let status = serde_json::json!({
        "clip": clip.map(Path::to_string_lossy),
        "part": part,
        "text": text,
    });
    let status = status.to_string();
    // Most of the time, nothing changes.
    if fs::read_to_string(file).is_ok_and(|old| old == status) {
        return;
    }
    if let Err(error) = fs::write(file, status) {
        tracing::warn!(%error, "the window may show old uploads");
    }
}

#[cfg(test)]
mod tests {
    use lookback_storage::Details;
    use tempfile::TempDir;

    use super::*;
    use crate::files::Kind;

    /// A folder with one clip that waits for Google Drive.
    fn work() -> (TempDir, Work, Receiver<News>, Library, Clip) {
        let folder = tempfile::tempdir().unwrap();
        let config = folder.path().join("config.toml");
        let files = Files::next_to(&config, Kind::Chosen).unwrap();
        let mut config = files.load_config().unwrap();
        config.storage.folder = folder.path().join("clips");
        config.storage.min_free_disk_gb = 0.0;
        let library = library::open(&config).unwrap();
        let details = Details {
            title: "Hades".to_owned(),
            saved_at: 1,
            length_seconds: 30.0,
            favorite: false,
            upload_to: Some("google-drive".to_owned()),
        };
        let (clip, _) = library
            .save("boss", details, 10, |path| fs::write(path, [0; 10]))
            .unwrap();
        let (tell, news) = channel();
        (folder, Work::new(files, tell), news, library, clip)
    }

    fn uploaded() -> Result<Uploaded, Error> {
        Ok(Uploaded {
            link: Some("https://drive/clip".to_owned()),
            folder: "https://drive/folder".to_owned(),
        })
    }

    #[test]
    fn a_clip_leaves_only_after_a_good_upload() {
        let (_folder, mut work, news, library, clip) = work();
        for error in [
            Error::Unreachable("no".to_owned()),
            Error::SignInNeeded,
            Error::Full,
            Error::Full,
            Error::Refused("no".to_owned()),
            Error::Stopped,
        ] {
            work.finish(&clip, Cloud::GoogleDrive, Err(error), &library);
            assert_eq!(library.waiting().unwrap(), std::slice::from_ref(&clip));
        }
        let told = news.try_iter().collect::<Vec<_>>();
        assert_eq!(
            told.len(),
            3,
            "each problem once, and not a lost connection"
        );

        work.finish(&clip, Cloud::GoogleDrive, uploaded(), &library);
        assert!(!clip.path.exists());
        assert!(library.clips().unwrap().is_empty());
        assert!(matches!(news.try_recv(), Ok(News::Uploaded { name, .. }) if name == "boss"));
        let folder = fs::read_to_string(work.files.cloud_folder(Cloud::GoogleDrive)).unwrap();
        assert_eq!(folder, "https://drive/folder");
    }

    #[test]
    fn nobody_changes_a_clip_during_its_upload() {
        let (_folder, mut work, news, library, mut clip) = work();
        let file = open(&clip.path).unwrap();
        assert!(library.rename(&mut clip, "other").is_err());
        assert!(fs::write(&clip.path, "new").is_err());
        // It can be watched, and Lookback still says only once that it arrived.
        assert_eq!(fs::read(&clip.path).unwrap().len(), 10);
        work.finish(&clip, Cloud::GoogleDrive, uploaded(), &library);
        assert!(clip.path.exists());
        drop(file);
        work.finish(&clip, Cloud::GoogleDrive, uploaded(), &library);
        assert!(!clip.path.exists());
        assert_eq!(news.try_iter().count(), 1);
    }
}
