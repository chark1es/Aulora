//! What people with rights over the workspace change here.
use crate::{
    asked::{Asked, Text},
    bans,
    categories::CategorySettings,
    channels::NewChannel,
    features::FeaturesPage,
    for_members, invites, log,
    portrait::logo,
    roles::Roles,
    workspace,
};
use aulora_api::{
    Id,
    access::{
        Category, CreateCategory, GetSettings, Permission, Settings, UpdateSettings,
        UpdateWorkspace,
    },
};
use aulora_client_settings::features::UNCHANGED;
use aulora_web_identity::{MailPage, SignInPage, run};
use aulora_web_shell::{Feature, Part, Place, Route, Shell, View, later};
use aulora_web_ui::{For, Show, TextArea, TextField, Toggle, empties, once_drawn};
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::HtmlElement;

/// The administration, whose pages are in several parts of the client. The first
/// screen has the list of them, so opening one loads only the part that draws it.
pub struct Admin {
    /// Draws [`pages`].
    pub pages: Part,
    pub server: Part,
    pub bots: Part,
    pub bot: Part,
    /// Draws [`comings`].
    pub comings: Part,
}

/// Which part draws a page.
#[derive(Clone, Copy, PartialEq)]
enum Drawn {
    Here,
    Server,
    Bots,
    Comings,
}

struct Page {
    name: &'static str,
    title: &'static str,
    /// One of these is enough to see it. None at all means that only owners do.
    rights: &'static [Permission],
    from: Drawn,
}

const fn page(
    name: &'static str,
    title: &'static str,
    rights: &'static [Permission],
    from: Drawn,
) -> Page {
    Page {
        name,
        title,
        rights,
        from,
    }
}

static PAGES: [Page; 18] = [
    page(
        "workspace",
        "Workspace",
        &[Permission::ManageWorkspace],
        Drawn::Here,
    ),
    page(
        "features",
        "Features",
        &[Permission::ManageWorkspace],
        Drawn::Here,
    ),
    page(
        "channels",
        "Channels",
        &[Permission::ManageChannels],
        Drawn::Here,
    ),
    page("roles", "Roles", &[Permission::ManageRoles], Drawn::Here),
    page(
        "invites",
        "Invites",
        &[Permission::CreateInvites, Permission::DeleteInvites],
        Drawn::Comings,
    ),
    page("bans", "Bans", &[Permission::Ban], Drawn::Comings),
    page(
        "audit",
        "Audit log",
        &[Permission::ViewAuditLog],
        Drawn::Comings,
    ),
    page(
        "webhooks",
        "Webhooks",
        &[Permission::ManageWebhooks],
        Drawn::Bots,
    ),
    page("bots", "Bots", &[Permission::ManageBots], Drawn::Bots),
    page(
        "bot-tokens",
        "Tokens for AI clients",
        &[Permission::ManageBots],
        Drawn::Bots,
    ),
    page("server", "Server", &[], Drawn::Server),
    page("storage", "Storage", &[], Drawn::Server),
    page("variables", "Variables", &[], Drawn::Server),
    page("mail", "Mail", &[], Drawn::Here),
    page("sign-in", "Sign-in", &[], Drawn::Here),
    page("backups", "Backups", &[], Drawn::Server),
    page("updates", "Updates", &[], Drawn::Server),
    page("license", "License", &[], Drawn::Server),
];

impl Page {
    fn may(&self) -> bool {
        if self.rights.is_empty() {
            return workspace().is_owner();
        }
        // That right can also come from a single channel.
        let webhooks = Permission::ManageWebhooks;
        let own = |right: &Permission| {
            workspace().can(*right) || (*right == webhooks && !places_with(webhooks).is_empty())
        };
        self.rights.iter().any(own)
    }
}

/// The channels where this person has a right, by what they are called. Tracks
/// them.
pub fn places_with(right: Permission) -> Vec<(Id, String)> {
    let channels = workspace().channels().get().into_values();
    let own = channels.filter(|one| !one.kind.is_direct() && one.permissions.has(right));
    own.map(|one| (one.id.clone(), workspace().title(&one)))
        .collect()
}

/// The name of the page at this address. A bot has a page of its own.
fn named(route: &Route) -> String {
    match route {
        Route::Admin(Some(section)) => section.to_string(),
        Route::Bot(_) => "bots".into(),
        _ => String::new(),
    }
}

impl Feature for Admin {
    fn name(&self) -> &'static str {
        "admin"
    }
    fn label(&self) -> Option<&'static str> {
        Some("Admin")
    }
    fn home(&self) -> Route {
        Route::Admin(None)
    }
}

impl View for Admin {
    fn shown(&self, _: Shell) -> Signal<bool> {
        Signal::derive(|| PAGES.iter().any(Page::may))
    }

