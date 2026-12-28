//! Commands from a view. Some want a recent proof that it's really this
//! person, and then the server says so. This asks for it and tries again.
use aulora_api::{
    Code, Command, Failure,
    identity::{Confirm, GetMe, Me, path},
};
use aulora_web_shell::Shell;
use aulora_web_ui::{Dialog, TextField};
use futures_channel::oneshot;
use leptos::{prelude::*, task::spawn_local};
use std::cell::Cell;

/// The page's one dialog for a proof.
#[derive(Clone, Copy)]
struct Prover {
    open: RwSignal<bool>,
    /// Tells whoever waits. Dropping it means no.
    waiting: StoredValue<Option<oneshot::Sender<()>>, LocalStorage>,
}

thread_local! {
    static PROVER: Cell<Option<Prover>> = const { Cell::new(None) };
}

pub(crate) fn begin(shell: Shell) {
    let prover = Prover {
        open: RwSignal::new(false),
        waiting: StoredValue::new_local(None),
    };
    PROVER.set(Some(prover));
    Effect::new(move |_| {
        if !prover.open.get() {
            // Closed without a proof, or after one was used.
            prover.waiting.set_value(None);
        }
    });
    // What waits for a proof was wanted by this account, and not by the next.
    let account = shell.account();
    let account = Memo::new(move |_| account.get());
    Effect::new(move |_| {
        account.track();
        prover.open.set(false);
    });
}

/// Whether the reader has proven again who they are.
async fn proven() -> bool {
    let Some(prover) = PROVER.get() else {
        return false;
    };
    let (send, proven) = oneshot::channel();
    prover.waiting.set_value(Some(send));
    prover.open.set(true);
    proven.await.is_ok()
}

/// Runs `attempt`, and once more after a proof if the server wants one.
pub async fn with_proof<T, F>(attempt: impl Fn() -> F) -> Result<T, Failure>
where
    F: Future<Output = Result<T, Failure>>,
{
    match attempt().await {
        Err(failure) if failure.code == Code::ConfirmRequired => {
            if proven().await {
                attempt().await
            } else {
                Err(failure)
            }
        }
        done => done,
    }
}

/// Runs a command and shows why, if it is refused. Without the page's
/// connection it waits for one.
pub async fn act<C: Command>(shell: Shell, command: &C) -> Option<C::Output> {
    let live = shell.live();
    match with_proof(|| live.run(command)).await {
        Ok(output) => Some(output),
        Err(failure) => {
            // The page says by itself that nobody is signed in any more.
            if failure.code != Code::SignInRequired {
                shell.tell(failure.message);
            }
            None
        }
    }
}

/// For a click: runs the command, then `done` with its output.
pub fn run<C: Command>(shell: Shell, command: C, done: impl FnOnce(C::Output) + 'static) {
    spawn_local(async move {
        if let Some(output) = act(shell, &command).await {
            done(output);
        }
    });
}

#[component]
pub(crate) fn Prove(shell: Shell) -> impl IntoView {
    let prover = PROVER.get().expect("begin ran first");
    let me = RwSignal::new(None::<Me>);
    let (secret, problem) = (RwSignal::new(String::new()), RwSignal::new(None::<String>));
    Effect::new(move |_| {
        if !prover.open.get() {
            return;
        }
        secret.set(String::new());
        problem.set(None);
        spawn_local(async move {
            match shell.http().ask(&GetMe {}).await {
                Ok(found) => {
                    let _ = me.try_set(Some(found));
                }
                Err(failure) => {
                    let _ = problem.try_set(Some(failure.message));
                }
            }
        });
    });
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let factor = me.with_untracked(|me| me.as_ref().is_some_and(|me| me.factor));
        let text = secret.get_untracked();
        let confirm = if factor {
            Confirm::Code(text.trim().into())
        } else {
            Confirm::Password(text)
        };
        spawn_local(async move {
            let done = shell.http().call::<()>(path::CONFIRM, &confirm).await;
            if problem.is_disposed() {
                // Whoever waits now is someone else.
                return;
            }
            match done {
                Ok(()) => {
                    let waiting = prover.waiting.try_update_value(Option::take).flatten();
                    if let Some(waiting) = waiting {
                        let _ = waiting.send(());
                    }
                    prover.open.set(false);
                }
                Err(failure) => {
                    problem.try_set(Some(failure.message));
                }
            }
        });
    };
    let form = move || {
        let me = me.get()?;
        if !me.factor && !me.has_password {
            let text = "This account has no password and no second factor. Sign out and in again, \
                        then repeat this within ten minutes.";
            return Some(view! { <p>{text}</p> }.into_any());
        }
        let form = view! {
            <form on:submit=submit>
                {if me.factor {
                    view! {
                        <TextField
                            label="Code from your authenticator, or a backup code"
                            autocomplete="one-time-code"
                            value=secret
                        />
                    }
                } else {
                    view! {
                        <TextField
                            label="Password"
                            kind="password"
                            autocomplete="current-password"
                            value=secret
                        />
                    }
                }}
                <button class="button primary" type="submit">
                    "Confirm"
                </button>
            </form>
        };
        Some(form.into_any())
    };
    view! {
        <Dialog open=prover.open title="Confirm that it's you">
            <p>"This changes something important. It stays confirmed for ten minutes."</p>
            {form}
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
        </Dialog>
    }
}
