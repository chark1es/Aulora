//! The files of a workspace on a phone: finding them, and showing what they hold. `aulora-drive`
//! keeps all of it current and decides what is allowed. This says what each screen shows and
//! what a tap means. A phone shows files, and the desktop changes what is in them.

mod about;
mod adding;
mod changing;
mod desks;
mod google;
mod handing;
mod loads;
mod moving;
mod paging;
mod reading;

use aulora_account::{Account, Accounts, Do, Now, Standing};
use aulora_api::{
    Id,
    documents::TextKind,
    files::{File, FilePlace, Format, Shelf},
};
use aulora_client_connections::day::Offset;
use aulora_client_edit::region::Region;
use aulora_client_files::{
    pages::MISSING,
    shelf::{Badge as Mark, Entry, badge},
    viewer::{Viewer, kind},
    words::{clean, size},
};
use aulora_drive::{Drive, Fresh, Sheet, Take};
use aulora_people::Of;
use serde::{Deserialize, Serialize};

pub(crate) use self::{
    adding::is_file,
    desks::{Desk, Desks, SLOT},
    loads::is_load,
};
pub use self::{
    adding::{Goes, MOST_AT_ONCE, Way},
    changing::Text,
    desks::{Back, Copied, Copying, Job},
    google::Does,
};
use self::{
    desks::{UNKEPT, VIEW, Wanted},
    reading::{COLUMNS, Piece, Reading, alone, clip, columns, is_cut},
};
use crate::{
    Client, Numbers,
    asking::{Choice, Pick},
    chat::Hint,
    files::Page,
    pictures::What,
    playing,
    rows::List,
    sections::Outcome,
    view::{Action, Badge, Button, Kind, Row, Shape, Spot, View, Wide},
};

/// What can be open of files.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pane {
    /// Where someone finds a file.
    Home,
    List(Place),
    File(Id),
    /// The film of it that plays, as large as the window.
    Film(Id),
    /// What is known about a file, and what someone can do with it.
    About(Id),
    /// Everything in one row of a table: the file, the table and the row.
    Row(Id, usize, usize),
    /// One page of a PDF, from zero, as large as someone wants it.
    Page(Id, u32),
    Name(Id),
    /// Who may use it by name.
    Sharing(Id),
    Versions(Id),
    /// An older one.
    Version(Id, i64),
    /// Whether others may read a picture as it is, by the number of the change that waits.
    Question(u64),
    /// The same about files that someone adds.
    Telling(u64),
    /// Whether a picture may leave Aulora with its place, by the number of its load.
    Handing(u64),
    /// Everything that is on its way to Drive, and one of it.
    Moving,
    Transfer(u64),
    /// What someone has at Google Drive.
    Google,
    /// What they have to read before a file is linked, by its name at Google. That may not be in
    /// a file which isn't sealed.
    #[serde(skip)]
    Linking(String),
    /// A Google document, and everything in one row of a table of it.
    Doc(Id),
    DocRow(Id, usize, usize),
    /// Whether this link of a file is to end.
    Ending(Id, Id),
}

/// A list of files. The server has no folders.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Place {
    Recent,
    Mine,
    /// What others gave this person by name.
    Shared,
    Channel(Id),
    Deleted,
}

/// What a tap means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Open(Pane),
    /// Shows more of a list, or of what was found.
    More(Place),
    MoreFound,
    /// Shows more of what this file holds.
    MoreOf(Id),
    /// Shows this table of a workbook, or the columns from this one on.
    Sheet(Id, usize),
    Columns(Id, usize),
    /// Whether this phone keeps the file for reading without a connection.
    Keep(Id, bool),
    Save(Id),
    SaveVersion(Id, i64),
    /// Gives it the name that is in the field.
    Rename(Id),
    Move(Id, FilePlace),
    /// Whether this person may edit it. Without that, they lose it.
    Share(Id, Id, Option<bool>),
    Delete(Id),
    Undelete(Id),
    /// Makes this version the current one.
    Restore(Id, i64),
    Answer(u64, Take),
    /// Lets someone choose files for this, in the end from there.
    Add(Goes),
    AddFrom(Goes, Way),
    /// The answer about files that someone adds.
    Tell(u64, Take),
    /// The answer about a loaded picture that leaves Aulora.
    Hand(u64, Take),
    Pause(u64, bool),
    UploadAgain(u64),
    /// Nobody wants this file to go to Drive any more.
    Cancel(u64),
    /// Something with Google Drive.
    Google(Does),
}

impl Pane {
    /// Whether it is there again after a restart.
    pub(crate) fn lasts(&self) -> bool {
        !matches!(
            self,
            Self::Question(_)
                | Self::Telling(_)
                | Self::Handing(_)
                | Self::Transfer(_)
                | Self::Linking(_)
                | Self::Film(_)
                | Self::Ending(..)
        )
    }

    /// The list of people whose search stands above this screen.
    pub(crate) fn list(&self) -> Option<Of> {
        matches!(self, Self::Sharing(_)).then_some(Of::Choice)
    }

