//! Reading and editing Google Sheets, against a stand-in for the Sheets API. As at Google,
//! whoever writes last wins there and nobody is told.
use super::{
    drive::{OneConnection, connected, google, picks},
    live::alone,
    *,
};
use crate::attachments::tests::world_with;
use aulora_api::{
    documents::{Cell, CellContent, CellFormat, CellResult, Horizontal, SheetEdit, Workbook},
    files::{
        AddGoogle, EditGoogle, EditedGoogle, GoogleChange, GoogleContent, GoogleFile, Place,
        ReadGoogle,
    },
};
use google::{Does, Google, sheets::Sheet};
use serde_json::{Value, json};

const MINUTE: i64 = 60 * 1000;

struct Rig {
    google: Google,
    world: World,
    book: GoogleFile,
}

impl Rig {
    async fn new(sheets: Vec<Sheet>) -> Option<Self> {
        let google = Google::start().await;
        google.create_book("budget", "Budget", sheets);
        let world = world_with(&[("AULORA_DRIVE_ENDPOINT", google.origin.as_str())]).await?;
        use_grants(&world.server.state, std::sync::Arc::new(OneConnection));
        connected(&world).await;
        picks(&world, &["budget"]).await;
        let add = AddGoogle {
            connection: id("connection"),
            drive_file: "budget".into(),
        };
        let book = world.act("mira", &add).await.unwrap();
        Some(Self {
            google,
            world,
            book,
        })
    }

    /// One sheet with `a`, `b` and `c` below each other.
    async fn letters() -> Option<Self> {
        let mut sheet = Sheet::new(0, "Plan", 50, 10);
        for (row, letter) in ["a", "b", "c"].into_iter().enumerate() {
            sheet.set(row, 0, json!({"stringValue": letter}));
        }
        Self::new(vec![sheet]).await
    }

    fn asked(&self, tab: Option<&str>, range: Option<&str>) -> ReadGoogle {
        ReadGoogle {
            google: self.book.id.clone(),
            tab: tab.map(str::to_owned),
            range: range.map(str::to_owned),
            revision: None,
            part: 0,
        }
    }

    async fn read(&self) -> GoogleContent {
        let read = self.asked(None, None);
        self.world.act("mira", &read).await.unwrap()
    }

    fn edit(&self, save: &str, revision: &str, steps: Vec<SheetEdit>) -> EditGoogle {
        EditGoogle {
            google: self.book.id.clone(),
            once: once(&self.world, save),
            revision: Some(revision.into()),
            change: GoogleChange::Edit {
                tab: None,
                edits: Edits::Workbook(steps),
            },
        }
    }

    async fn send(&self, edit: &EditGoogle) -> Result<EditedGoogle, Failure> {
        self.world.act("mira", edit).await
    }

    /// What the first sheet holds there, as Google has it.
    fn value(&self, row: usize, column: usize) -> Value {
        let state = self.google.state();
        let cell = state.books["budget"].sheets[0].cells.get(&(row, column));
        cell.map_or(Value::Null, |cell| cell.value.clone())
    }

    fn rows(&self) -> usize {
        self.google.state().books["budget"].sheets[0].rows
    }

    /// Somebody else in Google.
    fn theirs(&self, request: Value) {
        let body = json!({"requests": [request]});
        let done = self.google.in_book("budget", |book| book.change(&body));
        done.unwrap();
    }

    fn writes(&self) -> usize {
        self.google.seen(":batchUpdate").len()
    }

    async fn close(self) {
        let odd = self.google.state().violations.clone();
        assert!(odd.is_empty(), "{odd:?}");
        self.world.server.close().await;
    }
}

fn text(text: &str) -> CellContent {
    CellContent::Text(text.into())
}

fn set(sheet: &str, cell: &str, seen: CellContent, content: CellContent) -> SheetEdit {
    SheetEdit::Set {
        sheet: sheet.into(),
        cell: cell.into(),
        seen,
        content,
        number: None,
    }
}

fn insert_rows(rows: &str) -> SheetEdit {
    SheetEdit::InsertRows {
        sheet: "Plan".into(),
        rows: rows.into(),
    }
}

/// Google's request that puts a text into a cell of the first sheet.
fn put(row: usize, column: usize, text: &str) -> Value {
    json!({"updateCells": {
        "start": {"sheetId": 0, "rowIndex": row, "columnIndex": column},
        "rows": [{"values": [{"userEnteredValue": {"stringValue": text}}]}],
        "fields": "userEnteredValue",
    }})
}

fn workbook(content: &GoogleContent) -> &Workbook {
    match &content.content {
        Content::Workbook(book) => book,
        other => panic!("{other:?}"),
    }
}