    fn view(&self, shell: Shell, place: Place) -> AnyView {
        let route = place.route.get_untracked();
        let name = named(&route);
        let page = PAGES.iter().find(|page| page.name == name);
        let part = match page.map(|page| page.from) {
            Some(Drawn::Server) => self.server,
            Some(Drawn::Comings) => self.comings,
            Some(Drawn::Bots) if matches!(route, Route::Bot(_)) => self.bot,
            Some(Drawn::Bots) => self.bots,
            Some(Drawn::Here) | None => self.pages,
        };
        let title = page.map_or("Administration", |page| page.title);
        later(shell, title, part, Some(place))
    }
}

/// Draws the list of the pages, and those about the workspace.
pub fn pages(shell: Shell, place: Place) -> AnyView {
    administration(shell, place, |shell, name, _| own(shell, name))
}

/// Draws a page of the administration in its part, for whoever may see it.
/// `draw` gets its name.
pub fn administration(
    shell: Shell,
    place: Place,
    draw: fn(Shell, &'static str, Place) -> AnyView,
) -> AnyView {
    let name = named(&place.route.get_untracked());
    let page = PAGES.iter().find(|page| page.name == name);
    for_members(shell, move || {
        page.map_or_else(menu, |page| {
            framed(page, move || draw(shell, page.name, place))
        })
    })
}

/// Draws invites, bans and the audit log. They are a part of the client by
/// themselves.
pub fn comings(shell: Shell, place: Place) -> AnyView {
    administration(shell, place, |shell, name, place| match name {
        "invites" => invites::page(shell, place),
        "bans" => bans::page(shell, place),
        _ => log::page(shell),
    })
}

fn framed(page: &'static Page, draw: impl Fn() -> AnyView + Send + Sync + 'static) -> AnyView {
    view! {
        <div class="page">
            <p>
                <a href=Route::Admin(None).to_string()>"Administration"</a>
            </p>
            <h1>{page.title}</h1>
            <Show
                when=move || page.may()
                fallback=|| view! { <p>"Your roles don't allow this."</p> }
            >
                {draw()}
            </Show>
        </div>
    }
    .into_any()
}

fn own(shell: Shell, name: &str) -> AnyView {
    match name {
        "workspace" => view! { <WorkspacePage shell /> }.into_any(),
        "channels" => view! { <ChannelsPage shell /> }.into_any(),
        "features" => view! { <FeaturesPage shell /> }.into_any(),
        "roles" => view! { <Roles shell /> }.into_any(),
        "mail" => view! { <MailPage shell /> }.into_any(),
        _ => view! { <SignInPage shell /> }.into_any(),
    }
}

fn menu() -> AnyView {
    view! {
        <div class="page">
            <h1>"Administration"</h1>
            <Show when=move || {
                let about = workspace().about();
                let nothing = about.with(|about| about.as_ref().map(|one| one.addons.is_empty()));
                nothing == Some(true) && workspace().can(Permission::ManageWorkspace)
            }>
                <p role="status">
                    "Boards, notes and everything else beside chat and calls is still switched off. "
                    <a href="/admin/features">"Choose what this workspace needs"</a>
                </p>
            </Show>
            <ul role="list" class="links">
                {PAGES
                    .iter()
                    .map(|page| {
                        view! {
                            <Show when=move || page.may()>
                                <li>
                                    <a href=format!("/admin/{}", page.name)>{page.title}</a>
                                </li>
                            </Show>
                        }
                    })
                    .collect_view()}
            </ul>
        </div>
    }
    .into_any()
}

#[component]
fn WorkspacePage(shell: Shell) -> impl IntoView {
    let (name, description) = (Text::new(""), Text::new(""));
    Effect::new(move |_| {
        if let Some(about) = workspace().about().get() {
            name.follow(about.name);
            description.follow(about.description);
        }
    });
    shell.protect(Signal::derive(move || {
        name.is_changed() || description.is_changed()
    }));
    let settings = Asked::new(shell, GetSettings {}).follow("workspace", &["workspace"]);
    let domains = Text::new("");
    Effect::new(move |_| {
        if let Some(now) = settings.with(|found| found.allowed_email_domains.join(", ")) {
            domains.follow(now);
        }
    });
    shell.protect(Signal::derive(move || domains.is_changed()));
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let (Some(called), Some(described)) = (name.ready(), description.ready()) else {
            return shell.tell("Choose first which text to keep.");
        };
        let (new_name, before_name) = name.sends();
        let (new_description, before_description) = description.sends();
        let command = UpdateWorkspace {
            name: new_name,
            before_name,
            description: new_description,
            before_description,
            icon_seed: None,
        };
        run(shell, command, move |()| {
            name.saved(called);
            description.saved(described);
            shell.say("Saved");
        });
    };
    let read = move |part: fn(&Settings) -> bool| {
        Signal::derive(move || settings.with(part) == Some(true))
    };
    let save_domains = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let Some(typed) = domains.ready() else {
            return shell.tell("Choose first which text to keep.");
        };
        let list = |text: &str| -> Vec<String> {
            let words = text.split([',', ' ']).map(str::trim);
            words.filter(|d| !d.is_empty()).map(str::to_owned).collect()
        };
        let command = UpdateSettings {
            allowed_email_domains: Some(list(&typed)),
            before_email_domains: Some(list(&domains.seen())),
            ..UNCHANGED
        };
        settings.then(command, move |()| {
            domains.saved(typed);
            shell.say("Saved");
        });
    };
    view! {
        <form on:submit=save>
            <TextField label="Name" value=name.value />
            {name.meanwhile()}
            <TextArea label="Description" value=description.value />
            {description.meanwhile()}
            <button class="button primary" type="submit">
                "Save"
            </button>
        </form>
        {logo(shell)}
        {settings.state()}
        <Show when=move || settings.with(|_| ()).is_some()>
            <section aria-label="Joining">
                <h2>"Joining"</h2>
                <Toggle
                    label="People can create an account"
                    checked=read(|s| s.signup_enabled)
                    on_change=Callback::new(move |on| {
                        settings.run(UpdateSettings { signup_enabled: Some(on), ..UNCHANGED });
                    })
                />
                <Toggle
                    label="Only people with an invite can join"
                    checked=read(|s| s.invite_only)
                    on_change=Callback::new(move |on| {
                        settings.run(UpdateSettings { invite_only: Some(on), ..UNCHANGED });
                    })
                />
                <form class="inline" on:submit=save_domains>
                    {domains
                        .field(
                            "Email domains that may create an account",
                            "For example example.com, example.org. Empty allows every address.",
                        )}
                    <button class="button" type="submit">
                        "Save"
                    </button>
                </form>
            </section>
        </Show>
    }
}

