//! Google Drive on the phone: what someone picked there, their documents, and a file that is
//! linked. The server says what the test wants, and nothing goes to Google.

use aulora_api::documents::{Content, Grid};
use aulora_client_notices::Place as Leads;

use super::{
    drive::{file, opened},
    *,
};
use crate::drive::{Act, Pane as Of};

const LIST: &str = "/v2/query/connections.list";
const DOCUMENTS: &str = "/v2/query/files.google";
const PICKED: &str = "/v2/files/drive/picked";
const TERMS: &str = "/v2/query/files.driveTerms";
const HISTORY: &str = "/v2/files/drive/history";
const LINK: &str = "/v2/files/drive/link";
const IMPORT: &str = "/v2/files/drive/import";
const ADD: &str = "/v2/files/google/add";
const OPEN: &str = "/v2/query/files.open";
const LOOK: &str = "/v2/files/google/open";
const WHOLE: &str = "/v2/files/google/view";
const STANDS: &str = "/v2/files/drive/status";
const DECIDE: &str = "/v2/files/drive/decide";
const AGREE: &str = "I have read this. Link the file";

fn connection(state: &str) -> Value {
    let account = (state == "active").then(|| json!({"id": "9", "name": "mira@example.test"}));
    json!([{
        "service": "googleDrive", "state": state, "id": account.is_some().then_some("c9"),
        "account": account, "access": account.is_some().then_some("write"), "lost": null,
        "connectedAt": account.is_some().then_some(NOW.unix), "restingUntil": null,
    }])
}

fn pick(name: &str, can: &str) -> Value {
    json!({
        "connection": "c9", "driveFile": format!("at-{name}"), "until": NOW.unix + 1_000,
        "seen": {"name": name, "can": can, "why": null}, "linked": null,
    })
}

fn document(connected: bool) -> Value {
    json!({"id": "tour", "name": "Tour", "kind": "spreadsheet", "modifiedAt": 5, "addedAt": 1,
        "connected": connected})
}

fn history(versions: u32) -> Value {
    json!({"versions": versions, "pinned": 0, "unpinned": versions, "headroom": 7,
        "earlyPurge": false})
}

fn link(state: &str, reasons: &[&str]) -> Value {
    json!({"state": state, "reasons": reasons, "notices": [], "audience": null, "revision": 4,
        "gaps": [], "history": history(3), "copy": null})
}

impl Phone {
    fn google(&mut self, act: Act) {
        self.act(&Action::Drive(self.account, act));
    }

    /// At the page for Google Drive, with this picked.
    fn picking(picks: &[Value]) -> Self {
        Self::at_google(picks, &json!([]))
    }

    /// The same with these documents in the list.
    fn at_google(picks: &[Value], documents: &Value) -> Self {
        let mut this = Self::new();
        this.google(Act::Open(Of::Google));
        assert!(this.answer(LIST, connection("active")));
        assert!(this.answer(DOCUMENTS, documents.clone()));
        assert!(this.answer(PICKED, json!(picks)));
        this
    }

    /// At the details of a file that is linked like this.
    fn linked(state: &Value) -> Self {
        let mut this = Self::new();
        let plan = file("plan.txt", "text", "mira");
        let mut answer = opened(&plan);
        answer["links"] = json!(["l1"]);
        this.google(Act::Open(Of::File(id("plan"))));
        assert!(this.answer(OPEN, answer));
        assert!(this.answer(STANDS, state.clone()));
        this
    }

    fn has(&mut self, title: &str) -> bool {
        titles(&mut self.client).contains(&title.to_owned())
    }

    fn details(&mut self) -> Vec<String> {
        let rows = view(&mut self.client).rows.into_iter();
        rows.map(|row| row.detail).collect()
    }
}

#[test]
fn google_drive_is_offered_only_where_it_is_set_up_and_leads_to_the_accounts() {
    let mut phone = Phone::new();
    phone.press("Drive");
    assert!(!phone.has("Google Drive"));
    phone.google(Act::Open(Of::Google));
    phone.answer(DOCUMENTS, json!([]));
    assert!(phone.answer(LIST, connection("unavailable")));
    phone.act(&Action::Back);
    assert!(!phone.has("Google Drive"));

    phone.google(Act::Open(Of::Google));
    phone.answer(DOCUMENTS, json!([]));
    assert!(phone.answer(LIST, connection("notConnected")));
    // Nobody is asked for picks that can't be there.
    assert!(phone.body_of(PICKED).is_none());
    phone.act(&Action::Back);
    phone.press("Google Drive");
    phone.press("Connect Google Drive");
    assert_eq!(phone.title(), "Connected accounts");
}

