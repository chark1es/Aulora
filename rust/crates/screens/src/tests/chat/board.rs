//! Boards on a phone, with the real model behind them and a server that says what the test
//! wants it to.

use aulora_api::{
    access::Permission,
    board::{
        Board as ApiBoard, BoardSnapshot, BoardSummary, Card, CardSnapshot, CardSummary,
        ChecklistItem, Column, Comment, CommentPage, Label, MAX_FILES, Priority, Timer,
    },
};
use aulora_boards::{BoardSpot, Spot};
use aulora_client_board::Step;
use aulora_client_notices::Place;

use serde::Serialize;

use super::*;
use crate::{
    board::{Act, Pane, Pick, Sift, Source, State, Text, When},
    chat::Hint,
    files::{Chore, Picked, REMOVE, SEND, WARNING},
    paper::{Field, Page, Paper, Typing},
};

const EVERYTHING: [Permission; 5] = [
    Permission::ViewKanban,
    Permission::EditKanban,
    Permission::CommentKanban,
    Permission::ManageKanban,
    Permission::AttachFiles,
];

fn listed(archived: bool) -> BoardSummary {
    BoardSummary {
        id: id("b"),
        name: "Trail".into(),
        private: false,
        archived,
        updated_at: 1,
    }
}

fn board() -> ApiBoard {
    let column = |id: &str, name: &str, wip_limit| Column {
        id: id.into(),
        name: name.into(),
        wip_limit,
    };
    ApiBoard {
        id: id("b"),
        name: "Trail".into(),
        description: String::new(),
        columns: vec![
            column("todo", "To do", None),
            column("doing", "Doing", Some(1)),
        ],
        labels: vec![Label {
            id: "wood".into(),
            name: "Wood".into(),
            color: "#15803d".into(),
        }],
        private: false,
        members: vec![],
        creator: id("mira"),
        archived: false,
        created_at: 1,
        updated_at: 1,
        revision: 1,
        damaged: false,
    }
}

fn summary(name: &str, column: &str) -> CardSummary {
    CardSummary {
        id: id(name),
        column: column.into(),
        title: format!("Card {name}"),
        priority: Priority::None,
        labels: vec![],
        assignees: vec![],
        start_at: None,
        due_at: None,
        estimate_minutes: None,
        has_notes: true,
        checklist_done: 0,
        checklist_total: 1,
        links: 0,
        files: 0,
        timer: Timer {
            tracked_ms: 0,
            running: None,
        },
        archived: false,
        creator: id("mira"),
        created_at: 1,
        updated_at: 1,
        revision: 1,
        changes: 0,
        damaged: false,
    }
}

fn whole(revision: i64, title: &str) -> Card {
    let mut summary = summary("c1", "todo");
    (summary.revision, summary.title) = (revision, title.into());
    Card {
        board: id("b"),
        summary,
        notes: "Bring nails\n\nand rope".into(),
        checklist: vec![ChecklistItem {
            id: "rope".into(),
            text: "Rope".into(),
            done: false,
        }],
        github_links: vec![],
        links: vec![],
        files: vec![],
    }
}

fn value(of: impl Serialize) -> Value {
    serde_json::to_value(of).unwrap()
}

impl Phone {
    /// The server says what the workspace has, and what Mira may do on its boards.
    fn may_on_boards(&mut self, state: &str, permissions: &[Permission]) {
        let mut data = workspace(&[], &[channel("general", "text", 0)]);
        let me = &mut data["access"]["me"];
        me["sections"] = json!([["board", state]]);
        me["permissions"] = json!(Permissions::of(permissions).bits().to_string());
        self.hear(snapshot("workspace", data));
    }

    fn arrive(&mut self, stream: &str, data: Value) {
        self.hear(snapshot(stream, data));
        self.hear(Server::Ready {
            stream: stream.into(),
            cursor: 1,
        });
    }

    fn changes(&mut self, stream: &str, seq: i64, kind: &str, data: Value) {
        self.hear(Server::Event {
            stream: stream.into(),
            seq,
            kind: kind.into(),
            data: Some(data),
        });
    }

    fn does_board(&mut self, act: Act) {
        self.act(&Action::Board(self.account, act));
    }

    fn opens(&mut self, pane: Pane) {
        self.does_board(Act::Open(pane));
    }

    /// With the board on the screen: two cards to do, and one that fills its column.
    fn at_board() -> Self {
        let mut phone = Self::new();
        phone.may_on_boards("available", &EVERYTHING);
        phone.opens(Pane::List);
        phone.arrive("boards", value([listed(false)]));
        phone.opens(Pane::Board(id("b")));
        let cards = vec![
            summary("c1", "todo"),
            summary("c2", "todo"),
            summary("c3", "doing"),
        ];
        let found = BoardSnapshot {
            board: board(),
            cards,
        };
        phone.arrive("board:b", value(found));
        phone.out.clear();
        phone
    }

    fn at_card() -> Self {
        let mut phone = Self::at_board();
        phone.opens(Pane::Card(id("c1")));
        let comment = Comment {
            id: id("k1"),
            author: id("noor"),
            body: Some("Which ladder?".into()),
            at: 5,
            updated_at: 5,
            revision: 1,
        };
        let found = CardSnapshot {
            card: whole(1, "Card c1"),
            comments: CommentPage {
                comments: vec![comment],
                next: None,
            },
            activity: vec![],
        };
        phone.arrive("card:c1", value(found));
        phone.out.clear();
        phone.client.hints();
        phone
    }

    /// The rows of a column as a finger sees them, by their numbers.
    fn stands(&mut self, column: usize) -> Vec<i64> {
        let wall = self.client.wall(self.account, &id("b")).unwrap();
        wall.columns[column]
            .keys
            .iter()
            .map(|(id, _)| *id)
            .collect()
    }

    /// Someone lets a card go above these rows.
    fn drops(&mut self, card: &str, column: &str, below: &[i64]) {
        let account = self.account;
        self.call(|client, now| {
            client.drop_card(account, &id("b"), &id(card), (column, below), now)
        });
    }

    /// The titles of a column, from top to bottom.
    fn column(&mut self, column: usize) -> Vec<String> {
        let wall = self.client.wall(self.account, &id("b")).unwrap();
        let cards = &wall.columns[column];
        let titles = (0..cards.keys.len()).map(|at| {
            let card = self
                .client
                .walled(self.account, &id("b"), &cards.column, at)
                .unwrap();
            card.tile.title
        });
        titles.collect()
    }

