//! Making and changing channels, and who is in them.
use crate::{PeoplePicker, blocked::Blocked, permissions::OverrideEditor, workspace};
use aulora_api::{
    Id,
    access::{
        AddChannelMember, ArchiveChannel, Channel, ChannelKind, ChannelMembers, CreateChannel,
        Cursor, GetOverrides, MoveChannel, Override, Permission, Permissions, Readers,
        RemoveChannelMember, Scope, SetOverrides, SetPrivate, Target, UpdateChannel,
    },
};
use aulora_web_identity::{act, run};
use aulora_web_shell::Route;
use aulora_web_ui::{Choice, Dialog, Show, TextArea, TextField, Toggle};
use leptos::{prelude::*, task::spawn_local};
use std::collections::BTreeSet;

fn some(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// The categories, and none.
fn categories() -> Signal<Vec<(String, String)>> {
    Signal::derive(|| {
        let mut all = vec![(String::new(), "No category".to_owned())];
        workspace().categories().with(|categories| {
            all.extend(
                categories
                    .iter()
                    .map(|c| (c.id.to_string(), c.name.clone())),
            );
        });
        all
    })
}

#[component]
pub fn NewChannel(open: RwSignal<bool>) -> impl IntoView {
    let shell = workspace().shell();
    let (name, topic) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let (kind, category) = (
        RwSignal::new("text".to_owned()),
        RwSignal::new(String::new()),
    );
    let private = RwSignal::new(false);
    let members = RwSignal::new(BTreeSet::<Id>::new());
    let kinds = Signal::derive(|| {
        [
            ("text", "Text"),
            ("announcement", "News"),
            ("voice", "Voice"),
        ]
        .map(|(id, text)| (id.to_owned(), text.to_owned()))
        .to_vec()
    });
    let create = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let command = CreateChannel {
            kind: match kind.get_untracked().as_str() {
                "announcement" => ChannelKind::Announcement,
                "voice" => ChannelKind::Voice,
                _ => ChannelKind::Text,
            },
            name: name.get_untracked(),
            topic: some(&topic.get_untracked()),
            category: Id::new(category.get_untracked()),
            private: private.get_untracked(),
            members: if private.get_untracked() {
                members.get_untracked().into_iter().collect()
            } else {
                vec![]
            },
            roles: vec![],
            overrides: vec![],
        };
        let from = shell.route().get_untracked();
        spawn_local(async move {
            if let Some(channel) = act(shell, &command).await {
                open.try_set(false);
                name.try_set(String::new());
                topic.try_set(String::new());
                members.try_set(BTreeSet::new());
                shell.follow(from.as_ref(), &Route::Channel(channel));
            }
        });
    };
    view! {
        <Dialog open title="New channel">
            <form on:submit=create>
                <TextField label="Name" value=name />
                <TextField label="Topic (optional)" value=topic required=false />
                <Choice
                    label="Kind"
                    options=kinds
                    value=kind
                    on_change=Callback::new(move |now| kind.set(now))
                />
                <Choice
                    label="Category"
                    options=categories()
                    value=category
                    on_change=Callback::new(move |now| category.set(now))
                />
                <Toggle
                    label="Private: only people you add can see it"
                    checked=private
                    on_change=Callback::new(move |on| private.set(on))
                />
                <Show when=move || private.get()>
                    <PeoplePicker chosen=members />
                </Show>
                <button class="button primary" type="submit">
                    "Create"
                </button>
            </form>
        </Dialog>
    }
}

