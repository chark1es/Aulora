//! What people with rights over the workspace change here.
use crate::{
    asked::{NO_CHANCE, origin, random},
    channels::{NewChannel, Overrides},
    copy,
    features::FeaturesPage,
    for_members,
    roles::Roles,
    workspace,
};
use aulora_api::{
    Id,
    access::{
        AllowAddress, AllowedAddress, Allowlist, ArrangeCategories, Audit, AuditEntry, Ban, Bans,
        Category, CreateCategory, CreateInvite, Cursor, DeleteCategory, DeleteInvite,
        DisallowAddress, Expiry, GetSettings, Invite, InviteKind, InviteStatus, Invites,
        Permission, RenameCategory, RevokeInvite, Scope, Settings, Unban, UpdateSettings,
        UpdateWorkspace,
    },
};
use aulora_client_settings::{features::UNCHANGED, secret};
use aulora_web_identity::{MailPage, SignInPage, act, moment, run};
use aulora_web_shell::{Feature, Part, Place, Route, Shell, View, later};
use aulora_web_ui::{Choice, Confirm, Dialog, Show, TextArea, TextField, Toggle};
use leptos::{prelude::*, task::spawn_local};

/// The administration, whose pages are in several parts of the client. The first
/// screen has the list of them, so opening one loads only the part that draws it.
pub struct Admin {
    /// Draws [`pages`].
    pub pages: Part,
    pub server: Part,
    pub bots: Part,
    pub bot: Part,
}

