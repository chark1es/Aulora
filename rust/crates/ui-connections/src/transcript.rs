//! One transcript: what was said, also while the call goes on, its summary, and what can be
//! corrected in both.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use aulora_api::{
    Failure, Id,
    access::Permission,
    transcripts::{ActionItem, Highlight, Summary, SummaryStatus, Transcript, TranscriptStatus},
};
use aulora_client_calls::transcript::{
    Turn, WHO_IS_MISSING, at, corrected, goes_to, length, loses, summary as offer,
};
use aulora_connections::{Say, Services, Sheet, Step, correction_draft};
use aulora_ui_gpui::{
    Field,
    features::Host,
    kit::{self, Kind},
};
use gpui::{
    AnyElement, App, ClickEvent, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable,
    KeyDownEvent, SharedString, Stateful, Subscription, Window, div, prelude::*,
};
use serde::{Deserialize, Serialize};

use crate::{
    github::{clock, page},
    library::{library, moment, title},
    model::{Model, press},
    parts::{Look, OfAccount, find_account, line, paragraphs, place_of, stack},
};

/// So many turns are drawn at once. A long call has thousands.
const FEW: usize = 200;
const NO_DIALOG: &str = "This computer couldn’t open the dialog for saving a file.";
const OTHER_SUMMARY: &str = "Somebody else has changed this summary meanwhile. Copy what you need \
                             and leave this to see theirs, or save again to put yours in its place.";
const CORRECTED: &str = "Somebody has corrected the summary meanwhile. Read it first, or press this \
                         again to have a new one in its place.";
const UNREAD: &str =
    "Aulora doesn’t know yet whether you have begun a correction here. Try again in a moment.";
const FIRST: &str = "Save this correction or discard it before you begin another one.";
const NEWER: &str = "Your correction is saved. What you changed since then isn’t yet.";
const UNSENT: &str = "This device can’t do that right now. Try again.";

/// One part of what somebody said, as it was and as it is to be.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Piece {
    line: Id,
    old: String,
    new: String,
}

/// A correction as the device keeps it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum Rough {
    /// Who said it, and the parts of one turn.
    Lines(String, Vec<Piece>),
    Title(String, String),
    Summary(Box<Summary>, Box<Summary>),
}

impl Rough {
    fn is_changed(&self) -> bool {
        match self {
            Self::Lines(_, all) => all.iter().any(Piece::is_changed),
            Self::Title(old, new) => old.trim() != new.trim(),
            // One that can't be sent yet is a change too.
            Self::Summary(old, new) => match (corrected(old), corrected(new)) {
                (Ok(old), Ok(new)) => old != new,
                _ => true,
            },
        }
    }

    /// For its draft. What changes nothing is nothing to come back to.
    fn text(&self) -> String {
        match self.is_changed() {
            true => serde_json::to_string(self).unwrap_or_default(),
            false => String::new(),
        }
    }

    /// What someone wrote, to read and copy.
    fn words(&self) -> String {
        match self {
            Self::Lines(_, all) => {
                let all = all.iter().filter(|one| one.is_changed());
                let all: Vec<&str> = all.map(|one| one.new.trim()).collect();
                all.join("\n")
            }
            Self::Title(_, new) => new.trim().to_owned(),
            Self::Summary(_, new) => {
                let mut all = vec![new.overview.clone()];
                all.extend(new.key_points.iter().chain(&new.decisions).cloned());
                let tasks = new.action_items.iter();
                all.extend(tasks.map(|item| match item.owner.as_deref() {
                    None | Some("") => item.text.clone(),
                    Some(owner) => format!("{owner}: {}", item.text),
                }));
                let highlights = new.speaker_highlights.iter();
                let said = highlights.filter(|one| !one.text.is_empty());
                all.extend(said.map(|one| format!("{}: {}", one.speaker, one.text)));
                all.retain(|words| !words.trim().is_empty());
                all.join("\n")
            }
        }
    }
}

impl Piece {
    fn is_changed(&self) -> bool {
        self.old.trim() != self.new.trim()
    }
}

/// What someone changes, until the server has all of it.
enum Work {
    /// The parts of one turn: the ID of each, how it was, and its field.
    Lines(String, Vec<(Id, String, Field)>),
    /// The old title, and the field.
    Title(String, Field),
    Summary(Box<Form>),
    /// Asked before it happens.
    Delete,
    /// Where the transcript goes, what is lost, and when that was corrected last.
    Summarize(String, Option<&'static str>, Option<i64>),
}

/// What the server says by now.
struct Now {
    lines: BTreeMap<Id, String>,
    title: Option<String>,
    summary: Option<Summary>,
    /// What a new summary would take away, and when that was corrected last.
    lost: (Option<&'static str>, Option<i64>),
}

impl Work {
    fn of(rough: Rough, look: &Look, cx: &mut App) -> Self {
        match rough {
            Rough::Lines(name, all) => {
                let fields = all.into_iter().enumerate().map(|(at, one)| {
                    let id = look.id(&format!("line.{}", one.line));
                    let field = Field::text(id, format!("Part {}", at + 1), 2, cx);
                    field.set_value(one.new, cx);
                    (one.line, one.old, field)
                });
                Self::Lines(name, fields.collect())
            }
            Rough::Title(old, new) => {
                let label = "Title. Without one, the next summary chooses it";
                let field = Field::line(look.id("name"), label, cx);
                field.set_value(new, cx);
                Self::Title(old, field)
            }
            Rough::Summary(old, new) => Self::Summary(Box::new(Form::new(look, *old, &new, cx))),
        }
    }

