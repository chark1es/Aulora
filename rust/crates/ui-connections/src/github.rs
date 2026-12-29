//! GitHub: what waits for the person, their repositories, and what is in one.

use aulora_api::github::{Filter, Item, Kind as Sort, Repository};
use aulora_client_connections::{
    day::{Offset, read_moment},
    github::{FILTERS, filter, matches, parts, queue, reason, spoken, state},
    words::ago,
};
use aulora_connections::{GitHub, Services, Shown, Standing, Subject};
use aulora_ui_gpui::{
    Field,
    features::Host,
    kit::{self, Kind},
};
use aulora_workspace::Route;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Entity, FocusHandle, Focusable, SharedString,
    Stateful, Subscription, Window, div, prelude::*,
};

use crate::{
    model::{Model, press},
    parts::{Age, Look, OfAccount, find_account, line, place_of, stack},
};

/// What a tab of GitHub shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Page {
    Home,
    Repository(String),
    /// An issue or a pull request.
    Thread(Subject),
}

impl Page {
    /// Nothing for an address that is none of these.
    pub fn of(route: &Route) -> Option<Self> {
        let Some(kind) = route.kind() else {
            return Some(Self::Home);
        };
        let mut pieces = route.id()?.split('~');
        let repository = format!("{}/{}", pieces.next()?, pieces.next()?);
        parts(&repository)?;
        let number = pieces.next();
        if pieces.next().is_some() {
            return None;
        }
        let kind = match (kind, number) {
            ("repository", None) => return Some(Self::Repository(repository)),
            ("issue", Some(_)) => Sort::Issue,
            ("pull", Some(_)) => Sort::Pull,
            _ => return None,
        };
        Some(Self::Thread(Subject {
            repository,
            kind,
            number: number?.parse().ok()?,
        }))
    }

    pub fn route(&self) -> Option<Route> {
        let (kind, id) = match self {
            Self::Home => return Route::home("github").ok(),
            Self::Repository(name) => ("repository", name.replace('/', "~")),
            Self::Thread(subject) => {
                let kind = match subject.kind {
                    Sort::Issue => "issue",
                    Sort::Pull => "pull",
                };
                let name = subject.repository.replace('/', "~");
                (kind, format!("{name}~{}", subject.number))
            }
        };
        Route::object("github", kind, &id).ok()
    }

    pub fn title(&self) -> SharedString {
        match self {
            Self::Home => "GitHub".into(),
            Self::Repository(name) => name.clone().into(),
            Self::Thread(subject) => {
                let (_, name) = parts(&subject.repository).unwrap_or_default();
                format!("{name}#{}", subject.number).into()
            }
        }
    }
}

/// The page that an entry leads to.
pub fn page_of(item: &Item) -> Page {
    Page::Thread(Subject {
        repository: item.repository.clone(),
        kind: item.kind,
        number: item.number,
    })
}

/// A press that opens a page of GitHub.
pub fn to(look: &Look, page: &Page) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let (host, route) = (look.host.clone(), page.route());
    move |event, w, cx| {
        if let Some(route) = &route {
            host.open(route, place_of(event, cx), w, cx);
        }
    }
}

/// Shown instead of everything else until an account is connected.
pub fn unconnected(look: &Look, about: &'static str) -> Div {
    let host = look.host.clone();
    kit::column()
        .child(look.text("about", about))
        .child(line().child(look.button(
            "connect",
            "Connected accounts",
            Kind::Main,
            move |event, w, cx| {
                if let Ok(route) = Route::home("connections") {
                    host.open(&route, place_of(event, cx), w, cx);
                }
            },
        )))
}

