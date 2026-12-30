//! One tab about calls: the call that someone is in, the way into one, or those that go on.
use super::{
    Calling, above, before::Before, elapsed, name, pictures::Pictures, place, removed::Removed,
    share::Picker,
};
use crate::{people::People, workspace::place_of};
use aulora_account::Account;
use aulora_api::{
    Id,
    access::{Addon, ChannelKind, Permission},
    calls::{Call, RemoveFromCall, Silence},
    transcripts::{StartTranscript, StopTranscript},
};
use aulora_calls::{
    Service, Unsent,
    stage::{Kind as Shown, Place, Stage},
    words,
};
use aulora_media::{
    control::{CallSnapshot, Refusal, UserId},
    engine::{CallView, Command, ParticipantView, Phase, Problem, TileKey},
    transcriber::{StoppedBecause, TranscriberState},
    transport::Source,
};
use aulora_ui_connections::{GuestsView, Hosted};
use aulora_ui_gpui::{
    features::{self, Host},
    kit::{self, Kind},
};
use aulora_workspace::Route;
use gpui::{
    AnyElement, Context, Div, Entity, EntityId, FocusHandle, KeyDownEvent, MouseButton, ObjectFit,
    PromptButton, PromptLevel, Role, SharedString, Stateful, Subscription, Task, Window, canvas,
    div, img, prelude::*,
};
use std::collections::HashSet;

/// What stands beside the stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Beside {
    People,
    Guests,
    Devices,
}

pub struct CallsView {
    pub(super) people: Entity<People>,
    pub(super) calling: Entity<Calling>,
    pub(super) pictures: Entity<Pictures>,
    pub(super) host: Host,
    pub(super) focus: FocusHandle,
    /// Nothing on the feature's home.
    pub(super) channel: Option<Id>,
    /// The way into a call, while someone looks at it.
    pub(super) before: Option<Before>,
    /// Why the last click did nothing.
    pub(super) unsent: Option<SharedString>,
    pub(super) picker: Option<Picker>,
    pub(super) meter: Option<Task<()>>,
    /// The page before a call shows how someone sounds and looks, too.
    pub(super) tunes: bool,
    beside: Option<Beside>,
    pub(super) removed: Removed,
    /// Beside the stage, with whose guests they are.
    guests: Option<(Hosted, Entity<GuestsView>)>,
    stage: Stage,
    /// Of the button for push-to-talk.
    talk: FocusHandle,
    talking: bool,
    /// Somebody could read what this tab shows, the last time that anything changed.
    looks: bool,
    /// Names this tab to what all tabs share.
    tab: EntityId,
    _follows: Vec<Subscription>,
}

impl CallsView {
    pub fn new(
        people: Entity<People>,
        calling: Entity<Calling>,
        host: Host,
        channel: Option<Id>,
        cx: &mut Context<Self>,
    ) -> Self {
        let pictures = calling.read(cx).pictures.clone();
        let mut follows = vec![
            cx.observe(&people, |_, _, cx| cx.notify()),
            cx.observe(&calling, |this, _, cx| {
                this.follow_guests(cx);
                cx.notify();
            }),
            cx.observe(&pictures, |_, _, cx| cx.notify()),
            cx.on_release(|this, cx| {
                // Its tab is closed. Nothing of it may stay open or be loaded.
                let tab = this.tab;
                this.pictures
                    .update(cx, |all, cx| all.keep(tab, &HashSet::new(), cx));
                let had_checks = this.before.as_ref().is_some_and(Before::is_checking);
                let (picker, talking) = (this.picker.take(), this.talking);
                this.calling.update(cx, |calling, cx| {
                    calling.notice(tab, false, cx);
                    if had_checks {
                        calling.tell(Command::TestMicrophone(false), cx);
                        calling.tell(Command::TestCamera(false), cx);
                    }
                    if talking {
                        calling.tell(Command::Talk(false), cx);
                    }
                });
                if let Some(picker) = picker {
                    picker.close(cx);
                }
            }),
        ];
        follows.extend(host.observe(cx, |this, cx| {
            if !this.host.is_shown(cx) {
                this.hide(cx);
            }
            let looks = this.host.is_looked_at(cx);
            if std::mem::replace(&mut this.looks, looks) != looks {
                if !looks {
                    this.overlook(cx);
                }
                // A notice that counts begins with a frame.
                cx.notify();
            }
        }));
        Self {
            tab: cx.entity_id(),
            before: channel.as_ref().map(Before::of_channel),
            people,
            calling,
            pictures,
            host,
            focus: cx.focus_handle().tab_stop(true),
            channel,
            unsent: None,
            picker: None,
            meter: None,
            tunes: false,
            beside: None,
            removed: Removed::default(),
            guests: None,
            stage: Stage::default(),
            talk: cx.focus_handle().tab_stop(true),
            talking: false,
            looks: false,
            _follows: follows,
        }
    }

    /// Another tab is in front of this one.
    fn hide(&mut self, cx: &mut Context<Self>) {
        self.end_checks(cx);
        self.hold_to_talk(false, cx);
        let tab = self.tab;
        self.pictures
            .update(cx, |all, cx| all.keep(tab, &HashSet::new(), cx));
        self.overlook(cx);
    }

    /// Nobody reads the notice about the transcript here now, so its time begins anew later.
    fn overlook(&self, cx: &mut Context<Self>) {
        let tab = self.tab;
        self.calling
            .update(cx, |calling, cx| calling.notice(tab, false, cx));
    }