    fn refuses(&mut self, call: &Value, code: Code, why: &str) {
        let error = Failure {
            code,
            message: why.into(),
            retry_after_ms: None,
        };
        let op = id(call["op"].as_str().unwrap());
        self.hear(Server::Failed { op, error });
    }

    fn writes_in(&mut self, text: &Text, typed: &str, is_composing: bool) {
        let (account, paper) = (self.account, Paper::Board(text.clone()));
        let end = typed.encode_utf16().count();
        let typing = Typing {
            text: typed.into(),
            chosen: end..end,
            is_composing,
        };
        self.call(|client, now| client.wrote_page((account, &paper, 0), typing, now));
    }

    fn page_of(&self, text: &Text) -> Page {
        let paper = Paper::Board(text.clone());
        self.client.page(self.account, &paper, self.now()).unwrap()
    }

    fn field_of(&self, text: &Text) -> Field {
        self.page_of(text).fields.remove(0)
    }
}

#[test]
fn a_workspace_shows_its_boards_only_to_whoever_may_see_them() {
    let mut phone = Phone::new();
    assert_eq!(titles(&mut phone.client), ["Channels", "general"]);
    phone.may_on_boards("noAccess", &[]);
    assert_eq!(titles(&mut phone.client), ["Channels", "general"]);
    phone.may_on_boards("available", &[Permission::ViewKanban]);
    assert_eq!(titles(&mut phone.client), ["Boards", "Channels", "general"]);

    phone.tap("Boards");
    assert_eq!(status(&mut phone.client), "Loading…");
    phone.arrive("boards", json!([]));
    // They may not make one, so nothing offers it.
    assert!(status(&mut phone.client).contains("Whoever manages boards"));
    let labels = |phone: &mut Phone| -> Vec<String> {
        let buttons = view(&mut phone.client).shape.buttons;
        buttons.into_iter().map(|button| button.label).collect()
    };
    assert_eq!(labels(&mut phone), ["Search"]);
    phone.may_on_boards("available", &EVERYTHING);
    assert_eq!(labels(&mut phone), ["Search", "New board"]);
}

#[test]
fn a_board_is_a_column_at_a_time_with_counts() {
    let mut phone = Phone::at_board();
    let shape = view(&mut phone.client).shape;
    assert_eq!(shape.wall, Some((phone.account, id("b"))));
    let wall = phone.client.wall(phone.account, &id("b")).unwrap();
    let heads: Vec<(&str, &str, bool)> = wall
        .heads
        .iter()
        .map(|head| (head.name.as_str(), head.count.as_str(), head.is_full))
        .collect();
    assert_eq!(heads, [("To do", "2", false), ("Doing", "1/1", true)]);
    assert_eq!(wall.heads[1].spoken, "Doing, 1 card, at most 1, full");
    // Nobody makes a card in a full column.
    assert!(wall.columns[0].add.is_some() && wall.columns[1].add.is_none());
    assert_eq!(phone.column(0), ["Card c1", "Card c2"]);
    phone.client.hints();
    // The second time, somebody is there already.
    for _ in 0..2 {
        phone.client.show_column(phone.account, &id("b"), "doing");
    }
    assert_eq!(phone.client.hints(), [Hint::Tick]);
    assert_eq!(phone.client.wall(phone.account, &id("b")).unwrap().at, 1);
    // Somebody removes the column in view.
    let mut less = board();
    less.columns.pop();
    phone.changes("board:b", 2, "board", value(less));
    assert_eq!(phone.client.wall(phone.account, &id("b")).unwrap().at, 0);
}

#[test]
fn a_card_moves_with_its_menu_and_by_dragging_and_goes_back_if_refused() {
    let mut phone = Phone::at_board();
    phone.opens(Pane::Choices(id("c1")));
    // The same is in the menu that opens on the card itself.
    let rows = view(&mut phone.client).rows;
    let menu = phone.client.card_menu(phone.account, &id("c1"));
    let titles = |rows: &[Row]| rows.iter().map(|row| row.title.clone()).collect::<Vec<_>>();
    assert_eq!(titles(&menu), titles(&rows));
    // The other column is full, and says so.
    assert_eq!(phone.row("Doing").tap, None);
    phone.tap("Down");
    // The menu is done with.
    assert_eq!(view(&mut phone.client).shape.title, "Trail");
    assert_eq!(phone.column(0), ["Card c2", "Card c1"]);
    let moved = phone.left("board.move_card");
    assert_eq!(moved.len(), 1);
    phone.refuses(&moved[0], Code::Denied, "Not now.");
    assert_eq!(phone.column(0), ["Card c1", "Card c2"]);
    assert_eq!(status(&mut phone.client), "Not now.");

    // Dragged to the top, and then let go where it is.
    phone.out.clear();
    let first = phone.stands(0)[0];
    phone.drops("c2", "todo", &[first]);
    assert_eq!(phone.column(0), ["Card c2", "Card c1"]);
    let args = &phone.left("board.move_card")[0]["args"];
    assert_eq!(
        (&args["card"], &args["before"]),
        (&json!("c2"), &json!("c1"))
    );
    phone.out.clear();
    phone.drops("c2", "todo", &[first]);
    assert!(phone.left("board.move_card").is_empty());

    // Into the next column, which is full.
    let below = phone.stands(1);
    phone.drops("c2", "doing", &below);
    assert!(phone.left("board.move_card").is_empty());
    assert!(status(&mut phone.client).contains("full"));
    assert_eq!(phone.column(0), ["Card c2", "Card c1"]);
}

#[test]
fn a_card_lands_where_someone_saw_a_gap_whatever_others_have_moved() {
    let mut phone = Phone::at_board();
    // The gap is above both cards of the first column. Then somebody archives the upper one.
    let below = phone.stands(0);
    let mut gone = summary("c1", "todo");
    (gone.archived, gone.revision) = (true, 2);
    let change = json!({"id": "c1", "card": gone});
    phone.changes("board:b", 2, "card", change);
    assert_eq!(phone.column(0), ["Card c2"]);
    phone.drops("c3", "todo", &below);
    let args = &phone.left("board.move_card")[0]["args"];
    assert_eq!(
        (&args["card"], &args["column"], &args["before"]),
        (&json!("c3"), &json!("todo"), &json!("c2"))
    );
    assert_eq!(phone.column(0), ["Card c3", "Card c2"]);
    // Everything below the gap is gone, so the card goes to the end.
    phone.out.clear();
    phone.drops("c2", "doing", &[i64::MAX]);
    let args = &phone.left("board.move_card")[0]["args"];
    assert_eq!(
        (&args["column"], &args["before"]),
        (&json!("doing"), &Value::Null)
    );
}