fn cell<'a>(book: &'a Workbook, at: &str) -> Option<&'a Cell> {
    book.cells[0].cells.iter().find(|cell| cell.at == at)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_google_sheet_reads_like_a_workbook() {
    let mut plan = Sheet::new(0, "Plan", 50, 10);
    plan.set(0, 0, json!({"stringValue": "Posten"}));
    plan.set(1, 0, json!({"stringValue": "Miete"}));
    plan.set(1, 1, json!({"numberValue": 900}));
    plan.set(2, 1, json!({"formulaValue": "=SUM(B2:B2)"}));
    plan.set(3, 1, json!({"formulaValue": "=NA()"}));
    let mut second = Sheet::new(7, "It's", 5, 3);
    second.set(1, 2, json!({"boolValue": true}));
    let big = Sheet::new(8, "Big", 100_000, 26);
    let Some(rig) = Rig::new(vec![plan, second, big]).await else {
        return;
    };
    let first = rig.read().await;
    assert!(first.can_edit);
    assert_eq!((first.tab.as_str(), first.parts), ("Plan", 1));
    let tabs: Vec<_> = first
        .tabs
        .iter()
        .map(|tab| (tab.id.as_str(), tab.size))
        .collect();
    let expected = [
        ("Plan", Some((50, 10))),
        ("It's", Some((5, 3))),
        ("Big", Some((100_000, 26))),
    ];
    assert_eq!(tabs, expected);
    // The name says nothing about which sheet it is.
    assert_eq!(first.tabs[1].sheet, Some(7));
    let book = workbook(&first);
    assert_eq!(cell(book, "A1").unwrap().holds, text("Posten"));
    assert_eq!(cell(book, "B2").unwrap().holds, CellContent::Number(900.0));
    let known = |value| {
        Some(CellResult::Known {
            value,
            differs: Vec::new(),
        })
    };
    let sum = cell(book, "B3").unwrap();
    assert_eq!(sum.holds, CellContent::Formula("SUM(B2:B2)".into()));
    assert_eq!(sum.result, known(CellContent::Number(11.0)));
    let odd = cell(book, "B4").unwrap();
    assert_eq!(odd.result, known(CellContent::Error("#N/A".into())));
    assert_eq!(book.cells[0].cells.len(), 5);

    // Another sheet, and only what was asked for.
    let part = rig.asked(Some("It's"), Some("B2:C3"));
    let part = rig.world.act("mira", &part).await.unwrap();
    assert_eq!(part.tab, "It's");
    let shown = &workbook(&part).cells[0];
    assert_eq!((shown.sheet, shown.cells.len()), (1, 1));
    assert_eq!(shown.cells[0].at, "C2");
    assert_eq!(shown.cells[0].holds, CellContent::Bool(true));
    for (tab, range) in [
        ("Plan", "A51"),
        ("Plan", "B2:A1"),
        ("Plan", "A1:"),
        ("Big", "A1:Z100000"),
        ("Gone", "A1"),
    ] {
        let read = rig.asked(Some(tab), Some(range));
        let refused = rig.world.act("mira", &read).await.unwrap_err();
        assert_eq!(refused.code, Code::Invalid, "{tab} {range}");
    }

    // Whoever may only read in Google reads here too, and nobody else does.
    let edit = rig.edit("a", &first.revision, vec![insert_rows("1")]);
    for other in ["theo", "owner"] {
        let read = rig.world.act(other, &rig.asked(None, None)).await;
        assert_eq!(read.unwrap_err().code, Code::NotFound);
        let refused = rig.world.act(other, &edit).await;
        assert_eq!(refused.unwrap_err().code, Code::NotFound);
    }
    rig.google.in_book("budget", |book| book.read_only = true);
    let now = rig.read().await;
    assert!(!now.can_edit);
    let edit = rig.edit("b", &now.revision, vec![insert_rows("1")]);
    let refused = rig.send(&edit).await;
    assert_eq!(refused.unwrap_err().code, Code::Denied);
    assert_eq!(rig.rows(), 50);
    rig.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cells_formats_and_sheets_are_changed_in_one_step() {
    let mut plan = Sheet::new(0, "Plan", 50, 10);
    plan.set(1, 0, json!({"stringValue": "Miete"}));
    plan.set(1, 1, json!({"numberValue": 900}));
    plan.set(20, 1, json!({"stringValue": "covered"}));
    let Some(rig) = Rig::new(vec![plan, Sheet::new(7, "It's", 5, 3)]).await else {
        return;
    };
    let format = CellFormat {
        number: Some("0.00".into()),
        bold: Some(true),
        size: Some(12.0),
        color: Some("0a7bff".into()),
        font: Some("DM Sans".into()),
        fill: Some("fff0c8".into()),
        align: Some(Horizontal::Center),
        wrap: Some(true),
        ..CellFormat::default()
    };
    let plan = || "Plan".to_owned();
    let steps = vec![
        SheetEdit::FormatCells {
            sheet: plan(),
            range: "A2:B2".into(),
            format: format.clone(),
        },
        SheetEdit::SetColumnWidth {
            sheet: plan(),
            columns: "B".into(),
            width: Some(20.0),
        },
        SheetEdit::SetRowHeight {
            sheet: plan(),
            rows: "1".into(),
            height: Some(30.0),
        },
        SheetEdit::MergeCells {
            sheet: plan(),
            range: "A10:B11".into(),
        },
        insert_rows("2:3"),
        // In a row that is new, and in one that has moved.
        set("Plan", "A2", CellContent::Empty, text("=1+1")),
        set("Plan", "A3", CellContent::Empty, text("2027-01-02")),
        set(
            "Plan",
            "B4",
            CellContent::Number(900.0),
            CellContent::Formula("9*100".into()),
        ),
    ];
    let seen = rig.read().await.revision;
    let answer = rig.send(&rig.edit("a", &seen, steps)).await;
    let revision = alone(&answer.unwrap());
    // Exactly as typed: no formula and no date is made of a text.
    assert_eq!(rig.value(1, 0), json!({"stringValue": "=1+1"}));
    assert_eq!(rig.value(2, 0), json!({"stringValue": "2027-01-02"}));
    assert_eq!(rig.value(3, 1), json!({"formulaValue": "=9*100"}));
    let now = rig.read().await;
    // Google has no revisions there. So the answer's one says that nobody knows who else was there.
    assert_eq!(format!("{}+", now.revision), revision);
    let book = workbook(&now);
    for place in ["A4", "B4"] {
        let look = cell(book, place).unwrap().format as usize;
        assert_eq!(book.formats[look], format, "{place}");
    }
    let sheet = &book.sheets[0];
    assert_eq!(sheet.columns.len(), 1);
    assert_eq!(
        (sheet.columns[0].first, sheet.columns[0].width),
        (2, Some(20.0))
    );
    assert_eq!((sheet.rows[0].row, sheet.rows[0].height), (1, Some(30.0)));
    assert_eq!(sheet.merged, ["A12:B13"]);

    // The next one needs the very version.
    let steps = vec![
        SheetEdit::AddSheet {
            name: "Neu".into(),
            at: 1,
        },
        set("Neu", "C3", CellContent::Empty, CellContent::Bool(true)),
        SheetEdit::RenameSheet {
            sheet: "It's".into(),
            name: "Its".into(),
        },
        SheetEdit::MoveSheet {
            sheet: "Its".into(),
            to: 0,
        },
        SheetEdit::MoveSheet {
            sheet: "Its".into(),
            to: 1,
        },
    ];
    is_moved(rig.send(&rig.edit("b", &revision, steps.clone())).await);
    let answer = rig.send(&rig.edit("b", &now.revision, steps)).await;
    alone(&answer.unwrap());
    let titles = async || {
        let tabs = rig.read().await.tabs.into_iter();
        tabs.map(|tab| tab.title).collect::<Vec<_>>()
    };
    assert_eq!(titles().await, ["Plan", "Its", "Neu"]);
    let gone = |name: &str| SheetEdit::RemoveSheet { sheet: name.into() };
    let revision = rig.read().await.revision;
    let edit = rig.edit("c", &revision, vec![gone("Its"), gone("Neu")]);
    alone(&rig.send(&edit).await.unwrap());
    let revision = rig.read().await.revision;
    assert_eq!(titles().await, ["Plan"]);

    // Refused before Google hears of it, and as a whole.
    let writes = rig.writes();
    let merge = SheetEdit::MergeCells {
        sheet: plan(),
        range: "A23:B23".into(),
    };
    let wrong = [
        gone("Plan"),
        merge,
        set("Plan", "A51", CellContent::Empty, CellContent::Unreadable),
        set("Plan", "K1", CellContent::Empty, text("x")),
        set("Plan", "B12", CellContent::Empty, text("x")),
        SheetEdit::AddSheet {
            name: "Plan".into(),
            at: 0,
        },
        SheetEdit::FormatCells {
            sheet: plan(),
            range: "A1".into(),
            format: CellFormat {
                size: Some(9.5),
                ..CellFormat::default()
            },
        },
    ];
    for (at, step) in wrong.into_iter().enumerate() {
        let steps = vec![insert_rows("50"), step.clone()];
        let steps = if matches!(step, SheetEdit::Set { .. } | SheetEdit::MergeCells { .. }) {
            vec![step.clone()]
        } else {
            steps
        };
        let edit = rig.edit(&format!("w{at}"), &revision, steps);
        let refused = rig.send(&edit).await.unwrap_err();
        assert_eq!(refused.code, Code::Invalid, "{step:?}");
    }
    assert_eq!((rig.writes(), rig.rows()), (writes, 52));
    let odd = rig.google.state().refusals.clone();
    assert!(odd.is_empty(), "{odd:?}");
    rig.close().await;
}

/// Google drops what the others hold, so they are emptied by a step of their own, and only as
/// somebody saw them.
#[tokio::test(flavor = "multi_thread")]
async fn cells_are_emptied_and_shown_as_one_in_one_step() {
    let mut plan = Sheet::new(0, "Plan", 50, 10);
    plan.set(1, 0, json!({"stringValue": "Miete"}));
    plan.set(1, 1, json!({"numberValue": 900}));
    let Some(rig) = Rig::new(vec![plan]).await else {
        return;
    };
    let steps = |seen: f64| {
        vec![
            set("Plan", "B2", CellContent::Number(seen), CellContent::Empty),
            SheetEdit::MergeCells {
                sheet: "Plan".into(),
                range: "A2:B2".into(),
            },
        ]
    };
    let revision = rig.read().await.revision;
    let writes = rig.writes();
    let answer = rig.send(&rig.edit("a", &revision, steps(800.0))).await;
    let answer = answer.unwrap();
    assert!(matches!(answer, EditedGoogle::Moved { .. }), "{answer:?}");
    assert_eq!(rig.writes(), writes);
    let answer = rig.send(&rig.edit("b", &revision, steps(900.0))).await;
    alone(&answer.unwrap());
    let now = rig.read().await;
    let book = workbook(&now);
    assert_eq!(book.sheets[0].merged, ["A2:B2"]);
    assert_eq!(cell(book, "A2").unwrap().holds, text("Miete"));
    assert!(cell(book, "B2").is_none_or(|cell| cell.holds == CellContent::Empty));
    rig.close().await;
}

/// What a sheet should hold, kept in the simplest way there is.
struct Model(Vec<Vec<CellContent>>);

fn letter(column: usize) -> char {
    char::from(b'A' + column as u8)
}

impl Model {
    /// A step that fits, made here as well.
    fn step(&mut self, dice: &mut impl FnMut(usize) -> usize) -> SheetEdit {
        let sheet = || "Plan".to_owned();
        let (rows, columns) = (self.0.len(), self.0[0].len());
        let count = 1 + dice(3);
        match dice(10) {
            0 if rows < 30 => {
                let at = dice(rows + 1);
                let new = vec![vec![CellContent::Empty; columns]; count];
                self.0.splice(at..at, new);
                insert_rows(&format!("{}:{}", at + 1, at + count))
            }
            1 if rows > count => {
                let at = dice(rows - count + 1);
                self.0.drain(at..at + count);
                SheetEdit::RemoveRows {
                    sheet: sheet(),
                    rows: format!("{}:{}", at + 1, at + count),
                }
            }
            2 if columns < 12 => {
                let at = dice(columns + 1);
                for row in &mut self.0 {
                    row.splice(at..at, vec![CellContent::Empty; count]);
                }
                SheetEdit::InsertColumns {
                    sheet: sheet(),
                    columns: format!("{}:{}", letter(at), letter(at + count - 1)),
                }
            }
            3 if columns > count => {
                let at = dice(columns - count + 1);
                for row in &mut self.0 {
                    row.drain(at..at + count);
                }
                SheetEdit::RemoveColumns {
                    sheet: sheet(),
                    columns: format!("{}:{}", letter(at), letter(at + count - 1)),
                }
            }
            _ => {
                let (row, column) = (dice(rows), dice(columns));
                let new = match dice(5) {
                    0 => CellContent::Empty,
                    1 => CellContent::Number(dice(1000) as f64 / 8.0),
                    2 => CellContent::Bool(dice(2) == 0),
                    3 => CellContent::Formula(format!("A1+{}", dice(9))),
                    _ => text(["x", "=x", "🌊", " ", "1"][dice(5)]),
                };
                let seen = std::mem::replace(&mut self.0[row][column], new.clone());
                let place = format!("{}{}", letter(column), row + 1);
                set("Plan", &place, seen, new)
            }
        }
    }
}

/// As the stand-in has it, read without the server's own code.
fn held(value: &Value) -> CellContent {
    if let Some(number) = value["numberValue"].as_f64() {
        CellContent::Number(number)
    } else if let Some(words) = value["stringValue"].as_str() {
        text(words)
    } else if let Some(value) = value["boolValue"].as_bool() {
        CellContent::Bool(value)
    } else if let Some(formula) = value["formulaValue"].as_str() {
        CellContent::Formula(formula.trim_start_matches('=').into())
    } else {
        CellContent::Empty
    }
}

/// Steps that move rows and columns around, and cells that are set in between.
#[tokio::test(flavor = "multi_thread")]
async fn every_step_names_places_as_the_one_before_left_them() {
    let Some(rig) = Rig::new(vec![Sheet::new(0, "Plan", 8, 5)]).await else {
        return;
    };
    let mut number = 0x5eed_u64;
    let mut dice = move |most: usize| {
        number ^= number << 13;
        number ^= number >> 7;
        number ^= number << 17;
        (number % most as u64) as usize
    };
    let mut model = Model(vec![vec![CellContent::Empty; 5]; 8]);
    for round in 0..150 {
        // So that nobody asks too often.
        rig.world.server.advance(5_000);
        let revision = rig.read().await.revision;
        let count = 1 + dice(6);
        let steps: Vec<_> = (0..count).map(|_| model.step(&mut dice)).collect();
        let edit = rig.edit(&format!("r{round}"), &revision, steps.clone());
        let answer = rig.send(&edit).await;
        let refusals = rig.google.state().refusals.clone();
        let answer =
            answer.unwrap_or_else(|why| panic!("{round}: {steps:?}: {why:?} {refusals:?}"));
        alone(&answer);
        let sheet = rig.google.state().books["budget"].sheets[0].clone();
        assert_eq!(
            (sheet.rows, sheet.columns),
            (model.0.len(), model.0[0].len())
        );
        for (row, line) in model.0.iter().enumerate() {
            for (column, expected) in line.iter().enumerate() {
                let found = sheet.cells.get(&(row, column));
                let found = found.map_or(CellContent::Empty, |cell| held(&cell.value));
                assert_eq!(found, *expected, "{round}: {row} {column}: {steps:?}");
            }
        }
    }
    // Numbers of edits go after ten minutes.
    let marks = rig.google.state().books["budget"].metadata.len();
    assert!((1..130).contains(&marks), "{marks}");
    rig.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_others_wrote_in_a_sheet_is_never_overwritten_unseen() {
    let Some(rig) = Rig::letters().await else {
        return;
    };
    // Elsewhere: both are in.
    let seen = rig.read().await.revision;
    rig.theirs(put(2, 0, "cc"));
    let edit = rig.edit("a", &seen, vec![set("Plan", "A1", text("a"), text("A"))]);
    let answer = rig.send(&edit).await.unwrap();
    let EditedGoogle::Saved {
        merged: true,
        checked: true,
        review,
        ..
    } = &answer
    else {
        panic!("{answer:?}");
    };
    assert!(review.is_empty(), "{review:?}");
    assert_eq!(rig.value(0, 0), json!({"stringValue": "A"}));
    assert_eq!(rig.value(2, 0), json!({"stringValue": "cc"}));

    // The same cell, before this edit: nothing is written, and the person can go on.
    let seen = rig.read().await.revision;
    rig.theirs(put(0, 0, "theirs"));
    let writes = rig.writes();
    let edit = rig.edit("b", &seen, vec![set("Plan", "A1", text("A"), text("mine"))]);
    let answer = rig.send(&edit).await.unwrap();
    assert!(matches!(answer, EditedGoogle::Moved { .. }), "{answer:?}");
    assert_eq!(rig.value(0, 0), json!({"stringValue": "theirs"}));
    assert_eq!(rig.writes(), writes);
    let seen = rig.read().await.revision;
    let again = set("Plan", "A1", text("theirs"), text("mine"));
    alone(&rig.send(&rig.edit("b", &seen, vec![again])).await.unwrap());

    // The same cell, right after this edit: theirs stays, and what was typed comes back.
    let seen = rig.read().await.revision;
    rig.google
        .in_book("budget", |book| book.after = vec![put(1, 0, "later")]);
    let seen = {
        let now = rig.read().await;
        assert_eq!(workbook(&now).cells[0].cells.len(), 3);
        assert_ne!(now.revision, seen);
        now.revision
    };
    let edit = rig.edit(
        "c",
        &seen,
        vec![set("Plan", "A2", text("b"), text("typed"))],
    );
    let answer = rig.send(&edit).await.unwrap();
    let EditedGoogle::Saved {
        merged: true,
        checked: true,
        review,
        ..
    } = &answer
    else {
        panic!("{answer:?}");
    };
    assert_eq!(review.len(), 1);
    assert_eq!(review[0].yours, "typed");
    let place = Place::Cell {
        sheet: "Plan".into(),
        cell: "A2".into(),
    };
    assert_eq!(review[0].at, Some(place));
    assert_eq!(review[0].now.as_deref(), Some("later"));
    assert_eq!(rig.value(1, 0), json!({"stringValue": "later"}));
    // A repeat hears the same, and what was typed isn't readable in the database.
    assert_eq!(rig.send(&edit).await.unwrap(), answer);
    let plain = "SELECT count(*) FROM google_edits WHERE answer LIKE '%typed%'";
    assert_eq!(rig.world.count(plain).await, 0);

    // Rows that moved: a format says nothing of what was seen, and doesn't go elsewhere.
    let seen = rig.read().await.revision;
    let range = json!({"sheetId": 0, "dimension": "ROWS", "startIndex": 0, "endIndex": 1});
    rig.theirs(json!({"insertDimension": {"range": range, "inheritFromBefore": false}}));
    let writes = rig.writes();
    let steps = [
        SheetEdit::FormatCells {
            sheet: "Plan".into(),
            range: "A3".into(),
            format: CellFormat {
                bold: Some(true),
                ..CellFormat::default()
            },
        },
        SheetEdit::RemoveRows {
            sheet: "Plan".into(),
            rows: "2".into(),
        },
        set("Plan", "B3", CellContent::Empty, text("x")),
    ];
    for (at, step) in steps.into_iter().enumerate() {
        let edit = rig.edit(&format!("d{at}"), &seen, vec![step]);
        let answer = rig.send(&edit).await.unwrap();
        assert!(matches!(answer, EditedGoogle::Moved { .. }), "{answer:?}");
    }
    assert_eq!(rig.writes(), writes);

    // Half an hour later the server has forgotten what they saw. Then the time decides.
    let seen = rig.read().await.revision;
    rig.world.server.advance(31 * MINUTE);
    let late = rig.edit("e", &seen, vec![insert_rows("1")]);
    alone(&rig.send(&late).await.unwrap());
    let seen = rig.read().await.revision;
    rig.theirs(put(9, 9, "far away"));
    rig.world.server.advance(31 * MINUTE);
    let late = rig.edit("f", &seen, vec![insert_rows("1")]);
    let answer = rig.send(&late).await.unwrap();
    assert!(matches!(answer, EditedGoogle::Moved { .. }), "{answer:?}");
    assert_eq!(rig.rows(), 52);
    rig.close().await;
}

/// Each of these fits by its place and by what the cell holds. Something else that it reads or
/// replaces is another one by now.
#[tokio::test(flavor = "multi_thread")]
async fn whatever_an_edit_of_a_sheet_reads_or_replaces_is_as_the_person_saw_it() {
    let mut plan = Sheet::new(0, "Plan", 50, 10);
    for (row, letter) in ["a", "b", "c"].into_iter().enumerate() {
        plan.set(row, 0, json!({"stringValue": letter}));
    }
    plan.set(3, 1, json!({"numberValue": 10}));
    let mut costs = Sheet::new(5, "Costs", 20, 5);
    costs.set(6, 1, json!({"numberValue": 900}));
    let Some(rig) = Rig::new(vec![plan, costs]).await else {
        return;
    };
    let moved = |answer: Result<EditedGoogle, Failure>| {
        let answer = answer.unwrap();
        assert!(matches!(answer, EditedGoogle::Moved { .. }), "{answer:?}");
    };
    let saved = |answer: Result<EditedGoogle, Failure>| {
        let answer = answer.unwrap();
        assert!(matches!(answer, EditedGoogle::Saved { .. }), "{answer:?}");
    };
    let rows = |sheet: i64, at: u32, count: u32| json!({"sheetId": sheet, "dimension": "ROWS", "startIndex": at, "endIndex": at + count});
    let insert = |sheet: i64, at: u32, count: u32| json!({"insertDimension": {"range": rows(sheet, at, count), "inheritFromBefore": false}});

    // The amount that a formula reads is two rows lower, or on a sheet that isn't the same.
    let formula = || {
        let content = CellContent::Formula("Costs!B7*5".into());
        vec![set("Plan", "D1", CellContent::Empty, content)]
    };
    let seen = rig.read().await.revision;
    rig.theirs(insert(5, 3, 2));
    moved(rig.send(&rig.edit("a", &seen, formula())).await);
    let seen = rig.read().await.revision;
    let properties = json!({"sheetId": 5, "title": "Old costs"});
    rig.theirs(json!({"updateSheetProperties": {"properties": properties, "fields": "title"}}));
    let properties = json!({"sheetId": 9, "title": "Costs", "index": 1,
        "gridProperties": {"rowCount": 20, "columnCount": 5}});
    rig.theirs(json!({"addSheet": {"properties": properties}}));
    moved(rig.send(&rig.edit("b", &seen, formula())).await);
    let seen = rig.read().await.revision;
    alone(&rig.send(&rig.edit("b", &seen, formula())).await.unwrap());

    // Another colour for the same cell, and one for something else of it.
    let look = |fields: &str, format: Value, row: u32, column: u32| {
        let range = json!({"sheetId": 0, "startRowIndex": row, "endRowIndex": row + 1,
            "startColumnIndex": column, "endColumnIndex": column + 1});
        let fields = format!("userEnteredFormat.{fields}");
        json!({"repeatCell": {"range": range, "cell": {"userEnteredFormat": format},
            "fields": fields}})
    };
    let format = |format: CellFormat| {
        vec![SheetEdit::FormatCells {
            sheet: "Plan".into(),
            range: "A1".into(),
            format,
        }]
    };
    let seen = rig.read().await.revision;
    let blue = json!({"backgroundColorStyle":
        {"rgbColor": {"red": 0.0, "green": 0.0, "blue": 1.0}}});
    rig.theirs(look("backgroundColorStyle", blue, 0, 0));
    let green = CellFormat {
        fill: Some("00c000".into()),
        ..CellFormat::default()
    };
    moved(rig.send(&rig.edit("c", &seen, format(green))).await);
    let bold = CellFormat {
        bold: Some(true),
        ..CellFormat::default()
    };
    saved(rig.send(&rig.edit("d", &seen, format(bold))).await);

    // The width of the same column, and of another one.
    let width = |columns: &str| {
        vec![SheetEdit::SetColumnWidth {
            sheet: "Plan".into(),
            columns: columns.into(),
            width: Some(20.0),
        }]
    };
    let seen = rig.read().await.revision;
    let range = json!({"sheetId": 0, "dimension": "COLUMNS", "startIndex": 1, "endIndex": 2});
    rig.theirs(json!({"updateDimensionProperties": {"range": range,
        "properties": {"pixelSize": 200}, "fields": "pixelSize"}}));
    moved(rig.send(&rig.edit("e", &seen, width("B"))).await);
    saved(rig.send(&rig.edit("f", &seen, width("C"))).await);

    // The cell shows percentages now, and 20 is another number there.
    let twenty = |number: Option<&str>| {
        vec![SheetEdit::Set {
            sheet: "Plan".into(),
            cell: "B4".into(),
            seen: CellContent::Number(10.0),
            content: CellContent::Number(20.0),
            number: number.map(Into::into),
        }]
    };
    let seen = rig.read().await.revision;
    let percent = json!({"numberFormat": {"type": "PERCENT", "pattern": "0%"}});
    rig.theirs(look("numberFormat", percent, 3, 1));
    moved(
        rig.send(&rig.edit("g", &seen, twenty(Some("General"))))
            .await,
    );
    moved(rig.send(&rig.edit("h", &seen, twenty(None))).await);
    let seen = rig.read().await.revision;
    moved(
        rig.send(&rig.edit("i", &seen, twenty(Some("General"))))
            .await,
    );
    alone(
        &rig.send(&rig.edit("i", &seen, twenty(Some("0%"))))
            .await
            .unwrap(),
    );
    rig.close().await;
}

/// In the spreadsheet, with nothing that the person sees changed by others. Gives the revision.
fn unnoticed(answer: Result<EditedGoogle, Failure>) -> String {
    match answer.unwrap() {
        EditedGoogle::Saved {
            revision: Some(revision),
            merged: false,
            review,
            ..
        } if review.is_empty() => revision,
        other => panic!("{other:?}"),
    }
}

fn is_moved(answer: Result<EditedGoogle, Failure>) {
    let answer = answer.unwrap();
    assert!(matches!(answer, EditedGoogle::Moved { .. }), "{answer:?}");
}

/// Google's request that gives a cell of the first sheet a look.
fn look(row: u32, column: u32, field: &str, format: Value) -> Value {
    let range = json!({"sheetId": 0, "startRowIndex": row, "endRowIndex": row + 1,
        "startColumnIndex": column, "endColumnIndex": column + 1});
    json!({"repeatCell": {"range": range, "cell": {"userEnteredFormat": {field: format}},
        "fields": format!("userEnteredFormat.{field}")}})
}

/// Whoever types on while a save is on its way goes on from its answer. If somebody has changed
/// something before that save where the person hasn't looked, the answer doesn't hide it: a formula
/// that they typed meanwhile waits until they have looked, and a plain value doesn't.
#[tokio::test(flavor = "multi_thread")]
async fn what_waits_behind_a_save_does_not_take_over_what_nobody_has_seen() {
    let mut plan = Sheet::new(0, "Plan", 50, 10);
    for (row, letter) in ["a", "b", "c"].into_iter().enumerate() {
        plan.set(row, 0, json!({"stringValue": letter}));
    }
    let mut costs = Sheet::new(5, "Costs", 20, 5);
    costs.set(6, 1, json!({"numberValue": 900}));
    let Some(rig) = Rig::new(vec![plan, costs]).await else {
        return;
    };
    let label = |cell: &str, was: &str, new: &str| vec![set("Plan", cell, text(was), text(new))];
    let formula = |cell: &str| {
        let content = CellContent::Formula("Costs!B7*5".into());
        vec![set("Plan", cell, CellContent::Empty, content)]
    };
    let fill = |cell: &str| {
        vec![SheetEdit::FormatCells {
            sheet: "Plan".into(),
            range: cell.into(),
            format: CellFormat {
                fill: Some("00c000".into()),
                ..CellFormat::default()
            },
        }]
    };
    // Nobody else has been there, and Google can't say so. What was compared goes on.
    let seen = rig.read().await.revision;
    let first = alone(
        &rig.send(&rig.edit("a", &seen, label("A1", "a", "A")))
            .await
            .unwrap(),
    );
    is_moved(rig.send(&rig.edit("b", &first, formula("D1"))).await);
    let mut last = first;
    let bold = |on: bool| SheetEdit::FormatCells {
        sheet: "Plan".into(),
        range: "A1:B2".into(),
        format: CellFormat {
            bold: Some(on),
            ..CellFormat::default()
        },
    };
    let wide = |width: f64| SheetEdit::SetColumnWidth {
        sheet: "Plan".into(),
        columns: "B".into(),
        width: Some(width),
    };
    for (at, step) in [bold(true), bold(false), wide(20.0), wide(30.0)]
        .into_iter()
        .enumerate()
    {
        let edit = rig.edit(&format!("b{at}"), &last, vec![step]);
        last = unnoticed(rig.send(&edit).await);
    }
    let more = rig.edit("b9", &last, label("A1", "A", "AA"));
    unnoticed(rig.send(&more).await);
    let seen = rig.read().await.revision;
    alone(
        &rig.send(&rig.edit("b", &seen, formula("D1")))
            .await
            .unwrap(),
    );
    let seen = rig.read().await.revision;
    alone(
        &rig.send(&rig.edit("b10", &seen, label("A1", "AA", "A")))
            .await
            .unwrap(),
    );

    // The amount goes two rows down on the other sheet, and a cell here gets a colour.
    let seen = rig.read().await.revision;
    let range = json!({"sheetId": 5, "dimension": "ROWS", "startIndex": 3, "endIndex": 5});
    rig.theirs(json!({"insertDimension": {"range": range, "inheritFromBefore": false}}));
    let blue = json!({"rgbColor": {"red": 0.0, "green": 0.0, "blue": 1.0}});
    rig.theirs(look(2, 0, "backgroundColorStyle", blue));
    let first = unnoticed(
        rig.send(&rig.edit("c", &seen, label("A1", "A", "AA")))
            .await,
    );
    is_moved(rig.send(&rig.edit("d", &first, formula("D2"))).await);
    is_moved(rig.send(&rig.edit("e", &first, fill("A3"))).await);
    // The same cell once more, and another one.
    let second = unnoticed(
        rig.send(&rig.edit("f", &first, label("A1", "AA", "x")))
            .await,
    );
    let number = set("Plan", "B2", CellContent::Empty, CellContent::Number(5.0));
    let third = unnoticed(rig.send(&rig.edit("g", &second, vec![number])).await);
    // That doesn't make it seen either.
    is_moved(rig.send(&rig.edit("h", &third, formula("D2"))).await);
    assert_eq!(rig.value(0, 0), json!({"stringValue": "x"}));
    assert_eq!(rig.value(1, 1), json!({"numberValue": 5.0}));
    assert_eq!(rig.value(1, 3), Value::Null);
    let seen = rig.read().await.revision;
    alone(
        &rig.send(&rig.edit("h", &seen, formula("D2")))
            .await
            .unwrap(),
    );
    rig.close().await;
}

/// The spreadsheet is as the person saw it, and Google takes their change. Only then somebody puts rows
/// in front of the amount, before the server has looked.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_goes_on_from_what_came_right_after_a_save() {
    let mut plan = Sheet::new(0, "Plan", 50, 10);
    plan.set(0, 0, json!({"stringValue": "a"}));
    let mut costs = Sheet::new(5, "Costs", 20, 5);
    costs.set(6, 1, json!({"numberValue": 900}));
    let Some(rig) = Rig::new(vec![plan, costs]).await else {
        return;
    };
    let range = json!({"sheetId": 5, "dimension": "ROWS", "startIndex": 3, "endIndex": 5});
    let rows = json!({"insertDimension": {"range": range, "inheritFromBefore": false}});
    let blue = json!({"rgbColor": {"red": 0.0, "green": 0.0, "blue": 1.0}});
    let blue = look(0, 0, "backgroundColorStyle", blue);
    rig.google
        .in_book("budget", |book| book.after = vec![rows, blue]);
    // Nobody has changed anything before this look.
    let seen = rig.read().await.revision;
    let label = rig.edit("a", &seen, vec![set("Plan", "A1", text("a"), text("A"))]);
    let revision = unnoticed(rig.send(&label).await);
    let formula = CellContent::Formula("Costs!B7*5".into());
    let formula = vec![set("Plan", "D1", CellContent::Empty, formula)];
    is_moved(rig.send(&rig.edit("b", &revision, formula)).await);
    let fill = SheetEdit::FormatCells {
        sheet: "Plan".into(),
        range: "A1".into(),
        format: CellFormat {
            fill: Some("00c000".into()),
            ..CellFormat::default()
        },
    };
    is_moved(rig.send(&rig.edit("c", &revision, vec![fill])).await);
    assert_eq!(rig.value(0, 3), Value::Null);
    // A plain value goes into its own cell, which is as it was.
    let number = set("Plan", "B2", CellContent::Empty, CellContent::Number(5.0));
    unnoticed(rig.send(&rig.edit("d", &revision, vec![number])).await);
    assert_eq!(rig.value(1, 1), json!({"numberValue": 5.0}));
    rig.close().await;
}

/// Hours far down in a long sheet. The name of the column isn't on the screen there, and somebody makes
/// minutes of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_number_far_down_belongs_to_what_its_column_is_called() {
    let mut plan = Sheet::new(0, "Plan", 1_000, 5);
    plan.set(0, 1, json!({"stringValue": "Hours"}));
    plan.set(898, 0, json!({"stringValue": "June"}));
    let Some(rig) = Rig::new(vec![plan]).await else {
        return;
    };
    let part = rig.asked(Some("Plan"), Some("A890:E910"));
    let read = async || rig.world.act("mira", &part).await.unwrap().revision;
    let five = |cell: &str| {
        vec![set(
            "Plan",
            cell,
            CellContent::Empty,
            CellContent::Number(5.0),
        )]
    };
    let seen = read().await;
    rig.theirs(put(0, 1, "Minutes"));
    is_moved(rig.send(&rig.edit("a", &seen, five("B900"))).await);
    // Others can change what stands far above, but for that.
    let seen = read().await;
    rig.theirs(put(500, 1, "elsewhere"));
    let revision = unnoticed(rig.send(&rig.edit("a", &seen, five("B900"))).await);
    unnoticed(rig.send(&rig.edit("b", &revision, five("B901"))).await);
    rig.close().await;
}