/// One issue or pull request in a list.
pub fn item(look: &Look, name: &str, item: &Item, now: i64, offset: Offset) -> Stateful<Div> {
    let when = read_moment(&item.updated_at).map(|at| ago(at, now, offset));
    let mut about = format!(
        "{}#{} · {}",
        item.repository,
        item.number,
        state(item.state, item.draft)
    );
    if let Some(author) = &item.author {
        about.push_str(&format!(" · by {author}"));
    }
    if let Some(when) = &when {
        about.push_str(&format!(" · changed {when}"));
    }
    if !item.labels.is_empty() {
        about.push_str(&format!(" · {}", item.labels.join(", ")));
    }
    let words = format!("{}. {about}", spoken(item));
    kit::entry(look.colors, look.id(name), words)
        .child(kit::text(item.title.clone()).line_clamp(2))
        .child(look.muted(about))
        .on_click(to(look, &page_of(item)))
}

/// Asks for the person's repositories and for these lists, unless somebody has already.
pub fn ask(model: &Entity<Model>, lists: Vec<Shown>, cx: &mut App) {
    let model = model.clone();
    // The model can be what is changing.
    cx.defer(move |cx| {
        let Some(services) = model.read(cx).services(cx) else {
            return;
        };
        if !is_connected(services) {
            return;
        }
        let github = services.github();
        let owners = !is_asked(github.owners());
        let missing: Vec<u64> = github
            .owners()
            .items()
            .iter()
            .filter(|owner| !owner.suspended)
            .map(|owner| owner.id)
            .filter(|owner| !github.repositories(*owner).is_some_and(is_asked))
            .collect();
        let mut lists = lists;
        lists.retain(|shown| !github.items(shown).is_some_and(is_asked));
        if !owners && missing.is_empty() && lists.is_empty() {
            return;
        }
        model.update(cx, |model, cx| {
            if owners {
                model.drive(cx, |services, accounts, now| {
                    services.open_owners(accounts, false, now)
                });
            }
            for owner in missing {
                model.drive(cx, |services, accounts, now| {
                    services.open_repositories(accounts, owner, false, now)
                });
            }
            for shown in lists {
                model.drive(cx, |services, accounts, now| {
                    services.open_items(accounts, &shown, false, now)
                });
            }
        });
    });
}

pub struct HubView {
    model: Option<Entity<Model>>,
    host: Host,
    /// Nothing on the home page.
    repository: Option<String>,
    kind: Sort,
    filter: Filter,
    find: Field,
    focus: FocusHandle,
    _types: Subscription,
    _follows: Option<Subscription>,
}

impl HubView {
    pub fn new(host: Host, repository: Option<String>, cx: &mut Context<Self>) -> Self {
        let find = Field::line(host.control_id("github.find"), "Find a repository", cx)
            .placeholder("Find a repository", cx);
        Self {
            _types: find.observe(cx, |_, cx| cx.notify()),
            _follows: None,
            model: None,
            host,
            repository,
            kind: Sort::Pull,
            filter: Filter::Open,
            find,
            focus: cx.focus_handle().tab_stop(true),
        }
    }

    fn shown(&self) -> Option<Shown> {
        Some(Shown {
            repository: self.repository.clone()?,
            kind: self.kind,
            filter: self.filter,
        })
    }

    /// Asks for what this page shows and nobody has asked for yet.
    fn look(&mut self, cx: &mut Context<Self>) {
        if let Some(model) = &self.model {
            ask(model, self.shown().into_iter().collect(), cx);
        }
    }

    fn choose(&mut self, kind: Sort, filter: Filter, cx: &mut Context<Self>) {
        (self.kind, self.filter) = (kind, filter);
        self.look(cx);
        cx.notify();
    }

    fn row(&self, look: &Look, one: &Repository) -> Stateful<Div> {
        let page = Page::Repository(one.name.clone());
        let mut about = vec![one.name.clone()];
        if one.private {
            about.push("private".into());
        }
        if one.archived {
            about.push("archived".into());
        }
        about.extend(one.description.clone());
        let look_of = kit::Row {
            chosen: self.repository.as_ref() == Some(&one.name),
            ..kit::Row::default()
        };
        let (_, short) = parts(&one.name).unwrap_or(("", one.name.as_str()));
        let id = look.id(&format!("repository.{}", one.name.replace('/', "~")));
        kit::row(look.colors, id, short.to_owned(), about.join(", "), look_of)
            .on_click(to(look, &page))
    }

