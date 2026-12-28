//! What a document, a presentation or a table holds. The server reads it out of the file. It is
//! a part of its own, because most of what someone opens is a picture or a text.
use aulora_api::{
    Id,
    documents::{Block, Content, Deck, ListKind, Run, Shape, ShapeKind, TextFormat, Word},
    files::{Action, GoogleView, View as Ask, ViewGoogle, Viewed},
};
use aulora_client_edit::{
    format::{Marks, given},
    look::{MOST_COLUMNS, MOST_ROWS, Table, TableCell, letters, name_of, tables},
};
use aulora_client_files::view::Reading;
use aulora_web_shell::{Shell, pause};
use aulora_web_ui::{For, Grid, GridCell, Show};
use leptos::{prelude::*, task::spawn_local};
use serde::{Serialize, de::DeserializeOwned};
use std::{sync::Arc, time::Duration};

/// So many pieces of a document are drawn, and as many more on demand.
const PIECES: usize = 1_000;
/// How often a server that is busy is asked again for the same.
const TRIES: u32 = 5;
const ODD: &str = "The server's answer doesn't fit this file. Try again.";
const BUSY: &str = "Somebody changes this document all the time. Try again later.";
const NOT_HERE: &str = "Something that isn’t shown here";

/// Whose content it is.
#[derive(Clone, Copy)]
pub enum Source {
    File(StoredValue<Id>),
    /// A document that stays in Google Drive. Google writes it as an Office file for this.
    Google(StoredValue<Id>),
}

/// What the part shows. It is in the context.
#[derive(Clone, Copy)]
pub struct Reads {
    pub of: Source,
    /// Of a document of Google, when it changed last.
    pub revision: Memo<Option<i64>>,
    /// Which version is on screen. It can be an older one while the newest is loaded, or if it
    /// can't be.
    pub seen: RwSignal<Option<i64>>,
}

/// What is there to draw.
enum Held {
    Word(Word),
    Deck(Deck),
    Tables(Vec<Table>),
    /// A table whose quotes don't match is only text.
    Text(String),
}

impl Held {
    fn new(content: Content) -> Option<Self> {
        Some(match content {
            Content::Word(word) => Self::Word(word),
            Content::Deck(deck) => Self::Deck(deck),
            Content::Text(text) => Self::Text(text.text.concat()),
            Content::Workbook(_) | Content::Grid(_) => Self::Tables(tables(&content)),
            Content::Pdf(_) | Content::Picture(_) => return None,
        })
    }

    fn pieces(&self) -> usize {
        match self {
            Self::Word(word) => word.blocks.len(),
            Self::Deck(deck) => deck.slides.len(),
            Self::Tables(_) | Self::Text(_) => 1,
        }
    }
}

#[derive(Clone, Copy)]
struct Paper {
    shell: Shell,
    of: Source,
    seen: RwSignal<Option<i64>>,
    /// It stays until a newer version is here as a whole.
    held: RwSignal<Option<Arc<Held>>>,
    /// Changes with what is held.
    version: RwSignal<u32>,
    /// Parts that are here, and all of them once that is known.
    progress: RwSignal<(usize, Option<usize>)>,
    problem: RwSignal<Option<String>>,
    /// An answer to an older question doesn't count.
    round: StoredValue<u32>,
}

/// Why there is nothing to show. `None` if nobody waits for it any more.
type Failed = Option<String>;

impl Paper {
    /// Asks for one part, and again while the server is busy.
    async fn part<T: DeserializeOwned>(
        self,
        own: u32,
        path: &str,
        question: &impl Serialize,
    ) -> Result<T, Failed> {
        let mut tries = 0;
        loop {
            let answer = self.shell.http().call(path, question).await;
            if self.round.try_get_value() != Some(own) {
                return Err(None);
            }
            tries += 1;
            let failure = match answer {
                Ok(part) => return Ok(part),
                Err(failure) => failure,
            };
            let Some(wait) = failure.retry_after_ms.filter(|_| tries < TRIES) else {
                return Err(Some(failure.message));
            };
            pause(Duration::from_millis(wait.clamp(500, 10_000))).await;
        }
    }

