//! Google Drive on a phone: the files that someone has picked there and what can become of them,
//! their Google documents, how a linked file stands, and what the sync has to tell. Connecting,
//! picking and disconnecting go through the browser, and belong to the connected accounts.

use aulora_account::{Account, Do, Now};
use aulora_api::{
    Id,
    connections::State,
    files::{DriveLink, File, FilePlace, GoogleFile, LinkStep, Picked, PickedUse},
};
use aulora_client_connections::day::{Offset, clock, local};
use aulora_client_files::{
    link::{END, Offer, Standing, asks_holder, depth, ends, gap_offers, offers, standing, turn},
    words::clean,
};
use aulora_drive::{Doc, Fresh, Google, Sheet};

use super::{
    Act, Desk, LOADING, NOT_HERE, Pane, action, age, changing, desks::Deed, held, listing, open,
    place,
};
use crate::{
    Client, Numbers,
    asking::{Ask, Choice, Pick},
    rows::List,
    services,
    view::{Action, Button, Shape, Spot, View},
};

const NO_ANSWER: &str = "Google Drive doesn’t answer for this file right now.";
/// A picture can say where it was taken, and nobody has looked at a copy yet.
const COPIES: &str = "A copy goes to My files. From there you can move it to a channel.";
const ON_DESKTOP: &str = "If you have the missing version, upload it in the desktop app.";
const PICK_AGAIN: &str = "Pick it in Google Drive again to open it";

/// What someone can do with something of Google Drive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Does {
    /// Asks once more what was picked.
    AskPicks,
    /// Copies a picked file into their own files, by its name at Google.
    Import(String),
    /// Puts a picked document into their list.
    Add(String),
    /// Asks once more for what has to be read before a file is linked.
    AskTerms(String),
    /// They have read it. The file is linked, and goes there.
    Link(String, FilePlace),
    /// Takes a document off their list. It stays at Google.
    Remove(Id),
    /// Reads a document once more.
    Read(Id),
    /// Decides something about this link of a file.
    Decide(Id, Id, LinkStep),
    /// Asks whether this link of a file is to end, with what is open on it now.
    AskToEnd(Id, Id),
    /// Yes, with what stood on the screen.
    End(Id, Id, LinkStep),
    /// Fetches a copy of a document again.
    Refresh(Id),
}

fn does(account: u64, what: Does) -> Action {
    action(account, Act::Google(what))
}

fn ask(account: u64, title: String, text: &str, word: &str, then: Does) -> Action {
    let ask = Ask {
        title,
        text: text.to_owned(),
        word: word.to_owned(),
        is_danger: false,
        then: does(account, then),
    };
    Action::Ask(account, Box::new(ask))
}

pub(super) fn pick_name(pick: &Picked) -> String {
    let name = pick.seen.as_ref().and_then(|seen| seen.name.as_deref());
    let name = name.map(clean).filter(|name| !name.trim().is_empty());
    name.unwrap_or_else(|| "A file without a name".to_owned())
}

fn doc_name(file: &GoogleFile) -> String {
    let name = file.name.as_deref().map(clean);
    let name = name.filter(|name| !name.trim().is_empty());
    name.unwrap_or_else(|| "A document without a name".to_owned())
}

pub(super) fn pick_of<'a>(google: &'a Google, drive_file: &str) -> Option<&'a Picked> {
    let mut all = google.picks()?.iter();
    all.find(|pick| pick.drive_file == drive_file)
}

fn doc_of<'a>(google: &'a Google, id: &Id) -> Option<&'a GoogleFile> {
    google.files().iter().find(|own| own.id == *id)
}

/// The row that leads here. A server that isn't set up for Google Drive has none, unless something
/// is left from before.
pub(super) fn offer(number: u64, desk: &Desk, list: &mut List<'_>) {
    let google = desk.drive().google();
    let state = google.connection().map(|own| own.state);
    let is_set_up = state.is_some_and(|state| state != State::Unavailable);
    if is_set_up || !google.files().is_empty() || !google.notices().is_empty() {
        let to = open(number, Pane::Google);
        list.tap("google", "Google Drive", "", to, "Open");
    }
}

