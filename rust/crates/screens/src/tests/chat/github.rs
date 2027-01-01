//! GitHub on the phone: connecting an account through the browser, lists, one pull request, and a
//! comment on its way.

use aulora_api::{connections::Service, github::Kind as Sort};
use aulora_client_notices::Place;
use aulora_connections::{Subject, comment_draft};

use super::*;
use crate::{
    paper::Paper,
    prose,
    services::{Act, Pane as Of, Text},
};

const LIST: &str = "/v2/query/connections.list";
const QUEUE: &str = "/v2/query/github.queue";
const WHEN: &str = "2027-01-15T07:00:00Z";
const ANCHOR: &str = "https://github.com/ridgeline/maps/pull/7";

fn connection(state: &str) -> Value {
    connection_of(state, "c1", json!({"id": "7", "name": "mira-gh"}))
}

fn connection_of(state: &str, connection: &str, account: Value) -> Value {
    let is_active = state == "active";
    json!([{
        "service": "github", "state": state, "id": is_active.then_some(connection),
        "account": is_active.then_some(account),
        "access": is_active.then_some("write"), "lost": null,
        "connectedAt": is_active.then_some(NOW.unix), "restingUntil": null,
    }])
}

fn item(kind: &str) -> Value {
    json!({
        "repository": "ridgeline/maps", "number": 7, "kind": kind, "title": "Faster maps",
        "state": "open", "draft": false, "url": ANCHOR, "author": "eli", "labels": ["speed"],
        "updatedAt": WHEN,
    })
}

fn page(items: &[Value]) -> Value {
    json!({"items": items, "more": false})
}

fn subject() -> Subject {
    Subject {
        repository: "ridgeline/maps".into(),
        kind: Sort::Pull,
        number: 7,
    }
}

impl Phone {
    fn services(&mut self, act: Act) {
        self.act(&Action::Services(self.account, act));
    }

    /// The section is there, and the account is connected or isn't.
    fn with_github(self, state: &str) -> Self {
        self.with_connections(connection(state))
    }

    fn with_connections(mut self, all: Value) -> Self {
        let mut access = access(&[], false);
        access["me"]["sections"] = json!([["github", "available"]]);
        self.tell("workspace", "access", access);
        // The first question went out with the welcome, before this test could answer.
        self.services(Act::Open(Of::Connections));
        assert!(self.answer(LIST, all));
        self.act(&Action::Back);
        self
    }

    fn connected() -> Self {
        let mut this = Self::new().with_github("active");
        let queue = json!({
            "items": [{"reason": "reviewRequested", "item": item("pull")}],
            "syncedAt": NOW.unix,
        });
        assert!(this.answer(QUEUE, queue));
        this
    }

    /// At the page of the pull request, with everything loaded.
    fn at_the_pull(&mut self) {
        self.services(Act::Open(Of::Thread(subject())));
        let pull = json!({
            "base": "main", "head": "fast", "additions": 12, "deletions": 4, "changedFiles": 1,
            "mergeable": true, "reviewers": ["mira-gh"],
        });
        let detail = json!({
            "item": item("pull"), "body": "Reads **less**.\n\n- [notes](https://a.example/n)",
            "createdAt": WHEN, "assignees": [], "comments": 1, "pull": pull,
        });
        let comment = json!({
            "id": 1, "author": "ana", "body": "Fine", "createdAt": WHEN, "updatedAt": WHEN,
            "url": "",
        });
        assert!(self.answer("/v2/github/item", detail));
        assert!(self.answer("/v2/github/comments", page(&[comment])));
        assert!(self.answer("/v2/github/reviews", page(&[])));
        assert!(self.answer("/v2/github/review-comments", page(&[])));
    }
}