    /// Nothing for a question, which has nothing that could be lost.
    fn rough(&self, cx: &App) -> Option<Rough> {
        Some(match self {
            Self::Lines(name, all) => {
                let all = all.iter().map(|(line, old, field)| Piece {
                    line: line.clone(),
                    old: old.clone(),
                    new: field.value(cx).to_string(),
                });
                Rough::Lines(name.clone(), all.collect())
            }
            Self::Title(old, field) => Rough::Title(old.clone(), field.value(cx).to_string()),
            Self::Summary(form) => {
                Rough::Summary(Box::new(form.old.clone()), Box::new(form.read(cx)))
            }
            Self::Delete | Self::Summarize(..) => return None,
        })
    }

    fn is_question(&self) -> bool {
        matches!(self, Self::Delete | Self::Summarize(..))
    }

    fn fields(&self) -> Vec<&Field> {
        match self {
            Self::Lines(_, all) => all.iter().map(|(_, _, field)| field).collect(),
            Self::Title(_, field) => vec![field],
            Self::Summary(form) => {
                let mut all = vec![&form.overview, &form.points, &form.decisions];
                let pairs = form.tasks.iter().chain(&form.highlights);
                all.extend(pairs.flat_map(|(who, what)| [who, what]));
                all
            }
            Self::Delete | Self::Summarize(..) => vec![],
        }
    }

    /// The server has this now. So what differs from it is a change of that.
    fn took(&mut self, sent: &Rough) {
        match (self, sent) {
            (Self::Lines(_, all), Rough::Lines(_, sent)) => {
                for (line, old, _) in all {
                    let own = sent.iter().find(|one| one.line == *line);
                    if let Some(own) = own.filter(|one| one.is_changed()) {
                        own.new.trim().clone_into(old);
                    }
                }
            }
            (Self::Title(old, _), Rough::Title(_, new)) => new.trim().clone_into(old),
            (Self::Summary(form), Rough::Summary(_, new)) => {
                if let Ok(new) = corrected(new) {
                    form.old = new;
                }
            }
            _ => {}
        }
    }

    /// Somebody else can have corrected the same since. Theirs is taken over where nothing is
    /// written here, and otherwise the person decides: then this says what they have to know.
    fn meet(&mut self, now: Now, cx: &mut App) -> Option<String> {
        match self {
            Self::Lines(_, all) => {
                let mut theirs = vec![];
                for (line, old, field) in all {
                    let new = now.lines.get(line);
                    let Some(new) = new.filter(|new| new.as_str() != old.as_str()) else {
                        continue;
                    };
                    let typed = field.value(cx);
                    if typed.trim() == old.trim() {
                        field.set_value(new.clone(), cx);
                    } else if typed.trim() != new.trim() {
                        theirs.push(format!("“{}”", new.trim()));
                    }
                    old.clone_from(new);
                }
                (!theirs.is_empty()).then(|| {
                    let theirs = theirs.join(", ");
                    format!(
                        "Somebody else has corrected this meanwhile. It says {theirs} now. Save again to put yours in its place."
                    )
                })
            }
            Self::Title(old, field) => {
                let text = field.value(cx);
                let other = now.title;
                let new = other.filter(|new| new != old && new.trim() != text.trim())?;
                let why = format!(
                    "Somebody else has renamed this meanwhile, to “{new}”. Save again to put yours in its place."
                );
                *old = new;
                Some(why)
            }
            Self::Summary(form) => {
                form.old = now.summary.filter(|now| *now != form.old)?;
                Some(OTHER_SUMMARY.to_owned())
            }
            Self::Summarize(_, lost, edited_at) => {
                let known = std::mem::replace(edited_at, now.lost.1);
                *lost = now.lost.0;
                let is_new = edited_at.is_some() && *edited_at != known;
                is_new.then(|| CORRECTED.to_owned())
            }
            Self::Delete => None,
        }
    }
}

/// The form for a summary. Each list has one empty row more.
struct Form {
    old: Summary,
    overview: Field,
    points: Field,
    decisions: Field,
    tasks: Vec<(Field, Field)>,
    highlights: Vec<(Field, Field)>,
}

struct Doing {
    work: Work,
    /// What its draft and the fields both had last.
    known: String,
    sent: BTreeSet<Id>,
    /// What was in the fields then.
    leaves: Option<Rough>,
    problem: Option<SharedString>,
    _follows: Vec<Subscription>,
}

pub struct TranscriptView {
    model: Option<Entity<Model>>,
    host: Host,
    id: Id,
    /// How many turns are drawn.
    shown: usize,
    doing: Option<Doing>,
    /// This tab asked for the file, and not another one.
    exports: bool,
    problem: Option<SharedString>,
    named: SharedString,
    focus: FocusHandle,
    _follows: Vec<Subscription>,
}

fn lines(items: &[String]) -> String {
    items.join("\n")
}

impl Form {
    /// `now` is what the fields have.
    fn new(look: &Look, old: Summary, now: &Summary, cx: &mut App) -> Self {
        let text = |name: &str, label: &'static str, value: String, cx: &mut App| {
            let field = Field::text(look.id(&format!("summary.{name}")), label, 4, cx);
            field.set_value(value, cx);
            field
        };
        let overview = text("overview", "Overview", now.overview.clone(), cx);
        let points = text(
            "points",
            "Key points, one in each line",
            lines(&now.key_points),
            cx,
        );
        let decisions = text(
            "decisions",
            "Decisions, one in each line",
            lines(&now.decisions),
            cx,
        );
        let tasks = now.action_items.iter();
        let tasks = tasks.map(|item| (item.owner.clone().unwrap_or_default(), item.text.clone()));
        let highlights = now.speaker_highlights.iter();
        let highlights = highlights.map(|one| (one.speaker.clone(), one.text.clone()));
        Self {
            overview,
            points,
            decisions,
            tasks: rows(look, "task", ("Who", "Task"), tasks.collect(), cx),
            highlights: rows(
                look,
                "highlight",
                ("Speaker", "What they said"),
                highlights.collect(),
                cx,
            ),
            old,
        }
    }

