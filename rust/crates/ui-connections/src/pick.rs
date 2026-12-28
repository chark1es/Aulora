//! Choosing an issue or pull request for another feature, such as a card on a board.

use std::rc::Rc;

use aulora_api::github::{Filter, Item, Kind as Sort};
use aulora_client_connections::github::{matches, spoken};
use aulora_connections::{Services, Shown};
use aulora_feature::HostAccount;
use aulora_ui_gpui::{
    Field,
    features::Host,
    kit::{self, Kind},
};
use gpui::{
    AnyView, App, AppContext as _, Context, Div, Entity, Stateful, Subscription, Window, prelude::*,
};

use crate::{
    github::{ask, is_connected},
    model::{Model, press},
    parts::{Look, line, stack},
};

/// So many repositories are shown. The field finds the others.
const FEW: usize = 20;

/// What becomes of the address that someone has chosen.
pub type Pick = Rc<dyn Fn(String, &mut Window, &mut App)>;

struct PickView {
    host: Host,
    model: Entity<Model>,
    pick: Pick,
    find: Field,
    /// Nothing as long as someone looks for one.
    repository: Option<String>,
    _follows: [Subscription; 2],
}

/// Shows what this person can choose from. Nothing without a connected account.
pub fn choose_from_github(host: &Host, pick: Pick, cx: &mut App) -> Option<AnyView> {
    let access = host.account(cx)?;
    let model = Model::open(&access, cx);
    let connected = model.read(cx).services(cx).is_some_and(is_connected);
    if !connected {
        return None;
    }
    let host = host.clone();
    let view = cx.new(|cx| {
        let find = Field::line(host.control_id("pick.find"), "Find a repository", cx);
        let this = PickView {
            _follows: [
                find.observe(cx, |_: &mut PickView, cx| cx.notify()),
                cx.observe(&model, |this: &mut PickView, _, cx| {
                    this.look(cx);
                    cx.notify();
                }),
            ],
            host,
            model,
            pick,
            find,
            repository: None,
        };
        this.look(cx);
        this
    });
    Some(view.into())
}

impl PickView {
    fn shown(&self) -> Vec<Shown> {
        let all = self.repository.iter().flat_map(|repository| {
            [Sort::Issue, Sort::Pull].map(|kind| Shown {
                repository: repository.clone(),
                kind,
                filter: Filter::Open,
            })
        });
        all.collect()
    }

    fn look(&self, cx: &mut App) {
        ask(&self.model, self.shown(), cx);
    }

    fn enter(&mut self, repository: Option<String>, cx: &mut Context<Self>) {
        self.repository = repository;
        self.look(cx);
        cx.notify();
    }

    fn entry(&self, look: &Look, name: &str, one: &Item) -> Stateful<Div> {
        let place = format!("{}#{}", one.repository, one.number);
        let (pick, url) = (self.pick.clone(), one.url.clone());
        kit::entry(look.colors, look.id(name), format!("Link {}", spoken(one)))
            .child(kit::text(one.title.clone()).line_clamp(2))
            .child(look.muted(place))
            .on_click(move |_, w, cx| pick(url.clone(), w, cx))
    }

    /// What waits for the person, and their repositories.
    fn begin(&self, look: &Look, services: &Services, w: &Window, cx: &Context<Self>) -> Div {
        let github = services.github();
        let words = self.find.value(cx);
        let waiting = github.queue().get().map(|queue| queue.items.as_slice());
        let waiting = waiting.unwrap_or_default().iter().enumerate();
        let waiting: Vec<_> = waiting
            .map(|(at, one)| self.entry(look, &format!("waits.{at}"), &one.item))
            .collect();
        let owners = github.owners().items().iter();
        let lists = owners.filter_map(|owner| github.repositories(owner.id));
        let all = lists.flat_map(|list| list.items());
        let found = all.filter(|one| matches(one, &words)).take(FEW);
        let found: Vec<_> = found
            .map(|one| {
                let name = one.name.clone();
                let id = format!("repository.{}", name.replace('/', "~"));
                let enter = cx.listener(move |this: &mut Self, _, _, cx| {
                    this.enter(Some(name.clone()), cx);
                });
                look.button(&id, one.name.clone(), Kind::Quiet, enter)
            })
            .collect();
        let nothing = found.is_empty().then(|| {
            let words = if github.owners().is_loading() {
                "Loading…"
            } else {
                "There is no repository like that."
            };
            look.status("nothing", words)
        });
        let problem = github.owners().problem();
        stack()
            .when(!waiting.is_empty(), |x| {
                x.child(kit::section(look.id("waits"), "What waits for you"))
                    .children(waiting)
            })
            .child(kit::section(look.id("repositories"), "Repositories"))
            .child(self.find.show(look.colors, w, cx))
            .children(problem.map(|why| look.problem("problem", why.message.clone())))
            .children(nothing)
            .child(line().children(found))
    }

    /// What is open in one of them.
    fn open(&self, look: &Look, services: &Services, shown: &Shown) -> Div {
        let (id, title) = match shown.kind {
            Sort::Issue => ("issues", "Open issues"),
            Sort::Pull => ("pulls", "Open pull requests"),
        };
        let head = kit::section(look.id(id), title);
        let Some(list) = services.github().items(shown) else {
            return stack()
                .child(head)
                .child(look.status(&format!("{id}.wait"), "Loading…"));
        };
        let rows = list.items().iter().enumerate();
        let rows: Vec<_> = rows
            .map(|(at, one)| self.entry(look, &format!("{id}.{at}"), one))
            .collect();
        let state = if list.is_loading() {
            Some("Loading…")
        } else if rows.is_empty() && list.problem().is_none() {
            Some("Nothing is open here.")
        } else {
            None
        };
        let more = !list.is_loading() && !rows.is_empty() && list.pages().next().is_some();
        let more = more.then(|| {
            let shown = shown.clone();
            let press = press(&self.model, move |services, accounts, now| {
                services.more_items(accounts, &shown, now)
            });
            let name = format!("{id}.more");
            line().child(look.button(&name, "Show more", Kind::Quiet, press))
        });
        let problem = list.problem().map(|why| why.message.clone());
        stack()
            .child(head)
            .children(rows)
            .children(problem.map(|why| look.problem(&format!("{id}.problem"), why)))
            .children(state.map(|words| look.status(&format!("{id}.state"), words)))
            .children(more)
    }
}

impl Render for PickView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::new(&self.host, "pick", cx);
        let services = self.model.read(cx).services(cx);
        let Some(services) = services.filter(|services| is_connected(services)) else {
            let words = "Your GitHub account isn’t connected any more.";
            return stack().child(look.status("gone", words));
        };
        let Some(repository) = &self.repository else {
            return self.begin(&look, services, w, cx);
        };
        let back = cx.listener(|this: &mut Self, _, _, cx| this.enter(None, cx));
        let lists = self.shown();
        let lists: Vec<_> = lists
            .iter()
            .map(|shown| self.open(&look, services, shown))
            .collect();
        stack()
            .child(
                line()
                    .child(look.text("repository", repository.clone()).flex_1())
                    .child(look.button("back", "Another repository", Kind::Quiet, back)),
            )
            .children(lists)
    }
}
