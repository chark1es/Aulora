//! Calls: the one that someone is in, which all windows share, and a page with those of a
//! server. `aulora-calls` does the work.
use crate::people::{CallsMoved, People, id_of};
use aulora_account::Account;
use aulora_api::{Id, calls::Call};
use aulora_calls::Unsent;
use aulora_media::{
    control::{JoinTarget, PutOutBecause, Refusal},
    engine::{CallView, Command, Phase},
    session::Notice,
};
use aulora_ui_gpui::{
    CallRequest, CallState,
    features::{Feature, Host, Manifest, Screen},
    kit::{self, Kind},
};
use aulora_workspace::Route;
use gpui::{
    AnyElement, AnyView, App, AppContext, Context, Entity, FocusHandle, SharedString, Subscription,
    Task, Window, div, prelude::*,
};
use std::{rc::Rc, time::Duration};

/// The engine of a build that has one: LiveKit with this computer's devices.
#[cfg(feature = "calls")]
pub fn engine() -> Option<aulora_calls::MakeHosts> {
    Some(Box::new(aulora_media::desktop::hosts))
}
#[cfg(not(feature = "calls"))]
pub fn engine() -> Option<aulora_calls::MakeHosts> {
    None
}

/// The call that someone is in, for every window, the tray and the menus.
pub struct Calling {
    people: Entity<People>,
    /// The account, and what there is to show.
    now: Option<(u64, CallView)>,
    /// Goes while there is a call, for its length.
    seconds: Option<Task<()>>,
    _follows: Subscription,
}

impl Calling {
    pub fn new(people: Entity<People>, cx: &mut Context<Self>) -> Self {
        Self {
            _follows: cx.subscribe(&people, |this, people, _: &CallsMoved, cx| {
                this.now = people.read(cx).calls().view();
                this.count(cx);
                cx.notify();
            }),
            people,
            now: None,
            seconds: None,
        }
    }

    fn count(&mut self, cx: &mut Context<Self>) {
        let runs = self
            .now
            .as_ref()
            .is_some_and(|(_, view)| view.call.is_some());
        if !runs {
            self.seconds = None;
        } else if self.seconds.is_none() {
            self.seconds = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        return;
                    }
                }
            }));
        }
    }

    /// For the bar, the tray and the menus.
    pub fn shown(&self, cx: &App) -> Option<aulora_ui_gpui::Call> {
        let (number, view) = self.now.as_ref()?;
        let call = view.call.as_ref()?;
        let account = self.people.read(cx).accounts().account(*number)?;
        let channel = call.channel.as_ref().and_then(|id| Id::new(id.0.as_str()));
        let now = account.server_time(aulora_account::now().ticks);
        let since = now.map_or(0, |now| now - i64::try_from(call.started_at).unwrap_or(now));
        Some(aulora_ui_gpui::Call {
            state: CallState {
                active: true,
                muted: view.media.muted,
                deafened: view.media.deafened,
            },
            place: place(account, channel.as_ref()),
            server: id_of(account)?,
            route: Route::home("meetings").ok()?,
            elapsed: Duration::from_millis(u64::try_from(since).unwrap_or(0)),
        })
    }

    /// What there is to show about calls with this account.
    fn of(&self, number: u64) -> Option<&CallView> {
        let (own, view) = self.now.as_ref()?;
        (*own == number).then_some(view)
    }

    fn send(&self, number: u64, command: Command, cx: &mut Context<Self>) -> Result<(), Unsent> {
        self.people
            .update(cx, |people, _| people.call(number, command))
    }

    /// What someone wants of the call, with a key or in the bar, a menu or the tray.
    pub fn asked(&self, request: CallRequest, cx: &mut Context<Self>) {
        let command = match request {
            CallRequest::Mute(muted) => Command::Mute(muted),
            CallRequest::Deafen(deafened) => Command::Deafen(deafened),
            CallRequest::Leave => Command::Leave,
        };
        if let Some((number, _)) = &self.now {
            // It can only fail if that call has just ended.
            let _ = self.send(*number, command, cx);
        }
    }
}

