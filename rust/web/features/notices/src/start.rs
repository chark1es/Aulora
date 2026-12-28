//! What the first screen has of it: hardly more than the wish to load the rest.
use crate::rules::Rules;
use aulora_api::{Id, chat::Unread};
use aulora_client_chat::{ById, unread::Total};
use aulora_web_client::Link;
use aulora_web_shell::{
    Badge, Draw, Feature, Part, Place, Route, Shared, Shell, View, later, pause, piece,
};
use js_sys::Reflect;
use leptos::{prelude::*, task::spawn_local};
use std::{cell::Cell, time::Duration};
use wasm_bindgen::JsValue;

/// Leaves the network to the first screen.
const LATER: Duration = Duration::from_secs(2);

/// Where the functions of this crate are that `build.sh` cuts off.
#[derive(Clone, Copy)]
pub struct Parts {
    pub engine: Part,
    pub channel: Part,
}

/// Ends the ringing of a call. The flag says that this person doesn't want to answer it.
pub(crate) type Ringing = fn(&Id, bool);

#[derive(Clone, Copy)]
pub(crate) struct Start {
    pub parts: Parts,
    /// Once the part is here, for its settings.
    pub rules: Shared<Option<&'static dyn Rules>>,
    /// What someone chose for this browser before the part was here, as it is stored. The part
    /// begins with it.
    pub chosen: Shared<Option<String>>,
    unread: StoredValue<Option<Signal<ById<Unread>>>>,
    loading: StoredValue<bool>,
    /// Of the page. What the part makes lives as long as this.
    owner: StoredValue<Option<Owner>>,
    /// Once the part is here.
    pub ringing: StoredValue<Option<Ringing>>,
    /// Draws what is above every view, once the part is here.
    pub above: Shared<Option<Draw>>,
    /// What waits in the chat, by what this person chose. Nothing before it is known.
    pub chat: Shared<Option<Total>>,
    /// Everything that waits, in the chat and beside it.
    pub waiting: Shared<u32>,
    /// Someone clicked on a notification: `wake=<ID>` or `notice=<ID>`.
    pub open: Shared<Option<String>>,
}

thread_local! {
    static START: Cell<Option<Start>> = const { Cell::new(None) };
}

pub(crate) fn begun() -> Start {
    START.get().expect("begin ran first")
}

impl Start {
    pub fn unread(&self) -> Option<Signal<ById<Unread>>> {
        self.unread.get_value()
    }

    pub fn owner(&self) -> Option<Owner> {
        self.owner.get_value()
    }
}

/// The service worker opens a page like this if there was none. It is taken out of the address,
/// so that a reload doesn't go there again.
fn clicked() -> Option<String> {
    let place = window().location();
    let hash = place.hash().ok()?;
    let wake = hash
        .strip_prefix('#')
        .filter(|own| own.starts_with("wake="))?;
    let path = place.pathname().ok()?;
    if let Ok(history) = window().history() {
        let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(&path));
    }
    Some(wake.to_owned())
}

/// Once, after the workspace's `begin` and before the chat's.
pub fn begin(shell: Shell, parts: Parts) {
    let start = Start {
        parts,
        rules: Shared::new(None),
        chosen: Shared::new(None),
        unread: StoredValue::new(None),
        loading: StoredValue::new(false),
        owner: StoredValue::new(Owner::current()),
        ringing: StoredValue::new(None),
        above: Shared::new(None),
        chat: Shared::new(None),
        waiting: Shared::new(0),
        open: Shared::new(clicked()),
    };
    START.set(Some(start));
    shell.hear_worker(move |kind, event| {
        if kind == "open" {
            let open = Reflect::get(&event.data(), &"open".into()).ok();
            start.open.set(open.and_then(|open| open.as_string()));
        }
    });
    let (account, link) = (shell.account(), shell.link());
    Effect::new(move |_| {
        if account.with(Option::is_none) && start.chosen.with_untracked(Option::is_some) {
            // It went with whoever chose it.
            start.chosen.set(None);
        }
        // After a failure, the next connection tries again.
        let ready = link.get() == Link::Online && account.with(Option::is_some);
        if !ready || start.loading.get_value() {
            return;
        }
        start.loading.set_value(true);
        spawn_local(async move {
            if start.open.with_untracked(Option::is_none) {
                pause(LATER).await;
            }
            match (parts.engine)().await {
                Some(run) => drop(run(shell, None)),
                None => start.loading.set_value(false),
            }
        });
    });
}

/// The chat counts what is unread. It says so here, because it uses this crate.
pub fn feed(unread: Signal<ById<Unread>>) {
    begun().unread.set_value(Some(unread));
}

/// What waits in the chat, without what this person doesn't want to hear of. Nothing in the
/// first seconds, and then count everything.
pub fn in_chat() -> Option<Total> {
    begun().chat.get()
}

/// Someone has answered this call, so it is quiet at once and in every tab, before the server
/// says so. Nothing happens if it doesn't ring.
pub fn silence(call: &Id) {
    if let Some(end) = begun().ringing.get_value() {
        end(call, false);
    }
}

/// The same for someone who doesn't want to answer it. It isn't a missed call then.
pub fn declined(call: &Id) {
    if let Some(end) = begun().ringing.get_value() {
        end(call, true);
    }
}

/// The list of what waits, on the rail. The app draws it with a part, whose function is
/// [`crate::for_you`].
pub struct ForYou(pub Part);

impl Feature for ForYou {
    fn name(&self) -> &'static str {
        "for-you"
    }
    fn label(&self) -> Option<&'static str> {
        Some("For you")
    }
    fn home(&self) -> Route {
        Route::ForYou
    }
}

impl View for ForYou {
    fn badge(&self, _: Shell) -> Signal<Badge> {
        Signal::derive(|| Badge {
            for_you: begun().waiting.get(),
            activity: false,
        })
    }

    fn view(&self, shell: Shell, place: Place) -> AnyView {
        later(shell, "For you", self.0, Some(place))
    }
}

/// Something that is heard in the call that this person is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallSound {
    /// Someone else came in.
    Joined,
    /// Someone else left.
    Left,
    /// This person is in it now.
    Connected,
}

/// Plays it, if it is switched on here. Quiet hours don't count, because the person is in the
/// call. Nothing is heard before the first click in the page, and two of a kind within a moment
/// are one.
pub fn call_sound(sound: CallSound) {
    if let Some(rules) = begun().rules.get_untracked() {
        rules.call_sound(sound);
    }
}

/// Notices and one question, above every view.
pub fn above(shell: Shell) -> AnyView {
    let above = begun().above;
    (move || above.get().map(|draw| draw(shell, None))).into_any()
}

/// Which channel [`crate::channel`] is about.
#[derive(Clone)]
pub(crate) struct Which(pub Id);

/// How much this person hears of one channel or conversation. Draw it in a dialog.
#[component]
pub fn ChannelNotices(shell: Shell, channel: Id) -> impl IntoView {
    provide_context(Which(channel));
    piece(shell, begun().parts.channel, "stack")
}
