//! The channels that somebody can see and hasn't joined.

use aulora_account::Account;
use aulora_api::{Id, access::Channel};
use aulora_people::{Offer, offers};
use aulora_ui_gpui::{
    Field,
    features::Host,
    kit::{self, Kind},
};
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, Render, SharedString, Stateful,
    Subscription, Window, div, prelude::*,
};

use crate::{
    chat,
    model::Model,
    parts::{NOBODY, OfAccount, hold_focus, is_attached, now, place_of},
};

pub const TITLE: &str = "Channels to join";

pub struct ChannelsView {
    host: Host,
    model: Option<Entity<Model>>,
    field: Field,
    _typed: Subscription,
    _follows: Option<Subscription>,
}

impl OfAccount for ChannelsView {
    fn host(&self) -> &Host {
        &self.host
    }

    fn model(&self) -> Option<&Entity<Model>> {
        self.model.as_ref()
    }

    fn attach(&mut self, model: Entity<Model>, cx: &mut Context<Self>) {
        self._follows = Some(cx.observe(&model, |_, _, cx| cx.notify()));
        self.model = Some(model);
    }
}

/// By name, and only those with the phrase in their name or in what they are about.
fn open_to<'a>(account: &'a Account, phrase: &str) -> Vec<&'a Channel> {
    let phrase = phrase.trim().to_lowercase();
    let now = now(account);
    let has = |text: &Option<String>| {
        let text = text.as_deref().unwrap_or_default();
        text.to_lowercase().contains(&phrase)
    };
    let all = account.lists.channels();
    let all = all.filter(|channel| has(&channel.name) || has(&channel.topic));
    let all = all.filter(|channel| offers(account, &channel.id, now).contains(&Offer::Join));
    let mut all: Vec<_> = all.filter(|channel| !channel.archived).collect();
    all.sort_by_key(|channel| channel.name.as_ref().map(|name| name.to_lowercase()));
    all
}

impl ChannelsView {
    pub fn new(host: Host, cx: &mut Context<Self>) -> Self {
        let field = Field::line(host.control_id("channels.name"), "Find channels", cx)
            .placeholder("Name", cx);
        Self {
            _typed: field.observe(cx, |_, cx| cx.notify()),
            host,
            model: None,
            field,
            _follows: None,
        }
    }

    fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("channels.{name}"))
    }

    fn join(&self, channel: &Id, cx: &mut Context<Self>) {
        if let Some(model) = &self.model {
            model.update(cx, |model, cx| {
                model.drive(cx, |people, accounts, now| {
                    people.act(accounts, channel, Offer::Join, now)
                });
            });
        }
    }

    fn row(&self, channel: &Channel, busy: bool, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.host.colors(cx);
        let title: SharedString = channel.name.clone().unwrap_or_default().into();
        let topic = channel.topic.clone().unwrap_or_default();
        let id = |name: &str| self.id(&format!("{name}.{}", channel.id));
        let (own, joins) = (channel.id.clone(), channel.id.clone());
        let look = kit::button(colors, id("open"), "Open", Kind::Quiet, true)
            .aria_label(format!("Open {title}"))
            .on_click(cx.listener(move |this, event, w, cx| {
                if let Some(route) = chat(&own) {
                    this.host.open(&route, place_of(event, cx), w, cx);
                }
            }));
        let join = kit::button(colors, id("join"), "Join", Kind::Other, !busy)
            .aria_label(format!("Join {title}"))
            .when(!busy, |x| {
                x.on_click(cx.listener(move |this, _, _, cx| this.join(&joins, cx)))
            });
        div()
            .id(id("row"))
            .role(gpui::Role::Group)
            .aria_label(format!("{title}, {topic}"))
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .py_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(kit::text(title))
                    .child(kit::muted(colors, topic)),
            )
            .child(look)
            .child(join)
    }

    fn page(&self, model: &Model, w: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let (people, account) = (model.people()?, model.access.workspace(cx)?);
        let colors = self.host.colors(cx);
        let phrase = self.field.value(cx);
        let found = open_to(account, &phrase);
        let nothing = found.is_empty().then(|| {
            let words = if phrase.trim().is_empty() {
                "You have joined every channel that you can see."
            } else {
                "No channel that you could join has that in its name."
            };
            kit::status(colors, self.id("nothing"), words, false)
        });
        let rows = found
            .into_iter()
            .map(|channel| self.row(channel, people.is_acting(&channel.id), cx));
        let rows: Vec<_> = rows.collect();
        let problem = model.notice();
        let problem = problem.map(|words| kit::status(colors, self.id("problem"), words, true));
        let column = kit::column()
            .child(kit::title(self.id("title"), TITLE))
            .child(self.field.show(colors, w, cx))
            .children(problem)
            .children(nothing)
            .children(rows);
        Some(column.into_any_element())
    }
}

impl Focusable for ChannelsView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for ChannelsView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let there = is_attached(self, cx);
        let model = self.model.clone().filter(|_| there);
        let shown = model.and_then(|model| self.page(model.read(cx), w, cx));
        let colors = self.host.colors(cx);
        let nobody = || kit::status(colors, self.id("nobody"), NOBODY, false).into_any_element();
        let page = kit::page(self.id("page"), TITLE);
        hold_focus(page, shown.is_none(), &self.focus_handle(cx))
            .child(shown.unwrap_or_else(nobody))
    }
}
