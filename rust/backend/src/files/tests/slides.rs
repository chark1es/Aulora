//! Reading and editing Google Slides, against a stand-in for the Slides API that takes a
//! change only to the revision it names.
use super::{
    drive::{OneConnection, connected, google, picks},
    live::{alone, read_again},
    *,
};
use crate::attachments::tests::world_with;
use aulora_api::{
    documents::{
        Align, Deck, Geometry, Line, ListKind, Paint, Shape, ShapeKind, SlideEdit, TextFormat,
    },
    files::{
        AddGoogle, EditGoogle, EditedGoogle, GoogleChange, GoogleContent, GoogleFile, Place,
        ReadGoogle,
    },
};
use google::{
    Does, Google,
    slides::{Element, Presentation},
};
use serde_json::{Value, json};

const MINUTE: i64 = 60 * 1000;

struct Rig {
    google: Google,
    world: World,
    deck: GoogleFile,
}

impl Rig {
    async fn new(presentation: Presentation) -> Option<Self> {
        let google = Google::start().await;
        google.create_deck("talk", "Talk", presentation);
        let world = world_with(&[("AULORA_DRIVE_ENDPOINT", google.origin.as_str())]).await?;
        use_grants(&world.server.state, std::sync::Arc::new(OneConnection));
        connected(&world).await;
        picks(&world, &["talk"]).await;
        let add = AddGoogle {
            connection: id("connection"),
            drive_file: "talk".into(),
        };
        let deck = world.act("mira", &add).await.unwrap();
        Some(Self {
            google,
            world,
            deck,
        })
    }

    /// Three slides, each with one text.
    async fn three() -> Option<Self> {
        let slides: [(&str, &[&str]); 3] = [
            ("slide_one", &["one\nuno"]),
            ("slide_two", &["two"]),
            ("slide_three", &["three"]),
        ];
        Self::new(Presentation::new(&slides)).await
    }

    fn asked(&self) -> ReadGoogle {
        ReadGoogle {
            google: self.deck.id.clone(),
            tab: None,
            range: None,
            revision: None,
            part: 0,
        }
    }

    async fn read(&self) -> GoogleContent {
        self.world.act("mira", &self.asked()).await.unwrap()
    }

    async fn revision(&self) -> String {
        self.read().await.revision
    }

    fn edit(&self, save: &str, revision: &str, steps: Vec<SlideEdit>) -> EditGoogle {
        EditGoogle {
            google: self.deck.id.clone(),
            once: once(&self.world, save),
            revision: Some(revision.into()),
            change: GoogleChange::Edit {
                tab: None,
                edits: Edits::Deck(steps),
            },
        }
    }

    async fn send(&self, edit: &EditGoogle) -> Result<EditedGoogle, Failure> {
        self.world.act("mira", edit).await
    }

    /// What a shape reads, as Google has it.
    fn text(&self, shape: &str) -> String {
        let text = |deck: &mut Presentation| deck.element(shape).unwrap().text();
        self.google.in_deck("talk", text)
    }

    fn order(&self) -> Vec<String> {
        self.google.in_deck("talk", |deck| deck.order())
    }

    /// Somebody else in Google.
    fn theirs(&self, request: Value) {
        let body = json!({"requests": [request]});
        let done = self.google.in_deck("talk", |deck| deck.change(&body));
        done.unwrap();
    }

    fn writes(&self) -> usize {
        self.google.seen(":batchUpdate").len()
    }

    /// Another server on the same database, which has seen nothing yet.
    async fn second(&self) -> crate::State {
        let own = &self.world.server.state;
        let (pool, settings) = (own.pool().clone(), own.settings().clone());
        let started = crate::start(pool, settings, crate::modules()).await;
        let (_, second) = started.unwrap();
        use_grants(&second, std::sync::Arc::new(OneConnection));
        second
    }

    async fn close(self) {
        let odd = self.google.state().violations.clone();
        assert!(odd.is_empty(), "{odd:?}");
        self.world.server.close().await;
    }
}

/// Google's request that puts a text into a shape.
fn insert(shape: &str, at: usize, text: &str) -> Value {
    json!({"insertText": {"objectId": shape, "insertionIndex": at, "text": text}})
}

fn typed(slide: usize, paragraph: usize, seen: &str, at: (usize, usize), new: &str) -> SlideEdit {
    SlideEdit::Type {
        slide,
        text: 0,
        paragraph,
        seen: seen.into(),
        start: at.0,
        end: at.1,
        new: new.into(),
    }
}

fn deck(content: &GoogleContent) -> &Deck {
    match &content.content {
        Content::Deck(deck) => deck,
        other => panic!("{other:?}"),
    }
}