#[test]
fn whoever_may_only_look_is_offered_nothing_else() {
    let mut phone = Phone::at_card();
    phone.may_on_boards("available", &[Permission::ViewKanban]);
    for row in view(&mut phone.client).rows {
        assert!(row.tap.is_none() && row.more.is_none(), "{row:?}");
    }
    phone.client.back();
    assert!(status(&mut phone.client).contains("not change it"));
    let wall = phone.client.wall(phone.account, &id("b")).unwrap();
    assert!(wall.columns.iter().all(|column| column.add.is_none()));
    let card = phone.client.walled(phone.account, &id("b"), "todo", 0);
    assert_eq!(card.unwrap().card, None);
    // A tap that was on its way when the right went.
    phone.does_board(Act::Step(id("c1"), Step::Down));
    assert!(phone.left("board.move_card").is_empty());
}

#[test]
fn a_notice_about_a_card_leads_to_it_on_its_board() {
    let mut phone = Phone::new();
    phone.client.use_notices(None, 0);
    let place = Place::Card {
        board: Some(id("b")),
        card: id("c1"),
    };
    let touch = Action::GoTo(phone.account, place, String::new());
    // Whoever can't see boards finds it in the list at least.
    phone.may_on_boards("noAccess", &[]);
    phone.act(&touch);
    assert_eq!(stack(&mut phone.client)[1..], ["For you"]);
    phone.act(&Action::Back);
    phone.may_on_boards("available", &[Permission::ViewKanban]);
    phone.act(&touch);
    assert_eq!(stack(&mut phone.client)[1..], ["Board", "Card"]);
}

#[test]
fn a_filter_narrows_the_columns_until_someone_clears_it() {
    let mut phone = Phone::at_board();
    phone.opens(Pane::Filter(id("b")));
    let text = Text::Filter(id("b"));
    phone.opens(Pane::Write(text.clone()));
    phone.writes_in(&text, "c2", false);
    phone.does_board(Act::Save(text));
    assert_eq!(view(&mut phone.client).shape.title, "Filter");
    phone.client.back();
    assert_eq!(phone.column(0), ["Card c2"]);
    let wall = phone.client.wall(phone.account, &id("b")).unwrap();
    assert_eq!(wall.heads[0].count, "1 of 2");
    assert_eq!(wall.sifted.as_deref(), Some("Only cards with “c2”"));
    phone.does_board(Act::Filter(id("b"), Sift::Priority(Priority::High)));
    assert!(phone.column(0).is_empty());
    phone.does_board(Act::Unfilter(id("b")));
    assert_eq!(phone.column(0).len(), 2);
}

#[test]
fn a_card_shows_all_of_it_and_changes_with_a_tap() {
    let mut phone = Phone::at_card();
    let shown = titles(&mut phone.client);
    for title in [
        "Card c1",
        "Description",
        "Checklist, 0 of 1 done",
        "Rope",
        "Comments",
    ] {
        assert!(shown.iter().any(|own| own == title), "{title} in {shown:?}");
    }
    // A paragraph in each row, and none for an empty line.
    let rows = view(&mut phone.client).rows;
    let notes: Vec<&str> = rows
        .iter()
        .filter(|row| row.title.is_empty())
        .map(|row| row.detail.as_str())
        .collect();
    assert_eq!(notes, ["Bring nails", "and rope"]);

    assert_eq!(phone.row("Rope").check, Some(false));
    phone.tap("Rope");
    assert_eq!(phone.row("Rope").check, Some(true));
    let sent = phone.left("board.update_card").remove(0);
    assert_eq!(sent["args"]["checklist"][0]["done"], true);
    phone.done(&sent, json!(2));
    phone.out.clear();

    phone.tap("Due");
    phone.opens(Pane::Pick(id("c1"), Pick::OtherDay(When::Due)));
    assert!(view(&mut phone.client).shape.day.is_some());
    phone.call(|client, now| client.choose_day("2027-02-03", now));
    // Back on the card, and not on the list of days.
    assert_eq!(view(&mut phone.client).shape.title, "Trail");
    assert!(phone.row("Due").detail.starts_with("Feb 3"));
    let sent = &phone.left("board.update_card")[0]["args"];
    assert_eq!(sent["dueAt"], json!(1_801_699_199_000_i64));
}

/// The menu of a line is open while somebody else gives it other words.
#[test]
fn a_line_with_new_words_is_not_removed_unseen() {
    let mut phone = Phone::at_card();
    let mut card = whole(2, "Card c1");
    let item = card.checklist[0].id.clone();
    phone.opens(Pane::Item(id("c1"), item.clone()));
    assert_eq!(status(&mut phone.client), "Rope");
    card.checklist[0].text = "Confirm the new room".into();
    phone.changes("card:c1", 2, "card", value(card));
    // The finger was on it already.
    phone.does_board(Act::RemoveItem(id("c1"), item.clone(), "Rope".into()));
    assert!(phone.left("board.update_card").is_empty());
    // The menu closes with the tap. On the card the line stands there with its new words.
    let said = status(&mut phone.client);
    assert!(said.starts_with("Someone else changed this"), "{said}");
    assert_eq!(phone.row("Confirm the new room").check, Some(false));

    let menu = Pane::Item(id("c1"), item);
    phone.opens(menu.clone());
    assert_eq!(status(&mut phone.client), "Confirm the new room");
    phone.tap("Remove");
    let sent = &phone.left("board.update_card")[0]["args"];
    assert_eq!(sent["checklist"], json!([]));
    // A refusal that comes while a menu is open leaves there what the menu is about.
    phone.opens(menu);
    phone.refuse("board.update_card", Code::Invalid);
    let said = status(&mut phone.client);
    assert_eq!(said, "Not like this.\nConfirm the new room");
}

