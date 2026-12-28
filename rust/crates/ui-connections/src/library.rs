//! Every transcript, the newest first, and a search through what was said.

use aulora_api::transcripts::{Transcript, TranscriptStatus};
use aulora_client_calls::transcript::{at, is_called, length};
use aulora_client_connections::{
    day::{Offset, clock as show_clock, local},
    words::{as_of, count},
};
use aulora_connections::{Services, Transcripts};
use aulora_ui_gpui::{
    Field,
    features::Host,
    kit::{self, Kind},
};
use aulora_workspace::Route;
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, Modifiers,
    Stateful, Subscription, Window, prelude::*,
};

use crate::{
    github::{clock, page},
    model::{Model, press},
    parts::{Look, OfAccount, find_account, line, place_of, stack},
};

/// The address of one transcript.
pub fn route_of(id: &aulora_api::Id) -> Option<Route> {
    Route::object("meetings", "transcript", id.as_str()).ok()
}

/// The address of all of them.
pub fn library() -> Option<Route> {
    Route::object("meetings", "library", "transcripts").ok()
}

/// What it is called: by its title, its channel, or as what it is.
pub fn title(model: &Model, one: &Transcript, cx: &App) -> String {
    let title = one.title.clone().filter(|title| !title.trim().is_empty());
    title
        .or_else(|| channel(model, one, cx))
        .unwrap_or_else(|| "Call".into())
}

/// Where it was, unless the reader can't see that channel.
fn channel(model: &Model, one: &Transcript, cx: &App) -> Option<String> {
    let lists = &model.access().workspace(cx)?.lists;
    Some(lists.title(lists.channel(one.channel.as_ref()?)?))
}

pub fn moment(at: i64, now: i64, offset: Offset) -> String {
    let ((day, minutes), today) = (local(at, offset), local(now, offset).0);
    format!("{}, {}", day.near(today), show_clock(minutes))
}

pub struct LibraryView {
    model: Option<Entity<Model>>,
    host: Host,
    find: Field,
    /// Only those that are called like this.
    name: Field,
    focus: FocusHandle,
    _types: Subscription,
    _follows: Option<Subscription>,
}

impl LibraryView {
    pub fn new(host: Host, cx: &mut Context<Self>) -> Self {
        let name = host.control_id("library.name");
        let name = Field::line(name, "Filter by title or channel", cx);
        Self {
            _types: name.observe(cx, |_: &mut Self, cx| cx.notify()),
            name,
            find: Field::line(host.control_id("library.find"), "Search what was said", cx),
            model: None,
            host,
            focus: cx.focus_handle().tab_stop(true),
            _follows: None,
        }
    }

    fn search(&self, cx: &mut Context<Self>) {
        let (Some(model), text) = (&self.model, self.find.value(cx)) else {
            return;
        };
        model.update(cx, |model, cx| {
            model.drive(cx, |services, accounts, now| {
                services.look_for(accounts, &text, now)
            });
        });
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let plain = stroke.modifiers == Modifiers::default() && !event.is_held;
        if plain && stroke.key == "enter" && self.find.focus_handle(cx).is_focused(w) {
            self.search(cx);
            cx.stop_propagation();
        }
    }

    fn row(
        &self,
        look: &Look,
        model: &Model,
        one: &Transcript,
        now: i64,
        offset: Offset,
        cx: &App,
    ) -> Stateful<Div> {
        let title = title(model, one, cx);
        let long = match one.status {
            TranscriptStatus::Ending => "Finishing".into(),
            _ => length(one),
        };
        let lines = count(one.lines.unsigned_abs(), "line", "lines");
        let about = format!("{} · {long} · {lines}", moment(one.started_at, now, offset));
        let id = look.id(&format!("transcript.{}", one.id));
        kit::entry(look.colors, id, format!("{title}. {about}"))
            .child(kit::text(title))
            .child(look.muted(about))
            .on_click(open(look, route_of(&one.id)))
    }

    fn found(&self, look: &Look, model: &Entity<Model>, all: &Transcripts, cx: &App) -> Div {
        let search = all.search();
        let read = model.read(cx);
        let hits = search.hits().iter().map(|hit| {
            let title = title(read, &hit.transcript, cx);
            let line = &hit.line;
            let head = format!("{title} · {} · {}", at(line.start_ms), line.name);
            let id = look.id(&format!("hit.{}", line.id));
            kit::entry(
                look.colors,
                id,
                format!("{}: {}. {head}", line.name, line.text),
            )
            .child(look.muted(head))
            .child(kit::text(line.text.clone()).line_clamp(3))
            .on_click(open(look, route_of(&hit.transcript.id)))
        });
        let hits: Vec<_> = hits.collect();
        let more = (search.has_more() && !search.is_busy()).then(|| {
            let press = press(model, Services::look_further);
            look.button("search.more", "Look through older ones", Kind::Other, press)
        });
        stack()
            .children(search.words().map(|words| look.status("search", words)))
            .children(hits)
            .children(more)
    }

