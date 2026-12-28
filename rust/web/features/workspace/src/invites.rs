//! Ways in for people who aren't here yet.
use crate::{
    asked::{NO_CHANCE, Once, Paged, Pick, button, options, origin, random, row},
    workspace,
};
use aulora_api::access::{
    AllowAddress, AllowedAddress, Allowlist, CreateInvite, DeleteInvite, DisallowAddress, Expiry,
    Invite, InviteKind, InviteStatus, Invites, Permission, RevokeInvite,
};
use aulora_client_settings::{
    secret,
    terms::{bad_code, uses},
    words,
};
use aulora_web_identity::{moment, run};
use aulora_web_shell::Shell;
use aulora_web_ui::{Show, TextField, empties};
use leptos::{prelude::*, task::spawn_local};

const KINDS: &[(&str, &str)] = &[
    ("link", "Everyone with a link"),
    ("email", "One address, which gets a mail"),
    ("code", "Everyone with a code of my own"),
];
const EXPIRIES: &[(&str, &str)] = &[
    ("week", "After a week"),
    ("never", "Never"),
    ("day", "On a day"),
];

const SHOWN: &[(&str, &str)] = &[("active", "Active"), ("ended", "Ended"), ("all", "All")];

fn line(list: Paged<Invite>, invite: Invite) -> AnyView {
    let what = match invite.kind {
        InviteKind::Email => format!("For {}", invite.email.clone().unwrap_or_default()),
        InviteKind::Link => format!("Link ending in {}", invite.hint),
        InviteKind::Code => format!("Code ending in {}", invite.hint),
    };
    let most = match invite.max_uses {
        0 => String::new(),
        most => format!(" of {most}"),
    };
    let mut detail = vec![
        words::invite(invite.status).to_owned(),
        format!("used {}{most} times", invite.uses),
        format!("by {}", workspace().name(&invite.created_by)),
    ];
    detail.extend(invite.expires_at.map(|at| format!("until {}", moment(at))));
    detail.extend(invite.mail.as_ref().map(words::invite_mail));
    detail.extend(invite.note.map(|note| format!("“{note}”")));
    let active = invite.status == InviteStatus::Active;
    let (id, spoken) = (invite.id, what.clone());
    let end = workspace().can(Permission::DeleteInvites).then(|| {
        let words = if active { "Revoke" } else { "Delete" };
        button(words, spoken, move || {
            let invite = id.clone();
            if active {
                list.run(RevokeInvite { invite });
            } else {
                list.run(DeleteInvite { invite });
            }
        })
    });
    row(what, detail.join(" · "), end.into_any())
}

fn form(shell: Shell, list: Paged<Invite>) -> AnyView {
    let field = || RwSignal::new(String::new());
    let (email, own, most, day, note) = (field(), field(), field(), field(), field());
    let (kind, expires) = (Pick::new(options(KINDS)), Pick::new(options(EXPIRIES)));
    let once = Once::for_page();
    let problem = RwSignal::new(None::<&'static str>);
    let is = move |wanted: &'static str| kind.get() == wanted;
    let make = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        problem.set(None);
        let kind = match &*kind.now() {
            "email" => InviteKind::Email,
            "code" => InviteKind::Code,
            _ => InviteKind::Link,
        };
        let code = if kind == InviteKind::Code {
            let typed = own.get_untracked().trim().to_owned();
            if let Some(why) = bad_code(&typed) {
                return problem.set(Some(why));
            }
            typed
        } else {
            let Some(random) = random() else {
                return shell.tell(NO_CHANCE);
            };
            secret::invite_code(&random)
        };
        // An address can only be used once.
        let max_uses = match uses(&most.get_untracked()) {
            Ok(count) => count.filter(|_| kind != InviteKind::Email),
            Err(why) => return problem.set(Some(why)),
        };
        let expires = match &*expires.now() {
            "never" => Expiry::Never,
            "day" => match crate::day_end(&day.get_untracked()) {
                Some(at) => Expiry::At(at),
                None => return problem.set(Some("Choose the last day.")),
            },
            _ => Expiry::Week,
        };
        let filled = |text: String| Some(text.trim().to_owned()).filter(|text| !text.is_empty());
        let command = CreateInvite {
            kind,
            code: code.clone(),
            max_uses,
            expires,
            email: filled(email.get_untracked()).filter(|_| kind == InviteKind::Email),
            note: filled(note.get_untracked()),
        };
        let sent = [email, own, note].map(empties);
        run(shell, command, move |_| {
            for empty in sent {
                empty();
            }
            let link = ("The link", secret::invite_link(&origin(), &code));
            if kind == InviteKind::Code {
                once.show("Your code works", vec![("The code", code), link]);
            } else {
                once.show("Your invite", vec![link]);
            }
            list.load();
        });
    };
    view! {
        <form on:submit=make>
            <h2>"New invite"</h2>
            {kind.field("Who can join with it")}
            <Show when=move || is("email")>
                <TextField label="Their address" kind="email" value=email />
            </Show>
            <Show when=move || is("code")>
                <TextField
                    label="The code"
                    value=own
                    hint="6 to 32 letters and digits, such as summer-26. Whoever guesses it can join."
                />
            </Show>
            <Show when=move || !is("email")>
                <TextField
                    label="How many people can use it"
                    value=most
                    required=false
                    hint="0 is as many as want to. Empty is one person for a code, and no limit for a link."
                />
            </Show>
            {expires.field("Stops working")}
            <Show when=move || expires.get() == "day">
                <TextField label="Its last day" kind="date" value=day />
            </Show>
            <TextField
                label="Note"
                value=note
                required=false
                hint="Only people who manage invites see it."
            />
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
            <button class="button primary" type="submit">
                "Make an invite"
            </button>
        </form>
        {once.dialog()}
    }
    .into_any()
}

pub(crate) fn page(shell: Shell) -> AnyView {
    let list = Paged::new(shell, |before| Invites { before }).follow("workspace", "invite");
    let shown = Pick::new(options(SHOWN));
    let wanted = Signal::derive(move || -> fn(&Invite) -> bool {
        match &*shown.get() {
            "all" => |_| true,
            "ended" => |invite| invite.status != InviteStatus::Active,
            _ => |invite| invite.status == InviteStatus::Active,
        }
    });
    view! {
        <Show when=move || workspace().can(Permission::CreateInvites)>{form(shell, list)}</Show>
        <section aria-labelledby="invites-title">
            <h2 id="invites-title">"Invites"</h2>
            {shown.field("Which ones")}
            {list.draw_only("There are none like that here.", wanted, line)}
        </section>
        <Addresses shell />
    }
    .into_any()
}

/// Addresses that can join without an invite.
#[component]
fn Addresses(shell: Shell) -> impl IntoView {
    let list = RwSignal::new(Vec::<AllowedAddress>::new());
    let (pattern, note) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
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
            note: Some(note.get_untracked()).filter(|note| !note.trim().is_empty()),
        };
        let sent = [pattern, note].map(empties);
        run(shell, command, move |_| {
            for empty in sent {
                empty();
            }
            load();
        });
    };
    let row = move |entry: AllowedAddress| {
        let label = format!("Remove {}", entry.pattern);
        let id = entry.id;
        view! {
            <li class="row">
                <div>
                    <p>{entry.pattern}</p>
                    <p class="hint">{entry.note}</p>
                </div>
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
                <TextField
                    label="Why it is here"
                    value=note
                    required=false
                    hint="Only people who manage invites see it."
                />
                <button class="button" type="submit">
                    "Add"
                </button>
            </form>
        </section>
    }
}