#[test]
fn two_people_write_the_same_title() {
    let mut phone = Phone::at_card();
    let text = Text::Card(id("c1"), Spot::Title);
    phone.opens(Pane::Write(text.clone()));
    let before = view(&mut phone.client).shape;
    let fill = phone.field_of(&text).fill.unwrap();
    assert_eq!(fill.text, "Card c1");
    phone.writes_in(&text, "Card c1", false);
    phone.writes_in(&text, "Card c1 ん", true);
    // The field is left alone, and so is the screen around it.
    assert_eq!(phone.field_of(&text).fill, None);
    assert_eq!(view(&mut phone.client).shape, before);
    phone.changes("card:c1", 2, "card", value(whole(2, "The ladder")));
    assert_eq!(phone.field_of(&text).fill, None);
    assert_eq!(view(&mut phone.client).shape, before);

    let field = phone.field_of(&text);
    assert_eq!(field.theirs.as_deref(), Some("The ladder"));
    // It needs this person.
    assert!(field.state.unwrap().1);
    let paper = phone.page_of(&text);
    let labels: Vec<&str> = paper.buttons.iter().map(|one| one.label.as_str()).collect();
    assert_eq!(labels, ["Use mine", "Use theirs"]);
    // Return would press a main one.
    assert!(paper.buttons.iter().all(|button| !button.main));
    assert!(phone.left("board.update_card").is_empty());
    phone.act(&paper.buttons[0].action);
    let sent = &phone.left("board.update_card")[0]["args"];
    assert_eq!(
        (&sent["title"], &sent["revision"]),
        (&json!("Card c1 ん"), &json!(2))
    );
    assert!(view(&mut phone.client).shape.paper.is_none());
}

#[test]
fn only_a_long_text_keeps_the_breaks_in_what_someone_pastes() {
    let mut phone = Phone::at_card();
    let title = Text::Card(id("c1"), Spot::Title);
    phone.opens(Pane::Write(title.clone()));
    assert_eq!(phone.page_of(&title).starts_in, Some(0));
    phone.writes_in(&title, "The\nladder", false);
    assert_eq!(phone.field_of(&title).fill.unwrap().text, "The ladder");
    phone.does_board(Act::Save(title));
    let sent = &phone.left("board.update_card")[0]["args"];
    assert_eq!(sent["title"], json!("The ladder"));

    let notes = Text::Card(id("c1"), Spot::Notes);
    phone.opens(Pane::Write(notes.clone()));
    phone.writes_in(&notes, "Bring:\n- maps", false);
    assert_eq!(phone.field_of(&notes).fill, None);
    // Whoever may only look gets no keyboard.
    phone.may_on_boards("available", &[Permission::ViewKanban]);
    assert_eq!(phone.page_of(&notes).starts_in, None);
}

#[test]
fn a_text_that_isnt_saved_says_so_and_can_be_thrown_away() {
    let mut phone = Phone::at_card();
    let text = Text::Card(id("c1"), Spot::Title);
    phone.opens(Pane::Write(text.clone()));
    phone.writes_in(&text, "Ladders", false);
    phone.client.back();
    let row = phone.row("Ladders");
    assert_eq!(row.detail, "Not saved yet");
    phone.does_board(Act::Discard(text));
    phone.row("Card c1");
}

#[test]
fn a_comment_calls_whom_it_names() {
    let mut phone = Phone::at_card();
    let ticket = {
        phone.pass(1);
        let account = phone.account;
        phone.call(|client, _| client.accounts.ask_names(account, vec![id("theo")]));
        let asked = sent(&phone.out);
        let found = asked.iter().find(|(_, path, body)| {
            *path == "/v2/query/people.by_id" && body["users"][0] == "theo"
        });
        found.expect("names are asked for").0
    };
    let theo = json!([person("theo", "Theo Park", None)]);
    phone.call(|client, now| client.handle(reply(ticket, 200, theo), now));
    let text = Text::Card(id("c1"), Spot::Comment);
    phone.opens(Pane::Write(text.clone()));
    phone.writes_in(&text, "ask @the", false);
    let offers = phone.field_of(&text).offers;
    assert_eq!(offers[0].name, "@Theo Park");
    let (account, paper) = (phone.account, Paper::Board(text.clone()));
    phone.call(|client, now| client.take_offer((account, &paper, 0), &offers[0].name, now));
    let fill = phone.field_of(&text).fill.unwrap();
    assert!(fill.text.starts_with("ask @Theo Park"));
    assert_eq!(
        fill.chosen.map(|chosen| chosen.start),
        Some(fill.text.len())
    );
    phone.does_board(Act::Save(text));
    let sent = &phone.left("board.add_comment")[0]["args"];
    assert_eq!(sent["mentions"], json!(["theo"]));
}

#[test]
fn a_comment_stands_there_until_the_server_has_it_or_someone_gives_it_up() {
    let mut phone = Phone::at_card();
    let text = Text::Card(id("c1"), Spot::Comment);
    phone.opens(Pane::Write(text.clone()));
    phone.writes_in(&text, "Which nails?", false);
    phone.does_board(Act::Save(text));
    // The field is free for the next one at once.
    phone.row("Write a comment");
    let own = |phone: &mut Phone| {
        let rows = view(&mut phone.client).rows;
        let own = rows.into_iter().find(|row| row.detail == "Which nails?");
        own.map(|row| row.title)
    };
    assert!(own(&mut phone).unwrap().ends_with(", not saved yet"));
    let sent = phone.left("board.add_comment").remove(0);
    phone.refuses(&sent, Code::Invalid, "Too many comments.");
    let title = own(&mut phone).unwrap();
    assert!(
        title.ends_with(", not saved: Too many comments."),
        "{title}"
    );

    phone.out.clear();
    phone.tap("Try again");
    let again = phone.left("board.add_comment").remove(0);
    assert_eq!(again["args"], sent["args"]);
    assert_ne!(again["op"], sent["op"]);
    phone.refuses(&again, Code::Invalid, "Too many comments.");
    phone.out.clear();
    phone.tap("Throw it away");
    // Nobody else has the words, so that is a question.
    assert_eq!(
        view(&mut phone.client).shape.title,
        "Discard what you wrote?"
    );
    phone.act(&Action::Back);
    assert!(own(&mut phone).is_some());
    phone.tap("Throw it away");
    phone.press("Discard");
    assert_eq!(own(&mut phone), None);
    assert!(phone.left("board.add_comment").is_empty());
}

