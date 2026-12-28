//! Who is in the workspace, and what can be done about each.
use crate::{
    for_members,
    picker::{Finder, talk_to},
    workspace,
};
use aulora_api::{
    Id,
    access::{
        AssignRole, BanUser, Demote, EVERYONE, Kick, MemberView, Permission, Promote, SetNickname,
        TimeOut, UnassignRole,
    },
    people::{GetNote, GetProfile, Status, WriteNote},
};
use aulora_web_identity::{StatusForm, moment, run};
use aulora_web_shell::{Feature, Place, Route, Shell, View};
use aulora_web_ui::{Choice, Confirm, Dialog, For, Show, TextArea, TextField, Toggle};
use leptos::{prelude::*, task::spawn_local};

const HOUR: i64 = 60 * 60 * 1000;

pub struct People;

impl Feature for People {
    fn name(&self) -> &'static str {
        "people"
    }
    fn label(&self) -> Option<&'static str> {
        Some("People")
    }
    fn home(&self) -> Route {
        Route::People
    }
}

impl View for People {
    fn view(&self, shell: Shell, place: Place) -> AnyView {
        match place.route.get_untracked() {
            Route::Person(id) => for_members(shell, move || person(shell, id.clone())),
            _ => for_members(shell, directory),
        }
    }
}

fn directory() -> AnyView {
    let finder = Finder::new();
    let member = |id: &Id| {
        workspace()
            .members()
            .with(|members| members.get(id).cloned().flatten())
    };
    let row = move |id: Id| {
        let (named, shown, seen) = (id.clone(), id.clone(), id.clone());
        view! {
            <li class="row">
                <span>
                    <a href=Route::Person(id).to_string()>{move || workspace().name(&named)}</a> " "
                    <Presence user=seen />
                </span>
                <span class="hint">{move || member(&shown).map(|member| standing(&member))}</span>
            </li>
        }
    };
    // Someone who has left, or was removed just now, isn't listed any more.
    let present = move || {
        let mut present = finder.people.get();
        workspace().members().with(|members| {
            present.retain(|id| members.get(id).is_none_or(Option::is_some));
        });
        present
    };
    view! {
        <div class="page">
            <h1>"People"</h1>
            <TextField label="Find by name" value=finder.search required=false />
            <p class="problem" role="alert">
                {move || finder.problem.get()}
            </p>
            <ul role="list" class="rows" aria-label="People">
                <For each=present key=Clone::clone children=row />
            </ul>
            <Show when=move || finder.next.with(Option::is_some)>
                <button class="button" type="button" on:click=move |_| finder.more()>
                    "Show more"
                </button>
            </Show>
        </div>
    }
    .into_any()
}

/// Whether someone is there, in words and with what they say about it.
#[component]
pub fn Presence(user: Id) -> impl IntoView {
    let shown = move || {
        let presence = workspace().presence(&user)?;
        let status = match presence.status {
            Status::Online => "Online",
            Status::Idle => "Away",
            Status::Dnd => "Do not disturb",
            Status::Offline => "Offline",
        };
        let now = js_sys::Date::now() as i64;
        let text = presence
            .text
            .filter(|t| t.until.is_none_or(|until| until > now));
        Some(match text {
            Some(text) => format!("{status} · {}", text.text),
            None => status.to_owned(),
        })
    };
    view! { <span class="hint">{shown}</span> }
}

/// What others see of this account now. It opens what sets that.
#[component]
pub fn OwnStatus() -> impl IntoView {
    let shell = workspace().shell();
    let open = RwSignal::new(false);
    let me = shell.user();
    view! {
        {move || {
            me.get()
                .map(|user| {
                    let named = user.clone();
                    view! {
                        <button
                            class="own-status"
                            type="button"
                            aria-haspopup="dialog"
                            data-tip="Your status"
                            on:click=move |_| open.set(true)
                        >
                            <span>{move || workspace().name(&named)}</span>
                            " "
                            <Presence user />
                        </button>
                    }
                })
        }}
        <Dialog open title="Your status">
            <StatusForm shell />
        </Dialog>
    }
}

/// What someone is here, in a few words. Tracks the roles.
fn standing(member: &MemberView) -> String {
    let mut parts = vec![];
    if member.owner {
        parts.push("Owner".to_owned());
    }
    if member.bot {
        parts.push("Bot".to_owned());
    }
    workspace().roles().with(|roles| {
        let held = roles.iter().filter(|r| member.roles.contains(&r.id));
        parts.extend(held.map(|r| r.name.clone()));
    });
    let now = js_sys::Date::now() as i64;
    if member.timeout_until.is_some_and(|until| until > now) {
        parts.push("In a timeout".to_owned());
    }
    parts.join(", ")
}