    /// The file whose people stand on this screen.
    pub(crate) fn shared(&self) -> Option<&Id> {
        match self {
            Self::Sharing(id) => Some(id),
            _ => None,
        }
    }

    /// The file that it is about.
    fn file(&self) -> Option<&Id> {
        match self {
            Self::File(id)
            | Self::Film(id)
            | Self::About(id)
            | Self::Row(id, ..)
            | Self::Page(id, _)
            | Self::Name(id)
            | Self::Sharing(id)
            | Self::Versions(id)
            | Self::Version(id, _)
            | Self::Ending(id, _) => Some(id),
            Self::Home
            | Self::List(_)
            | Self::Question(_)
            | Self::Telling(_)
            | Self::Handing(_)
            | Self::Moving
            | Self::Transfer(_)
            | Self::Google
            | Self::Linking(_)
            | Self::Doc(_)
            | Self::DocRow(..) => None,
        }
    }
}

const OFFLINE: &str = "You’re offline, so this can be old.";
const NOT_HERE: &str = "You’re offline, and this isn’t here yet.";
const LOADING: &str = "Loading…";
const APPROXIMATE: &str =
    "Lines and pages can break elsewhere than in the program it was made with.";
const CUT: &str = "This table is too large to show all of it. Save the file to see the rest.";

fn action(account: u64, act: Act) -> Action {
    Action::Drive(account, act)
}

fn open(account: u64, pane: Pane) -> Action {
    action(account, Act::Open(pane))
}

/// The row at the top of a workspace that leads here. Files are there for every member: what an
/// operator can switch off is only the connection with Google Drive.
pub(crate) fn rows(account: &Account, numbers: &mut Numbers) -> Vec<Row> {
    let mut list = List::new(account, numbers, "drive".into());
    let first = open(account.number, Pane::Home);
    list.tap("first", "Drive", "", first, "Open");
    list.rows
}

impl Place {
    fn shelf(&self) -> Shelf {
        match self {
            Self::Recent => Shelf::Recent,
            Self::Mine | Self::Shared => Shelf::Mine,
            Self::Channel(id) => Shelf::Channel(id.clone()),
            Self::Deleted => Shelf::Deleted,
        }
    }

    /// Where something goes that someone adds here.
    fn takes(&self) -> Option<FilePlace> {
        match self {
            Self::Mine => Some(FilePlace::Private),
            Self::Channel(id) => Some(FilePlace::Channel(id.clone())),
            Self::Recent | Self::Shared | Self::Deleted => None,
        }
    }

    /// Whether a file of that shelf belongs here.
    fn has(&self, file: &File, me: &Id) -> bool {
        match self {
            Self::Mine => file.owner == *me,
            Self::Shared => file.owner != *me,
            _ => true,
        }
    }

    fn title(&self, account: &Account) -> String {
        let title = match self {
            Self::Recent => "Recent",
            Self::Mine => "My files",
            Self::Shared => "Shared with me",
            Self::Deleted => "Deleted files",
            Self::Channel(id) => {
                let channel = account.lists.channel(id);
                let title = channel.map(|channel| account.lists.title(channel));
                return title.unwrap_or_else(|| "Files of a channel".to_owned());
            }
        };
        title.to_owned()
    }

    fn empty(&self) -> &'static str {
        match self {
            Self::Recent => "Files that you or others saved last show up here.",
            Self::Mine => "You have no files yet.",
            Self::Shared => "Nobody has shared a file with you by name yet.",
            Self::Channel(_) => "This channel has no files yet.",
            Self::Deleted => "Nothing was deleted in the last 30 days.",
        }
    }
}

fn name(file: &File) -> String {
    let name = file.name.as_deref().map(clean).unwrap_or_default();
    if name.is_empty() {
        "File without a name".to_owned()
    } else {
        name
    }
}

fn weight(file: &File) -> String {
    size(u64::try_from(file.size).unwrap_or_default())
}

/// What kind of file it is, in a word or two.
fn sort(file: &File) -> &'static str {
    match file.format {
        Format::Docx => "Word document",
        Format::Xlsx => "Excel workbook",
        Format::Pptx => "PowerPoint presentation",
        Format::Pdf => "PDF",
        Format::Png | Format::Jpeg | Format::Gif | Format::Webp => "Picture",
        Format::Text => match kind(file.name.as_deref().unwrap_or_default()) {
            TextKind::Csv => "Table",
            TextKind::Code => "Code",
            TextKind::Text | TextKind::Markdown => "Text",
        },
        Format::Film => "Video",
        Format::Sound => "Sound",
        Format::Other => "File",
    }
}

/// What it is for another app. The ending of a text says more than this could.
fn mime(format: Format) -> Option<String> {
    const OFFICE: &str = "application/vnd.openxmlformats-officedocument.";
    let mime = match format {
        Format::Docx => return Some(format!("{OFFICE}wordprocessingml.document")),
        Format::Xlsx => return Some(format!("{OFFICE}spreadsheetml.sheet")),
        Format::Pptx => return Some(format!("{OFFICE}presentationml.presentation")),
        Format::Pdf => "application/pdf",
        Format::Png => "image/png",
        Format::Jpeg => "image/jpeg",
        Format::Gif => "image/gif",
        Format::Webp => "image/webp",
        Format::Text | Format::Film | Format::Sound | Format::Other => return None,
    };
    Some(mime.to_owned())
}