/// Google takes the looks of its parts away with a value. Whoever saw one look got no warning.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_value_takes_no_look_away_that_nobody_has_seen() {
    let Some(rig) = Rig::letters().await else {
        return;
    };
    let edit = |save: &str, seen: &str| {
        let step = set("Plan", "A1", text("a"), text("abc"));
        rig.edit(save, seen, vec![step])
    };
    let runs = json!([{"startIndex": 1, "format": {"bold": true}}]);
    let seen = rig.read().await.revision;
    rig.google.in_book("budget", |book| {
        let cells = &mut book.sheets[0].cells;
        cells.entry((0, 0)).or_default().runs = Some(runs);
    });
    let writes = rig.writes();
    is_moved(rig.send(&edit("a", &seen)).await);
    assert_eq!(rig.writes(), writes);
    // Now they have seen it, and heard that it goes.
    let seen = rig.read().await;
    assert_eq!(workbook(&seen).cells[0].parted, ["A1"]);
    alone(&rig.send(&edit("a", &seen.revision)).await.unwrap());
    rig.close().await;
}

/// Dollars that somebody makes euros of, right after they were typed. With the number alone, 20
/// dollars would come back as 20 euros.
#[tokio::test(flavor = "multi_thread")]
async fn a_review_of_an_amount_says_in_which_currency_it_was_typed() {
    const DOLLARS: &str = "\"$\"0";
    let Some(rig) = Rig::letters().await else {
        return;
    };
    let money = |pattern: &str| {
        let format = json!({"type": "NUMBER", "pattern": pattern});
        look(0, 1, "numberFormat", format)
    };
    rig.theirs(money(DOLLARS));
    let thirty = json!({"updateCells": {
        "start": {"sheetId": 0, "rowIndex": 0, "columnIndex": 1},
        "rows": [{"values": [{"userEnteredValue": {"numberValue": 30}}]}],
        "fields": "userEnteredValue",
    }});
    let step = |was: CellContent| SheetEdit::Set {
        sheet: "Plan".into(),
        cell: "B1".into(),
        seen: was,
        content: CellContent::Number(20.0),
        number: Some(DOLLARS.into()),
    };
    let seen = rig.read().await.revision;
    alone(
        &rig.send(&rig.edit("a", &seen, vec![step(CellContent::Empty)]))
            .await
            .unwrap(),
    );
    // Another amount, and the same number, which says nothing by itself.
    for (save, after) in [
        ("b", vec![money("\"€\"0"), thirty]),
        ("c", vec![money("\"€\"0")]),
    ] {
        rig.theirs(money(DOLLARS));
        let now = rig.read().await;
        let was = cell(workbook(&now), "B1").unwrap().holds.clone();
        // Whatever is done to the stand-in counts as a change, so they look once more.
        rig.google.in_book("budget", |book| book.after = after);
        let seen = rig.read().await.revision;
        let answer = rig
            .send(&rig.edit(save, &seen, vec![step(was)]))
            .await
            .unwrap();
        let EditedGoogle::Saved {
            merged: true,
            review,
            ..
        } = &answer
        else {
            panic!("{answer:?}");
        };
        let found = review[0].cell.as_ref().unwrap();
        assert_eq!(found.yours, CellContent::Number(20.0));
        assert_eq!(found.number.as_deref(), Some(DOLLARS));
    }
    // Typed as euros, and somebody makes dollars of it again. Google may write a format in other
    // letters, which is no change.
    let euros = |save: &str, seen: &str, was: CellContent| {
        let format = SheetEdit::FormatCells {
            sheet: "Plan".into(),
            range: "B1".into(),
            format: CellFormat {
                number: Some("\"€\"0".into()),
                ..CellFormat::default()
            },
        };
        let amount = set("Plan", "B1", was, CellContent::Number(20.0));
        rig.edit(save, seen, vec![amount, format])
    };
    for (save, after, is_other) in [("d", DOLLARS, true), ("e", "[$€-407]0", false)] {
        let now = rig.read().await;
        let was = cell(workbook(&now), "B1").unwrap().holds.clone();
        rig.google
            .in_book("budget", |book| book.after = vec![money(after)]);
        let seen = rig.read().await.revision;
        let answer = rig.send(&euros(save, &seen, was)).await.unwrap();
        let EditedGoogle::Saved { review, .. } = &answer else {
            panic!("{answer:?}");
        };
        assert_eq!(review.len(), usize::from(is_other), "{answer:?}");
        let number = review
            .first()
            .and_then(|one| one.cell.as_ref()?.number.clone());
        assert_eq!(number.as_deref(), is_other.then_some("\"€\"0"));
    }
    rig.close().await;
}