/// Which part draws a page.
#[derive(Clone, Copy, PartialEq)]
enum Drawn {
    Here,
    Server,
    Bots,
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
        Drawn::Here,
    ),
    page("bans", "Bans", &[Permission::Ban], Drawn::Here),
    page(
        "audit",
        "Audit log",
        &[Permission::ViewAuditLog],
        Drawn::Here,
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
        "invites" => view! { <InvitesPage shell /> }.into_any(),
        "bans" => view! { <BansPage shell /> }.into_any(),
        "mail" => view! { <MailPage shell /> }.into_any(),
        "sign-in" => view! { <SignInPage shell /> }.into_any(),
        _ => view! { <AuditPage shell /> }.into_any(),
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
    let (name, description) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let filled = StoredValue::new(false);
    Effect::new(move |_| {
        // Once, so that someone else's change doesn't take away what is typed.
        if let Some(about) = workspace().about().get().filter(|_| !filled.get_value()) {
            filled.set_value(true);
            name.set(about.name);
            description.set(about.description);
        }
    });
    let settings = RwSignal::new(None::<Settings>);
    let domains = RwSignal::new(String::new());
    spawn_local(async move {
        match shell.http().ask(&GetSettings {}).await {
            Ok(found) => {
                domains.try_set(found.allowed_email_domains.join(", "));
                settings.try_set(Some(found));
            }
            Err(failure) => shell.tell(failure.message),
        }
    });
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let command = UpdateWorkspace {
            name: Some(name.get_untracked()),
            description: Some(description.get_untracked()),
            icon_seed: None,
        };
        run(shell, command, move |()| shell.say("Saved"));
    };
    let change = move |command: UpdateSettings, apply: fn(&mut Settings, bool), on: bool| {
        run(shell, command, move |()| {
            settings.try_update(|settings| {
                if let Some(settings) = settings {
                    apply(settings, on);
                }
            });
        });
    };
    let read = move |part: fn(&Settings) -> bool| {
        Signal::derive(move || settings.with(|s| s.as_ref().is_some_and(part)))
    };
    let save_domains = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let list = domains.get_untracked();
        let list = list
            .split([',', ' '])
            .map(str::trim)
            .filter(|d| !d.is_empty());
        let command = UpdateSettings {
            allowed_email_domains: Some(list.map(str::to_owned).collect()),
            ..UNCHANGED
        };
        run(shell, command, move |()| shell.say("Saved"));
    };
    view! {
        <form on:submit=save>
            <TextField label="Name" value=name />
            <TextArea label="Description" value=description />
            <button class="button primary" type="submit">
                "Save"
            </button>
        </form>
        <Show when=move || settings.with(Option::is_some)>
            <section aria-label="Joining">
                <h2>"Joining"</h2>
                <Toggle
                    label="People can create an account"
                    checked=read(|s| s.signup_enabled)
                    on_change=Callback::new(move |on| {
                        let command = UpdateSettings { signup_enabled: Some(on), ..UNCHANGED };
                        change(command, |s, on| s.signup_enabled = on, on);
                    })
                />
                <Toggle
                    label="Only people with an invite can join"
                    checked=read(|s| s.invite_only)
                    on_change=Callback::new(move |on| {
                        let command = UpdateSettings { invite_only: Some(on), ..UNCHANGED };
                        change(command, |s, on| s.invite_only = on, on);
                    })
                />
                <form class="inline" on:submit=save_domains>
                    <TextField
                        label="Email domains that may create an account"
                        hint="For example example.com, example.org. Empty allows every address."
                        value=domains
                        required=false
                    />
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
        run(shell, command, move |_| {
            let _ = name.try_set(String::new());
        });
    };
    let editing = RwSignal::new(None::<Category>);
    let open = RwSignal::new(false);
    let title = RwSignal::new(String::new());
    let deleting = RwSignal::new(false);
    let own = move || editing.with_untracked(|c| c.as_ref().map(|c| c.id.clone()));
    let raise = move |id: &Id| {
        let categories = workspace().categories().get_untracked();
        let mut order: Vec<Id> = categories.into_iter().map(|c| c.id).collect();
        if let Some(at) = order.iter().position(|c| c == id)
            && at > 0
        {
            order.swap(at, at - 1);
            run(shell, ArrangeCategories { categories: order }, |()| {});
        }
    };
    let rename = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if let Some(category) = own() {
            let name = title.get_untracked();
            run(shell, RenameCategory { category, name }, move |()| {
                open.try_set(false);
            });
        }
    };
    let row = move |category: Category| {
        let (up, change) = (
            format!("Move {} up", category.name),
            format!("Change {}", category.name),
        );
        let (raised, edited) = (category.id.clone(), category.clone());
        view! {
            <li class="row">
                <span>{category.name}</span>
                <div class="actions">
                    <button class="button" type="button" aria-label=up on:click=move |_| raise(&raised)>
                        "Up"
                    </button>
                    <button
                        class="button"
                        type="button"
                        aria-label=change
                        on:click=move |_| {
                            title.set(edited.name.clone());
                            editing.set(Some(edited.clone()));
                            open.set(true);
                        }
                    >
                        "Change"
                    </button>
                </div>
            </li>
        }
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
                {move || workspace().categories().get().into_iter().map(row).collect_view()}
            </ul>
            <form class="inline" on:submit=add>
                <TextField label="New category" value=name />
                <button class="button" type="submit">
                    "Add"
                </button>
            </form>
        </section>
        <Dialog open title="Category">
            <form class="inline" on:submit=rename>
                <TextField label="Name" value=title />
                <button class="button primary" type="submit">
                    "Save"
                </button>
            </form>
            {move || own().map(|id| view! { <Overrides scope=Scope::Category(id) /> })}
            <button class="button danger" type="button" on:click=move |_| deleting.set(true)>
                "Delete this category"
            </button>
        </Dialog>
        <Confirm
            open=deleting
            title="Delete this category?"
            text="Its channels stay, without a category."
            action="Delete"
            on_yes=Callback::new(move |()| {
                if let Some(category) = own() {
                    run(shell, DeleteCategory { category }, move |()| { let _ = open.try_set(false); });
                }
            })
        />
    }
}