    /// The person's repositories, by whom they belong to.
    fn list(
        &self,
        look: &Look,
        model: &Entity<Model>,
        github: &GitHub,
        w: &Window,
        cx: &App,
    ) -> Stateful<Div> {
        let words = self.find.value(cx);
        let owners = github.owners();
        let groups: Vec<_> = owners
            .items()
            .iter()
            .map(|owner| {
                let list = github.repositories(owner.id);
                let rows = list.into_iter().flat_map(|list| list.items());
                let rows = rows.filter(|one| matches(one, &words));
                let rows: Vec<_> = rows.map(|one| self.row(look, one)).collect();
                let id = owner.id;
                let more = list.filter(|list| list.pages().next().is_some());
                let more = more.filter(|list| !list.items().is_empty()).map(|list| {
                    let name = format!("more.{id}");
                    if list.is_loading() {
                        look.waiting(&name, "Loading…")
                    } else {
                        let press = press(model, move |services, accounts, now| {
                            services.more_repositories(accounts, id, now)
                        });
                        look.button(&name, "Show more", Kind::Quiet, press)
                    }
                });
                let note = if owner.suspended {
                    Some("GitHub has paused Aulora’s access here.".to_owned())
                } else {
                    let problem = list.and_then(|list| list.problem());
                    problem.map(|problem| problem.message.clone())
                };
                stack()
                    .mt_3()
                    .gap_1()
                    .child(kit::section(
                        look.id(&format!("owner.{id}")),
                        owner.account.clone(),
                    ))
                    .children(note.map(|note| look.note(&format!("owner.{id}.note"), note)))
                    .children(rows)
                    .children(more)
            })
            .collect();
        let none = owners.pages().is_empty();
        let host = self.host.clone();
        let install = github.install_url().map(str::to_owned).map(|url| {
            look.button(
                "install",
                "Choose repositories at GitHub",
                Kind::Quiet,
                move |_, _, cx| host.open_external(&url, cx),
            )
        });
        let home = kit::Row {
            chosen: self.repository.is_none(),
            count: waiting(github),
            ..kit::Row::default()
        };
        let spoken = match home.count {
            0 => "For you".to_owned(),
            many => format!("For you, {many} waiting"),
        };
        kit::side_list(look.colors, look.id("list"), "Repositories")
            .child(
                kit::row(look.colors, look.id("home"), "For you", spoken, home)
                    .on_click(to(look, &Page::Home)),
            )
            .child(self.find.show_bare(look.colors, w, cx))
            .children(groups)
            .when(none, |x| {
                x.child(look.note(
                    "none",
                    "Aulora can’t see any repository yet. Install its GitHub App where yours are.",
                ))
            })
            .children(install)
    }

    /// Reviews and work that wait for the person.
    /// Comments that GitHub didn't take, wherever they were written. Their page can be closed.
    fn refused(look: &Look, model: &Entity<Model>, services: &Services, cx: &App) -> Option<Div> {
        let all = services.letters().iter();
        let all = all.filter(|one| one.wish.is_comment());
        let refused = all.filter(|one| matches!(one.standing, Standing::Refused(_)));
        let refused = look.letters(model, services, refused, cx);
        (!refused.is_empty()).then(|| {
            stack()
                .child(kit::section(
                    look.id("refused"),
                    "Comments that didn’t arrive",
                ))
                .children(refused)
        })
    }