/// The person sees the first three rows, and the price is for the third one. A row comes in front
/// of that, just as empty, and the first three still look alike but for one name.
#[tokio::test(flavor = "multi_thread")]
async fn a_row_that_comes_at_the_edge_of_what_somebody_sees_gets_nothing_of_theirs() {
    let Some(rig) = Rig::letters().await else {
        return;
    };
    let part = rig.asked(Some("Plan"), Some("A1:B3"));
    let seen = rig.world.act("mira", &part).await.unwrap().revision;
    let range = json!({"sheetId": 0, "dimension": "ROWS", "startIndex": 2, "endIndex": 3});
    rig.theirs(json!({"insertDimension": {"range": range, "inheritFromBefore": false}}));
    rig.theirs(put(2, 0, "new"));
    let writes = rig.writes();
    let price = vec![set(
        "Plan",
        "B3",
        CellContent::Empty,
        CellContent::Number(5.0),
    )];
    let answer = rig.send(&rig.edit("a", &seen, price)).await.unwrap();
    assert!(matches!(answer, EditedGoogle::Moved { .. }), "{answer:?}");
    assert_eq!((rig.writes(), rig.value(2, 1)), (writes, Value::Null));
    rig.close().await;
}

/// A text such as `=1+1` is no formula, and only what the cell holds can say so.
#[tokio::test(flavor = "multi_thread")]
async fn a_review_of_a_cell_says_what_both_sides_hold() {
    let Some(rig) = Rig::letters().await else {
        return;
    };
    let seen = rig.read().await.revision;
    // That counts as a change, so the person looks once more.
    rig.google
        .in_book("budget", |book| book.after = vec![put(1, 0, "TRUE")]);
    assert_ne!(rig.read().await.revision, seen);
    let seen = rig.read().await.revision;
    let edit = rig.edit("a", &seen, vec![set("Plan", "A2", text("b"), text("=1+1"))]);
    let answer = rig.send(&edit).await.unwrap();
    let EditedGoogle::Saved { review, .. } = &answer else {
        panic!("{answer:?}");
    };
    let cell = review[0].cell.as_ref().unwrap();
    assert_eq!(cell.yours, text("=1+1"));
    assert_eq!(cell.now, Some(text("TRUE")));
    // A repeat hears the same.
    assert_eq!(rig.send(&edit).await.unwrap(), answer);
    rig.close().await;
}