#[component]
fn InvitesPage(shell: Shell) -> impl IntoView {
    let invites = RwSignal::new(Vec::<Invite>::new());
    let next = RwSignal::new(None::<Cursor>);
    let load = move |before: Option<Cursor>| {
        let more = before.is_some();
        spawn_local(async move {
            match shell.http().ask(&Invites { before }).await {
                Ok(page) => {
                    invites.try_update(|invites| {
                        if !more {
                            invites.clear();
                        }
                        invites.extend(page.items);
                    });
                    next.try_set(page.next);
                }
                Err(failure) => shell.tell(failure.message),
            }
        });
    };
    load(None);
    let email = RwSignal::new(String::new());
    let expires = RwSignal::new("week".to_owned());
    let expiries = Signal::derive(|| {
        [("week", "After a week"), ("never", "Never")]
            .map(|(id, text)| (id.to_owned(), text.to_owned()))
            .to_vec()
    });
    // The server never has the code, so this is the only time it can be seen.
    let made = RwSignal::new(None::<String>);
    let make = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let Some(random) = random() else {
            return shell.tell(NO_CHANCE);
        };
        let code = secret::invite_code(&random);
        let address = email.get_untracked().trim().to_owned();
        let mailed = !address.is_empty();
        let command = CreateInvite {
            kind: if mailed {
                InviteKind::Email
            } else {
                InviteKind::Link
            },
            code: code.clone(),
            max_uses: None,
            expires: if expires.get_untracked() == "never" {
                Expiry::Never
            } else {
                Expiry::Week
            },
            email: mailed.then_some(address),
            note: None,
        };
        spawn_local(async move {
            if act(shell, &command).await.is_some() {
                made.try_set(Some(secret::invite_link(&origin(), &code)));
                email.try_set(String::new());
                load(None);
            }
        });
    };
    let row = move |invite: Invite| {
        let what = match invite.kind {
            InviteKind::Email => format!("For {}", invite.email.clone().unwrap_or_default()),
            InviteKind::Link => format!("Link ending in {}", invite.hint),
            InviteKind::Code => format!("Code ending in {}", invite.hint),
        };
        let active = invite.status == InviteStatus::Active;
        let state = match invite.status {
            InviteStatus::Active => "works",
            InviteStatus::Revoked => "revoked",
            InviteStatus::Expired => "expired",
            InviteStatus::Exhausted => "used up",
        };
        let label = if active { "Revoke" } else { "Delete" };
        let spoken = format!("{label}: {what}");
        let id = invite.id;
        view! {
            <li class="row">
                <div>
                    <p>{what}</p>
                    <p class="hint">
                        {state} {format!(" · used {} times", invite.uses)}
                        {invite.expires_at.map(|at| format!(" · until {}", moment(at)))}
                    </p>
                </div>
                <Show when=move || workspace().can(Permission::DeleteInvites)>
                    <button
                        class="button"
                        type="button"
                        aria-label=spoken.clone()
                        on:click={
                            let id = id.clone();
                            move |_| {
                                let invite = id.clone();
                                if active {
                                    run(shell, RevokeInvite { invite }, move |()| load(None));
                                } else {
                                    run(shell, DeleteInvite { invite }, move |()| load(None));
                                }
                            }
                        }
                    >
                        {label}
                    </button>
                </Show>
            </li>
        }
    };
    view! {
        <Show when=move || workspace().can(Permission::CreateInvites)>
            <form on:submit=make>
                <TextField
                    label="Only for this address (optional)"
                    hint="It gets a mail with the invite. Without one, everyone with the link can join."
                    kind="email"
                    value=email
                    required=false
                />
                <Choice
                    label="Stops working"
                    options=expiries
                    value=expires
                    on_change=Callback::new(move |now| expires.set(now))
                />
                <button class="button primary" type="submit">
                    "Make an invite"
                </button>
            </form>
            <div role="status">
                {move || {
                    made.get()
                        .map(|link| {
                            let copied = link.clone();
                            view! {
                                <p>"Copy this link now. It's shown only once."</p>
                                <p>
                                    <code>{link}</code>
                                </p>
                                <button
                                    class="button"
                                    type="button"
                                    on:click=move |_| copy(shell, copied.clone())
                                >
                                    "Copy link"
                                </button>
                            }
                        })
                }}
            </div>
        </Show>
        <section aria-labelledby="invites-title">
            <h2 id="invites-title">"Invites"</h2>
            <ul role="list" class="rows">
                {move || invites.get().into_iter().map(row).collect_view()}
            </ul>
            <Show when=move || next.with(Option::is_some)>
                <button class="button" type="button" on:click=move |_| load(next.get_untracked())>
                    "Show more"
                </button>
            </Show>
        </section>
        <Addresses shell />
    }
}

