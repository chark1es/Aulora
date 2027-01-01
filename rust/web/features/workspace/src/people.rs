//! Who is in the workspace, and what can be done about each.
use crate::{
    asked::{Pick, Text},
    bans::BanDialog,
    dialogs::{LateDialog, late},
    face::face,
    for_members,
    picker::{Finder, talk_to},
    why::Why,
    workspace,
};
use aulora_api::{
    Id,
    access::{
        AssignRole, Demote, EVERYONE, Kick, MemberView, Permission, Promote, SetNickname, TimeOut,
        UnassignRole,
    },
    identity::RecoverFactor,
    people::{GetNote, GetProfile, Note, Status, WriteNote},
};
use aulora_client_settings::{terms::TIMEOUTS, words};
use aulora_web_identity::{act, moment, run};
use aulora_web_shell::{Feature, Place, Route, Shell, View, failed};
use aulora_web_ui::{Confirm, For, Latest, Saves, Show, TextArea, TextField, Toggle, follow};
use leptos::{prelude::*, task::spawn_local};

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
            Route::Person(id) => for_members(shell, move || person(shell, place, id.clone())),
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
                    {face(&id, 32)}
                    <a href=Route::Person(id).to_string()>{move || workspace().name(&named)}</a> " "
                    <Presence user=seen />
                </span>
                <span class="hint">{move || member(&shown).map(|member| standing(&member))}</span>
            </li>
        }
    };
    // Someone who has left, or was removed just now, isn't listed any more.
    let present = move || {
        let mut present = finder.found();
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
    let open = RwSignal::new(false);
    let me = workspace().shell().user();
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
        {late(LateDialog::Status { open })}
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

fn person(shell: Shell, place: Place, id: Id) -> AnyView {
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
    let (bio, note) = (RwSignal::new(None::<String>), Text::new(""));
    // One that waits is only in here, also if the field has the old text again by then.
    let saves = Saves::<String>::default();
    shell.protect(Signal::derive(move || note.is_changed() || saves.is_busy()));
    // Which version of the note this is, and the words of another device that came between.
    let (seen, theirs) = (RwSignal::new(None::<i64>), RwSignal::new(None::<String>));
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
    // Why nobody can say what it is now. Without these words it would look as if there were none.
    let (bio_lost, note_lost) = (RwSignal::new(None::<String>), RwSignal::new(None::<String>));
    let (bios, notes) = (Latest::default(), Latest::default());
    let load_bio = move || {
        let Some(user) = own.try_get_value() else {
            return;
        };
        let asked = bios.begin();
        spawn_local(async move {
            let found = shell.http().ask(&GetProfile { user }).await;
            if !bios.is_last(asked) {
                return;
            }
            match found {
                Ok(profile) => {
                    bio_lost.set(None);
                    bio.set(profile.bio);
                }
                Err(failure) => bio_lost.set(Some(format!(
                    "What is said here about this person couldn't be loaded. {}",
                    failure.message
                ))),
            }
        });
    };
    // Nothing says that it is another one, so this asks again when somebody comes back.
    follow(
        move || place.visible.get(),
        move || {
            if place.visible.get_untracked() {
                load_bio();
            }
        },
    );
    // Whether anybody knows yet if there is a note, and whether there is one that can't be opened.
    let (known, damaged) = (RwSignal::new(false), RwSignal::new(false));
    // What the server has now. If that is another one than they saw, it stands beside `mine`.
    let hear = move |found: Option<Note>, mine: &str| {
        note_lost.try_set(None);
        known.try_set(true);
        let version = found.as_ref().map(|found| found.updated_at);
        let is_damaged = found.as_ref().is_some_and(|found| found.body.is_none());
        damaged.try_set(is_damaged);
        if seen.try_get_untracked() == Some(version) {
            return;
        }
        seen.try_set(version);
        let text = found.and_then(|found| found.body).unwrap_or_default();
        theirs.try_set((text != mine && !is_damaged).then_some(text));
    };
    // Grows when there can be another one on the server.
    let changes = RwSignal::new(0_u32);
    let load_note = move || {
        let Some(about) = own.try_get_value() else {
            return;
        };
        let (asked, read) = (note.ask(), notes.begin());
        spawn_local(async move {
            let found = shell.http().ask(&GetNote { about }).await;
            if !notes.is_last(read) {
                return;
            }
            // That one's answer says what there is. This asks again after it.
            if untrack(|| saves.is_busy()) {
                changes.update(|changes| *changes += 1);
                return;
            }
            match found {
                Ok(found) => {
                    let body = found.as_ref().and_then(|found| found.body.clone());
                    // False if they have saved another one since.
                    if note.answer(asked, body.unwrap_or_default()) {
                        hear(found, &note.value.get_untracked());
                    }
                }
                Err(failure) => note_lost.set(Some(format!(
                    "Your private note couldn't be loaded. {}",
                    failure.message
                ))),
            }
        });
    };
    // At the start, and after each change that isn't from here.
    Effect::new(move |before: Option<Option<u32>>| {
        let before = before.flatten();
        let (now, is_busy) = (changes.get(), saves.is_busy());
        if is_busy || before == Some(now) {
            return before;
        }
        untrack(load_note);
        Some(now)
    });
    shell.heeds("note", move |data| {
        let is_it = |own: &Id| data.is_null() || data["id"].as_str() == Some(own.as_str());
        if own.try_with_value(is_it) == Some(true) {
            changes.update(|changes| *changes += 1);
        }
    });
    let save = move |body: String| async move {
        let command = WriteNote {
            about: user(),
            body,
            seen: seen.get_untracked(),
        };
        if let Some(saved) = act(shell, &command).await {
            note.saved(command.body.clone());
            seen.try_set(saved);
            theirs.try_set(None);
            note_lost.try_set(None);
            known.try_set(true);
            damaged.try_set(false);
            shell.say("Saved");
            return true;
        }
        // Perhaps because of another device. Then the next save replaces what is shown.
        let about = command.about.clone();
        if let Ok(found) = shell.http().ask(&GetNote { about }).await {
            // What was asked before this can only say something older.
            notes.begin();
            hear(found, &command.body);
        }
        false
    };
    let save_note = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        // As it is with this click, and not what is typed after it. Only the answer to the one
        // before says which version this one replaces.
        saves.run(note.value.get_untracked(), save);
    };
    let meanwhile = move || {
        theirs.get().map(|text| {
            let words = if text.is_empty() {
                "You removed this note on another device. Saving again brings it back."
            } else {
                "Your saved note says this. When you save, yours takes its place."
            };
            let shown = text.clone();
            let take = move |_| {
                note.reset(text.clone());
                theirs.set(None);
            };
            view! {
                <p role="status">{words}</p>
                <p>{shown}</p>
                <button class="button" type="button" on:click=take>
                    "Use that instead"
                </button>
            }
        })
    };
    let own_page = move || shell.user().get() == Some(user());
    let can = move |permission| workspace().can(permission);
    let nickname = Text::new("");
    // It comes again with everything else about them, such as another role.
    Effect::new(move |_| {
        let known = member.with(|m| Some(m.as_ref()?.as_ref()?.nickname.clone()));
        if let Some(known) = known {
            nickname.follow(known.unwrap_or_default());
        }
    });
    let rename = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let Some(typed) = nickname.ready() else {
            return shell.tell("Choose first which name to keep.");
        };
        let text = typed.trim().to_owned();
        let command = SetNickname {
            user: user(),
            nickname: (!text.is_empty()).then_some(text),
            before: Some(nickname.seen()),
        };
        run(shell, command, move |()| {
            nickname.saved(typed);
            shell.say("Saved");
        });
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
    let (explaining, recovering) = (RwSignal::new(false), RwSignal::new(false));
    let pause = Pick::new(Signal::derive(|| {
        let terms = TIMEOUTS.iter();
        terms
            .map(|(words, ms)| (ms.to_string(), (*words).to_owned()))
            .collect()
    }));
    let away = move || shell.go(&Route::People);
    let others = move || !own_page() && !owner.get();
    view! {
        <div class="page">
            <p>
                <a href=Route::People.to_string()>"All people"</a>
            </p>
            <div class="portrait">
                {face(&user(), 64)}
                <h1>{name}</h1>
            </div>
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
                <Show when=move || bio_lost.with(Option::is_some)>
                    {failed(shell, move || bio_lost.get(), load_bio)}
                </Show>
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
                            value=nickname.value
                            required=false
                        />
                        <button class="button" type="submit">
                            "Save"
                        </button>
                    </form>
                    {nickname.meanwhile()}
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
                                    {pause.field("For")}
                                    <button
                                        class="button"
                                        type="button"
                                        on:click=move |_| {
                                            // Without one it would end a timeout.
                                            let Ok(duration) = pause.now().parse() else { return };
                                            let command = TimeOut {
                                                user: user(),
                                                duration_ms: Some(duration),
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
                        <Show when=move || !known.get() && note_lost.with(Option::is_none)>
                            <p class="hint">"Loading your note…"</p>
                        </Show>
                        <Show when=move || note_lost.with(Option::is_some)>
                            {failed(shell, move || note_lost.get(), load_note)}
                        </Show>
                        <Show when=move || damaged.get()>
                            <p class="problem" role="alert">
                                "Your saved note is damaged and can't be read any more. When you save, yours takes its place."
                            </p>
                        </Show>
                        <TextArea label="Your private note" value=note.value />
                        {meanwhile}
                        <button class="button" type="submit">
                            "Save the note"
                        </button>
                    </form>
                </Show>
                <div class="actions">
                    <Show when=move || can(Permission::ManageRoles)>
                        <button class="button" type="button" on:click=move |_| explaining.set(true)>
                            "What they may do, and why"
                        </button>
                    </Show>
                    <Show when=move || {
                        let bot = member.with(|m| matches!(m, Some(Some(m)) if m.bot));
                        workspace().is_owner() && !own_page() && !bot
                    }>
                        <button class="button" type="button" on:click=move |_| recovering.set(true)>
                            "They lost their second factor"
                        </button>
                    </Show>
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
                text=format!(
                    "They lose access at once, and can come back with a new invite. {}",
                    words::THEIRS_STOPS,
                )
                action="Remove"
                on_yes=Callback::new(move |()| {
                    run(shell, Kick { user: user() }, move |()| away());
                })
            />
            <BanDialog open=banning user=user() gone=Callback::new(move |()| away()) />
            <Why open=explaining user=user() />
            <Confirm
                open=recovering
                title="Remove their second factor?"
                text="All of their devices are signed out, and their password alone lets them in until they set up another one. First make sure that it is really them who asked."
                action="Remove it"
                on_yes=Callback::new(move |()| {
                    let done = move |()| shell.say("They can sign in with their password now");
                    run(shell, RecoverFactor { user: user() }, done);
                })
            />
        </div>
    }
    .into_any()
}
