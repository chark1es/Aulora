//! What is under a message with a link to GitHub, for a view that draws messages. Who sees
//! what is decided in `aulora_client_connections::card`.

use std::collections::BTreeMap;

use aulora_api::{Id, chat::Message, connections::Service, github::Shared};
use aulora_client_connections::card::{Own, about, links, name};
use aulora_connections::{Part, Say, Services, Subject};
use aulora_ui_gpui::{features::Host, kit};
use aulora_workspace::Route;
use gpui::{
    AnyWindowHandle, App, AppContext as _, ClickEvent, Context, Div, Entity, EventEmitter,
    PromptButton, PromptLevel, Subscription, Window, prelude::*,
};

use crate::{
    github::Page,
    model::Model,
    parts::{Look, line, place_of, stack},
};

/// One for each view, such as a conversation or a thread.
pub struct Linked(Entity<Deck>);

/// What is under one message: each link with whether its author showed it to everyone, and what
/// the author can do about their own.
type Drawn = (Vec<(Shared, bool)>, Vec<Own>);

/// These messages look different now, and their rows can have another height.
struct Changed(Vec<Id>);

struct Deck {
    account: u64,
    model: Option<Entity<Model>>,
    /// The messages with a link, and what was under each of them last.
    seen: BTreeMap<Id, Drawn>,
    /// The message where someone has shown or hidden something last, and the window for what
    /// there is to ask or to say about it.
    pressed: Option<(Id, AnyWindowHandle)>,
    follows: Option<Subscription>,
}

impl EventEmitter<Changed> for Deck {}

impl Linked {
    /// For the account with this number. `changed` is told whose rows to measure again.
    pub fn new<V: 'static>(
        account: u64,
        cx: &mut Context<V>,
        changed: fn(&mut V, &[Id], &mut Context<V>),
    ) -> Self {
        let deck = cx.new(|_| Deck {
            account,
            model: None,
            seen: BTreeMap::new(),
            pressed: None,
            follows: None,
        });
        cx.subscribe(&deck, move |view, _, Changed(messages), cx| {
            changed(view, messages, cx);
        })
        .detach();
        Self(deck)
    }

    /// These messages are in the view now, or have other words. Nothing is asked about those
    /// without a link. Call it wherever you like: it begins once nobody is speaking.
    pub fn see(&self, messages: Vec<(Id, String)>, cx: &mut App) {
        let deck = self.0.clone();
        cx.defer(move |cx| deck.update(cx, |deck, cx| deck.see(messages, cx)));
    }

    /// Between the files and the reactions of a message. `here` is whether Tab goes to it.
    pub fn draw(&self, host: &Host, message: &Message, here: bool, cx: &App) -> Option<Div> {
        let deck = self.0.read(cx);
        let model = deck.model.as_ref()?;
        let (shown, own) = deck.under(message, cx)?;
        let look = Look::new(host, "linked", cx);
        let services = model.read(cx).services(cx)?;
        let connected = services.links().active(Service::Github).is_some();
        let cards = shown.iter().enumerate().map(|(at, (shared, by_author))| {
            let id = look.id(&format!("{}.{at}", message.id));
            let route = inside(shared).filter(|_| connected);
            let (host, url) = (host.clone(), shared.url.clone());
            kit::entry(look.colors, id, words(shared, *by_author))
                .tab_stop(here)
                .border_l_2()
                .border_color(kit::color(look.colors.secondary))
                .child(kit::text(shared.title.clone()))
                .child(look.muted(facts(shared, *by_author)))
                .on_click(move |event, w, cx| match &route {
                    Some(route) => host.open(route, place_of(event, cx), w, cx),
                    None => host.open_external(&url, cx),
                })
        });
        let cards: Vec<_> = cards.collect();
        let choices = own.into_iter().enumerate().map(|(at, own)| {
            let place = name(&own.url).unwrap_or_default();
            let (text, spoken) = if own.shared {
                (
                    "Hide the title",
                    format!("Hide the title of {place} from others"),
                )
            } else {
                (
                    "Show others the title",
                    format!("Show others the title of {place}"),
                )
            };
            let (deck, message) = (self.0.clone(), message.id.clone());
            let press = move |_: &ClickEvent, w: &mut Window, cx: &mut App| {
                let window = w.window_handle();
                deck.update(cx, |deck, cx| {
                    if own.shared {
                        deck.hide(message.clone(), own.url.clone(), window, cx);
                    } else {
                        deck.offer(message.clone(), own.url.clone(), window, cx);
                    }
                });
            };
            look.button(
                &format!("{}.own.{at}", message.id),
                text,
                kit::Kind::Quiet,
                press,
            )
            .aria_label(spoken)
            .tab_stop(here)
        });
        let choices: Vec<_> = choices.collect();
        Some(
            stack()
                .gap_1()
                .pt_1()
                .max_w(kit::space(144))
                .children(cards)
                .when(!choices.is_empty(), |x| x.child(line().children(choices))),
        )
    }

    /// The same for screen readers, who hear a row as a whole.
    pub fn spoken(&self, message: &Message, cx: &App) -> Option<String> {
        let (shown, _) = self.0.read(cx).under(message, cx)?;
        let all = shown.iter().map(|(shared, by)| words(shared, *by));
        let all: Vec<_> = all.collect();
        (!all.is_empty()).then(|| format!("From GitHub: {}", all.join("; ")))
    }
}