/// How Google Drive stands, and what the row for it says.
fn stands(state: State) -> (&'static str, Option<&'static str>) {
    match state {
        State::Unavailable => ("Google Drive isn’t set up on this server.", None),
        State::NotConnected => (
            "Connect Google Drive to link files with it and to read Google documents here. Aulora \
             sees only what you pick.",
            Some("Connect Google Drive"),
        ),
        State::Lost => (
            "Google has ended the connection. Connect again with the same account.",
            Some("Connect again"),
        ),
        State::Active => ("", Some("Pick files, or disconnect")),
    }
}

pub(super) fn view(account: &Account, numbers: &mut Numbers, desk: &Desk) -> View {
    let number = account.number;
    let drive = desk.drive();
    let google = drive.google();
    let mut list = List::new(account, numbers, "google".into());
    if let Some(connection) = google.connection() {
        let (words, way) = stands(connection.state);
        let who = connection.account.as_ref();
        let who = who.filter(|_| connection.state == State::Active);
        let words = who.map_or_else(
            || words.to_owned(),
            |who| format!("Connected as {}.", who.name),
        );
        if !words.is_empty() {
            list.row("stands", "", words);
        }
        if let Some(way) = way {
            let to = services::open_connections(number);
            list.tap("connect", way, "", to, "Open");
        }
    }
    if google.is_connected() {
        picks(number, google, drive.is_online(), &mut list);
    }
    if !google.files().is_empty() {
        list.heading("Google documents");
    }
    for own in google.files() {
        let detail = if own.connected { "" } else { PICK_AGAIN };
        let to = open(number, Pane::Doc(own.id.clone()));
        let key = format!("doc {}", own.id);
        let row = list.tap(&key, doc_name(own), detail, to, "Open");
        row.at = own.connected.then_some(own.modified_at);
    }
    if !google.notices().is_empty() {
        list.heading("What happened to linked files");
    }
    for notice in google.notices() {
        let to = open(number, Pane::File(notice.file.clone()));
        let key = format!("notice {}", notice.id);
        let words = notice.lines.join(" ");
        list.tap(&key, "", words, to, "Open the file").at = Some(notice.at);
    }
    let mut view = listing("Google Drive", None, list);
    view.status = match google.connection() {
        None if drive.is_online() => Some(LOADING.to_owned()),
        None => Some(NOT_HERE.to_owned()),
        Some(_) => age(drive, google.fresh()),
    };
    view
}

fn picks(number: u64, google: &Google, is_online: bool, list: &mut List<'_>) {
    list.heading("Picked in Google Drive");
    match google.picks() {
        None if is_online => {
            let again = does(number, Does::AskPicks);
            list.tap("no picks", LOADING, "", again, "Try again");
        }
        None => {
            list.row("no picks", "", NOT_HERE);
        }
        Some([]) => {
            let words = "Nothing yet. What you pick stays here for a day.";
            list.row("no picks", "", words);
        }
        Some(all) => {
            for pick in all {
                let key = format!("pick {}", pick.drive_file);
                let options = options(number, pick);
                let why = match &pick.seen {
                    Some(seen) => seen.why.clone().unwrap_or_default(),
                    None => NO_ANSWER.to_owned(),
                };
                let name = pick_name(pick);
                let row = list.row(&key, name.clone(), why.clone());
                if options.is_empty() {
                    continue;
                }
                let text = Some(why).filter(|why| !why.is_empty());
                let choose = Pick {
                    title: name,
                    text,
                    options,
                };
                let choose = Action::Pick(number, Box::new(choose));
                row.tap = Some((choose, "Choose what to do with it"));
            }
        }
    }
}

/// What can become of a file that someone has picked.
fn options(number: u64, pick: &Picked) -> Vec<Choice> {
    let can = pick
        .seen
        .as_ref()
        .map_or(PickedUse::Nothing, |seen| seen.can);
    let mut all = vec![];
    let mut add = |label: &str, detail: &str, then: Action| {
        all.push(Choice {
            detail: detail.to_owned(),
            ..Choice::new(label, false, then)
        });
    };
    if let Some(file) = &pick.linked {
        let to = open(number, Pane::File(file.clone()));
        add("Open", "It is linked already.", to);
    } else if can == PickedUse::Link {
        let to = open(number, Pane::Linking(pick.drive_file.clone()));
        add("Keep linked", "Aulora keeps both the same.", to);
    }
    if matches!(can, PickedUse::Link | PickedUse::Copy) {
        let copy = does(number, Does::Import(pick.drive_file.clone()));
        add("Copy to My files", COPIES, copy);
    }
    if can == PickedUse::Google {
        let list = does(number, Does::Add(pick.drive_file.clone()));
        let words = "It stays in Google Drive, and you can read it here.";
        add("Add to my documents", words, list);
    }
    all
}