#[test]
fn a_picked_file_becomes_a_copy_and_a_document_goes_into_the_list() {
    let mut phone = Phone::picking(&[
        pick("huts.csv", "copy"),
        pick("Tour", "google"),
        pick("film.mov", "nothing"),
    ]);
    assert!(
        phone
            .details()
            .contains(&"Connected as mira@example.test.".to_owned())
    );
    assert!(phone.row("film.mov").tap.is_none());
    phone.press("huts.csv");
    // This one can't be linked.
    assert_eq!(titles(&mut phone.client), ["Copy to My files"]);
    phone.press("Copy to My files");
    let body = phone.body(IMPORT);
    assert_eq!(body["driveFile"], "at-huts.csv");
    // Nobody else reads it before someone has looked at it.
    assert_eq!(
        (&body["place"], &body["people"]),
        (&json!({"kind": "private"}), &json!([]))
    );
    let saved = json!({"revision": 1, "head": 1, "conflict": null, "fork": null});
    assert!(phone.answer(IMPORT, saved));
    assert_eq!(status(&mut phone.client), "huts.csv is in My files now.");

    phone.press("Tour");
    phone.press("Add to my documents");
    assert_eq!(phone.body(ADD)["driveFile"], "at-Tour");
    assert!(phone.answer(ADD, document(true)));
    assert!(phone.answer(DOCUMENTS, json!([document(true)])));
    assert!(phone.has("Google documents"));
}

#[test]
fn whoever_comes_back_from_the_browser_sees_what_they_picked() {
    let mut phone = Phone::picking(&[]);
    assert!(phone.has("Picked in Google Drive"));
    phone.press("Pick files, or disconnect");
    assert_eq!(phone.title(), "Connected accounts");
    phone.act(&Action::Back);
    assert!(phone.answer(PICKED, json!([pick("huts.csv", "copy")])));
    assert!(phone.has("huts.csv"));
}

#[test]
fn a_file_is_linked_only_after_the_terms_and_its_history_were_there() {
    let mut phone = Phone::picking(&[pick("plan.txt", "link")]);
    phone.press("plan.txt");
    phone.press("Keep linked");
    assert_eq!(phone.title(), "Keep linked with Google Drive");
    assert_eq!(status(&mut phone.client), "Loading…");
    let terms = json!({"text": ["First.", "Second."], "id": "t1"});
    assert!(phone.answer(TERMS, terms));
    assert!(!phone.has(AGREE), "the history isn’t there yet");
    let asked = phone.body(HISTORY);
    assert_eq!(
        asked,
        json!({"connection": "c9", "driveFile": "at-plan.txt"})
    );
    let failure = serde_json::to_value(own::failure(Code::Unavailable)).unwrap();
    assert!(phone.reply(HISTORY, 503, &failure));
    assert!(!phone.has(AGREE), "nobody knows its history");

    phone.press("Try again");
    assert!(phone.answer(TERMS, json!({"text": ["First.", "Second."], "id": "t2"})));
    assert!(phone.answer(HISTORY, history(3)));
    let details = phone.details();
    let at = |words: &str| details.iter().position(|own| own.starts_with(words));
    // All of it stands above the way on.
    let (first, second) = (at("First.").unwrap(), at("Second.").unwrap());
    let known = at("Google Drive has at least 3 versions").unwrap();
    assert!(first < second && second < known && known + 1 == details.len() - 1);
    assert!(phone.body_of(LINK).is_none());
    phone.press(AGREE);
    assert_eq!(phone.title(), "Where does it go?");
    phone.press("My files");
    let body = phone.body(LINK);
    assert_eq!(
        (&body["agreed"], &body["driveFile"], &body["place"]),
        (
            &json!("t2"),
            &json!("at-plan.txt"),
            &json!({"kind": "private"})
        )
    );
    assert_eq!(phone.title(), "Google Drive");
    assert!(phone.answer(LINK, json!("plan")));
    let words = "plan.txt is linked with Google Drive now.";
    assert_eq!(status(&mut phone.client), words);
}