    fn read(&self, cx: &App) -> Summary {
        let list = |field: &Field| field.value(cx).lines().map(str::to_owned).collect();
        let pair = |(who, what): &(Field, Field)| {
            let (who, what) = (who.value(cx), what.value(cx));
            (who.to_string(), what.to_string())
        };
        let tasks = self.tasks.iter().map(pair);
        let highlights = self.highlights.iter().map(pair);
        Summary {
            overview: self.overview.value(cx).to_string(),
            key_points: list(&self.points),
            decisions: list(&self.decisions),
            action_items: tasks
                .map(|(who, text)| ActionItem {
                    text,
                    owner: Some(who),
                })
                .collect(),
            speaker_highlights: highlights
                .map(|(speaker, text)| Highlight { speaker, text })
                .collect(),
            ..self.old.clone()
        }
    }
}

/// Pairs of fields with these labels, and an empty one for something new.
fn rows(
    look: &Look,
    name: &str,
    (who, what): (&'static str, &'static str),
    mut all: Vec<(String, String)>,
    cx: &mut App,
) -> Vec<(Field, Field)> {
    all.retain(|(who, what)| !who.is_empty() || !what.is_empty());
    all.push((String::new(), String::new()));
    let mut field = |at: usize, part: &str, label: &'static str, value: String| {
        let field = Field::line(look.id(&format!("summary.{name}.{at}.{part}")), label, cx);
        field.set_value(value, cx);
        field
    };
    all.into_iter()
        .enumerate()
        .map(|(at, (first, second))| {
            let first = field(at, "who", who, first);
            (first, field(at, "what", what, second))
        })
        .collect()
}

/// Where files usually go.
fn folder() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let home = PathBuf::from(home.unwrap_or_default());
    let downloads = home.join("Downloads");
    if downloads.is_dir() { downloads } else { home }
}

impl TranscriptView {
    pub fn new(host: Host, id: Id, cx: &mut Context<Self>) -> Self {
        let left = cx.on_release(|this, cx| {
            let id = this.id.clone();
            if let Some(model) = &this.model {
                model.update(cx, |model, cx| {
                    model.drive(cx, |services, accounts, now| {
                        services.leave_transcript(accounts, &id, now)
                    });
                });
            }
        });
        Self {
            model: None,
            host,
            id,
            shown: FEW,
            doing: None,
            exports: false,
            problem: None,
            named: "Transcript".into(),
            focus: cx.focus_handle().tab_stop(true),
            _follows: vec![left],
        }
    }