fn conflicts(count: u32) -> String {
    match count {
        1 => "Another version waits for a decision".to_owned(),
        _ => format!("{count} other versions wait for a decision"),
    }
}

fn who(account: &Account, user: &Id) -> String {
    if *user == account.kept.user {
        "You".to_owned()
    } else {
        account.lists.called(user).to_owned()
    }
}

/// A list that can grow, and what it says about itself.
fn listing(title: impl Into<String>, spot: Option<Spot>, list: List<'_>) -> View {
    View {
        shape: Shape {
            title: title.into(),
            goes_back: true,
            is_list: true,
            spot,
            ..Shape::default()
        },
        status: None,
        busy: false,
        rows: list.rows,
    }
}

fn file_row(account: &Account, file: &File, list: &mut List<'_>) {
    let number = account.number;
    let mark = badge(file);
    let detail = match mark {
        Some(Mark::Broken(why)) => why.message().to_owned(),
        _ => format!("{}, {}", who(account, &file.saved_by), weight(file)),
    };
    let key = format!("file {}", file.id);
    let row = list.row(&key, name(file), detail);
    row.at = Some(file.saved_at);
    // Nobody can look into one that is deleted.
    if file.deleted_at.is_none() {
        row.tap = Some((open(number, Pane::File(file.id.clone())), "Open"));
        row.more = Some(open(number, Pane::About(file.id.clone())));
    } else if let Some(back) = changing::undelete(account, file) {
        row.tap = Some((back, "Bring it back"));
    }
    if let Some(Mark::Conflicts(count)) = mark {
        row.badge = Some(Badge {
            count: Some(count.to_string()),
            spoken: conflicts(count),
        });
    }
}

/// How old something is, if it isn't as the server has it. With `is_reading` the phone is still
/// looking whether it has it.
fn age(drive: &Drive, fresh: &Fresh, is_reading: bool) -> Option<String> {
    let words = match fresh {
        Fresh::Now => return None,
        Fresh::Gone(why) => why.as_str(),
        Fresh::Old(_) => OFFLINE,
        Fresh::Loading if drive.is_online() || is_reading => LOADING,
        Fresh::Loading => NOT_HERE,
    };
    Some(words.to_owned())
}

fn home(account: &Account, numbers: &mut Numbers, desk: &Desk) -> View {
    let number = account.number;
    let drive = desk.drive();
    let mut list = List::new(account, numbers, "drive".into());
    let is_search = !desk.words.trim().is_empty();
    let status = if is_search {
        found(account, desk, &mut list)
    } else {
        moving::offer(account, desk, &mut list);
        let mut place = |place: Place| {
            let key = format!("place {place:?}");
            let title = place.title(account);
            list.tap(&key, title, "", open(number, Pane::List(place)), "Open");
        };
        place(Place::Recent);
        place(Place::Mine);
        place(Place::Shared);
        place(Place::Deleted);
        google::offer(number, desk, &mut list);
        let channels: Vec<_> = account.lists.channels().cloned().collect();
        let entries = drive.entries(&channels).into_iter();
        let channels = entries.filter_map(|entry| match entry {
            Entry::Shelf(Shelf::Channel(id)) => Some(Place::Channel(id)),
            _ => None,
        });
        let channels: Vec<Place> = channels.collect();
        if !channels.is_empty() {
            list.heading("Channels");
        }
        for channel in channels {
            let key = format!("place {channel:?}");
            let title = channel.title(account);
            let to = open(number, Pane::List(channel));
            list.tap(&key, title, "", to, "Open");
        }
        None
    };
    let mut view = listing("Drive", Some(Spot::Drive(number)), list);
    view.shape.fields = vec![Kind::FindFile];
    view.shape.buttons = moving::add_button(account, &Place::Mine)
        .into_iter()
        .collect();
    let unkept = || drive.is_unkept().then(|| UNKEPT.to_owned());
    view.status = status.or_else(unkept);
    view
}

/// The rows of what was found, and what there is to say about it.
fn found(account: &Account, desk: &Desk, list: &mut List<'_>) -> Option<String> {
    let search = desk.drive().found(VIEW);
    let files = search.map(|search| search.files()).unwrap_or_default();
    for file in files {
        file_row(account, file, list);
    }
    let Some(search) = search.filter(|_| !desk.is_waiting()) else {
        return Some("Searching…".to_owned());
    };
    if search.has_more() && !search.is_busy() {
        let more = action(account.number, Act::MoreFound);
        list.tap("more", "Search further", "", more, "Search");
    }
    if let Some(problem) = search.problem() {
        return Some(problem.to_owned());
    }
    let words = if search.is_offline() {
        "You’re offline, so only the lists on this phone were searched."
    } else if search.is_busy() {
        "Searching…"
    } else if !files.is_empty() {
        return None;
    } else if search.has_more() {
        "Nothing yet. There are more files to look through."
    } else {
        "No file has a name like this."
    };
    Some(words.to_owned())
}

