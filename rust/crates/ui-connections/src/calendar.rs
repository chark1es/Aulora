//! The calendar: a day, a week, a month or a list, with events from Google and Aulora's
//! meetings.

use aulora_api::{
    Id,
    calendar::{Answer, COPY_NOTICE, Event, LIMITED_NOTICE, MAIL_NOTICE, Reach},
    connections::{Access, Service},
    meetings::Meeting,
};
use aulora_client_connections::{
    calendar::{
        Asked, CHANGED, Change, Entry, Key, Piece, Plan, REMINDERS, Span, View, missing, plan,
        writable,
    },
    day::{Date, FULL, clock as show_clock, local},
    event::soon,
    invite::{self, Invite},
    words::{DRAFTED, length},
};
use aulora_connections::{Say, Services, Wish, reply_draft};
use aulora_ui_gpui::{
    features::Host,
    kit::{self, Kind},
};
use aulora_workspace::Route;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent,
    Modifiers, Pixels, Role, ScrollHandle, Stateful, Subscription, Window, div, point, prelude::*,
    px, relative,
};

use crate::{
    form::{DRAFT, EventForm, delete},
    github::clock,
    model::{Model, press},
    parts::{Age, Look, OfAccount, find_account, line, paragraphs, place_of, stack},
    reply::Reply,
};

/// Weeks begin on Monday.
const FIRST: u8 = 1;
/// How many entries a day of a month shows.
const FEW: usize = 3;
/// The half hour that is chosen first, and the last one of a day.
const MORNING: u16 = 9 * 60;
const LAST: u16 = 23 * 60 + 30;
const UNREAD: &str =
    "Aulora doesn’t know yet whether you have begun something here. Try again in a moment.";
/// How high an hour is, in steps of four pixels.
const HOUR: u16 = 12;

/// What is beside the days.
enum Side {
    None,
    Entry(Key),
    /// Someone wants to delete this event, or these times of its series, until they have
    /// confirmed it. The question is about the one that was there then.
    Delete(Key, Reach, Asked),
    /// Someone answers an invitation.
    Reply(Box<Reply>),
    Form(Box<EventForm>),
    Settings,
}

/// What someone does with the event beside the days.
enum Doing<'a> {
    Look,
    Delete(Reach),
    Reply(&'a Reply, &'a Window),
}

pub struct CalendarView {
    model: Option<Entity<Model>>,
    host: Host,
    view: View,
    on: Date,
    /// The half hour that is chosen on that day, in minutes after midnight.
    slot: u16,
    scroll: ScrollHandle,
    /// Whether that is a day that someone wants to see.
    begun: bool,
    /// The event that an address leads to, by its mark, until it is here.
    wanted: Option<String>,
    side: Side,
    focus: FocusHandle,
    _follows: Option<Subscription>,
}

/// The address of an event on its day.
fn route_of(day: Date, key: &Key) -> Option<Route> {
    Route::object("calendar", "event", &format!("{day}~{}", key.mark())).ok()
}

/// A day, and an event on it by its mark.
pub type Place = (Date, Option<String>);

/// What an address of the calendar leads to.
pub fn place(route: &Route) -> Option<Place> {
    let id = route.id()?;
    match route.kind()? {
        "day" => Some((Date::parse(id)?, None)),
        "event" => {
            let (day, mark) = id.split_once('~')?;
            Some((Date::parse(day)?, Some(mark.to_owned())))
        }
        _ => None,
    }
}

/// Tells someone that an event begins soon, also without a tab. The server does that for
/// meetings, and nobody does it for the events at Google.
///
/// Each event has an address of its own, because a notice for the same place takes the place
/// of an earlier one, and two events can begin at once.
pub fn remind(model: &Entity<Model>, say: &Say, cx: &mut App) {
    let (Say::Remind(entry) | Say::Forget(entry)) = say else {
        return;
    };
    let (offset, now) = clock(model, cx);
    let day = match entry.span {
        Span::Days(first, _) => first,
        Span::Time(from, _) => local(from, &offset).0,
    };
    let words = entry.span.words(local(now, &offset).0, &offset);
    let access = model.read(cx).access().clone();
    let Some(route) = route_of(day, &entry.key) else {
        return;
    };
    if matches!(say, Say::Forget(_)) {
        access.take_back(route, cx);
    } else {
        access.notify(entry.title.clone(), words, route, cx);
    }
}

impl CalendarView {
    /// Nothing begins with today, which only the account's time and zone tell.
    pub fn new(host: Host, place: Option<Place>, cx: &mut Context<Self>) -> Self {
        let (on, wanted) = place.map_or((None, None), |(on, wanted)| (Some(on), wanted));
        Self {
            wanted,
            view: if on.is_some() { View::Day } else { View::Week },
            begun: on.is_some(),
            slot: MORNING,
            scroll: ScrollHandle::new(),
            on: on.unwrap_or_else(|| local(0, &|_| 0).0),
            side: Side::None,
            focus: cx.focus_handle().tab_stop(true),
            _follows: None,
            model: None,
            host,
        }
    }

    fn range(&self, model: &Entity<Model>, cx: &App) -> (i64, i64) {
        let offset = model.read(cx).offset();
        self.view.range(self.on, FIRST, &offset)
    }

    /// Asks for the days that are shown.
    fn look(&mut self, cx: &mut Context<Self>) {
        let Some(model) = self.model.clone() else {
            return;
        };
        let range = self.range(&model, cx);
        cx.defer(move |cx| {
            let Some(services) = model.read(cx).services(cx) else {
                return;
            };
            let known = services.calendar().events(range).is_some_and(|list| {
                list.at().is_some() || list.is_loading() || list.problem().is_some()
            });
            if !known && is_connected(services) {
                model.update(cx, |model, cx| {
                    model.drive(cx, |services, accounts, now| {
                        services.open_calendar(accounts, range, now)
                    });
                });
            }
        });
    }

    fn go(&mut self, on: Date, cx: &mut Context<Self>) {
        self.on = on;
        self.look(cx);
        cx.notify();
    }

    fn turn(&mut self, view: View, cx: &mut Context<Self>) {
        self.view = view;
        self.look(cx);
        cx.notify();
    }

    fn pick(&mut self, side: Side, cx: &mut Context<Self>) {
        self.side = side;
        cx.notify();
    }

    // The form.

    fn write(&mut self, at: Option<(Date, u16)>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(model) = self.model.clone() else {
            return;
        };
        if self.is_taken(w, cx) {
            return;
        }
        let look = Look::new(&self.host, "calendar", cx);
        let read = model.read(cx);
        let Some(services) = read.services(cx) else {
            return;
        };
        let calendars = services.calendar().calendars().get();
        let calendar = calendars.and_then(|all| Some(writable(all).first()?.id.clone()));
        let Some(calendar) = calendar else { return };
        let (offset, now) = (read.offset(), read.access().server_time(cx));
        // The chosen day, unless nobody chose one.
        let at = at.unwrap_or_else(|| {
            let (day, minutes) = soon(now, &offset);
            if self.on == local(now, &offset).0 {
                (day, minutes)
            } else {
                (self.on, 9 * 60)
            }
        });
        let zone = read.zone().to_owned();
        let mut form = EventForm::new(&look, at, &zone, calendar, cx, Self::changed);
        form.keep_up(&offset, cx);
        w.focus(&form.title.focus_handle(cx), cx);
        self.side = Side::Form(Box::new(form));
        cx.notify();
    }