    fn home(&self, look: &Look, model: &Entity<Model>, services: &Services, cx: &App) -> Div {
        let (offset, now) = clock(model, cx);
        let github = services.github();
        let kept = github.queue();
        let groups = kept.get().map(|kept| queue(&kept.items));
        let empty = groups.as_ref().is_some_and(Vec::is_empty);
        let groups = groups.into_iter().flatten().map(|(why, items)| {
            let name = format!("{why:?}").to_lowercase();
            let rows: Vec<_> = items
                .iter()
                .map(|one| {
                    let id = one.repository.replace('/', "~");
                    let id = format!("waiting.{id}.{}", one.number);
                    item(look, &id, one, now, &offset)
                })
                .collect();
            stack()
                .child(kit::section(look.id(&name), reason(why)))
                .children(rows)
        });
        let groups: Vec<_> = groups.collect();
        let age = Age::of(kept).words(services.is_online(), now, &offset);
        let sync = press(model, Services::sync_queue);
        page(
            look,
            look.head()
                .child(kit::title(look.id("title"), "For you"))
                .child(
                    line()
                        .child(look.status("age", age).flex_1())
                        .child(look.button("sync", "Ask GitHub now", Kind::Other, sync)),
                )
                .children(look.notice(model, cx)),
            look.body("queue")
                .children(Self::refused(look, model, services, cx))
                .when(empty, |x| {
                    x.child(look.text(
                        "nothing",
                        "Nothing waits for you. Reviews, changes and issues that need you show \
                         up here.",
                    ))
                })
                .children(groups),
        )
    }

    fn repository(
        &self,
        look: &Look,
        model: &Entity<Model>,
        services: &Services,
        shown: &Shown,
        cx: &Context<Self>,
    ) -> Div {
        let (offset, now) = clock(model, cx);
        let list = services.github().items(shown);
        let kinds = [(Sort::Pull, "Pull requests"), (Sort::Issue, "Issues")];
        let kinds: Vec<_> = kinds
            .into_iter()
            .map(|(kind, words)| {
                let filter = self.filter;
                let press = cx.listener(move |this, _, _, cx| this.choose(kind, filter, cx));
                look.choice(words, words, self.kind == kind, press)
            })
            .collect();
        let filters: Vec<_> = FILTERS
            .into_iter()
            .map(|one| {
                let (kind, words) = (self.kind, filter(one));
                let press = cx.listener(move |this, _, _, cx| this.choose(kind, one, cx));
                look.choice(words, words, self.filter == one, press)
            })
            .collect();
        let rows = list.into_iter().flat_map(|list| list.items());
        let rows: Vec<_> = rows
            .map(|one| {
                let id = format!("item.{}", one.number);
                item(look, &id, one, now, &offset)
            })
            .collect();
        let empty = list.is_some_and(|list| list.pages().is_empty());
        // A page can be empty with more after it.
        let more = list.filter(|list| list.pages().next().is_some() && list.pages().is_begun());
        let more = more.map(|list| {
            if list.is_loading() {
                return look.waiting("more", "Loading…");
            }
            let shown = shown.clone();
            let press = press(model, move |services, accounts, now| {
                services.more_items(accounts, &shown, now)
            });
            look.button("more", "Show more", Kind::Other, press)
        });
        let age = list.map_or("Loading…".to_owned(), |list| {
            Age::of_list(list).words(services.is_online(), now, &offset)
        });
        let again = {
            let shown = shown.clone();
            press(model, move |services, accounts, now| {
                services.open_items(accounts, &shown, true, now)
            })
        };
        page(
            look,
            look.head()
                .child(kit::title(look.id("title"), shown.repository.clone()))
                .child(line().children(kinds).children(filters))
                .child(
                    line()
                        .child(look.status("age", age).flex_1())
                        .child(look.button("again", "Refresh", Kind::Quiet, again)),
                )
                .children(look.notice(model, cx)),
            look.body("items")
                .when(empty, |x| {
                    x.child(look.text("nothing", "There is nothing like that here."))
                })
                .children(rows)
                .children(more),
        )
    }
}

/// Whether someone has asked for a list, also if that failed. Then the person decides about
/// another try.
fn is_asked<T: aulora_client_connections::github::Named>(
    list: &aulora_connections::List<T>,
) -> bool {
    list.at().is_some() || list.is_loading() || list.problem().is_some()
}