/// What a call is called: its channel or conversation.
fn place(account: &Account, channel: Option<&Id>) -> SharedString {
    let groups = account.lists.groups().into_iter();
    let mut entries = groups.flat_map(|group| group.channels);
    let entry = entries.find(|entry| Some(&entry.id) == channel);
    entry.map_or("Meeting".into(), |entry| entry.title.into())
}

pub struct CallsFeature(pub Entity<People>, pub Entity<Calling>);

impl Feature for CallsFeature {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "meetings",
            name: "Calls",
            glyph: "video",
        }
    }
    fn title(&self, route: &Route) -> Option<SharedString> {
        route.is_home().then(|| "Calls".into())
    }
    fn open(&self, _: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        let (people, calling) = (self.0.clone(), self.1.clone());
        Rc::new(CallsScreen(
            cx.new(|cx| CallsView::new(people, calling, host, cx)),
        ))
    }
}

struct CallsScreen(Entity<CallsView>);
impl Screen for CallsScreen {
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).focus.clone()
    }
    fn revision(&self, _: &App) -> u64 {
        0
    }
}

struct CallsView {
    people: Entity<People>,
    calling: Entity<Calling>,
    host: Host,
    focus: FocusHandle,
    /// Why the last click did nothing.
    unsent: Option<SharedString>,
    _follows: [Subscription; 2],
}

fn phase(phase: Phase) -> Option<&'static str> {
    match phase {
        Phase::Idle => None,
        Phase::Joining | Phase::Connecting => Some("Joining…"),
        Phase::Connected => Some("You’re in this call."),
        Phase::Resuming | Phase::Restarting => Some("Reconnecting…"),
    }
}

fn refusal(refusal: &Refusal) -> &'static str {
    match refusal {
        Refusal::Elsewhere { .. } | Refusal::SeatTaken => "You joined on another device.",
        Refusal::Forbidden => "You can’t join this call.",
        Refusal::Ended => "This call has ended.",
        Refusal::Full => "This call is full.",
        Refusal::Unavailable => "This server has no calls at the moment.",
        Refusal::Unreachable => "The server doesn’t answer. Try again.",
    }
}

fn notice(view: &CallView) -> Option<&'static str> {
    let meeting = view
        .put_out
        .as_ref()
        .is_some_and(|out| out.because == PutOutBecause::Meeting);
    Some(match view.notice? {
        Notice::Alone { .. } => "The call ended because you were alone in it.",
        Notice::Closed => "The call has ended.",
        Notice::Unanswered => "Nobody answered.",
        Notice::Removed if meeting => "A meeting for invited people began in this call.",
        Notice::Removed => "You were removed from the call.",
        Notice::Displaced => "You joined on another device.",
        Notice::Lost => "The connection to the call was lost.",
        Notice::Unavailable => "The server has stopped its calls.",
    })
}

fn unsent(why: Unsent) -> &'static str {
    match why {
        Unsent::NoEngine => "This version of Aulora can’t make calls.",
        Unsent::NoAccount => "Nobody is signed in here.",
        Unsent::Busy(_) => "You’re in a call on another server. Leave it first.",
    }
}

fn people_in(count: usize) -> String {
    match count {
        1 => "1 person".into(),
        many => format!("{many} people"),
    }
}