#[test]
fn a_new_card_stands_there_at_once_and_is_kept_if_the_server_refuses() {
    let mut phone = Phone::at_board();
    let text = Text::Board(id("b"), BoardSpot::NewCard("todo".into()));
    phone.opens(Pane::Write(text.clone()));
    phone.writes_in(&text, "Paint", false);
    phone.does_board(Act::Save(text.clone()));
    // The field is empty for the next one.
    assert_eq!(phone.field_of(&text).fill.unwrap().text, "");
    phone.client.back();
    assert_eq!(phone.column(0), ["Card c1", "Card c2", "Paint"]);
    let made = phone.left("board.create_card").remove(0);
    phone.refuses(&made, Code::Invalid, "Too many cards.");
    let card = phone
        .client
        .walled(phone.account, &id("b"), "todo", 2)
        .unwrap();
    assert_eq!(card.tile.state, State::Failed("Too many cards.".into()));
    phone.out.clear();
    // Whatever someone touches or holds, and whatever a screen reader offers, is the same menu.
    let menu = card.more.unwrap();
    assert_eq!(card.tap.as_ref(), Some(&menu));
    phone.act(&menu);
    assert_eq!(status(&mut phone.client), "Not saved: Too many cards.");
    assert_eq!(
        titles(&mut phone.client),
        ["What you wrote", "Try again", "Copy", "Discard"]
    );
    phone.client.hints();
    phone.tap("Copy");
    assert!(phone.client.hints().contains(&Hint::Copy("Paint".into())));
    phone.act(&menu);
    phone.tap("Discard");
    assert_eq!(
        view(&mut phone.client).shape.title,
        "Discard what you wrote?"
    );
    phone.act(&Action::Back);
    assert_eq!(phone.column(0), ["Card c1", "Card c2", "Paint"]);
    assert!(phone.left("board.create_card").is_empty());

    phone.act(&menu);
    phone.tap("Try again");
    let again = phone.left("board.create_card").remove(0);
    assert_eq!(again["args"]["title"], "Paint");
    phone.refuses(&again, Code::Invalid, "Too many cards.");
    // It is another try, so the menu of the first one leads nowhere.
    phone.act(&menu);
    assert!(titles(&mut phone.client).is_empty());
    phone.act(&Action::Back);
    let (account, board) = (phone.account, id("b"));
    let card = phone.client.walled(account, &board, "todo", 2).unwrap();
    phone.act(&card.more.unwrap());
    phone.tap("Discard");
    phone.press("Discard");
    assert_eq!(phone.column(0), ["Card c1", "Card c2"]);
}

#[test]
fn a_board_that_someone_makes_opens_in_place_of_the_form() {
    let mut phone = Phone::new();
    phone.may_on_boards("available", &EVERYTHING);
    phone.opens(Pane::List);
    phone.arrive("boards", json!([]));
    phone.opens(Pane::New);
    phone.does_board(Act::Save(Text::NewBoard));
    // Without a name nothing is sent, and someone hears why.
    assert!(phone.left("board.create").is_empty());
    assert!(matches!(phone.client.hints()[..], [Hint::Say(_)]));
    phone.tap("Only chosen people");
    assert_eq!(phone.row("Only chosen people").check, Some(true));
    phone.writes_in(&Text::NewBoard, "Trail", false);
    phone.does_board(Act::Save(Text::NewBoard));
    let made = phone.left("board.create").remove(0);
    assert_eq!(
        (&made["args"]["name"], &made["args"]["private"]),
        (&json!("Trail"), &json!(true))
    );
    phone.done(&made, json!("b"));
    phone.changes(
        "boards",
        2,
        "board",
        json!({"id": "b", "board": listed(false)}),
    );
    assert_eq!(view(&mut phone.client).shape.title, "Trail");
    phone.client.back();
    assert_eq!(view(&mut phone.client).shape.title, "Boards");
}

#[test]
fn a_limit_that_somebody_else_sets_meanwhile_is_seen_first() {
    let mut phone = Phone::at_board();
    let text = Text::Limit(id("b"), "doing".into());
    phone.opens(Pane::Write(text.clone()));
    assert_eq!(phone.field_of(&text).fill.unwrap().text, "1");
    phone.writes_in(&text, "3", false);
    let mut theirs = board();
    theirs.columns[1].wip_limit = Some(5);
    theirs.revision = 2;
    phone.changes("board:b", 2, "board", value(theirs));
    phone.does_board(Act::Save(text.clone()));
    assert!(phone.left("board.update").is_empty());
    let (why, is_problem) = phone.field_of(&text).state.unwrap();
    assert!(is_problem && why.contains("changed to 5"), "{why}");
    // They have seen it now.
    phone.does_board(Act::Save(text));
    let mine = phone.left("board.update").remove(0);
    assert_eq!(mine["args"]["columns"][1]["wipLimit"], 3);
}

#[test]
fn what_did_not_get_in_waits_on_the_board() {
    let mut phone = Phone::at_card();
    let notes = Text::Card(id("c1"), Spot::Notes);
    phone.opens(Pane::Write(notes.clone()));
    phone.writes_in(&notes, "Bring screws", false);
    let new = Text::Board(id("b"), BoardSpot::NewCard("doing".into()));
    phone.opens(Pane::Write(new.clone()));
    phone.writes_in(&new, "Paint", false);
    // Somebody deletes the card, and then the column.
    let gone = json!({"id": "c1", "card": null});
    phone.changes("board:b", 2, "card", gone);
    let mut theirs = board();
    theirs.columns.remove(1);
    theirs.revision = 2;
    phone.changes("board:b", 3, "board", value(theirs));

    phone.opens(Pane::Board(id("b")));
    let state = view(&mut phone.client).status.unwrap();
    assert!(state.contains("2 things that you wrote"), "{state}");
    phone.opens(Pane::Menu(id("b")));
    phone.tap("What didn’t get in");
    phone.tap("Bring screws");
    assert!(
        phone
            .row("Description on a card")
            .detail
            .contains("Bring screws")
    );
    phone.tap("Throw it away");
    phone.press("Discard");
    phone.out.clear();
    phone.tap("Paint");
    phone.tap("Put into To do");
    let made = phone.left("board.create_card").remove(0);
    assert_eq!(made["args"]["column"], "todo");
    let state = view(&mut phone.client).status.unwrap();
    assert_eq!(state, "Everything that you wrote is where it belongs.");
}

