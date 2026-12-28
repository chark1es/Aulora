//! One's own account with the real server: where someone is signed in, the question before the end
//! of an account, and signing out, which leaves nothing on the phone.

use std::{
    env, fs,
    path::{Path, PathBuf},
    thread::sleep,
    time::Duration,
};

use crate::{
    check::{ADDRESS, open},
    phone::{App, Kind, until},
    server::{
        Audits, CHANNEL, FIRST, LAKE, MIRA, THEO, go_back, leaves_out, lists, signs_in_as, way_back,
    },
};

fn account() -> App {
    let app = lists();
    app.element(Kind::Button, "Account").tap();
    app.begins(Kind::Row, "Devices").wait();
    app
}

/// Everyone can read these pages, and nobody deletes anything with one tap.
pub fn looks() {
    let mut audits = Audits::default();
    let app = account();
    audits.look(&app, "account");
    if !leaves_out("devices") {
        app.begins(Kind::Row, "Devices").tap();
    }
    app.contains(Kind::Row, "This phone").wait();
    audits.look(&app, "devices");
    way_back(&app).tap();

    app.begins(Kind::Row, "Delete account").tap();
    app.shows("Delete your account?");
    audits.look(&app, "delete-account");
    app.element(Kind::Button, "Cancel").tap();
    app.begins(Kind::Row, "Licences").tap();
    app.begins(Kind::Row, "a").wait();
    audits.look(&app, "licences");
    audits.end();
}

/// `prove.sh` runs it after all others, because they need someone who is signed in.
pub fn signs_out() {
    let app = account();
    app.element(Kind::Button, "Sign out").tap();
    app.shows("Sign out of Ridgeline?");
    if !leaves_out("sign out") {
        app.element(Kind::Button, "Sign out").tap();
    }
    app.element(Kind::Field, ADDRESS).wait();
    let app = open();
    app.element(Kind::Field, ADDRESS).wait();
    let left = app.contains(Kind::Text, "Ridgeline");
    assert!(!left.is_there(), "the workspace is still there");
}

/// What the app has on the phone of each account, by the name of its store. That name says nothing
/// about whose it is. A simulator's apps are folders of the Mac, and the runner may read all of
/// them.
struct Disk(PathBuf);

impl Disk {
    fn find() -> Self {
        let own = env::temp_dir();
        let mut above = own.ancestors();
        let all = above.find(|folder| folder.ends_with("Data/Application"));
        let all = fs::read_dir(all.expect("the runner is an app too")).expect("it can be read");
        let folders = all.flatten();
        let folders = folders.map(|one| one.path().join("Library/Application Support"));
        let own: Vec<_> = folders
            .filter(|folder| folder.join("stores").is_dir())
            .collect();
        let [folder] = &own[..] else {
            panic!("{} apps have stores", own.len())
        };
        Self(folder.clone())
    }

    fn store(&self, name: &str) -> PathBuf {
        self.0.join("stores").join(name)
    }

    /// The one account that has a store now, beside the `known` ones.
    fn new_store(&self, known: &[&String]) -> String {
        let there = fs::read_dir(self.0.join("stores")).expect("the folder is there");
        let stores = there.flatten().filter(|one| {
            let store = fs::metadata(one.path().join("store.db"));
            store.is_ok_and(|store| store.len() > 0)
        });
        let names = stores.filter_map(|one| one.file_name().into_string().ok());
        let new: Vec<String> = names.filter(|name| !known.contains(&name)).collect();
        assert_eq!(new.len(), 1, "of new stores");
        new.into_iter().next().unwrap_or_default()
    }

    /// Everything beside the store, which has files of its own.
    fn others(&self, name: &str) -> [(&'static str, PathBuf); 4] {
        let files = self.0.join("files");
        let notices = self.0.join("notices");
        [
            ("copies", files.join("copies").join(name).join("planted")),
            (
                "copies for Drive",
                files.join("copies-drive").join(name).join("planted"),
            ),
            ("notices of the app", notices.join(format!("app-{name}"))),
            ("notices of pushes", notices.join(format!("push-{name}"))),
        ]
    }

    /// Which of all that is there. The empty lock file of the store stays on purpose.
    fn of(&self, name: &str) -> Vec<&'static str> {
        let store = fs::read_dir(self.store(name)).into_iter().flatten();
        let has_store = store.flatten().any(|file| file.file_name() != "lock");
        let others = self.others(name).into_iter();
        let others = others.filter(|(_, file)| file.exists());
        let store = has_store.then_some("store");
        store
            .into_iter()
            .chain(others.map(|(what, _)| what))
            .collect()
    }
}