fn shelf(account: &Account, numbers: &mut Numbers, desk: &Desk, place: &Place) -> View {
    let number = account.number;
    let drive = desk.drive();
    let own = drive.list(&place.shelf());
    let mut list = List::new(account, numbers, format!("files {place:?}"));
    moving::offer(account, desk, &mut list);
    let above = list.rows.len();
    let files = own.map(|own| own.files()).unwrap_or_default();
    let files = files.iter().filter(|file| place.has(file, drive.me()));
    for file in files {
        file_row(account, file, &mut list);
    }
    let is_empty = list.rows.len() == above;
    let has_more = own.is_some_and(|own| own.has_more());
    if has_more {
        let more = action(number, Act::More(place.clone()));
        list.tap("more", "Show more", "", more, "Show");
    }
    let mut view = listing(place.title(account), Some(Spot::Files(number)), list);
    view.shape.buttons = moving::add_button(account, place).into_iter().collect();
    let empty = (is_empty && !has_more).then(|| place.empty().to_owned());
    view.status = match own {
        Some(own) => age(drive, own.fresh(), own.is_reading()).or(empty),
        None => Some(LOADING.to_owned()),
    };
    view
}

/// Why nothing of a file is here, or not all of it.
fn state(desk: &Desk, sheet: &Sheet) -> Option<String> {
    let drive = desk.drive();
    if let Fresh::Gone(why) = sheet.fresh() {
        return Some(why.clone());
    }
    let (Some(file), Some(shown)) = (sheet.file(), sheet.shown()) else {
        return age(drive, sheet.fresh(), sheet.is_reading());
    };
    let problem = sheet.problem(file.revision);
    if let Some(problem) = problem.or(desk.paging.problem(&file.id)) {
        return Some(problem.to_owned());
    }
    let is_here = match shown.viewer {
        Viewer::Pages(_) => desk.paging.column(&file.id).is_some(),
        Viewer::Picture | Viewer::Film | Viewer::Sound | Viewer::Nothing => true,
        _ => sheet.content().is_some(),
    };
    if !is_here && !drive.is_online() && !sheet.is_reading() {
        return Some(NOT_HERE.to_owned());
    }
    let revision = sheet.content().map_or(file.revision, |(own, _)| own);
    match sheet.progress(revision) {
        (here, Some(all)) if here < all => {
            Some(format!("Loading, part {} of {all}", (here + 1).min(all)))
        }
        _ if !is_here => Some(LOADING.to_owned()),
        _ => age(drive, sheet.fresh(), sheet.is_reading()),
    }
}

/// The version of this file that a player can get, if it is a film or a sound.
fn playable(desk: &Desk, id: &Id) -> Option<What> {
    let sheet = desk.drive().file(id)?;
    let (file, shown) = (sheet.file()?, sheet.shown()?);
    let plays = shown.bytes && matches!(shown.viewer, Viewer::Film | Viewer::Sound);
    plays.then(|| What::Drive(id.clone(), file.revision))
}

fn opened(account: &Account, numbers: &mut Numbers, desk: &Desk, id: &Id) -> View {
    let number = account.number;
    let drive = desk.drive();
    let sheet = drive.file(id);
    let file = sheet.and_then(|sheet| sheet.file());
    let title = file.map_or_else(|| "File".to_owned(), name);
    let status = match sheet {
        Some(sheet) => state(desk, sheet),
        None => Some(LOADING.to_owned()),
    };
    let is_gone = sheet.is_none_or(|sheet| sheet.fresh().is_gone());
    let (Some(sheet), Some(file), false) = (sheet, file, is_gone) else {
        let mut view = listing(title, None, List::new(account, numbers, String::new()));
        view.status = status;
        return view;
    };
    let shown = sheet.shown();
    let mut buttons = vec![];
    if shown.is_some_and(|shown| shown.bytes) {
        buttons.push(Button::other(action(number, Act::Save(id.clone())), "Save"));
    }
    let more = open(number, Pane::About(id.clone()));
    buttons.push(Button::other(more, "Details"));
    let detail = format!("{}, {}", sort(file), weight(file));
    let picture = shown.is_some_and(|shown| shown.viewer == Viewer::Picture);
    let picture = picture.then(|| (number, What::Drive(id.clone(), file.revision)));
    if picture.is_some() || playable(desk, id).is_some() {
        return View {
            shape: Shape {
                title,
                text: Some(detail),
                buttons,
                goes_back: true,
                picture,
                ..Shape::default()
            },
            status,
            busy: false,
            rows: vec![],
        };
    }
    let mut list = List::new(account, numbers, format!("file {id}"));
    let by = format!("{detail}, {}", who(account, &file.saved_by));
    list.row("what", "", by).at = Some(file.saved_at);
    if file.conflicts > 0 {
        let words = format!("{}. Decide in the desktop app.", conflicts(file.conflicts));
        list.row("conflicts", "", words);
    }
    google::warn(number, sheet, file, &mut list);
    if let Some(why) = shown.and_then(|shown| shown.why.as_ref()) {
        list.row("why", "", why.message());
    }
    if shown.is_some_and(|shown| shown.approximate) {
        list.row("approximate", "", APPROXIMATE);
    }
    pages(number, desk, file, &mut list);
    if let Some(reading) = desk.reading(id) {
        held(number, id, reading, Some(Pane::Row), &mut list);
        let is_whole = status.is_none() && sheet.content().is_some();
        if is_whole && reading.pieces.is_empty() {
            list.row("empty", "", "This file is empty.");
        }
    }
    let mut view = listing(title, Some(Spot::File(number)), list);
    view.shape.buttons = buttons;
    view.status = status;
    view
}

