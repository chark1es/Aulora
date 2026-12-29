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
use aulora_connections::{Say, Services, Sheet, Step};
use aulora_ui_gpui::{
    Field,
    features::Host,
    kit::{self, Kind},
};
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, SharedString,
    Stateful, Subscription, Window, div, prelude::*,
};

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
const UNSENT: &str = "This device can’t do that right now. Try again.";

/// What someone changes, until the server has all of it.
enum Work {
    /// The parts of one turn: the ID of each, how it was, and its field.
    Lines(String, Vec<(Id, String, Field)>),
    /// The old title, and the field.
    Title(String, Field),
    Summary(Box<Form>),
    /// Asked before it happens.
    Delete,
    /// Where the transcript goes, and what is lost.
    Summarize(String, Option<&'static str>),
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
    sent: BTreeSet<Id>,
    problem: Option<SharedString>,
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
    fn new(look: &Look, old: &Summary, cx: &mut App) -> Self {
        let text = |name: &str, label: &'static str, value: String, cx: &mut App| {
            let field = Field::text(look.id(&format!("summary.{name}")), label, 4, cx);
            field.set_value(value, cx);
            field
        };
        let overview = text("overview", "Overview", old.overview.clone(), cx);
        let points = text(
            "points",
            "Key points, one in each line",
            lines(&old.key_points),
            cx,
        );
        let decisions = text(
            "decisions",
            "Decisions, one in each line",
            lines(&old.decisions),
            cx,
        );
        let tasks = old.action_items.iter();
        let tasks = tasks.map(|item| (item.owner.clone().unwrap_or_default(), item.text.clone()));
        let highlights = old.speaker_highlights.iter();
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
            old: old.clone(),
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

    /// The model has something new.
    fn follow(&mut self, cx: &mut Context<Self>) {
        self.name_tab(cx);
        let Some(model) = self.model.clone() else {
            return;
        };
        let Some(doing) = &mut self.doing else {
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
        if doing.sent.is_empty() {
            if doing.problem.is_none() {
                self.doing = None;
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

    fn begin(&mut self, work: Work, w: &mut Window, cx: &mut Context<Self>) {
        let first = match &work {
            Work::Lines(_, lines) => lines.first().map(|(_, _, field)| field.focus_handle(cx)),
            Work::Title(_, field) => Some(field.focus_handle(cx)),
            Work::Summary(form) => Some(form.overview.focus_handle(cx)),
            Work::Delete | Work::Summarize(..) => None,
        };
        w.focus(&first.unwrap_or_else(|| self.focus.clone()), cx);
        self.doing = Some(Doing {
            work,
            sent: BTreeSet::new(),
            problem: None,
        });
        cx.notify();
    }

    fn correct(&mut self, turn: &Turn<'_>, w: &mut Window, cx: &mut Context<Self>) {
        let look = Look::new(&self.host, "transcript", cx);
        let fields = turn.lines.iter().enumerate().map(|(at, one)| {
            let id = look.id(&format!("line.{}", one.id));
            let field = Field::text(id, format!("Part {}", at + 1), 2, cx);
            field.set_value(one.text.clone(), cx);
            (one.id.clone(), one.text.clone(), field)
        });
        let fields = fields.collect();
        self.begin(Work::Lines(turn.name.to_owned(), fields), w, cx);
    }

    /// The text of each part by now, while some are being corrected.
    fn parts_now(&self, cx: &App) -> BTreeMap<Id, String> {
        let work = self.doing.as_ref().map(|doing| &doing.work);
        let Some(Work::Lines(_, all)) = work else {
            return BTreeMap::new();
        };
        let turns = self.sheet(cx).map(|sheet| sheet.reading().turns());
        let lines = turns.into_iter().flatten().flat_map(|turn| turn.lines);
        lines
            .filter(|line| all.iter().any(|(id, ..)| *id == line.id))
            .map(|line| (line.id.clone(), line.text.clone()))
            .collect()
    }

    /// Sends what is written, or what was asked about.
    fn go(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let now = self.parts_now(cx);
        let sheet = self.sheet(cx);
        let title_now = sheet.and_then(|sheet| sheet.reading().transcript());
        let title_now = title_now.map(|one| one.title.clone().unwrap_or_default());
        let summary_now = sheet.and_then(|sheet| sheet.detail().get()?.summary.clone());
        let (Some(doing), Some(model)) = (&mut self.doing, &self.model) else {
            return;
        };
        if !doing.sent.is_empty() {
            return;
        }
        doing.problem = None;
        let id = self.id.clone();
        let mut sent = vec![];
        match &mut doing.work {
            Work::Lines(_, all) => {
                // Somebody else can have corrected the same since. Theirs is taken over where
                // nothing is written here, and otherwise the person decides.
                let mut theirs = vec![];
                for (line, old, field) in all.iter_mut() {
                    let Some(new) = now.get(line).filter(|new| new.as_str() != old.as_str()) else {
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
                if !theirs.is_empty() {
                    let theirs = theirs.join(", ");
                    let why = format!(
                        "Somebody else has corrected this meanwhile. It says {theirs} now. Save again to put yours in its place."
                    );
                    doing.problem = Some(why.into());
                    cx.notify();
                    return;
                }
                for (line, old, field) in all {
                    let text = field.value(cx);
                    if text.trim() == old.trim() {
                        continue;
                    }
                    sent.push(model.update(cx, |model, cx| {
                        model.fill_in(cx, |services, accounts, now| {
                            services.correct_line(accounts, line.clone(), old, &text, now)
                        })
                    }));
                }
            }
            Work::Title(old, field) => {
                let text = field.value(cx);
                let other = title_now.filter(|new| new != old && new.trim() != text.trim());
                if let Some(new) = other {
                    let why = format!(
                        "Somebody else has renamed this meanwhile, to “{new}”. Save again to put yours in its place."
                    );
                    *old = new;
                    doing.problem = Some(why.into());
                    cx.notify();
                    return;
                }
                sent.push(model.update(cx, |model, cx| {
                    model.fill_in(cx, |services, accounts, now| {
                        services.rename_transcript(accounts, id, old, &text, now)
                    })
                }));
            }
            Work::Summary(form) if summary_now.as_ref().is_some_and(|now| *now != form.old) => {
                form.old = summary_now.unwrap_or_default();
                doing.problem = Some(OTHER_SUMMARY.into());
                cx.notify();
                return;
            }
            Work::Summary(form) => match corrected(&form.read(cx)) {
                Err(why) => {
                    doing.problem = Some(why.into());
                    cx.notify();
                    return;
                }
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
            Work::Summarize(..) => {
                self.doing = None;
                self.drive(cx, |services, accounts, now| {
                    services.summarize(accounts, id, now)
                });
                w.focus(&self.focus, cx);
                return;
            }
        }
        if sent.is_empty() {
            // Nothing is different.
            self.leave(w, cx);
            return;
        }
        if sent.contains(&None) {
            doing.problem = Some(UNSENT.into());
        }
        doing.sent = sent.into_iter().flatten().collect();
        cx.notify();
    }

    fn leave(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.doing = None;
        w.focus(&self.focus, cx);
        cx.notify();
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
                let id = this.host.control_id("transcript.name");
                let field = Field::line(id, "Title. Without one, the next summary chooses it", cx);
                field.set_value(old.clone(), cx);
                this.begin(Work::Title(old.clone(), field), w, cx);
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
            let delete = cx.listener(|this: &mut Self, _, w, cx| this.begin(Work::Delete, w, cx));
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
            Work::Summarize(host, lost) => (
                "Write a summary?".into(),
                "Send it",
                stack()
                    .children(lost.map(|words| look.problem("summarize.lost", words)))
                    .child(look.text("summarize.about", goes_to(host))),
            ),
        };
        let waits = !doing.sent.is_empty();
        let go = if waits {
            look.waiting("doing.go", go)
        } else {
            let press = cx.listener(|this: &mut Self, _, w, cx| this.go(w, cx));
            look.button("doing.go", go, Kind::Main, press)
        };
        let leave = cx.listener(|this: &mut Self, _, w, cx| this.leave(w, cx));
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
                x.child(look.status("doing.waits", "Not saved yet. Leave this open until it is."))
            })
            .child(
                line()
                    .child(go)
                    .child(look.button("doing.leave", "Cancel", Kind::Other, leave)),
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
        let lost = loses(detail);
        let ask = ask.map(|(words, host)| {
            let ask = cx.listener(move |this: &mut Self, _, w, cx| {
                this.begin(Work::Summarize(host.clone(), lost), w, cx);
            });
            look.button("summary.ask", words, Kind::Other, ask)
        });
        let edits = detail.transcript.can_edit
            && detail.transcript.summary != SummaryStatus::Pending
            && detail.summary.is_some();
        let edit = edits.then(|| {
            let old = detail.summary.clone().unwrap_or_default();
            let edit = cx.listener(move |this: &mut Self, _, w, cx| {
                let look = Look::new(&this.host, "transcript", cx);
                let form = Form::new(&look, &old, cx);
                this.begin(Work::Summary(Box::new(form)), w, cx);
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
        let alone = |words: SharedString| -> AnyElement {
            kit::page(look.id("page"), "Transcript")
                .track_focus(&self.focus)
                .child(kit::column().child(look.text("alone", words)))
                .into_any_element()
        };
        let model = self.model.clone();
        let services = model.as_ref().and_then(|model| model.read(cx).services(cx));
        let (Some(model), Some(services)) = (&model, services) else {
            return alone(missing.into());
        };
        let sheet = services.transcripts().sheet(&self.id);
        if let Some(failure) = sheet.and_then(Sheet::closed) {
            return alone(failure.message.clone().into());
        }
        let one = sheet.and_then(|sheet| Some((sheet, sheet.reading().transcript()?)));
        let Some((sheet, one)) = one else {
            return alone("Loading…".into());
        };
        let head = self.head(&look, model, one, sheet, cx);
        let doing = self.doing.as_ref();
        let body = look
            .body("body")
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