    async fn file(self, own: u32, file: Id, revision: i64) -> Result<Option<Content>, Failed> {
        let mut reading = Reading::new(file, revision);
        while let Some(part) = reading.next() {
            let part: Viewed = self.part(own, Ask::PATH, &part).await?;
            reading.take(part).map_err(|_| Some(ODD.to_owned()))?;
            self.progress.set(reading.progress());
        }
        Ok(reading.finish())
    }

    /// It can change while it is read. Then what was read belongs to nothing any more.
    async fn google(self, own: u32, google: Id) -> Result<Option<Content>, Failed> {
        for _ in 0..TRIES {
            let mut all: Option<(i64, usize, Content)> = None;
            let mut part = 0;
            loop {
                let question = ViewGoogle {
                    google: google.clone(),
                    modified_at: all.as_ref().map(|all| all.0),
                    part,
                };
                let next: GoogleView = self.part(own, ViewGoogle::PATH, &question).await?;
                match &mut all {
                    None => all = Some((next.modified_at, next.parts, next.content)),
                    Some((modified, ..)) if *modified != next.modified_at => break,
                    Some((.., content)) => {
                        if !content.join(next.content) {
                            return Err(Some(ODD.into()));
                        }
                    }
                }
                part += 1;
                let parts = all.as_ref().map_or(0, |all| all.1);
                self.progress.set((part, Some(parts)));
                if part >= parts {
                    return Ok(all.map(|all| all.2));
                }
            }
        }
        Err(Some(BUSY.into()))
    }

    fn read(self, revision: i64) {
        self.round.update_value(|round| *round += 1);
        let own = self.round.get_value();
        self.problem.set(None);
        self.progress.set((0, None));
        spawn_local(async move {
            let found = match self.of {
                Source::File(file) => self.file(own, file.get_value(), revision).await,
                Source::Google(google) => self.google(own, google.get_value()).await,
            };
            let content = match found {
                Ok(content) => content,
                Err(Some(why)) => return self.problem.set(Some(why)),
                Err(None) => return,
            };
            match content.and_then(Held::new) {
                Some(held) => {
                    self.held.set(Some(Arc::new(held)));
                    self.seen.set(Some(revision));
                    self.version.update(|version| *version += 1);
                }
                None => self.problem.set(Some(ODD.into())),
            }
        });
    }
}

/// Draws the file that is in the context.
pub fn paper(shell: Shell) -> AnyView {
    let Some(Reads { of, revision, seen }) = use_context() else {
        return ().into_any();
    };
    let paper = Paper {
        shell,
        of,
        seen,
        held: RwSignal::new(None),
        version: RwSignal::new(0),
        progress: RwSignal::new((0, None)),
        problem: RwSignal::new(None),
        round: StoredValue::new(0),
    };
    on_cleanup(move || {
        seen.try_set(None);
    });
    Effect::new(move |_| {
        if let Some(revision) = revision.get() {
            paper.read(revision);
        }
    });
    let again = move |_| {
        if let Some(revision) = revision.get_untracked() {
            paper.read(revision);
        }
    };
    let waits = move || {
        let first = paper.held.with(Option::is_none) && paper.problem.with(Option::is_none);
        first.then(|| match paper.progress.get() {
            (got, Some(all)) if all > 1 => format!("Loading… {got} of {all} parts"),
            _ => "Loading…".into(),
        })
    };
    // A table is drawn once, and then it only gets other cells. So whoever reads it stays at
    // their sheet and their place when someone saves the file.
    let drawing = Memo::new(move |_| {
        let version = paper.version.get();
        paper.held.with(|held| {
            let is_table = matches!(held.as_deref()?, Held::Tables(_));
            Some(if is_table { 0 } else { version })
        })
    });
    let most = RwSignal::new(PIECES);
    let drawn = move || {
        drawing.get()?;
        let held = paper.held.get_untracked()?;
        Some(match &*held {
            Held::Tables(_) => sheets(paper),
            Held::Text(text) => view! {
                <pre class="source" tabindex="0" role="group" aria-label="Text of the file">
                    {text.clone()}
                </pre>
            }
            .into_any(),
            Held::Word(_) | Held::Deck(_) => pieces(held, most),
        })
    };
    view! {
        {move || waits().map(|text| view! { <p class="hint" role="status">{text}</p> })}
        {move || {
            paper.problem.get().map(|text| {
                view! {
                    <div class="actions">
                        <p class="problem" role="alert">{text}</p>
                        <button class="button" type="button" on:click=again>
                            "Try again"
                        </button>
                    </div>
                }
            })
        }}
        {drawn}
    }
    .into_any()
}