#[test]
fn a_google_document_is_read_here_and_leaves_the_list_after_a_question() {
    let mut phone = Phone::at_google(&[], &json!([document(true)]));
    phone.press("Tour");
    let answer = json!({"file": document(true), "trashed": false, "formats": ["xlsx"],
        "copies": []});
    assert!(phone.answer(LOOK, answer));
    let row = |cells: [&str; 4]| cells.map(str::to_owned).to_vec();
    let rows = vec![
        row(["Hut", "Beds", "Open", "Price"]),
        row(["Mera", "12", "May", "40"]),
    ];
    let content = Content::Grid(Grid { rows });
    let whole = json!({"modifiedAt": 5, "parts": 1, "content": content});
    assert!(phone.answer(WHOLE, whole));
    assert_eq!(phone.title(), "Tour");
    let row = "Row 2, Column A: Mera, Column B: 12, Column C: May";
    let rows = view(&mut phone.client).rows;
    let found = rows.iter().find(|own| own.spoken() == row);
    let (open, _) = found.expect("the row").tap.clone().unwrap();
    phone.act(&open);
    assert_eq!(phone.row("40").detail, "Column D");
    phone.act(&Action::Back);

    phone.press("Take off my list");
    assert!(phone.left("files.removeGoogle").is_empty());
    phone.press("Take off");
    assert_eq!(phone.args("files.removeGoogle"), json!({"google": "tour"}));
    phone.finish("files.removeGoogle", Value::Null);
    assert_eq!(phone.title(), "Google Drive");
}

#[test]
fn a_linked_file_says_how_it_stands_and_what_can_be_done() {
    // Nothing is said about one that is well.
    let mut phone = Phone::linked(&link("active", &[]));
    let stopped = "The link to Google Drive has stopped until somebody looks at it.";
    assert!(
        !phone
            .details()
            .iter()
            .any(|own| own.contains("Google Drive"))
    );
    phone.press("Details");
    let both = "Linked to Google Drive. Both are kept the same.";
    assert!(phone.details().contains(&both.to_owned()));

    // Others can use it now, so whoever linked it has to agree, and sees to whom.
    let why = "the file's audience changed: review it";
    let mut waits = link("stopped", &[why]);
    waits["audience"] = json!("a1");
    let mut phone = Phone::linked(&waits);
    assert!(phone.details().contains(&stopped.to_owned()));
    phone.press("Details");
    phone.press("Go on with these people");
    let asked = view(&mut phone.client).shape;
    assert_eq!(asked.title, "Go on with these people?");
    assert!(phone.body_of(DECIDE).is_none());
    phone.press("Go on with these people");
    let step = json!({"do": "approve", "audience": "a1"});
    assert_eq!(phone.body(DECIDE), json!({"link": "l1", "step": step}));

    // Somebody else than the one with the account can only wait.
    let mut phone = Phone::linked(&link("stopped", &[why]));
    phone.press("Details");
    assert!(!phone.has("Go on with these people"));
    let holder = "Other people can use this file now.";
    assert!(phone.details().iter().any(|own| own.starts_with(holder)));
}

#[test]
fn a_missing_version_is_given_up_only_after_a_question() {
    let mut state = link("active", &[]);
    state["gaps"] = json!([{"id": 6, "reason": "G2", "detail": "Version 6 is missing.",
        "reviewed": false}]);
    let mut phone = Phone::linked(&state);
    phone.press("Details");
    let details = phone.details();
    let has = |words: &str| details.iter().any(|own| own.starts_with(words));
    assert!(has("Version 6 is missing.") && has("If you have the missing version"));
    phone.press("Go on without it");
    assert!(phone.body_of(DECIDE).is_none());
    phone.press("Go on without it");
    let step = json!({"do": "acknowledge", "gap": 6});
    assert_eq!(phone.body(DECIDE), json!({"link": "l1", "step": step}));
}

/// One that this person may end, with what is open on it.
fn ends(open: &Value) -> Value {
    let mut state = link("active", &[]);
    state["ending"] = open.clone();
    state
}