/// Such as "ridgeline/maps#7 · Pull request, open".
fn facts(shared: &Shared, by_author: bool) -> String {
    let place = name(&shared.url).unwrap_or_default();
    let who = if by_author {
        ""
    } else {
        " · Only you see this, with your account"
    };
    format!("{place} · {}{who}", about(shared))
}

fn words(shared: &Shared, by_author: bool) -> String {
    let facts = facts(shared, by_author).replace(" · ", ", ");
    format!("{}, {facts}", shared.title)
}

/// The page in Aulora, which shows what the reader's own account sees.
fn inside(shared: &Shared) -> Option<Route> {
    let place = name(&shared.url)?;
    let page = match (place.split_once('#'), shared.kind) {
        (Some((repository, number)), Some(kind)) => Page::Thread(Subject {
            repository: repository.to_owned(),
            kind,
            number: number.parse().ok()?,
        }),
        _ => Page::Repository(place),
    };
    page.route()
}

fn drawn(services: &Services, message: &Id) -> Drawn {
    let linked = services.linked();
    let shown = linked.of(message).into_iter();
    let shown = shown.map(|one| (one.shared.clone(), one.by_author));
    (shown.collect(), linked.own(message))
}

impl Deck {
    /// Nothing for most messages.
    fn under(&self, message: &Message, cx: &App) -> Option<Drawn> {
        if message.deleted_at.is_some() || !self.seen.contains_key(&message.id) {
            return None;
        }
        let model = self.model.as_ref()?.read(cx);
        let (shown, mut own) = drawn(model.services(cx)?, &message.id);
        let me = &model.access().workspace(cx)?.kept.user;
        if message.author != *me {
            own.clear();
        }
        (!shown.is_empty() || !own.is_empty()).then_some((shown, own))
    }

    fn find_model(&mut self, cx: &mut Context<Self>) -> Option<Entity<Model>> {
        if self.model.is_none() {
            let access = aulora_feature::numbered(self.account, cx)?;
            let model = Model::open(&access, cx);
            self.follows = Some(cx.subscribe(&model, |this, _, say: &Say, cx| match say {
                Say::Changed(Part::Cards) => this.compare(cx),
                Say::Offer { message, question } => this.ask(message, question, cx),
                Say::NotOffered { message, why } => {
                    if let Some(window) = this.window_of(message) {
                        tell(why, window, cx);
                    }
                }
                _ => {}
            }));
            self.model = Some(model);
        }
        self.model.clone()
    }

    fn see(&mut self, mut messages: Vec<(Id, String)>, cx: &mut Context<Self>) {
        messages.retain(|(id, text)| {
            let has = !links(text).is_empty();
            let had = if has {
                self.seen.entry(id.clone()).or_default();
                true
            } else {
                self.seen.remove(id).is_some()
            };
            has || had
        });
        if messages.is_empty() {
            return;
        }
        let Some(model) = self.find_model(cx) else {
            return;
        };
        model.update(cx, |model, cx| {
            model.drive(cx, |services, accounts, now| {
                services.see_messages(accounts, &messages, now)
            });
        });
        // Another tab can know all of it already.
        self.compare(cx);
    }

