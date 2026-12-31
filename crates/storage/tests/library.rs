use std::{fs, io, path::Path};

use lookback_storage::{Details, Error, Library, Refusal, Rules};
use tempfile::TempDir;

const RULES: Rules = Rules {
    max_bytes: 100,
    overwrite_oldest: true,
    min_free_bytes: 0,
    warn_at_percent: 80,
};

fn details(saved_at: u64) -> Details {
    Details {
        title: "Test".to_owned(),
        saved_at,
        length_seconds: 30.0,
        favorite: false,
        upload_to: None,
    }
}

fn save(library: &Library, name: &str, saved_at: u64, bytes: usize) -> Result<(), Error> {
    let write = |path: &Path| fs::write(path, vec![0; bytes]);
    library
        .save(name, details(saved_at), bytes as u64, write)
        .map(|_| ())
}

fn names(folder: &TempDir) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(folder.path().join("Test"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn open(rules: Rules) -> (TempDir, Library) {
    let folder = tempfile::tempdir().unwrap();
    let library = Library::open(folder.path().to_owned(), rules).unwrap();
    (folder, library)
}

#[test]
fn replaces_the_oldest_clip_and_its_details() {
    let (folder, library) = open(RULES);
    save(&library, "b", 1, 40).unwrap();
    save(&library, "a", 2, 40).unwrap();
    save(&library, "c", 3, 40).unwrap();
    assert_eq!(names(&folder), ["a.json", "a.mp4", "c.json", "c.mp4"]);
}

#[test]
fn never_deletes_favorites_or_other_peoples_videos() {
    let (folder, library) = open(RULES);
    save(&library, "a", 1, 40).unwrap();
    fs::write(folder.path().join("Test/holiday.mp4"), [0; 40]).unwrap();
    let favorite = library.set_newest_favorite(true).unwrap().unwrap();
    assert_eq!(favorite.path, folder.path().join("Test/a.mp4"));

    let refused = save(&library, "b", 2, 40);
    assert!(matches!(refused, Err(Error::Refused(Refusal::Protected))));
    assert_eq!(names(&folder), ["a.json", "a.mp4", "holiday.mp4"]);

    library.set_newest_favorite(false).unwrap();
    save(&library, "b", 2, 40).unwrap();
    assert_eq!(names(&folder), ["b.json", "b.mp4", "holiday.mp4"]);
}

#[test]
fn counts_clips_of_all_games() {
    let (folder, library) = open(Rules {
        overwrite_oldest: false,
        ..RULES
    });
    fs::create_dir(folder.path().join("Game")).unwrap();
    fs::write(folder.path().join("Game/old.mp4"), [0; 90]).unwrap();
    let refused = save(&library, "a", 1, 40);
    assert!(matches!(refused, Err(Error::Refused(Refusal::Full { .. }))));
}

#[test]
fn a_failed_save_leaves_everything_as_it_was() {
    let (folder, library) = open(RULES);
    save(&library, "a", 1, 80).unwrap();
    let result = library.save("b", details(2), 80, |path| {
        fs::write(path, [0; 10])?;
        Err(io::Error::other("the disk was pulled out"))
    });
    assert!(matches!(result, Err(Error::Write(_))));
    assert_eq!(names(&folder), ["a.json", "a.mp4"]);
}

#[test]
fn clips_from_the_same_second_get_different_names() {
    let (folder, library) = open(RULES);
    save(&library, "a", 1, 10).unwrap();
    save(&library, "a", 1, 10).unwrap();
    assert_eq!(
        names(&folder),
        ["a (2).json", "a (2).mp4", "a.json", "a.mp4"]
    );
}

#[test]
fn renames_a_clip_with_its_details() {
    let (folder, library) = open(RULES);
    save(&library, "a", 1, 10).unwrap();
    save(&library, "b", 2, 10).unwrap();
    let mut clip = library.clips().unwrap().remove(0);
    library.set_favorite(&mut clip, true).unwrap();

    library.rename(&mut clip, "../best: win?").unwrap();
    assert_eq!(
        names(&folder),
        ["b.json", "b.mp4", "best win.json", "best win.mp4"]
    );
    library.rename(&mut clip, "b").unwrap();
    assert_eq!(
        names(&folder),
        ["b (2).json", "b (2).mp4", "b.json", "b.mp4"]
    );

    let clips = library.clips().unwrap();
    assert_eq!(clips[0], clip, "it keeps its time and its star");
    assert_eq!(clip.files().len(), 2);
}

const LARGE: Rules = Rules {
    max_bytes: 200_000_000,
    ..RULES
};

#[test]
fn long_recordings_become_clips_when_they_are_complete() {
    let (folder, library) = open(LARGE);
    save(&library, "a", 1, 1000).unwrap();
    let long = library.start_long("a", details(2)).unwrap();
    assert_eq!(long.max_bytes, 200_000_000 - 1000);
    fs::write(long.unfinished(), vec![0; 500]).unwrap();
    assert_eq!(library.clips().unwrap().len(), 1, "it is not a clip yet");
    // A clip that is saved meanwhile keeps its hands off it.
    save(&library, "a", 3, 10).unwrap();

    let (clip, warn) = library.finish_long(long, 90.0).unwrap();
    assert_eq!(clip.path, folder.path().join("Test/a (2).mp4"));
    assert_eq!(clip.details.unwrap().length_seconds, 90.0);
    assert!(!warn);
    assert_eq!(library.clips().unwrap().len(), 3);
}

#[test]
fn long_recordings_need_some_room() {
    let (_folder, library) = open(RULES);
    let refused = library.start_long("a", details(1));
    assert!(matches!(refused, Err(Error::Refused(_))));
}

#[test]
fn long_recordings_are_found_again_after_a_crash() {
    let (folder, library) = open(LARGE);
    let long = library.start_long("a", details(1)).unwrap();
    fs::write(long.unfinished(), [0; 500]).unwrap();
    let broken = library.start_long("b", details(2)).unwrap();
    fs::write(broken.unfinished(), [0; 10]).unwrap();
    let repair = |path: &Path| (fs::metadata(path).unwrap().len() > 100).then_some(12.0);
    let clips = library.recover_long(repair).unwrap();
    assert_eq!(clips.len(), 1);
    assert_eq!(clips[0].path, folder.path().join("Test/a.mp4"));
    assert_eq!(library.clips().unwrap().len(), 1);
    library.drop_long(&broken);
    assert_eq!(names(&folder), ["a.json", "a.mp4"]);
}

fn for_cloud(saved_at: u64) -> Details {
    Details {
        upload_to: Some("google-drive".to_owned()),
        ..details(saved_at)
    }
}

fn save_for_cloud(library: &Library, name: &str, saved_at: u64, bytes: usize) -> Result<(), Error> {
    let write = |path: &Path| fs::write(path, vec![0; bytes]);
    library
        .save(name, for_cloud(saved_at), bytes as u64, write)
        .map(|_| ())
}

#[test]
fn clips_for_a_cloud_and_others_do_not_push_each_other_out() {
    let (folder, library) = open(RULES);
    save(&library, "old", 1, 90).unwrap();
    save_for_cloud(&library, "a", 2, 60).unwrap();
    // Waiting clips have the same limit, and never replace each other.
    let refused = save_for_cloud(&library, "b", 3, 60);
    assert!(matches!(refused, Err(Error::Refused(Refusal::Full { .. }))));
    // A new clip for this PC only replaces the one that is here to stay.
    save(&library, "new", 4, 30).unwrap();
    assert_eq!(names(&folder), ["a.json", "a.mp4", "new.json", "new.mp4"]);
    assert_eq!(library.waiting().unwrap().len(), 1);
}

#[test]
fn an_uploaded_clip_leaves_this_pc() {
    let (folder, library) = open(RULES);
    save_for_cloud(&library, "a", 1, 10).unwrap();
    let clip = library.waiting().unwrap().remove(0);
    assert!(library.finish_upload(&clip).unwrap());
    assert!(!folder.path().join("Test").exists());
    assert!(!library.finish_upload(&clip).unwrap(), "it is gone already");
}

#[test]
fn a_clip_stays_if_it_changed_during_the_upload() {
    let (folder, library) = open(RULES);
    save_for_cloud(&library, "a", 1, 10).unwrap();
    save_for_cloud(&library, "b", 2, 10).unwrap();
    save(&library, "c", 3, 10).unwrap();
    let waiting = library.waiting().unwrap();
    library.keep_here(&mut waiting[0].clone()).unwrap();
    fs::write(folder.path().join("Test/b.mp4"), [0; 11]).unwrap();
    for clip in library.clips().unwrap().iter().chain(&waiting) {
        let changed = clip.path.ends_with("b.mp4") && clip.bytes == 11;
        assert!(changed || !library.finish_upload(clip).unwrap());
    }
    assert_eq!(library.clips().unwrap().len(), 3);
}