#[test]
fn a_card_from_a_link_keeps_the_link_for_copying() {
    let link = "https://github.com/acme/app/issues/12";
    let mut phone = Phone::at_board();
    let text = Text::Board(id("b"), BoardSpot::NewCard("todo".into()));
    phone.opens(Pane::Write(text.clone()));
    phone.writes_in(&text, link, false);
    phone.does_board(Act::Save(text));
    phone.client.back();
    let made = phone.left("board.create_card").remove(0);
    phone.refuses(&made, Code::Invalid, "Too many cards.");
    let (account, board) = (phone.account, id("b"));
    let card = phone.client.walled(account, &board, "todo", 2).unwrap();
    assert_eq!(card.tile.title, "acme/app #12");
    phone.act(&card.more.unwrap());
    assert_eq!(phone.row("What you wrote").detail, link);
    phone.client.hints();
    phone.tap("Copy");
    assert!(phone.client.hints().contains(&Hint::Copy(link.into())));
}

#[test]
fn a_card_says_what_is_too_many_before_the_phone_reads_any_of_it() {
    let mut phone = Phone::at_card();
    let (account, card) = (phone.account, id("c1"));
    let mut numbers = vec![];
    while let Some(file) = phone
        .client
        .attach_to_card(account, &card, "ladder.jpg".into())
    {
        numbers.push(file);
        assert!(numbers.len() <= MAX_FILES);
    }
    // Each has a number only if the app may read it.
    assert_eq!(numbers.len(), MAX_FILES);
    let said = status(&mut phone.client);
    assert!(said.starts_with("A card can have up to 20 files"), "{said}");
    // Whoever takes one out has a place again.
    phone.client.drop_coming(account, numbers[0]);
    let next = phone
        .client
        .attach_to_card(account, &card, "rope.jpg".into());
    assert!(next.is_some());
}

#[test]
fn a_photo_that_says_where_it_was_taken_waits_for_an_answer() {
    let picked = || Picked {
        source: "copy1".into(),
        name: "ladder.jpg".into(),
        mime: "image/jpeg".into(),
        size: 5,
        modified: None,
        dimensions: None,
        thumbnail_size: None,
    };
    for sends in [true, false] {
        let mut phone = Phone::at_card();
        phone.tap("Add a photo");
        let account = phone.account;
        assert_eq!(
            phone.client.hints(),
            [Hint::Choose(account, id("c1"), Source::Photos)]
        );
        let file = phone
            .client
            .attach_to_card(account, &id("c1"), "ladder.jpg".into());
        assert_eq!(phone.row("ladder.jpg").detail, "Preparing");
        phone.out.clear();
        phone.client.ask_about(account, file.unwrap(), picked());
        phone.call(Client::tick);
        assert_eq!(phone.row("ladder.jpg").detail, WARNING);
        // Nothing of it has left.
        assert!(phone.out.is_empty(), "{:?}", phone.out);
        assert!(phone.client.is_busy());
        phone.tap(if sends { SEND } else { REMOVE });
        let frees = Chore::Free {
            owner: phone.client.owner(account).unwrap().to_owned(),
            source: "copy1".into(),
        };
        assert_eq!(phone.client.chores().contains(&frees), !sends);
        assert_eq!(phone.client.is_busy(), sends);
        assert_eq!(phone.out.is_empty(), !sends);
        let there = titles(&mut phone.client).contains(&"ladder.jpg".to_owned());
        assert_eq!(there, sends);
        if !sends {
            continue;
        }
        // On its way it can be stopped, and that button says so.
        let row = phone.row("ladder.jpg");
        assert_eq!((row.tap.unwrap().1, row.more), ("Stop", None));
        phone.refuse("attachments.start", Code::Invalid);
        // Nothing takes it away without saying so.
        let row = phone.row("ladder.jpg");
        assert_eq!((row.tap, row.more), (None, None));
        assert_eq!(row.detail, "Not like this.");
        assert!(phone.row("Try again").tap.is_some());
        phone.tap(REMOVE);
        assert!(!titles(&mut phone.client).contains(&"ladder.jpg".to_owned()));
    }
}

/// The app goes on with a file for a moment after someone has stopped it.
#[test]
fn a_file_that_was_stopped_while_it_was_prepared_leaves_nothing() {
    let mut phone = Phone::at_card();
    let account = phone.account;
    let file = phone
        .client
        .attach_to_card(account, &id("c1"), "ladder.dng".into())
        .unwrap();
    phone.tap("ladder.dng");
    assert!(!titles(&mut phone.client).contains(&"ladder.dng".to_owned()));
    phone.client.chores();
    phone.client.hints();
    let picked = Picked {
        source: "copy1".into(),
        name: "ladder.dng".into(),
        mime: "image/x-adobe-dng".into(),
        size: 5,
        modified: None,
        dimensions: None,
        thumbnail_size: None,
    };
    phone.client.ask_about(account, file, picked);
    let owner = phone.client.owner(account).unwrap().to_owned();
    let source = "copy1".into();
    assert_eq!(phone.client.chores(), [Chore::Free { owner, source }]);
    // Nobody hears a question that can't be answered.
    assert!(phone.client.hints().is_empty());
}

/// The session ends while a question about one file is open, and while the app still prepares two
/// others.
#[test]
fn a_photo_for_a_card_goes_when_its_session_is_replaced() {
    let mut phone = Phone::at_card();
    let account = phone.account;
    let files = ["asks.dng", "late.dng", "later.jpg"].map(|name| {
        let file = phone
            .client
            .attach_to_card(account, &id("c1"), name.to_owned());
        (name.to_owned(), file.unwrap())
    });
    let picked = |name: &str| Picked {
        source: format!("copy of {name}"),
        name: name.into(),
        mime: "image/x-adobe-dng".into(),
        size: 5,
        modified: None,
        dimensions: None,
        thumbnail_size: None,
    };
    let owner = phone.client.owner(account).unwrap().to_owned();
    let free = |name: &str| Chore::Free {
        owner: owner.clone(),
        source: format!("copy of {name}"),
    };
    let [asks, late, later] = &files;
    phone.client.ask_about(account, asks.1, picked(&asks.0));
    assert!(!phone.client.chores().contains(&free(&asks.0)));
    phone.signs_in_again();
    assert_ne!(phone.account, account);
    // The folder is that of the new session too, so nothing else of it goes.
    assert_eq!(phone.client.owner(phone.account), Some(owner.as_str()));
    let chores = phone.client.chores();
    assert!(chores.contains(&free(&asks.0)), "{chores:?}");
    let clears = |chore: &Chore| matches!(chore, Chore::Clear { .. });
    assert!(!chores.iter().any(clears), "{chores:?}");

    phone.client.hints();
    phone.client.ask_about(account, late.1, picked(&late.0));
    assert_eq!(phone.client.chores(), [free(&late.0)]);
    assert!(phone.client.hints().is_empty());
    phone.call(|client, now| client.picked(account, later.1, picked(&later.0), now));
    assert_eq!(phone.client.chores(), [free(&later.0)]);
}