    fn drive(
        &self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Services, &mut aulora_account::Accounts, aulora_account::Now) -> Step,
    ) {
        if let Some(model) = &self.model {
            model.update(cx, |model, cx| model.drive(cx, call));
        }
    }

    fn sheet<'a>(&self, cx: &'a App) -> Option<&'a Sheet> {
        let services = self.model.as_ref()?.read(cx).services(cx)?;
        services.transcripts().sheet(&self.id)
    }

    /// What is written here and isn't saved. Nothing until the device has said it.
    fn draft(&self, cx: &App) -> Option<String> {
        let services = self.model.as_ref()?.read(cx).services(cx)?;
        services
            .draft(&correction_draft(&self.id))
            .map(str::to_owned)
    }

    /// Empty text forgets it.
    fn keep(&self, text: String, cx: &mut Context<Self>) {
        let name = correction_draft(&self.id);
        self.drive(cx, |services, accounts, now| {
            services.typed(accounts, &name, text, now)
        });
    }

    /// Whether it is on its way, also from another window.
    fn is_sending(&self, cx: &App) -> bool {
        let model = self.model.as_ref().map(|model| model.read(cx));
        let services = model.and_then(|model| model.services(cx));
        services.is_some_and(|services| services.is_sending(&correction_draft(&self.id)))
    }

    /// The model has something new.
    fn follow(&mut self, cx: &mut Context<Self>) {
        self.name_tab(cx);
        self.settle(cx);
        // The draft may be another one, because somebody has changed, sent or discarded it in
        // another window.
        let draft = self.draft(cx);
        let Some(doing) = self.doing.as_ref().filter(|own| !own.work.is_question()) else {
            return;
        };
        let Some(draft) = draft.filter(|draft| *draft != doing.known) else {
            return;
        };
        if draft.is_empty() {
            self.doing = None;
        } else if let Ok(rough) = serde_json::from_str(&draft) {
            let look = Look::new(&self.host, "transcript", cx);
            let work = Work::of(rough, &look, cx);
            self.take(work, draft, cx);
        }
    }

    /// Whether the server has answered.
    fn settle(&mut self, cx: &mut Context<Self>) {
        let (Some(doing), Some(model)) = (&mut self.doing, self.model.clone()) else {
            return;
        };
        if doing.sent.is_empty() {
            return;
        }
        for op in doing.sent.clone() {
            let ended = model.update(cx, |model, _| model.ended(&op));
            let Some(ended) = ended else { continue };
            doing.sent.remove(&op);
            if let Err(Failure { message, .. }) = ended {
                doing.problem = Some(message.into());
            }
        }
        if !doing.sent.is_empty() {
            return;
        }
        let sent = doing.leaves.take();
        if doing.problem.is_none() {
            match sent {
                // Nobody can save a correction of it any more.
                None => {
                    self.doing = None;
                    self.keep(String::new(), cx);
                }
                Some(sent) => {
                    doing.work.took(&sent);
                    // Without anything newer, the draft is gone already.
                    let is_newer = doing.work.rough(cx).is_some_and(|own| own.is_changed());
                    self.typed(cx);
                    match &mut self.doing {
                        Some(doing) if is_newer => doing.problem = Some(NEWER.into()),
                        doing => *doing = None,
                    }
                }
            }
        }
        // The summary has no event of its own, and after a refusal it can be another one.
        let id = self.id.clone();
        cx.defer(move |cx| {
            model.update(cx, |model, cx| {
                model.drive(cx, |services, accounts, now| {
                    services.reread_transcript(accounts, &id, now)
                });
            });
        });
    }

    /// Someone typed.
    fn typed(&mut self, cx: &mut Context<Self>) {
        let Some(doing) = &mut self.doing else { return };
        let Some(rough) = doing.work.rough(cx) else {
            return;
        };
        let text = rough.text();
        if text == doing.known {
            return;
        }
        doing.known.clone_from(&text);
        // A part that was refused counts until all others have an answer.
        if doing.sent.is_empty() {
            doing.problem = None;
        }
        self.keep(text, cx);
        cx.notify();
    }

    fn name_tab(&mut self, cx: &mut Context<Self>) {
        let one = self
            .sheet(cx)
            .and_then(|sheet| sheet.reading().transcript());
        let model = self.model.as_ref().map(|model| model.read(cx));
        let name = one.zip(model).map(|(one, model)| title(model, one, cx));
        let name: SharedString = name.unwrap_or_else(|| "Transcript".into()).into();
        if name != self.named {
            self.named = name.clone();
            let host = self.host.clone();
            // The shell can be what is changing.
            cx.defer(move |cx| host.set_title(name, cx));
        }
    }

    fn hear(&mut self, say: &Say, cx: &mut Context<Self>) {
        if let Say::Exported { transcript, text } = say
            && *transcript == self.id
            && std::mem::take(&mut self.exports)
        {
            self.save(text.clone(), cx);
        }
    }

    fn save(&mut self, text: String, cx: &mut Context<Self>) {
        let name = format!("{}.md", aulora_client_files::words::clean(&self.named));
        let chosen = cx.prompt_for_new_path(&folder(), Some(&name));
        cx.spawn(async move |this, cx| {
            let problem: Option<SharedString> = match chosen.await {
                Ok(Ok(Some(path))) => {
                    let write = async move { std::fs::write(path, text) };
                    let written = cx.background_executor().spawn(write).await;
                    let why = written.err();
                    why.map(|why| format!("The file couldn’t be saved. {why}").into())
                }
                Ok(Err(_)) => Some(NO_DIALOG.into()),
                // Nobody chose anything.
                Ok(Ok(None)) | Err(_) => None,
            };
            let _ = this.update(cx, |this, cx| {
                this.problem = problem;
                cx.notify();
            });
        })
        .detach();
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        (self.exports, self.problem) = (true, None);
        let id = self.id.clone();
        self.drive(cx, |services, accounts, now| {
            services.export(accounts, &id, now)
        });
    }

    /// Shows this instead of what was there. `known` is its draft.
    fn take(&mut self, work: Work, known: String, cx: &mut Context<Self>) {
        let follows = work.fields().into_iter();
        let follows = follows
            .map(|field| field.observe(cx, Self::typed))
            .collect();
        self.doing = Some(Doing {
            work,
            known,
            sent: BTreeSet::new(),
            leaves: None,
            problem: None,
            _follows: follows,
        });
        cx.notify();
    }

    fn show(&mut self, work: Work, known: String, w: &mut Window, cx: &mut Context<Self>) {
        self.take(work, known, cx);
        self.focus_first(w, cx);
    }

    fn focus_first(&self, w: &mut Window, cx: &mut Context<Self>) {
        let fields = self.doing.as_ref().map(|doing| doing.work.fields());
        let first = fields.and_then(|all| all.first().map(|field| field.focus_handle(cx)));
        w.focus(&first.unwrap_or_else(|| self.focus.clone()), cx);
    }

    /// Begins a correction. There is one at a time, so that none takes the place of another that
    /// isn't saved.
    fn begin(&mut self, rough: Rough, w: &mut Window, cx: &mut Context<Self>) {
        match self.draft(cx) {
            None => {
                if let Some(model) = &self.model {
                    model.update(cx, |model, cx| model.tell(UNREAD.to_owned(), cx));
                }
            }
            Some(draft) if draft.is_empty() => {
                let look = Look::new(&self.host, "transcript", cx);
                let work = Work::of(rough, &look, cx);
                self.show(work, String::new(), w, cx);
            }
            Some(_) => {
                self.go_on(w, cx);
                if let Some(doing) = &mut self.doing {
                    doing.problem = Some(FIRST.into());
                }
            }
        }
    }

    /// Shows the correction that isn't saved.
    fn go_on(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let is_open = self
            .doing
            .as_ref()
            .is_some_and(|own| !own.work.is_question());
        if is_open {
            return self.focus_first(w, cx);
        }
        let Some(draft) = self.draft(cx).filter(|draft| !draft.is_empty()) else {
            return;
        };
        let Ok(rough) = serde_json::from_str(&draft) else {
            // It is from another version of the app. The page says so then.
            let name = correction_draft(&self.id);
            return self.drive(cx, |services, accounts, now| {
                services.odd_draft(accounts, &name, now)
            });
        };
        let look = Look::new(&self.host, "transcript", cx);
        let work = Work::of(rough, &look, cx);
        self.show(work, draft, w, cx);
    }

    fn correct(&mut self, turn: &Turn<'_>, w: &mut Window, cx: &mut Context<Self>) {
        let all = turn.lines.iter().map(|one| Piece {
            line: one.id.clone(),
            old: one.text.clone(),
            new: one.text.clone(),
        });
        let rough = Rough::Lines(turn.name.to_owned(), all.collect());
        self.begin(rough, w, cx);
    }

    /// What the server says by now of what is being corrected.
    fn now(&self, cx: &App) -> Now {
        let sheet = self.sheet(cx);
        let title = sheet.and_then(|sheet| sheet.reading().transcript());
        let detail = sheet.and_then(|sheet| sheet.detail().get());
        let summary = detail.and_then(|detail| detail.summary.clone());
        let lost = detail.map(|detail| (loses(detail), detail.summary_edited_at));
        let work = self.doing.as_ref().map(|doing| &doing.work);
        let lines = match work {
            Some(Work::Lines(_, all)) => {
                let turns = sheet.map(|sheet| sheet.reading().turns());
                let lines = turns.into_iter().flatten().flat_map(|turn| turn.lines);
                lines
                    .filter(|line| all.iter().any(|(id, ..)| *id == line.id))
                    .map(|line| (line.id.clone(), line.text.clone()))
                    .collect()
            }
            _ => BTreeMap::new(),
        };
        Now {
            lines,
            title: title.map(|one| one.title.clone().unwrap_or_default()),
            summary,
            lost: lost.unwrap_or_default(),
        }
    }

    /// Sends what is written, or what was asked about.
    fn go(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let is_sending = self.is_sending(cx);
        let now = self.now(cx);
        let Some(doing) = &mut self.doing else { return };
        let is_question = doing.work.is_question();
        if !doing.sent.is_empty() || (is_sending && !is_question) {
            return;
        }
        let theirs = doing.work.meet(now, cx);
        // The draft is what is sent, and takes over what somebody else has done.
        self.typed(cx);
        let (Some(doing), Some(model)) = (&mut self.doing, &self.model) else {
            return;
        };
        doing.problem = theirs.map(SharedString::from);
        if doing.problem.is_some() {
            return cx.notify();
        }
        let id = self.id.clone();
        let mut sent = vec![];
        match &doing.work {
            Work::Lines(_, all) => {
                for (line, old, field) in all {
                    let text = field.value(cx);
                    if text.trim() == old.trim() {
                        continue;
                    }
                    sent.push(model.update(cx, |model, cx| {
                        model.fill_in(cx, |services, accounts, now| {
                            services.correct_line(accounts, &id, line.clone(), old, &text, now)
                        })
                    }));
                }
            }
            Work::Title(old, field) => {
                let text = field.value(cx);
                if text.trim() != old.trim() {
                    sent.push(model.update(cx, |model, cx| {
                        model.fill_in(cx, |services, accounts, now| {
                            services.rename_transcript(accounts, id, old, &text, now)
                        })
                    }));
                }
            }
            Work::Summary(form) => match corrected(&form.read(cx)) {
                Err(why) => {
                    doing.problem = Some(why.into());
                    return cx.notify();
                }
                Ok(summary) if corrected(&form.old).as_ref() == Ok(&summary) => {}
                Ok(summary) => sent.push(model.update(cx, |model, cx| {
                    model.fill_in(cx, |services, accounts, now| {
                        services.correct_summary(accounts, id, &form.old, summary, now)
                    })
                })),
            },
            Work::Delete => sent.push(model.update(cx, |model, cx| {
                model.fill_in(cx, |services, accounts, now| {
                    services.delete_transcript(accounts, id, now)
                })
            })),
            Work::Summarize(_, _, edited_at) => {
                let edited_at = *edited_at;
                self.doing = None;
                self.drive(cx, |services, accounts, now| {
                    services.summarize(accounts, id, edited_at, now)
                });
                w.focus(&self.focus, cx);
                return;
            }
        }
        if sent.is_empty() {
            // Nothing is different.
            return self.leave(w, cx);
        }
        if sent.contains(&None) {
            doing.problem = Some(UNSENT.into());
        }
        doing.sent = sent.into_iter().flatten().collect();
        doing.leaves = doing.work.rough(cx);
        cx.notify();
    }

    /// Closes it. A correction stays as a draft.
    fn leave(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.doing = None;
        w.focus(&self.focus, cx);
        cx.notify();
    }

    /// Gives a correction up.
    fn discard(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.keep(String::new(), cx);
        self.leave(w, cx);
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if self.doing.is_none() || event.is_held {
            return;
        }
        if stroke.key == "enter" && stroke.modifiers.secondary(cx) {
            self.go(w, cx);
        } else if stroke.key == "escape" {
            self.leave(w, cx);
        } else {
            return;
        }
        cx.stop_propagation();
    }

    // Drawing.

    fn head(
        &self,
        look: &Look,
        model: &Entity<Model>,
        one: &Transcript,
        sheet: &Sheet,
        cx: &Context<Self>,
    ) -> Div {
        let (offset, now) = clock(model, cx);
        let online = model.read(cx).services(cx).is_some_and(Services::is_online);
        let mut about = format!("{} · {}", moment(one.started_at, now, &offset), length(one));
        if let Some(at) = one.expires_at {
            let at = moment(at, now, &offset);
            about.push_str(&format!(" · It is deleted by itself: {at}"));
        }
        let host = self.host.clone();
        let back = look.button(
            "library",
            "All transcripts",
            Kind::Quiet,
            move |event, w, cx| {
                if let Some(route) = library() {
                    host.open(&route, place_of(event, cx), w, cx);
                }
            },
        );
        let stop = (one.status == TranscriptStatus::Active && one.can_edit).then(|| {
            let id = one.id.clone();
            let press = press(model, move |services, accounts, now| {
                services.stop_transcript(accounts, id.clone(), now)
            });
            look.button("stop", "Stop the transcript", Kind::Other, press)
        });
        let rename = one.can_edit.then(|| {
            let old = one.title.clone().unwrap_or_default();
            let rename = cx.listener(move |this: &mut Self, _, w, cx| {
                this.begin(Rough::Title(old.clone(), old.clone()), w, cx);
            });
            look.button("rename", "Rename", Kind::Other, rename)
        });
        let export = if sheet.is_exporting() {
            look.waiting("export", "Save as a file")
        } else {
            let export = cx.listener(|this: &mut Self, _, _, cx| this.export(cx));
            look.button("export", "Save as a file", Kind::Other, export)
        };
        let deletes = manages(model, cx) && one.status != TranscriptStatus::Active;
        let delete = deletes.then(|| {
            let delete = cx.listener(|this: &mut Self, _, w, cx| {
                this.show(Work::Delete, String::new(), w, cx);
            });
            look.button("delete", "Delete", Kind::Other, delete)
        });
        look.head()
            .child(kit::title(look.id("title"), self.named.clone()))
            .child(look.note("about", about))
            .when(!online, |x| {
                x.child(look.status(
                    "age",
                    "You’re offline. What was said since then isn’t here yet.",
                ))
            })
            .child(
                line()
                    .child(back)
                    .children(stop)
                    .children(rename)
                    .child(export)
                    .children(delete),
            )
            .children(
                self.problem
                    .clone()
                    .map(|words| look.problem("problem", words)),
            )
            .children(look.notice(model, cx))
    }

    /// What someone is doing, above everything else.
    fn doing(&self, look: &Look, doing: &Doing, w: &Window, cx: &Context<Self>) -> Div {
        let colors = look.colors;
        let show = |field: &Field| field.show(colors, w, cx);
        let pairs = |all: &[(Field, Field)]| {
            let rows = all.iter().map(|(who, what)| {
                div()
                    .flex()
                    .gap_2()
                    .w_full()
                    .child(div().w(kit::space(40)).flex_none().child(show(who)))
                    .child(div().flex_1().min_w_0().child(show(what)))
            });
            rows.collect::<Vec<_>>()
        };
        let (title, go, inside) = match &doing.work {
            Work::Lines(name, all) => {
                let fields: Vec<_> = all.iter().map(|(_, _, field)| show(field)).collect();
                let title = format!("Correct what {name} said");
                (title, "Save", stack().children(fields))
            }
            Work::Title(_, field) => (
                "Rename the transcript".into(),
                "Save",
                stack().child(show(field)),
            ),
            Work::Summary(form) => (
                "Correct the summary".into(),
                "Save",
                stack()
                    .child(show(&form.overview))
                    .child(show(&form.points))
                    .child(show(&form.decisions))
                    .child(kit::section(look.id("summary.tasks"), "Tasks"))
                    .children(pairs(&form.tasks))
                    .child(kit::section(look.id("summary.highlights"), "Who said what"))
                    .children(pairs(&form.highlights)),
            ),
            Work::Delete => (
                "Delete this transcript?".into(),
                "Delete it",
                stack().child(look.text(
                    "delete.about",
                    "Its text and its summary are gone for everyone. This can’t be undone.",
                )),
            ),
            Work::Summarize(host, lost, _) => (
                "Write a summary?".into(),
                "Send it",
                stack()
                    .children(lost.map(|words| look.problem("summarize.lost", words)))
                    .child(look.text("summarize.about", goes_to(host))),
            ),
        };
        let is_question = doing.work.is_question();
        let waits = !doing.sent.is_empty() || (!is_question && self.is_sending(cx));
        let go = if waits {
            look.waiting("doing.go", go)
        } else {
            let press = cx.listener(|this: &mut Self, _, w, cx| this.go(w, cx));
            look.button("doing.go", go, Kind::Main, press)
        };
        // What is on its way can't be taken back here.
        let leave = (is_question || !waits).then(|| {
            // They are two buttons, because words from another window can come while the pointer is
            // down on the first one.
            if is_question || doing.known.is_empty() {
                let leave = cx.listener(|this: &mut Self, _, w, cx| this.leave(w, cx));
                look.button("doing.leave", "Cancel", Kind::Other, leave)
            } else {
                let drop = cx.listener(|this: &mut Self, _, w, cx| this.discard(w, cx));
                look.button("doing.discard", "Discard", Kind::Other, drop)
            }
        });
        stack()
            .p_4()
            .rounded(kit::space(1))
            .border_1()
            .border_color(kit::color(colors.control))
            .child(kit::section(look.id("doing"), title))
            .child(inside)
            .children(
                doing
                    .problem
                    .clone()
                    .map(|words| look.problem("doing.problem", words)),
            )
            .when(waits, |x| {
                x.child(look.status("doing.waits", "Not saved yet. It is on its way."))
            })
            .child(line().child(go).children(leave))
    }

    /// A correction that isn't saved, while its form is closed.
    fn begun(&self, look: &Look, cx: &Context<Self>) -> Option<Div> {
        let is_open = self
            .doing
            .as_ref()
            .is_some_and(|own| !own.work.is_question());
        self.draft(cx)
            .filter(|draft| !draft.is_empty() && !is_open)?;
        if self.is_sending(cx) {
            let words = "Your correction isn’t saved yet. It is on its way.";
            return Some(stack().child(look.status("begun", words)));
        }
        let more = cx.listener(|this: &mut Self, _, w, cx| this.go_on(w, cx));
        let gone = cx.listener(|this: &mut Self, _, w, cx| this.discard(w, cx));
        let words = "You began a correction here that isn’t saved.";
        Some(
            stack().child(look.status("begun", words)).child(
                line()
                    .child(look.button("begun.more", "Go on with it", Kind::Other, more))
                    .child(look.button("begun.gone", "Discard", Kind::Other, gone)),
            ),
        )
    }

    /// The transcript is gone. Then nobody can save the correction, but its words are still the
    /// person's.
    fn left_over(&self, look: &Look, cx: &Context<Self>) -> Option<Div> {
        let draft = self.draft(cx).filter(|draft| !draft.is_empty())?;
        let words = match serde_json::from_str::<Rough>(&draft) {
            Ok(rough) => rough.words(),
            Err(_) => String::new(),
        };
        let copied = words.clone();
        let copy = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
        };
        let gone = cx.listener(|this: &mut Self, _, w, cx| this.discard(w, cx));
        Some(
            stack()
                .child(look.status("left", "What you wrote here isn’t saved."))
                .child(look.text("left.words", words))
                .child(
                    line()
                        .child(look.button("left.copy", "Copy", Kind::Other, copy))
                        .child(look.button("left.gone", "Discard", Kind::Other, gone)),
                ),
        )
    }

    fn summary(
        &self,
        look: &Look,
        model: &Entity<Model>,
        sheet: &Sheet,
        cx: &Context<Self>,
    ) -> Div {
        let part = stack().child(kit::section(look.id("summary"), "Summary"));
        let Some(detail) = sheet.detail().get() else {
            let words = match sheet.detail().problem() {
                Some(failure) => failure.message.clone(),
                None => "Loading…".into(),
            };
            return part.child(look.status("summary.wait", words));
        };
        let pending = sheet.pending_ms(model.read(cx).access().now(cx));
        let offer = offer(detail, pending);
        let ask = offer.button.zip(detail.summaries_go_to.clone());
        let (lost, edited_at) = (loses(detail), detail.summary_edited_at);
        let ask = ask.map(|(words, host)| {
            let ask = cx.listener(move |this: &mut Self, _, w, cx| {
                let work = Work::Summarize(host.clone(), lost, edited_at);
                this.show(work, String::new(), w, cx);
            });
            look.button("summary.ask", words, Kind::Other, ask)
        });
        let edits = detail.transcript.can_edit
            && detail.transcript.summary != SummaryStatus::Pending
            && detail.summary.is_some();
        let edit = edits.then(|| {
            let old = detail.summary.clone().unwrap_or_default();
            let edit = cx.listener(move |this: &mut Self, _, w, cx| {
                let old = Box::new(old.clone());
                this.begin(Rough::Summary(old.clone(), old), w, cx);
            });
            look.button("summary.edit", "Correct the summary", Kind::Other, edit)
        });
        let why = detail.summary_error.clone();
        let shown = detail
            .summary
            .as_ref()
            .map(|summary| written(look, summary));
        part.children(offer.text.map(|words| look.status("summary.stands", words)))
            .children(why.map(|words| look.problem("summary.why", words)))
            .children(shown)
            .child(line().children(ask).children(edit))
    }

    /// What was said, by turns.
    fn text(&self, look: &Look, one: &Transcript, sheet: &Sheet, cx: &Context<Self>) -> Div {
        let turns = sheet.reading().turns();
        let live = one.status == TranscriptStatus::Active;
        let count = turns.len().min(self.shown);
        // Whoever reads along wants the newest, and everyone else the beginning.
        let (from, to) = match live {
            true => (turns.len() - count, turns.len()),
            false => (0, count),
        };
        let more = |words: &'static str| {
            let more = cx.listener(|this: &mut Self, _, _, cx| {
                this.shown += FEW;
                cx.notify();
            });
            look.button("more", words, Kind::Other, more)
        };
        let rows: Vec<_> = turns[from..to]
            .iter()
            .map(|turn| self.turn(look, turn, one.can_edit, cx))
            .collect();
        let empty = turns.is_empty() && !sheet.is_loading();
        let problem = sheet.problem().map(|failure| {
            let again = cx.listener(|this: &mut Self, _, _, cx| {
                let id = this.id.clone();
                this.drive(cx, |services, accounts, now| {
                    services.reread_transcript(accounts, &id, now)
                });
            });
            let words = format!("Some of it is missing. {}", failure.message);
            line()
                .child(look.problem("lines.problem", words).flex_1())
                .child(look.button("lines.again", "Try again", Kind::Other, again))
        });
        stack()
            .child(kit::section(look.id("said"), "What was said"))
            .child(look.note("who", WHO_IS_MISSING))
            .children(problem)
            .when(sheet.is_loading(), |x| {
                x.child(look.status("lines.wait", "Loading the rest…"))
            })
            .when(empty, |x| {
                x.child(look.text("nothing", "Nothing has been written down yet."))
            })
            .when(from > 0, |x| x.child(more("Show what was said before")))
            .children(rows)
            .when(to < turns.len(), |x| {
                x.child(more("Show what was said after that"))
            })
    }

    fn turn(&self, look: &Look, turn: &Turn<'_>, edits: bool, cx: &Context<Self>) -> Stateful<Div> {
        let name = format!("turn.{}", turn.lines[0].id);
        let (start, first) = (at(turn.start_ms), turn.lines[0].id.clone());
        let mut head = turn.name.to_owned();
        if turn.is_guest {
            head.push_str(" (guest)");
        }
        head.push_str(&format!(" · {start}"));
        if turn.lines.iter().any(|line| line.edited) {
            head.push_str(" · Corrected");
        }
        let words: Vec<&str> = turn.lines.iter().map(|line| line.text.trim()).collect();
        let edit = edits.then(|| {
            let edit = cx.listener(move |this: &mut Self, _, w, cx| {
                // It can have grown since it was drawn.
                let Some(sheet) = this.sheet(cx) else { return };
                let reading = sheet.reading().clone();
                let turns = reading.turns();
                let has = |turn: &&Turn<'_>| turn.lines.iter().any(|line| line.id == first);
                if let Some(turn) = turns.iter().find(has) {
                    this.correct(turn, w, cx);
                }
            });
            look.button(&format!("{name}.edit"), "Correct", Kind::Quiet, edit)
                .aria_label(format!("Correct what {} said at {start}", turn.name))
        });
        div()
            .id(look.id(&name))
            .flex()
            .flex_col()
            .flex_none()
            .child(
                line()
                    .child(look.note(&format!("{name}.head"), head).flex_1())
                    .children(edit),
            )
            .child(look.text(&format!("{name}.text"), words.join(" ")))
    }
}