fn texts(shape: &Shape) -> Vec<&str> {
    shape.paragraphs.iter().map(|it| it.text.as_str()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_google_presentation_reads_like_a_powerpoint_file() {
    let slides: [(&str, &[&str]); 2] = [
        ("slide_one", &["Titel\nZwei 🌊", ""]),
        ("slide_two", &["other"]),
    ];
    let mut presentation = Presentation::new(&slides);
    presentation.element("slide_one_0").unwrap().placeholder = Some("CENTERED_TITLE");
    let mut group = Element::of(
        "group",
        "elementGroup",
        vec![Element::shape("inside", "deep")],
    );
    group.transform = json!({"scaleX": 2, "scaleY": 2, "translateX": 5, "unit": "EMU"});
    let mut slanted = Element::of("slanted", "image", Vec::new());
    slanted.transform = json!({"scaleX": 1, "shearX": 0.5, "scaleY": 1, "unit": "EMU"});
    let table = Element::of("table", "table", Vec::new());
    presentation.slides[1]
        .elements
        .extend([group, slanted, table]);
    let Some(rig) = Rig::new(presentation).await else {
        return;
    };
    let first = rig.read().await;
    assert!(first.can_edit && first.tabs.is_empty());
    let shown = deck(&first);
    assert_eq!((shown.width, shown.height), (9_144_000, 5_143_500));
    assert_eq!((shown.layouts.len(), shown.slides.len()), (3, 2));
    let title = &shown.slides[0].shapes[0];
    assert_eq!(title.placeholder.as_deref(), Some("ctrTitle"));
    assert_eq!(
        (texts(title), title.text),
        (vec!["Titel", "Zwei 🌊"], Some(0))
    );
    let kinds: Vec<_> = shown.slides[1]
        .shapes
        .iter()
        .map(|shape| (shape.id, shape.kind, shape.grouped, shape.text))
        .collect();
    let expected = [
        (1, ShapeKind::Shape, false, Some(0)),
        (2, ShapeKind::Group, false, None),
        (3, ShapeKind::Shape, true, Some(1)),
        (4, ShapeKind::Picture, false, None),
        (5, ShapeKind::Table, false, None),
    ];
    assert_eq!(kinds, expected);
    // Where it is on the slide, and not in its group.
    let inside = shown.slides[1].shapes[2].geometry.unwrap();
    assert_eq!((inside.x, inside.width), (200_005, 6_000_000));
    assert_eq!(shown.slides[1].shapes[3].geometry, None);

    let was = title.geometry;
    let place = Geometry {
        x: 1_000_000,
        y: 2_000_000,
        width: 4_000_000,
        height: 1_000_000,
        rotation: 2_700_000,
        ..Geometry::default()
    };
    let look = TextFormat {
        bold: Some(true),
        size: Some(25),
        color: Some("0a7bff".into()),
        font: Some("DM Sans".into()),
        ..TextFormat::default()
    };
    let painted = |color: &str| Paint::Solid {
        color: color.into(),
    };
    let line = Line {
        paint: Some(painted("112233")),
        width: Some(12_700),
    };
    let steps = vec![
        // A letter that takes two of Google's units.
        typed(0, 1, "Zwei 🌊", (5, 6), "drei"),
        SlideEdit::FormatText {
            slide: 0,
            text: 0,
            paragraph: 1,
            seen: "Zwei drei".into(),
            start: 0,
            end: 4,
            format: look.clone(),
            clear: false,
        },
        SlideEdit::FormatParagraph {
            slide: 0,
            text: 0,
            paragraph: 1,
            seen: "Zwei drei".into(),
            align: Some(Align::Center),
            level: Some(1),
            list: Some(ListKind::Number),
            no_list: false,
        },
        SlideEdit::SplitParagraph {
            slide: 0,
            text: 0,
            paragraph: 0,
            seen: "Titel".into(),
            at: 3,
        },
        SlideEdit::Type {
            slide: 0,
            text: 1,
            paragraph: 0,
            seen: String::new(),
            start: 0,
            end: 0,
            new: "neu".into(),
        },
        SlideEdit::PlaceShape {
            slide: 0,
            shape: 1,
            seen: was,
            geometry: place,
        },
        SlideEdit::StyleShape {
            slide: 0,
            shape: 1,
            fill: Some(painted("fff0c8")),
            line: Some(line.clone()),
        },
    ];
    let answer = rig.send(&rig.edit("a", &first.revision, steps)).await;
    let revision = alone(&answer.unwrap());
    let now = rig.read().await;
    assert_eq!(now.revision, revision);
    let shapes = &deck(&now).slides[0].shapes;
    assert_eq!(texts(&shapes[0]), ["Tit", "el", "Zwei drei"]);
    assert_eq!(texts(&shapes[1]), ["neu"]);
    let last = &shapes[0].paragraphs[2];
    assert_eq!((last.runs[0].start, last.runs[0].end), (0, 4));
    assert_eq!(last.runs[0].format, look);
    assert_eq!((last.list, last.level), (Some(ListKind::Number), 1));
    assert_eq!(last.align, Some(Align::Center));
    assert_eq!(shapes[0].paragraphs[1].list, None);
    assert_eq!(shapes[0].geometry, Some(place));
    assert_eq!(shapes[0].fill, Some(painted("fff0c8")));
    assert_eq!(shapes[0].line, line);
    // What nobody asked about is as it was.
    let animations = |deck: &mut Presentation| deck.slides[0].animations;
    assert_eq!(rig.google.in_deck("talk", animations), 1);

    // Out of the list again, and without paint.
    let steps = vec![
        SlideEdit::FormatParagraph {
            slide: 0,
            text: 0,
            paragraph: 2,
            seen: "Zwei drei".into(),
            align: None,
            level: None,
            list: None,
            no_list: true,
        },
        SlideEdit::StyleShape {
            slide: 0,
            shape: 1,
            fill: Some(Paint::None),
            line: None,
        },
    ];
    let answer = rig.send(&rig.edit("b", &revision, steps)).await;
    let revision = alone(&answer.unwrap());
    let now = rig.read().await;
    let shape = &deck(&now).slides[0].shapes[0];
    assert_eq!(
        (shape.paragraphs[2].list, shape.paragraphs[2].level),
        (None, 0)
    );
    assert_eq!(shape.fill, Some(Paint::None));

    // Refused before Google hears of it, and as a whole.
    let writes = rig.writes();
    let shapes = deck(&now).slides[1].shapes.clone();
    let shift = |shape: usize, width: i64| {
        let seen = shapes[shape].geometry;
        let mut geometry = seen.unwrap_or_default();
        (geometry.x, geometry.width) = (geometry.x + 9, geometry.width + width);
        SlideEdit::PlaceShape {
            slide: 1,
            shape: shapes[shape].id,
            seen,
            geometry,
        }
    };
    let color = |shape: u32, color: &str| SlideEdit::StyleShape {
        slide: 1,
        shape,
        fill: Some(painted(color)),
        line: None,
    };
    for (at, step) in [
        shift(2, 0),
        shift(3, 0),
        shift(4, 9),
        color(4, "ffffff"),
        color(1, "white"),
        color(9, "ffffff"),
        typed(1, 0, "another", (0, 0), "x"),
        typed(1, 0, "other", (0, 0), "\u{7}"),
        typed(2, 0, "", (0, 0), "x"),
        // There are only two.
        SlideEdit::RemoveSlide { seen: 3, slide: 0 },
    ]
    .into_iter()
    .enumerate()
    {
        let steps = vec![typed(1, 0, "other", (0, 0), ""), step.clone()];
        let edit = rig.edit(&format!("w{at}"), &revision, steps);
        let refused = rig.send(&edit).await.unwrap_err();
        assert_eq!(refused.code, Code::Invalid, "{step:?}");
    }
    assert_eq!(rig.writes(), writes);

    // Whoever may only read in Google reads here too, and nobody else does.
    let edit = rig.edit("c", &revision, vec![typed(1, 0, "other", (0, 0), "x")]);
    for other in ["theo", "owner"] {
        let read = rig.world.act(other, &rig.asked()).await;
        assert_eq!(read.unwrap_err().code, Code::NotFound);
        let refused = rig.world.act(other, &edit).await;
        assert_eq!(refused.unwrap_err().code, Code::NotFound);
    }
    rig.google.in_deck("talk", |deck| deck.read_only = true);
    let now = rig.read().await;
    assert!(!now.can_edit);
    let edit = rig.edit("d", &now.revision, vec![typed(1, 0, "other", (0, 0), "x")]);
    assert_eq!(rig.send(&edit).await.unwrap_err().code, Code::Denied);
    assert_eq!(rig.text("slide_two_0"), "other");
    let odd = rig.google.state().refusals.clone();
    assert!(odd.is_empty(), "{odd:?}");
    rig.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn slides_are_added_copied_moved_and_removed() {
    let Some(rig) = Rig::three().await else {
        return;
    };
    let seen = rig.revision().await;
    let steps = vec![
        SlideEdit::MoveSlide {
            seen: 3,
            from: 0,
            to: 2,
        },
        SlideEdit::MoveSlide {
            seen: 3,
            from: 1,
            to: 0,
        },
        SlideEdit::DuplicateSlide { seen: 3, slide: 2 },
        SlideEdit::AddSlide {
            seen: 4,
            at: 1,
            layout: 1,
        },
        SlideEdit::RemoveSlide { seen: 5, slide: 2 },
        typed(2, 0, "one", (0, 3), "eins"),
    ];
    let answer = rig.send(&rig.edit("a", &seen, steps)).await;
    let revision = alone(&answer.unwrap());
    let order = rig.order();
    assert_eq!(order.len(), 4, "{order:?}");
    assert_eq!(
        (order[0].as_str(), order[2].as_str()),
        ("slide_three", "slide_one")
    );
    assert!(order[1].starts_with("aulora-") && order[3].starts_with("aulora-"));
    assert_eq!(rig.text("slide_one_0"), "eins\nuno");
    // The copy was made before that.
    let now = rig.read().await;
    assert_eq!(texts(&deck(&now).slides[3].shapes[0]), ["one", "uno"]);
    assert_eq!(deck(&now).slides[1].layout, Some(1));

    let writes = rig.writes();
    let add = |at, layout| SlideEdit::AddSlide {
        seen: 4,
        at,
        layout,
    };
    let into = |slide| typed(slide, 0, "", (0, 0), "x");
    for (at, steps) in [
        // Of another design, past the end, and unknown.
        vec![add(1, 2)],
        vec![add(5, 1)],
        vec![add(1, 3)],
        // Nobody knows yet what is on it.
        vec![add(1, 1), into(1)],
        vec![SlideEdit::MoveSlide {
            seen: 3,
            from: 0,
            to: 1,
        }],
        vec![SlideEdit::MoveSlide {
            seen: 4,
            from: 0,
            to: 4,
        }],
    ]
    .into_iter()
    .enumerate()
    {
        let edit = rig.edit(&format!("w{at}"), &revision, steps);
        let refused = rig.send(&edit).await.unwrap_err();
        assert_eq!(refused.code, Code::Invalid, "{at}");
    }
    assert_eq!(rig.writes(), writes);
    let odd = rig.google.state().refusals.clone();
    assert!(odd.is_empty(), "{odd:?}");
    rig.close().await;
}

/// A step that fits, on what is shown now.
fn any_step(dice: &mut impl FnMut(usize) -> usize, shown: &Deck) -> SlideEdit {
    let count = shown.slides.len();
    let slide = dice(count);
    let shapes: Vec<&Shape> = shown.slides[slide]
        .shapes
        .iter()
        .filter(|shape| shape.text.is_some())
        .collect();
    let shape = shapes[dice(shapes.len())];
    let text = shape.text.unwrap();
    let paragraph = dice(shape.paragraphs.len());
    let seen = shape.paragraphs[paragraph].text.clone();
    let letters = seen.chars().count();
    let (a, b) = (dice(letters + 1), dice(letters + 1));
    let (start, end) = (a.min(b), a.max(b));
    let words = ["", "x", "über", "🌊🌊", "\ta", "b\nc", "漢字"];
    match dice(14) {
        0 | 1 => SlideEdit::SplitParagraph {
            slide,
            text,
            paragraph,
            seen,
            at: start,
        },
        2 | 3 => SlideEdit::JoinParagraphs {
            slide,
            text,
            paragraph,
            seen,
        },
        4 => SlideEdit::MoveSlide {
            seen: count,
            from: slide,
            to: dice(count),
        },
        5 if count < 6 => SlideEdit::DuplicateSlide { seen: count, slide },
        6 if count < 6 => SlideEdit::AddSlide {
            seen: count,
            at: dice(count + 1),
            layout: dice(3),
        },
        7 => SlideEdit::RemoveSlide { seen: count, slide },
        8 => {
            let mut geometry = shape.geometry.unwrap();
            geometry.x += dice(1000) as i64;
            geometry.width += dice(1000) as i64;
            geometry.rotation = 60_000 * dice(360) as i64;
            geometry.flip_vertical = dice(2) == 0;
            SlideEdit::PlaceShape {
                slide,
                shape: shape.id,
                seen: shape.geometry,
                geometry,
            }
        }
        9 => SlideEdit::FormatText {
            slide,
            text,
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
        10 | 11 => SlideEdit::FormatParagraph {
            slide,
            text,
            paragraph,
            seen,
            align: (dice(2) == 0).then_some(Align::Right),
            level: (dice(2) == 0).then(|| dice(4) as u8),
            list: (dice(3) > 0)
                .then(|| [ListKind::Bullet, ListKind::Number, ListKind::Check][dice(3)]),
            no_list: dice(3) == 0,
        },
        _ => SlideEdit::Type {
            slide,
            text,
            paragraph,
            seen,
            start,
            end,
            new: words[dice(words.len())].into(),
        },
    }
}

/// The planner keeps its own books of Google's places. Here they are compared with a
/// presentation that is kept in another way, step after step.
#[tokio::test(flavor = "multi_thread")]
async fn every_step_on_a_slide_lands_where_it_was_meant() {
    let slides: [(&str, &[&str]); 2] = [
        ("slide_one", &["Eins 🌊\n\nDrei", ""]),
        ("slide_two", &["a"]),
    ];
    let Some(rig) = Rig::new(Presentation::new(&slides)).await else {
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
        let content = rig.read().await;
        let step = any_step(&mut dice, deck(&content));
        let before = content.revision.clone();
        let edit = rig.edit(&format!("r{round}"), &before, vec![step.clone()]);
        match rig.send(&edit).await {
            Ok(answer) => {
                alone(&answer);
                made += 1;
                let shown = rig.read().await;
                if let SlideEdit::PlaceShape {
                    slide,
                    shape,
                    geometry,
                    ..
                } = &step
                {
                    let found = &deck(&shown).slides[*slide].shapes[*shape as usize - 1];
                    let found = found.geometry.unwrap();
                    assert!((found.x - geometry.x).abs() < 3, "{found:?} {geometry:?}");
                    assert!(
                        (found.width - geometry.width).abs() < 3,
                        "{found:?} {geometry:?}"
                    );
                }
            }
            // Only what the planner itself refuses, such as the last slide.
            Err(why) => {
                assert_eq!(why.code, Code::Invalid, "{round}: {step:?}: {why:?}");
                assert_eq!(rig.revision().await, before);
                refused += 1;
            }
        }
        let odd = rig.google.state().refusals.clone();
        assert!(odd.is_empty(), "{round}: {step:?}: {odd:?}");
    }
    assert!(made > 150 && refused > 5, "{made} made, {refused} refused");
    rig.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn others_who_change_a_presentation_lose_nothing() {
    let Some(rig) = Rig::three().await else {
        return;
    };
    let merged = |answer: &EditedGoogle| match answer {
        EditedGoogle::Saved {
            merged,
            checked: true,
            review,
            ..
        } => (*merged, review.clone()),
        other => panic!("{other:?}"),
    };
    // Somebody moved the slide and wrote elsewhere in the same text. It is found again.
    let seen = rig.revision().await;
    let slide = json!({"slideObjectIds": ["slide_one"], "insertionIndex": 3});
    rig.theirs(json!({"updateSlidesPosition": slide}));
    rig.theirs(insert("slide_one_0", 0, "new\n"));
    let edit = rig.edit("a", &seen, vec![typed(0, 1, "uno", (0, 3), "eins")]);
    let answer = rig.send(&edit).await.unwrap();
    assert_eq!(merged(&answer), (true, Vec::new()));
    assert_eq!(rig.text("slide_one_0"), "new\none\neins");
    assert_eq!(rig.writes(), 1);

    // Somebody writes in the very moment, and Google refuses the first try.
    let seen = rig.revision().await;
    rig.google.in_deck("talk", |deck| {
        deck.first = vec![insert("slide_two_0", 3, "!")]
    });
    let edit = rig.edit("b", &seen, vec![typed(1, 0, "three", (0, 5), "drei")]);
    let answer = rig.send(&edit).await.unwrap();
    assert_eq!(merged(&answer), (true, Vec::new()));
    assert_eq!(
        (rig.text("slide_three_0"), rig.writes()),
        ("drei".into(), 3)
    );
    assert_eq!(rig.text("slide_two_0"), "two!");

    // The same words: nothing is written, and the same save can be used again.
    let seen = rig.revision().await;
    rig.theirs(insert("slide_three_0", 4, "?"));
    let edit = rig.edit("c", &seen, vec![typed(1, 0, "drei", (0, 0), "x")]);
    let answer = rig.send(&edit).await.unwrap();
    assert!(matches!(answer, EditedGoogle::Moved { .. }), "{answer:?}");
    // Nor is a slide removed that somebody has just changed.
    let gone = vec![SlideEdit::RemoveSlide { seen: 3, slide: 1 }];
    let answer = rig.send(&rig.edit("d", &seen, gone)).await.unwrap();
    assert!(matches!(answer, EditedGoogle::Moved { .. }), "{answer:?}");
    assert_eq!(
        (rig.text("slide_three_0"), rig.writes()),
        ("drei?".into(), 3)
    );
    let seen = rig.revision().await;
    let edit = rig.edit("c", &seen, vec![typed(1, 0, "drei?", (0, 0), "x")]);
    alone(&rig.send(&edit).await.unwrap());

    // Right after it, before the server has looked: theirs stays, and the person hears it.
    let seen = rig.revision().await;
    rig.google.in_deck("talk", |deck| {
        deck.after = vec![insert("slide_two_0", 0, "so ")]
    });
    let edit = rig.edit("e", &seen, vec![typed(0, 0, "two!", (0, 4), "typed")]);
    let answer = rig.send(&edit).await.unwrap();
    let (true, review) = merged(&answer) else {
        panic!("{answer:?}");
    };
    assert_eq!(review.len(), 1);
    assert_eq!(review[0].yours, "typed");
    assert_eq!(review[0].now.as_deref(), Some("so typed"));
    let place = Place::Text {
        slide: 0,
        text: 0,
        paragraph: 0,
    };
    assert_eq!(review[0].at, Some(place));
    // A repeat hears the same, and what was typed isn't readable in the database.
    assert_eq!(rig.send(&edit).await.unwrap(), answer);
    let plain = "SELECT count(*) FROM google_edits WHERE answer LIKE '%typed%'";
    assert_eq!(rig.world.count(plain).await, 0);

    // Half an hour later the server has forgotten what they saw, unless it is still there.
    let seen = rig.revision().await;
    rig.world.server.advance(31 * MINUTE);
    let late = rig.edit("f", &seen, vec![typed(0, 0, "so typed", (0, 3), "")]);
    let seen = alone(&rig.send(&late).await.unwrap());
    rig.theirs(insert("slide_two_0", 0, "y"));
    rig.world.server.advance(31 * MINUTE);
    let late = rig.edit("g", &seen, vec![typed(1, 0, "xdrei?", (0, 0), "x")]);
    let answer = rig.send(&late).await.unwrap();
    assert!(matches!(answer, EditedGoogle::Moved { .. }), "{answer:?}");
    rig.close().await;
}

/// Letters that are typed over go with their look, and the text says nothing of that.
#[tokio::test(flavor = "multi_thread")]
async fn a_look_that_somebody_has_just_given_is_not_typed_over() {
    let Some(rig) = Rig::three().await else {
        return;
    };
    let bold = |shape: &str| {
        let range = json!({"type": "FIXED_RANGE", "startIndex": 0, "endIndex": 3});
        json!({"updateTextStyle": {"objectId": shape, "textRange": range,
            "style": {"bold": true}, "fields": "bold"}})
    };
    let moved = |answer: Result<EditedGoogle, Failure>| {
        let answer = answer.unwrap();
        assert!(matches!(answer, EditedGoogle::Moved { .. }), "{answer:?}");
    };
    let merged = |answer: Result<EditedGoogle, Failure>| match answer.unwrap() {
        EditedGoogle::Saved { merged: true, .. } => {}
        other => panic!("{other:?}"),
    };
    let seen = rig.revision().await;
    rig.theirs(bold("slide_three_0"));
    let writes = rig.writes();
    for (save, new) in [("a", "drei"), ("b", "")] {
        let edit = rig.edit(save, &seen, vec![typed(2, 0, "three", (0, 5), new)]);
        moved(rig.send(&edit).await);
    }
    assert_eq!(rig.writes(), writes);
    // Others of the same text, and new ones, take nothing away.
    let steps = vec![
        typed(2, 0, "three", (3, 5), "e"),
        typed(2, 0, "thre", (4, 4), "!"),
    ];
    merged(rig.send(&rig.edit("c", &seen, steps)).await);
    assert_eq!(rig.text("slide_three_0"), "thre!");

    // Right after a save. What waits behind it goes on from there, so the person hears of it.
    let seen = rig.revision().await;
    rig.google
        .in_deck("talk", |deck| deck.after = vec![bold("slide_two_0")]);
    let edit = rig.edit("d", &seen, vec![typed(0, 0, "one", (0, 3), "eins")]);
    merged(rig.send(&edit).await);
    rig.close().await;
}

/// Colours of the theme, what shines through and dashes aren't shown here, and go all the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_look_that_is_not_shown_here_is_compared_all_the_same() {
    let Some(rig) = Rig::three().await else {
        return;
    };
    let theme = |name: &str, alpha: f64| json!({"solidFill": {"color": {"themeColor": name}, "alpha": alpha}});
    let filled = |shape: &str, name: &str, alpha: f64| {
        let looks = json!({"shapeBackgroundFill": theme(name, alpha)});
        json!({"updateShapeProperties": {"objectId": shape, "shapeProperties": looks,
            "fields": "shapeBackgroundFill"}})
    };
    let inked = |shape: &str, name: &str| {
        let range = json!({"type": "FIXED_RANGE", "startIndex": 0, "endIndex": 3});
        let ink = json!({"foregroundColor": {"opaqueColor": {"themeColor": name}}});
        json!({"updateTextStyle": {"objectId": shape, "textRange": range, "style": ink,
            "fields": "foregroundColor"}})
    };
    let edged = |shape: &str, points: f64| {
        let looks = json!({"outline": {"outlineFill": theme("ACCENT1", 1.0),
            "weight": {"magnitude": points, "unit": "PT"}}});
        json!({"updateShapeProperties": {"objectId": shape, "shapeProperties": looks,
            "fields": "outline"}})
    };
    rig.theirs(filled("slide_two_0", "ACCENT1", 1.0));
    rig.theirs(edged("slide_two_0", 1.0));
    rig.theirs(inked("slide_three_0", "ACCENT1"));
    let painted = |color: &str| Paint::Solid {
        color: color.into(),
    };
    let paint = |fill: Option<&str>, width: Option<u32>| SlideEdit::StyleShape {
        slide: 1,
        shape: 1,
        fill: fill.map(painted),
        line: width.map(|width| Line {
            paint: None,
            width: Some(width),
        }),
    };
    let writes = rig.writes();
    let over = || typed(2, 0, "three", (0, 3), "x");
    for (at, (change, step)) in [
        (
            filled("slide_two_0", "ACCENT2", 1.0),
            paint(Some("ff0000"), None),
        ),
        (
            filled("slide_two_0", "ACCENT2", 0.5),
            paint(Some("ff0000"), None),
        ),
        (
            filled("slide_two_0", "ACCENT2", 0.2),
            paint(Some("ff0000"), None),
        ),
        (edged("slide_two_0", 3.0), paint(None, Some(25_400))),
        (inked("slide_three_0", "ACCENT2"), over()),
    ]
    .into_iter()
    .enumerate()
    {
        let seen = rig.revision().await;
        rig.theirs(change);
        let answer = rig
            .send(&rig.edit(&format!("a{at}"), &seen, vec![step]))
            .await;
        let answer = answer.unwrap();
        assert!(
            matches!(answer, EditedGoogle::Moved { .. }),
            "{at}: {answer:?}"
        );
    }
    assert_eq!(rig.writes(), writes);

    // The outline becomes thick right after a save. What waits behind it goes nowhere from there.
    let seen = rig.revision().await;
    rig.google
        .in_deck("talk", |deck| deck.after = vec![edged("slide_two_0", 5.0)]);
    let red = rig.edit("b", &seen, vec![paint(Some("ff0000"), None)]);
    let (revision, _) = read_again(&rig.send(&red).await.unwrap());
    let thin = rig.edit("c", &revision, vec![paint(None, Some(25_400))]);
    let answer = rig.send(&thin).await.unwrap();
    assert!(matches!(answer, EditedGoogle::Moved { .. }), "{answer:?}");
    // Without anybody else, it goes on.
    let seen = rig.revision().await;
    let thin = rig.edit("c", &seen, vec![paint(None, Some(25_400))]);
    let seen = alone(&rig.send(&thin).await.unwrap());
    let blue = rig.edit("d", &seen, vec![paint(Some("0000ff"), None)]);
    alone(&rig.send(&blue).await.unwrap());
    rig.close().await;
}

/// A client is told only that a slide has notes, or that a picture is there. What they are
/// goes with the slide all the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_slide_goes_only_if_all_of_it_is_what_the_person_saw() {
    let Some(rig) = Rig::three().await else {
        return;
    };
    let picture = |size: f64| {
        let mut picture = Element::of("picture", "image", Vec::new());
        picture.size = (size, size);
        picture
    };
    rig.google.in_deck("talk", |deck| {
        deck.slides[1].notes = "Greet them";
        deck.slides[2].elements.push(picture(1000.0));
    });
    let elsewhere = |rig: &Rig| rig.theirs(insert("slide_one_0", 0, "x"));
    elsewhere(&rig);
    let gone = |slide: usize| vec![SlideEdit::RemoveSlide { seen: 3, slide }];
    let seen = rig.revision().await;
    // It had notes before, and it has notes now.
    rig.google
        .in_deck("talk", |deck| deck.slides[1].notes = "Greet the guests");
    elsewhere(&rig);
    let answer = rig.send(&rig.edit("a", &seen, gone(1))).await.unwrap();
    let EditedGoogle::Moved { why, .. } = &answer else {
        panic!("{answer:?}");
    };
    assert!(why.contains("what would be removed"), "{why}");

    // Another picture in the same place.
    let seen = rig.revision().await;
    rig.google.in_deck("talk", |deck| {
        deck.slides[2].elements.pop();
        let mut other = picture(1000.0);
        other.looks.insert("transparency".into(), json!(0.5));
        deck.slides[2].elements.push(other);
    });
    elsewhere(&rig);
    let answer = rig.send(&rig.edit("b", &seen, gone(2))).await.unwrap();
    assert!(matches!(answer, EditedGoogle::Moved { .. }), "{answer:?}");
    assert_eq!((rig.order().len(), rig.writes()), (3, 0));

    // Changes elsewhere don't keep it.
    let seen = rig.revision().await;
    elsewhere(&rig);
    let answer = rig.send(&rig.edit("c", &seen, gone(1))).await.unwrap();
    assert!(matches!(answer, EditedGoogle::Saved { .. }), "{answer:?}");
    assert_eq!(rig.order(), ["slide_one", "slide_three"]);
    rig.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slide_is_edited_once_also_when_google_s_answer_is_lost() {
    let Some(rig) = Rig::three().await else {
        return;
    };
    let lost = Does::Fail(503, "backendError");
    // It arrived, and nobody said so.
    let seen = rig.revision().await;
    let edit = rig.edit("a", &seen, vec![typed(1, 0, "two", (3, 3), "!")]);
    rig.google.fault("POST", ":batchUpdate", Does::Lose);
    let answer = rig.send(&edit).await.unwrap();
    read_again(&answer);
    assert_eq!(rig.send(&edit).await.unwrap(), answer);
    assert_eq!((rig.text("slide_two_0"), rig.writes()), ("two!".into(), 1));

    // It didn't arrive. It can be sent again at once, here on two servers.
    let seen = rig.revision().await;
    let edit = rig.edit("b", &seen, vec![typed(1, 0, "two!", (4, 4), "!")]);
    rig.google.fault("POST", ":batchUpdate", lost.clone());
    let waiting = rig.send(&edit).await.unwrap_err();
    assert_eq!((waiting.code, rig.writes()), (Code::Unavailable, 2));
    let second = rig.second().await;
    let (caller, _) = rig.world.server.sign_in("mira").await;
    let there = super::super::act::Act::act(edit.clone(), &second, &caller);
    let (one, two, three) = tokio::join!(rig.send(&edit), rig.send(&edit), there);
    let done = [one.is_ok(), two.is_ok(), three.is_ok()];
    assert!(done.contains(&true), "{one:?} {two:?}");
    assert_eq!(rig.text("slide_two_0"), "two!!");
    // The first request arrives after all, and is too late.
    let late: Value = serde_json::from_slice(&rig.google.seen(":batchUpdate")[1].body).unwrap();
    let late = rig.google.in_deck("talk", |deck| deck.change(&late));
    assert_eq!(late.unwrap_err(), "not the latest revision");

    // It didn't arrive, and somebody has written elsewhere: it can't any more. So it is made
    // anew.
    let seen = rig.revision().await;
    let edit = rig.edit("c", &seen, vec![typed(1, 0, "two!!", (0, 0), "?")]);
    rig.google.fault("POST", ":batchUpdate", lost.clone());
    assert!(rig.send(&edit).await.is_err());
    rig.theirs(insert("slide_one_0", 0, "x"));
    let answer = rig.send(&edit).await.unwrap();
    assert!(
        matches!(answer, EditedGoogle::Saved { merged: true, .. }),
        "{answer:?}"
    );
    assert_eq!(rig.text("slide_two_0"), "?two!!");

    // Somebody has written in the same text. Nobody can say, so nothing is sent.
    let seen = rig.revision().await;
    let edit = rig.edit("d", &seen, vec![typed(1, 0, "?two!!", (0, 1), "")]);
    rig.google.fault("POST", ":batchUpdate", lost.clone());
    assert!(rig.send(&edit).await.is_err());
    rig.theirs(insert("slide_two_0", 6, "z"));
    let writes = rig.writes();
    // Not said before the other request must have come to an end.
    assert_eq!(rig.send(&edit).await.unwrap_err().code, Code::Unavailable);
    rig.world.server.advance(3 * MINUTE);
    let answer = rig.send(&edit).await.unwrap();
    assert!(matches!(answer, EditedGoogle::Unsure { .. }), "{answer:?}");
    assert_eq!(rig.send(&edit).await.unwrap(), answer);
    assert_eq!(
        (rig.text("slide_two_0"), rig.writes()),
        ("?two!!z".into(), writes)
    );

    // A new slide says by its name whose it is, also to a server that has seen nothing.
    let seen = rig.revision().await;
    let add = SlideEdit::AddSlide {
        seen: 3,
        at: 3,
        layout: 0,
    };
    let edit = rig.edit("e", &seen, vec![add]);
    alone(&rig.send(&edit).await.unwrap());
    let forget = "UPDATE google_edits SET answer = NULL WHERE save_id = 'e'";
    let pool = rig.world.server.state.pool();
    sqlx::query(forget).execute(pool).await.unwrap();
    rig.theirs(insert("slide_one_0", 0, "x"));
    let third = rig.second().await;
    let again = super::super::act::Act::act(edit.clone(), &third, &caller).await;
    let again = again.map_err(|e| e.into_failure()).unwrap();
    assert!(
        matches!(again, EditedGoogle::Saved { checked: false, .. }),
        "{again:?}"
    );
    assert_eq!(rig.order().len(), 4);

    // Refused for certain: nothing was done, and the next try is a new one.
    let seen = rig.revision().await;
    let edit = rig.edit("f", &seen, vec![typed(1, 0, "?two!!z", (6, 7), "")]);
    let slow = Does::Limit(429, "rateLimitExceeded", 1);
    rig.google.fault("POST", ":batchUpdate", slow);
    assert_eq!(rig.send(&edit).await.unwrap_err().code, Code::Unavailable);
    alone(&rig.send(&edit).await.unwrap());
    assert_eq!(rig.text("slide_two_0"), "?two!!");

    // A month later nothing old is sent again.
    rig.world.server.advance(31 * DAY);
    rig.world.job("files.keep").await;
    let left = "SELECT count(*) FROM google_edits";
    assert_eq!(rig.world.count(left).await, 0);
    let expired = rig.send(&edit).await.unwrap_err();
    assert_eq!(expired.code, Code::Expired);
    rig.close().await;
}