#[component]
fn ChannelsPage(shell: Shell) -> impl IntoView {
    let name = RwSignal::new(String::new());
    let making = RwSignal::new(false);
    let add = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let command = CreateCategory {
            name: name.get_untracked(),
        };
        let empty = empties(name);
        run(shell, command, move |_| empty());
    };
    let editing = RwSignal::new(None::<Id>);
    let (open, deleting) = (RwSignal::new(false), RwSignal::new(false));
    let step = move |id: &Id, down: bool| {
        if workspace().step_category(id, down) {
            // Its row has moved, and the focus goes along.
            let way = if down { "down" } else { "up" };
            let button = format!("[data-category=\"{id}\"] [data-way={way}]");
            once_drawn(move || {
                let button = document().query_selector(&button).ok().flatten();
                if let Some(button) = button.and_then(|b| b.dyn_into::<HtmlElement>().ok()) {
                    let _ = button.focus();
                }
            });
        }
    };
    let row = move |category: Category| {
        let id = StoredValue::new(category.id.clone());
        let (up, down, change) = (
            format!("Move {} up", category.name),
            format!("Move {} down", category.name),
            format!("Change {}", category.name),
        );
        view! {
            <li class="row" data-category=category.id.to_string()>
                <span>{category.name}</span>
                <div class="actions">
                    <button
                        class="button"
                        type="button"
                        data-way="up"
                        aria-label=up
                        on:click=move |_| id.with_value(|id| step(id, false))
                    >
                        "Up"
                    </button>
                    <button
                        class="button"
                        type="button"
                        data-way="down"
                        aria-label=down
                        on:click=move |_| id.with_value(|id| step(id, true))
                    >
                        "Down"
                    </button>
                    <button
                        class="button"
                        type="button"
                        aria-label=change
                        on:click=move |_| {
                            editing.set(Some(id.get_value()));
                            open.set(true);
                        }
                    >
                        "Change"
                    </button>
                </div>
            </li>
        }
    };
    let categories = || {
        let groups = workspace().arranged().into_iter();
        groups
            .filter_map(|(category, _)| category)
            .collect::<Vec<_>>()
    };
    view! {
        <p>"Open a channel to change it. Its menu has the channel settings."</p>
        <button class="button" type="button" on:click=move |_| making.set(true)>
            "New channel"
        </button>
        <NewChannel open=making />
        <section aria-labelledby="categories-title">
            <h2 id="categories-title">"Categories"</h2>
            <ul role="list" class="rows">
                <For each=categories key=|own| (own.id.clone(), own.name.clone()) children=row />
            </ul>
            <form class="inline" on:submit=add>
                <TextField label="New category" value=name />
                <button class="button" type="submit">
                    "Add"
                </button>
            </form>
        </section>
        {move || {
            editing.get().map(|category| view! { <CategorySettings category open deleting /> })
        }}
    }
}