    pub(super) fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("calls.{name}"))
    }

    pub(super) fn account<'a>(&self, cx: &'a gpui::App) -> Option<&'a Account> {
        let server = self.host.server(cx)?;
        self.people.read(cx).account(&server)
    }

    /// False if it went nowhere, and then the page says why.
    pub(super) fn command(&mut self, command: Command, cx: &mut Context<Self>) -> bool {
        let sent = match self.account(cx).map(|account| account.number) {
            Some(number) => self.calling.update(cx, |calling, cx| {
                calling.refused = None;
                calling.send(number, command, cx)
            }),
            None => Err(Unsent::NoAccount),
        };
        self.unsent = sent.err().map(|why| words::unsent(why).into());
        cx.notify();
        sent.is_ok()
    }

    pub(super) fn close_panel(&mut self, cx: &mut Context<Self>) {
        (self.beside, self.guests) = (None, None);
        self.meter = None;
        if let Some(picker) = self.picker.take() {
            picker.close(cx);
        }
        cx.notify();
    }

    fn open_panel(&mut self, beside: Beside, cx: &mut Context<Self>) {
        let again = self.beside == Some(beside);
        self.close_panel(cx);
        if !again {
            self.beside = Some(beside);
            self.run_meter(beside == Beside::Devices, cx);
            self.follow_guests(cx);
        }
    }

    /// The panel with the guests goes with the call. Another call has other ones.
    fn follow_guests(&mut self, cx: &mut Context<Self>) {
        if self.beside != Some(Beside::Guests) {
            return;
        }
        let hosted = self.calling.read(cx).hosted(cx).cloned();
        let known = self.guests.as_ref().map(|(hosted, _)| hosted);
        if known == hosted.as_ref() && hosted.is_some() {
            return;
        }
        let guests = hosted.and_then(|hosted| {
            let view = GuestsView::open(&self.host, hosted.clone(), cx)?;
            Some((hosted, view))
        });
        if guests.is_none() {
            self.beside = None;
        }
        self.guests = guests;
    }

    pub(super) fn act(
        &self,
        name: &str,
        words: impl Into<SharedString>,
        kind: Kind,
        cx: &Context<Self>,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        kit::button(self.host.colors(cx), self.id(name), words, kind, true)
            .on_click(cx.listener(move |this, _, w, cx| act(this, w, cx)))
    }

    /// A button that says one thing to the engine.
    fn tells(
        &self,
        name: &str,
        words: &'static str,
        kind: Kind,
        command: Command,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.act(name, words, kind, cx, move |this, _, cx| {
            this.command(command.clone(), cx);
        })
        .into_any_element()
    }

    /// Things that belong together, with a name for screen readers.
    pub(super) fn group(&self, id: &str, name: impl Into<SharedString>) -> Stateful<Div> {
        let id = self.id(id);
        div()
            .id(id.clone())
            .accessibility_id(id)
            .role(Role::Group)
            .aria_label(name)
    }

    /// Notes how large a picture is drawn, because it is loaded in that size.
    pub(super) fn measured(&self, tile: TileKey, _: &Context<Self>) -> impl IntoElement + use<> {
        let (pictures, tab) = (self.pictures.clone(), self.tab);
        canvas(
            move |bounds, w, cx| {
                let scale = w.scale_factor();
                let pixels = |side: gpui::Pixels| (side.as_f32() * scale).max(0.) as u32;
                let size = (pixels(bounds.size.width), pixels(bounds.size.height));
                pictures.update(cx, |all, cx| all.want(tab, tile, size, cx));
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full()
    }

    /// What stands at the right, with a way to close it.
    pub(super) fn panel(&self, title: &'static str, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.host.colors(cx);
        let close = self.act("panel.close", "Close", Kind::Quiet, cx, |this, _, cx| {
            this.close_panel(cx);
        });
        self.group("panel", title)
            .flex()
            .flex_col()
            .flex_none()
            .w(kit::space(72))
            .max_w_full()
            .h_full()
            .overflow_y_scroll()
            .gap_3()
            .p_4()
            .bg(kit::color(colors.surface_1))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .child(kit::section(self.id("panel.title"), title)),
                    )
                    .child(close.aria_label(format!("Close {title}"))),
            )
    }

    /// The question about a call on another device, and why the last one ended.
    fn outcome(&self, view: &CallView, cx: &Context<Self>) -> Vec<AnyElement> {
        let colors = self.host.colors(cx);
        let row = |buttons: [AnyElement; 2]| {
            let row = div().flex().flex_wrap().gap_2().children(buttons);
            row.into_any_element()
        };
        let mut all = vec![];
        if view.elsewhere.is_some() {
            let id = self.id("elsewhere");
            all.push(kit::status(colors, id, words::ELSEWHERE, true).into_any_element());
            all.push(row([
                self.tells("move", "Move it here", Kind::Main, Command::TakeOver, cx),
                self.tells("stay", "Leave it there", Kind::Other, Command::Dismiss, cx),
            ]));
        }
        if let Some(Refusal::InUse { again, count }) = &view.refusal {
            let words = words::in_use(*count);
            all.push(kit::status(colors, self.id("in_use"), words, true).into_any_element());
            let again = Command::Join(again.clone());
            all.push(row([
                self.tells("claim", "Start the meeting", Kind::Main, again, cx),
                self.tells("dismiss", "Cancel", Kind::Other, Command::Dismiss, cx),
            ]));
            return all;
        }
        let ended = view.refusal.as_ref().map(words::refusal);
        if let Some(words) = ended.or(words::notice(view)) {
            all.push(kit::status(colors, self.id("ended"), words, true).into_any_element());
            let close = self.tells("dismiss", "Close", Kind::Other, Command::Dismiss, cx);
            all.push(div().flex().child(close).into_any_element());
        }
        all
    }

    // The list.

    /// The calls that go on, and the voice channels in which one can begin.
    fn list(&self, account: &Account, cx: &Context<Self>) -> Vec<AnyElement> {
        let colors = self.host.colors(cx);
        let calls = self.people.read(cx).calls().of(account.number);
        let service = calls.map_or(Service::Unknown, |calls| calls.service(&account.lists));
        let mut all = vec![kit::title(self.id("title"), "Calls").into_any_element()];
        let live: Vec<&Call> = calls.into_iter().flat_map(|calls| calls.live()).collect();
        for call in &live {
            all.push(self.entry(call, account, cx));
        }
        let nothing = match service {
            Service::Unknown => Some("Loading…"),
            Service::Off(off) => Some(off.sentence()),
            Service::On => None,
        };
        if let Some(words) = nothing {
            all.push(kit::status(colors, self.id("nothing"), words, false).into_any_element());
            return all;
        }
        let has_call = |id: &Id| live.iter().any(|call| call.channel.as_ref() == Some(id));
        let mut quiet: Vec<_> = account
            .lists
            .channels()
            .filter(|channel| channel.kind == ChannelKind::Voice && !channel.archived)
            .filter(|channel| channel.permissions.has(Permission::Connect))
            .filter(|channel| !has_call(&channel.id))
            .collect();
        quiet.sort_by_key(|channel| (channel.position, &channel.id));
        for channel in &quiet {
            let title = account.lists.title(channel);
            let id = channel.id.clone();
            let begin = self
                .act(
                    &format!("begin.{id}"),
                    "Call",
                    Kind::Other,
                    cx,
                    move |this, _, cx| {
                        this.before = Some(Before::of_channel(&id));
                        this.unsent = None;
                        cx.notify();
                    },
                )
                .aria_label(format!("Begin a call in {title}"));
            let about = self.id(&format!("about.{}", channel.id));
            all.push(self.line(about, title, "Nobody is in the call.".into(), begin, cx));
        }
        if live.is_empty() && quiet.is_empty() {
            let words = "Nobody is in a call. Begin one in a conversation.";
            all.push(kit::status(colors, self.id("nothing"), words, false).into_any_element());
        }
        all
    }

    fn line(
        &self,
        id: SharedString,
        title: String,
        about: String,
        button: Stateful<Div>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let text = div()
            .flex_1()
            .min_w_0()
            .child(div().truncate().child(title));
        div()
            .flex()
            .items_center()
            .gap_3()
            .w_full()
            .child(text.child(kit::note(self.host.colors(cx), id, about)))
            .child(button)
            .into_any_element()
    }

    fn entry(&self, call: &Call, account: &Account, cx: &Context<Self>) -> AnyElement {
        let title = place(account, call.channel.as_ref()).to_string();
        let before = call.clone();
        let join = self
            .act(
                &format!("join.{}", call.id),
                "Join",
                Kind::Other,
                cx,
                move |this, _, cx| {
                    this.before = Some(Before::of_call(&before));
                    this.unsent = None;
                    cx.notify();
                },
            )
            .aria_label(format!("Join the call in {title}"));
        let about = self.id(&format!("about.{}", call.id));
        let people = words::people_in(call.participants.len());
        self.line(about, title, people, join, cx)
    }

    // The call.

    fn head(
        &self,
        call: Option<&CallSnapshot>,
        view: &CallView,
        account: &Account,
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = self.host.colors(cx);
        let channel = call.and_then(|call| Id::new(call.channel.as_ref()?.0.as_str()));
        let calling = self.calling.read(cx);
        let title = call.map_or("Call".into(), |_| calling.place(account, channel.as_ref()));
        let meeting = calling.meeting.as_ref().filter(|_| call.is_some());
        let meeting = meeting.and_then(|(id, _)| {
            let route = Route::object("meetings", "meeting", id.as_str()).ok()?;
            let words = "About the meeting";
            let open = self.act(
                "call.meeting",
                words,
                Kind::Other,
                cx,
                move |this, w, cx| {
                    this.host.open(&route, features::Place::OtherPane, w, cx);
                },
            );
            Some(open)
        });
        let state = match (view.phase, call) {
            (Phase::Connected, Some(call)) => {
                let seconds = elapsed(account, call.started_at).as_secs();
                let people = match view.participants.len() {
                    1 => "Only you are here".to_owned(),
                    many => words::people_in(many),
                };
                // The clock isn't said, because it would never be quiet.
                format!("{people} · {}:{:02}", seconds / 60, seconds % 60)
            }
            (phase, _) => words::phase(phase).unwrap_or_default().to_owned(),
        };
        let spoken = words::phase(view.phase).unwrap_or_default();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .px_6()
            .py_3()
            .border_b_1()
            .border_color(kit::color(colors.border))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(kit::title(self.id("call.title"), title))
                    .child(kit::note(colors, self.id("call.state"), state)),
            )
            .children(meeting)
            .child(kit::spoken(self.id("call.phase"), spoken))
            .into_any_element()
    }

    /// The notice about the transcript, and what doesn't work.
    fn notices(&self, view: &CallView, cx: &Context<Self>) -> Vec<AnyElement> {
        let colors = self.host.colors(cx);
        let mut all = vec![];
        if let Some(about) = &view.transcription {
            let out = view.transcriber == TranscriberState::KeptOut;
            let transcript = about.transcript.clone();
            let choice = if out { "Let my voice in" } else { "Opt out" };
            let choice = match view.transcriber {
                TranscriberState::Stopped(StoppedBecause::Unsupported) => None,
                _ => {
                    let command = Command::OptOut(transcript, !out);
                    Some(self.tells("transcript.out", choice, Kind::Other, command, cx))
                }
            };
            let again = matches!(
                view.transcriber,
                TranscriberState::Stopped(
                    StoppedBecause::NoModel
                        | StoppedBecause::Rejected
                        | StoppedBecause::Unreachable
                )
            );
            let again = again.then(|| {
                let command = Command::TranscribeAgain;
                self.tells("transcript.again", "Try again", Kind::Other, command, cx)
            });
            let parts = [
                Some(words::TRANSCRIBED),
                words::own_voice(view),
                words::unheard(view),
            ];
            let words = parts.into_iter().flatten().collect::<Vec<_>>().join(" ");
            let notice = div()
                .flex()
                .flex_col()
                .gap_2()
                .child(kit::status(colors, self.id("transcript"), words, true))
                .child(div().flex().gap_2().children(choice).children(again));
            all.push(notice.into_any_element());
        }
        if self.live(view, cx).is_some_and(|call| call.unrung) {
            let words = kit::status(colors, self.id("unrung"), words::UNRUNG, true);
            all.push(words.into_any_element());
        }
        if view.alone_seconds.is_some() {
            let stay = self.tells("alone.stay", "Stay", Kind::Other, Command::Stay, cx);
            let notice = div()
                .flex()
                .flex_col()
                .gap_2()
                .child(kit::status(colors, self.id("alone"), words::ALONE, true))
                .child(div().flex().child(stay));
            all.push(notice.into_any_element());
        }
        if let Some(words) = self.calling.read(cx).reduced() {
            let undo = Command::UndoReduction;
            let undo = self.tells("reduced.undo", "Undo", Kind::Other, undo, cx);
            let read = self.act("reduced.read", "Dismiss", Kind::Other, cx, |this, _, cx| {
                this.calling
                    .update(cx, |calling, cx| calling.accept_reduction(cx));
            });
            let notice = div()
                .flex()
                .flex_col()
                .gap_2()
                .child(kit::status(colors, self.id("reduced"), words, true))
                .child(div().flex().gap_2().child(undo).child(read));
            all.push(notice.into_any_element());
        }
        let waits = self.calling.read(cx).guests_wait(cx);
        // The panel says it too, with the answers.
        if let Some(words) = waits.filter(|_| self.beside != Some(Beside::Guests)) {
            let show = self.act(
                "guests.show",
                "Show guests",
                Kind::Main,
                cx,
                |this, _, cx| {
                    this.open_panel(Beside::Guests, cx);
                },
            );
            let notice = div()
                .flex()
                .flex_col()
                .gap_2()
                .child(kit::status(colors, self.id("guests.wait"), words, true))
                .child(div().flex().child(show));
            all.push(notice.into_any_element());
        }
        all.extend(self.background_question(view, cx));
        all.extend(self.background_offer(view, cx));
        let said = view.problems.iter();
        let said = said.filter(|one| **one != Problem::BackgroundUnavailable);
        let said = said.map(words::problem);
        let said = said.map(SharedString::from);
        let said = said.chain(self.calling.read(cx).refused.clone());
        for (at, words) in said.enumerate() {
            let id = self.id(&format!("problem.{at}"));
            all.push(kit::status(colors, id, words, true).into_any_element());
        }
        let others = |one: &Problem| *one != Problem::BackgroundUnavailable;
        if view.problems.iter().any(others) {
            let close = self.tells(
                "problem.dismiss",
                "Dismiss",
                Kind::Other,
                Command::Dismiss,
                cx,
            );
            all.push(div().flex().child(close).into_any_element());
        }
        all
    }

    /// What someone does in words, beside their name.
    fn state(person: &ParticipantView) -> &'static str {
        let row = &person.row;
        match row.media {
            _ if row.silenced => "Muted by a moderator",
            media if media.deafened => "Can’t hear",
            media if media.muted => "Muted",
            _ if person.speaking => "Speaking",
            _ => "",
        }
    }

    /// A name with that. Who speaks isn't in it, because it would never be quiet then.
    fn spoken(name: &str, state: &str) -> String {
        match state {
            "" | "Speaking" => name.to_owned(),
            state => format!("{name}, {state}"),
        }
    }

    /// What each place on the stage shows, if there is a picture for it.
    fn picture_of(place: &Place, view: &CallView) -> Option<TileKey> {
        let mut people = view.participants.iter();
        let person = people.find(|one| one.row.identity.0 == place.tile.identity)?;
        match place.tile.kind {
            _ if place.is_left => None,
            Shown::Share => Some(person.tile(Source::Share)),
            Shown::Person => person.row.media.camera.then(|| person.tile(Source::Camera)),
        }
    }

    fn tile(
        &self,
        place: &Place,
        view: &CallView,
        account: &Account,
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = self.host.colors(cx);
        let tile = &place.tile;
        let mut people = view.participants.iter();
        let person = people.find(|one| one.row.identity.0 == tile.identity);
        let is_share = tile.kind == Shown::Share;
        let who = person.map_or("…".into(), |person| name(account, &person.row));
        let title = if is_share {
            format!("{who}’s screen")
        } else {
            who.clone()
        };
        let state = match person {
            _ if place.is_left && is_share => "Not shared any more",
            _ if place.is_left => "Left the call",
            Some(person) if !is_share => Self::state(person),
            _ => "",
        };
        let speaks = !is_share && person.is_some_and(|person| person.speaking);
        let key = Self::picture_of(place, view);
        let picture = key
            .as_ref()
            .and_then(|key| self.pictures.read(cx).get(key))
            .map(|picture| {
                let fit = if is_share {
                    ObjectFit::Contain
                } else {
                    ObjectFit::Cover
                };
                img(picture).absolute().size_full().object_fit(fit)
            });
        let kind = if is_share { "share" } else { "person" };
        let id = format!("tile.{}.{kind}", tile.identity);
        let waits = (is_share && picture.is_none() && !place.is_left)
            .then(|| kit::note(colors, self.id(&format!("{id}.waits")), "Loading…").w_auto());
        let face = (picture.is_none() && !is_share).then(|| kit::face(colors, &who, 16));
        let own = tile.clone();
        let pinned = self.stage.is_pinned(tile);
        let words = if pinned { "Put back" } else { "Put in front" };
        let pin = self
            .act(
                &format!("{id}.pin"),
                words,
                Kind::Quiet,
                cx,
                move |this, _, cx| {
                    this.stage.pin(&own);
                    cx.notify();
                },
            )
            .aria_label(format!("{words}: {title}"));
        let label = div()
            .absolute()
            .left_0()
            .bottom_0()
            .right_0()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .bg(kit::color(colors.surface_1))
            .child(div().truncate().child(title.clone()))
            .child(kit::muted(colors, state).w_auto().whitespace_nowrap())
            .child(div().flex_1())
            .child(pin);
        let spoken = Self::spoken(&title, state);
        let edge = if speaks {
            colors.secondary
        } else {
            colors.border
        };
        self.group(&id, spoken)
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .rounded(kit::space(2))
            .border_2()
            .border_color(kit::color(edge))
            .bg(kit::color(colors.surface_2))
            .children(face)
            .children(waits)
            .children(picture)
            .children(key.map(|key| self.measured(key, cx)))
            .child(label)
            .into_any_element()
    }

    /// Everyone, with what is large above the others.
    fn stage(&self, view: &CallView, account: &Account, cx: &Context<Self>) -> AnyElement {
        let places = self.stage.places();
        let front = self.stage.front();
        let front = places.iter().find(|place| Some(&place.tile) == front);
        let rest: Vec<_> = places
            .iter()
            .filter(|place| front.is_none_or(|front| front.tile != place.tile))
            .collect();
        let tiles = |some: &[&Place]| {
            let tiles = some.iter().map(|place| self.tile(place, view, account, cx));
            div()
                .flex()
                .w_full()
                .min_h_0()
                .gap_2()
                .children(tiles.collect::<Vec<_>>())
        };
        let news = self.stage.has_news().then(|| {
            let words = "Show who and what is new";
            self.act("stage.news", words, Kind::Other, cx, |this, _, cx| {
                this.stage.settle();
                cx.notify();
            })
        });
        let body = div().flex().flex_col().flex_1().min_h_0().w_full().gap_2();
        let body = match front {
            Some(front) => {
                let small = (!rest.is_empty()).then(|| tiles(&rest).flex_none().h(kit::space(32)));
                body.child(tiles(&[front]).flex_1()).children(small)
            }
            None => {
                // As square as it gets.
                let across = (1..).find(|n| n * n >= rest.len()).unwrap_or(1);
                body.children(rest.chunks(across).map(|some| tiles(some).flex_1()))
            }
        };
        self.group("stage", "In the call")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p_4()
            .gap_2()
            // Nothing moves away from whoever is about to click on it.
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                this.stage.hold(*over);
                cx.notify();
            }))
            .child(body)
            .children(news.map(|news| div().flex().flex_none().child(news)))
            .into_any_element()
    }

    fn hold_to_talk(&mut self, talking: bool, cx: &mut Context<Self>) {
        if self.talking != talking {
            self.talking = talking;
            self.calling
                .update(cx, |calling, cx| calling.tell(Command::Talk(talking), cx));
            cx.notify();
        }
    }

    /// For push-to-talk: heard while it is held down, with the pointer or a key.
    fn talk_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.host.colors(cx);
        let is_key = |key: &str| key == "space" || key == "enter";
        kit::button(
            colors,
            self.id("talk"),
            "Hold to talk, or hold Space",
            Kind::Main,
            true,
        )
        .track_focus(&self.talk)
        .aria_toggled(self.talking.into())
        .when(self.talking, |x| {
            x.border_color(kit::color(colors.secondary))
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.hold_to_talk(true, cx)),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.hold_to_talk(false, cx)),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.hold_to_talk(false, cx)),
        )
        .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
            if is_key(&e.keystroke.key) {
                this.hold_to_talk(true, cx);
                cx.stop_propagation();
            }
        }))
        .on_key_up(cx.listener(move |this, e: &gpui::KeyUpEvent, _, cx| {
            if is_key(&e.keystroke.key) {
                this.hold_to_talk(false, cx);
            }
        }))
    }

    /// The way to the transcript of the call that goes on, or of the last one, for whoever may
    /// read it.
    fn written(&self, account: &Account, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let transcript = self.calling.read(cx).written(account.number)?;
        let lists = &account.lists;
        let has_addon = lists
            .workspace()
            .is_some_and(|about| about.addons.contains(&Addon::Transcription));
        let reads = lists
            .me()
            .is_some_and(|me| me.owner || me.permissions.has(Permission::ViewTranscripts));
        if !has_addon || !reads {
            return None;
        }
        let route = Route::object("meetings", "transcript", transcript.as_str()).ok()?;
        let (host, id) = (self.host.clone(), self.id("transcript.read"));
        let button = kit::button(
            self.host.colors(cx),
            id,
            "Open the transcript",
            Kind::Other,
            true,
        );
        Some(button.on_click(move |event, w, cx| host.open(&route, place_of(event, cx), w, cx)))
    }

    /// After a call: its transcript, until someone puts this away.
    fn afterwards(&self, account: &Account, cx: &Context<Self>) -> Option<AnyElement> {
        let open = self.written(account, cx)?;
        let close = self.act(
            "transcript.close",
            "Close",
            Kind::Quiet,
            cx,
            |this, _, cx| {
                this.calling
                    .update(cx, |calling, cx| calling.put_away_transcript(cx));
            },
        );
        let words = "Your last call was transcribed.";
        let status = kit::status(
            self.host.colors(cx),
            self.id("transcript.last"),
            words,
            false,
        );
        let row = div().flex().gap_2().child(open).child(close);
        let all = div().flex().flex_col().gap_2().child(status).child(row);
        Some(all.into_any_element())
    }

    /// For whoever may start one here. Everyone is told once it has begun.
    fn transcript_button(
        &self,
        view: &CallView,
        account: &Account,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let lists = &account.lists;
        let has_addon = lists
            .workspace()
            .is_some_and(|about| about.addons.contains(&Addon::Transcription));
        let rights = lists.me()?.permissions;
        let starts = rights.has(Permission::StartTranscription);
        let running = view.transcription.as_ref();
        let stops = starts || rights.has(Permission::ManageTranscription);
        if !has_addon || !(if running.is_some() { stops } else { starts }) {
            return None;
        }
        let transcript = running.and_then(|about| Id::new(about.transcript.0.as_str()));
        let words = if running.is_some() {
            "Stop the transcript"
        } else {
            "Start a transcript"
        };
        let act = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
            let Some((number, call)) = this.present(cx) else {
                return;
            };
            let transcript = transcript.clone();
            this.calling.update(cx, |calling, cx| match transcript {
                Some(transcript) => calling.change(number, &StopTranscript { transcript }, cx),
                None => calling.change(number, &StartTranscript { call }, cx),
            });
        };
        Some(self.act("transcript.run", words, Kind::Other, cx, act))
    }

    fn controls(&self, view: &CallView, account: &Account, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let media = view.media;
        let flip = |name: &str, words: &'static str, on: bool, command: Command| {
            self.toggle(name, words, on, cx, move |this, _, cx| {
                this.command(command.clone(), cx);
            })
        };
        let calling = self.calling.read(cx);
        let holds = calling.settings(cx).push_to_talk;
        let can_share = calling.screens.is_some();
        let hosts = calling.hosted(cx).is_some();
        let share = if media.sharing {
            Some(flip("share", "Share screen", true, Command::StopSharing))
        } else {
            can_share.then(|| {
                let open = self.picker.is_some();
                self.toggle("share", "Share screen", false, cx, |this, _, cx| {
                    if this.picker.is_some() {
                        this.close_panel(cx);
                    } else {
                        this.open_picker(cx);
                    }
                })
                .aria_expanded(open)
            })
        };
        let is_above = calling.above.is_some();
        let on_top = above::is_offered().then(|| {
            self.toggle("above", "Keep on top", is_above, cx, |this, _, cx| {
                let (calling, host) = (this.calling.clone(), this.host.clone());
                // It draws itself at once, and reads what this page is part of.
                cx.defer(move |cx| above::toggle(&calling, &host, cx));
            })
        });
        let beside = |name: &str, words: &'static str, which: Beside| {
            let open = self.beside == Some(which);
            self.act(name, words, Kind::Other, cx, move |this, _, cx| {
                this.open_panel(which, cx);
            })
            .aria_expanded(open)
            .when(open, |x| x.bg(kit::color(colors.surface_3)))
        };
        self.group("controls", "Call")
            .role(Role::Toolbar)
            .flex()
            .flex_none()
            .flex_wrap()
            .justify_center()
            .gap_2()
            .px_4()
            .py_3()
            .border_t_1()
            .border_color(kit::color(colors.border))
            .children(holds.then(|| self.talk_button(cx)))
            .child(flip(
                "mute",
                "Mute",
                media.muted,
                Command::Mute(!media.muted),
            ))
            .child(flip(
                "deafen",
                "Turn sound off",
                media.deafened,
                Command::Deafen(!media.deafened),
            ))
            .child(flip(
                "camera",
                "Camera",
                media.camera,
                Command::Camera(!media.camera),
            ))
            .children(share)
            .child(beside("people", "People", Beside::People))
            .children(hosts.then(|| beside("guests", "Guests", Beside::Guests)))
            .child(beside("devices", "Devices", Beside::Devices))
            .children(self.transcript_button(view, account, cx))
            .children(self.written(account, cx))
            .children(on_top)
            .child(
                self.act("leave", "Leave call", Kind::Other, cx, |this, _, cx| {
                    this.command(Command::Leave, cx);
                })
                .border_color(kit::color(colors.danger)),
            )
            .into_any_element()
    }

    // The people, and what hosts can do.

    fn everyone(&self, view: &CallView, account: &Account, cx: &Context<Self>) -> AnyElement {
        let call = view.call.as_ref();
        let channel = call.and_then(|call| Id::new(call.channel.as_ref()?.0.as_str()));
        let channel = channel.and_then(|id| account.lists.channel(&id));
        let rights = channel.map(|channel| channel.permissions);
        let mutes = rights.is_some_and(|rights| rights.has(Permission::ModerateAudio));
        let ends = rights.is_some_and(|rights| rights.ends_calls());
        let rows = view
            .participants
            .iter()
            .map(|person| self.person(person, account, (mutes, ends), cx));
        let rows: Vec<_> = rows.collect();
        let end = ends.then(|| {
            let words = "End the call for everyone";
            self.act("end", words, Kind::Other, cx, |this, w, cx| {
                this.ask_to_end(w, cx)
            })
        });
        self.panel("People", cx)
            .children(rows)
            .children(ends.then(|| self.put_out(account, cx)).flatten())
            .children(end)
            .into_any_element()
    }

    fn person(
        &self,
        person: &ParticipantView,
        account: &Account,
        (mutes, ends): (bool, bool),
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = self.host.colors(cx);
        let row = &person.row;
        let who = name(account, row);
        let state = Self::state(person);
        let key = &row.identity;
        let act = |what: &str, words: &'static str, spoken: String| {
            let id = self.id(&format!("person.{what}.{key}"));
            kit::button(colors, id, words, Kind::Quiet, true).aria_label(spoken)
        };
        let mut buttons = vec![];
        if !person.is_self {
            let volume = self.calling.read(cx).volume(&row.user);
            for (what, words, by) in [("quieter", "Quieter", -0.25), ("louder", "Louder", 0.25)] {
                let user = row.user.clone();
                let percent = (volume * 100.).round();
                let spoken = format!("{words}: {who}, now {percent} percent");
                buttons.push(act(what, words, spoken).on_click(cx.listener(
                    move |this, _, _, cx| {
                        let user = user.clone();
                        this.calling.update(cx, |calling, cx| {
                            calling.set_volume(user, volume + by, cx);
                        });
                    },
                )));
            }
            if mutes {
                let (user, silenced) = (row.user.clone(), !row.silenced);
                let words = if row.silenced {
                    "Let speak"
                } else {
                    "Mute for all"
                };
                buttons.push(act("silence", words, format!("{words}: {who}")).on_click(
                    cx.listener(move |this, _, _, cx| this.silence(&user, silenced, cx)),
                ));
            }
            if ends {
                let user = row.user.clone();
                buttons.push(
                    act("remove", "Remove", format!("Remove {who} from the call"))
                        .on_click(cx.listener(move |this, _, _, cx| this.remove(&user, cx))),
                );
            }
        }
        self.group(&format!("person.{key}"), Self::spoken(&who, state))
            .w_full()
            .child(div().truncate().child(who))
            .child(kit::muted(colors, state))
            .child(div().flex().flex_wrap().gap_2().children(buttons))
            .into_any_element()
    }

    /// The call, as commands name it, and its account.
    fn present(&self, cx: &gpui::App) -> Option<(u64, Id)> {
        let (number, view) = self.calling.read(cx).now.as_ref()?;
        let call = view.call.as_ref()?;
        Some((*number, Id::new(call.id.0.as_str())?))
    }

    fn silence(&mut self, user: &UserId, silenced: bool, cx: &mut Context<Self>) {
        if let Some((number, call)) = self.present(cx)
            && let Some(user) = Id::new(user.0.as_str())
        {
            let command = Silence {
                call,
                user,
                silenced,
            };
            self.calling
                .update(cx, |calling, cx| calling.change(number, &command, cx));
        }
    }

    fn remove(&mut self, user: &UserId, cx: &mut Context<Self>) {
        if let Some((number, call)) = self.present(cx)
            && let Some(user) = Id::new(user.0.as_str())
        {
            let command = RemoveFromCall {
                call,
                user,
                removed: true,
            };
            self.calling
                .update(cx, |calling, cx| calling.change(number, &command, cx));
        }
    }

    /// Whether this person may end the call, and so put people out of it.
    fn may_end(&self, call: &Call, cx: &gpui::App) -> bool {
        let lists = self.account(cx).map(|account| &account.lists);
        let channel = call.channel.as_ref();
        let channel = lists.zip(channel).and_then(|(lists, id)| lists.channel(id));
        channel.is_some_and(|channel| channel.permissions.ends_calls())
    }

    fn ask_to_end(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let answers = [
            PromptButton::cancel("Cancel"),
            PromptButton::new("End the call"),
        ];
        let question = "End the call for everyone?";
        let answer = w.prompt(PromptLevel::Warning, question, None, &answers, cx);
        cx.spawn(async move |this, cx| {
            if matches!(answer.await, Ok(1)) {
                let _ = this.update(cx, |this, cx| this.command(Command::EndForEveryone, cx));
            }
        })
        .detach();
    }

    /// The whole page during a call.
    fn during(&self, view: &CallView, account: &Account, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let mut notices = self.notices(view, cx);
        notices.extend(self.outcome(view, cx));
        notices.extend(
            self.unsent.clone().map(|words| {
                kit::status(colors, self.id("unsent"), words, true).into_any_element()
            }),
        );
        let beside = match (&self.picker, self.beside) {
            (Some(picker), _) => Some(self.picker(picker, cx)),
            (None, Some(Beside::People)) => Some(self.everyone(view, account, cx)),
            (None, Some(Beside::Guests)) => self.guests.as_ref().map(|(_, guests)| {
                let panel = self.panel("Guests", cx).child(guests.clone());
                panel.into_any_element()
            }),
            (None, Some(Beside::Devices)) => {
                let panel = self.panel("Devices", cx).child(self.level(cx));
                let panel = panel.children(self.devices(view, cx));
                Some(panel.children(self.tuning(true, cx)).into_any_element())
            }
            (None, None) => None,
        };
        let notices = (!notices.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap_2()
                .px_6()
                .py_3()
                .children(notices)
        });
        self.group("call", "The call")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .bg(kit::color(colors.bg))
            .child(self.head(view.call.as_ref(), view, account, cx))
            .children(notices)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.stage(view, account, cx))
                    .children(beside),
            )
            .child(self.controls(view, account, cx))
            .into_any_element()
    }

    /// Whether this tab shows the call that someone is in: always on the feature's home, and
    /// on the page of a channel only for its own.
    fn shows(&self, view: &CallView) -> bool {
        if view.phase == Phase::Idle {
            return false;
        }
        let Some(channel) = &self.channel else {
            return true;
        };
        let own = view.call.as_ref().and_then(|call| call.channel.as_ref());
        own.is_none_or(|own| own.0 == channel.as_str())
    }

    /// What the server says about the call of this view.
    fn live<'a>(&self, view: &CallView, cx: &'a gpui::App) -> Option<&'a Call> {
        let id = Id::new(view.call.as_ref()?.id.0.as_str())?;
        let number = self.account(cx)?.number;
        self.people.read(cx).calls().of(number)?.find(&id)
    }

    /// Before a frame: where everyone stands, what is loaded for it, and whether the notice
    /// about the transcript can be read.
    fn prepare(&mut self, view: Option<&CallView>, w: &mut Window, cx: &mut Context<Self>) {
        let live = view.filter(|view| self.shows(view));
        let mut drawn = HashSet::new();
        if let Some(view) = live {
            let account = self.account(cx);
            let call = self.live(view, cx);
            if let (Some(call), Some(me)) = (call.cloned(), account.map(|it| it.kept.user.clone()))
            {
                self.stage.look(&call, &me);
                if self.beside == Some(Beside::People) && self.may_end(&call, cx) {
                    self.follow_removed(&call, cx);
                }
            }
            let places = self.stage.places().iter();
            drawn.extend(places.filter_map(|place| Self::picture_of(place, view)));
        } else {
            self.stage = Stage::default();
            if self.before.as_ref().is_some_and(Before::has_camera) {
                drawn.insert(TileKey::OwnCamera);
            }
        }
        let tab = self.tab;
        self.pictures
            .update(cx, |all, cx| all.keep(tab, &drawn, cx));

        let noticed = self.calling.read(cx).is_noticing(tab);
        let notices = live.is_some_and(|view| view.transcription.is_some());
        self.looks = self.host.is_looked_at(cx);
        if noticed && !self.looks {
            self.overlook(cx);
        }
        if notices && !noticed && self.looks {
            // Once this frame is on the screen.
            cx.on_next_frame(w, move |this, _, cx| {
                if this.host.is_looked_at(cx) {
                    this.calling
                        .update(cx, |calling, cx| calling.notice(tab, true, cx));
                }
            });
        }
        // The key can come up somewhere else, and after a call it means nothing any more.
        if self.talking && (live.is_none() || !w.is_window_active()) {
            self.hold_to_talk(false, cx);
        }
    }
}

impl Render for CallsView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let number = self.account(cx).map(|account| account.number);
        let view = number.and_then(|number| self.calling.read(cx).of(number).cloned());
        self.prepare(view.as_ref(), w, cx);
        let colors = self.host.colors(cx);
        let page = kit::page(self.id("page"), "Calls").track_focus(&self.focus);
        let Some(account) = self.account(cx) else {
            let words = words::unsent(Unsent::NoAccount);
            let id = self.id("nobody");
            return page.child(kit::paragraph(id, words)).into_any_element();
        };
        if let Some(view) = view.as_ref().filter(|view| self.shows(view)) {
            return self.during(view, account, cx);
        }
        let view = view.as_ref();
        let mut all = view.map(|view| self.outcome(view, cx)).unwrap_or_default();
        all.extend(self.afterwards(account, cx));
        all.extend(match &self.before {
            Some(before) => self.entrance(before, account, view, cx),
            None => self.list(account, cx),
        });
        all.extend(
            self.unsent.clone().map(|words| {
                kit::status(colors, self.id("unsent"), words, true).into_any_element()
            }),
        );
        page.child(kit::column().children(all)).into_any_element()
    }
}
