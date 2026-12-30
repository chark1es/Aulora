//! Where a notice appears. In the page that someone looks at it is a card in the corner, and
//! otherwise the system shows it.
//!
//! Every tab decides for itself, but one of them speaks for all. Otherwise everything would
//! come, and be heard, once for each tab. The tabs tell each other what is in front of someone.
use crate::{device, engine, goal, sound};
use aulora_api::{Id, decode};
use aulora_client_notices::{Kind, Notice, Place as Goal};
use aulora_web_identity::moment;
use aulora_web_shell::{Place, Route, Shared, Shell, push};
use aulora_web_storage::Turn;
use aulora_web_ui::{For, Show, decimal, fresh_id};
use js_sys::{Array, Object, Reflect};
use leptos::{prelude::*, task::spawn_local};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    time::Duration,
};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{BroadcastChannel, MessageEvent, MessagePort, Notification, NotificationOptions};

/// The lock of the tab that speaks, and the channel between them.
const NAME: &str = "aulora.notices";
/// How soon another tab goes on after that one was closed.
const LOOK_AGAIN: Duration = Duration::from_secs(4);
/// Long enough to read it and to reach it with the keyboard.
const STAYS: Duration = Duration::from_secs(12);
const AT_ONCE: usize = 3;

/// A notice in the page.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Card {
    id: String,
    title: String,
    body: String,
    /// A call stays until it is over.
    stays: bool,
}

pub(crate) struct Stage {
    shell: Shell,
    /// Names this tab for the others.
    me: String,
    /// There while this tab speaks for all.
    turn: RefCell<Option<Turn>>,
    asking: Cell<bool>,
    others: Option<BroadcastChannel>,
    /// What this tab has in front of someone, and what another one has.
    own: RefCell<Vec<String>>,
    theirs: RefCell<Option<(String, Vec<String>)>>,
    cards: Shared<Vec<Card>>,
    ports: RefCell<Vec<MessagePort>>,
}

fn words(notice: &Notice) -> String {
    let when = notice.when.map(moment);
    let all = [Some(notice.body.clone()), when].into_iter().flatten();
    let all = all.filter(|words| !words.is_empty()).collect::<Vec<_>>();
    all.join("\n")
}

/// Said after the address of a channel whose messages aren't on screen. No address has a blank.
const COVERED: &str = " covered";

/// Whether something takes the place of the messages in the channel on screen, as a thread does
/// on a narrow page. The stylesheet decides that, so this looks.
fn is_covered() -> bool {
    let list =
        document().query_selector("[data-view]:not([inert]) .conversation:not(.thread) .timeline");
    list.ok()
        .flatten()
        .is_some_and(|list| list.client_height() == 0)
}

impl Stage {
    pub fn new(shell: Shell) -> Self {
        Self {
            shell,
            me: [js_sys::Date::now(), js_sys::Math::random()]
                .map(decimal)
                .join("-"),
            turn: RefCell::new(None),
            asking: Cell::new(false),
            others: BroadcastChannel::new(NAME).ok(),
            own: RefCell::default(),
            theirs: RefCell::default(),
            cards: Shared::new(vec![]),
            ports: RefCell::default(),
        }
    }

    pub fn begin(&self) {
        if let Some(others) = &self.others {
            let heard = Closure::<dyn FnMut(MessageEvent)>::new(|event: MessageEvent| {
                let text = event.data().as_string();
                let said = text.and_then(|text| decode::<Value>(text.as_bytes()));
                if let Some(said) = said {
                    hear(&said);
                }
            });
            others.set_onmessage(Some(heard.as_ref().unchecked_ref()));
            // It lives as long as the page.
            heard.forget();
        }
        self.say(&json!({"is": "new"}));
        self.lead();
        let _ = set_interval_with_handle(|| engine::with_stage(Self::lead), LOOK_AGAIN);
    }

    /// Whether this tab shows and plays for all of them.
    pub fn leads(&self) -> bool {
        self.turn.borrow().is_some()
    }

    fn lead(&self) {
        if self.leads() || self.asking.replace(true) {
            return;
        }
        spawn_local(async {
            // A browser without locks has every tab speak, which is better than none.
            let turn = Turn::take(NAME).await;
            engine::with_stage(|stage| {
                stage.asking.set(false);
                if let Ok(Some(turn)) = turn {
                    stage.turn.replace(Some(turn));
                }
            });
        });
    }