/// A summary as it was written.
fn written(look: &Look, summary: &Summary) -> Div {
    let list = |name: &str, title: &'static str, items: Vec<String>| {
        (!items.is_empty()).then(|| {
            stack()
                .gap_1()
                .child(kit::section(look.id(&format!("written.{name}")), title))
                .children(paragraphs(look, &format!("written.{name}"), items))
        })
    };
    let tasks = summary.action_items.iter().map(|item| match &item.owner {
        Some(owner) => format!("{owner}: {}", item.text),
        None => item.text.clone(),
    });
    let highlights = summary.speaker_highlights.iter();
    let highlights = highlights.map(|one| format!("{}: {}", one.speaker, one.text));
    stack()
        .child(look.text("written.overview", summary.overview.clone()))
        .children(list("points", "Key points", summary.key_points.clone()))
        .children(list("decisions", "Decisions", summary.decisions.clone()))
        .children(list("tasks", "Tasks", tasks.collect()))
        .children(list("highlights", "Who said what", highlights.collect()))
        .child(look.note(
            "written.by",
            "A machine wrote this summary, unless somebody has corrected it.",
        ))
}

fn manages(model: &Entity<Model>, cx: &App) -> bool {
    let account = model.read(cx).access().workspace(cx);
    let me = account.and_then(|account| account.lists.me());
    me.is_some_and(|me| me.owner || me.permissions.has(Permission::ManageTranscription))
}