// Documents and presentations.

/// A document or a presentation, from its beginning on. `most` pieces of it are drawn.
fn pieces(held: Arc<Held>, most: RwSignal<usize>) -> AnyView {
    let all = held.pieces();
    if all == 0 {
        return view! { <p class="hint">"There is nothing in it."</p> }.into_any();
    }
    let starts = move || (0..most.get().min(all)).step_by(PIECES);
    let piece = move |from: usize| {
        let to = (from + PIECES).min(all);
        match &*held {
            Held::Word(word) => blocks(word, &word.blocks[from..to]),
            Held::Deck(deck) => {
                let slides = deck.slides[from..to].iter().enumerate();
                let slides = slides.map(|(at, own)| {
                    let hidden = if own.hidden { ", hidden" } else { "" };
                    let title = format!("Slide {}{hidden}", from + at + 1);
                    view! {
                        <section class="slide document-text" aria-label=title.clone()>
                            <h2>{title.clone()}</h2>
                            {shapes(&own.shapes)}
                        </section>
                    }
                });
                slides.collect_view().into_any()
            }
            Held::Tables(_) | Held::Text(_) => ().into_any(),
        }
    };
    view! {
        <div class="paper document-text" role="document" aria-label="Content of the file">
            <For each=starts key=|from| *from children=piece />
        </div>
        <Show when=move || most.get() < all>
            <button
                class="button"
                type="button"
                on:click=move |_| most.update(|most| *most += PIECES)
            >
                "Show more of it"
            </button>
        </Show>
    }
    .into_any()
}

/// A paragraph, wherever it comes from.
struct Words<'a> {
    text: &'a str,
    runs: &'a [Run],
    /// What its style says.
    given: TextFormat,
    heading: Option<u8>,
    /// How far in it stands in a list.
    item: Option<u8>,
}

/// Paragraphs one after the other. Those of a list that follow each other are one list.
#[derive(Default)]
struct Flow {
    all: Vec<AnyView>,
    items: Vec<AnyView>,
}

impl Flow {
    fn words(&mut self, words: &Words<'_>) {
        // An empty line only makes room, which the page does by itself.
        if words.text.trim().is_empty() {
            return;
        }
        let text = inline(words.text, words.runs, &words.given);
        match (words.heading, words.item) {
            (Some(level), _) => {
                // The page has the first level, and the name of a slide the second.
                macro_rules! heading {
                    ($tag:ident) => {
                        view! {
                            <$tag class="heading" dir="auto">
                                {text}
                            </$tag>
                        }
                        .into_any()
                    };
                }
                self.other(match level {
                    0..=1 => heading!(h2),
                    2 => heading!(h3),
                    3 => heading!(h4),
                    4 => heading!(h5),
                    _ => heading!(h6),
                });
            }
            // Its number isn't known, and a wrong one would mislead.
            (None, Some(level)) => self.items.push(
                view! {
                    <li dir="auto" style=("--depth", level.to_string())>
                        {text}
                    </li>
                }
                .into_any(),
            ),
            (None, None) => self.other(view! { <p dir="auto">{text}</p> }.into_any()),
        }
    }

    fn other(&mut self, view: AnyView) {
        self.end_list();
        self.all.push(view);
    }

    fn missing(&mut self, text: String) {
        self.other(view! { <p class="hint">{text}</p> }.into_any());
    }

    fn end_list(&mut self) {
        if !self.items.is_empty() {
            let items = std::mem::take(&mut self.items);
            self.all.push(view! { <ul>{items}</ul> }.into_any());
        }
    }

    fn done(mut self) -> AnyView {
        self.end_list();
        self.all.into_any()
    }
}

