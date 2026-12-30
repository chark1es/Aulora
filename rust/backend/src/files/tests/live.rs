//! Reading and editing Google Docs, against a stand-in for the Docs API that counts places
//! as Google does and puts changes to an older revision together with later ones.
use super::{
    drive::{OneConnection, connected, google, picks},
    *,
};
use crate::attachments::tests::world_with;
use aulora_api::{
    documents::{Align, Block, ListItem, ListKind, Paragraph, TextFormat, Word, WordEdit},
    files::{
        AddGoogle, EditGoogle, EditedGoogle, GoogleChange, GoogleContent, GoogleFile, Place,
        ReadGoogle,
    },
};
use google::{Does, Google, docs::What};
use serde_json::json;

const MINUTE: i64 = 60 * 1000;

struct Rig {
    google: Google,
    world: World,
    doc: GoogleFile,
}

impl Rig {
    /// Mira's document with these paragraphs in its first tab, and a second tab.
    async fn new(paragraphs: &[&str]) -> Option<Self> {
        let google = Google::start().await;
        google.create_doc("plan", "Plan", &[("One", paragraphs), ("Two", &["other"])]);
        let world = world_with(&[("AULORA_DRIVE_ENDPOINT", google.origin.as_str())]).await?;
        use_grants(&world.server.state, std::sync::Arc::new(OneConnection));
        connected(&world).await;
        picks(&world, &["plan"]).await;
        let add = AddGoogle {
            connection: id("connection"),
            drive_file: "plan".into(),
        };
        let doc = world.act("mira", &add).await.unwrap();
        Some(Self { google, world, doc })
    }

    async fn read(&self, tab: Option<&str>) -> GoogleContent {
        let read = ReadGoogle {
            google: self.doc.id.clone(),
            tab: tab.map(str::to_owned),
            range: None,
            revision: None,
            part: 0,
        };
        self.world.act("mira", &read).await.unwrap()
    }

    async fn revision(&self) -> String {
        self.read(None).await.revision
    }

    fn edit(&self, save: &str, revision: &str, change: GoogleChange) -> EditGoogle {
        EditGoogle {
            google: self.doc.id.clone(),
            once: once(&self.world, save),
            revision: Some(revision.into()),
            change,
        }
    }

    fn steps(&self, save: &str, revision: &str, steps: Vec<WordEdit>) -> EditGoogle {
        let tab = Some("t.0".into());
        let edits = Edits::Word(steps);
        self.edit(save, revision, GoogleChange::Edit { tab, edits })
    }

    async fn send(&self, edit: &EditGoogle) -> Result<EditedGoogle, Failure> {
        self.world.act("mira", edit).await
    }

    fn text(&self) -> String {
        self.google.in_doc("plan", |doc| doc.text(0))
    }

    /// Somebody else in Google.
    fn theirs(&self, requests: serde_json::Value) {
        let body = json!({"requests": requests});
        let done = self.google.in_doc("plan", |doc| doc.change(&body));
        done.unwrap();
    }

    fn writes(&self) -> usize {
        self.google.seen(":batchUpdate").len()
    }
}

fn typed(paragraph: usize, seen: &str, start: usize, end: usize, new: &str) -> WordEdit {
    WordEdit::Type {
        paragraph,
        seen: seen.into(),
        start,
        end,
        new: new.into(),
    }
}

fn word(content: &GoogleContent) -> &Word {
    match &content.content {
        Content::Word(word) => word,
        other => panic!("{other:?}"),
    }
}

/// All paragraphs, those in tables included, and the size of each table.
fn walk(blocks: &[Block], paragraphs: &mut Vec<Paragraph>, tables: &mut Vec<(usize, usize)>) {
    for block in blocks {
        match block {
            Block::Paragraph(paragraph) => paragraphs.push(paragraph.clone()),
            Block::Table(table) => {
                tables.push((table.rows.len(), table.rows[0].cells.len()));
                for cell in table.rows.iter().flat_map(|row| &row.cells) {
                    walk(&cell.blocks, paragraphs, tables);
                }
            }
            Block::Other => {}
        }
    }
}

fn parts(content: &GoogleContent) -> (Vec<Paragraph>, Vec<(usize, usize)>) {
    let (mut paragraphs, mut tables) = (Vec::new(), Vec::new());
    walk(&word(content).blocks, &mut paragraphs, &mut tables);
    (paragraphs, tables)
}

/// In the document, as asked for and with nothing of anybody else.
pub(super) fn alone(answer: &EditedGoogle) -> String {
    match answer {
        EditedGoogle::Saved {
            revision: Some(revision),
            merged: false,
            checked: true,
            review,
        } if review.is_empty() => revision.clone(),
        other => panic!("{other:?}"),
    }
}

