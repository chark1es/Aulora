use crate::{act, run};
use aulora_api::identity::{RevokeOthers, RevokeSession, Session, Sessions, path};
use aulora_web_shell::Shell;
use aulora_web_ui::Confirm;
use leptos::{prelude::*, task::spawn_local};

/// A moment in the reader's own language and time zone.
pub fn moment(at: i64) -> String {
    let date = js_sys::Date::new(&(at as f64).into());
    String::from(date.to_locale_string("default", &js_sys::Object::new().into()))
}

/// Ends this session and deletes what the browser kept for it.
pub fn sign_out(shell: Shell) {
    spawn_local(async move {
        let revoke = async { shell.http().call::<()>(path::SIGN_OUT, &NOTHING).await };
        let (cleared, revoked) = shell.sign_out(revoke).await;
        // Both are worth more than a line in a log on a shared computer.
        match (cleared, revoked) {
            (true, Ok(())) => {}
            (false, _) => shell.tell(
                "Aulora couldn't confirm that everything stored in this browser is gone. \
                 On a shared computer, clear this site's data in the browser's settings.",
            ),
            (true, Err(_)) => shell.tell(
                "What was stored here is gone, but the server couldn't be reached. This \
                 browser is still signed in until you sign out again.",
            ),
        }
    });
}

/// `{}` for the routes that take nothing.
pub(crate) const NOTHING: std::collections::BTreeMap<(), ()> = std::collections::BTreeMap::new();

#[component]
pub(crate) fn SessionList(shell: Shell) -> impl IntoView {
    let sessions = RwSignal::new(None::<Vec<Session>>);
    let problem = RwSignal::new(None::<String>);
    let load = move || {
        spawn_local(async move {
            match shell.http().ask(&Sessions {}).await {
                Ok(found) => {
                    problem.try_set(None);
                    sessions.try_set(Some(found));
                }
                Err(failure) => {
                    problem.try_set(Some(failure.message));
                }
            }
        });
    };
    load();
    let leaving = RwSignal::new(false);
    let row = move |session: Session| {
        let name = if session.device.name.is_empty() {
            "Unnamed device".to_owned()
        } else {
            session.device.name.clone()
        };
        let end = format!("End the session of {name}");
        view! {
            <li class="row">
                <div>
                    <strong>{name}</strong>
                    <p class="hint">
                        {session.device.platform.clone()} " · signed in " {moment(session.created_at)}
                        " · last used " {moment(session.seen_at)}
                    </p>
                </div>
                {if session.current {
                    view! { <span class="tag">"This one"</span> }.into_any()
                } else {
                    let id = session.id.clone();
                    view! {
                        <button
                            class="button"
                            type="button"
                            aria-label=end
                            on:click=move |_| {
                                run(shell, RevokeSession { session: id.clone() }, move |()| load());
                            }
                        >
                            "End"
                        </button>
                    }
                        .into_any()
                }}
            </li>
        }
    };
    view! {
        <section aria-labelledby="sessions-title">
            <h2 id="sessions-title">"Where you're signed in"</h2>
            <ul role="list" class="rows">
                {move || sessions.get().unwrap_or_default().into_iter().map(row).collect_view()}
            </ul>
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
            <div class="actions">
                <button
                    class="button"
                    type="button"
                    disabled=move || {
                        sessions.with(|s| s.as_ref().is_none_or(|s| s.len() < 2))
                    }
                    on:click=move |_| {
                        spawn_local(async move {
                            if act(shell, &RevokeOthers {}).await.is_some() {
                                load();
                            }
                        });
                    }
                >
                    "End all others"
                </button>
                <button class="button danger" type="button" on:click=move |_| leaving.set(true)>
                    "Sign out"
                </button>
            </div>
            <Confirm
                open=leaving
                title="Sign out?"
                text="This deletes what Aulora stored in this browser, with drafts and unsent messages."
                action="Sign out"
                on_yes=Callback::new(move |()| sign_out(shell))
            />
        </section>
    }
}