    fn change(&mut self, event: &Event, w: &mut Window, cx: &mut Context<Self>) {
        let Some(model) = self.model.clone() else {
            return;
        };
        if self.is_taken(w, cx) {
            if let Side::Form(form) = &mut self.side
                && !form.is_about(event)
            {
                form.problem = Some(DRAFTED.into());
            }
            return;
        }
        let look = Look::new(&self.host, "calendar", cx);
        let read = model.read(cx);
        let (offset, zone) = (read.offset(), read.zone().to_owned());
        if let Some(form) = EventForm::of(&look, event, &zone, &offset, cx, Self::changed) {
            w.focus(&form.title.focus_handle(cx), cx);
            self.side = Side::Form(Box::new(form));
            cx.notify();
        }
    }

    /// What someone began, here or in another tab, or before a restart.
    fn go_on(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let look = Look::new(&self.host, "calendar", cx);
        let Some(text) = self.draft(cx) else { return };
        match EventForm::restore(&look, &text, cx, Self::changed) {
            Some(mut form) => {
                if let Some(model) = &self.model {
                    let offset = model.read(cx).offset();
                    form.keep_up(&offset, cx);
                }
                w.focus(&form.title.focus_handle(cx), cx);
                self.side = Side::Form(Box::new(form));
            }
            // It is from another version of the app. The page says so then.
            None => {
                if let Some(model) = &self.model {
                    model.update(cx, |model, cx| {
                        model.drive(cx, |services, accounts, now| {
                            services.odd_draft(accounts, DRAFT, now)
                        });
                    });
                }
            }
        }
        cx.notify();
    }

    /// Whether another one is there, or nobody knows. That one must not lose its place.
    fn is_taken(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(model) = self.model.clone() else {
            return true;
        };
        let services = model.read(cx).services(cx);
        if services.is_some_and(|services| services.draft(DRAFT).is_none()) {
            model.update(cx, |model, cx| model.tell(UNREAD.to_owned(), cx));
            return true;
        }
        let is_there = self.draft(cx).is_some();
        if is_there {
            self.go_on(w, cx);
        }
        is_there
    }