    /// Tells the view what is different.
    fn compare(&mut self, cx: &mut Context<Self>) {
        let mut changed = vec![];
        if let Some(model) = &self.model
            && let Some(services) = model.read(cx).services(cx)
        {
            for (message, before) in &mut self.seen {
                let now = drawn(services, message);
                if *before != now {
                    *before = now;
                    changed.push(message.clone());
                }
            }
        }
        if !changed.is_empty() {
            cx.emit(Changed(changed));
        }
    }

    /// Several views hear the same. Only the one where someone has pressed answers.
    fn window_of(&self, message: &Id) -> Option<AnyWindowHandle> {
        let pressed = self.pressed.as_ref().filter(|(own, _)| own == message);
        pressed.map(|(_, window)| *window)
    }

    fn offer(&mut self, message: Id, url: String, window: AnyWindowHandle, cx: &mut Context<Self>) {
        let Some(model) = self.model.clone() else {
            return;
        };
        self.pressed = Some((message.clone(), window));
        model.update(cx, |model, cx| {
            model.drive(cx, |services, accounts, now| {
                services.offer_link(accounts, message, &url, now)
            });
        });
    }

    /// They read first what others will see.
    fn ask(&mut self, message: &Id, question: &str, cx: &mut Context<Self>) {
        let (Some(window), Some(model)) = (self.window_of(message), self.model.clone()) else {
            return;
        };
        let answers = [PromptButton::cancel("Cancel"), PromptButton::new("Show it")];
        let answer = window.update(cx, |_, w, cx| {
            let title = "Show others the title?";
            w.prompt(PromptLevel::Info, title, Some(question), &answers, cx)
        });
        let Ok(answer) = answer else { return };
        cx.spawn(async move |_, cx| {
            let yes = matches!(answer.await, Ok(1));
            model.update(cx, |model, cx| {
                model.drive(cx, |services, accounts, now| {
                    services.answer_offer(accounts, yes, now)
                });
            });
        })
        .detach();
    }

    fn hide(&mut self, message: Id, url: String, window: AnyWindowHandle, cx: &mut Context<Self>) {
        let Some(model) = self.model.clone() else {
            return;
        };
        self.pressed = Some((message.clone(), window));
        model.update(cx, |model, cx| {
            model.drive(cx, |services, accounts, now| {
                services.hide_link(accounts, message, url, now)
            });
        });
    }
}

/// A view that draws messages has no place for this, and the person has just pressed a button.
fn tell(words: &str, window: AnyWindowHandle, cx: &mut App) {
    let answer = window.update(cx, |_, w, cx| {
        let answers = [PromptButton::ok("Close")];
        w.prompt(
            PromptLevel::Info,
            "That didn’t work",
            Some(words),
            &answers,
            cx,
        )
    });
    if let Ok(answer) = answer {
        cx.spawn(async move |_| {
            let _ = answer.await;
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::github::{ItemState, Kind};

    #[test]
    fn a_card_leads_to_its_page_and_says_who_sees_it() {
        let mut shared = Shared {
            url: "https://github.com/ridgeline/maps/pull/7".into(),
            title: "Faster maps".into(),
            kind: Some(Kind::Pull),
            state: Some(ItemState::Open),
        };
        let route = inside(&shared).unwrap().to_string();
        assert_eq!(route, "github/pull/ridgeline~maps~7");
        assert_eq!(
            words(&shared, true),
            "Faster maps, ridgeline/maps#7, Pull request, open"
        );
        assert!(words(&shared, false).ends_with("Only you see this, with your account"));
        shared.url = "https://github.com/ridgeline/maps".into();
        (shared.kind, shared.state) = (None, None);
        let route = inside(&shared).unwrap().to_string();
        assert_eq!(route, "github/repository/ridgeline~maps");
    }
}