/// In the document, and the person has to look before anything else goes there. Gives the revision, and
/// whether it was compared.
pub(super) fn read_again(answer: &EditedGoogle) -> (String, bool) {
    match answer {
        EditedGoogle::Saved {
            revision: Some(revision),
            merged: true,
            checked,
            review,
        } if review.is_empty() => (revision.clone(), *checked),
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_google_doc_reads_like_a_word_file() {
    let Some(rig) = Rig::new(&["Grüße 🌊 an alle", "Zweite", ""]).await else {
        return;
    };
    let first = rig.read(None).await;
    assert!(first.can_edit);
    let tabs: Vec<_> = first.tabs.iter().map(|tab| tab.title.as_str()).collect();
    assert_eq!((tabs, first.tab.as_str()), (vec!["One", "Two"], "t.0"));
    let styles = &word(&first).styles;
    let heading = styles.iter().find(|style| style.id == "HEADING_2").unwrap();
    assert_eq!(
        (heading.name.as_str(), heading.heading),
        ("Heading 2", Some(2))
    );
    let bold = TextFormat {
        bold: Some(true),
        size: Some(25),
        color: Some("0a7bff".into()),
        font: Some("DM Sans".into()),
        ..TextFormat::default()
    };
    let list = |kind, level| Some(ListItem { kind, level });
    let format = |paragraph, seen: &str, list| WordEdit::FormatParagraph {
        paragraph,
        seen: seen.into(),
        style: Some("HEADING_2".into()),
        align: Some(Align::Center),
        list,
        no_list: false,
    };
    let steps = vec![
        // Behind a letter that takes two of Google's units.
        WordEdit::FormatText {
            paragraph: 0,
            seen: "Grüße 🌊 an alle".into(),
            start: 6,
            end: 10,
            format: bold.clone(),
            clear: false,
        },
        format(1, "Zweite", list(ListKind::Check, 2)),
        WordEdit::InsertTable {
            paragraph: 2,
            seen: String::new(),
            rows: 2,
            columns: 3,
        },
        // The cells follow the paragraph, row by row.
        typed(7, "", 0, 0, "Zelle\n🌊"),
    ];
    let answer = rig.send(&rig.steps("a", &first.revision, steps)).await;
    alone(&answer.unwrap());
    let now = rig.read(None).await;
    let (paragraphs, tables) = parts(&now);
    assert_eq!(tables, [(2, 3)]);
    let runs = &paragraphs[0].runs;
    assert_eq!((runs[1].start, runs[1].end), (6, 10));
    assert_eq!(runs[1].format, bold);
    assert_eq!(paragraphs[1].style.as_deref(), Some("HEADING_2"));
    assert_eq!(paragraphs[1].align, Some(Align::Center));
    assert_eq!(paragraphs[1].list, list(ListKind::Check, 2));
    assert_eq!(paragraphs[1].text, "Zweite");
    assert_eq!(
        (paragraphs[7].index, paragraphs[7].text.as_str()),
        (7, "Zelle\n🌊")
    );

    // What can't be typed over says why, and the text around it can.
    rig.google.in_doc("plan", |doc| {
        doc.put_object(0, 1, "inlineObjectElement");
        doc.alter(|tab| {
            let letters = tab.units.iter_mut();
            let letters = letters.filter(|unit| matches!(unit.what, What::Letter(..)));
            letters.take(2).for_each(|unit| unit.suggested = true);
        });
    });
    let now = rig.read(None).await;
    let seen = parts(&now).0[0].clone();
    assert_eq!(seen.text, "\u{fffc}Grüße 🌊 an alle");
    let locked: Vec<_> = seen.locked.iter().map(|it| (it.start, it.end)).collect();
    assert_eq!(locked, [(0, 1), (1, 3)]);
    for (start, end) in [(0, 1), (2, 5)] {
        let over = vec![typed(0, &seen.text, start, end, "x")];
        let refused = rig.send(&rig.steps("b", &now.revision, over)).await;
        assert_eq!(refused.unwrap_err().code, Code::Invalid);
    }
    let beside = vec![typed(0, &seen.text, 3, 4, "u")];
    alone(
        &rig.send(&rig.steps("c", &now.revision, beside))
            .await
            .unwrap(),
    );

    // Whoever may only read in Google reads here too.
    rig.google.in_doc("plan", |doc| doc.read_only = true);
    let now = rig.read(Some("t.1")).await;
    assert!(!now.can_edit);
    assert_eq!(parts(&now).0[0].text, "other");
    let refused = vec![typed(0, "other", 0, 0, "x")];
    let refused = rig.send(&rig.steps("d", &now.revision, refused)).await;
    assert_eq!(refused.unwrap_err().code, Code::Denied);
    for other in ["theo", "owner"] {
        let read = ReadGoogle {
            google: rig.doc.id.clone(),
            tab: None,
            range: None,
            revision: None,
            part: 0,
        };
        let refused = rig.world.act(other, &read).await.unwrap_err();
        assert_eq!(refused.code, Code::NotFound);
    }
    rig.world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_in_a_google_doc_is_made_changed_and_taken_away() {
    let Some(rig) = Rig::new(&["🌊 one two three"]).await else {
        return;
    };
    let text = "🌊 one two three";
    let link = |start, end, target: &str| {
        vec![WordEdit::Link {
            paragraph: 0,
            seen: text.into(),
            start,
            end,
            target: target.into(),
        }]
    };
    let leads = |content: &GoogleContent| -> Vec<(usize, usize, String)> {
        let links = parts(content).0[0].links.clone().into_iter();
        links.map(|it| (it.start, it.end, it.target)).collect()
    };
    let address = "https://example.org/a";
    let mut now = rig.read(None).await;
    let other = "mailto:mira@example.org";
    for (id, steps, wanted) in [
        ("a", link(6, 9, address), vec![(6, 9, address.to_owned())]),
        // A letter of it is enough to change all of it.
        ("b", link(7, 8, other), vec![(6, 9, other.to_owned())]),
        ("c", link(0, 15, ""), vec![]),
    ] {
        let answer = rig.send(&rig.steps(id, &now.revision, steps)).await;
        alone(&answer.unwrap());
        now = rig.read(None).await;
        assert_eq!(leads(&now), wanted, "{id}");
    }
    // It looks as before.
    let runs = &parts(&now).0[0].runs;
    assert_eq!(runs.len(), 1, "{runs:?}");
    for (at, wrong) in [link(0, 3, "javascript:alert(1)"), link(0, 3, "")]
        .into_iter()
        .enumerate()
    {
        let edit = rig.steps(&format!("w{at}"), &now.revision, wrong);
        assert_eq!(rig.send(&edit).await.unwrap_err().code, Code::Invalid);
    }
    rig.world.server.close().await;
}

/// A step that fits, on a document with this content.
fn any_step(dice: &mut impl FnMut(usize) -> usize, content: &GoogleContent) -> WordEdit {
    let (paragraphs, tables) = parts(content);
    let at = dice(paragraphs.len());
    let chosen = &paragraphs[at];
    let (paragraph, seen) = (chosen.index, chosen.text.clone());
    let count = seen.chars().count();
    let (a, b) = (dice(count + 1), dice(count + 1));
    let (start, end) = (a.min(b), a.max(b));
    let words = ["", "x", "über", "🌊🌊", "a\tb\nc", "漢字"];
    let table = (!tables.is_empty()).then(|| dice(tables.len()));
    match (dice(14), table) {
        (0 | 1, _) => WordEdit::SplitParagraph {
            paragraph,
            seen,
            at: start,
        },
        (2, _) => WordEdit::JoinParagraphs { paragraph, seen },
        (3, _) => WordEdit::RemoveParagraph { paragraph, seen },
        (4, _) if tables.len() < 4 => WordEdit::InsertTable {
            paragraph,
            seen,
            rows: 1 + dice(3),
            columns: 1 + dice(3),
        },
        (5, Some(table)) => WordEdit::InsertRow {
            table,
            seen: tables[table].0,
            row: dice(tables[table].0 + 1),
        },
        (6, Some(table)) => WordEdit::RemoveRow {
            table,
            seen: tables[table].0,
            row: dice(tables[table].0),
        },
        (7, Some(table)) => WordEdit::InsertColumn {
            table,
            seen: tables[table].1,
            column: dice(tables[table].1 + 1),
        },
        (8, Some(table)) => WordEdit::RemoveColumn {
            table,
            seen: tables[table].1,
            column: dice(tables[table].1),
        },
        (9, _) => WordEdit::FormatText {
            paragraph,
            seen,
            start,
            end,
            format: TextFormat {
                italic: Some(dice(2) == 0),
                ..TextFormat::default()
            },
            clear: dice(2) == 0,
        },
        (10 | 11, _) => WordEdit::FormatParagraph {
            paragraph,
            seen,
            style: (dice(2) == 0).then(|| "TITLE".into()),
            align: None,
            list: (dice(3) > 0).then(|| ListItem {
                kind: [ListKind::Bullet, ListKind::Number, ListKind::Check][dice(3)],
                level: dice(4) as u8,
            }),
            no_list: dice(3) == 0,
        },
        _ => WordEdit::Type {
            paragraph,
            seen,
            start,
            end,
            new: words[dice(words.len())].into(),
        },
    }
}

/// The planner keeps its own books of Google's places. Here they are compared with a
/// document that is kept in another way, step after step.
#[tokio::test(flavor = "multi_thread")]
async fn every_step_lands_where_it_was_meant() {
    let Some(rig) = Rig::new(&["Eins 🌊", "", "Drei"]).await else {
        return;
    };
    let mut number = 0x5eed_u64;
    let mut dice = move |most: usize| {
        number ^= number << 13;
        number ^= number >> 7;
        number ^= number << 17;
        (number % most as u64) as usize
    };
    let (mut made, mut refused) = (0, 0);
    for round in 0..250 {
        // So that nobody asks too often.
        rig.world.server.advance(5_000);
        let content = rig.read(None).await;
        assert!(content.can_edit, "{round}: {}", rig.text());
        let step = any_step(&mut dice, &content);
        let before = rig.text();
        let edit = rig.steps(&format!("r{round}"), &content.revision, vec![step.clone()]);
        match rig.send(&edit).await {
            Ok(answer) => {
                alone(&answer);
                made += 1;
            }
            // Only what the planner itself refuses, such as the last row of a table.
            Err(why) => {
                assert_eq!(why.code, Code::Invalid, "{round}: {step:?}: {why:?}");
                assert_eq!(rig.text(), before);
                refused += 1;
            }
        }
        let odd = rig.google.state().refusals.clone();
        assert!(odd.is_empty(), "{round}: {step:?}: {odd:?}");
    }
    assert!(made > 150 && refused > 5, "{made} made, {refused} refused");
    // Each edit takes away the marker of the one before.
    assert_eq!(rig.google.in_doc("plan", |doc| doc.marks()), 1);
    rig.world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn others_who_write_at_the_same_time_lose_nothing() {
    let Some(rig) = Rig::new(&["one", "two", "three"]).await else {
        return;
    };
    let at = |index: u32| json!({"index": index, "tabId": "t.0"});
    let seen = rig.revision().await;
    rig.theirs(json!([{"insertText": {"location": at(1), "text": "new\n"}}]));
    // Elsewhere: Google puts both together, and there is nothing to look at.
    let edit = rig.steps("a", &seen, vec![typed(2, "three", 0, 5, "drei")]);
    let EditedGoogle::Saved {
        merged,
        checked,
        review,
        ..
    } = rig.send(&edit).await.unwrap()
    else {
        panic!("not saved");
    };
    assert!(merged && checked && review.is_empty(), "{review:?}");
    assert_eq!(rig.text(), "new\none\ntwo\ndrei\n");

    // In the same place: both are there, and the person is told what it reads now.
    let seen = rig.revision().await;
    rig.theirs(json!([{"insertText": {"location": at(12), "text": "!"}}]));
    let edit = rig.steps("b", &seen, vec![typed(2, "two", 0, 0, "zwei, ")]);
    let answer = rig.send(&edit).await.unwrap();
    let EditedGoogle::Saved { review, .. } = &answer else {
        panic!("{answer:?}");
    };
    assert_eq!(rig.text(), "new\none\nzwei, two!\ndrei\n");
    assert_eq!(review.len(), 1);
    assert_eq!(review[0].yours, "zwei, two");
    assert_eq!(
        (&review[0].at, review[0].now.as_deref()),
        (&Some(Place::Paragraph { index: 2 }), Some("zwei, two!"))
    );
    // A repeat hears the same, and what was typed isn't readable in the database.
    assert_eq!(rig.send(&edit).await.unwrap(), answer);
    let plain = "SELECT count(*) FROM google_edits WHERE answer LIKE '%zwei%'";
    assert_eq!(rig.world.count(plain).await, 0);

    // Too far behind for Google: its places are found again, or nothing happens.
    let seen = rig.revision().await;
    rig.google.in_doc("plan", |doc| doc.reach = 0);
    rig.theirs(json!([{"insertText": {"location": at(1), "text": "top\n"}}]));
    let steps = vec![
        typed(3, "drei", 4, 4, "?"),
        WordEdit::SplitParagraph {
            paragraph: 3,
            seen: "drei?".into(),
            at: 2,
        },
        typed(4, "ei?", 0, 2, "🌊"),
    ];
    let answer = rig.send(&rig.steps("c", &seen, steps)).await.unwrap();
    let EditedGoogle::Saved { merged, review, .. } = &answer else {
        panic!("{answer:?}");
    };
    // There is more in it than the person saw, so the client has to read it again.
    assert!(*merged && review.is_empty(), "{review:?}");
    assert_eq!(rig.text(), "top\nnew\none\nzwei, two!\ndr\n🌊?\n");
    let seen = rig.revision().await;
    rig.theirs(json!([{"insertText": {"location": at(1), "text": "x"}}]));
    let before = rig.text();
    let edit = rig.steps("d", &seen, vec![typed(0, "top", 0, 3, "oben")]);
    let answer = rig.send(&edit).await.unwrap();
    assert!(matches!(answer, EditedGoogle::Moved { .. }), "{answer:?}");
    assert_eq!(rig.text(), before);
    // The same save can be used for the next try, since nothing of it was done.
    let seen = rig.revision().await;
    let edit = rig.steps("d", &seen, vec![typed(0, "xtop", 0, 4, "oben")]);
    alone(&rig.send(&edit).await.unwrap());

    // Half an hour later the server has forgotten what they saw.
    let seen = rig.revision().await;
    rig.world.server.advance(31 * MINUTE);
    let late = rig.steps("e", &seen, vec![typed(0, "oben", 0, 0, "ganz ")]);
    alone(&rig.send(&late).await.unwrap());
    rig.theirs(json!([{"insertText": {"location": at(1), "text": "y"}}]));
    rig.world.server.advance(31 * MINUTE);
    let late = rig.steps("f", &seen, vec![typed(1, "new", 0, 0, "x")]);
    let answer = rig.send(&late).await.unwrap();
    assert!(matches!(answer, EditedGoogle::Moved { .. }), "{answer:?}");
    rig.world.server.close().await;
}

/// Google puts new letters together with a look that somebody has just given to others. What waits
/// behind this save goes on from its answer and can replace those, so the person hears of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_look_that_somebody_has_just_given_is_heard_of() {
    let Some(rig) = Rig::new(&["one", "two"]).await else {
        return;
    };
    // The first letters of the first paragraph, and those of the second.
    for (save, start) in [("a", 1), ("b", 7)] {
        let seen = rig.revision().await;
        let range = json!({"startIndex": start, "endIndex": start + 2, "tabId": "t.0"});
        let first = rig.text().lines().next().unwrap().to_owned();
        let count = first.chars().count();
        let edit = rig.steps(save, &seen, vec![typed(0, &first, count, count, "!")]);
        rig.theirs(json!([{"updateTextStyle":
            {"range": range, "textStyle": {"italic": true}, "fields": "italic"}}]));
        let answer = rig.send(&edit).await.unwrap();
        let EditedGoogle::Saved {
            merged: true,
            review,
            ..
        } = &answer
        else {
            panic!("{answer:?}");
        };
        assert!(review.is_empty(), "{review:?}");
    }
    // Nobody else is there.
    let seen = rig.revision().await;
    let edit = rig.steps("c", &seen, vec![typed(0, "one!!", 5, 5, "?")]);
    alone(&rig.send(&edit).await.unwrap());
    rig.world.server.close().await;
}

/// Google would put a deletion together with what others have just written there, and delete
/// that too. So nothing is removed but from the very revision that the person saw, or from one
/// where it is still the same.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_that_somebody_has_just_written_is_removed_unseen() {
    let Some(rig) = Rig::new(&["one", "two", "three", ""]).await else {
        return;
    };
    let at = |tab: &str, index: u32| json!({"index": index, "tabId": tab});
    let moved = |answer: Result<EditedGoogle, Failure>| {
        let answer = answer.unwrap();
        assert!(matches!(answer, EditedGoogle::Moved { .. }), "{answer:?}");
    };
    let saved = |answer: Result<EditedGoogle, Failure>| {
        let answer = answer.unwrap();
        assert!(matches!(answer, EditedGoogle::Saved { .. }), "{answer:?}");
    };
    let remove = |paragraph: usize, seen: &str| {
        let seen = seen.into();
        vec![WordEdit::RemoveParagraph { paragraph, seen }]
    };
    // Something written into the paragraph, and only a look that somebody gave it.
    let seen = rig.revision().await;
    rig.theirs(json!([{"insertText": {"location": at("t.0", 6), "text": "!"}}]));
    moved(rig.send(&rig.steps("a", &seen, remove(1, "two"))).await);
    let seen = rig.revision().await;
    let range = json!({"startIndex": 5, "endIndex": 8, "tabId": "t.0"});
    rig.theirs(json!([{"updateTextStyle":
        {"range": range, "textStyle": {"bold": true}, "fields": "bold"}}]));
    moved(rig.send(&rig.steps("b", &seen, remove(1, "t!wo"))).await);
    assert_eq!(rig.text(), "one\nt!wo\nthree\n\n");
    // Elsewhere: it goes, and what the other person wrote stays.
    let seen = rig.revision().await;
    rig.theirs(json!([{"insertText": {"location": at("t.0", 1), "text": "x"}}]));
    saved(rig.send(&rig.steps("c", &seen, remove(1, "t!wo"))).await);
    assert_eq!(rig.text(), "xone\nthree\n\n");

    // A row whose cell somebody makes bold meanwhile, which no text of the table shows.
    let seen = rig.revision().await;
    let table = WordEdit::InsertTable {
        paragraph: 1,
        seen: "three".into(),
        rows: 2,
        columns: 1,
    };
    let steps = vec![table, typed(3, "", 0, 0, "cell")];
    alone(&rig.send(&rig.steps("d", &seen, steps)).await.unwrap());
    let seen = rig.revision().await;
    let place = rig.google.in_doc("plan", |doc| {
        let letter = |unit: &google::docs::Unit| matches!(unit.what, What::Letter(99, _));
        doc.tabs[0].units.iter().position(letter).unwrap()
    });
    let range = json!({"startIndex": place, "endIndex": place + 4, "tabId": "t.0"});
    rig.theirs(json!([{"updateTextStyle":
        {"range": range, "textStyle": {"bold": true}, "fields": "bold"}}]));
    let row = |row: usize| {
        vec![WordEdit::RemoveRow {
            table: 0,
            seen: 2,
            row,
        }]
    };
    let before = rig.text();
    moved(rig.send(&rig.steps("e", &seen, row(1))).await);
    assert_eq!(rig.text(), before);
    // The other row is as it was.
    saved(rig.send(&rig.steps("f", &seen, row(0))).await);
    assert!(rig.text().contains("cell"), "{}", rig.text());

    // A tab with something new in it.
    let gone = || GoogleChange::RemoveTab {
        tab: "t.1".into(),
        seen: "Two".into(),
    };
    let seen = rig.revision().await;
    rig.theirs(json!([{"insertText": {"location": at("t.1", 1), "text": "new "}}]));
    moved(rig.send(&rig.edit("g", &seen, gone())).await);
    let seen = rig.revision().await;
    rig.theirs(json!([{"insertText": {"location": at("t.0", 1), "text": "y"}}]));
    saved(rig.send(&rig.edit("h", &seen, gone())).await);
    assert_eq!(rig.google.in_doc("plan", |doc| doc.tabs.len()), 1);
    rig.world.server.close().await;
}

/// Somebody has just given the same words another address or look, and the text says nothing of
/// it. Or the document is too new for Google to find a place, and there are two that look alike.
#[tokio::test(flavor = "multi_thread")]
async fn a_stale_edit_of_a_google_doc_needs_the_same_place_and_the_same_look() {
    let Some(rig) = Rig::new(&["one", "", "two", "end"]).await else {
        return;
    };
    let at = |index: u32| json!({"index": index, "tabId": "t.0"});
    let moved = |answer: Result<EditedGoogle, Failure>| {
        let answer = answer.unwrap();
        assert!(matches!(answer, EditedGoogle::Moved { .. }), "{answer:?}");
    };
    let link = |target: &str| {
        vec![WordEdit::Link {
            paragraph: 0,
            seen: "one".into(),
            start: 0,
            end: 3,
            target: target.into(),
        }]
    };
    let seen = rig.revision().await;
    let theirs = rig.steps("a", &seen, link("https://example.org/new"));
    alone(&rig.send(&theirs).await.unwrap());
    moved(
        rig.send(&rig.steps("b", &seen, link("https://example.org/old")))
            .await,
    );
    let now = rig.read(None).await;
    let links = &parts(&now).0[0].links;
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].target, "https://example.org/new");
    let bold = |paragraph: usize, seen: &str, on: bool| {
        vec![WordEdit::FormatText {
            paragraph,
            seen: seen.into(),
            start: 0,
            end: 3,
            format: TextFormat {
                bold: Some(on),
                ..TextFormat::default()
            },
            clear: false,
        }]
    };
    let seen = rig.revision().await;
    let range = json!({"startIndex": 1, "endIndex": 4, "tabId": "t.0"});
    rig.theirs(json!([{"updateTextStyle":
        {"range": range, "textStyle": {"bold": true}, "fields": "bold"}}]));
    moved(
        rig.send(&rig.steps("c", &seen, bold(0, "one", false)))
            .await,
    );
    // The look of other words is as it was, wherever they are now.
    let answer = rig.send(&rig.steps("d", &seen, bold(2, "two", true))).await;
    let answer = answer.unwrap();
    assert!(matches!(answer, EditedGoogle::Saved { .. }), "{answer:?}");

    let seen = rig.revision().await;
    rig.theirs(json!([{"insertText": {"location": at(1), "text": "x"}}]));
    let edit = rig.steps("e", &seen, vec![typed(1, "", 0, 0, "first")]);
    let answer = rig.send(&edit).await.unwrap();
    assert!(matches!(answer, EditedGoogle::Saved { .. }), "{answer:?}");
    assert!(
        rig.text().starts_with("xone\nfirst\ntwo\n"),
        "{}",
        rig.text()
    );
    let seen = rig.revision().await;
    let steps = vec![WordEdit::SplitParagraph {
        paragraph: 1,
        seen: "first".into(),
        at: 5,
    }];
    alone(&rig.send(&rig.steps("f", &seen, steps)).await.unwrap());
    let seen = rig.revision().await;
    let before = "xone\nfirst\n\ntwo\n";
    assert!(rig.text().starts_with(before), "{}", rig.text());
    // Google would still know where that empty line is. Without it: which of them was it?
    rig.google.in_doc("plan", |doc| doc.reach = 0);
    rig.theirs(json!([{"insertText": {"location": at(12), "text": "\n"}}]));
    let edit = rig.steps("g", &seen, vec![typed(2, "", 0, 0, "mine")]);
    moved(rig.send(&edit).await);
    assert!(!rig.text().contains("mine"));
    rig.world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_is_made_once_also_when_google_s_answer_is_lost() {
    let Some(rig) = Rig::new(&["one"]).await else {
        return;
    };
    // It arrived, and nobody said so.
    let seen = rig.revision().await;
    let edit = rig.steps("a", &seen, vec![typed(0, "one", 3, 3, "!")]);
    rig.google.fault("POST", ":batchUpdate", Does::Lose);
    let answer = rig.send(&edit).await.unwrap();
    // Somebody could have written after it, so nothing goes on from there.
    let (revision, checked) = read_again(&answer);
    assert!(checked && revision.ends_with('+'), "{answer:?}");
    assert_eq!(rig.send(&edit).await.unwrap(), answer);
    assert_eq!((rig.text().as_str(), rig.writes()), ("one!\n", 1));
    // Another change under the same name is a mistake.
    let mut other = edit.clone();
    other.change = GoogleChange::RenameTab {
        tab: "t.0".into(),
        seen: "One".into(),
        title: "Uno".into(),
    };
    let refused = rig.send(&other).await.unwrap_err();
    assert_eq!(refused.code, Code::Conflict);

    // It didn't arrive. That is certain only after a while, and then it is sent again.
    let seen = rig.revision().await;
    let edit = rig.steps("b", &seen, vec![typed(0, "one!", 4, 4, "!")]);
    rig.google
        .fault("POST", ":batchUpdate", Does::Fail(503, "backendError"));
    for _ in 0..2 {
        let waiting = rig.send(&edit).await.unwrap_err();
        assert_eq!(waiting.code, Code::Unavailable);
        rig.world.server.advance(MINUTE / 2);
    }
    assert_eq!((rig.text().as_str(), rig.writes()), ("one!\n", 2));
    rig.world.server.advance(2 * MINUTE);
    // By two of the client's requests and on two servers at once.
    let (pool, settings) = (
        rig.world.server.state.pool().clone(),
        rig.world.server.state.settings().clone(),
    );
    let (_, second) = crate::start(pool, settings, crate::modules())
        .await
        .unwrap();
    use_grants(&second, std::sync::Arc::new(OneConnection));
    let (caller, _) = rig.world.server.sign_in("mira").await;
    let there = super::super::act::Act::act(edit.clone(), &second, &caller);
    let (one, two, three) = tokio::join!(rig.send(&edit), rig.send(&edit), there);
    let done = [one.is_ok(), two.is_ok(), three.is_ok()];
    assert!(done.contains(&true), "{one:?} {two:?}");
    assert_eq!((rig.text().as_str(), rig.writes()), ("one!!\n", 3));

    // It didn't arrive, and somebody else has written: nobody can say, so nothing is sent.
    let seen = rig.revision().await;
    let edit = rig.steps("c", &seen, vec![typed(0, "one!!", 0, 0, "?")]);
    rig.google
        .fault("POST", ":batchUpdate", Does::Fail(500, "internalError"));
    assert!(rig.send(&edit).await.is_err());
    let place = json!({"index": 1, "tabId": "t.0"});
    rig.theirs(json!([{"insertText": {"location": place, "text": "x"}}]));
    rig.world.server.advance(3 * MINUTE);
    let answer = rig.send(&edit).await.unwrap();
    assert!(matches!(answer, EditedGoogle::Unsure { .. }), "{answer:?}");
    assert_eq!(rig.send(&edit).await.unwrap(), answer);
    assert_eq!((rig.text().as_str(), rig.writes()), ("xone!!\n", 4));

    // Refused for certain: nothing was done, and the next try is a new one.
    let seen = rig.revision().await;
    let edit = rig.steps("d", &seen, vec![typed(0, "xone!!", 0, 1, "")]);
    rig.google.fault(
        "POST",
        ":batchUpdate",
        Does::Limit(429, "rateLimitExceeded", 1),
    );
    assert_eq!(rig.send(&edit).await.unwrap_err().code, Code::Unavailable);
    alone(&rig.send(&edit).await.unwrap());
    assert_eq!(rig.text(), "one!!\n");

    // A month later nobody needs to know any more, and nothing old is sent again.
    rig.world.server.advance(31 * DAY);
    rig.world.job("files.keep").await;
    let left = "SELECT count(*) FROM google_edits";
    assert_eq!(rig.world.count(left).await, 0);
    let expired = rig.send(&edit).await.unwrap_err();
    assert_eq!(expired.code, Code::Expired);
    rig.world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_takes_away_no_name_that_somebody_needs() {
    let Some(rig) = Rig::new(&["one"]).await else {
        return;
    };
    // Another program's, another person's, and two that only look like this server's.
    let other = format!("aulora-{}-{}", "0".repeat(32), "a".repeat(24));
    let short = format!("aulora-{}-total", rig.doc.id);
    let alike = format!("aulora-{}-{}", rig.doc.id, "b".repeat(24));
    let theirs = [
        "aulora-total",
        other.as_str(),
        short.as_str(),
        alike.as_str(),
    ];
    for name in theirs {
        let range = json!({"startIndex": 1, "endIndex": 2, "tabId": "t.0"});
        rig.theirs(json!([{"createNamedRange": {"name": name, "range": range}}]));
    }
    let names = || rig.google.in_doc("plan", |doc| doc.names());

    // This one arrives, and Google says neither that nor what the document holds then.
    let seen = rig.revision().await;
    let lost = rig.steps("a", &seen, vec![typed(0, "one", 3, 3, "!")]);
    rig.google.fault("POST", ":batchUpdate", Does::Lose);
    let silent = Does::Fail(500, "internalError");
    rig.google.fault("GET", "/v1/documents/", silent);
    assert!(rig.send(&lost).await.is_err());
    assert_eq!(rig.text(), "one!\n");
    // Two more edits, and it can still be told that the first one is in.
    for (save, seen_text) in [("b", "one!"), ("c", "one!!")] {
        let seen = rig.revision().await;
        let end = seen_text.len();
        let more = rig.steps(save, &seen, vec![typed(0, seen_text, end, end, "!")]);
        let answer = rig.send(&more).await.unwrap();
        assert!(matches!(answer, EditedGoogle::Saved { .. }), "{answer:?}");
    }
    assert_eq!(
        names().len(),
        6,
        "theirs, the lost one's and the last one's"
    );
    let answer = rig.send(&lost).await.unwrap();
    assert!(matches!(answer, EditedGoogle::Saved { .. }), "{answer:?}");
    assert_eq!(rig.text(), "one!!!\n");

    // Nobody needs it any more now.
    let seen = rig.revision().await;
    let last = rig.steps("d", &seen, vec![typed(0, "one!!!", 0, 0, "x")]);
    rig.send(&last).await.unwrap();
    let left = names();
    assert_eq!(left.len(), 5, "{left:?}");
    for name in theirs {
        assert!(left.iter().any(|one| one == name), "{name}: {left:?}");
    }
    rig.world.server.close().await;
}

/// Two projects have the same words. The first save arrives and nobody hears of it. Then somebody puts
/// another project in front, whose status stands where the other one stood.
#[tokio::test(flavor = "multi_thread")]
async fn what_waits_behind_a_save_that_nobody_could_compare_goes_nowhere() {
    let Some(rig) = Rig::new(&["Plan", "A", "Pending"]).await else {
        return;
    };
    let seen = rig.revision().await;
    let first = rig.steps("a", &seen, vec![typed(0, "Plan", 4, 4, "s")]);
    rig.google.fault("POST", ":batchUpdate", Does::Lose);
    let silent = Does::Fail(500, "internalError");
    rig.google.fault("GET", "/v1/documents/", silent);
    assert!(rig.send(&first).await.is_err());
    // Behind "Plans" and its line end.
    let place = json!({"index": 7, "tabId": "t.0"});
    rig.theirs(json!([{"insertText": {"location": place, "text": "B\nPending\n"}}]));
    let (revision, _) = read_again(&rig.send(&first).await.unwrap());
    let before = rig.text();
    assert_eq!(before, "Plans\nB\nPending\nA\nPending\n");
    // It fits, by its number and by its words.
    let approved = rig.steps("b", &revision, vec![typed(2, "Pending", 0, 7, "Approved")]);
    let answer = rig.send(&approved).await.unwrap();
    assert!(matches!(answer, EditedGoogle::Moved { .. }), "{answer:?}");
    assert_eq!(rig.text(), before);
    rig.world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tabs_are_added_renamed_and_removed() {
    let Some(rig) = Rig::new(&["one"]).await else {
        return;
    };
    let titles = async || {
        let content = rig.read(None).await;
        let titles = content.tabs.iter().map(|tab| tab.title.clone());
        (content.revision, titles.collect::<Vec<_>>())
    };
    let saved = |answer: Result<EditedGoogle, Failure>| {
        let answer = answer.unwrap();
        assert!(matches!(answer, EditedGoogle::Saved { .. }), "{answer:?}");
    };
    let (seen, _) = titles().await;
    let add = GoogleChange::AddTab {
        title: " Drei ".into(),
        after: Some("t.0".into()),
    };
    // Twice, with the first answer lost: one tab.
    let edit = rig.edit("a", &seen, add);
    rig.google.fault("POST", ":batchUpdate", Does::Lose);
    saved(rig.send(&edit).await);
    saved(rig.send(&edit).await);
    let (seen, now) = titles().await;
    assert_eq!(now, ["One", "Drei", "Two"]);
    let rename = |seen: &str, title: &str| GoogleChange::RenameTab {
        tab: "t.1".into(),
        seen: seen.into(),
        title: title.into(),
    };
    saved(rig.send(&rig.edit("b", &seen, rename("Two", "Zwei"))).await);
    let (seen, now) = titles().await;
    assert_eq!(now, ["One", "Drei", "Zwei"]);
    let wrong = rig.send(&rig.edit("c", &seen, rename("Two", "2"))).await;
    assert!(matches!(wrong.unwrap(), EditedGoogle::Moved { .. }));
    let wrong = rig.send(&rig.edit("d", &seen, rename("Zwei", " \n"))).await;
    assert_eq!(wrong.unwrap_err().code, Code::Invalid);
    for (save, tab, title) in [("e", "t.0", "One"), ("f", "t.1", "Zwei")] {
        let (seen, _) = titles().await;
        let remove = GoogleChange::RemoveTab {
            tab: tab.into(),
            seen: title.into(),
        };
        saved(rig.send(&rig.edit(save, &seen, remove)).await);
    }
    let (seen, now) = titles().await;
    assert_eq!(now, ["Drei"]);
    let content = rig.read(None).await;
    let last = GoogleChange::RemoveTab {
        tab: content.tab,
        seen: "Drei".into(),
    };
    let refused = rig.send(&rig.edit("g", &seen, last)).await;
    assert_eq!(refused.unwrap_err().code, Code::Invalid);
    let odd = rig.google.state().refusals.clone();
    assert!(odd.is_empty(), "{odd:?}");
    rig.world.server.close().await;
}
