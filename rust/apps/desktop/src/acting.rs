//! What `aulora_people::offers` has for a conversation, done from any view that shows it.
use aulora_api::Id;
use aulora_desktop_people::Model as Known;
use aulora_feature::HostAccount as _;
use aulora_people::{Offer, Say as Told};
use aulora_ui_gpui::features::Host;
use gpui::{
    AppContext as _, Context, Entity, PromptButton, PromptLevel, SharedString, Subscription, Window,
};

/// The last thing that was asked for in one view.
#[derive(Default)]
pub struct Acting {
    /// Why it didn't work, until something else is asked for.
    pub refused: Option<SharedString>,
    /// Whoever says so.
    asked: Option<(Entity<Known>, Subscription)>,
}

pub trait Acts: Sized + 'static {
    fn acting(&mut self) -> &mut Acting;
}

/// Asks first about what can't be taken back.
pub fn choose<V: Acts>(
    view: &mut V,
    host: &Host,
    channel: &Id,
    offer: Offer,
    w: &mut Window,
    cx: &mut Context<V>,
) {
    let access = host.account(cx);
    let lists = access.as_ref().and_then(|access| access.workspace(cx));
    let lists = lists.map(|account| &account.lists);
    let Some((lists, own)) = lists.and_then(|lists| Some((lists, lists.channel(channel)?))) else {
        return;
    };
    let Some(question) = offer.question(own, &lists.title(own)) else {
        return act(view, host, channel, offer, cx);
    };
    let answers = [
        PromptButton::cancel("Cancel"),
        PromptButton::new(question.yes),
    ];
    let (title, text) = (question.title, question.text);
    let answer = w.prompt(PromptLevel::Warning, &title, Some(text), &answers, cx);
    let (host, channel) = (host.clone(), channel.clone());
    cx.spawn(async move |view, cx| {
        if matches!(answer.await, Ok(1)) {
            let _ = view.update(cx, |view, cx| act(view, &host, &channel, offer, cx));
        }
    })
    .detach();
}

fn act<V: Acts>(view: &mut V, host: &Host, channel: &Id, offer: Offer, cx: &mut Context<V>) {
    let Some(access) = host.account(cx) else {
        return;
    };
    let known = Known::of(&access, cx);
    view.acting().refused = None;
    // It says so if this doesn't work.
    let hears = cx.subscribe(&known, |view, _, told: &Told, cx| {
        if let Told::Tell(words) = told {
            view.acting().refused = Some(words.clone().into());
            cx.notify();
        }
    });
    known.update(cx, |known, cx| {
        known.drive(cx, |people, accounts, now| {
            people.act(accounts, channel, offer, now)
        });
    });
    view.acting().asked = Some((known, hears));
    cx.notify();
}