/// The pages of a PDF, which the server draws.
fn pages(number: u64, desk: &Desk, file: &File, list: &mut List<'_>) {
    let Some(column) = desk.paging.column(&file.id) else {
        return;
    };
    for at in 0..column.len() {
        let (Some(page), Ok(index)) = (Page::new(column, at), u32::try_from(at)) else {
            continue;
        };
        let text = desk.paging.text(&file.id, index);
        let has_holes = text.is_some_and(|text| text.missing);
        let text = text.map(|text| text.text.trim());
        let words = page.problem.or(text).unwrap_or_default();
        let row = list.row(&format!("page {at}"), page.label, words);
        if page.problem.is_none() {
            // Fine enough for the shape of any page.
            const WIDE: f32 = 1_000.;
            row.wide = Some(Wide {
                account: number,
                what: What::Page(file.id.clone(), file.revision, index),
                shape: (WIDE as u32, column.height(at, WIDE) as u32),
            });
            let to = open(number, Pane::Page(file.id.clone(), index));
            row.tap = Some((to, "Show it larger"));
        }
        if has_holes {
            list.row(&format!("holes {at}"), "", MISSING);
        }
    }
}

/// A page by itself.
fn one_page(account: &Account, desk: &Desk, id: &Id, at: u32) -> View {
    let number = account.number;
    let sheet = desk.drive().file(id);
    let file = sheet.and_then(|sheet| sheet.file());
    let column = desk.paging.column(id);
    let page = column.and_then(|column| Page::new(column, at as usize));
    let picture = file
        .zip(page.as_ref())
        .filter(|(_, page)| page.problem.is_none());
    let picture = picture.map(|(file, _)| What::Page(id.clone(), file.revision, at));
    let status = match sheet {
        Some(sheet) => state(desk, sheet),
        None => Some(LOADING.to_owned()),
    };
    // The next version can have fewer pages.
    let gone = || "This page isn’t there any more.".to_owned();
    let status = status.or_else(|| picture.is_none().then(gone));
    View {
        shape: Shape {
            title: page.map_or_else(|| format!("Page {}", at + 1), |page| page.label),
            goes_back: true,
            picture: picture.map(|what| (number, what)),
            ..Shape::default()
        },
        status,
        busy: false,
        rows: vec![],
    }
}

/// Lines and tables, as far as someone wanted to see them. Of an older version there is only the
/// beginning, and nothing to choose. `whole` is the screen for a whole row of a table.
fn held(
    number: u64,
    id: &Id,
    reading: &Reading,
    whole: Option<fn(Id, usize, usize) -> Pane>,
    list: &mut List<'_>,
) {
    let is_current = whole.is_some();
    let pick = |title: &str, options: Vec<Choice>| {
        let pick = Pick {
            title: title.to_owned(),
            text: None,
            options,
        };
        Action::Pick(number, Box::new(pick))
    };
    if is_current && reading.is_book && reading.tables.len() > 1 {
        let sheets = reading.tables.iter().enumerate();
        let sheets = sheets.map(|(at, table)| {
            let then = action(number, Act::Sheet(id.clone(), at));
            Choice::new(clip(&table.name), at == reading.sheet, then)
        });
        let sheets = pick("Sheets", sheets.collect());
        let name = reading.tables.get(reading.sheet);
        let name = name.map(|table| clip(&table.name)).unwrap_or_default();
        list.tap("sheet", "Sheet", name, sheets, "Choose another");
    }
    let groups = reading.groups();
    if is_current && groups.len() > 1 {
        let shown = groups.iter().find(|(from, _)| *from == reading.column);
        let shown = shown.map_or("", |(_, name)| name.as_str()).to_owned();
        let options = groups.iter().map(|(from, name)| {
            let then = action(number, Act::Columns(id.clone(), *from));
            Choice::new(name.clone(), *from == reading.column, then)
        });
        let columns = pick("Columns", options.collect());
        list.tap("columns", "Columns", shown, columns, "Choose others");
    }
    let table = reading.tables.get(reading.sheet);
    if table.is_some_and(|table| reading.is_book && is_cut(table)) {
        list.row("cut", "", CUT);
    }
    if let Some(head) = reading.head().filter(|_| !reading.pieces.is_empty()) {
        list.row("head", "", "").cells = Some(head);
    }
    for (at, piece) in reading.pieces.iter().take(reading.most).enumerate() {
        let key = format!("piece {at}");
        match piece {
            Piece::Line(line) => {
                list.line(&key, line.clone());
            }
            Piece::Row(table, row) => {
                let own = list.row(&key, "", "");
                own.cells = reading.cells(*table, *row);
                let columns = reading.tables.get(*table).map_or(0, |own| own.columns);
                let is_cut = own.cells.as_ref().is_some_and(|own| own.is_cut());
                if let Some(whole) = whole.filter(|_| columns > COLUMNS || is_cut) {
                    let to = open(number, whole(id.clone(), *table, *row));
                    own.tap = Some((to, "Show the whole row"));
                }
            }
        }
    }
    let has_wide = reading.tables.iter().any(|table| table.columns > COLUMNS);
    if !is_current && (reading.pieces.len() > reading.most || has_wide) {
        list.row(
            "rest",
            "",
            "This is only a part of it. Save a copy to see the rest.",
        );
    } else if reading.pieces.len() > reading.most {
        let more = action(number, Act::MoreOf(id.clone()));
        list.tap("more", "Show more", "", more, "Show");
    }
}