    /// The draft may be another one, because somebody has changed, sent or discarded it in another
    /// window.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let Some(model) = &self.model else { return };
        let Some(services) = model.read(cx).services(cx) else {
            return;
        };
        let name = match &self.side {
            Side::Form(_) => DRAFT,
            Side::Reply(reply) => reply.draft.as_str(),
            _ => return,
        };
        let Some(draft) = services.draft(name).map(str::to_owned) else {
            return;
        };
        // What was typed first is written after what was there was read, and then both are here.
        let is_read = services.is_draft_saved(name);
        let over = match &mut self.side {
            Side::Form(form) if draft == form.known => None,
            Side::Form(_) if draft.is_empty() => Some(Side::None),
            Side::Form(form) => {
                form.follow(&draft, cx);
                None
            }
            Side::Reply(reply) => {
                reply.is_read |= is_read;
                let is_over = reply.follow(&draft, cx);
                is_over.then(|| Side::Entry(reply.key.clone()))
            }
            _ => None,
        };
        if let Some(side) = over {
            self.side = side;
        }
    }

    fn draft(&self, cx: &App) -> Option<String> {
        let services = self.model.as_ref()?.read(cx).services(cx)?;
        let text = services.draft(DRAFT)?;
        (!text.is_empty()).then(|| text.to_owned())
    }

    /// Someone typed in the form.
    fn changed(&mut self, cx: &mut Context<Self>) {
        let (Side::Form(form), Some(model)) = (&mut self.side, &self.model) else {
            return;
        };
        form.read(cx);
        let offset = model.read(cx).offset();
        form.keep_up(&offset, cx);
        // An empty form is nothing to come back to.
        let text = match form.is_changed(&offset) {
            true => form.text(),
            false => String::new(),
        };
        if form.known != text {
            form.problem = None;
        }
        form.known.clone_from(&text);
        model.update(cx, |model, cx| {
            model.drive(cx, |services, accounts, now| {
                services.typed(accounts, DRAFT, text, now)
            });
        });
        cx.notify();
    }

    fn forget(&mut self, cx: &mut Context<Self>) {
        if matches!(self.side, Side::Form(_)) {
            self.side = Side::None;
        }
        if let Some(model) = &self.model {
            model.update(cx, |model, cx| {
                model.drive(cx, |services, accounts, now| {
                    services.typed(accounts, DRAFT, String::new(), now)
                });
            });
        }
        cx.notify();
    }

    fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (Side::Form(form), Some(model)) = (&mut self.side, &self.model) else {
            return;
        };
        let offset = model.read(cx).offset();
        match form.wish(&offset, cx) {
            Err(problem) => form.problem = Some(problem.into()),
            Ok(wish) => {
                self.side = Side::None;
                w.focus(&self.focus, cx);
                self.send(wish, DRAFT, cx);
            }
        }
        cx.notify();
    }

    /// `draft` is the one that it was written in, or nothing.
    fn send(&mut self, wish: Wish, draft: &str, cx: &mut Context<Self>) {
        if let Some(model) = &self.model {
            model.update(cx, |model, cx| {
                model.drive(cx, |services, accounts, now| {
                    services.change_event(accounts, wish, draft, now)
                });
            });
        }
    }

    // The answer to an invitation.

    fn reply(&mut self, event: &Event, answer: Answer, w: &mut Window, cx: &mut Context<Self>) {
        if let Side::Reply(reply) = &mut self.side {
            reply.answer = answer;
        } else {
            let look = Look::new(&self.host, "calendar", cx);
            let key = Key::of(event);
            if let Some(model) = &self.model {
                let draft = reply_draft(&key);
                model.update(cx, |model, cx| {
                    model.drive(cx, |services, accounts, now| {
                        services.open_draft(accounts, &draft, now)
                    });
                });
            }
            let kept = self.reply_draft(&key, cx);
            let reply = Reply::new(&look, key, event, answer, kept, cx, Self::noted);
            w.focus(&reply.note.focus_handle(cx), cx);
            self.side = Side::Reply(Box::new(reply));
        }
        cx.notify();
    }

    /// What someone has written for an answer to this one, and not sent. Nothing until the device
    /// has said it.
    fn reply_draft(&self, key: &Key, cx: &App) -> Option<String> {
        let services = self.model.as_ref()?.read(cx).services(cx)?;
        services.draft(&reply_draft(key)).map(str::to_owned)
    }

    /// Someone typed in the note.
    fn noted(&mut self, cx: &mut Context<Self>) {
        let (Side::Reply(reply), Some(model)) = (&mut self.side, &self.model) else {
            return;
        };
        let Some(text) = reply.typed(cx) else { return };
        reply.problem = None;
        let draft = reply.draft.clone();
        model.update(cx, |model, cx| {
            model.drive(cx, |services, accounts, now| {
                services.typed(accounts, &draft, text, now)
            });
        });
        cx.notify();
    }

    /// Whoever only closes it finds the note again.
    fn drop_reply(&mut self, cx: &mut Context<Self>) {
        let (Side::Reply(reply), Some(model)) = (&self.side, &self.model) else {
            return;
        };
        let (draft, key) = (reply.draft.clone(), reply.key.clone());
        // Nobody has seen yet what somebody wrote before. So that isn't what they give up.
        if reply.is_read {
            model.update(cx, |model, cx| {
                model.drive(cx, |services, accounts, now| {
                    services.typed(accounts, &draft, String::new(), now)
                });
            });
        }
        self.side = Side::Entry(key);
        cx.notify();
    }

    fn respond(&mut self, event: &Event, w: &mut Window, cx: &mut Context<Self>) {
        let Side::Reply(reply) = &mut self.side else {
            return;
        };
        if !reply.is_read {
            reply.problem = Some(UNREAD.into());
            return cx.notify();
        }
        match reply.wish(event, cx) {
            None => reply.problem = Some(invite::NOTE_TOO_LONG.into()),
            Some(wish) => {
                let draft = reply.draft.clone();
                self.side = Side::Entry(reply.key.clone());
                w.focus(&self.focus, cx);
                self.send(wish, &draft, cx);
            }
        }
        cx.notify();
    }

    /// Changes something in the answer.
    fn in_reply(&mut self, change: impl FnOnce(&mut Reply), cx: &mut Context<Self>) {
        if let Side::Reply(reply) = &mut self.side {
            change(reply);
            cx.notify();
        }
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if let Side::Form(form) = &self.side {
            let enters = stroke.key == "enter" && stroke.modifiers.secondary(cx);
            let in_line = stroke.key == "enter"
                && stroke.modifiers == Modifiers::default()
                && form.title.focus_handle(cx).is_focused(w);
            if (enters || in_line) && !event.is_held {
                self.save(w, cx);
                cx.stop_propagation();
                return;
            }
        }
        if stroke.key == "escape" && !matches!(self.side, Side::None) {
            // A form and a note stay as drafts.
            self.side = Side::None;
            w.focus(&self.focus, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if !self.focus.is_focused(w) || stroke.modifiers != Modifiers::default() {
            return;
        }
        let hours = matches!(self.view, View::Day | View::Week);
        let slot = match stroke.key.as_str() {
            "up" if hours => Some(self.slot.saturating_sub(30)),
            "down" if hours => Some((self.slot + 30).min(LAST)),
            _ => None,
        };
        if let Some(slot) = slot {
            self.slot = slot;
            // It is in the middle of what can be seen, as far as that goes.
            let middle = self.scroll.bounds().size.height / 2.;
            let top = (high(slot) - middle).max(px(0.));
            self.scroll.set_offset(point(px(0.), -top));
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let on = match stroke.key.as_str() {
            "left" => self.on.plus(-1),
            "right" => self.on.plus(1),
            "up" => self.on.plus(-7),
            "down" => self.on.plus(7),
            "home" => self.on.week_start(FIRST),
            "end" => self.on.week_start(FIRST).plus(6),
            "pageup" => self.view.step(self.on, -1),
            "pagedown" => self.view.step(self.on, 1),
            "enter" if hours && self.writes(cx) => {
                if !event.is_held {
                    self.write(Some((self.on, self.slot)), w, cx);
                }
                cx.stop_propagation();
                return;
            }
            "enter" if self.view != View::Day => {
                self.turn(View::Day, cx);
                cx.stop_propagation();
                return;
            }
            _ => return,
        };
        self.go(on, cx);
        cx.stop_propagation();
    }

    /// Whether someone can add an event here.
    fn writes(&self, cx: &App) -> bool {
        self.model.as_ref().is_some_and(|model| {
            let services = model.read(cx).services(cx);
            services.is_some_and(writes)
        })
    }

    // Drawing.

    fn head(
        &self,
        look: &Look,
        model: &Entity<Model>,
        services: &Services,
        cx: &Context<Self>,
    ) -> Div {
        let (offset, now) = clock(model, cx);
        let step = |name: &str, words: &'static str, by: i32| {
            let to = cx.listener(move |this: &mut Self, _, _, cx| {
                this.go(this.view.step(this.on, by), cx);
            });
            look.button(name, words, Kind::Other, to)
        };
        let views = View::ALL.map(|view| {
            let turn = cx.listener(move |this: &mut Self, _, _, cx| this.turn(view, cx));
            look.choice(view.name(), view.name(), self.view == view, turn)
        });
        let range = self.range(model, cx);
        let calendar = services.calendar();
        let list = calendar.events(range);
        let connected = is_connected(services);
        let age = list.filter(|_| connected).map(|list| {
            let words = Age::of(list).words(services.is_online(), now, &offset);
            look.status("age", words).flex_1()
        });
        let missing = list
            .and_then(|list| list.get())
            .and_then(|list| missing(list, range, local(now, &offset).0, &offset));
        let odd = list
            .and_then(|list| list.get())
            .is_some_and(|list| list.events.iter().any(|event| event.incomplete));
        let can = writes(services);
        let new = can.then(|| {
            let new = cx.listener(|this: &mut Self, _, w, cx| this.write(None, w, cx));
            look.button("new", "New event", Kind::Main, new)
        });
        let sync = connected.then(|| {
            let sync = press(model, Services::sync_calendar);
            look.button("sync", "Ask Google now", Kind::Quiet, sync)
        });
        let settings = cx.listener(|this: &mut Self, _, _, cx| {
            let side = match this.side {
                Side::Settings => Side::None,
                _ => Side::Settings,
            };
            this.pick(side, cx);
        });
        let kept = self
            .draft(cx)
            .filter(|_| !matches!(self.side, Side::Form(_)));
        let kept = kept.map(|_| {
            let on = cx.listener(|this: &mut Self, _, w, cx| this.go_on(w, cx));
            let gone = cx.listener(|this: &mut Self, _, _, cx| this.forget(cx));
            line()
                .child(
                    look.status("draft", "You have an event that isn’t saved.")
                        .flex_1(),
                )
                .child(look.button("draft.on", "Go on", Kind::Other, on))
                .child(look.button("draft.discard", "Discard", Kind::Quiet, gone))
        });
        let letters = services
            .letters()
            .iter()
            .filter(|one| !one.wish.is_comment());
        look.head()
            .child(
                line()
                    .child(kit::title(look.id("title"), self.view.title(self.on, FIRST)).flex_1())
                    .child(step("previous", "Previous", -1))
                    .child(look.button(
                        "today",
                        "Today",
                        Kind::Other,
                        cx.listener(|this: &mut Self, _, _, cx| {
                            if let Some(model) = &this.model {
                                let day = today(model, cx);
                                this.go(day, cx);
                            }
                        }),
                    ))
                    .child(step("next", "Next", 1)),
            )
            .child(line().children(views).children(new).child(look.button(
                "settings",
                "Calendars",
                Kind::Other,
                settings,
            )))
            .child(line().children(age).children(sync))
            .children(missing.map(|words| look.note("missing", words)))
            .when(odd, |x| {
                x.child(look.note(
                    "odd",
                    "Some repeating events have rules that Aulora doesn’t know, so other times \
                     are missing here.",
                ))
            })
            .children(kept)
            .children(look.unknown(model, services, DRAFT))
            .children(look.letters(model, services, letters, cx))
            .children(look.notice(model, cx))
    }

    /// One entry as a button.
    fn entry(
        &self,
        look: &Look,
        name: &str,
        entry: &Entry,
        piece: &Piece,
        today: Date,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let offset = |at: i64| {
            self.model
                .as_ref()
                .map_or(0, |model| model.read(cx).offset()(at))
        };
        let words = entry.words(today, &offset);
        let start = (piece.to > 0 && !piece.before).then(|| show_clock(piece.from));
        let shown = match start {
            Some(start) => format!("{start} {}", entry.title),
            None => entry.title.clone(),
        };
        let shown = if piece.before {
            format!("← {shown}")
        } else {
            shown
        };
        let colors = look.colors;
        let mark = if entry.meeting.is_some() {
            colors.secondary
        } else {
            colors.accent
        };
        let color = entry.color.as_deref().and_then(hex);
        let chosen = match &self.side {
            Side::Entry(key) | Side::Delete(key, ..) => *key == entry.key,
            _ => false,
        };
        // Also while someone answers it.
        let chosen = chosen || matches!(&self.side, Side::Reply(reply) if reply.key == entry.key);
        let key = entry.key.clone();
        kit::frame(colors, look.id(name), words)
            .aria_selected(chosen)
            .justify_start()
            .items_start()
            .w_full()
            .px_1()
            .gap_1()
            .overflow_hidden()
            .bg(kit::color(if chosen {
                colors.surface_3
            } else {
                colors.surface_2
            }))
            .text_size(kit::small())
            .when(entry.declined, |x| x.line_through())
            .child(
                div()
                    .flex_none()
                    .w(kit::space(1))
                    .h(kit::space(4))
                    .rounded(kit::space(1))
                    .bg(color.unwrap_or(kit::color(mark))),
            )
            .child(div().flex_1().min_w_0().truncate().child(shown))
            .on_click(cx.listener(move |this, _, _, cx| {
                // The day under it is none of its business.
                cx.stop_propagation();
                this.pick(Side::Entry(key.clone()), cx);
            }))
    }

    fn month(
        &self,
        look: &Look,
        entries: &[Entry],
        plans: &[Plan],
        today: Date,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let colors = look.colors;
        let month = self.on.month_start();
        let names = plans.iter().take(7).map(|plan| {
            let name = &plan.date.weekday_name()[..3];
            look.muted(name.to_owned()).flex_1().text_center()
        });
        let names: Vec<_> = names.collect();
        let weeks = plans.chunks(7).map(|week| {
            let days = week.iter().map(|plan| {
                let day = plan.date;
                let few = plan.pieces().take(FEW).enumerate().map(|(at, piece)| {
                    let name = format!("{day}.{at}");
                    let entry = &entries[piece.entry];
                    self.entry(look, &name, entry, piece, today, cx)
                });
                let few: Vec<_> = few.collect();
                let all = plan.pieces().count();
                let what = match all {
                    0 => "nothing planned".to_owned(),
                    1 => "1 entry".to_owned(),
                    all => format!("{all} entries"),
                };
                let rest = all.saturating_sub(FEW);
                let rest = (rest > 0).then(|| look.muted(format!("{rest} more")));
                let number = div()
                    .child(day.parts().2.to_string())
                    .when(day == today, |x| {
                        x.font_weight(gpui::FontWeight::BOLD)
                            .text_color(kit::color(colors.accent_text))
                    });
                div()
                    .id(look.id(&format!("day.{day}")))
                    .role(Role::GridCell)
                    .aria_label(format!("{}, {what}", day.long(today)))
                    .aria_selected(day == self.on)
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h(kit::space(24))
                    .p_1()
                    .gap_1()
                    .border_t_1()
                    .border_l_1()
                    .border_color(kit::color(colors.border))
                    .when(day.month_start() != month, |x| {
                        x.text_color(kit::color(colors.text_muted))
                    })
                    // The grid has the keyboard, and this is where it is.
                    .when(day == self.on, |x| {
                        x.aria_active_descendant().bg(kit::color(colors.surface_1))
                    })
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        this.go(day, cx);
                        if event.click_count() > 1 {
                            this.turn(View::Day, cx);
                        }
                    }))
                    .child(number)
                    .children(few)
                    .children(rest)
            });
            let days: Vec<_> = days.collect();
            div()
                .id(look.id(&format!("week.{}", week[0].date)))
                .role(Role::Row)
                .flex()
                .flex_1()
                .children(days)
        });
        let weeks: Vec<_> = weeks.collect();
        look.body("days")
            .gap_0()
            .child(div().flex().flex_none().pb_1().children(names))
            .children(weeks)
    }

    /// One day or a week, by the hour.
    fn hours(
        &self,
        look: &Look,
        entries: &[Entry],
        plans: &[Plan],
        today: Date,
        now: u16,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let colors = look.colors;
        let writes = self.writes(cx);
        let edge = || div().flex_none().w(kit::space(12));
        let heads = plans.iter().map(|plan| {
            let day = plan.date;
            let whole = plan.whole.iter().enumerate().map(|(at, piece)| {
                let name = format!("{day}.whole.{at}");
                let entry = &entries[piece.entry];
                self.entry(look, &name, entry, piece, today, cx)
            });
            let whole: Vec<_> = whole.collect();
            let words = format!("{} {}", &day.weekday_name()[..3], day.parts().2);
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap_1()
                .px_1()
                .pb_1()
                .child(
                    div()
                        .child(words)
                        .when(day == today, |x| x.font_weight(gpui::FontWeight::BOLD))
                        .when(day == self.on, |x| x.underline()),
                )
                .children(whole)
        });
        let heads: Vec<_> = heads.collect();
        let labels = (0..24).map(|hour| {
            look.muted(show_clock(hour * 60))
                .absolute()
                .top(high(hour * 60))
                .right(kit::space(2))
                .text_right()
        });
        let labels: Vec<_> = labels.collect();
        let columns = plans.iter().map(|plan| {
            let day = plan.date;
            // The arrow keys choose one, and Enter does what a press does.
            let slots = (0..48).map(|slot: u16| {
                let from = slot * 30;
                let chosen = day == self.on && from == self.slot;
                div()
                    .id(look.id(&format!("slot.{day}.{slot}")))
                    .h(high(30))
                    .border_color(kit::color(colors.border))
                    .when(slot.is_multiple_of(2), |x| x.border_t_1())
                    .when(chosen, |x| x.bg(kit::color(colors.surface_2)))
                    .when(writes, |x| {
                        let words = format!("{}, {}", day.long(today), show_clock(from));
                        x.role(Role::GridCell)
                            .aria_label(format!("New event on {words}"))
                            .aria_selected(chosen)
                            .when(chosen, |x| x.aria_active_descendant())
                            .on_click(cx.listener(move |this, _, w, cx| {
                                (this.on, this.slot) = (day, from);
                                this.write(Some((day, from)), w, cx);
                            }))
                    })
            });
            let slots: Vec<_> = slots.collect();
            let timed = plan.timed.iter().enumerate().map(|(at, piece)| {
                let name = format!("{day}.{at}");
                let entry = &entries[piece.entry];
                let columns = f32::from(piece.columns);
                let long = piece.to.saturating_sub(piece.from).max(20);
                div()
                    .absolute()
                    .top(high(piece.from))
                    .left(relative(f32::from(piece.column) / columns))
                    .w(relative(1. / columns))
                    .h(high(long))
                    .pr_1()
                    .child(self.entry(look, &name, entry, piece, today, cx).h_full())
            });
            let timed: Vec<_> = timed.collect();
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .h(high(FULL))
                .border_l_1()
                .border_color(kit::color(colors.border))
                .children(slots)
                .children(timed)
                .when(day == today, |x| {
                    x.child(
                        div()
                            .absolute()
                            .top(high(now))
                            .left_0()
                            .w_full()
                            .border_t_2()
                            .border_color(kit::color(colors.danger)),
                    )
                })
        });
        let columns: Vec<_> = columns.collect();
        look.body("hours")
            .track_scroll(&self.scroll)
            .gap_0()
            .child(div().flex().flex_none().child(edge()).children(heads))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .child(edge().relative().h(high(FULL)).children(labels))
                    .children(columns),
            )
    }

    fn agenda(
        &self,
        look: &Look,
        entries: &[Entry],
        plans: &[Plan],
        today: Date,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let days = plans.iter().filter(|plan| !plan.is_empty()).map(|plan| {
            let day = plan.date;
            let rows = plan.pieces().enumerate().map(|(at, piece)| {
                let entry = &entries[piece.entry];
                let name = format!("{day}.{at}");
                self.entry(look, &name, entry, piece, today, cx)
                    .min_h(kit::space(8))
            });
            let rows: Vec<_> = rows.collect();
            stack()
                .child(kit::section(
                    look.id(&format!("day.{day}")),
                    day.near(today),
                ))
                .children(rows)
        });
        let days: Vec<_> = days.collect();
        let empty = days.is_empty();
        look.body("agenda").children(days).when(empty, |x| {
            x.child(look.text("nothing", "Nothing is planned in these days."))
        })
    }

    fn side(
        &self,
        look: &Look,
        model: &Entity<Model>,
        services: &Services,
        entries: &[Entry],
        w: &Window,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let find = |key: &Key| entries.iter().find(|entry| entry.key == *key);
        let inside = match &self.side {
            Side::None => return None,
            Side::Settings => self.settings(look, model, services),
            Side::Form(form) => self.form(look, model, services, form, w, cx),
            // It can be gone by now, or on other days.
            Side::Entry(key) => self.details(look, model, services, find(key)?, &Doing::Look, cx),
            Side::Delete(key, reach, asked) => {
                let entry = find(key)?;
                if entry.event.as_ref().map(Asked::of).as_ref() == Some(asked) {
                    let doing = Doing::Delete(*reach);
                    self.details(look, model, services, entry, &doing, cx)
                } else {
                    // What is under the pointer now may delete nothing that they weren't asked about.
                    stack()
                        .child(look.problem("delete.changed", CHANGED))
                        .child(self.details(look, model, services, entry, &Doing::Look, cx))
                }
            }
            Side::Reply(reply) => {
                let doing = Doing::Reply(reply, w);
                self.details(look, model, services, find(&reply.key)?, &doing, cx)
            }
        };
        let close = cx.listener(|this: &mut Self, _, w, cx| {
            this.side = Side::None;
            w.focus(&this.focus, cx);
            cx.notify();
        });
        Some(
            div()
                .id(look.id("side"))
                .flex()
                .flex_col()
                .flex_none()
                .w(kit::space(84))
                .max_w(relative(0.5))
                .h_full()
                .overflow_y_scroll()
                .gap_3()
                .p_4()
                .border_l_1()
                .border_color(kit::color(look.colors.border))
                .bg(kit::color(look.colors.surface_1))
                .child(line().child(look.button("close", "Close", Kind::Quiet, close)))
                .child(inside),
        )
    }

    /// Everything about one entry.
    fn details(
        &self,
        look: &Look,
        model: &Entity<Model>,
        services: &Services,
        entry: &Entry,
        doing: &Doing<'_>,
        cx: &Context<Self>,
    ) -> Div {
        let (offset, now) = clock(model, cx);
        let today = local(now, &offset).0;
        let event = entry.event.as_ref().filter(|_| entry.meeting.is_none());
        let mut about = vec![entry.span.words(today, &offset)];
        if let Span::Time(from, to) = entry.span {
            about.push(length(to - from));
        }
        if let Some(event) = event {
            let calendars = services.calendar().calendars().get();
            let own = calendars.and_then(|all| all.iter().find(|one| one.id == event.calendar));
            about.extend(own.map(|one| one.name.clone()));
            about.extend(event.location.clone());
        }
        let guests = event.into_iter().flat_map(|event| &event.guests);
        let guests: Vec<String> = guests.map(invite::guest).collect();
        let description = match (&entry.meeting, event) {
            (Some(meeting), _) => Some(meeting.description.clone()),
            (None, Some(event)) => event.description.clone(),
            (None, None) => None,
        };
        let description = description.filter(|text| !text.trim().is_empty());
        let actions = match (&entry.meeting, event) {
            (Some(meeting), _) => self.about_meeting(look, model, services, meeting, now),
            (None, Some(event)) => match doing {
                Doing::Look => self.about_event(look, model, services, event, cx),
                Doing::Delete(reach) => self.confirm(look, event, *reach, cx),
                Doing::Reply(reply, w) => look
                    .unknown(model, services, &reply.draft)
                    .unwrap_or_else(|| self.answering(look, event, reply, w, cx)),
            },
            (None, None) => stack(),
        };
        stack()
            .child(kit::title(look.id("entry"), entry.title.clone()))
            .children(paragraphs(look, "about", about))
            .children(description.map(|words| look.text("description", words)))
            .when(!guests.is_empty(), |x| {
                x.child(kit::section(look.id("guests"), "Guests"))
                    .children(paragraphs(look, "guest", guests))
            })
            .child(actions)
    }

    fn about_event(
        &self,
        look: &Look,
        model: &Entity<Model>,
        services: &Services,
        event: &Event,
        cx: &Context<Self>,
    ) -> Div {
        let change = Change::of(event, access(services));
        let asked = Invite::of(event, access(services));
        let now = invite::own(event).map(|own| own.answer);
        let answers = (asked != Invite::No).then(|| {
            let can = asked == Invite::Yes;
            let draft = self.reply_draft(&Key::of(event), cx);
            let has_note = draft.is_some_and(|draft| !draft.is_empty());
            stack()
                .child(kit::section(look.id("invited"), "Do you come?"))
                .when(can, |x| x.child(self.answers(look, event, now, cx)))
                .when(can && has_note, |x| {
                    x.child(look.note(
                        "invited.draft",
                        "You wrote a note and didn’t send it. Choose an answer to go on.",
                    ))
                })
                .when(!can, |x| {
                    x.child(look.note("invited.allow", "Allow changes first to answer here."))
                })
                .when(!can && change != Change::Allow, |x| {
                    x.child(allow(look, model))
                })
        });
        let buttons = (change == Change::Yes).then(|| {
            let (own, key, asked) = (event.clone(), Key::of(event), Asked::of(event));
            let edit = cx.listener(move |this: &mut Self, _, w, cx| this.change(&own, w, cx));
            let gone = cx.listener(move |this: &mut Self, _, _, cx| {
                this.pick(Side::Delete(key.clone(), Reach::One, asked.clone()), cx);
            });
            line()
                .child(look.button("change", "Change", Kind::Main, edit))
                .child(look.button("delete", "Delete", Kind::Other, gone))
        });
        let host = self.host.clone();
        let there = event.url.clone().map(|url| {
            look.button(
                "open",
                "Open in Google Calendar",
                Kind::Quiet,
                move |_, _, cx| host.open_external(&url, cx),
            )
        });
        stack()
            .children(answers)
            .children(change.why_not().map(|why| look.note("why", why)))
            .when(change == Change::Allow, |x| x.child(allow(look, model)))
            .children(buttons)
            .child(line().children(there))
    }

    /// The three answers, and which of them it is.
    fn answers(&self, look: &Look, event: &Event, now: Option<Answer>, cx: &Context<Self>) -> Div {
        let buttons = invite::ANSWERS.map(|(answer, words)| {
            let event = event.clone();
            let say = cx.listener(move |this: &mut Self, _, w, cx| {
                this.reply(&event, answer, w, cx);
            });
            let name = format!("answer.{words}");
            look.choice(&name, words, now == Some(answer), say)
        });
        line().children(buttons)
    }

    /// An answer before it is sent: what for, with which words, and who gets a mail.
    fn answering(
        &self,
        look: &Look,
        event: &Event,
        reply: &Reply,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let reaches = invite::answerable(event);
        let reach = reaches.iter().map(|reach| {
            let reach = *reach;
            let choose = cx.listener(move |this: &mut Self, _, _, cx| {
                this.in_reply(|reply| reply.reach = reach, cx);
            });
            let words = invite::reach(reach);
            look.choice(
                &format!("reply.{words}"),
                words,
                reply.reach == reach,
                choose,
            )
        });
        let reach: Vec<_> = reach.collect();
        let notify = reply.notify;
        let tell = cx.listener(move |this: &mut Self, _, _, cx| {
            this.in_reply(|reply| reply.notify = !notify, cx);
        });
        let own = event.clone();
        let send = cx.listener(move |this: &mut Self, _, w, cx| this.respond(&own, w, cx));
        // They are two buttons, because a note can come while the pointer is down on the first one.
        let away = if reply.has_words() {
            let drop = cx.listener(|this: &mut Self, _, _, cx| this.drop_reply(cx));
            look.button("reply.discard", "Discard", Kind::Other, drop)
        } else {
            let key = reply.key.clone();
            let back = cx.listener(move |this: &mut Self, _, _, cx| {
                this.pick(Side::Entry(key.clone()), cx);
            });
            look.button("reply.no", "Cancel", Kind::Other, back)
        };
        stack()
            .child(kit::section(look.id("invited"), "Do you come?"))
            .child(self.answers(look, event, Some(reply.answer), cx))
            .when(!reach.is_empty(), |x| x.child(line().children(reach)))
            .child(reply.note.show(look.colors, w, cx))
            .child(look.choice("reply.notify", invite::TELL_ORGANIZER, notify, tell))
            .when(!notify, |x| x.child(look.note("reply.mail", MAIL_NOTICE)))
            .children(
                reply
                    .problem
                    .clone()
                    .map(|words| look.problem("reply.problem", words)),
            )
            .child(
                line()
                    .child(look.button("reply.send", "Send the answer", Kind::Main, send))
                    .child(away),
            )
    }

    fn confirm(&self, look: &Look, event: &Event, reach: Reach, cx: &Context<Self>) -> Div {
        let guests = invite::has_guests(event);
        let reaches = event.reaches.iter().map(|one| {
            let one = *one;
            let (key, asked) = (Key::of(event), Asked::of(event));
            let choose = cx.listener(move |this: &mut Self, _, _, cx| {
                this.pick(Side::Delete(key.clone(), one, asked.clone()), cx);
            });
            let words = invite::reach(one);
            look.choice(&format!("delete.{words}"), words, one == reach, choose)
        });
        let reaches: Vec<_> = reaches.collect();
        let question = invite::delete((!reaches.is_empty()).then_some(reach));
        let go = |notify: bool| {
            let event = event.clone();
            cx.listener(move |this: &mut Self, _, w, cx| {
                this.side = Side::None;
                w.focus(&this.focus, cx);
                this.send(delete(&event, reach, notify), "", cx);
                cx.notify();
            })
        };
        let key = Key::of(event);
        let keep = cx.listener(move |this: &mut Self, _, _, cx| {
            this.pick(Side::Entry(key.clone()), cx);
        });
        let buttons = if guests {
            line()
                .child(look.button(
                    "delete.tell",
                    "Delete and tell the guests",
                    Kind::Main,
                    go(true),
                ))
                .child(look.button(
                    "delete.yes",
                    "Delete without a mail",
                    Kind::Other,
                    go(false),
                ))
        } else {
            line().child(look.button("delete.yes", "Delete", Kind::Main, go(false)))
        };
        stack()
            .when(!reaches.is_empty(), |x| x.child(line().children(reaches)))
            .child(look.problem("delete.question", question))
            .when(guests, |x| x.child(look.note("delete.mail", MAIL_NOTICE)))
            .child(buttons.child(look.button("delete.no", "Keep it", Kind::Other, keep)))
    }

    fn about_meeting(
        &self,
        look: &Look,
        model: &Entity<Model>,
        services: &Services,
        meeting: &Meeting,
        now: i64,
    ) -> Div {
        let door = services.meetings().planned().door(&meeting.id, now);
        let door = door.map(|door| look.status("door", door.words(meeting, now)));
        let host = self.host.clone();
        let route = Route::object("meetings", "meeting", meeting.id.as_str()).ok();
        let open = look.button("meeting", "Open the meeting", Kind::Main, {
            move |event, w, cx| {
                if let Some(route) = &route {
                    host.open(route, place_of(event, cx), w, cx);
                }
            }
        });
        stack()
            .children(door)
            .child(line().child(open))
            .children(copy(look, model, services, meeting))
    }

    /// Which calendars are shown, and when to remind.
    fn settings(&self, look: &Look, model: &Entity<Model>, services: &Services) -> Div {
        let calendar = services.calendar();
        let all = calendar.calendars().get().into_iter().flatten().map(|one| {
            let (id, on) = (one.id.clone(), one.selected);
            let busy = one.role == aulora_api::calendar::Role::FreeBusy;
            let words = format!("{} {}", if on { "✓" } else { "○" }, one.name);
            let note = if on && one.synced_at.is_none() {
                Some("It is being read from Google for the first time.")
            } else if one.needs_access {
                Some("Connect Google Calendar again to see when others are busy.")
            } else if on && busy {
                Some("It only says when somebody is busy.")
            } else if on && one.limited {
                Some(LIMITED_NOTICE)
            } else {
                None
            };
            let press = press(model, move |services, accounts, now| {
                services.select_calendar(accounts, id.clone(), !on, now)
            });
            stack()
                .gap_1()
                .child(
                    look.button(&format!("calendar.{}", one.id), words, Kind::Other, press)
                        .aria_label(one.name.clone())
                        .aria_toggled(on.into())
                        .justify_start(),
                )
                .children(note.map(|note| look.note(&format!("calendar.{}.note", one.id), note)))
        });
        let all: Vec<_> = all.collect();
        let choices = REMINDERS.into_iter().map(Some).chain([None]);
        let choices = choices.map(|minutes| {
            let words = match minutes {
                None => "Never".to_owned(),
                Some(0) => "At the start".to_owned(),
                Some(minutes) => format!("{minutes} min before"),
            };
            let on = calendar.reminder() == minutes;
            let kind = if on { Kind::Main } else { Kind::Other };
            let press = press(model, move |services, accounts, now| {
                services.set_reminder(accounts, minutes, now)
            });
            let name = format!("remind.{}", minutes.map_or(-1, i32::from));
            look.button(&name, words, kind, press)
                .aria_toggled(on.into())
        });
        let choices: Vec<_> = choices.collect();
        let host = self.host.clone();
        let accounts = look.button("accounts", "Connected accounts", Kind::Quiet, {
            move |event: &ClickEvent, w: &mut Window, cx: &mut App| {
                if let Ok(route) = Route::home("connections") {
                    host.open(&route, place_of(event, cx), w, cx);
                }
            }
        });
        stack()
            .child(kit::section(look.id("calendars"), "Calendars"))
            .children(all)
            .child(kit::section(look.id("reminders"), "Remind me of events"))
            .child(look.note(
                "reminders.where",
                "On this computer, while Aulora is open. Aulora tells you about its own meetings \
                 on all of your devices.",
            ))
            .child(line().children(choices))
            .child(line().child(accounts))
    }

    fn form(
        &self,
        look: &Look,
        model: &Entity<Model>,
        services: &Services,
        form: &EventForm,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let colors = look.colors;
        let whole = form.is_whole();
        let turn = cx.listener(move |this: &mut Self, _, _, cx| {
            if let Side::Form(form) = &mut this.side {
                form.set_whole(!whole, cx);
            }
            this.changed(cx);
        });
        let calendars = services.calendar().calendars().get();
        let calendars = calendars.map(|all| writable(all)).unwrap_or_default();
        let pick = form.is_new() && calendars.len() > 1;
        let calendars = calendars.into_iter().filter(|_| pick).map(|one| {
            let id = one.id.clone();
            let on = one.id == *form.calendar();
            let choose = cx.listener(move |this: &mut Self, _, _, cx| {
                if let Side::Form(form) = &mut this.side {
                    form.set_calendar(id.clone());
                }
                this.changed(cx);
            });
            let kind = if on { Kind::Main } else { Kind::Other };
            look.button(
                &format!("event.in.{}", one.id),
                one.name.clone(),
                kind,
                choose,
            )
            .aria_toggled(on.into())
        });
        let calendars: Vec<_> = calendars.collect();
        let guests = form.guests().map(|notify| {
            let tell = cx.listener(move |this: &mut Self, _, _, cx| {
                if let Side::Form(form) = &mut this.side {
                    form.set_notify(!notify);
                }
                this.changed(cx);
            });
            stack()
                .gap_1()
                .child(line().child(look.choice("event.notify", invite::TELL_GUESTS, notify, tell)))
                .when(!notify, |x| x.child(look.note("event.mail", MAIL_NOTICE)))
        });
        let (reaches, reach) = form.reaches();
        let choices = reaches.iter().map(|one| {
            let one = *one;
            let choose = cx.listener(move |this: &mut Self, _, _, cx| {
                if let Side::Form(form) = &mut this.side {
                    form.set_reach(one);
                }
                this.changed(cx);
            });
            let words = invite::reach(one);
            look.choice(&format!("event.{words}"), words, one == reach, choose)
        });
        let choices: Vec<_> = choices.collect();
        let offset = model.read(cx).offset();
        let besides = invite::besides(reach, form.moves(&offset), form.guests().is_some());
        let shifted = form.is_shifted(&offset).then(|| {
            look.note(
                "event.shifted",
                "The clocks skip that time on this day, so it will be a bit later.",
            )
        });
        let [first, from, last, to] = &form.times;
        let pair = |day: &aulora_ui_gpui::Field, time: &aulora_ui_gpui::Field| {
            div()
                .flex()
                .gap_2()
                .w_full()
                .child(div().flex_1().min_w_0().child(day.show(colors, w, cx)))
                .when(!whole, |x| {
                    x.child(div().flex_1().min_w_0().child(time.show(colors, w, cx)))
                })
        };
        let heading = if form.is_new() {
            "New event"
        } else {
            "Change event"
        };
        let before = form.before(today(model, cx), &offset);
        let before = before.map(|words| format!("This changes {words}."));
        let save = cx.listener(|this: &mut Self, _, w, cx| this.save(w, cx));
        let gone = cx.listener(|this: &mut Self, _, _, cx| this.forget(cx));
        let online = services.is_online();
        stack()
            .child(kit::title(look.id("event"), heading))
            .children(before.map(|words| look.note("event.before", words)))
            .when(!choices.is_empty(), |x| x.child(line().children(choices)))
            .children(besides.map(|words| look.note("event.besides", words)))
            .child(form.title.show(colors, w, cx))
            .child(look.choice("event.whole", "Whole days", whole, turn))
            .child(pair(first, from))
            .child(pair(last, to))
            .children(shifted)
            .child(form.place.show(colors, w, cx))
            .child(form.description.show(colors, w, cx))
            .children((!calendars.is_empty()).then(|| line().children(calendars)))
            .children(guests)
            .children(
                form.problem
                    .clone()
                    .map(|words| look.problem("event.problem", words)),
            )
            .when(!online, |x| {
                x.child(look.note(
                    "event.offline",
                    "You’re offline. It is saved in Google Calendar once you’re connected.",
                ))
            })
            .child(
                line()
                    .child(look.button("event.save", "Save", Kind::Main, save))
                    .child(look.button("event.discard", "Discard", Kind::Other, gone)),
            )
    }
}