impl CallsView {
    fn new(
        people: Entity<People>,
        calling: Entity<Calling>,
        host: Host,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            _follows: [
                cx.observe(&people, |_, _, cx| cx.notify()),
                cx.observe(&calling, |_, _, cx| cx.notify()),
            ],
            people,
            calling,
            host,
            focus: cx.focus_handle().tab_stop(true),
            unsent: None,
        }
    }

    fn send(&mut self, number: u64, command: Command, cx: &mut Context<Self>) {
        let sent = self
            .calling
            .update(cx, |calling, cx| calling.send(number, command, cx));
        self.unsent = sent.err().map(|why| unsent(why).into());
        cx.notify();
    }

    fn button(
        &self,
        name: &str,
        words: impl Into<SharedString>,
        kind: Kind,
        number: u64,
        command: Command,
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = self.host.colors(cx);
        let id = self.host.control_id(&format!("calls.{name}"));
        kit::button(colors, id, words, kind, true)
            .on_click(cx.listener(move |this, _, _, cx| this.send(number, command.clone(), cx)))
            .into_any_element()
    }

    /// The call that someone is in or comes into, and what became of the last one.
    fn present(&self, number: u64, view: &CallView, cx: &Context<Self>) -> Vec<AnyElement> {
        let colors = self.host.colors(cx);
        let id = |name: &str| self.host.control_id(&format!("calls.{name}"));
        let status = |name: &str, words: &'static str, problem: bool| {
            kit::status(colors, id(name), words, problem).into_any_element()
        };
        let button = |name: &str, words: &'static str, kind, command| {
            self.button(name, words, kind, number, command, cx)
        };
        let row = |buttons: Vec<AnyElement>| {
            let row = div().flex().flex_wrap().gap_2().children(buttons);
            row.into_any_element()
        };
        let mut all = vec![];
        if let Some(words) = phase(view.phase) {
            all.push(status("phase", words, false));
        }
        if view.call.is_some() {
            let mute = if view.media.muted { "Unmute" } else { "Mute" };
            let deafen = if view.media.deafened {
                "Turn sound on"
            } else {
                "Turn sound off"
            };
            all.push(row(vec![
                button("mute", mute, Kind::Other, Command::Mute(!view.media.muted)),
                button(
                    "deafen",
                    deafen,
                    Kind::Other,
                    Command::Deafen(!view.media.deafened),
                ),
                button("leave", "Leave call", Kind::Other, Command::Leave),
            ]));
        }
        if view.elsewhere.is_some() {
            let words = "You’re in a call on another device. Move it here?";
            all.push(status("elsewhere", words, false));
            all.push(row(vec![
                button("move", "Move it here", Kind::Main, Command::TakeOver),
                button("stay", "Leave it there", Kind::Other, Command::Dismiss),
            ]));
        }
        let ended = view.refusal.as_ref().map(refusal).or(notice(view));
        if let Some(words) = ended {
            all.push(status("ended", words, true));
            all.push(row(vec![button(
                "dismiss",
                "Close",
                Kind::Other,
                Command::Dismiss,
            )]));
        }
        all
    }

    fn call(
        &self,
        number: u64,
        call: &Call,
        name: SharedString,
        joined: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = self.host.colors(cx);
        let words = people_in(call.participants.len());
        let target = JoinTarget::Call(call.id.as_str().into());
        let id = self.host.control_id(&format!("calls.join.{}", call.id));
        div()
            .flex()
            .items_center()
            .gap_3()
            .w_full()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(name.clone())
                    .child(kit::muted(colors, words)),
            )
            .when(!joined, |x| {
                x.child(
                    kit::button(colors, id, "Join", Kind::Other, true)
                        .aria_label(SharedString::from(format!("Join the call in {name}")))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.send(number, Command::Join(target.clone()), cx)
                        })),
                )
            })
            .into_any_element()
    }
}