    fn say(&self, what: &Value) {
        if let Some(others) = &self.others {
            let what = serde_json::to_string(what).unwrap_or_default();
            let _ = others.post_message(&JsValue::from_str(&what));
        }
    }

    // What is in front of someone.

    /// Notes what this tab shows, if it has the focus, and tells the others. True if that is
    /// something else than before.
    pub fn is_front(&self, route: Option<&Route>) -> bool {
        let focused = document().has_focus().unwrap_or(false);
        let route = route.filter(|_| focused).map(|route| {
            let covered = if is_covered() { COVERED } else { "" };
            format!("{route}{covered}")
        });
        // Also a page such as the settings counts, because someone is there.
        let now: Vec<String> = route.into_iter().collect();
        let is_new = self.own.replace(now.clone()) != now;
        if is_new {
            self.say(&json!({"is": "front", "tab": self.me, "front": now}));
        }
        is_new
    }

    /// The page goes away.
    pub fn leave(&self) {
        self.own.take();
        self.say(&json!({"is": "front", "tab": self.me, "front": []}));
    }

    pub fn front(&self) -> Vec<Goal> {
        let theirs = self.theirs.borrow();
        let theirs = theirs.iter().flat_map(|(_, front)| front);
        let own = self.own.borrow();
        let all = own.iter().chain(theirs);
        all.filter_map(|said| {
            let path = said.strip_suffix(COVERED);
            let route = Route::parse(path.unwrap_or(said))?;
            Some(goal::places(&route, path.is_some()))
        })
        .flatten()
        .collect()
    }

    // Showing.

    pub fn show(&self, notice: &Notice, volume: u8) {
        if !self.leads() {
            return;
        }
        if notice.kind == Kind::Ring {
            // How loud, the engine says after each step.
            sound::ring(&notice.id);
        } else if let Some(cue) = notice.cue {
            sound::play(cue, volume);
        }
        let card = Card {
            id: notice.id.clone(),
            title: notice.title.clone(),
            body: words(notice),
            stays: notice.until.is_some(),
        };
        if !self.own.borrow().is_empty() {
            self.draw(card);
        } else if self.theirs.borrow().is_some() {
            // It stays in this browser, and only pages of this server hear it.
            self.say(&json!({
                "is": "card", "id": card.id, "title": card.title, "body": card.body,
                "stays": card.stays,
            }));
        } else {
            self.system(notice, &card);
        }
    }

    fn draw(&self, card: Card) {
        let (id, stays) = (card.id.clone(), card.stays);
        self.cards.update(|cards| {
            cards.retain(|own| own.id != card.id);
            cards.push(card);
            if cards.len() > AT_ONCE {
                cards.remove(0);
            }
        });
        if !stays {
            set_timeout(move || engine::with_stage(|stage| stage.forget(&id)), STAYS);
        }
    }

    fn system(&self, notice: &Notice, card: &Card) {
        if !push::allowed() {
            device::missed();
            return;
        }
        let Some(registration) = self.shell.registration() else {
            return;
        };
        let options = NotificationOptions::new();
        options.set_body(&card.body);
        options.set_tag(&card.id);
        options.set_icon("/icon.svg");
        // The page plays the sound, as it was chosen.
        options.set_silent(Some(true));
        let data = Object::new();
        let path = goal::route(&notice.place).map_or("/".to_owned(), |route| route.to_string());
        let _ = Reflect::set(&data, &"open".into(), &format!("notice={}", card.id).into());
        let _ = Reflect::set(&data, &"path".into(), &path.into());
        options.set_data(&data);
        if let Ok(shown) = registration.show_notification_with_options(&card.title, &options) {
            spawn_local(async move {
                // A refusal here is no more than a notice that didn't come.
                let _ = JsFuture::from(shown).await;
            });
        }
    }

    /// Takes a notice away, wherever it is.
    pub fn hide(&self, id: &str) {
        self.forget(id);
        if !self.leads() {
            return;
        }
        self.say(&json!({"is": "gone", "id": id}));
        let Some(registration) = self.shell.registration() else {
            return;
        };
        let id = id.to_owned();
        spawn_local(async move {
            let Ok(all) = registration.get_notifications() else {
                return;
            };
            let Ok(all) = JsFuture::from(all).await else {
                return;
            };
            for shown in Array::from(&all) {
                let shown: Notification = shown.unchecked_into();
                if shown.tag().as_ref() == Some(&id) {
                    shown.close();
                }
            }
        });
    }

