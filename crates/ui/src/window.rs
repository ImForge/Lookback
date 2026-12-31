use std::time::{Duration, Instant};

use eframe::{
    App,
    egui::{
        Align, Button, CentralPanel, Color32, Frame, Key, Label, Layout, Margin, Panel, RichText,
        Role, ScrollArea, Sense, Ui, Vec2, WidgetInfo,
    },
};
use lookback_config::Config;

use crate::{
    Status, System,
    clips::Clips,
    icons,
    settings::Settings,
    theme::{self, AMBER, FAINT, GREEN, RED},
    updates::Updates,
};

/// How often to look for new clips and at what Lookback is doing.
const LOOK_EVERY: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    Clips,
    Games,
    Shortcuts,
    Video,
    Sound,
    Storage,
    General,
}

const PAGES: [(Page, &str); 7] = [
    (Page::Clips, "Clips"),
    (Page::Games, "Games and screens"),
    (Page::Shortcuts, "Shortcuts"),
    (Page::Video, "Video and memory"),
    (Page::Sound, "Sound"),
    (Page::Storage, "Storage"),
    (Page::General, "General"),
];

/// Everything in the window.
pub struct Window {
    system: Box<dyn System>,
    page: Page,
    clips: Clips,
    settings: Settings,
    status: Status,
    looked: Option<Instant>,
    updates: Updates,
    /// Something that did not work, until the person clicks it away.
    problem: Option<String>,
}

impl Window {
    pub fn new(config: Config, system: impl System + 'static) -> Self {
        let mut window = Self {
            page: Page::Clips,
            clips: Clips::new(system.thumbnailer()),
            settings: Settings::new(config),
            status: system.status(),
            looked: None,
            updates: Updates::default(),
            problem: None,
            system: Box::new(system),
        };
        window.look();
        if window.settings.in_use().general.look_for_updates {
            window.updates.ask(window.system.as_ref());
        }
        window
    }

    fn look(&mut self) {
        self.looked = Some(Instant::now());
        self.status = self.system.status();
        // A mistake in the file is reported by the part next to the clock.
        if let Ok(config) = self.system.load_settings() {
            self.settings.follow(config);
        }
        self.clips
            .load(self.system.as_ref(), self.settings.in_use());
    }

    pub(crate) fn show(&mut self, ui: &mut Ui) {
        if self.looked.is_none_or(|at| at.elapsed() >= LOOK_EVERY) {
            self.look();
        }
        ui.ctx().request_repaint_after(LOOK_EVERY);

        let side = Frame::new()
            .fill(theme::SIDE)
            .inner_margin(Margin::symmetric(12, 16));
        Panel::left("pages")
            .resizable(false)
            .exact_size(200.0)
            .frame(side)
            .show(ui, |ui| self.side(ui));

        if self.settings.save(ui, self.system.as_ref()) {
            self.look();
        }
        self.settings.show_saved(ui);

        let page = Frame::new().fill(theme::BACKGROUND).inner_margin(Margin {
            left: 24,
            // The clips have room for a scroll bar already.
            right: if self.page == Page::Clips { 10 } else { 24 },
            top: 18,
            bottom: 18,
        });
        CentralPanel::default().frame(page).show(ui, |ui| {
            if let Some(problem) = &self.problem {
                let text = RichText::new(format!("{problem}  (click to hide)")).color(RED);
                if ui.add(Label::new(text).sense(Sense::click())).clicked() {
                    self.problem = None;
                }
            }
            if self.page == Page::Clips {
                let result = self.clips.show(ui, self.system.as_ref(), &self.settings);
                if let Err(problem) = result {
                    self.problem = Some(problem);
                }
                return;
            }
            let title = PAGES.iter().find(|(page, _)| *page == self.page);
            ui.heading(title.map_or("", |(_, title)| title));
            ui.add_space(8.0);
            ScrollArea::vertical()
                .auto_shrink(false)
                .id_salt(self.page as u8)
                .show(ui, |ui| {
                    let result = self.settings.page(
                        ui,
                        self.page,
                        self.system.as_ref(),
                        self.clips.used_bytes(),
                        &mut self.updates,
                    );
                    if let Err(problem) = result {
                        self.problem = Some(problem);
                    }
                });
        });
    }