/// Everything in one row of a table, one below the other.
fn whole_row(
    account: &Account,
    numbers: &mut Numbers,
    (id, table, row): (&Id, usize, usize),
    (reading, state): (Option<&Reading>, Option<String>),
) -> View {
    let mut list = List::new(account, numbers, format!("row {id} {table} {row}"));
    let own = reading.and_then(|reading| Some((reading, reading.tables.get(table)?)));
    let title = reading.map_or_else(|| "Row".to_owned(), |reading| reading.row_name(row));
    if let Some((reading, own)) = own {
        for column in 0..columns(own) {
            let cell = own.get(row, column);
            let Some(cell) = cell.filter(|cell| !cell.shown.is_empty()) else {
                continue;
            };
            let mut under = reading.column_name(table, column);
            if let Some(note) = &cell.note {
                under = format!("{under}. {}", clip(note));
            }
            let (words, is_cut) = alone(&cell.shown);
            if is_cut {
                under.push_str(". This is only the beginning. Save a copy to see the rest.");
            }
            list.row(&format!("cell {column}"), words, under);
        }
    }
    let is_empty = list.rows.is_empty();
    let mut view = listing(title, None, list);
    // The next version can have fewer rows.
    let empty = is_empty.then(|| "This row isn’t there any more.".to_owned());
    view.status = state.or(empty);
    view
}

impl Client {
    pub(crate) fn drive_view(
        &mut self,
        account: u64,
        pane: &Pane,
        notice: Option<String>,
    ) -> Option<View> {
        let (now, is_iphone) = (self.now, self.is_iphone);
        let own = self.accounts.account(account)?;
        let desk = self.sections.drive.of(account)?;
        let numbers = &mut self.numbers;
        let mut view = match pane {
            Pane::Home => home(own, numbers, desk),
            Pane::List(place) => shelf(own, numbers, desk, place),
            Pane::File(file) | Pane::Film(file) => opened(own, numbers, desk, file),
            Pane::About(file) => {
                let offset: Offset<'_> = &self.zone.offset;
                let when = (crate::people::time(own, now), offset);
                about::view(own, numbers, desk, file, when)
            }
            Pane::Row(file, table, row) => {
                let sheet = desk.drive().file(file);
                let state = sheet.and_then(|sheet| state(desk, sheet));
                let what = (desk.reading(file), state);
                whole_row(own, numbers, (file, *table, *row), what)
            }
            Pane::Page(file, page) => one_page(own, desk, file, *page),
            Pane::Name(file) => changing::renaming(own, desk, file),
            Pane::Sharing(file) => {
                let people = &self.sections.people.of(account)?.people;
                let time = crate::people::time(own, now);
                changing::sharing(own, numbers, desk, people, (file, time))
            }
            Pane::Versions(file) => changing::versions(own, numbers, desk, file),
            Pane::Version(file, version) => changing::version(own, numbers, desk, (file, *version)),
            Pane::Question(change) => changing::question(own, desk, *change),
            Pane::Telling(group) => moving::question(own, desk, *group),
            Pane::Handing(load) => handing::question(account, desk, *load, is_iphone),
            Pane::Moving => moving::view(own, numbers, desk),
            Pane::Transfer(file) => moving::one(own, numbers, desk, *file),
            Pane::Google => google::view(own, numbers, desk),
            Pane::Linking(file) => google::linking(own, numbers, desk, file),
            Pane::Doc(doc) => google::doc(own, numbers, desk, doc),
            Pane::Ending(file, link) => google::ending(account, desk, (file, link)),
            Pane::DocRow(doc, table, row) => {
                let what = (desk.doc_reading(doc), google::doc_state(desk, doc));
                whole_row(own, numbers, (doc, *table, *row), what)
            }
        };
        if let Pane::File(file) | Pane::Film(file) = pane
            && let Some(what) = playable(desk, file)
        {
            self.with_player(account, &what, &mut view);
        }
        if let Pane::Film(_) = pane {
            view = playing::alone(view);
        }
        view.status = notice.or(view.status);
        Some(view)
    }

