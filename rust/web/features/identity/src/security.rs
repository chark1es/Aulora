//! The account's own settings: password, second factor and its end.
use crate::{NOTHING, account, act::delete_account, with_proof};
use aulora_api::{
    Failure,
    identity::{BackupCodes, ChangePassword, Enrollment, FactorCode, path},
};
use aulora_web_shell::Shell;
use aulora_web_ui::{Confirm, Show, TextField};
use leptos::{prelude::*, task::spawn_local};
use qrcodegen::{QrCode, QrCodeEcc};

/// Runs a request that the page waits for, and shows why if it is refused.
fn attempt<F>(problem: RwSignal<Option<String>>, request: F)
where
    F: Future<Output = Result<(), Failure>> + 'static,
{
    spawn_local(async move {
        let failure = request.await.err().map(|failure| failure.message);
        problem.try_set(failure);
    });
}

#[component]
fn Problem(problem: RwSignal<Option<String>>) -> impl IntoView {
    view! {
        <p class="problem" role="alert">
            {move || problem.get()}
        </p>
    }
}

#[component]
pub(crate) fn PasswordForm(shell: Shell) -> impl IntoView {
    let (current, next) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let problem = RwSignal::new(None);
    let has = Memo::new(|_| {
        let me = account().me();
        me.with(|me| me.as_ref().is_some_and(|me| me.has_password))
    });
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        attempt(problem, async move {
            let change = ChangePassword {
                current: has.get_untracked().then(|| current.get_untracked()),
                password: next.get_untracked(),
            };
            let http = shell.http();
            with_proof(|| http.call::<()>(path::PASSWORD, &change)).await?;
            current.try_set(String::new());
            next.try_set(String::new());
            account().refresh();
            shell.tell("Your password is changed. Every other device was signed out.");
            Ok(())
        });
    };
    view! {
        <section aria-labelledby="password-title">
            <h2 id="password-title">"Password"</h2>
            <form on:submit=save>
                <Show when=move || has.get()>
                    <TextField
                        label="Current password"
                        kind="password"
                        autocomplete="current-password"
                        value=current
                    />
                </Show>
                <TextField
                    label="New password"
                    kind="password"
                    autocomplete="new-password"
                    value=next
                />
                <button class="button" type="submit">
                    {move || if has.get() { "Change password" } else { "Set a password" }}
                </button>
            </form>
            <Problem problem />
        </section>
    }
}

/// A code as one path of squares, with the quiet border that readers need.
fn drawing(text: &str) -> Option<(i32, String)> {
    const BORDER: i32 = 4;
    let code = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    let mut path = String::new();
    for y in 0..code.size() {
        for x in 0..code.size() {
            if code.get_module(x, y) {
                path.push_str(&format!("M{},{}h1v1h-1z", x + BORDER, y + BORDER));
            }
        }
    }
    Some((code.size() + 2 * BORDER, path))
}

#[component]
fn Enrolling(enrollment: Enrollment) -> impl IntoView {
    let drawing = drawing(&enrollment.uri).map(|(size, path)| {
        view! {
            <svg
                class="qr"
                viewBox=format!("0 0 {size} {size}")
                role="img"
                aria-label="Code for your authenticator app"
            >
                <path d=path></path>
            </svg>
        }
    });
    view! {
        <p>"Scan this with your authenticator app, or type the key into it."</p>
        {drawing}
        <p>
            "Key: " <code>{enrollment.secret}</code>
        </p>
        <p>
            <a href=enrollment.uri>"Open an authenticator on this device"</a>
        </p>
    }
}

