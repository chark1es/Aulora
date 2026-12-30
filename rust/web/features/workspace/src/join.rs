//! The way into the workspace for someone who has an account.
use crate::{Standing, workspace};
use aulora_api::{
    Id,
    access::{
        GetJoining, InspectInvite, InvitePreview, InviteStatus, Join, Joining, RedeemInvite,
        normalize_code,
    },
};
use aulora_web_identity::{account, act, sign_out};
use aulora_web_shell::{Feature, Place, Route, Shell, View, failed};
use aulora_web_ui::TextField;
use leptos::{prelude::*, task::spawn_local};

/// Shown in place of every view until this account is a member. Only for the part.
pub fn join(shell: Shell) -> AnyView {
    let joining = RwSignal::new(None::<Joining>);
    let problem = RwSignal::new(None::<String>);
    let unread = RwSignal::new(None::<String>);
    let ask = move || {
        spawn_local(async move {
            let _ = match shell.http().ask(&GetJoining {}).await {
                Ok(found) => {
                    let _ = joining.try_set(Some(found));
                    unread.try_set(None)
                }
                Err(failure) => unread.try_set(Some(failure.message)),
            };
        });
    };
    ask();
    let code = RwSignal::new(String::new());
    let look = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let text = normalize_code(&code.get_untracked());
        match Id::new(text) {
            Some(code) => shell.go(&Route::Invite(code)),
            None => problem.set(Some("Enter the invite as you got it.".into())),
        }
    };
    let ways = move || {
        let found = joining.get()?;
        if found.banned {
            return Some(
                view! { <p>"This account can't join. Ask an owner of the workspace."</p> }
                    .into_any(),
            );
        }
        let open = !found.invite_only || (found.allowlisted && found.email_verified);
        let unproven = found.allowlisted && !found.email_verified;
        let hint = found.email_hint.unwrap_or_default();
        Some(
            view! {
                {open
                    .then(|| {
                        view! {
                            <button
                                class="button primary"
                                type="button"
                                on:click=move |_| {
                                    spawn_local(async move {
                                        act(shell, &Join {}).await;
                                    });
                                }
                            >
                                "Join"
                            </button>
                        }
                    })}
                {unproven
                    .then(|| {
                        view! {
                            <p>
                                "Your address " {hint}
                                " may join. Confirm it in the settings first."
                            </p>
                        }
                    })}
                <form class="inline" on:submit=look>
                    <TextField label="Invite link or code" value=code />
                    <button class="button" type="submit">
                        "Continue"
                    </button>
                </form>
            }
            .into_any(),
        )
    };
    view! {
        <div class="page">
            <h1>
                {move || {
                    joining
                        .with(|j| j.as_ref().map(|j| format!("Join {}", j.workspace)))
                        .unwrap_or_else(|| "Join the workspace".into())
                }}
            </h1>
            <p>
                {move || {
                    account()
                        .me()
                        .with(|me| me.as_ref().map(|me| format!("You're signed in as {}.", me.email)))
                }}
            </p>
            {ways}
            {failed(shell, move || unread.get(), ask)}
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
            <div>
                <button class="button" type="button" on:click=move |_| sign_out(shell)>
                    "Sign out"
                </button>
            </div>
        </div>
    }
    .into_any()
}

/// `/invite/<code>`, as links and mails have it.
pub struct Invitation;

impl Feature for Invitation {
    fn name(&self) -> &'static str {
        "invite"
    }
    fn label(&self) -> Option<&'static str> {
        None
    }
    fn home(&self) -> Route {
        Route::Invite(Id::new("code").expect("a valid ID"))
    }
}

fn explain(preview: &InvitePreview) -> &'static str {
    match preview.status {
        None => "There is no such invite. Check that you copied all of it.",
        Some(InviteStatus::Active) => "",
        Some(InviteStatus::Revoked) => "This invite was revoked. Ask for a new one.",
        Some(InviteStatus::Expired) => "This invite has expired. Ask for a new one.",
        Some(InviteStatus::Exhausted) => "This invite was already used. Ask for a new one.",
    }
}

impl View for Invitation {
    fn view(&self, shell: Shell, place: Place) -> AnyView {
        let Route::Invite(code) = place.route.get_untracked() else {
            return ().into_any();
        };
        let code = StoredValue::new(code);
        let preview = RwSignal::new(None::<InvitePreview>);
        let problem = RwSignal::new(None::<String>);
        spawn_local(async move {
            let code = code.with_value(ToString::to_string);
            match shell.http().ask(&InspectInvite { code }).await {
                Ok(found) => {
                    let _ = preview.try_set(Some(found));
                }
                Err(failure) => {
                    let _ = problem.try_set(Some(failure.message));
                }
            }
        });
        let accept = move |_| {
            spawn_local(async move {
                let code = code.with_value(ToString::to_string);
                if act(shell, &RedeemInvite { code }).await.is_some() {
                    shell.replace(&Route::Chat);
                }
            });
        };
        let standing = workspace().standing();
        let offer = move || {
            let found = preview.get()?;
            let refused = explain(&found);
            Some(if standing.get() == Standing::Member {
                view! {
                    <p>"You're already in this workspace."</p>
                    <p>
                        <a href="/chat">"Open it"</a>
                    </p>
                }
                .into_any()
            } else if refused.is_empty() {
                view! {
                    {found
                        .restricted_to
                        .map(|address| view! { <p>"It's only for " {address} "."</p> })}
                    <button class="button primary" type="button" on:click=accept>
                        "Join"
                    </button>
                }
                .into_any()
            } else {
                view! { <p class="problem">{refused}</p> }.into_any()
            })
        };
        view! {
            <div class="page">
                <h1>
                    {move || {
                        preview
                            .with(|p| p.as_ref().map(|p| format!("Invitation to {}", p.workspace)))
                            .unwrap_or_else(|| "Invitation".into())
                    }}
                </h1>
                {offer}
                <p class="problem" role="alert">
                    {move || problem.get()}
                </p>
            </div>
        }
        .into_any()
    }
}