/// Who can read a channel. For a private one also who is in it, and changing
/// that.
#[component]
pub fn ChannelPeople(open: RwSignal<bool>, channel: Id) -> impl IntoView {
    let shell = workspace().shell();
    let id = StoredValue::new(channel);
    let place = Memo::new(move |_| id.with_value(|id| workspace().channel(id)));
    let people = RwSignal::new(Vec::<Id>::new());
    let problem = RwSignal::new(None::<String>);
    let (adding, added) = (RwSignal::new(false), RwSignal::new(BTreeSet::<Id>::new()));
    let load = move || {
        let channel = id.get_value();
        let private = place.with_untracked(|c| c.as_ref().is_some_and(|c| c.private));
        spawn_local(async move {
            let found = if private {
                everyone_in(channel).await
            } else {
                shell.http().ask(&Readers { channel }).await
            };
            match found {
                Ok(found) => {
                    people.try_set(found);
                    problem.try_set(None);
                }
                Err(failure) => {
                    problem.try_set(Some(failure.message));
                }
            }
        });
    };
    Effect::new(move |_| {
        if open.get() {
            adding.set(false);
            load();
        }
    });
    let manages = Memo::new(move |_| {
        place.with(|c| {
            c.as_ref()
                .is_some_and(|c| c.private && c.permissions.has(Permission::ManageChannels))
        })
    });
    let add = move |_| {
        let (channel, users) = (id.get_value(), added.get_untracked());
        spawn_local(async move {
            for user in users {
                let channel = channel.clone();
                if act(shell, &AddChannelMember { channel, user })
                    .await
                    .is_none()
                {
                    break;
                }
            }
            added.try_set(BTreeSet::new());
            adding.try_set(false);
            load();
        });
    };
    let row = move |user: Id| {
        let (named, linked) = (user.clone(), user.clone());
        let label = {
            let user = user.clone();
            move || format!("Remove {} from this channel", workspace().name(&user))
        };
        let remove = move |_| {
            let (channel, user) = (id.get_value(), user.clone());
            run(shell, RemoveChannelMember { channel, user }, move |()| {
                load()
            });
        };
        view! {
            <li class="row">
                <a href=Route::Person(linked).to_string()>{move || workspace().name(&named)}</a>
                <Show when=move || manages.get()>
                    <button class="button" type="button" aria-label=label.clone() on:click=remove.clone()>
                        "Remove"
                    </button>
                </Show>
            </li>
        }
    };
    view! {
        <Dialog open title="People in this channel">
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
            <p>{move || format!("{} people", people.with(Vec::len))}</p>
            <ul role="list" class="rows">
                {move || people.get().into_iter().map(row).collect_view()}
            </ul>
            <Show when=move || manages.get()>
                <Show
                    when=move || adding.get()
                    fallback=move || {
                        view! {
                            <button
                                class="button"
                                type="button"
                                on:click=move |_| adding.set(true)
                            >
                                "Add people"
                            </button>
                        }
                    }
                >
                    <PeoplePicker chosen=added />
                    <button class="button primary" type="button" on:click=add>
                        "Add"
                    </button>
                </Show>
            </Show>
        </Dialog>
    }
}

async fn everyone_in(channel: Id) -> Result<Vec<Id>, aulora_api::Failure> {
    let http = workspace().shell().http();
    let mut found = vec![];
    let mut before: Option<Cursor> = None;
    loop {
        let channel = channel.clone();
        let page = http.ask(&ChannelMembers { channel, before }).await?;
        found.extend(page.items);
        before = page.next;
        if before.is_none() {
            return Ok(found);
        }
    }
}

#[component]
pub fn ChannelSettings(open: RwSignal<bool>, channel: Id) -> impl IntoView {
    let shell = workspace().shell();
    let id = StoredValue::new(channel);
    let place = Memo::new(move |_| id.with_value(|id| workspace().channel(id)));
    let (name, topic) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    Effect::new(move |_| {
        if open.get()
            && let Some(channel) = place.get_untracked()
        {
            name.set(channel.name.unwrap_or_default());
            topic.set(channel.topic.unwrap_or_default());
        }
    });
    // They are read again when someone is kept out, which is one of them.
    let exceptions = Trigger::new();
    let read = move |part: fn(&Channel) -> bool| {
        Signal::derive(move || place.with(|c| c.as_ref().is_some_and(part)))
    };
    let (archived, private) = (read(|c| c.archived), read(|c| c.private));
    let category = Signal::derive(move || {
        place
            .with(|c| c.as_ref().and_then(|c| c.category.clone()))
            .map(String::from)
            .unwrap_or_default()
    });
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let command = UpdateChannel {
            channel: id.get_value(),
            name: Some(name.get_untracked()),
            topic: Some(topic.get_untracked()),
        };
        run(shell, command, move |()| {
            let _ = open.try_set(false);
        });
    };
    let move_to = move |category: Option<Id>, before: Option<Id>| {
        let channel = id.get_value();
        let command = MoveChannel {
            channel,
            category,
            before,
        };
        run(shell, command, |()| {});
    };
    // The neighbours in the same category, to move without dragging.
    let step = move |down: bool| {
        let own = id.get_value();
        let groups = workspace().arranged();
        let Some((group, list, at)) = groups.iter().find_map(|(group, list)| {
            let at = list.iter().position(|c| c.id == own)?;
            Some((group, list, at))
        }) else {
            return;
        };
        let before = if down {
            if at + 1 >= list.len() {
                return;
            }
            list.get(at + 2)
        } else if at == 0 {
            return;
        } else {
            list.get(at - 1)
        };
        let category = group.as_ref().map(|c| c.id.clone());
        move_to(category, before.map(|c| c.id.clone()));
    };
    view! {
        <Dialog open title="Channel settings">
            <form on:submit=save>
                <TextField label="Name" value=name />
                <TextArea label="Topic" value=topic />
                <button class="button primary" type="submit">
                    "Save"
                </button>
            </form>
            <Choice
                label="Category"
                options=categories()
                value=category
                on_change=Callback::new(move |to: String| move_to(Id::new(to), None))
            />
            <div class="actions">
                <button class="button" type="button" on:click=move |_| step(false)>
                    "Move up"
                </button>
                <button class="button" type="button" on:click=move |_| step(true)>
                    "Move down"
                </button>
            </div>
            <Toggle
                label="Private: only people in it can see it"
                checked=private
                on_change=Callback::new(move |private: bool| {
                    // Nobody who is reading now should lose it by surprise.
                    let channel = id.get_value();
                    spawn_local(async move {
                        let members = if private {
                            let question = Readers { channel: channel.clone() };
                            shell.http().ask(&question).await.unwrap_or_default()
                        } else {
                            vec![]
                        };
                        act(shell, &SetPrivate { channel, private, members }).await;
                    });
                })
            />
            <Toggle
                label="Archived: people can read it, and nothing else"
                checked=archived
                on_change=Callback::new(move |archived: bool| {
                    let channel = id.get_value();
                    run(shell, ArchiveChannel { channel, archived }, |()| {});
                })
            />
            <Blocked channel=id.get_value() changed=Callback::new(move |()| exceptions.notify()) />
            {move || {
                exceptions.track();
                view! { <Overrides scope=Scope::Channel(id.get_value()) /> }
            }}
        </Dialog>
    }
}