fn plant(file: &Path) {
    let folder = file.parent().expect("it is in a folder");
    fs::create_dir_all(folder).expect("the runner may write there");
    fs::write(file, "{}").expect("the runner may write there");
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("a folder");
    for file in fs::read_dir(from).expect("the store").flatten() {
        if file.file_name() != "lock" {
            fs::copy(file.path(), to.join(file.file_name())).expect("a copy");
        }
    }
}

/// Words that only this phone has. From the lists, and back to them.
fn leaves_words(app: &App, words: &str) {
    app.open_row(CHANNEL);
    app.element(Kind::Area, "Message").tap();
    app.types(words);
    // The phone writes them down a moment later.
    sleep(Duration::from_secs(2));
    go_back(app);
}

fn words(app: &App) -> String {
    app.open_row(CHANNEL);
    // Whatever the disk has is there by the time that the server has answered.
    app.contains(Kind::Row, FIRST).wait();
    sleep(Duration::from_secs(1));
    app.element(Kind::Area, "Message").text()
}

/// Two people have an account on this phone, with private things of both. One signs out: all of
/// theirs goes, and nothing of the other's. `prove.sh` runs it when nobody is signed in any more.
pub fn signs_out_of_two() {
    const ALL: [&str; 5] = [
        "store",
        "copies",
        "copies for Drive",
        "notices of the app",
        "notices of pushes",
    ];
    const OWN: &str = "Only Theo has this";
    let app = open();
    signs_in_as(&app, THEO);
    leaves_words(&app, OWN);
    // With its key, the store has them in the next process. So they would be there below too.
    let app = lists();
    assert_eq!(words(&app), OWN);
    go_back(&app);
    let disk = Disk::find();
    let theo = disk.new_store(&[]);

    app.element(Kind::Button, "Workspaces").tap();
    app.element(Kind::Button, "Add").tap();
    signs_in_as(&app, MIRA);
    leaves_words(&app, "Only Mira has this");
    let mira = disk.new_store(&[&theo]);
    let kept = env::temp_dir().join("a-store-with-its-words");
    let _ = fs::remove_dir_all(&kept);
    copy(&disk.store(&theo), &kept);
    for name in [&theo, &mira] {
        for (_, file) in disk.others(name) {
            plant(&file);
        }
        // Whatever this doesn't see now, it wouldn't miss later either.
        assert_eq!(disk.of(name), ALL);
    }

    app.element(Kind::Button, "Workspaces").tap();
    // Theirs is the first, because it was there before.
    app.begins(Kind::Row, "Ridgeline").tap();
    app.begins(Kind::Row, LAKE).wait();
    app.element(Kind::Button, "Account").tap();
    app.begins(Kind::Row, "Devices").wait();
    app.element(Kind::Button, "Sign out").tap();
    app.shows("Sign out of Ridgeline?");
    app.element(Kind::Button, "Sign out").tap();
    // All of it goes while the app runs, and not only at the next start.
    until("everything of theirs is gone", || disk.of(&theo).is_empty());
    assert_eq!(disk.of(&mira), ALL, "of the other account");
    // Each thing alone would have been noticed.
    let store = ("store", disk.store(&theo).join("store.db"));
    for (what, file) in [store].into_iter().chain(disk.others(&theo)) {
        plant(&file);
        assert_eq!(disk.of(&theo), [what]);
        fs::remove_file(&file).expect("it was just planted");
    }

    // Nobody but the app sees the keychain. So its store comes back, and without its key nobody
    // reads it.
    app.end();
    copy(&kept, &disk.store(&theo));
    let app = open();
    // It opens in one workspace, or shows the one that there is.
    let list = app.begins(Kind::Row, LAKE);
    let only = app.begins(Kind::Row, "Ridgeline");
    until("the other account is there", || {
        list.is_there() || only.is_there()
    });
    if !list.is_there() {
        only.tap();
    }
    assert_eq!(words(&app), "Only Mira has this");
    go_back(&app);
    app.element(Kind::Button, "Workspaces").tap();
    app.element(Kind::Button, "Add").tap();
    signs_in_as(&app, THEO);
    let found = words(&app);
    assert!(
        !found.contains(OWN),
        "the key of their store is still there"
    );
    let _ = fs::remove_dir_all(kept);
}