#[test]
fn a_link_ends_only_after_a_question_with_what_is_open_then() {
    const YES: &str = "End the link";
    // The server says who may, and says nothing to the others.
    let mut phone = Phone::linked(&link("active", &[]));
    phone.press("Details");
    assert!(!phone.has("End the link…"));

    let mut phone = Phone::linked(&ends(&json!({})));
    phone.press("Details");
    phone.press("End the link…");
    let shape = view(&mut phone.client).shape;
    assert_eq!(shape.title, "End the link to Google Drive?");
    assert!(shape.text.unwrap().contains("Both files stay as they are"));
    // Going back keeps it.
    phone.act(&Action::Back);
    assert_eq!(phone.title(), "plan.txt");
    assert!(phone.body_of(DECIDE).is_none());

    // More is open by the time that someone asks, and the question says so.
    phone.press("End the link…");
    assert!(phone.answer(STANDS, ends(&json!({"unsent": true}))));
    let shape = view(&mut phone.client).shape;
    assert!(shape.text.unwrap().contains("isn’t in Google Drive yet"));
    let labels: Vec<String> = shape.buttons.into_iter().map(|own| own.label).collect();
    assert_eq!(labels, ["End it all the same", "Wait"]);
    phone.press("End it all the same");
    let step = &phone.body(DECIDE)["step"];
    assert_eq!(
        (&step["do"], &step["seen"]["unsent"]),
        (&json!("end"), &json!(true))
    );
    assert_eq!(status(&mut phone.client), "Ending the link…");
    assert_eq!(view(&mut phone.client).shape.buttons.len(), 0);

    // The server refuses, because more has come since. The question stays.
    let failure = serde_json::to_value(own::failure(Code::Unavailable)).unwrap();
    assert!(phone.reply(DECIDE, 503, &failure));
    assert_eq!(phone.title(), "End the link to Google Drive?");
    assert_eq!(status(&mut phone.client), "Not like this.");
    assert!(phone.answer(STANDS, ends(&json!({}))));
    phone.press(YES);
    let step = &phone.body(DECIDE)["step"];
    assert_eq!(step["seen"]["unsent"], json!(false));
    assert!(phone.answer(DECIDE, Value::Null));
    assert_eq!(phone.title(), "plan.txt");
    let words = status(&mut phone.client);
    assert!(
        words.starts_with("The link to Google Drive has ended."),
        "{words}"
    );
}

#[test]
fn the_question_closes_if_somebody_else_has_ended_the_link() {
    let mut phone = Phone::linked(&ends(&json!({})));
    phone.press("Details");
    phone.press("End the link…");
    phone.tell(
        "user:mira",
        "file_notice",
        json!({"id": "n1", "file": "plan"}),
    );
    phone.pass(1_000);
    let plan = file("plan.txt", "text", "mira");
    assert!(phone.answer(OPEN, opened(&plan)));
    assert_eq!(phone.title(), "plan.txt");
    assert!(phone.body_of(DECIDE).is_none());
}

#[test]
fn a_link_says_whom_to_ask_and_since_when_a_version_waits() {
    let mut state = link("stopped", &["the file's audience changed: review it"]);
    state["holder"] = json!("theo");
    state["waitingSince"] = json!(NOW.unix);
    let mut phone = Phone::linked(&state);
    phone.press("Details");
    let details = phone.details();
    let one = |start: &str| details.iter().find(|own| own.starts_with(start));
    let asks = one("Other people can use this file now.").unwrap();
    assert!(asks.contains(" Ask "), "{asks}");
    assert!(one("A version of this file has waited since ").is_some());
}

#[test]
fn a_notice_about_a_file_leads_to_it() {
    let mut phone = Phone::noticing(true, None);
    let place = Leads::File { file: id("plan") };
    let notice = "chat.example.org/mira/file:n1";
    phone.call(|client, now| client.tapped(notice, Some(place), now));
    let opened_one = opened(&file("plan.txt", "text", "mira"));
    assert!(phone.answer(OPEN, opened_one));
    assert_eq!(phone.title(), "plan.txt");
}

#[test]
fn picks_are_gone_once_google_has_ended_the_connection() {
    let mut phone = Phone::picking(&[pick("huts.csv", "copy")]);
    assert!(phone.has("huts.csv"));
    phone.act(&Action::Back);
    phone.google(Act::Open(Of::Google));
    assert!(phone.answer(LIST, connection("lost")));
    assert!(!phone.has("huts.csv"));
    assert!(phone.has("Connect again"));
}