/// Whatever goes with a deletion has to be what the person saw. Each of these is asked for
/// from a view that is older than what somebody else has just done.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_that_somebody_has_just_written_is_deleted_unseen() {
    let Some(rig) = Rig::letters().await else {
        return;
    };
    let plan = || "Plan".to_owned();
    let row = |rows: &str| SheetEdit::RemoveRows {
        sheet: plan(),
        rows: rows.into(),
    };
    let column = SheetEdit::RemoveColumns {
        sheet: plan(),
        columns: "A".into(),
    };
    let sheet = SheetEdit::RemoveSheet { sheet: plan() };
    let add = json!({"properties": {"sheetId": 9, "title": "Second", "index": 1,
        "gridProperties": {"rowCount": 5, "columnCount": 5}}});
    rig.theirs(json!({ "addSheet": add }));

    // A value in the row that goes, which hasn't moved.
    let seen = rig.read().await.revision;
    rig.theirs(put(1, 0, "theirs"));
    let writes = rig.writes();
    let stale = [row("2"), row("1:3"), column.clone(), sheet.clone()];
    for (at, step) in stale.into_iter().enumerate() {
        let edit = rig.edit(&format!("a{at}"), &seen, vec![step]);
        let answer = rig.send(&edit).await.unwrap();
        let EditedGoogle::Moved { why, .. } = &answer else {
            panic!("{answer:?}");
        };
        assert!(why.contains("what would be removed"), "{why}");
    }
    assert_eq!((rig.writes(), rig.rows()), (writes, 50));
    // Borders and rules go with a row too, and Google wasn't asked for those. So another row of
    // the same view goes only once the person has seen it as it is now.
    let answer = rig.send(&rig.edit("b", &seen, vec![row("3")])).await;
    assert!(matches!(answer, Ok(EditedGoogle::Moved { .. })));
    let seen = rig.read().await.revision;
    alone(
        &rig.send(&rig.edit("b", &seen, vec![row("3")]))
            .await
            .unwrap(),
    );
    assert_eq!(rig.value(1, 0), json!({"stringValue": "theirs"}));

    // A note isn't shown here, and goes with its row all the same.
    let seen = rig.read().await.revision;
    rig.google.in_book("budget", |book| {
        let cells = &mut book.sheets[0].cells;
        cells.entry((4, 2)).or_default().note = Some("don't forget");
    });
    let answer = rig.send(&rig.edit("c", &seen, vec![row("5")])).await;
    assert!(matches!(answer, Ok(EditedGoogle::Moved { .. })));

    // Somebody writes where the person hasn't looked.
    let part = rig.asked(Some("Plan"), Some("A1:B2"));
    let seen = rig.world.act("mira", &part).await.unwrap().revision;
    rig.world.server.advance(5_000);
    rig.theirs(put(0, 8, "far away"));
    let answer = rig.send(&rig.edit("d", &seen, vec![row("1")])).await;
    assert!(matches!(answer, Ok(EditedGoogle::Moved { .. })));
    // The same goes for a sheet that has more than a window shows.
    let seen = rig.world.act("mira", &part).await.unwrap().revision;
    rig.world.server.advance(5_000);
    rig.theirs(put(0, 8, "farther"));
    let answer = rig.send(&rig.edit("e", &seen, vec![sheet.clone()])).await;
    assert!(matches!(answer, Ok(EditedGoogle::Moved { .. })));

    // Another sheet has got the name of the one that the person saw. Nothing is done to it.
    let seen = rig.read().await.revision;
    let named = |id: i64, title: &str| {
        let properties = json!({"sheetId": id, "title": title});
        json!({"updateSheetProperties": {"properties": properties, "fields": "title"}})
    };
    rig.theirs(named(0, "Old plan"));
    rig.theirs(named(9, "Plan"));
    let writes = rig.writes();
    let steps = [
        sheet.clone(),
        row("1"),
        set("Plan", "C3", CellContent::Empty, text("x")),
        SheetEdit::RenameSheet {
            sheet: plan(),
            name: "Other".into(),
        },
    ];
    for (at, step) in steps.into_iter().enumerate() {
        let edit = rig.edit(&format!("f{at}"), &seen, vec![step]);
        let answer = rig.send(&edit).await.unwrap();
        assert!(matches!(answer, EditedGoogle::Moved { .. }), "{answer:?}");
    }
    assert_eq!(rig.writes(), writes);
    // Seen as it is now, it goes.
    let seen = rig.read().await.revision;
    alone(&rig.send(&rig.edit("g", &seen, vec![sheet])).await.unwrap());
    let left = rig.google.in_book("budget", |book| {
        let titles = book.sheets.iter().map(|sheet| sheet.title.clone());
        titles.collect::<Vec<_>>()
    });
    assert_eq!(left, ["Old plan"]);
    rig.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rows_are_added_once_also_when_google_s_answer_is_lost() {
    let Some(rig) = Rig::letters().await else {
        return;
    };
    // It arrived, and nobody said so.
    let seen = rig.read().await.revision;
    let edit = rig.edit("a", &seen, vec![insert_rows("2")]);
    rig.google.fault("POST", ":batchUpdate", Does::Lose);
    let answer = rig.send(&edit).await.unwrap();
    alone(&answer);
    assert_eq!(rig.send(&edit).await.unwrap(), answer);
    assert_eq!((rig.rows(), rig.writes()), (51, 1));
    // The server stopped before it could note that.
    let forget = "UPDATE google_edits SET answer = NULL";
    let pool = rig.world.server.state.pool();
    sqlx::query(forget).execute(pool).await.unwrap();
    let answer = rig.send(&edit).await.unwrap();
    assert!(
        matches!(answer, EditedGoogle::Saved { checked: false, .. }),
        "{answer:?}"
    );
    assert_eq!((rig.rows(), rig.writes()), (51, 1));

    // It didn't arrive. That is certain only after a while, and then it is sent again, here
    // on two servers.
    let seen = rig.read().await.revision;
    let edit = rig.edit("b", &seen, vec![insert_rows("2")]);
    rig.google
        .fault("POST", ":batchUpdate", Does::Fail(503, "backendError"));
    let waiting = rig.send(&edit).await.unwrap_err();
    assert_eq!(waiting.code, Code::Unavailable);
    let waiting = rig.send(&edit).await.unwrap_err();
    assert_eq!(waiting.code, Code::Unavailable);
    assert_eq!((rig.rows(), rig.writes()), (51, 2));
    rig.world.server.advance(3 * MINUTE);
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
    assert_eq!(rig.rows(), 52);
    // The first request arrives after all. Google has its number already.
    let late: Value = serde_json::from_slice(&rig.google.seen(":batchUpdate")[1].body).unwrap();
    let late = rig.google.in_book("budget", |book| book.change(&late));
    assert_eq!(late.unwrap_err(), "the ID is taken");
    assert_eq!(rig.rows(), 52);

    // Nobody hears "nothing was changed" while the first request can still arrive.
    let seen = rig.read().await.revision;
    let edit = rig.edit("c", &seen, vec![set("Plan", "A1", text("a"), text("A"))]);
    rig.google
        .fault("POST", ":batchUpdate", Does::Fail(500, "internalError"));
    assert_eq!(rig.send(&edit).await.unwrap_err().code, Code::Unavailable);
    rig.theirs(put(0, 0, "theirs"));
    assert_eq!(rig.send(&edit).await.unwrap_err().code, Code::Unavailable);
    rig.world.server.advance(3 * MINUTE);
    let answer = rig.send(&edit).await.unwrap();
    assert!(matches!(answer, EditedGoogle::Moved { .. }), "{answer:?}");

    // So long ago that a later edit has cleared the number away: nobody can say.
    let seen = rig.read().await.revision;
    let edit = rig.edit("d", &seen, vec![insert_rows("2")]);
    alone(&rig.send(&edit).await.unwrap());
    let revision = rig.read().await.revision;
    let forget = "UPDATE google_edits SET answer = NULL WHERE save_id = 'd'";
    let pool = rig.world.server.state.pool();
    sqlx::query(forget).execute(pool).await.unwrap();
    rig.world.server.advance(11 * MINUTE);
    let other = rig.edit("e", &revision, vec![insert_rows("2")]);
    alone(&rig.send(&other).await.unwrap());
    assert_eq!(rig.rows(), 54);
    let answer = rig.send(&edit).await.unwrap();
    assert!(matches!(answer, EditedGoogle::Unsure { .. }), "{answer:?}");
    assert_eq!(rig.send(&edit).await.unwrap(), answer);
    assert_eq!(rig.rows(), 54);

    // Refused for certain: nothing was done, and the next try is a new one.
    let seen = rig.read().await.revision;
    let edit = rig.edit("f", &seen, vec![insert_rows("2")]);
    let slow = Does::Limit(429, "rateLimitExceeded", 1);
    rig.google.fault("POST", ":batchUpdate", slow);
    assert_eq!(rig.send(&edit).await.unwrap_err().code, Code::Unavailable);
    alone(&rig.send(&edit).await.unwrap());
    assert_eq!(rig.rows(), 55);
    // Another change under the same name is a mistake.
    let other = rig.edit("f", &seen, vec![insert_rows("3")]);
    assert_eq!(rig.send(&other).await.unwrap_err().code, Code::Conflict);

    // A month later nothing old is sent again.
    rig.world.server.advance(31 * DAY);
    rig.world.job("files.keep").await;
    let left = "SELECT count(*) FROM google_edits";
    assert_eq!(rig.world.count(left).await, 0);
    let expired = rig.send(&edit).await.unwrap_err();
    assert_eq!(expired.code, Code::Expired);
    assert_eq!(rig.rows(), 55);
    rig.close().await;
}