#[test]
fn an_account_is_only_connected_after_a_yes() {
    let mut phone = Phone::new().with_github("notConnected");
    phone.press("GitHub");
    phone.press("Connect GitHub");
    // What Aulora may do then stands there before the browser opens.
    let shape = view(&mut phone.client).shape;
    assert_eq!(shape.title, "Connect GitHub?");
    assert!(shape.text.unwrap().contains("comment on them"));
    assert!(phone.body_of("/v2/connections/start").is_none());
    phone.press("Go on in the browser");
    let tx = phone.body_of("/v2/connections/start").unwrap()["tx"].clone();
    let page = "https://chat.example.org/v2/connections/go?k=1";
    assert!(phone.answer("/v2/connections/start", json!({"url": page})));
    let is_page = |one: &Do| matches!(one, Do::Browse(url) if url == page);
    assert!(phone.out.iter().any(is_page));
    assert!(status(&mut phone.client).starts_with("Go on in your browser"));

    let tx = tx.as_str().unwrap();
    let back =
        format!("aulora://auth/callback?code=abc&server=https%3A%2F%2Fchat.example.org&tx={tx}");
    phone.call(|client, now| client.returned(back, now));
    let pending = json!({
        "id": "p1", "service": "github", "account": {"id": "7", "name": "mira-gh"},
        "access": "write", "picked": 0, "expiresAt": NOW.unix + 600_000,
    });
    assert!(phone.answer("/v2/connections/collect", pending));
    let shape = view(&mut phone.client).shape;
    assert_eq!(shape.text.as_deref(), Some("Connect GitHub as mira-gh?"));
    assert!(phone.left("connections.activate").is_empty());
    phone.press("Connect");
    assert_eq!(phone.args("connections.activate"), json!({"pending": "p1"}));
    phone.finish("connections.activate", Value::Null);
    // The question is gone, and the page below shows what there is now.
    assert_eq!(phone.title(), "GitHub");
    assert!(phone.answer(LIST, connection("active")));
    assert!(titles(&mut phone.client).contains(&"Repositories".to_owned()));
}

#[test]
fn whoever_goes_back_from_the_question_connects_nothing() {
    let mut phone = Phone::new().with_github("notConnected");
    phone.services(Act::Connect(
        Service::Github,
        aulora_api::connections::Access::Write,
    ));
    let page = json!({"url": "https://chat.example.org/v2/connections/go?k=1"});
    assert!(phone.answer("/v2/connections/start", page));
    // An iPhone says that someone closed the page over the app.
    phone.call(Client::visit_closed);
    phone.services(Act::Open(Of::Connections));
    assert!(!status(&mut phone.client).contains("browser"));
    assert_eq!(phone.row("Connect").detail, "");
}

#[test]
fn what_waits_leads_to_the_pull_request() {
    let mut phone = Phone::connected();
    let badge = phone.row("GitHub").badge.unwrap();
    assert_eq!(badge.spoken, "1 thing waits for you");
    phone.press("GitHub");
    assert_eq!(
        titles(&mut phone.client),
        ["Repositories", "Your review is wanted", "Faster maps"]
    );
    let row = phone.row("Faster maps");
    assert_eq!(row.detail, "ridgeline/maps#7 · Open · by eli · speed");
    assert_eq!(row.at, Some(NOW.unix - 3_600_000));
    phone.press("Faster maps");
    assert_eq!(phone.title(), "maps#7");
    assert_eq!(status(&mut phone.client), "Loading…");
    // So does a notice about it.
    phone.act(&Action::Back);
    phone.client.use_notices(None, 0);
    let place = Place::Review {
        repository: "ridgeline/maps".into(),
        number: 7,
    };
    phone.act(&Action::GoTo(phone.account, place, String::new()));
    assert_eq!(phone.title(), "maps#7");
    // The plain file for the next start names no repository.
    let text = serde_json::to_string(&phone.client.place()).unwrap();
    assert!(!text.contains("maps"), "{text}");
}

#[test]
fn a_pull_request_shows_its_text_its_talk_and_its_changes() {
    let mut phone = Phone::connected();
    phone.at_the_pull();
    let rows = view(&mut phone.client).rows;
    assert_eq!(
        phone.row("Changes").detail,
        "1 file, 12 lines added, 4 removed"
    );
    let said = rows.iter().find(|row| row.title == "ana").unwrap();
    assert_eq!(said.detail, "Commented");
    // As everywhere in Aulora, a link never hides where it leads.
    let link = rows.iter().find(|row| row.detail.contains("a.example"));
    let link = link.unwrap();
    assert_eq!(link.detail, "notes (https://a.example/n)");
    phone.client.hints();
    phone.act(&link.tap.clone().unwrap().0);
    let open = Hint::Open("https://a.example/n".into());
    assert_eq!(phone.client.hints(), [open]);

    phone.press("Changes");
    let file = json!({
        "path": "src/map.rs", "previousPath": null, "status": "modified", "additions": 1,
        "deletions": 1, "patch": "@@ -4,2 +4,2 @@\n same\n-old\n+new",
    });
    assert!(phone.answer("/v2/github/files", page(&[file])));
    phone.press("src/map.rs");
    let rows = view(&mut phone.client).rows;
    let kinds: Vec<_> = rows
        .iter()
        .filter_map(|row| Some((row.detail.as_str(), &row.prose.as_ref()?.kind)))
        .collect();
    assert_eq!(kinds[1], ("4  same", &prose::Kind::Code));
    assert_eq!(kinds[2], ("5  old", &prose::Kind::Removed));
    assert_eq!(kinds[3], ("5  new", &prose::Kind::Added));
}