fn blocks(word: &Word, blocks: &[Block]) -> AnyView {
    let mut flow = Flow::default();
    for block in blocks {
        match block {
            Block::Paragraph(own) => {
                let style = word
                    .styles
                    .iter()
                    .find(|one| Some(&one.id) == own.style.as_ref());
                flow.words(&Words {
                    text: &own.text,
                    runs: &own.runs,
                    given: given(&word.styles, own.style.as_ref()),
                    heading: style.and_then(|style| style.heading),
                    item: own.list.map(|item| item.level),
                });
            }
            Block::Table(table) => {
                let rows = table.rows.iter().map(|row| {
                    let cells = row.cells.iter().map(|cell| {
                        let inside = (!cell.continues).then(|| self::blocks(word, &cell.blocks));
                        view! { <td colspan=cell.span.max(1).to_string()>{inside}</td> }
                    });
                    view! { <tr>{cells.collect_view()}</tr> }
                });
                flow.other(
                    view! {
                        <div class="wide" tabindex="0" role="group" aria-label="Table">
                            <table>
                                <tbody>{rows.collect_view()}</tbody>
                            </table>
                        </div>
                    }
                    .into_any(),
                );
            }
            Block::Other => flow.missing(NOT_HERE.into()),
        }
    }
    flow.done()
}

/// What a slide says, from back to front.
fn shapes(shapes: &[Shape]) -> AnyView {
    let mut flow = Flow::default();
    for shape in shapes {
        if shape.text.is_none() {
            let what = match shape.kind {
                ShapeKind::Picture => "Picture",
                ShapeKind::Table => "Table",
                ShapeKind::Frame => "Chart or object",
                // It is only there for the look, or what is in it follows.
                ShapeKind::Shape | ShapeKind::Connector | ShapeKind::Group => continue,
            };
            flow.missing(format!("{what}, not shown here: {}", shape.name));
        }
        let title = matches!(shape.placeholder.as_deref(), Some("title" | "ctrTitle"));
        for own in &shape.paragraphs {
            let listed = matches!(
                own.list,
                Some(ListKind::Bullet | ListKind::Number | ListKind::Check)
            );
            flow.words(&Words {
                text: &own.text,
                runs: &own.runs,
                given: TextFormat::default(),
                heading: title.then_some(2),
                item: listed.then_some(own.level),
            });
        }
    }
    flow.done()
}

fn look(marks: Marks) -> String {
    let mut class = String::new();
    for (is, name) in [
        (marks.bold, "bold"),
        (marks.italic, "italic"),
        (marks.underline, "underline"),
        (marks.strike, "strike"),
    ] {
        if is {
            class.push_str(name);
            class.push(' ');
        }
    }
    class
}

/// A text with what of it is bold and the like. Its places count characters.
fn inline(text: &str, runs: &[Run], given: &TextFormat) -> AnyView {
    let starts = text.char_indices().map(|(at, _)| at);
    let starts: Vec<usize> = starts.chain([text.len()]).collect();
    let last = starts.len() - 1;
    let marks = |own: Option<&TextFormat>| {
        let is = |of: fn(&TextFormat) -> Option<bool>| own.and_then(of).or(of(given)) == Some(true);
        Marks {
            bold: is(|it| it.bold),
            italic: is(|it| it.italic),
            underline: is(|it| it.underline),
            strike: is(|it| it.strike),
        }
    };
    let mut all: Vec<AnyView> = vec![];
    let mut add = |from: usize, to: usize, marks: Marks| {
        let (from, to) = (from.min(last), to.min(last));
        if from >= to {
            return;
        }
        // A picture and the like reads as this one character.
        let words = text[starts[from]..starts[to]].replace('\u{fffc}', " [not shown here] ");
        all.push(if marks == Marks::default() {
            words.into_any()
        } else {
            view! { <span class=look(marks)>{words}</span> }.into_any()
        });
    };
    let mut at = 0;
    for run in runs {
        add(at, run.start, marks(None));
        add(run.start.max(at), run.end, marks(Some(&run.format)));
        at = at.max(run.end);
    }
    add(at, last, marks(None));
    all.into_any()
}