/// Everything that linking a file means, and what Google Drive's history of it holds. The way on is
/// below all of it, and only there once both are here.
pub(super) fn linking(
    account: &Account,
    numbers: &mut Numbers,
    desk: &Desk,
    drive_file: &str,
) -> View {
    let number = account.number;
    let drive = desk.drive();
    let google = drive.google();
    let mut list = List::new(account, numbers, "linking".into());
    let terms = google.terms();
    let history = google.history(drive_file);
    let pick = pick_of(google, drive_file);
    if let Some(pick) = pick {
        list.row("name", pick_name(pick), "");
    }
    for (at, text) in terms.iter().flat_map(|terms| terms.text.iter().enumerate()) {
        list.row(&format!("terms {at}"), "", text.as_str());
    }
    match history {
        Some(Ok(known)) => {
            list.row("history", "", depth(known));
        }
        Some(Err(why)) => {
            let words = format!(
                "Google Drive doesn’t say right now how many versions of this file it has. The \
                 file can be linked once that is known. {why}"
            );
            list.row("history", "", words);
        }
        None => {}
    }
    let is_ready = terms.is_some() && matches!(history, Some(Ok(_)));
    let has_failed = matches!(history, Some(Err(_)));
    if is_ready && pick.is_some() {
        let to = |place: FilePlace| does(number, Does::Link(drive_file.to_owned(), place));
        let places = changing::everywhere(account).into_iter();
        let options = places.map(|(title, place)| Choice::new(title, false, to(place)));
        let choose = Pick {
            title: "Where does it go?".to_owned(),
            text: Some("In a channel, everybody who sees it can read the file.".to_owned()),
            options: options.collect(),
        };
        let choose = Action::Pick(number, Box::new(choose));
        let words = "I have read this. Link the file";
        list.tap("link", words, "", choose, "Choose a place");
    } else if has_failed {
        let again = does(number, Does::AskTerms(drive_file.to_owned()));
        list.tap("again", "Try again", "", again, "Ask again");
    }
    let mut view = listing("Keep linked with Google Drive", None, list);
    view.status = if pick.is_none() {
        Some("Pick this file in Google Drive again.".to_owned())
    } else if is_ready || has_failed {
        None
    } else if drive.is_online() {
        Some(LOADING.to_owned())
    } else {
        Some(NOT_HERE.to_owned())
    };
    view
}

/// Why nothing of a document is here, or not all of it.
pub(super) fn doc_state(desk: &Desk, id: &Id) -> Option<String> {
    let drive = desk.drive();
    let Some(doc) = drive.doc(id) else {
        return Some(LOADING.to_owned());
    };
    if let Fresh::Gone(why) = doc.fresh() {
        return Some(why.clone());
    }
    if let Some(opened) = doc.opened() {
        if opened.trashed {
            return Some("It is in the trash of Google Drive.".to_owned());
        }
        if !can_read(doc) {
            let words = "Its owner lets nobody copy it, so it can’t be shown here.";
            return Some(words.to_owned());
        }
    }
    let is_here = doc.overview().is_some();
    match doc.overview_state() {
        (_, Some(problem)) => Some(problem.to_owned()),
        _ if !is_here && drive.is_online() => Some(LOADING.to_owned()),
        _ if !is_here => Some(NOT_HERE.to_owned()),
        (true, None) => Some("Loading a newer one…".to_owned()),
        (false, None) => age(drive, doc.fresh()),
    }
}

/// Without a format that Google writes there is no view either.
fn can_read(doc: &Doc) -> bool {
    let opened = doc.opened();
    opened.is_some_and(|own| !own.trashed && !own.formats.is_empty())
}

/// Whether all of it has to be read now.
pub(super) fn needs_reading(doc: &Doc) -> bool {
    let (is_coming, problem) = doc.overview_state();
    let is_due = doc.overview().is_none() || doc.is_overview_old();
    can_read(doc) && !doc.fresh().is_gone() && !is_coming && problem.is_none() && is_due
}

