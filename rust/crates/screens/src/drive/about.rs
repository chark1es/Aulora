//! What is known about a file, and what someone can do with it.

use aulora_account::Account;
use aulora_api::{Id, files::File};
use aulora_client_connections::day::Offset;
use aulora_client_files::{rights::Rights, viewer::Viewer};
use aulora_drive::{Fresh, Sheet};

use super::{
    Act, Desk, LOADING, action, age, changing, conflicts, google, listing, moving, name, place,
    sort, weight, who,
};
use crate::{
    Numbers,
    rows::List,
    view::{Sign, View},
};

/// Whether this phone can keep it for reading without a connection.
fn can_stay(sheet: &Sheet) -> bool {
    let viewer = sheet.shown().map(|shown| shown.viewer);
    matches!(
        viewer,
        Some(Viewer::Text(_) | Viewer::Grid | Viewer::Word | Viewer::Workbook | Viewer::Deck)
    )
}

/// `when` is the time now, and how far the phone's clocks are ahead.
pub(super) fn view(
    account: &Account,
    numbers: &mut Numbers,
    desk: &Desk,
    id: &Id,
    when: (i64, Offset<'_>),
) -> View {
    let drive = desk.drive();
    let sheet = drive.file(id);
    let fresh = sheet.map_or(&Fresh::Loading, |sheet| sheet.fresh());
    let mut list = List::new(account, numbers, format!("about {id}"));
    let file = sheet.and_then(|sheet| sheet.file());
    let file = file.filter(|_| !fresh.is_gone());
    if let (Some(sheet), Some(file)) = (sheet, file) {
        rows(account, desk, (sheet, file), when, &mut list);
    }
    let title = file.map_or_else(|| "File".to_owned(), name);
    let mut view = listing(title, None, list);
    view.status = state(desk, id);
    view
}

/// What is happening to a file, or how old this is.
pub(super) fn state(desk: &Desk, id: &Id) -> Option<String> {
    let drive = desk.drive();
    let Some(sheet) = drive.file(id) else {
        return Some(LOADING.to_owned());
    };
    let words = if sheet.fresh().is_gone() {
        return age(drive, sheet.fresh(), sheet.is_reading());
    } else if desk.is_looking(id) {
        "Looking whether the file says where it was taken…"
    } else if desk.is_changing(id) {
        "One moment…"
    } else {
        return age(drive, sheet.fresh(), sheet.is_reading());
    };
    Some(words.to_owned())
}

fn rows(
    account: &Account,
    desk: &Desk,
    (sheet, file): (&Sheet, &File),
    when: (i64, Offset<'_>),
    list: &mut List<'_>,
) {
    let number = account.number;
    let user = &account.kept.user;
    list.row("sort", sort(file), weight(file));
    let by = format!("Saved by {}", who(account, &file.saved_by));
    list.row("saved", by, "").at = Some(file.saved_at);
    list.row("made", "Added", "").at = Some(file.created_at);
    list.row("place", "Who can read it", place(account, file));
    if file.conflicts > 0 {
        let words = "Decide in the desktop app which one to keep.";
        list.row("conflicts", conflicts(file.conflicts), words);
    }
    if let Err(why) = (Rights { file, user }).read() {
        list.row("why", "", why.message());
    } else {
        copies(number, desk, (sheet, file), list);
    }
    let is_online = desk.drive().is_online();
    google::links(account, (sheet, file), is_online, when, list);
    moving::offer_version(account, file, list);
    changing::offer(account, file, list);
    moving::offer(account, desk, list);
}

fn copies(number: u64, desk: &Desk, (sheet, file): (&Sheet, &File), list: &mut List<'_>) {
    let id = &file.id;
    if can_stay(sheet) {
        let kept = desk.drive().kept(id) == Some(true);
        let turn = action(number, Act::Keep(id.clone(), !kept));
        let words = "It opens without a connection too.";
        let row = list.tap("keep", "Keep on this phone", words, turn, "Switch");
        row.check = Some(kept);
        row.sign = Sign::Switch;
    }
    if sheet.shown().is_some_and(|shown| shown.bytes) {
        let save = action(number, Act::Save(id.clone()));
        list.tap("save", "Save a copy", "", save, "Save");
    }
}