#[test]
fn a_full_card_offers_no_camera() {
    let mut phone = Phone::at_card();
    let (account, card) = (phone.account, id("c1"));
    let mut last = None;
    for _ in 0..MAX_FILES {
        assert!(titles(&mut phone.client).contains(&"Add a photo".to_owned()));
        // The app is still preparing all of them.
        last = phone
            .client
            .attach_to_card(account, &card, "ladder.jpg".into());
    }
    let shown = titles(&mut phone.client);
    for words in ["Add a photo", "Add a file"] {
        assert!(!shown.contains(&words.to_owned()), "{shown:?}");
    }
    let detail = phone.row("This card is full").detail;
    assert_eq!(detail, "A card can have up to 20 files.");
    phone.client.drop_coming(account, last.unwrap());
    phone.row("Add a photo");
}

#[test]
fn lost_access_takes_the_board_and_leaves_the_own_words() {
    let mut phone = Phone::at_card();
    let text = Text::Card(id("c1"), Spot::Comment);
    phone.opens(Pane::Write(text.clone()));
    phone.writes_in(&text, "Which nails?", false);
    // On its way, and nobody will take it any more.
    phone.does_board(Act::Save(text.clone()));
    phone.opens(Pane::Write(text.clone()));
    phone.writes_in(&text, "The long one", false);
    phone.hear(Server::Closed {
        stream: "board:b".into(),
        error: Failure {
            code: Code::Denied,
            message: "Gone.".into(),
            retry_after_ms: None,
        },
    });
    let shown = view(&mut phone.client).shape;
    assert_eq!(shown.title, "What you wrote");
    let words = shown.text.unwrap();
    assert!(
        words.contains("Trail") || words.contains("Card c1"),
        "{words}"
    );
    assert!(words.contains("The long one"), "{words}");
    assert!(words.contains("Which nails?"), "{words}");
    phone.client.hints();
    phone.act(&Action::CopyRescued);
    let hints = phone.client.hints();
    let [Hint::Copy(copied)] = &hints[..] else {
        panic!("{hints:?}");
    };
    assert!(copied.contains("The long one") && copied.contains("Which nails?"));
    assert!(phone.client.wall(phone.account, &id("b")).is_none());
    let (_, screens) = phone.client.open().unwrap().stack.unwrap();
    for screen in &screens[1..screens.len() - 1] {
        assert!(!format!("{screen:?}").contains("Bring nails"), "{screen:?}");
    }
    // A stream that is only late costs nobody anything.
    let mut phone = Phone::at_card();
    phone.hear(Server::Closed {
        stream: "board:b".into(),
        error: Failure {
            code: Code::Unavailable,
            message: "Later.".into(),
            retry_after_ms: Some(1000),
        },
    });
    assert_eq!(phone.column(0).len(), 2);
}

/// Android can end the app without a word as soon as they leave it. An iPhone asks for a pause
/// before that, and waits for the store.
#[test]
fn what_someone_wrote_is_there_after_a_restart() {
    for pauses in [false, true] {
        writes_and_starts_again(pauses);
    }
}

fn writes_and_starts_again(pauses: bool) {
    let mut phone = Phone::at_card();
    // On its way, and the server hasn't answered.
    let text = Text::Card(id("c1"), Spot::Comment);
    phone.opens(Pane::Write(text.clone()));
    phone.writes_in(&text, "Which nails?", false);
    phone.does_board(Act::Save(text));
    let text = Text::Card(id("c1"), Spot::Notes);
    phone.opens(Pane::Write(text.clone()));
    phone.writes_in(&text, "Bring screws", false);
    phone.client.hints();
    phone.is_left();
    if pauses {
        phone.call(Client::pause);
        assert!(phone.client.hints().contains(&Hint::Rested));
    }
    let place = phone.client.place().unwrap();
    let saved = serde_json::to_string(&place).unwrap();
    assert!(
        !saved.contains("screws") && !saved.contains("Trail"),
        "{saved}"
    );

    let stores = std::mem::take(&mut phone.stores);
    let (mut client, _) = Client::new(
        Device {
            name: "Pixel 8".into(),
            platform: "android".into(),
        },
        chance(),
        AUTHORITY,
    );
    client.resume(serde_json::from_str(&saved).unwrap());
    let kept = Saved {
        accounts: vec![kept("mira")],
        visit: None,
    };
    let out = client.handle(Event::Recalled(Ok(kept)), NOW);
    let mut next = Phone::before(client, &out, BTreeMap::new());
    let account = next.account;
    // The same phone has the same store.
    let errands = next.client.errands();
    next.stores = stores.into_values().map(|own| (account, own)).collect();
    for errand in errands {
        if let Errand::Run { account, work } = errand {
            let (store, hands) = next.stores.get_mut(&account).unwrap();
            let backs = hands.run(store, work);
            next.call(|client, now| client.stored(Stored::Back { account, backs }, now));
        }
    }
    // On the card, and offline.
    assert_eq!(view(&mut next.client).shape.title, "Trail");
    assert!(status(&mut next.client).starts_with("Last updated"));
    let rows = view(&mut next.client).rows;
    assert!(
        rows.iter().any(|row| row.detail == "Bring screws"),
        "{rows:#?}"
    );
    let comment = rows.iter().find(|row| row.detail == "Which nails?");
    let comment = &comment.expect("a comment that waits").title;
    assert!(comment.ends_with(", not saved yet"), "{comment}");
    next.row("Not saved yet");
}

/// What someone reads before they sign out. Then they are where they were.
fn leaving(phone: &mut Phone) -> String {
    phone.act(&Action::OpenAccount(phone.account));
    let text = own::asks(phone, "Sign out");
    phone.act(&Action::Back);
    text
}

/// Writes there, and leaves it like that.
fn half_written(phone: &mut Phone, text: &Text) {
    phone.opens(Pane::Write(text.clone()));
    phone.writes_in(text, "Bring screws", false);
}

const LOST: &str = "Changes to boards that aren’t saved yet will be lost.";

