use crate::{act, run};
use aulora_api::identity::{RevokeOthers, RevokeSession, Session, Sessions};
use aulora_web_shell::Shell;
use aulora_web_ui::Confirm;
use js_sys::{Array, Date, Intl::DateTimeFormat, Object, Reflect};
use leptos::{prelude::*, task::spawn_local};
use std::{cell::RefCell, collections::BTreeMap};
use wasm_bindgen::JsValue;

/// So long one format is used, in milliseconds. After that the reader can have another
/// language or time zone.
const SAME: f64 = 60_000.0;

thread_local! {
    static FORMAT: RefCell<Option<(f64, DateTimeFormat)>> = const { RefCell::new(None) };
}

/// A moment in the reader's own language and time zone. Making a format takes a browser a
/// millisecond or two, and a list can have thousands of moments.
pub fn moment(at: i64) -> String {
    let now = Date::now();
    let format = FORMAT.with_borrow_mut(|kept| {
        if kept
            .as_ref()
            .is_none_or(|(made, _)| (now - made).abs() > SAME)
        {
            let parts = Object::new();
            for part in ["year", "month", "day", "hour", "minute", "second"] {
                let _ = Reflect::set(&parts, &part.into(), &"numeric".into());
            }
            *kept = Some((now, DateTimeFormat::new(&Array::new(), &parts)));
        }
        kept.as_ref().map(|(_, format)| format.format())
    });
    let date = JsValue::from(Date::new(&(at as f64).into()));
    let text = format.and_then(|format| format.call1(&JsValue::UNDEFINED, &date).ok());
    text.and_then(|text| text.as_string()).unwrap_or_default()
}

/// Ends this session and deletes what the browser kept for it.
pub fn sign_out(shell: Shell) {
    spawn_local(shell.sign_out());
}

/// `{}` for the routes that take nothing.
pub(crate) static NOTHING: BTreeMap<(), ()> = BTreeMap::new();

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