fn person(shell: Shell, id: Id) -> AnyView {
    let own = StoredValue::new(id);
    let user = move || own.get_value();
    let member = Memo::new(move |_| {
        // Asks for them if they aren't known yet.
        own.with_value(|id| {
            workspace().name(id);
            workspace()
                .members()
                .with(|members| members.get(id).cloned())
        })
    });
    let name = move || own.with_value(|id| workspace().name(id));
    let (bio, note) = (RwSignal::new(None::<String>), RwSignal::new(String::new()));
    let last_online = RwSignal::new(None::<i64>);
    let offline = Memo::new(move |_| {
        let presence = own.with_value(|id| workspace().presence(id));
        presence.is_some_and(|presence| presence.status == Status::Offline)
    });
    // Again when they leave, because the time is known only then.
    Effect::new(move |_| {
        if !offline.get() {
            return;
        }
        let user = user();
        spawn_local(async move {
            if let Ok(profile) = shell.http().ask(&GetProfile { user }).await {
                last_online.try_set(profile.last_online_at);
            }
        });
    });
    let last_seen = move || {
        let at = last_online.get().filter(|_| offline.get())?;
        Some(view! { <p class="hint">{format!("Last online {}", moment(at))}</p> })
    };
    let about = user();
    spawn_local(async move {
        let http = shell.http();
        let user = about.clone();
        if let Ok(profile) = http.ask(&GetProfile { user }).await {
            bio.try_set(profile.bio);
        }
        if let Ok(Some(found)) = http.ask(&GetNote { about }).await {
            note.try_set(found.body.unwrap_or_default());
        }
    });
    let save_note = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let command = WriteNote {
            about: user(),
            body: note.get_untracked(),
        };
        run(shell, command, move |()| shell.say("Saved"));
    };
    let own_page = move || shell.user().get() == Some(user());
    let can = move |permission| workspace().can(permission);
    let nickname = RwSignal::new(String::new());
    Effect::new(move |_| {
        let known = member.with(|m| m.as_ref()?.as_ref()?.nickname.clone());
        nickname.set(known.unwrap_or_default());
    });
    let rename = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let text = nickname.get_untracked().trim().to_owned();
        let command = SetNickname {
            user: user(),
            nickname: (!text.is_empty()).then_some(text),
        };
        run(shell, command, move |()| shell.say("Saved"));
    };
    let renames = move || {
        if own_page() {
            can(Permission::ChangeOwnNickname)
        } else {
            can(Permission::ManageNicknames)
        }
    };
    let roles = move || {
        let held = member.with(|m| m.as_ref()?.as_ref().map(|m| m.roles.clone()))?;
        let editable = can(Permission::ManageRoles);
        let all = workspace().roles().get();
        Some(
            all.into_iter()
                .filter(|role| role.id.as_str() != EVERYONE)
                .filter(|role| editable || held.contains(&role.id))
                .map(|role| {
                    let checked = held.contains(&role.id);
                    let change = Callback::new(move |on: bool| {
                        let (user, role) = (user(), role.id.clone());
                        if on {
                            run(shell, AssignRole { user, role }, |()| {});
                        } else {
                            run(shell, UnassignRole { user, role }, |()| {});
                        }
                    });
                    view! {
                        <Toggle
                            label=role.name
                            checked=Signal::derive(move || checked)
                            on_change=change
                            disabled=Signal::derive(move || !editable)
                        />
                    }
                })
                .collect_view(),
        )
    };
    let owner = Memo::new(move |_| {
        member.with(|m| {
            m.as_ref()
                .is_some_and(|m| m.as_ref().is_some_and(|m| m.owner))
        })
    });
    let silent = Memo::new(move |_| {
        member.with(|m| {
            let until = m.as_ref()?.as_ref()?.timeout_until?;
            (until > js_sys::Date::now() as i64).then_some(until)
        })
    });
    let (removing, banning, promoting) = (
        RwSignal::new(false),
        RwSignal::new(false),
        RwSignal::new(false),
    );
    let pause = RwSignal::new("1".to_owned());
    let pauses = Signal::derive(|| {
        [("1", "1 hour"), ("24", "1 day"), ("168", "1 week")]
            .map(|(id, text)| (id.to_owned(), text.to_owned()))
            .to_vec()
    });
    let away = move || shell.go(&Route::People);
    let others = move || !own_page() && !owner.get();
    view! {
        <div class="page">
            <p>
                <a href=Route::People.to_string()>"All people"</a>
            </p>
            <h1>{name}</h1>
            <p>
                <Presence user=user() />
            </p>
            {last_seen}
            <Show when=move || member.with(|m| matches!(m, Some(None)))>
                <p>"This person isn't in the workspace any more."</p>
            </Show>
            <Show when=move || member.with(|m| matches!(m, Some(Some(_))))>
                <p>
                    {move || member.with(|m| m.as_ref().and_then(|m| m.as_ref().map(standing)))}
                </p>
                <p class="hint">
                    {move || {
                        member
                            .with(|m| {
                                let joined = m.as_ref()?.as_ref()?.joined_at;
                                Some(format!("Here since {}", moment(joined)))
                            })
                    }}
                </p>
                <p class="bio" dir="auto">
                    {move || bio.get()}
                </p>
                <Show when=move || !own_page()>
                    <button
                        class="button primary"
                        type="button"
                        on:click=move |_| {
                            spawn_local(async move {
                                talk_to(vec![user()]).await;
                            });
                        }
                    >
                        "Message"
                    </button>
                </Show>
                <Show when=renames>
                    <form class="inline" on:submit=rename>
                        <TextField
                            label="Nickname in this workspace"
                            value=nickname
                            required=false
                        />
                        <button class="button" type="submit">
                            "Save"
                        </button>
                    </form>
                </Show>
                <fieldset class="rights">
                    <legend>"Roles"</legend>
                    {roles}
                </fieldset>
                <Show when=move || others() && can(Permission::Timeout)>
                    <section aria-label="Timeout">
                        <h2>"Timeout"</h2>
                        <Show
                            when=move || silent.get().is_some()
                            fallback=move || {
                                view! {
                                    <Choice
                                        label="For"
                                        options=pauses
                                        value=pause
                                        on_change=Callback::new(move |now| pause.set(now))
                                    />
                                    <button
                                        class="button"
                                        type="button"
                                        on:click=move |_| {
                                            let hours: i64 = pause.get_untracked().parse().unwrap_or(1);
                                            let command = TimeOut {
                                                user: user(),
                                                duration_ms: Some(hours * HOUR),
                                            };
                                            run(shell, command, |()| {});
                                        }
                                    >
                                        "Start a timeout"
                                    </button>
                                }
                            }
                        >
                            <p>{move || silent.get().map(|until| format!("Until {}", moment(until)))}</p>
                            <button
                                class="button"
                                type="button"
                                on:click=move |_| {
                                    let command = TimeOut { user: user(), duration_ms: None };
                                    run(shell, command, |()| {});
                                }
                            >
                                "End the timeout"
                            </button>
                        </Show>
                    </section>
                </Show>
                <Show when=move || !own_page()>
                    <form on:submit=save_note>
                        <TextArea label="Your private note" value=note />
                        <button class="button" type="submit">
                            "Save the note"
                        </button>
                    </form>
                </Show>
                <div class="actions">
                    <Show when=move || workspace().is_owner() && !own_page()>
                        <button class="button" type="button" on:click=move |_| promoting.set(true)>
                            {move || if owner.get() { "Remove as owner" } else { "Make an owner" }}
                        </button>
                    </Show>
                    <Show when=move || others() && can(Permission::Kick)>
                        <button
                            class="button danger"
                            type="button"
                            on:click=move |_| removing.set(true)
                        >
                            "Remove from the workspace"
                        </button>
                    </Show>
                    <Show when=move || others() && can(Permission::Ban)>
                        <button
                            class="button danger"
                            type="button"
                            on:click=move |_| banning.set(true)
                        >
                            "Ban"
                        </button>
                    </Show>
                </div>
            </Show>
            <Confirm
                open=promoting
                title=Signal::derive(move || {
                    if owner.get() { "Remove as owner?" } else { "Make them an owner?" }.to_owned()
                })
                text="An owner can do everything, also remove other owners."
                action="Continue"
                on_yes=Callback::new(move |()| {
                    if owner.get_untracked() {
                        run(shell, Demote { user: user() }, |()| {});
                    } else {
                        run(shell, Promote { user: user() }, |()| {});
                    }
                })
            />
            <Confirm
                open=removing
                title="Remove this person?"
                text="They lose access at once, and can come back with an invite."
                action="Remove"
                on_yes=Callback::new(move |()| {
                    run(shell, Kick { user: user() }, move |()| away());
                })
            />
            <Confirm
                open=banning
                title="Ban this person?"
                text="They lose access at once, and no invite lets them back in."
                action="Ban"
                on_yes=Callback::new(move |()| {
                    let command = BanUser { user: user(), reason: None, duration_ms: None };
                    run(shell, command, move |()| away());
                })
            />
        </div>
    }
    .into_any()
}