    fn side(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Lookback").strong().size(22.0));
        ui.add_space(12.0);
        ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
            for (page, title) in PAGES {
                let chosen = self.page == page;
                // The spaces keep room for the icon.
                let button = Button::selectable(chosen, format!("       {title}"));
                let button = ui.add(button.min_size(Vec2::new(0.0, 36.0)));
                button.widget_info(|| WidgetInfo::selected(Role::Button, true, chosen, title));
                let colour = if chosen { Color32::WHITE } else { FAINT };
                let place = button.rect.left_center() + Vec2::new(20.0, 0.0);
                icons::draw(ui.painter(), page, place, colour);
                if button.clicked() {
                    self.page = page;
                    self.settings.leave_page(self.system.as_ref());
                }
            }
        });

        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            // The first item is at the bottom.
            let config = self.settings.in_use();
            theme::note(ui, &theme::space_text(config, self.clips.used_bytes()));
            theme::space_bar(ui, config, self.clips.used_bytes());
            ui.add_space(8.0);
            let microphone = config.audio.microphone;
            match &self.status {
                Status::Recording(_) | Status::Waiting => {
                    let text = if microphone {
                        "Your microphone is recorded"
                    } else {
                        "Your microphone is off"
                    };
                    let text = RichText::new(text).small().color(FAINT);
                    let link = ui.add(Button::new(text).frame(false));
                    if link.on_hover_text("Change this").clicked() {
                        self.page = Page::Sound;
                        self.settings.leave_page(self.system.as_ref());
                    }
                }
                Status::NotRunning => {}
            }
            match &self.status {
                Status::Recording(game) => {
                    theme::note(ui, game);
                    state(ui, "Recording", RED);
                }
                Status::Waiting => {
                    theme::note(ui, "Waiting for a game");
                    state(ui, "Ready", GREEN);
                }
                Status::NotRunning => {
                    if ui.add(theme::main_button("Start Lookback")).clicked() {
                        self.problem = self.system.start().err();
                        self.looked = None;
                    }
                    ui.label(RichText::new("Nothing is recorded").small().color(FAINT));
                    state(ui, "Not running", AMBER);
                }
            }
            if let Some(version) = self.updates.newer() {
                let text = RichText::new(format!("Lookback {version} is out")).color(AMBER);
                if ui.add(Button::new(text).frame(false)).clicked() {
                    self.page = Page::General;
                }
            }
        });
    }
}