/// Exceptions for a role or a person, in a channel or a whole category.
#[component]
pub fn Overrides(scope: Scope) -> impl IntoView {
    let shell = workspace().shell();
    let scope = StoredValue::new(scope);
    let list = RwSignal::new(None::<Vec<Override>>);
    let problem = RwSignal::new(None::<String>);
    let editing = RwSignal::new(None::<Target>);
    let (allow, deny) = (
        RwSignal::new(Permissions::NONE),
        RwSignal::new(Permissions::NONE),
    );
    spawn_local(async move {
        let question = GetOverrides {
            scope: scope.get_value(),
        };
        match shell.http().ask(&question).await {
            Ok(found) => {
                let _ = list.try_set(Some(found));
            }
            Err(failure) => {
                let _ = problem.try_set(Some(failure.message));
            }
        }
    });
    let name = |target: &Target| match target {
        Target::Member(user) => workspace().name(user),
        Target::Role(role) => workspace().roles().with(|roles| {
            let role = roles.iter().find(|r| r.id == *role);
            role.map_or_else(|| "A deleted role".to_owned(), |r| r.name.clone())
        }),
    };
    let edit = move |target: Target| {
        let held = list.with_untracked(|list| {
            let list = list.as_ref()?;
            let own = list.iter().find(|o| o.target == target)?;
            Some((own.allow, own.deny))
        });
        let (allowed, denied) = held.unwrap_or_default();
        allow.set(allowed);
        deny.set(denied);
        editing.set(Some(target));
    };
    let save = move |_| {
        let Some(target) = editing.get_untracked() else {
            return;
        };
        let mut next = list.get_untracked().unwrap_or_default();
        next.retain(|own| own.target != target);
        let (allow, deny) = (allow.get_untracked(), deny.get_untracked());
        // One that says nothing would only be in the way.
        if !allow.is_empty() || !deny.is_empty() {
            next.push(Override {
                target,
                allow,
                deny,
            });
        }
        let command = SetOverrides {
            scope: scope.get_value(),
            overrides: next.clone(),
        };
        run(shell, command, move |()| {
            list.try_set(Some(next));
            editing.try_set(None);
        });
    };
    let roles = Signal::derive(|| {
        let mut all = vec![(String::new(), "Choose a role".to_owned())];
        workspace().roles().with(|roles| {
            all.extend(roles.iter().map(|r| (r.id.to_string(), r.name.clone())));
        });
        all
    });
    view! {
        <section aria-label="Exceptions">
            <h3>"Exceptions for roles and people"</h3>
            <p class="problem">{move || problem.get()}</p>
            <ul role="list" class="rows">
                {move || {
                    list.get()
                        .unwrap_or_default()
                        .into_iter()
                        .map(|own| {
                            let (named, target) = (own.target.clone(), own.target);
                            view! {
                                <li class="row">
                                    <span>{move || name(&named)}</span>
                                    <button
                                        class="button"
                                        type="button"
                                        on:click=move |_| edit(target.clone())
                                    >
                                        "Change"
                                    </button>
                                </li>
                            }
                        })
                        .collect_view()
                }}
            </ul>
            <Show
                when=move || editing.with(Option::is_some)
                fallback=move || {
                    view! {
                        <Choice
                            label="Add an exception for a role"
                            options=roles
                            value=Signal::derive(String::new)
                            on_change=Callback::new(move |role: String| {
                                if let Some(role) = Id::new(role) {
                                    edit(Target::Role(role));
                                }
                            })
                        />
                    }
                }
            >
                <p>
                    "For " <strong>{move || editing.get().map(|target| name(&target))}</strong>
                </p>
                <OverrideEditor allow deny />
                <div class="actions">
                    <button class="button primary" type="button" on:click=save>
                        "Save this exception"
                    </button>
                    <button class="button" type="button" on:click=move |_| editing.set(None)>
                        "Cancel"
                    </button>
                </div>
            </Show>
        </section>
    }
}