    /// The account whose files are searched on the screen on top.
    pub(crate) fn finds_files(&self) -> Option<u64> {
        let is_home = matches!(self.panes.top()?, crate::Pane::Drive(Pane::Home));
        is_home.then(|| self.panes.here().copied()).flatten()
    }

    /// Lets the files of an account decide something, and passes on what they want.
    fn with_files(
        &mut self,
        account: u64,
        now: Now,
        act: impl FnOnce(&mut Drive, aulora_drive::Now) -> aulora_drive::Out,
    ) -> Vec<Do> {
        let Some(desk) = self.sections.drive.of_mut(account) else {
            return vec![];
        };
        let outcome = desk.call(&mut self.accounts, now, act);
        self.take(outcome)
    }

    fn with_desk(
        &mut self,
        account: u64,
        act: impl FnOnce(&mut Desk, &mut Accounts) -> Outcome,
    ) -> Vec<Do> {
        let Some(desk) = self.sections.drive.of_mut(account) else {
            return vec![];
        };
        let outcome = act(desk, &mut self.accounts);
        self.take(outcome)
    }

    fn with_reading(&mut self, account: u64, file: &Id, change: impl FnOnce(&mut Reading)) {
        let desk = self.sections.drive.of_mut(account);
        if let Some(reading) = desk.and_then(|desk| desk.reading_mut(file)) {
            change(reading);
        }
    }

    pub(crate) fn drive_act(&mut self, account: u64, act: &Act, now: Now) -> Vec<Do> {
        self.notice = None;
        match act {
            Act::Open(pane) => {
                // Whoever opens something begins at its top.
                match pane {
                    Pane::Home => self.spots.remove(&Spot::Drive(account)),
                    Pane::List(_) => self.spots.remove(&Spot::Files(account)),
                    Pane::File(_) | Pane::Doc(_) => self.spots.remove(&Spot::File(account)),
                    _ => None,
                };
                self.panes.push(account, crate::Pane::Drive(pane.clone()));
                vec![]
            }
            Act::More(place) => {
                let shelf = place.shelf();
                self.with_files(account, now, |drive, now| drive.more(&shelf, now))
            }
            Act::MoreFound => {
                self.with_files(account, now, |drive, now| drive.find_more(VIEW, now))
            }
            Act::MoreOf(file) => {
                self.with_reading(account, file, Reading::show_more);
                vec![]
            }
            Act::Sheet(file, sheet) => {
                self.with_reading(account, file, |reading| reading.show_sheet(*sheet));
                self.spots.remove(&Spot::File(account));
                vec![]
            }
            Act::Columns(file, from) => {
                self.with_reading(account, file, |reading| reading.show_columns(*from));
                vec![]
            }
            Act::Keep(file, keep) => self.keep_file(account, file, *keep, now),
            Act::Save(file) => {
                let hint = self.saving_file(account, file);
                self.hints.extend(hint);
                vec![]
            }
            Act::SaveVersion(file, version) => {
                let hint = self.saving_version(account, file, *version);
                self.hints.extend(hint);
                vec![]
            }
            Act::Rename(_)
            | Act::Move(..)
            | Act::Share(..)
            | Act::Delete(_)
            | Act::Undelete(_)
            | Act::Restore(..)
            | Act::Answer(..) => self.change_act(account, act, now),
            Act::Hand(load, take) => self.hand(account, *load, *take),
            Act::Add(_)
            | Act::AddFrom(..)
            | Act::Tell(..)
            | Act::Pause(..)
            | Act::UploadAgain(_)
            | Act::Cancel(_) => self.moving_act(account, act, now),
            Act::Google(what) => self.google_act(account, what, now),
        }
    }

    fn keep_file(&mut self, account: u64, file: &Id, keep: bool, now: Now) -> Vec<Do> {
        let Some(desk) = self.sections.drive.of_mut(account) else {
            return vec![];
        };
        let accounts = &mut self.accounts;
        let (result, outcome) = desk.with(accounts, now, |drive, now| drive.keep(file, keep, now));
        let out = self.take(outcome);
        if let Err(why) = result {
            self.tell(&why);
        }
        out
    }

    fn saving_file(&self, account: u64, id: &Id) -> Option<Hint> {
        let drive = self.sections.drive.of(account)?.drive();
        let file = drive.file(id)?.file()?;
        Some(Hint::Save {
            account,
            file: What::Drive(id.clone(), file.revision),
            name: name(file),
            mime: mime(file.format),
            size: u64::try_from(file.size).unwrap_or_default(),
        })
    }

    // What an app loads of a file.