impl Render for CallsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.host.colors(cx);
        let id = |name: &str| self.host.control_id(&format!("calls.{name}"));
        let page = kit::page(id("page"), "Calls").track_focus(&self.focus);
        let people = self.people.read(cx);
        let server = self.host.server(cx);
        let Some(account) = server.and_then(|server| people.account(&server)) else {
            return page.child(kit::text(unsent(Unsent::NoAccount)));
        };
        let number = account.number;
        let view = self.calling.read(cx).of(number);
        let inside = view
            .and_then(|view| view.call.as_ref())
            .map(|call| &call.id);
        let calls = people.calls().of(number);
        let rows: Vec<_> = calls
            .into_iter()
            .flat_map(|calls| calls.live())
            .map(|call| {
                let joined = inside.is_some_and(|own| own.0 == call.id.as_str());
                let name = place(account, call.channel.as_ref());
                self.call(number, call, name, joined, cx)
            })
            .collect();
        let nothing = match calls.and_then(|calls| calls.available()) {
            None => Some("Loading…"),
            Some(false) => Some("This server has no calls at the moment."),
            Some(true) if rows.is_empty() => Some("Nobody is in a call."),
            Some(true) => None,
        };
        let unsent = self.unsent.clone();
        page.child(
            kit::column()
                .child(kit::title(id("title"), "Calls"))
                .children(
                    view.map(|view| self.present(number, view, cx))
                        .unwrap_or_default(),
                )
                .children(unsent.map(|words| kit::status(colors, id("unsent"), words, true)))
                .children(nothing.map(|words| kit::status(colors, id("nothing"), words, false)))
                .children(rows),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_account::{Do, Event, Kept, Saved, fixtures};
    use aulora_api::Server;
    use aulora_api_client::{Origin, Secret};
    use gpui::TestAppContext;
    use serde_json::json;

    fn hear(people: &Entity<People>, event: Event, cx: &mut TestAppContext) {
        cx.update(|cx| people.update(cx, |people, cx| people.hear_of(event, cx)));
        cx.run_until_parked();
    }

    #[gpui::test]
    fn a_server_tells_of_its_calls_and_a_build_without_an_engine_says_so(cx: &mut TestAppContext) {
        // The store has a thread of its own.
        cx.executor().allow_parking();
        let people = cx.update(People::played);
        let calling = cx.update(|cx| cx.new(|cx| Calling::new(people.clone(), cx)));
        let mira = Kept {
            origin: Origin::parse("https://chat.example.org").unwrap(),
            user: fixtures::id("mira"),
            session: fixtures::id("s1"),
            token: Secret::new("t0ken"),
        };
        let saved = Saved {
            accounts: vec![mira],
            visit: None,
        };
        hear(&people, Event::Recalled(Ok(saved)), cx);
        let orders = cx.update(|cx| people.read(cx).orders());
        let socket = orders.iter().find_map(|order| match order {
            Do::Open { socket, .. } => Some(*socket),
            _ => None,
        });
        let socket = socket.expect("a connection");
        let welcome = Server::Welcome {
            epoch: 1_800_000_000_000,
            user: fixtures::id("mira"),
            session: fixtures::id("s1"),
        };
        let snapshot = Server::Snapshot {
            stream: "calls".into(),
            head: 1,
            data: json!({"available": true, "calls": [{
                "id": "c1", "channel": "voice", "kind": "voice", "status": "active",
                "initiator": "theo", "version": 1, "room": 1, "startedAt": 0, "ringing": [],
                "sharer": null, "participants": [], "aloneDeadline": null,
                "aloneTimeoutSeconds": null, "endedBecause": null, "transcript": null,
                "putOut": null, "codecs": ["vp8"], "report": false, "serverNow": 0,
            }]}),
        };
        for frame in [welcome, snapshot] {
            hear(&people, Event::Received { socket, frame }, cx);
        }
        let number = cx.update(|cx| {
            let people = people.read(cx);
            let account = &people.accounts().all()[0];
            assert!(id_of(account).is_some());
            assert_eq!(people.calls().of(account.number).unwrap().live().count(), 1);
            account.number
        });
        // One that is there would use this computer's devices.
        if cfg!(not(feature = "calls")) {
            let join = Command::Join(JoinTarget::Call("c1".into()));
            let sent =
                cx.update(|cx| calling.update(cx, |calling, cx| calling.send(number, join, cx)));
            assert_eq!(sent, Err(Unsent::NoEngine));
        }
        assert_eq!(cx.update(|cx| calling.read(cx).shown(cx)), None);
        // Nothing to mute, and nothing breaks.
        cx.update(|cx| {
            calling.update(cx, |calling, cx| calling.asked(CallRequest::Leave, cx));
        });
    }

    #[test]
    fn being_put_out_says_by_what() {
        let mut view = CallView {
            notice: Some(Notice::Removed),
            ..CallView::default()
        };
        assert_eq!(notice(&view), Some("You were removed from the call."));
        view.put_out = Some(aulora_media::control::PutOut {
            because: PutOutBecause::Meeting,
            ask: vec![],
        });
        assert!(notice(&view).unwrap().starts_with("A meeting"));
    }
}