/// Where a time is on a day, from midnight on.
fn high(minutes: u16) -> Pixels {
    kit::space(HOUR) * (f32::from(minutes) / 60.)
}

/// `#rrggbb`.
fn hex(color: &str) -> Option<gpui::Rgba> {
    let digits = color.strip_prefix('#').filter(|digits| digits.len() == 6)?;
    u32::from_str_radix(digits, 16).ok().map(gpui::rgb)
}

fn today(model: &Entity<Model>, cx: &App) -> Date {
    let (offset, now) = clock(model, cx);
    local(now, &offset).0
}

fn is_connected(services: &Services) -> bool {
    services.links().active(Service::GoogleCalendar).is_some()
}

fn access(services: &Services) -> Option<Access> {
    services.links().active(Service::GoogleCalendar)?.access
}

/// Whether someone can add an event here.
fn writes(services: &Services) -> bool {
    let calendars = services.calendar().calendars().get();
    let some = calendars.is_some_and(|all| !writable(all).is_empty());
    some && access(services) == Some(Access::Write)
}

/// Goes to Google for the right to change the calendar.
fn allow(look: &Look, model: &Entity<Model>) -> Div {
    let go = press(model, |services, accounts, now| {
        services.connect(accounts, Service::GoogleCalendar, Access::Write, now)
    });
    line().child(look.button("allow", "Allow changes", Kind::Main, go))
}