#[component]
pub(crate) fn SecondFactor(shell: Shell) -> impl IntoView {
    let problem = RwSignal::new(None);
    let enrollment = StoredValue::new(None::<Enrollment>);
    let enrolling = RwSignal::new(false);
    let code = RwSignal::new(String::new());
    let codes = RwSignal::new(Vec::<String>::new());
    let on = Memo::new(|_| {
        let me = account().me();
        me.with(|me| me.as_ref().map(|me| (me.factor, me.backup_codes_left)))
    });
    let begin = move |_| {
        attempt(problem, async move {
            let http = shell.http();
            let found: Enrollment = with_proof(|| http.call(path::FACTOR_ENROLL, &NOTHING)).await?;
            enrollment.try_set_value(Some(found));
            enrolling.try_set(true);
            Ok(())
        });
    };
    let enable = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let typed = FactorCode {
            code: code.get_untracked().trim().into(),
        };
        attempt(problem, async move {
            let found: BackupCodes = shell.http().call(path::FACTOR_ENABLE, &typed).await?;
            enrollment.try_set_value(None);
            enrolling.try_set(false);
            code.try_set(String::new());
            codes.try_set(found.codes);
            account().refresh();
            Ok(())
        });
    };
    let renew = move |_| {
        attempt(problem, async move {
            let http = shell.http();
            let found: BackupCodes = with_proof(|| http.call(path::FACTOR_CODES, &NOTHING)).await?;
            codes.try_set(found.codes);
            account().refresh();
            Ok(())
        });
    };
    let remove = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let typed = FactorCode {
            code: code.get_untracked().trim().into(),
        };
        attempt(problem, async move {
            shell.http().call::<()>(path::FACTOR_REMOVE, &typed).await?;
            code.try_set(String::new());
            codes.try_set(vec![]);
            account().refresh();
            Ok(())
        });
    };
    let state = move || {
        let (on, left) = on.get()?;
        Some(if on {
            view! {
                <p>{format!("It's on. {left} backup codes are left.")}</p>
                <button class="button" type="button" on:click=renew>
                    "Make new backup codes"
                </button>
                <form class="inline" on:submit=remove>
                    <TextField
                        label="Code, to turn it off"
                        autocomplete="one-time-code"
                        value=code
                    />
                    <button class="button danger" type="submit">
                        "Turn off"
                    </button>
                </form>
            }
            .into_any()
        } else if enrolling.get() {
            view! {
                {enrollment
                    .with_value(|e| {
                        let e = e.as_ref()?;
                        let (secret, uri) = (e.secret.clone(), e.uri.clone());
                        Some(view! { <Enrolling enrollment=Enrollment { secret, uri } /> })
                    })}
                <form class="inline" on:submit=enable>
                    <TextField
                        label="Code from the app"
                        autocomplete="one-time-code"
                        value=code
                    />
                    <button class="button primary" type="submit">
                        "Turn on"
                    </button>
                </form>
            }
            .into_any()
        } else {
            view! {
                <p>"Asks for a code from your phone when you sign in on a new device."</p>
                <button class="button" type="button" on:click=begin>
                    "Set it up"
                </button>
            }
            .into_any()
        })
    };
    view! {
        <section aria-labelledby="factor-title">
            <h2 id="factor-title">"Second factor"</h2>
            {state}
            <Show when=move || codes.with(|c| !c.is_empty())>
                <div role="status">
                    <p>
                        "Keep these backup codes somewhere safe. Each works once, and they aren't shown again."
                    </p>
                    <ul role="list" class="codes" aria-label="Backup codes">
                        {move || {
                            codes
                                .get()
                                .into_iter()
                                .map(|code| view! { <li><code>{code}</code></li> })
                                .collect_view()
                        }}
                    </ul>
                </div>
            </Show>
            <Problem problem />
        </section>
    }
}

#[component]
pub(crate) fn LeaveForGood(shell: Shell) -> impl IntoView {
    let asking = RwSignal::new(false);
    view! {
        <section aria-labelledby="delete-title">
            <h2 id="delete-title">"Delete this account"</h2>
            <button class="button danger" type="button" on:click=move |_| asking.set(true)>
                "Delete account"
            </button>
            <Confirm
                open=asking
                title="Delete your account?"
                text="Your account, sessions and personal settings are gone for good, and so is everything in this browser that you haven't sent. Messages stay in their channels."
                action="Delete account"
                on_yes=Callback::new(move |()| delete_account(shell))
            />
        </section>
    }
}
