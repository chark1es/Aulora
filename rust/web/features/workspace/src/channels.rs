//! Making and changing channels, and who is in them.
use crate::{
    asked::{Asked, GOES_ON, Turn, closes, trouble},
    blocked::Blocked,
    permissions::OverrideEditor,
    picker::PeoplePicker,
    workspace,
};
use aulora_api::{
    Failure, Id,
    access::{
        AddChannelMember, ArchiveChannel, Channel, ChannelKind, ChannelMembers, CreateChannel,
        Cursor, GetOverrides, MoveChannel, Override, Permission, Permissions, Readers,
        RemoveChannelMember, Scope, SetOverrides, SetPrivate, Staying, Target, UpdateChannel,
    },
};
use aulora_web_identity::{act, run};
use aulora_web_shell::{Route, Shell};
use aulora_web_ui::{Choice, Confirm, Dialog, Show, Text, TextArea, TextField, Toggle, set_back};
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

/// `within` is the category that is chosen when it opens.
#[component]
pub fn NewChannel(
    open: RwSignal<bool>,
    #[prop(optional, into)] within: Signal<Option<Id>>,
) -> impl IntoView {
    let shell = workspace().shell();
    let (name, topic) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let (kind, category) = (
        RwSignal::new("text".to_owned()),
        RwSignal::new(String::new()),
    );
    let private = RwSignal::new(false);
    let members = RwSignal::new(BTreeSet::<Id>::new());
    Effect::new(move |_| {
        if open.get() {
            let within = within.get_untracked();
            category.set(within.map(String::from).unwrap_or_default());
        }
    });
    let kinds = Signal::derive(|| {
        [
            ("text", "Text"),
            ("announcement", "News"),
            ("voice", "Voice"),
        ]
        .map(|(id, text)| (id.to_owned(), text.to_owned()))
        .to_vec()
    });
    let written = move || {
        Some((
            name.try_get_untracked()?,
            topic.try_get_untracked()?,
            members.try_get_untracked()?,
        ))
    };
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
        let sent = written();
        spawn_local(async move {
            let Some(channel) = act(shell, &command).await else {
                return;
            };
            if written() != sent {
                // They write about the next one already.
                return shell
                    .say("The channel is made. What you have written since is still here.");
            }
            open.try_set(false);
            name.try_set(String::new());
            topic.try_set(String::new());
            members.try_set(BTreeSet::new());
            shell.follow(from.as_ref(), &Route::Channel(channel));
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
    // Nothing until the server has said it.
    let people = RwSignal::new(None::<Vec<Id>>);
    let problem = RwSignal::new(None::<String>);
    let turn = Turn::default();
    let (adding, added) = (RwSignal::new(false), RwSignal::new(BTreeSet::<Id>::new()));
    let load = move || {
        // A command can have its answer after this dialog is gone.
        let Some(channel) = id.try_get_value() else {
            return;
        };
        let private = place.with_untracked(|c| c.as_ref().is_some_and(|c| c.private));
        let own = turn.begin();
        spawn_local(async move {
            let found = if private {
                everyone_in(channel).await
            } else {
                shell.http().ask(&Readers { channel }).await
            };
            if !turn.is(own) {
                return;
            }
            match found {
                Ok(found) => {
                    people.try_set(Some(found));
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
                let (channel, one) = (channel.clone(), user.clone());
                let command = AddChannelMember { channel, user };
                if act(shell, &command).await.is_none() {
                    break;
                }
                // Whoever was chosen since, or was refused, is still chosen.
                added.try_update(|added| added.remove(&one));
            }
            if added.try_with_untracked(BTreeSet::is_empty) == Some(true) {
                adding.try_set(false);
            }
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
            {trouble(problem, Signal::derive(move || problem.with(Option::is_some)), load)}
            <p role="status">
                {move || {
                    let count = people.with(|people| people.as_ref().map(Vec::len));
                    match count {
                        Some(count) => Some(format!("{count} people")),
                        None if problem.with(Option::is_some) => None,
                        None => Some("Loading…".to_owned()),
                    }
                }}
            </p>
            <ul role="list" class="rows">
                {move || people.get().unwrap_or_default().into_iter().map(row).collect_view()}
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

async fn everyone_in(channel: Id) -> Result<Vec<Id>, Failure> {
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

/// The question before a channel becomes private, with everybody who will be in it. Without
/// having read that, nobody can say yes.
#[component]
fn Closing(open: RwSignal<bool>, channel: Id, on_yes: Callback<()>) -> impl IntoView {
    let shell = workspace().shell();
    let id = StoredValue::new(channel);
    let people = RwSignal::new(Vec::<Id>::new());
    let state = RwSignal::new(String::new());
    let turn = Turn::default();
    let known = move || people.with(|people| !people.is_empty());
    Effect::new(move |_| {
        if !open.get() {
            return;
        }
        people.set(vec![]);
        state.set("Looking who would stay in it…".into());
        let channel = id.get_value();
        let own = turn.begin();
        spawn_local(async move {
            let found = shell.http().ask(&Staying { channel }).await;
            if !turn.is(own) {
                return;
            }
            match found {
                Ok(found) => {
                    let who = match found.len() {
                        1 => "Only you stay in it.".to_owned(),
                        count => format!("{count} people stay in it."),
                    };
                    let rest =
                        "Nobody else can see this channel then, until somebody lets them in.";
                    state.try_set(format!("{who} {rest}"));
                    people.try_set(found);
                }
                Err(failure) => {
                    state.try_set(failure.message);
                }
            }
        });
    });
    view! {
        <Dialog open title="Make this channel private?">
            <p role="status">{move || state.get()}</p>
            <ul role="list" class="rows">
                {move || {
                    let row = |user: Id| {
                        view! { <li class="row">{move || workspace().name(&user)}</li> }
                    };
                    people.get().into_iter().map(row).collect_view()
                }}
            </ul>
            <Show when=known>
                <div class="actions">
                    <button
                        class="button primary"
                        type="button"
                        on:click=move |_| {
                            open.set(false);
                            on_yes.run(());
                        }
                    >
                        "Make private"
                    </button>
                </div>
            </Show>
        </Dialog>
    }
}

#[component]
pub fn ChannelSettings(open: RwSignal<bool>, channel: Id) -> impl IntoView {
    let shell = workspace().shell();
    let id = StoredValue::new(channel);
    let place = Memo::new(move |_| id.with_value(|id| workspace().channel(id)));
    let (name, topic) = (Text::new(""), Text::new(""));
    // It begins with what the channel has, and follows that where nobody has typed.
    Effect::new(move |was_open: Option<bool>| {
        let is_open = open.get();
        if let Some(channel) = place.get().filter(|_| is_open) {
            let begin = if was_open == Some(true) {
                Text::follow
            } else {
                Text::reset
            };
            begin(name, channel.name.unwrap_or_default());
            begin(topic, channel.topic.unwrap_or_default());
        }
        is_open
    });
    shell.protect(Signal::derive(move || {
        open.get() && (name.is_changed() || topic.is_changed())
    }));
    let turn = Turn::of(open);
    let under_way = RwSignal::new(false);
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
        // Both texts stand there while somebody has to choose.
        if name.ready().is_none() || topic.ready().is_none() {
            return;
        }
        let (new_name, before_name) = name.sends();
        let (new_topic, before_topic) = topic.sends();
        let command = UpdateChannel {
            channel: id.get_value(),
            name: new_name,
            before_name,
            topic: new_topic,
            before_topic,
        };
        if command.name.is_none() && command.topic.is_none() {
            return open.set(false);
        }
        let now = move || {
            Some((
                name.value.try_get_untracked()?,
                topic.value.try_get_untracked()?,
            ))
        };
        let (sent, begun) = (now(), turn.now().unwrap_or_default());
        let close = closes(open, turn, now);
        run(shell, command, move |()| {
            let stays = under_way.try_get_untracked() == Some(true) || !close();
            if let Some((called, about)) = sent
                && stays
                && turn.is(begun)
            {
                name.saved(called);
                topic.saved(about);
                shell.say(GOES_ON);
            }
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
    let step = move |down: bool| {
        id.with_value(|id| workspace().step_channel(id, down));
    };
    let (closing, opening) = (RwSignal::new(false), RwSignal::new(false));
    let set_private = move |private: bool| {
        let command = SetPrivate {
            channel: id.get_value(),
            private,
            // The server keeps whoever is in it.
            members: vec![],
        };
        run(shell, command, |()| {});
    };
    view! {
        <Dialog open title="Channel settings">
            <form on:submit=save>
                <TextField label="Name" value=name.value />
                {name.meanwhile()}
                <TextArea label="Topic" value=topic.value />
                {topic.meanwhile()}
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
                    // Both are questions first, and until then it is as it was.
                    set_back();
                    if private {
                        closing.set(true);
                    } else {
                        opening.set(true);
                    }
                })
            />
            <Closing
                open=closing
                channel=id.get_value()
                on_yes=Callback::new(move |()| set_private(true))
            />
            <Confirm
                open=opening
                title="Make this channel public?"
                text="Everybody whose roles allow it can see this channel then, with everything that was ever written in it. Those who are in it stay."
                action="Make public"
                on_yes=Callback::new(move |()| set_private(false))
            />
            <Toggle
                label="Archived: people can read it, and nothing else"
                checked=archived
                on_change=Callback::new(move |archived: bool| {
                    let channel = id.get_value();
                    run(shell, ArchiveChannel { channel, archived }, |()| {});
                })
            />
            {
                // Whoever is kept out is one of them, so both sections have one list.
                let scope = Scope::Channel(id.get_value());
                let found = exceptions(scope.clone());
                view! {
                    {found.state()}
                    <Blocked channel=id.get_value() found />
                    <Overrides scope found under_way />
                }
            }
        </Dialog>
    }
}

/// The exceptions in a channel or a category, for as long as a view of them. Whoever draws it shows
/// its state once. It follows what others do to them, and what another section does.
pub(crate) fn exceptions(scope: Scope) -> Asked<Vec<Override>> {
    Asked::new(workspace().shell(), GetOverrides { scope }).follow("workspace", &["access"])
}

async fn exceptions_of(shell: Shell, scope: Scope) -> Result<Vec<Override>, Failure> {
    shell.http().ask(&GetOverrides { scope }).await
}

/// What the server has now, with those bits as they are in `ours` that somebody changed here.
/// `before` is what they saw when they began. Each is what is allowed and what is refused.
pub(crate) fn merged(theirs: Exception, before: Exception, ours: Exception) -> Exception {
    let bits = |one: Exception| (one.0.bits(), one.1.bits());
    let ((had, hadnt), (has, hasnt)) = (bits(before), bits(ours));
    let changed = Permissions::from_bits((had ^ has) | (hadnt ^ hasnt));
    let take =
        |theirs: Permissions, ours: Permissions| theirs.without(changed).with(ours.both(changed));
    (take(theirs.0, ours.0), take(theirs.1, ours.1))
}
pub(crate) type Exception = (Permissions, Permissions);

/// Exceptions for a role or a person, in a channel or a whole category. `found` has them from
/// [`exceptions`]. `under_way` is true while somebody changes one, so that
/// nothing else closes the dialog around it.
#[component]
pub fn Overrides(
    scope: Scope,
    found: Asked<Vec<Override>>,
    under_way: RwSignal<bool>,
) -> impl IntoView {
    let shell = workspace().shell();
    let list = found;
    let scope = StoredValue::new(scope);
    let problem = RwSignal::new(None::<String>);
    let editing = RwSignal::new(None::<Target>);
    Effect::new(move |_| under_way.set(editing.with(Option::is_some)));
    let (allow, deny) = (
        RwSignal::new(Permissions::NONE),
        RwSignal::new(Permissions::NONE),
    );
    let before = StoredValue::new(Exception::default());
    // One can go back to the same role while the first change of it is on its way.
    let turn = Turn::default();
    let name = |target: &Target| match target {
        Target::Member(user) => workspace().name(user),
        Target::Role(role) => workspace().roles().with(|roles| {
            let role = roles.iter().find(|r| r.id == *role);
            role.map_or_else(|| "A deleted role".to_owned(), |r| r.name.clone())
        }),
    };
    let edit = move |target: Target| {
        let held = list.now(|list| {
            let own = list.iter().find(|o| o.target == target)?;
            Some((own.allow, own.deny))
        });
        let (allowed, denied) = held.flatten().unwrap_or_default();
        turn.begin();
        before.set_value((allowed, denied));
        allow.set(allowed);
        deny.set(denied);
        editing.set(Some(target));
    };
    let save = move |_| {
        let Some(target) = editing.get_untracked() else {
            return;
        };
        let ours = (allow.get_untracked(), deny.get_untracked());
        let begun = turn.now().unwrap_or_default();
        let base = before;
        let (before, scope) = (before.get_value(), scope.get_value());
        let written = move || Some((allow.try_get_untracked()?, deny.try_get_untracked()?));
        spawn_local(async move {
            // The server takes the whole list. So it is read again first, or somebody else's
            // change of the last minutes would be lost.
            let mut next = match exceptions_of(shell, scope.clone()).await {
                Ok(next) => next,
                Err(failure) => {
                    problem.try_set(Some(failure.message));
                    return;
                }
            };
            let seen = next.clone();
            let theirs = next.iter().find(|own| own.target == target);
            let theirs = theirs.map(|own| (own.allow, own.deny)).unwrap_or_default();
            let (allow, deny) = merged(theirs, before, ours);
            next.retain(|own| own.target != target);
            // One that says nothing would only be in the way.
            if !allow.is_empty() || !deny.is_empty() {
                next.push(Override {
                    target,
                    allow,
                    deny,
                });
            }
            let command = SetOverrides {
                scope,
                overrides: next,
                before: Some(seen),
            };
            if act(shell, &command).await.is_some() {
                problem.try_set(None);
                list.load();
                if !turn.is(begun) {
                    return;
                }
                if written() == Some(ours) {
                    editing.try_set(None);
                } else {
                    // The rest is a change of what they sent. What others did to the same one isn't in
                    // their editor, so it doesn't count as taken away.
                    base.try_set_value(ours);
                    shell.say(GOES_ON);
                }
            }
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
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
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
                    // Without the list nobody knows what the role has already.
                    view! {
                        <Show when=move || list.with(|_| ()).is_some()>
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
                        </Show>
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
                    <button
                        class="button"
                        type="button"
                        on:click=move |_| {
                            turn.begin();
                            editing.set(None);
                        }
                    >
                        "Cancel"
                    </button>
                </div>
            </Show>
        </section>
    }
}
