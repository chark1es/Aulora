//! Roles: their order, their looks and what they allow.
use crate::{
    asked::{GOES_ON, Turn, closes},
    channels::merged,
    permissions::RightsEditor,
    workspace,
};
use aulora_api::{
    Id,
    access::{
        ArrangeRoles, CreateRole, DeleteRole, EVERYONE, Permission, Permissions, Role,
        SetRolePermissions, UpdateRole,
    },
};
use aulora_client_settings::{Rights, Why, words::right};
use aulora_web_identity::{act, run};
use aulora_web_shell::Shell;
use aulora_web_ui::{Confirm, Dialog, Flag, Show, Text, TextField, Toggle, empties};
use leptos::{prelude::*, task::spawn_local};

#[component]
pub(crate) fn Roles(shell: Shell) -> impl IntoView {
    let editing = RwSignal::new(None::<Role>);
    let open = RwSignal::new(false);
    let name = RwSignal::new(String::new());
    let add = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let command = CreateRole {
            name: name.get_untracked(),
            color: None,
            permissions: Permissions::NONE,
            hoisted: false,
            mentionable: false,
            position: None,
        };
        let empty = empties(name);
        run(shell, command, move |_| empty());
    };
    // Only roles below one's own can move, and the server wants exactly those.
    let raise = move |role: &Role| {
        let roles = workspace().roles().get_untracked();
        let before: Vec<Id> = workspace().me().with_untracked(|me| {
            let rights = me.as_ref().map(|me| Rights {
                me,
                roles: &roles,
                now: shell.live().server_time(),
            });
            let may = |one: &&Role| {
                rights
                    .as_ref()
                    .is_some_and(|rights| rights.delete_role(one).is_ok())
            };
            roles.iter().filter(may).map(|one| one.id.clone()).collect()
        });
        let Some(at) = before.iter().position(|id| *id == role.id) else {
            return shell.tell(Why::RoleRank.message());
        };
        if at > 0 {
            let mut order = before.clone();
            order.swap(at, at - 1);
            let command = ArrangeRoles {
                roles: order,
                before: Some(before),
            };
            run(shell, command, |()| {});
        }
    };
    let row = move |role: Role| {
        let (edited, raised) = (role.clone(), role.clone());
        let up = format!("Move {} up", role.name);
        let change = format!("Change {}", role.name);
        let everyone = role.id.as_str() == EVERYONE;
        view! {
            <li class="row">
                <span>
                    {role
                        .color
                        .clone()
                        .map(|color| {
                            view! { <span class="role-dot" style:background-color=color></span> }
                        })} {role.name}
                </span>
                <div class="actions">
                    {(!everyone)
                        .then(|| {
                            view! {
                                <button
                                    class="button"
                                    type="button"
                                    aria-label=up
                                    on:click=move |_| raise(&raised)
                                >
                                    "Up"
                                </button>
                            }
                        })}
                    <button
                        class="button"
                        type="button"
                        aria-label=change
                        on:click=move |_| {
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
        <section aria-labelledby="roles-title">
            <h2 id="roles-title">"Roles"</h2>
            <p>"A higher role outranks the ones below it. Everyone has the last one."</p>
            <ul role="list" class="rows">
                {move || workspace().roles().get().into_iter().map(row).collect_view()}
            </ul>
            <form class="inline" on:submit=add>
                <TextField label="New role" value=name />
                <button class="button" type="submit">
                    "Add"
                </button>
            </form>
            <Dialog
                open
                title=Signal::derive(move || {
                    editing
                        .with(|role| role.as_ref().map(|role| format!("Role {}", role.name)))
                        .unwrap_or_default()
                })
            >
                {move || editing.get().map(|role| view! { <RoleEditor shell role open /> })}
            </Dialog>
        </section>
    }
}

#[component]
fn RoleEditor(shell: Shell, role: Role, open: RwSignal<bool>) -> impl IntoView {
    let everyone = role.id.as_str() == EVERYONE;
    let id = StoredValue::new(role.id);
    let before = RwSignal::new(role.permissions);
    let rights = RwSignal::new(role.permissions);
    // Without a color it is empty, here and on the server.
    let (name, color) = (
        Text::new(role.name),
        Text::new(role.color.unwrap_or_default()),
    );
    let colored = Signal::derive(move || !color.value.with(String::is_empty));
    let (hoisted, mentionable) = (Flag::new(role.hoisted), Flag::new(role.mentionable));
    let deleting = RwSignal::new(false);
    // Somebody else can change the same role meanwhile. What they did to the rest of it stays.
    Effect::new(move |_| {
        let now = workspace().roles().with(|roles| {
            let mut roles = roles.iter();
            roles
                .find(|role| id.with_value(|id| role.id == *id))
                .cloned()
        });
        let Some(now) = now else { return };
        name.follow(now.name);
        color.follow(now.color.unwrap_or_default());
        hoisted.follow(now.hoisted);
        mentionable.follow(now.mentionable);
        let ours = rights.get_untracked();
        let alone = |rights| (rights, Permissions::NONE);
        let (next, _) = merged(
            alone(now.permissions),
            alone(before.get_untracked()),
            alone(ours),
        );
        before.set(now.permissions);
        if next != ours {
            rights.set(next);
        }
    });
    shell.protect(Signal::derive(move || {
        let looks = name.is_changed() || color.is_changed();
        let flags = hoisted.is_changed() || mentionable.is_changed();
        looks || flags || rights.get() != before.get()
    }));
    let turn = Turn::of(open);
    let now = move || {
        let texts = (
            name.value.try_get_untracked()?,
            color.value.try_get_untracked()?,
        );
        let flags = (
            hoisted.on.try_get_untracked()?,
            mentionable.on.try_get_untracked()?,
        );
        Some((texts, flags, rights.try_get_untracked()?))
    };
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        // Both stand there while somebody has to choose.
        if name.ready().is_none() || color.ready().is_none() {
            return;
        }
        let begun = turn.now().unwrap_or_default();
        let (new_name, before_name) = name.sends();
        let (new_color, before_color) = color.sends();
        let look = UpdateRole {
            role: id.get_value(),
            name: new_name,
            before_name,
            color: new_color,
            before_color,
            hoisted: hoisted.change(),
            mentionable: mentionable.change(),
        };
        let looks = look.name.is_some()
            || look.color.is_some()
            || look.hoisted.is_some()
            || look.mentionable.is_some();
        let permissions = rights.get_untracked();
        let seen = before.get_untracked();
        let allows = permissions != seen;
        // Before anything is waited for: the dialog can be closed by then.
        let role = id.get_value();
        let (called, painted) = (name.value.get_untracked(), color.value.get_untracked());
        let close = closes(open, turn, now);
        spawn_local(async move {
            if !everyone && looks {
                if act(shell, &look).await.is_none() {
                    return;
                }
                name.saved(called);
                color.saved(painted);
            }
            let command = SetRolePermissions {
                role,
                permissions,
                before: Some(seen),
            };
            if (!allows || act(shell, &command).await.is_some()) && !close() && turn.is(begun) {
                shell.say(GOES_ON);
            }
        });
    };
    let warning = move || {
        let all = rights.get().contains(Permission::Administrator);
        all.then(|| {
            format!(
                "{} includes every other right.",
                right(Permission::Administrator)
            )
        })
    };
    view! {
        <form on:submit=save>
            {(!everyone)
                .then(|| {
                    view! {
                        <TextField label="Name" value=name.value />
                        {name.meanwhile()}
                        <Toggle
                            label="Has a color"
                            checked=colored
                            on_change=Callback::new(move |on: bool| {
                                color.value.set(if on { "#9a9a9a".into() } else { String::new() });
                            })
                        />
                        <Show when=move || colored.get()>
                            <TextField label="Color" kind="color" value=color.value />
                        </Show>
                        {color.meanwhile()}
                        <Toggle
                            label="Shown as a group of its own"
                            checked=hoisted.on
                            on_change=Callback::new(move |on| hoisted.on.set(on))
                        />
                        <Toggle
                            label="Anyone can mention it"
                            checked=mentionable.on
                            on_change=Callback::new(move |on| mentionable.on.set(on))
                        />
                    }
                })}
            <p>{warning}</p>
            <RightsEditor rights />
            <div class="actions">
                <button class="button primary" type="submit">
                    "Save"
                </button>
                {(!everyone)
                    .then(|| {
                        view! {
                            <button
                                class="button danger"
                                type="button"
                                on:click=move |_| deleting.set(true)
                            >
                                "Delete this role"
                            </button>
                        }
                    })}
            </div>
        </form>
        <Confirm
            open=deleting
            title="Delete this role?"
            text="Everyone who has it loses what it allows."
            action="Delete"
            on_yes=Callback::new(move |()| {
                let command = DeleteRole { role: id.get_value() };
                // Another role can be in the dialog by then.
                let close = closes(open, turn, || Some(()));
                run(shell, command, move |()| {
                    close();
                });
            })
        />
    }
}