/// The switch that puts a meeting into the person's own calendar. Nothing without one.
pub fn copy(
    look: &Look,
    model: &Entity<Model>,
    services: &Services,
    meeting: &Meeting,
) -> Option<Div> {
    let id: Id = meeting.id.clone();
    if !is_connected(services) {
        return None;
    }
    if access(services) != Some(Access::Write) {
        return Some(
            stack()
                .child(look.note(
                    "copy.allow",
                    "To put meetings into your own calendar, allow changes first.",
                ))
                .child(allow(look, model)),
        );
    }
    let on = meeting.copied;
    let own = model.clone();
    let turn = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
        own.update(cx, |model, cx| {
            let zone = (!on).then(|| model.zone().to_owned());
            let id = id.clone();
            model.drive(cx, |services, accounts, now| {
                services.copy_meeting(accounts, id, zone, now)
            });
        });
    };
    Some(
        stack()
            .child(line().child(look.choice("copy", "In my Google Calendar", on, turn)))
            .child(look.note("copy.notice", COPY_NOTICE)),
    )
}

impl OfAccount for CalendarView {
    fn host(&self) -> &Host {
        &self.host
    }
    fn model(&self) -> Option<&Entity<Model>> {
        self.model.as_ref()
    }
    fn attach(&mut self, model: Entity<Model>, cx: &mut Context<Self>) {
        self._follows = Some(cx.observe(&model, |this, _, cx| {
            this.follow(cx);
            this.look(cx);
            cx.notify();
        }));
        if !std::mem::replace(&mut self.begun, true) {
            self.on = today(&model, cx);
        }
        model.update(cx, |model, cx| {
            model.drive(cx, |services, accounts, now| {
                services.open_draft(accounts, DRAFT, now)
            });
        });
        self.model = Some(model);
        self.look(cx);
    }
}