impl OfAccount for TranscriptView {
    fn host(&self) -> &Host {
        &self.host
    }
    fn model(&self) -> Option<&Entity<Model>> {
        self.model.as_ref()
    }
    fn attach(&mut self, model: Entity<Model>, cx: &mut Context<Self>) {
        // The first one tells the model when this tab is gone.
        self._follows.truncate(1);
        self._follows.extend([
            cx.observe(&model, |this, _, cx| {
                this.follow(cx);
                cx.notify();
            }),
            cx.subscribe(&model, |this, _, say: &Say, cx| this.hear(say, cx)),
        ]);
        let id = self.id.clone();
        model.update(cx, |model, cx| {
            model.drive(cx, |services, accounts, now| {
                services.open_transcript(accounts, &id, now)
            });
            model.drive(cx, |services, accounts, now| {
                services.open_draft(accounts, &correction_draft(&id), now)
            });
        });
        self.model = Some(model);
        self.follow(cx);
    }
}

impl Focusable for TranscriptView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TranscriptView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let missing = find_account(self, cx);
        let look = Look::new(&self.host, "transcript", cx);
        let alone = |words: SharedString, left: Option<Div>| -> AnyElement {
            let column = kit::column().child(look.text("alone", words));
            kit::page(look.id("page"), "Transcript")
                .track_focus(&self.focus)
                .child(column.children(left))
                .into_any_element()
        };
        let model = self.model.clone();
        let services = model.as_ref().and_then(|model| model.read(cx).services(cx));
        let (Some(model), Some(services)) = (&model, services) else {
            return alone(missing.into(), None);
        };
        let sheet = services.transcripts().sheet(&self.id);
        if let Some(failure) = sheet.and_then(Sheet::closed) {
            return alone(failure.message.clone().into(), self.left_over(&look, cx));
        }
        let one = sheet.and_then(|sheet| Some((sheet, sheet.reading().transcript()?)));
        let Some((sheet, one)) = one else {
            return alone("Loading…".into(), None);
        };
        let head = self.head(&look, model, one, sheet, cx);
        let doing = self.doing.as_ref();
        let draft = correction_draft(&self.id);
        let body = look
            .body("body")
            .children(look.unknown(model, services, &draft))
            .children(self.begun(&look, cx))
            .children(doing.map(|doing| self.doing(&look, doing, w, cx)))
            .child(self.summary(&look, model, sheet, cx))
            .child(self.text(&look, one, sheet, cx));
        page(&look, head, body)
            .id(look.id("page"))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .into_any_element()
    }
}