#[test]
fn a_comment_is_kept_until_github_has_it() {
    let paper = Paper::Services(Text::Comment(comment_draft(&subject())));
    let mut phone = Phone::connected();
    phone.at_the_pull();
    phone.press("Comment");
    assert_eq!(phone.title(), "Comment on maps#7");
    assert!(phone.sheet(&paper).buttons.is_empty());
    phone.put(&paper, 0, "Looks **good**");
    phone.is_left();

    // The system ends the app before it is sent.
    let mut phone = phone.again().with_github("active");
    phone.at_the_pull();
    phone.press("Comment");
    let fill = phone.sheet(&paper).fields.remove(0).fill.unwrap();
    assert_eq!(fill.text, "Looks **good**");
    phone.button(&paper, "Comment");
    assert_eq!(phone.title(), "maps#7");
    let args = phone.args("github.comment");
    let wanted = json!({
        "account": "7", "repository": "ridgeline/maps", "number": 7, "body": "Looks **good**",
    });
    assert_eq!(args, wanted);
    // Nobody may think that it is there already.
    assert_eq!(phone.row("Your comment").detail, "Not sent yet");
    phone.refuse("github.comment", Code::Denied);
    assert_eq!(phone.row("Your comment").detail, "Not like this.");
    phone.press("Discard");
    assert!(!titles(&mut phone.client).contains(&"Your comment".to_owned()));
}

/// A server and other people say where links lead. The opener of a phone starts any app.
#[test]
fn an_address_is_only_opened_if_it_is_a_page_or_a_mail() {
    let mut phone = Phone::connected();
    phone.client.hints();
    for bad in [
        "file:///data/x",
        "javascript:alert(1)",
        "tel:+491234",
        "intent://x#Intent;end",
        "shortcuts://run-shortcut?name=x",
    ] {
        phone.services(Act::Browse(bad.into()));
        assert!(phone.client.hints().is_empty(), "{bad}");
        assert_eq!(status(&mut phone.client), aulora_api_client::NOT_A_PAGE);
    }
    for good in ["https://a.example/n", "mailto:mira@example.org"] {
        phone.services(Act::Browse(good.into()));
        assert_eq!(phone.client.hints(), [Hint::Open(good.into())]);
    }
}

/// Everybody at GitHub sees who has written it.
#[test]
fn a_comment_goes_out_under_another_name_only_after_a_yes() {
    let paper = Paper::Services(Text::Comment(comment_draft(&subject())));
    let mut phone = Phone::connected();
    phone.at_the_pull();
    phone.press("Comment");
    phone.put(&paper, 0, "Fine.");
    phone.button(&paper, "Comment");
    phone.refuse("github.comment", Code::Denied);
    assert!(titles(&mut phone.client).contains(&"Try again".to_owned()));

    let other = json!({"id": "8", "name": "mira-work"});
    let mut phone = phone
        .again()
        .with_connections(connection_of("active", "c2", other));
    phone.at_the_pull();
    assert!(!titles(&mut phone.client).contains(&"Try again".to_owned()));
    phone.press("Send as mira-work");
    let shape = view(&mut phone.client).shape;
    assert_eq!(shape.title, "Send it as mira-work?");
    assert!(phone.left("github.comment").is_empty());
    phone.press("Send as mira-work");
    let args = phone.args("github.comment");
    assert_eq!(
        (&args["account"], &args["body"]),
        (&json!("8"), &json!("Fine."))
    );
    assert_eq!(phone.row("Your comment").detail, "Not sent yet");
}