/// A Google document as a whole, to read.
pub(super) fn doc(account: &Account, numbers: &mut Numbers, desk: &Desk, id: &Id) -> View {
    let number = account.number;
    let drive = desk.drive();
    let doc = drive.doc(id);
    let doc = doc.filter(|doc| !doc.fresh().is_gone());
    let listed = doc_of(drive.google(), id);
    let known = doc.and_then(|doc| doc.opened()).map(|own| &own.file);
    let title = known.or(listed);
    let title = title.map_or_else(|| "Google document".to_owned(), doc_name);
    let mut list = List::new(account, numbers, format!("doc {id}"));
    if let Some(file) = known {
        list.row("what", "", "A Google document, as it is in Google Drive.")
            .at = Some(file.modified_at);
    }
    if doc.is_some_and(|doc| doc.can_edit()) {
        list.row("why", "", "You can change this file in the desktop app.");
    }
    if doc.is_some_and(|doc| doc.overview_state().1.is_some()) {
        let again = does(number, Does::Read(id.clone()));
        list.tap("again", "Try again", "", again, "Read it again");
    }
    if let Some(reading) = desk.doc_reading(id) {
        held(number, id, reading, Some(Pane::DocRow), &mut list);
        let is_whole = doc.is_some_and(|doc| doc.overview().is_some());
        if is_whole && reading.pieces.is_empty() {
            list.row("empty", "", "This document is empty.");
        }
    }
    if listed.is_some() {
        let title = format!("Take {title} off your list?");
        let text = "It stays in Google Drive. Pick it there again to bring it back.";
        let ask = ask(number, title, text, "Take off", Does::Remove(id.clone()));
        list.tap("remove", "Take off my list", "", ask, "Open");
    }
    let mut view = listing(title, Some(Spot::File(number)), list);
    view.status = doc_state(desk, id);
    view
}

// A file that is linked.

fn standing_words(link: &DriveLink) -> &'static str {
    match standing(link) {
        Standing::Synced => "Linked to Google Drive. Both are kept the same.",
        Standing::Gaps => "Linked to Google Drive. Some versions are missing or in doubt.",
        Standing::Waiting => "The link to Google Drive has stopped until somebody looks at it.",
        Standing::Stopped => "The link to Google Drive has ended.",
    }
}

/// On the page of a file itself: only what someone should look at.
pub(super) fn warn(number: u64, sheet: &Sheet, file: &File, list: &mut List<'_>) {
    let links = sheet.links().filter_map(|(id, link)| Some((id, link?)));
    for (id, link) in links.filter(|(_, link)| standing(link) != Standing::Synced) {
        let to = open(number, Pane::About(file.id.clone()));
        let key = format!("link {id}");
        list.tap(&key, "", standing_words(link), to, "Show details");
    }
}