    fn list(&self, look: &Look, model: &Entity<Model>, all: &Transcripts, cx: &App) -> Div {
        let (offset, now) = clock(model, cx);
        let read = model.read(cx);
        let known = all.shelf().map(|shelf| shelf.all()).unwrap_or_default();
        let wanted = self.name.value(cx);
        let rows: Vec<_> = known
            .iter()
            .filter(|one| {
                let channel = channel(read, one, cx);
                is_called(&title(read, one, cx), channel.as_deref(), &wanted)
            })
            .map(|one| self.row(look, read, one, now, &offset, cx))
            .collect();
        let empty = all.shelf().is_some() && known.is_empty();
        let none = !known.is_empty() && rows.is_empty();
        let older = (all.has_older() && !known.is_empty()).then(|| {
            if all.is_loading_older() {
                return look.waiting("older", "Loading…");
            }
            let press = press(model, Services::open_older);
            look.button("older", "Show older ones", Kind::Other, press)
        });
        let problem = all.older_problem().map(|failure| failure.message.clone());
        stack()
            .when(empty, |x| {
                x.child(look.text(
                    "nothing",
                    "When somebody starts a transcript in a call, it appears here.",
                ))
            })
            .when(none, |x| {
                let words = if all.has_older() {
                    "None of these is called that. There are older ones."
                } else {
                    "No transcript is called that."
                };
                x.child(look.status("name.none", words))
            })
            .children(rows)
            .children(problem.map(|words| look.problem("older.problem", words)))
            .children(older)
    }
}

/// A press that opens a page.
fn open(
    look: &Look,
    route: Option<Route>,
) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
    let host = look.host.clone();
    move |event, w, cx| {
        if let Some(route) = &route {
            host.open(route, place_of(event, cx), w, cx);
        }
    }
}

/// How the list stands, unless it is up to date.
fn age(all: &Transcripts, now: i64, offset: Offset) -> Option<String> {
    match (all.closed(), all.at()) {
        (Some(failure), _) => Some(failure.message.clone()),
        (None, _) if all.is_live() => None,
        (None, None) => Some("Loading…".into()),
        (None, at) => Some(format!("You’re offline. {}.", as_of(at, now, offset))),
    }
}

impl OfAccount for LibraryView {
    fn host(&self) -> &Host {
        &self.host
    }
    fn model(&self) -> Option<&Entity<Model>> {
        self.model.as_ref()
    }
    fn attach(&mut self, model: Entity<Model>, cx: &mut Context<Self>) {
        self._follows = Some(cx.observe(&model, |_, _, cx| cx.notify()));
        model.update(cx, |model, cx| model.drive(cx, Services::open_library));
        self.model = Some(model);
    }
}

impl Focusable for LibraryView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for LibraryView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let missing = find_account(self, cx);
        let look = Look::new(&self.host, "library", cx);
        let model = self.model.clone();
        let services = model.as_ref().and_then(|model| model.read(cx).services(cx));
        let (Some(model), Some(services)) = (&model, services) else {
            let words = look.text("missing.account", missing);
            return kit::page(look.id("page"), "Transcripts")
                .track_focus(&self.focus)
                .child(kit::column().child(words))
                .into_any_element();
        };
        let (offset, now) = clock(model, cx);
        let all = services.transcripts();
        let search = cx.listener(|this: &mut Self, _, _, cx| this.search(cx));
        let searches = all.search().words().is_some();
        let meetings = open(&look, Route::home("meetings").ok());
        let head = look
            .head()
            .child(kit::title(look.id("title"), "Transcripts"))
            .child(line().child(look.button("meetings", "All meetings", Kind::Quiet, meetings)))
            .children(age(all, now, &offset).map(|words| look.status("age", words)))
            .when(all.shelf().is_some(), |x| {
                x.child(self.find.show(look.colors, w, cx))
                    .child(line().child(look.button("find.go", "Search", Kind::Other, search)))
            })
            .children(look.notice(model, cx));
        let body = look.body("list");
        let body = if searches {
            body.child(self.found(&look, model, all, cx))
        } else {
            let some = all.shelf().is_some_and(|shelf| !shelf.all().is_empty());
            body.when(some, |x| x.child(self.name.show(look.colors, w, cx)))
                .child(self.list(&look, model, all, cx))
        };
        let shown: AnyElement = page(&look, head, body)
            .id(look.id("page"))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .into_any_element();
        shown
    }
}