    /// Only the card in this page, and the sound.
    pub fn forget(&self, id: &str) {
        sound::quiet(id);
        if self
            .cards
            .with_untracked(|cards| cards.iter().any(|card| card.id == id))
        {
            self.cards
                .update(|cards| cards.retain(|card| card.id != id));
        }
    }

    /// Someone has dealt with it here. Another tab can be the one that rings.
    pub fn dismiss(&self, id: &str) {
        self.forget(id);
        self.say(&json!({"is": "gone", "id": id}));
    }

    /// Ends the ringing of a call, here and in the tab that plays it.
    pub fn silence(&self, call: &Id) {
        self.end_ringing(call.as_str());
        self.say(&json!({"is": "answered", "call": call.as_str()}));
    }

    fn end_ringing(&self, call: &str) {
        // The rules name such a notice after the account and the call.
        let end = format!("/ring:{call}");
        let shown = self.cards.with_untracked(|cards| {
            let own = cards.iter().filter(|card| card.id.ends_with(&end));
            own.map(|card| card.id.clone()).collect::<Vec<_>>()
        });
        for id in shown.into_iter().chain(sound::ringing(&end)) {
            self.forget(&id);
        }
    }

    // For the service worker, which waits for an answer.

    pub fn asked(&self, port: MessagePort) {
        self.ports.borrow_mut().push(port);
    }

    pub fn answer(&self, outcome: Option<&str>) {
        let ports = self.ports.take();
        if let Some(outcome) = outcome {
            for port in ports {
                let _ = port.post_message(&JsValue::from_str(outcome));
            }
        }
    }
}

/// What another tab says.
fn hear(said: &Value) {
    let text = |name: &str| said[name].as_str().unwrap_or_default().to_owned();
    match said["is"].as_str() {
        // Whoever has the focus says it again.
        Some("new") => engine::with_stage(|stage| {
            let own = stage.own.borrow().clone();
            if !own.is_empty() {
                stage.say(&json!({"is": "front", "tab": stage.me, "front": own}));
            }
        }),
        Some("front") => {
            let front = said["front"].as_array().into_iter().flatten();
            let front = front.filter_map(|path| Some(path.as_str()?.to_owned()));
            let (tab, front) = (text("tab"), front.collect::<Vec<_>>());
            engine::with_stage(|stage| {
                let mut theirs = stage.theirs.borrow_mut();
                if !front.is_empty() {
                    *theirs = Some((tab, front));
                } else if theirs.as_ref().is_some_and(|(own, _)| *own == tab) {
                    *theirs = None;
                }
            });
            engine::look_around();
        }
        Some("card") => engine::with_stage(|stage| {
            if !stage.own.borrow().is_empty() {
                stage.draw(Card {
                    id: text("id"),
                    title: text("title"),
                    body: text("body"),
                    stays: said["stays"].as_bool().unwrap_or_default(),
                });
            }
        }),
        Some("answered") => engine::with_stage(|stage| stage.end_ringing(&text("call"))),
        Some("gone") => engine::with_stage(|stage| stage.forget(&text("id"))),
        _ => {}
    }
}

/// Above every view: the cards, and one question at a fitting moment.
pub(crate) fn above(shell: Shell, _: Option<Place>) -> AnyView {
    let mut cards = None;
    engine::with_stage(|stage| cards = Some(stage.cards.signal()));
    let Some(cards) = cards else {
        return ().into_any();
    };
    view! {
        <ul role="list" class="notice-cards" aria-label="Notifications" aria-live="polite">
            <For each=move || cards.get() key=Clone::clone let(card)>
                {one(card)}
            </For>
        </ul>
        <Show when=device::offers>{device::offer(shell)}</Show>
    }
    .into_any()
}

fn one(card: Card) -> AnyView {
    let title = fresh_id("notice");
    let named = title.clone();
    let (open, close) = (card.id.clone(), card.id);
    view! {
        <li class="notice-card" aria-labelledby=named>
            <strong id=title>{card.title}</strong>
            <p>{card.body}</p>
            <div class="actions">
                <button
                    class="button primary"
                    type="button"
                    on:click=move |_| engine::touch(open.clone(), true)
                >
                    "Open"
                </button>
                <button
                    class="button"
                    type="button"
                    on:click=move |_| engine::touch(close.clone(), false)
                >
                    "Dismiss"
                </button>
            </div>
        </li>
    }
    .into_any()
}