/// How the file stands with Google Drive, and what someone can do about it. `when` is the time now,
/// and how far the phone's clocks are ahead.
pub(super) fn links(
    account: &Account,
    (sheet, file): (&Sheet, &File),
    is_online: bool,
    when: (i64, Offset<'_>),
    list: &mut List<'_>,
) {
    let copy = sheet.copy_of();
    if sheet.links().next().is_some() || copy.is_some() {
        list.heading("Google Drive");
    }
    for (id, link) in sheet.links() {
        let Some(link) = link else {
            let words = "Linked to Google Drive. Loading how it stands…";
            list.row(&format!("link {id}"), "", words);
            continue;
        };
        one_link(account, (id, link), file, when, list);
        // Who may do that is for the server to say. It is asked first what is still open.
        if is_online && ends(link).is_some() {
            let ask = does(account.number, Does::AskToEnd(file.id.clone(), id.clone()));
            list.tap(&format!("link {id} end"), END, "", ask, "Open");
        }
    }
    let Some(copy) = copy else { return };
    let words = "A copy of a Google document, fetched";
    list.row("copy", "", words).at = Some(copy.fetched_at);
    if let Some(google) = &copy.google {
        let number = account.number;
        if file.can_edit {
            let again = does(number, Does::Refresh(file.id.clone()));
            list.tap("fetch", "Fetch it again", "", again, "Fetch");
        }
        let to = open(number, Pane::Doc(google.clone()));
        list.tap("document", "Open the document", "", to, "Open");
    }
}

/// A day and a time, or only the time if that was today.
fn moment(at: i64, (now, offset): (i64, Offset<'_>)) -> String {
    let ((day, minutes), (today, _)) = (local(at, offset), local(now, offset));
    if day == today {
        clock(minutes)
    } else {
        format!("{}, {}", day.short(today), clock(minutes))
    }
}

fn one_link(
    account: &Account,
    (id, link): (&Id, &DriveLink),
    file: &File,
    when: (i64, Offset<'_>),
    list: &mut List<'_>,
) {
    let key = |what: &str| format!("link {id} {what}");
    list.row(&key("stands"), "", standing_words(link));
    if let Some(since) = link.waiting_since {
        list.row(&key("waits"), "", turn(&moment(since, when)));
    }
    for (at, words) in link.reasons.iter().chain(&link.notices).enumerate() {
        list.row(&key(&format!("reason {at}")), "", words.as_str());
    }
    if let Some(why) = asks_holder(link) {
        let words = match &link.holder {
            Some(holder) => format!("{why} Ask {}.", account.lists.called(holder)),
            None => why.to_owned(),
        };
        list.row(&key("holder"), "", words);
    }
    // An ended link says nothing true about Drive any more.
    if standing(link) != Standing::Stopped {
        list.row(&key("history"), "", depth(&link.history));
    }
    if let Some(copy) = &link.copy {
        let name = clean(&copy.name);
        let words = format!("Your version is in Google Drive as “{name}”, beside the other one.");
        list.row(&key("copy"), "", words);
    }
    for (at, offer) in offers(link, file.can_edit).into_iter().enumerate() {
        offered(
            account,
            (id, file),
            &key(&format!("offer {at}")),
            offer,
            list,
        );
    }
    for gap in link.gaps.iter().filter(|gap| !gap.reviewed) {
        let own = format!("gap {}", gap.id);
        list.row(&key(&own), "", gap.detail.as_str());
        for (at, offer) in gap_offers(gap, file.can_edit).into_iter().enumerate() {
            offered(
                account,
                (id, file),
                &key(&format!("{own} {at}")),
                offer,
                list,
            );
        }
    }
}

/// Everybody who can use the file now, which is what the person agrees to.
fn readers(account: &Account, file: &File) -> String {
    let called = |id: &Id| account.lists.called(id).to_owned();
    let mut all = vec![called(&file.owner)];
    all.extend(file.people.iter().map(|own| called(&own.user)));
    let who = place(account, file);
    format!("{who} By name: {}.", all.join(", "))
}

fn offered(
    account: &Account,
    (link, file): (&Id, &File),
    key: &str,
    offer: Offer,
    list: &mut List<'_>,
) {
    let number = account.number;
    let step = match offer {
        Offer::Step(step) => step,
        Offer::Pick => {
            let to = services::open_connections(number);
            list.tap(key, "Pick it in Google Drive again", "", to, "Open");
            return;
        }
        Offer::Supply { .. } => {
            list.row(key, "", ON_DESKTOP);
            return;
        }
    };
    // Whatever can't be taken back is asked first.
    let (label, question) = match &step {
        LinkStep::Retry => ("Try again", None),
        LinkStep::Resume => ("Go on", None),
        LinkStep::Approve { .. } => (
            "Go on with these people",
            Some(("Go on with these people?", readers(account, file))),
        ),
        LinkStep::Review { .. } => (
            "I have looked at it",
            Some((
                "Have you looked at it?",
                "Then the link goes on without asking about this version again.".to_owned(),
            )),
        ),
        LinkStep::Acknowledge { .. } => (
            "Go on without it",
            Some((
                "Go on without this version?",
                "It is missing from the history here from then on.".to_owned(),
            )),
        ),
        // The first only together with the bytes, which come from the desktop app, and the second
        // has a question of its own.
        LinkStep::Supply { .. } | LinkStep::End { .. } => return,
    };
    let then = Does::Decide(file.id.clone(), link.clone(), step);
    let then = match question {
        Some((title, text)) => ask(number, title.to_owned(), &text, label, then),
        None => does(number, then),
    };
    list.tap(key, label, "", then, "Open");
}

/// What ends with a link, as it stands now. Whoever goes back keeps it.
pub(super) fn ending(account: u64, desk: &Desk, (file, link): (&Id, &Id)) -> View {
    let asked = link_of(desk, file, link).and_then(ends);
    let is_ending = desk.is_ending(link);
    let is_online = desk.drive().is_online();
    let mut buttons = vec![];
    let mut text = None;
    if let Some(asked) = asked {
        if !is_ending {
            if is_online {
                // With what this very text says: the server refuses if more is open by then.
                let yes = Does::End(file.clone(), link.clone(), asked.step());
                buttons.push(Button::danger(does(account, yes), asked.end));
            }
            buttons.push(Button::other(Action::Back, asked.keep));
        }
        text = Some(asked.text.join("\n\n"));
    }
    let status = if is_ending {
        Some("Ending the link…")
    } else if !is_online {
        Some("You’re offline. A link can only end with a connection.")
    } else {
        None
    };
    View {
        shape: Shape {
            title: "End the link to Google Drive?".to_owned(),
            text,
            buttons,
            goes_back: true,
            ..Shape::default()
        },
        status: status.map(str::to_owned),
        busy: is_ending,
        rows: vec![],
    }
}

/// How it stands, as far as that is known.
fn link_of<'a>(desk: &'a Desk, file: &Id, link: &Id) -> Option<&'a DriveLink> {
    let mut links = desk.drive().file(file)?.links();
    links.find(|(id, _)| *id == link)?.1
}

impl Client {
    pub(super) fn google_act(&mut self, account: u64, what: &Does, now: Now) -> Vec<Do> {
        let desk = self.sections.drive.of(account);
        let pick = |drive_file: &str| {
            let google = desk?.drive().google();
            pick_of(google, drive_file).cloned()
        };
        match what {
            Does::AskPicks => self.with_files(account, now, |drive, now| drive.ask_picks(now)),
            Does::Import(drive_file) => {
                let Some(pick) = pick(drive_file) else {
                    return vec![];
                };
                self.tell("Copying the file from Google Drive…");
                let deed = Deed::Import(pick_name(&pick));
                self.with_desk(account, |desk, accounts| {
                    desk.deed(accounts, deed, now, |drive, now| {
                        // Nobody has looked yet whether a picture says where it was taken.
                        drive.import_pick(&pick, &FilePlace::Private, &[], now)
                    })
                })
            }
            Does::Add(drive_file) => {
                let Some(pick) = pick(drive_file) else {
                    return vec![];
                };
                let deed = Deed::Add(pick_name(&pick));
                self.with_desk(account, |desk, accounts| {
                    desk.deed(accounts, deed, now, |drive, now| drive.add_pick(&pick, now))
                })
            }
            Does::AskTerms(drive_file) => {
                let Some(pick) = pick(drive_file) else {
                    return vec![];
                };
                self.with_files(account, now, |drive, now| drive.ask_terms(&pick, now))
            }
            Does::Link(drive_file, place) => {
                let Some(pick) = pick(drive_file) else {
                    return vec![];
                };
                let shown = Pane::Linking(drive_file.clone());
                self.panes.cut_in(
                    &account,
                    |pane| matches!(pane, crate::Pane::Drive(pane) if *pane == shown),
                );
                self.tell("Linking the file…");
                let deed = Deed::Link(pick_name(&pick));
                self.with_desk(account, |desk, accounts| {
                    desk.deed(accounts, deed, now, |drive, now| {
                        drive.link_pick(&pick, place, &[], now)
                    })
                })
            }
            Does::Remove(id) => self.with_desk(account, |desk, accounts| {
                desk.deed(accounts, Deed::Remove(id.clone()), now, |drive, now| {
                    drive.remove_doc(id, now)
                })
            }),
            Does::Read(id) => self.with_files(account, now, |drive, now| drive.show_all(id, now)),
            Does::Decide(file, link, step) => {
                let step = step.clone();
                self.with_desk(account, |desk, accounts| {
                    let doing = changing::Doing::Other;
                    desk.begin(accounts, file, doing, now, |drive, now| {
                        drive.decide_link(file, link, step, now)
                    })
                })
            }
            Does::AskToEnd(file, link) => {
                let shown = Pane::Ending(file.clone(), link.clone());
                self.panes.push(account, crate::Pane::Drive(shown));
                self.with_files(account, now, |drive, now| {
                    drive.look_at_link(file, link, now)
                })
            }
            Does::End(file, link, step) => {
                let deed = Deed::End(link.clone());
                let step = step.clone();
                self.with_desk(account, |desk, accounts| {
                    desk.deed(accounts, deed, now, |drive, now| {
                        drive.decide_link(file, link, step, now)
                    })
                })
            }
            Does::Refresh(file) => self.with_desk(account, |desk, accounts| {
                let doing = changing::Doing::Refresh;
                desk.begin(accounts, file, doing, now, |drive, now| {
                    drive.refresh_copy(file, now)
                })
            }),
        }
    }
}