#[test]
fn whoever_leaves_reads_about_a_text_on_a_card() {
    let mut phone = Phone::at_card();
    assert!(!leaving(&mut phone).contains("lost"));
    half_written(&mut phone, &Text::Card(id("c1"), Spot::Notes));
    assert!(leaving(&mut phone).starts_with(LOST));

    // Back to the channels, so that nobody has the card or its board open.
    for _ in 0..4 {
        phone.act(&Action::Back);
    }
    let desk = phone.client.sections.board.get(phone.account).unwrap();
    assert!(desk.boards().card(&id("c1")).is_none());
    assert!(leaving(&mut phone).starts_with(LOST));

    let mut phone = phone.again();
    assert!(leaving(&mut phone).starts_with(LOST));

    // With something in a conversation too, it names neither.
    phone.act(&Action::OpenChannel(phone.account, id("general")));
    phone.write("Half a thought");
    let text = leaving(&mut phone);
    assert!(text.starts_with("Whatever you haven’t sent"), "{text}");
}

#[test]
fn whoever_leaves_reads_about_a_comment_that_the_server_lacks() {
    let comments = |phone: &mut Phone| {
        let text = Text::Card(id("c1"), Spot::Comment);
        half_written(phone, &text);
        phone.does_board(Act::Save(text));
        // The field is empty again, and the store knows it.
        phone.pass(1_000);
    };
    let mut phone = Phone::at_card();
    comments(&mut phone);
    assert!(leaving(&mut phone).starts_with(LOST));
    let sent = phone.left("board.add_comment").remove(0);
    phone.done(&sent, json!("k2"));
    phone.pass(1_000);
    assert!(!leaving(&mut phone).contains("lost"));

    let mut phone = Phone::at_card();
    comments(&mut phone);
    let mut phone = phone.again();
    assert!(leaving(&mut phone).starts_with(LOST));
}

#[test]
fn whoever_leaves_reads_about_what_only_the_phone_knows_of_a_board() {
    // The name of a new one.
    let mut phone = Phone::at_board();
    phone.opens(Pane::New);
    phone.writes_in(&Text::NewBoard, "Huts", false);
    assert!(leaving(&mut phone).starts_with(LOST));

    // A file on its way to a card.
    let mut phone = Phone::at_card();
    let (account, name) = (phone.account, "ladder.jpg".to_owned());
    let file = phone.client.attach_to_card(account, &id("c1"), name);
    assert!(file.is_some());
    assert!(leaving(&mut phone).starts_with(LOST));

    // A filter is only for looking.
    let mut phone = Phone::at_board();
    phone.opens(Pane::Filter(id("b")));
    half_written(&mut phone, &Text::Filter(id("b")));
    assert!(!leaving(&mut phone).contains("lost"));
}

#[test]
fn a_search_waits_until_someone_stops_typing() {
    // A tap on the button, and the swipe of an iPhone, which goes back by itself.
    for swipes in [false, true] {
        let mut phone = Phone::at_board();
        phone.opens(Pane::Search);
        assert_eq!(view(&mut phone.client).shape.fields, [Kind::SearchCards]);
        for words in ["l", "la", "ladder"] {
            phone.call(|client, now| client.search(words, now));
        }
        assert!(sent(&phone.out).is_empty());
        phone.pass(300);
        let (ticket, body) = only(&phone.out, "/v2/query/board.search");
        assert_eq!(body["text"], "ladder");
        let hit = json!({"hits": [{"board": "b", "card": summary("c2", "todo")}], "next": null});
        phone.call(|client, now| client.handle(reply(ticket, 200, hit), now));
        assert!(phone.row("Card c2").detail.starts_with("Trail"));
        // Closed, and nothing of it is left for the next time.
        if swipes {
            let (account, screens) = phone.client.open().unwrap().stack.unwrap();
            let left = screens.len() - 1;
            phone.call(|client, now| client.settle(account, left, now));
        } else {
            phone.act(&Action::Back);
        }
        assert_eq!(view(&mut phone.client).shape.title, "Trail");
        phone.opens(Pane::Search);
        assert_eq!(phone.client.searched(), "", "after a swipe: {swipes}");
        assert!(titles(&mut phone.client).is_empty());
    }
}

#[test]
fn nothing_is_deleted_without_a_question() {
    let mut phone = Phone::at_card();
    phone.tap("Delete…");
    let shown = view(&mut phone.client).shape;
    assert_eq!(shown.title, "Delete “Card c1”?");
    assert!(phone.left("board.delete_card").is_empty());
    phone.act(&Action::Back);
    assert_eq!(view(&mut phone.client).shape.title, "Trail");
    // Somebody else writes a comment while the question is there.
    phone.tap("Delete…");
    let yes = view(&mut phone.client).shape.buttons[0].action.clone();
    let mut theirs = whole(1, "Card c1");
    theirs.summary.changes = 1;
    let change = json!({"id": "c1", "card": value(&theirs.summary)});
    phone.changes("board:b", 2, "card", change);
    phone.changes("card:c1", 2, "card", value(theirs));
    phone.act(&yes);
    assert!(phone.left("board.delete_card").is_empty());
    let said = status(&mut phone.client);
    assert!(
        said.contains("This has changed since you were asked"),
        "{said}"
    );

    phone.opens(Pane::Choices(id("c1")));
    phone.tap("Delete…");
    let yes = view(&mut phone.client).shape.buttons[0].action.clone();
    phone.act(&yes);
    let sent = phone.left("board.delete_card");
    assert_eq!(sent.len(), 1);
    let args = &sent[0]["args"];
    assert_eq!(
        (&args["revision"], &args["changes"]),
        (&json!(1), &json!(1))
    );
    // On the board, where the card goes once the server says so.
    assert!(view(&mut phone.client).shape.wall.is_some());
}

#[test]
fn a_card_and_a_board_are_missing_only_once_the_phone_has_looked() {
    let missing = "This isn’t on this phone. It needs a connection.";
    let mut phone = Phone::at_board();
    phone.cut();
    // From a notice, which knows no board.
    for pane in [Pane::Card(id("c2")), Pane::Card(id("c9"))] {
        let open = Action::Board(phone.account, Act::Open(pane));
        assert_eq!(phone.says(&open), ["Loading…", missing]);
    }
    let open = Action::Board(phone.account, Act::Open(Pane::Board(id("other"))));
    assert_eq!(phone.says(&open), ["Loading…", missing]);
}
