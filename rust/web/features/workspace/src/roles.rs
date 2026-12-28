//! Roles: their order, their looks and what they allow.
use crate::{permissions::RightsEditor, workspace};
use aulora_api::access::{
    ArrangeRoles, CreateRole, DeleteRole, EVERYONE, Permission, Permissions, Role,
    SetRolePermissions, UpdateRole,
};
use aulora_client_settings::words::right;
use aulora_web_identity::{act, run};
use aulora_web_shell::Shell;
use aulora_web_ui::{Confirm, Dialog, Show, TextField, Toggle};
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
        run(shell, command, move |_| {
            let _ = name.try_set(String::new());
        });
    };
    // Only roles below one's own can move, and the server knows which.
    let raise = move |role: &Role| {
        let mut order: Vec<_> = workspace()
            .roles()
            .get_untracked()
            .into_iter()
            .filter(|r| r.id.as_str() != EVERYONE)
            .map(|r| r.id)
            .collect();
        if let Some(at) = order.iter().position(|id| *id == role.id)
            && at > 0
        {
            order.swap(at, at - 1);
            run(shell, ArrangeRoles { roles: order }, |()| {});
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
    let before = role.permissions;
    let rights = RwSignal::new(before);
    let name = RwSignal::new(role.name);
    let color = RwSignal::new(role.color.clone().unwrap_or_else(|| "#9a9a9a".into()));
    let colored = RwSignal::new(role.color.is_some());
    let (hoisted, mentionable) = (RwSignal::new(role.hoisted), RwSignal::new(role.mentionable));
    let deleting = RwSignal::new(false);
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let look = UpdateRole {
            role: id.get_value(),
            name: (!everyone).then(|| name.get_untracked()),
            color: Some(if colored.get_untracked() {
                color.get_untracked()
            } else {
                String::new()
            }),
            hoisted: Some(hoisted.get_untracked()),
            mentionable: Some(mentionable.get_untracked()),
        };
        let permissions = rights.get_untracked();
        // Before anything is waited for: the dialog can be closed by then.
        let role = id.get_value();
        spawn_local(async move {
            if !everyone && act(shell, &look).await.is_none() {
                return;
            }
            let command = SetRolePermissions { role, permissions };
            if permissions == before || act(shell, &command).await.is_some() {
                open.try_set(false);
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
                        <TextField label="Name" value=name />
                        <Toggle
                            label="Has a color"
                            checked=colored
                            on_change=Callback::new(move |on| colored.set(on))
                        />
                        <Show when=move || colored.get()>
                            <TextField label="Color" kind="color" value=color />
                        </Show>
                        <Toggle
                            label="Shown as a group of its own"
                            checked=hoisted
                            on_change=Callback::new(move |on| hoisted.set(on))
                        />
                        <Toggle
                            label="Anyone can mention it"
                            checked=mentionable
                            on_change=Callback::new(move |on| mentionable.set(on))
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
                run(shell, command, move |()| { let _ = open.try_set(false); });
            })
        />
    }
}