pub fn is_connected(services: &Services) -> bool {
    let github = aulora_api::connections::Service::Github;
    services.links().active(github).is_some()
}

/// How much waits for the person, for the badge.
pub fn waiting(github: &GitHub) -> u32 {
    let kept = github.queue().get();
    let groups = kept.map(|kept| queue(&kept.items)).unwrap_or_default();
    groups.iter().map(|(_, items)| items.len() as u32).sum()
}

/// The reader's zone, and what time it is.
pub fn clock(model: &Entity<Model>, cx: &App) -> (impl Fn(i64) -> i64 + use<>, i64) {
    let model = model.read(cx);
    (model.offset(), model.access().server_time(cx))
}

/// What stays at the top, over what scrolls.
pub fn page(look: &Look, head: Div, body: Stateful<Div>) -> Div {
    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(kit::color(look.colors.chat))
        .child(head)
        .child(body)
}

impl OfAccount for HubView {
    fn host(&self) -> &Host {
        &self.host
    }
    fn model(&self) -> Option<&Entity<Model>> {
        self.model.as_ref()
    }
    fn attach(&mut self, model: Entity<Model>, cx: &mut Context<Self>) {
        self._follows = Some(cx.observe(&model, |this, _, cx| {
            this.look(cx);
            cx.notify();
        }));
        self.model = Some(model);
        self.look(cx);
    }
}

impl Focusable for HubView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for HubView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let missing = find_account(self, cx);
        let look = Look::new(&self.host, "github", cx);
        let alone = |column: Div| -> AnyElement {
            kit::page(look.id("page"), "GitHub")
                .track_focus(&self.focus)
                .child(column)
                .into_any_element()
        };
        let model = self.model.clone();
        let services = model.as_ref().and_then(|model| model.read(cx).services(cx));
        let (Some(model), Some(services)) = (&model, services) else {
            return alone(kit::column().child(look.text("missing.account", missing)));
        };
        if services.links().all().get().is_none() {
            let (offset, now) = clock(model, cx);
            let age = Age::of(services.links().all()).words(services.is_online(), now, &offset);
            return alone(kit::column().child(look.status("age", age)));
        }
        if !is_connected(services) {
            let connect = unconnected(
                &look,
                "Connect your GitHub account to see your repositories, issues and pull requests \
                 here.",
            );
            return alone(connect.children(Self::refused(&look, model, services, cx)));
        }
        let shown = match self.shown() {
            None => self.home(&look, model, services, cx),
            Some(shown) => self.repository(&look, model, services, &shown, cx),
        };
        div()
            .id(look.id("page"))
            .track_focus(&self.focus)
            .flex()
            .size_full()
            .child(self.list(&look, model, services.github(), w, cx))
            .child(div().flex_1().min_w_0().h_full().child(shown))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_page_has_an_address_that_leads_back() {
        let subject = Subject {
            repository: "ridge-line/maps_2.0".into(),
            kind: Sort::Pull,
            number: 7,
        };
        let pages = [
            (Page::Home, "github"),
            (
                Page::Repository("ridge-line/maps_2.0".into()),
                "github/repository/ridge-line~maps_2.0",
            ),
            (Page::Thread(subject), "github/pull/ridge-line~maps_2.0~7"),
        ];
        for (page, address) in pages {
            let route = page.route().unwrap();
            assert_eq!(route.to_string(), address);
            assert_eq!(Page::of(&route), Some(page));
        }
        for (kind, id) in [
            ("repository", "maps"),
            ("repository", "a~b~7"),
            ("issue", "a~b"),
            ("issue", "a~b~c"),
            ("pull", "a~b~1~2"),
            ("branch", "a~b"),
        ] {
            let route = Route::object("github", kind, id).unwrap();
            assert_eq!(Page::of(&route), None, "{route}");
        }
    }
}