// Tables.

/// What a cell shows, and what there is to say about it.
fn shown(cell: &TableCell) -> GridCell {
    GridCell {
        text: cell.shown.clone(),
        class: look(cell.marks),
        note: cell.note.clone(),
    }
}

/// All of a cell, also what has no room in it.
fn told(table: &Table, (row, column): (usize, usize)) -> String {
    let name = name_of(row, column);
    let Some(cell) = table.get(row, column).filter(|cell| !cell.shown.is_empty()) else {
        return format!("{name} is empty");
    };
    let mut text = format!("{name}: {}", cell.shown);
    if cell.typed != cell.shown {
        text = format!("{text} · {}", cell.typed);
    }
    if let Some(note) = &cell.note {
        text = format!("{text} · {note}");
    }
    text
}

fn sheets(paper: Paper) -> AnyView {
    let chosen = RwSignal::new(0_usize);
    let at = RwSignal::new((0, 0));
    // The table that is on screen.
    fn with<T>(
        held: Option<&Arc<Held>>,
        chosen: usize,
        read: impl FnOnce(&Table) -> T,
    ) -> Option<T> {
        match held.map(|held| &**held) {
            Some(Held::Tables(all)) => all.get(chosen.min(all.len().checked_sub(1)?)).map(read),
            _ => None,
        }
    }
    let names = Memo::new(move |_| {
        paper.held.with(|held| match held.as_deref() {
            Some(Held::Tables(all)) => all
                .iter()
                .map(|table| table.name.clone())
                .collect::<Vec<_>>(),
            _ => vec![],
        })
    });
    let size = Memo::new(move |_| {
        let size = |table: &Table| (table.rows.len(), table.columns);
        let size = paper
            .held
            .with(|held| with(held.as_ref(), chosen.get(), size));
        size.unwrap_or_default()
    });
    let cut = Memo::new(move |_| {
        let cut = paper
            .held
            .with(|held| with(held.as_ref(), chosen.get(), |table| table.cut));
        cut == Some(true)
    });
    let version = Signal::derive(move || {
        // Another sheet is another table, and there are far fewer of them than this.
        paper.version.get().wrapping_mul(1 << 12) + chosen.get() as u32
    });
    let cell = Callback::new(move |(row, column): (usize, usize)| {
        let cell = |table: &Table| table.get(row, column).map(shown);
        let cell = paper
            .held
            .with_untracked(|held| with(held.as_ref(), chosen.get_untracked(), cell));
        cell.flatten().unwrap_or_default()
    });
    let label = Signal::derive(move || {
        let name = names.with(|names| names.get(chosen.get()).cloned());
        match name.filter(|name| !name.is_empty()) {
            Some(name) => format!("Table {name}"),
            None => "Table".into(),
        }
    });
    let all = move || {
        paper
            .held
            .with(|held| with(held.as_ref(), chosen.get(), |table| told(table, at.get())))
    };
    let choose = move |(place, name): (usize, String)| {
        view! {
            <button
                class="button"
                type="button"
                aria-pressed=move || (chosen.get() == place).to_string()
                on:click=move |_| {
                    at.set((0, 0));
                    chosen.set(place);
                }
            >
                {name}
            </button>
        }
    };
    let several = Memo::new(move |_| names.with(Vec::len) > 1);
    let filled = Memo::new(move |_| size.get().0 > 0);
    view! {
        <Show when=move || several.get()>
            <div class="actions" role="group" aria-label="Sheets">
                <For
                    each=move || names.get().into_iter().enumerate()
                    key=Clone::clone
                    children=choose
                />
            </div>
        </Show>
        <Show when=move || cut.get()>
            <p class="hint">
                {format!(
                    "This table has more than the {MOST_ROWS} rows and {MOST_COLUMNS} columns that \
                     are shown here. Save the file to see all of it.",
                )}
            </p>
        </Show>
        <Show
            when=move || filled.get()
            fallback=|| view! { <p class="hint">"There is nothing in it."</p> }
        >
            <p class="cell-said">{all}</p>
            <Grid label size version head=letters cell at />
        </Show>
    }
    .into_any()
}