/// It was never sent, and the phone has another account by the time that somebody goes on with it.
#[test]
fn a_comment_that_was_begun_with_another_account_waits_for_a_yes() {
    let paper = Paper::Services(Text::Comment(comment_draft(&subject())));
    let mut phone = Phone::connected();
    phone.at_the_pull();
    phone.press("Comment");
    let text = view(&mut phone.client).shape.text.unwrap();
    assert!(text.ends_with("You write as mira-gh."), "{text}");
    phone.put(&paper, 0, "Fine.");
    phone.is_left();

    let other = json!({"id": "8", "name": "mira-work"});
    let mut phone = phone
        .again()
        .with_connections(connection_of("active", "c2", other));
    phone.at_the_pull();
    phone.press("Comment");
    phone.button(&paper, "Comment");
    assert_eq!(phone.title(), "Send it as mira-work?");
    phone.act(&Action::Back);
    assert!(phone.left("github.comment").is_empty());
    phone.button(&paper, "Comment");
    phone.press("Send as mira-work");
    assert_eq!(phone.title(), "maps#7");
    let args = phone.args("github.comment");
    assert_eq!(
        (&args["account"], &args["body"]),
        (&json!("8"), &json!("Fine."))
    );
}

/// The phone writes down most letters a moment later. Another account is connected before that.
#[test]
fn a_comment_belongs_to_the_account_of_its_first_letter() {
    let paper = Paper::Services(Text::Comment(comment_draft(&subject())));
    let mut phone = Phone::connected();
    phone.at_the_pull();
    phone.press("Comment");
    phone.put(&paper, 0, "F");
    phone.tell("user:mira", "connection", json!({}));
    let other = json!({"id": "8", "name": "mira-work"});
    assert!(phone.answer(LIST, connection_of("active", "c2", other)));
    phone.put(&paper, 0, "Fine.");
    phone.button(&paper, "Comment");
    let shape = view(&mut phone.client).shape;
    assert_eq!(shape.title, "Send it as mira-work?");
    let why = "You wrote this with another GitHub account.";
    assert_eq!(shape.text.as_deref(), Some(why));
    assert!(phone.left("github.comment").is_empty());
}

/// Somebody chooses all of an old comment and writes another one, faster than the phone writes it
/// down.
#[test]
fn a_comment_that_takes_the_place_of_another_belongs_to_whoever_begins_it() {
    let paper = Paper::Services(Text::Comment(comment_draft(&subject())));
    let other = || {
        let account = json!({"id": "8", "name": "mira-work"});
        connection_of("active", "c2", account)
    };
    for empties in [true, false] {
        let mut phone = Phone::connected();
        phone.at_the_pull();
        phone.press("Comment");
        phone.put(&paper, 0, "Fine.");
        phone.is_left();

        let mut phone = phone.again().with_connections(other());
        phone.at_the_pull();
        phone.press("Comment");
        let fill = phone.sheet(&paper).fields.remove(0).fill.unwrap();
        phone.put(&paper, 0, &fill.text);
        // No time passes between these.
        if empties {
            phone.put(&paper, 0, "");
        }
        for text in ["N", "No", "None"] {
            phone.put(&paper, 0, text);
        }
        phone.is_left();

        // It goes out as the first one only after a yes.
        let mut phone = phone.again().with_github("active");
        phone.at_the_pull();
        phone.press("Comment");
        phone.button(&paper, "Comment");
        assert_eq!(phone.title(), "Send it as mira-gh?", "{empties}");
        assert!(phone.left("github.comment").is_empty());
        // And as the one who has written it without any question.
        let mut phone = phone.again().with_connections(other());
        phone.at_the_pull();
        phone.press("Comment");
        phone.button(&paper, "Comment");
        let args = phone.args("github.comment");
        let sent = (&args["account"], &args["body"]);
        assert_eq!(sent, (&json!("8"), &json!("None")), "{empties}");
    }
}

/// The phone's disk says only after the first letters what somebody wrote there before.
#[test]
fn a_comment_from_before_is_there_before_anybody_writes_on() {
    let paper = Paper::Services(Text::Comment(comment_draft(&subject())));
    let mut phone = Phone::connected();
    phone.at_the_pull();
    phone.press("Comment");
    phone.put(&paper, 0, "A long thought");
    phone.is_left();
    let stores = phone.stores.into_iter();
    let stores = stores.map(|(account, (store, _))| (account, (store, Hands::default())));
    let mut phone = Phone::start_as(stores.collect(), true).with_github("active");
    phone.at_the_pull();
    phone.press("Comment");
    let page = phone.sheet(&paper);
    assert!(page.fields[0].is_locked && page.buttons.is_empty());
    // A letter that was on its way when the field was locked.
    phone.put(&paper, 0, "A");
    phone.is_slow = false;
    phone.settle(vec![]);
    phone.pass(400);
    let field = phone.sheet(&paper).fields.remove(0);
    assert!(!field.is_locked);
    assert_eq!(field.fill.unwrap().text, "A long thought");
}