    pub(crate) fn load_of_drive(
        &mut self,
        account: u64,
        what: &What,
        side: u32,
        now: Now,
    ) -> (Option<u64>, Vec<Do>) {
        let Some(desk) = self.sections.drive.of_mut(account) else {
            return (None, vec![]);
        };
        let (load, outcome) = desk.load(&mut self.accounts, what, side, now);
        let mut out = self.take(outcome);
        self.settled(&mut out, now);
        (load, out)
    }

    pub(crate) fn wrote_of_drive(&mut self, account: u64, load: u64, now: Now) -> Vec<Do> {
        let Some(desk) = self.sections.drive.of_mut(account) else {
            return vec![];
        };
        let outcome = desk.wrote(&mut self.accounts, load, now);
        let mut out = self.take(outcome);
        self.settled(&mut out, now);
        out
    }

    /// A player has the last part, and wants the one that begins at `from`.
    pub(crate) fn wants_of_drive(
        &mut self,
        account: u64,
        load: u64,
        from: u64,
        now: Now,
    ) -> Vec<Do> {
        let Some(desk) = self.sections.drive.of_mut(account) else {
            return vec![];
        };
        let outcome = desk.wants(&mut self.accounts, (load, from), now);
        let mut out = self.take(outcome);
        self.settled(&mut out, now);
        out
    }

    /// Only stops it. What comes of that still has to go through [`Client::settled`].
    pub(crate) fn leave_of_drive(&mut self, account: u64, load: u64, now: Now) -> Vec<Do> {
        let Some(desk) = self.sections.drive.of_mut(account) else {
            return vec![];
        };
        let outcome = desk.stop(&mut self.accounts, load, now);
        self.take(outcome)
    }

    pub(crate) fn stop_of_drive(&mut self, account: u64, load: u64, now: Now) -> Vec<Do> {
        let mut out = self.leave_of_drive(account, load, now);
        self.settled(&mut out, now);
        out
    }

    /// Closes the screens that have nothing to show any more.
    fn close_gone(&mut self, account: u64) {
        let desk = self.sections.drive.of_mut(account);
        for gone in desk.map(Desk::closing).unwrap_or_default() {
            self.panes.cut_in(
                &account,
                |pane| matches!(pane, crate::Pane::Drive(pane) if gone.fits(pane)),
            );
        }
    }

    /// The region that the phone is set to, as its system calls it, such as `de_DE` or `en-US`:
    /// numbers in tables are shown as people write them there. Say it at the start, and whenever
    /// the app comes to the front, before [`Self::zone`]. That shows open files anew.
    pub fn use_region(&mut self, name: &str) {
        self.region = Region::of(name);
    }

    /// Opens what the screens of every account need, and closes the rest.
    pub(crate) fn follow_drive(&mut self, now: Now) -> Vec<Do> {
        let mut out = vec![];
        for account in self.sections.drive.accounts() {
            let Some(own) = self.accounts.account(account) else {
                continue;
            };
            let is_in = own.lists.standing() != Standing::Outside;
            if !is_in {
                // Nothing of a file may stay in sight.
                self.panes
                    .cut_in(&account, |pane| matches!(pane, crate::Pane::Drive(_)));
            }
            out.extend(
                self.with_desk(account, |desk, accounts| desk.belongs(accounts, is_in, now)),
            );
            self.close_gone(account);
            let mut wanted = Wanted::default();
            let open = self.panes.open(&account);
            for pane in open {
                if let crate::Pane::Drive(pane) = pane {
                    pane.wants(&mut wanted);
                }
            }
            // Someone comes back to it from the browser.
            wanted.is_picking = matches!(open.last(), Some(crate::Pane::Drive(Pane::Google)));
            let Some(desk) = self.sections.drive.of_mut(account) else {
                continue;
            };
            let sweep = desk.sweep();
            // If its store can't be opened, nobody knows what is needed.
            let is_known = !self.rooms.unopened.contains(&account);
            self.rooms.chores.extend(sweep.filter(|_| is_known));
            let outcome = desk.follow(&mut self.accounts, wanted, self.region, now);
            let people = desk.people();
            out.extend(self.take(outcome));
            // It can have found questions about something that isn't there any more.
            self.close_gone(account);
            if !people.is_empty() {
                out.extend(self.accounts.ask_names(account, people));
            }
        }
        out
    }
}

/// Who can read a file where it is, in words.
fn place(account: &Account, file: &File) -> String {
    let lists = &account.lists;
    match &file.place {
        FilePlace::Channel(id) => {
            let channel = lists.channel(id).map(|channel| lists.title(channel));
            let channel = channel.unwrap_or_else(|| "a channel".to_owned());
            format!("In {channel}. Everyone there can read it.")
        }
        FilePlace::Private if file.owner != account.kept.user => {
            format!("{} shared it with you.", who(account, &file.owner))
        }
        FilePlace::Private => match file.people.len() {
            0 => "Only you can read it.".to_owned(),
            1 => "You and one other person can read it.".to_owned(),
            others => format!("You and {others} other people can read it."),
        },
    }
}