/// Addresses that can join without an invite.
#[component]
fn Addresses(shell: Shell) -> impl IntoView {
    let list = RwSignal::new(Vec::<AllowedAddress>::new());
    let pattern = RwSignal::new(String::new());
    let load = move || {
        spawn_local(async move {
            if let Ok(found) = shell.http().ask(&Allowlist {}).await {
                list.try_set(found);
            }
        });
    };
    load();
    let add = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let command = AllowAddress {
            pattern: pattern.get_untracked(),
            note: None,
        };
        run(shell, command, move |_| {
            pattern.try_set(String::new());
            load();
        });
    };
    let row = move |entry: AllowedAddress| {
        let label = format!("Remove {}", entry.pattern);
        let id = entry.id;
        view! {
            <li class="row">
                <span>{entry.pattern}</span>
                <button
                    class="button"
                    type="button"
                    aria-label=label
                    on:click=move |_| {
                        run(shell, DisallowAddress { entry: id.clone() }, move |()| load());
                    }
                >
                    "Remove"
                </button>
            </li>
        }
    };
    view! {
        <section aria-labelledby="allowlist-title">
            <h2 id="allowlist-title">"Can join without an invite"</h2>
            <ul role="list" class="rows">
                {move || list.get().into_iter().map(row).collect_view()}
            </ul>
            <form class="inline" on:submit=add>
                <TextField
                    label="Address or domain"
                    hint="sam@example.com, or @example.com for everyone there."
                    value=pattern
                />
                <button class="button" type="submit">
                    "Add"
                </button>
            </form>
        </section>
    }
}

#[component]
fn BansPage(shell: Shell) -> impl IntoView {
    let bans = RwSignal::new(Vec::<Ban>::new());
    let next = RwSignal::new(None::<Cursor>);
    let load = move |before: Option<Cursor>| {
        let more = before.is_some();
        spawn_local(async move {
            match shell.http().ask(&Bans { before }).await {
                Ok(page) => {
                    bans.try_update(|bans| {
                        if !more {
                            bans.clear();
                        }
                        bans.extend(page.items);
                    });
                    next.try_set(page.next);
                }
                Err(failure) => shell.tell(failure.message),
            }
        });
    };
    load(None);
    let row = move |ban: Ban| {
        let (named, user) = (ban.user.clone(), ban.user);
        view! {
            <li class="row">
                <div>
                    <p>{move || workspace().name(&named)}</p>
                    <p class="hint">
                        "Since " {moment(ban.at)}
                        {ban.expires_at.map(|at| format!(" until {}", moment(at)))} " "
                        {ban.reason}
                    </p>
                </div>
                <button
                    class="button"
                    type="button"
                    on:click=move |_| {
                        run(shell, Unban { user: user.clone() }, move |()| load(None));
                    }
                >
                    "Lift the ban"
                </button>
            </li>
        }
    };
    view! {
        <Show when=move || bans.with(Vec::is_empty)>
            <p>"Nobody is banned."</p>
        </Show>
        <ul role="list" class="rows">
            {move || bans.get().into_iter().map(row).collect_view()}
        </ul>
        <Show when=move || next.with(Option::is_some)>
            <button class="button" type="button" on:click=move |_| load(next.get_untracked())>
                "Show more"
            </button>
        </Show>
    }
}

#[component]
fn AuditPage(shell: Shell) -> impl IntoView {
    let entries = RwSignal::new(Vec::<AuditEntry>::new());
    let next = RwSignal::new(None::<Cursor>);
    let load = move |before: Option<Cursor>| {
        spawn_local(async move {
            let question = Audit {
                actor: None,
                action: None,
                from: None,
                until: None,
                before,
            };
            match shell.http().ask(&question).await {
                Ok(page) => {
                    entries.try_update(|entries| entries.extend(page.items));
                    next.try_set(page.next);
                }
                Err(failure) => shell.tell(failure.message),
            }
        });
    };
    load(None);
    let row = |entry: AuditEntry| {
        let actor = entry.actor;
        view! {
            <li>
                <p>
                    <strong>
                        {move || {
                            actor
                                .as_ref()
                                .map_or_else(|| "The server".to_owned(), |id| workspace().name(id))
                        }}
                    </strong> " " <code>{entry.action}</code> " " {entry.target}
                </p>
                <p class="hint">{moment(entry.at)}</p>
            </li>
        }
    };
    view! {
        <ul role="list" class="rows">
            {move || entries.get().into_iter().map(row).collect_view()}
        </ul>
        <Show when=move || next.with(Option::is_some)>
            <button class="button" type="button" on:click=move |_| load(next.get_untracked())>
                "Show more"
            </button>
        </Show>
    }
}