#[test]
fn a_connection_ends_only_after_a_question() {
    let mut phone = Phone::connected();
    phone.act(&Action::OpenAccount(phone.account));
    phone.press("Connected accounts");
    phone.press("Disconnect");
    assert_eq!(phone.title(), "Disconnect GitHub?");
    assert!(phone.left("connections.disconnect").is_empty());
    phone.press("Disconnect");
    let args = phone.args("connections.disconnect");
    assert_eq!(args["service"], "github");
    assert_eq!(phone.title(), "Connected accounts");
}

fn shared(number: u64, title: &str) -> Value {
    let url = format!("https://github.com/ridgeline/maps/pull/{number}");
    json!({"url": url, "title": title, "kind": "pull", "state": "open"})
}

fn linking(seq: i64, author: &str, number: u64) -> Message {
    let words = format!("See https://github.com/ridgeline/maps/pull/{number}.");
    Message {
        body: Some(words),
        ..message(seq, author)
    }
}

#[test]
fn a_title_stands_below_a_message_only_for_whoever_may_see_it() {
    let mut phone = Phone::with(vec![linking(1, "theo", 7), linking(2, "mira", 8)]);
    let before = phone.board().keys;
    let cards = json!([{"message": "m1", "shared": shared(7, "Faster maps")}]);
    assert!(phone.answer("/v2/query/github.cards", cards));
    let rows = phone.rows();
    assert_eq!(rows[0].cards[0].title, "Faster maps");
    assert_eq!(
        rows[0].cards[0].about,
        "ridgeline/maps#7 · Pull request, open"
    );
    assert!(rows[0].spoken(None).contains("From GitHub: Faster maps"));
    assert!(rows[1].cards.is_empty());
    // Only that row looks different.
    let after = phone.board().keys;
    assert!(before[0] != after[0] && before[1] == after[1]);
    // Without an account at GitHub the browser opens it, and nobody can show others anything.
    phone.client.hints();
    phone.act(&rows[0].cards[0].tap);
    let open = Hint::Open("https://github.com/ridgeline/maps/pull/7".into());
    assert_eq!(phone.client.hints(), [open]);
    phone.does("m2", Does::Choose);
    assert!(
        titles(&mut phone.client)
            .iter()
            .all(|one| !one.contains("the title of"))
    );
    phone.act(&Action::Back);

    phone.services(Act::Open(Of::Connections));
    assert!(phone.answer(LIST, connection("active")));
    phone.act(&Action::Back);
    let now = json!([{
        "url": "https://github.com/ridgeline/maps/pull/8", "now": shared(8, "Secret maps"),
    }]);
    assert!(phone.answer("/v2/github/resolve", now));
    let own = phone.rows().remove(1).cards.remove(0);
    assert_eq!(own.title, "Secret maps");
    assert!(own.about.ends_with("Only you see this, with your account"));
    phone.act(&own.tap);
    assert_eq!(phone.title(), "maps#8");
    phone.act(&Action::Back);

    // Others see it after a question, which says exactly what.
    phone.does("m1", Does::Choose);
    assert!(
        titles(&mut phone.client)
            .iter()
            .all(|one| !one.contains("the title of"))
    );
    phone.act(&Action::Back);
    phone.does("m2", Does::Choose);
    phone.press("Show others the title of ridgeline/maps#8");
    let preview = json!({"id": "p1", "private": true, "shared": shared(8, "Secret maps")});
    assert!(phone.answer("/v2/github/preview", preview));
    let shape = view(&mut phone.client).shape;
    assert_eq!(shape.title, "Show others the title?");
    let text = shape.text.unwrap();
    assert!(
        text.contains("“Secret maps”") && text.contains("private repository"),
        "{text}"
    );
    assert!(phone.left("github.shareLink").is_empty());
    phone.press("Show it");
    assert_eq!(
        phone.args("github.shareLink"),
        json!({"message": "m2", "preview": "p1"})
    );
    assert_eq!(view(&mut phone.client).shape.room, Some(phone.room()));
}