/// A coloured dot and a word.
fn state(ui: &mut Ui, text: &str, colour: Color32) {
    ui.horizontal(|ui| {
        let (area, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
        ui.painter().circle_filled(area.center(), 5.0, colour);
        ui.label(RichText::new(text).color(colour));
    });
}

impl App for Window {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        if ui.input(|input| input.key_pressed(Key::F5)) {
            self.looked = None;
        }
        self.show(ui);
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.settings.finish(self.system.as_ref());
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{
        cell::RefCell,
        fs,
        path::{Path, PathBuf},
        rc::Rc,
    };

    use eframe::egui::{Key, Modifiers, Role};
    use egui_kittest::{Harness, kittest::Queryable};
    use lookback_buffer::Packet;
    use lookback_mux::{Movie, Video, write_mp4};
    use lookback_storage::{Details, Library, Rules};
    use tempfile::TempDir;

    use super::*;
    use crate::{FindUpdate, Picture, Program, Shrink};

    /// Remembers what the window asked for.
    #[derive(Clone)]
    struct Fake {
        folder: Rc<TempDir>,
        asked: Rc<RefCell<Vec<String>>>,
        saved: Rc<RefCell<Vec<Config>>>,
        refuse: bool,
    }

    impl Fake {
        fn ask(&self, what: &str, path: &Path) -> Result<(), String> {
            let name = path.file_name().unwrap().to_string_lossy();
            self.asked.borrow_mut().push(format!("{what} {name}"));
            Ok(())
        }
    }

    impl System for Fake {
        fn library(&self, _: &Config) -> Result<Library, String> {
            let rules = Rules {
                max_bytes: 5_000_000_000,
                overwrite_oldest: false,
                min_free_bytes: 0,
                warn_at_percent: 80,
            };
            Library::open(self.folder.path().to_owned(), rules).map_err(|e| e.to_string())
        }
        fn load_settings(&self) -> Result<Config, String> {
            let saved = self.saved.borrow();
            saved.last().cloned().ok_or("nothing was saved".to_owned())
        }
        fn save_settings(&self, config: &Config) -> Result<(), String> {
            if self.refuse {
                return Err("the disk is gone".to_owned());
            }
            self.saved.borrow_mut().push(config.clone());
            Ok(())
        }
        fn status(&self) -> Status {
            Status::Recording("Hades".to_owned())
        }
        fn start(&self) -> Result<(), String> {
            Ok(())
        }
        fn open(&self, path: &Path) -> Result<(), String> {
            self.ask("open", path)
        }
        fn show_in_folder(&self, file: &Path) -> Result<(), String> {
            self.ask("show", file)
        }
        fn move_to_recycle_bin(&self, files: &[PathBuf]) -> Result<(), String> {
            for file in files {
                self.ask("recycle", file)?;
                fs::remove_file(file).unwrap();
            }
            Ok(())
        }
        fn choose_folder(&self) -> Option<PathBuf> {
            None
        }
        fn thumbnailer(&self) -> fn(&Path) -> Option<Picture> {
            |_| None
        }
        fn frame_maker(&self) -> fn(&Path, Duration) -> Option<Picture> {
            |_, _| None
        }
        fn shrinker(&self) -> Shrink {
            |from, to, max_bytes, progress| {
                assert!(progress(0.5));
                let bytes = fs::read(from).unwrap();
                fs::write(to, &bytes[..max_bytes as usize]).map_err(|e| e.to_string())
            }
        }
        fn screens(&self) -> Vec<String> {
            vec![
                "Screen 1 (1920 x 1080)".into(),
                "Screen 2 (1280 x 1024)".into(),
            ]
        }
        fn microphones(&self) -> Vec<String> {
            ["Headset (USB)", "Microphone Array"]
                .map(str::to_owned)
                .into()
        }
        fn listen(&self, _: &str) -> Result<f32, String> {
            Ok(0.3)
        }
        fn stop_listening(&self) {}
        fn open_programs(&self) -> Vec<Program> {
            [("My little game 0.3", "little.exe"), ("Notes", "notes.exe")]
                .map(|(title, exe)| Program {
                    title: title.into(),
                    exe: exe.into(),
                })
                .into()
        }
        fn game_names(&self) -> Vec<String> {
            ["Celeste", "Hades"].map(str::to_owned).into()
        }
        fn add_game(&self, name: &str, exe: &str) -> Result<(), String> {
            self.asked.borrow_mut().push(format!("add {name} {exe}"));
            Ok(())
        }
        fn can_start_with_windows(&self) -> bool {
            true
        }
        fn update_finder(&self) -> FindUpdate {
            || Ok(Some("9.1.0".to_owned()))
        }
        fn open_download_page(&self) -> Result<(), String> {
            self.ask("open", Path::new("download page"))
        }
        fn games_file(&self) -> PathBuf {
            "games.toml".into()
        }
        fn logs_folder(&self) -> PathBuf {
            "logs".into()
        }
    }

    fn window(refuse: bool) -> (Harness<'static, Window>, Fake) {
        let fake = Fake {
            folder: Rc::new(tempfile::tempdir().unwrap()),
            asked: Rc::default(),
            saved: Rc::default(),
            refuse,
        };
        let settings = tempfile::tempdir().unwrap();
        let config = Config::load(&settings.path().join("config.toml")).unwrap();
        let library = fake.library(&config).unwrap();
        for (saved_at, (title, name)) in [("Hades", "boss"), ("Celeste", "jump")]
            .into_iter()
            .enumerate()
        {
            let details = Details {
                title: title.to_owned(),
                saved_at: saved_at as u64,
                length_seconds: 30.0,
                favorite: false,
            };
            library
                .save(name, details, 100, |path| fs::write(path, [0; 100]))
                .unwrap();
        }
        let window = Window::new(config, fake.clone());
        let harness = Harness::builder()
            .with_size([960.0, 900.0])
            .build_ui_state(|ui, window: &mut Window| window.show(ui), window);
        (harness, fake)
    }

    fn click(window: &mut Harness<'static, Window>, label: &str) {
        window.get_by_label(label).click();
        // The window asks to be drawn again after a while, so it never rests.
        window.run_steps(4);
    }

    #[test]
    fn finds_new_versions_only_when_asked() {
        let (mut window, fake) = window(false);
        window.run_steps(4);
        assert!(window.query_by_label("Lookback 9.1.0 is out").is_none());
        click(&mut window, "General");
        click(&mut window, "Look for a newer version");
        let asked = Instant::now();
        while window.query_by_label("Lookback 9.1.0 is out").is_none() {
            assert!(asked.elapsed() < Duration::from_secs(5));
            window.run_steps(2);
        }
        click(&mut window, "Open the download page");
        assert_eq!(*fake.asked.borrow(), ["open download page"]);
    }

    #[test]
    fn follows_settings_that_change_elsewhere() {
        let (mut window, fake) = window(false);
        click(&mut window, "General");
        click(&mut window, "Play a short sound");
        let mut elsewhere = window.state().settings.in_use().clone();
        elsewhere.capture.fps = 30;
        fake.saved.borrow_mut().push(elsewhere);
        window.state_mut().looked = None;
        window.run_steps(4);
        window.run_steps(6);
        let saved = fake.saved.borrow().last().cloned().unwrap();
        assert_eq!(saved.capture.fps, 30, "the change from elsewhere stays");
        assert!(!saved.notifications.sound);
    }

    fn names(window: &Harness<'static, Window>) -> Vec<&'static str> {
        ["boss", "jump", "victory"]
            .into_iter()
            .filter(|name| window.query_by_label(name).is_some())
            .collect()
    }

    #[test]
    fn clips_can_be_found_played_and_deleted() {
        let (mut window, fake) = window(false);
        window.run_steps(4);
        assert_eq!(names(&window), ["boss", "jump"]);

        window
            .get_by_role_and_label(Role::TextInput, "Search")
            .click();
        window.run_steps(2);
        window
            .get_by_role_and_label(Role::TextInput, "Search")
            .type_text("hades");
        window.run_steps(4);
        assert_eq!(names(&window), ["boss"], "it finds clips by game too");

        click(&mut window, "Play boss");
        click(&mut window, "More for boss");
        click(&mut window, "Delete");
        assert!(names(&window).is_empty());
        assert_eq!(
            *fake.asked.borrow(),
            ["open boss.mp4", "recycle boss.mp4", "recycle boss.json"]
        );
    }

    #[test]
    fn clips_can_be_renamed_and_made_favorites() {
        let (mut window, fake) = window(false);
        click(&mut window, "Favorite boss");
        click(&mut window, "More for boss");
        click(&mut window, "Rename");
        window.key_press_modifiers(Modifiers::CTRL | Modifiers::COMMAND, Key::A);
        window.run_steps(2);
        window
            .get_by_role_and_label(Role::TextInput, "New name")
            .type_text("victory");
        window.run_steps(2);
        click(&mut window, "Save name");
        assert_eq!(names(&window), ["jump", "victory"]);

        let clips = fake.folder.path().join("Hades");
        let details = fs::read_to_string(clips.join("victory.json")).unwrap();
        assert!(details.contains("\"favorite\": true"), "{details}");
    }

    /// Four seconds at ten frames per second.
    fn write_video(path: &Path) -> Result<(), lookback_mux::Error> {
        let packets: Vec<Packet> = (0..40)
            .map(|n| Packet {
                data: [0, 0, 0, 1, if n % 10 == 0 { 0x65 } else { 0x41 }, n].into(),
                time: Duration::from_millis(100) * u32::from(n),
                keyframe: n % 10 == 0,
            })
            .collect();
        let video = Video {
            packets: &packets,
            width: 64,
            height: 48,
            frame_duration: Duration::from_millis(100),
            parameter_sets: &[0, 0, 0, 1, 0x67, 100, 0, 42, 0, 0, 0, 1, 0x68, 0xee],
        };
        write_mp4(&mut fs::File::create(path)?, video, &[])
    }

    #[test]
    fn a_clip_can_be_cut() {
        let (mut window, fake) = window(false);
        let boss = fake.folder.path().join("Hades").join("boss.mp4");
        write_video(&boss).unwrap();
        let before = fs::read(&boss).unwrap();
        click(&mut window, "More for boss");
        click(&mut window, "Cut");
        window.get_by_label("The cut clip will be 0:04.0 long");
        window.get_by_role_and_label(Role::Slider, "Start").focus();
        window.run_steps(2);
        window.key_press(Key::ArrowRight);
        window.run_steps(4);
        window.get_by_label("The cut clip will be 0:03.0 long");
        click(&mut window, "Save as a new clip");
        let new = boss.with_file_name("boss cut.mp4");
        for _ in 0..100 {
            window.run_steps(1);
            if window.query_by_label("boss cut").is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        window.get_by_label("boss cut");

        let movie =
            Movie::read(fs::File::open(new).unwrap(), Duration::ZERO, Duration::MAX).unwrap();
        assert_eq!(movie.video.len(), 30);
        assert_eq!(movie.video[0].data[5], 10);
        assert!(fs::read(boss).unwrap() == before, "the first clip stays");
    }

    #[test]
    fn a_cut_can_replace_the_clip() {
        let (mut window, fake) = window(false);
        let boss = fake.folder.path().join("Hades").join("boss.mp4");
        write_video(&boss).unwrap();
        let before = fake.library(&Config::load(&boss.with_file_name("c.toml")).unwrap());
        let before = before.unwrap().clips().unwrap()[0].clone();
        click(&mut window, "More for boss");
        click(&mut window, "Cut");
        window.get_by_role_and_label(Role::Slider, "Start").focus();
        window.run_steps(2);
        window.key_press(Key::ArrowRight);
        window.run_steps(4);
        click(&mut window, "Replace the original");
        for _ in 0..100 {
            window.run_steps(1);
            if window.query_by_label("Cancel").is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            *fake.asked.borrow(),
            ["recycle boss.mp4", "recycle boss.json"]
        );
        let movie = Movie::read(
            fs::File::open(&boss).unwrap(),
            Duration::ZERO,
            Duration::MAX,
        )
        .unwrap();
        assert_eq!(movie.video.len(), 30);
        let after = fake.library(&Config::load(&boss.with_file_name("c.toml")).unwrap());
        let after = after.unwrap().clips().unwrap()[0].clone();
        assert_eq!(after.path, before.path);
        let (after, before) = (after.details.unwrap(), before.details.unwrap());
        assert_eq!(after.length_seconds, 3.0);
        assert_eq!(after.saved_at, before.saved_at, "it keeps its place");
    }

    #[test]
    fn a_smaller_copy_can_be_made() {
        let (mut window, fake) = window(false);
        click(&mut window, "More for boss");
        click(&mut window, "Share");
        window.get_by_label_contains("you can share it as it is");
        click(&mut window, "Cancel");

        let boss = fake.folder.path().join("Hades").join("boss.mp4");
        fs::write(&boss, vec![0; 11_000_000]).unwrap();
        std::thread::sleep(LOOK_EVERY);
        window.run_steps(4);
        click(&mut window, "More for boss");
        click(&mut window, "Share");
        click(&mut window, "Make the copy");
        for _ in 0..100 {
            window.run_steps(1);
            if window.query_by_label("boss (10 MB)").is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        window.get_by_label("boss (10 MB)");
        assert_eq!(*fake.asked.borrow(), ["show boss (10 MB).mp4"]);
    }

    #[test]
    fn a_damaged_clip_is_not_cut() {
        let (mut window, _) = window(false);
        click(&mut window, "More for boss");
        click(&mut window, "Cut");
        assert!(window.query_by_label("Save as a new clip").is_none());
        window.get_by_label_contains("click to hide");
    }

    #[test]
    fn an_open_program_can_be_added_as_a_game() {
        let (mut window, fake) = window(false);
        click(&mut window, "Games and screens");
        click(&mut window, "Add little.exe");
        window
            .get_by_role_and_label(Role::TextInput, "Name of the game")
            .focus();
        window.run_steps(2);
        window.key_press_modifiers(Modifiers::CTRL | Modifiers::COMMAND, Key::A);
        window.run_steps(2);
        window
            .get_by_role_and_label(Role::TextInput, "Name of the game")
            .type_text("Little");
        window.run_steps(2);
        click(&mut window, "Add game");
        assert_eq!(*fake.asked.borrow(), ["add Little little.exe"]);
        assert!(window.query_by_label("Add game").is_none());
    }

    #[test]
    fn a_whole_screen_can_be_recorded() {
        let (mut window, fake) = window(false);
        click(&mut window, "Games and screens");
        click(&mut window, "All of Screen 2 (1280 x 1024), all the time");
        window.run_steps(6);
        assert_eq!(fake.saved.borrow().last().unwrap().capture.screen, 2);
    }

    #[test]
    fn a_new_length_and_new_keys_are_saved() {
        let (mut window, fake) = window(false);
        click(&mut window, "Shortcuts");
        click(&mut window, "Add another length");
        click(&mut window, "Ctrl+Shift+F10");
        window.key_press_modifiers(Modifiers::ALT, Key::F9);
        window.run_steps(4);
        click(&mut window, "General");
        click(&mut window, "Start Lookback when I sign in to Windows");
        window.run_steps(6);

        let config = fake.saved.borrow().last().unwrap().clone();
        assert!(!config.general.start_with_windows);
        let lengths: Vec<_> = config
            .clip
            .lengths
            .iter()
            .map(|l| (l.seconds, l.hotkey.as_str()))
            .collect();
        assert_eq!(lengths, [(30, "Alt+F9"), (60, "Ctrl+Shift+F11")]);
    }

    #[test]
    fn a_game_can_have_its_own_settings() {
        let (mut window, fake) = window(false);
        click(&mut window, "Games and screens");
        click(&mut window, "Add settings for a game");
        click(&mut window, "Celeste");
        window.run_steps(10);
        click(&mut window, "High quality");
        click(&mut window, "Ctrl+Shift+F10");
        window.key_press(Key::F9);
        window.run_steps(4);
        window.run_steps(6);
        let config = fake.saved.borrow().last().unwrap().clone();
        assert_eq!(config.capture.max_height, 1080);
        let celeste = config.for_game("Celeste");
        assert_eq!(celeste.capture.max_height, 1440);
        assert_eq!(celeste.clip.lengths[0].hotkey, "F9");
    }

    #[test]
    fn the_microphone_can_have_keys() {
        let (mut window, fake) = window(false);
        click(&mut window, "Shortcuts");
        // The first one is for sessions.
        let buttons: Vec<_> = window.get_all_by_label("Choose keys").collect();
        buttons[1].click();
        window.run_steps(4);
        window.key_press_modifiers(Modifiers::CTRL, Key::M);
        window.run_steps(6);
        let hotkey = || {
            fake.saved
                .borrow()
                .last()
                .unwrap()
                .audio
                .microphone_hotkey
                .clone()
        };
        assert_eq!(hotkey(), "Ctrl+M");
        click(&mut window, "No keys");
        window.run_steps(6);
        assert_eq!(hotkey(), "");
    }

    #[test]
    fn talk_keys_can_be_chosen() {
        let (mut window, fake) = window(false);
        click(&mut window, "Sound");
        click(&mut window, "Record it only while I hold my talk key");
        click(&mut window, "Add another key");
        window.key_press(Key::U);
        window.run_steps(6);
        let audio = fake.saved.borrow().last().unwrap().audio.clone();
        assert!(audio.push_to_talk);
        assert_eq!(audio.talk_keys, ["V", "U"]);
    }

    #[test]
    fn two_lengths_cannot_share_keys() {
        let (mut window, fake) = window(false);
        click(&mut window, "Shortcuts");
        click(&mut window, "Add another length");
        click(&mut window, "Ctrl+Shift+F11");
        window.key_press_modifiers(Modifiers::CTRL | Modifiers::SHIFT, Key::F10);
        window.run_steps(4);
        window.get_by_label("Not saved: Ctrl+Shift+F10 is used twice");
        window.run_steps(6);
        let saved = fake.saved.borrow().last().unwrap().clone();
        assert_ne!(saved.clip.lengths[0].hotkey, saved.clip.lengths[1].hotkey);
    }

    #[test]
    fn a_preset_sets_size_speed_and_quality() {
        let (mut window, fake) = window(false);
        click(&mut window, "Video and memory");
        click(&mut window, "Small files");
        window.run_steps(6);
        let capture = fake.saved.borrow().last().unwrap().capture.clone();
        assert_eq!(
            (capture.max_height, capture.fps, capture.bitrate_mbps),
            (720, 30, 8)
        );
    }

    #[test]
    fn says_whether_the_microphone_is_recorded() {
        let (mut window, _) = window(false);
        click(&mut window, "Your microphone is recorded");
        click(&mut window, "Record my microphone");
        window.run_steps(6);
        window.get_by_label("Your microphone is off");
    }

    #[test]
    fn a_failed_save_is_shown_and_can_be_undone() {
        let (mut window, _) = window(true);
        click(&mut window, "Sound");
        click(&mut window, "Record my microphone");
        window.run_steps(6);
        window.get_by_label("Not saved: the disk is gone");
        click(&mut window, "Undo");
        assert!(window.query_by_label("Undo").is_none());
    }
}