impl Focusable for CalendarView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for CalendarView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let missing = find_account(self, cx);
        let look = Look::new(&self.host, "calendar", cx);
        let alone = |column: Div| -> AnyElement {
            kit::page(look.id("page"), "Calendar")
                .track_focus(&self.focus)
                .child(column)
                .into_any_element()
        };
        let model = self.model.clone();
        let services = model.as_ref().and_then(|model| model.read(cx).services(cx));
        let (Some(model), Some(services)) = (&model, services) else {
            return alone(kit::column().child(look.text("missing.account", missing)));
        };
        let (offset, now) = clock(model, cx);
        let (today, minutes) = local(now, &offset);
        let range = self.range(model, cx);
        let planned = services.meetings();
        let meetings: Vec<Meeting> = planned
            .planned()
            .all()
            .iter()
            .chain(planned.past())
            .cloned()
            .collect();
        let entries = services.calendar().entries(range, &meetings, &offset);
        if let Some(wanted) = &self.wanted
            && let Some(entry) = entries.iter().find(|entry| entry.key.mark() == *wanted)
        {
            self.side = Side::Entry(entry.key.clone());
            self.wanted = None;
        }
        let days = self.view.days(self.on, FIRST);
        let plans = plan(&entries, days, &offset);
        let shown = match self.view {
            View::Month => self.month(&look, &entries, &plans, today, cx),
            View::Agenda => self.agenda(&look, &entries, &plans, today, cx),
            View::Day | View::Week => self.hours(&look, &entries, &plans, today, minutes, cx),
        };
        // What the arrow keys lead to, for whoever doesn't see it.
        let on = plans.iter().find(|plan| plan.date == self.on);
        let hours = matches!(self.view, View::Day | View::Week);
        let said = on.map(|plan| {
            // Of a half hour, what takes place then.
            let then = |piece: &&Piece| {
                let whole = piece.to == 0;
                !hours || whole || (piece.from < self.slot + 30 && piece.to > self.slot)
            };
            let all = plan.pieces().filter(then).map(|piece| {
                let entry = &entries[piece.entry];
                entry.words(today, &offset)
            });
            let all: Vec<_> = all.collect();
            let what = if all.is_empty() {
                "nothing".into()
            } else {
                all.join("; ")
            };
            let day = self.on.long(today);
            match hours {
                true => format!("{day}, {}: {what}", show_clock(self.slot)),
                false => format!("{day}: {what}"),
            }
        });
        let help = if !hours {
            "Days. Arrow keys choose one, Enter opens it."
        } else if writes(services) {
            "Days and half hours. Left and right choose the day, up and down the time. Enter \
             begins an event there."
        } else {
            "Days and half hours. Left and right choose the day, up and down the time."
        };
        let unconnected = services.links().all().get().is_some() && !is_connected(services);
        let connect = unconnected.then(|| {
            let host = self.host.clone();
            line()
                .child(
                    look.note(
                        "unconnected",
                        "Connect Google Calendar to see your events beside the meetings.",
                    )
                    .flex_1(),
                )
                .child(look.button(
                    "connect",
                    "Connected accounts",
                    Kind::Other,
                    move |event, w, cx| {
                        if let Ok(route) = Route::home("connections") {
                            host.open(&route, place_of(event, cx), w, cx);
                        }
                    },
                ))
        });
        let head = self.head(&look, model, services, cx).children(connect);
        let side = self.side(&look, model, services, &entries, w, cx);
        div()
            .id(look.id("page"))
            .on_key_down(cx.listener(Self::key))
            .flex()
            .size_full()
            .bg(kit::color(look.colors.chat))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(head)
                    .child(
                        div()
                            .id(look.id("grid"))
                            .track_focus(&self.focus)
                            .role(Role::Grid)
                            .aria_label(help)
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .child(shown),
                    )
                    .children(said.map(|words| kit::spoken(look.id("said"), words))),
            )
            .children(side)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_color_of_google_is_read_or_left_out() {
        assert_eq!(hex("#336699"), Some(gpui::rgb(0x33_66_99)));
        for bad in ["336699", "#3369", "#gggggg", ""] {
            assert_eq!(hex(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_day_has_an_address() {
        let day = Date::parse("2027-03-01").unwrap();
        let route = Route::object("calendar", "day", "2027-03-01").unwrap();
        assert_eq!(place(&route), Some((day, None)));
        let key = Key::Meeting(Id::new("roadmap").unwrap());
        let route = route_of(day, &key).unwrap();
        assert_eq!(place(&route), Some((day, Some(key.mark()))));
        let odd = Route::object("calendar", "event", "2027-03-01").unwrap();
        assert_eq!(place(&odd), None);
    }
}
