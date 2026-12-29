//! Commands from a view. Some want a recent proof that it's really this
//! person, and then the server says so. This asks for it and tries again.
use aulora_api::{
    Code, Command, EPOCH_MS, Failure, Id,
    identity::{Confirm, GetMe, Me, path},
};
use aulora_web_client::{Order, new_id};
use aulora_web_shell::{Part, Shell, on_first_use};
use aulora_web_ui::{Dialog, TextField, follow, set_back};
use futures_channel::oneshot;
use leptos::{prelude::*, task::spawn_local};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{cell::Cell, time::Duration};

/// The page's one dialog for a proof.
#[derive(Clone, Copy)]
struct Prover {
    /// Draws [`proof`]. Few visits need it.
    part: Part,
    open: RwSignal<bool>,
    /// Tells whoever waits. Dropping it means no.
    waiting: StoredValue<Option<oneshot::Sender<()>>, LocalStorage>,
}

thread_local! {
    static PROVER: Cell<Option<Prover>> = const { Cell::new(None) };
}

pub(crate) fn begin(shell: Shell, part: Part) {
    let prover = Prover {
        part,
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
    follow(move || account.get(), move || prover.open.set(false));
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

const UNREADABLE: &str = "The answer couldn't be read. Try again.";

/// A stream brings what came of a command right after its answer.
const ARRIVED: Duration = Duration::from_secs(1);

thread_local! {
    /// How many commands wait for their answer.
    static UNDER_WAY: Cell<u32> = const { Cell::new(0) };
}

/// The browser has changed a box or a choice with the click. If somebody else has set it back
/// before this page heard of it, all is as before the click, and nothing else would draw it.
/// The last of several commands does this, or a box would jump back while its own is under way.
fn redraw_soon() {
    let redraw = || {
        if UNDER_WAY.get() == 0 {
            set_back();
        }
    };
    set_timeout(redraw, ARRIVED);
}

/// Every command goes through here, whatever its type is, so that the client
/// has this code once.
async fn act_as(shell: Shell, order: Order, args: Value) -> Option<Value> {
    let live = shell.live();
    let user = shell.user().get_untracked();
    UNDER_WAY.set(UNDER_WAY.get() + 1);
    let answer = with_proof(|| live.send(new_id(), order, args.clone())).await;
    UNDER_WAY.set(UNDER_WAY.get() - 1);
    match answer {
        Ok(output) => {
            redraw_soon();
            Some(output)
        }
        Err(failure) => {
            set_back();
            // The page says by itself that nobody is signed in any more, and whoever is here now
            // didn't want this.
            let same = shell.user().get_untracked() == user;
            if same && failure.code != Code::SignInRequired {
                shell.tell(failure.message);
            }
            None
        }
    }
}

/// A command for something outside of Aulora, such as a comment on GitHub. Store it before it
/// leaves: if the page is closed before its answer comes, the next page runs the same one, and the
/// server does it only once.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Once {
    pub op: Id,
    /// When somebody wanted it, by the server's clock.
    at: i64,
    name: String,
    args: Value,
}

/// What came of a [`Once`].
pub enum End {
    Done(Value),
    /// The server did nothing, and says why.
    Refused(String),
    /// Nobody can say it now. Run the same one again.
    Unclear,
}

impl Once {
    pub fn new<C: Command>(shell: Shell, command: &C) -> Self {
        // It is stored by its name, and nobody hears of its size then.
        const { assert!(!C::LARGE) };
        Self {
            op: new_id(),
            at: shell.live().server_time(),
            name: C::NAME.into(),
            args: serde_json::to_value(command).unwrap_or_default(),
        }
    }

    /// The server may have forgotten what became of it. Then it could be done twice, so somebody
    /// has to look.
    pub fn is_old(&self, shell: Shell) -> bool {
        shell.live().server_time() - self.at > EPOCH_MS / 2
    }

    /// Without a connection it waits for one.
    pub async fn run(&self, shell: Shell) -> End {
        let live = shell.live();
        let answer = live.send_stored(self.op.clone(), &self.name, self.args.clone());
        match answer.await {
            Ok(output) => End::Done(output),
            Err(failure) => match failure.code {
                Code::Unavailable | Code::SignInRequired => End::Unclear,
                _ => End::Refused(failure.message),
            },
        }
    }
}

fn run_as(shell: Shell, order: Order, args: Value, done: Box<dyn FnOnce(&Value)>) {
    spawn_local(async move {
        if let Some(output) = act_as(shell, order, args).await {
            done(&output);
        }
    });
}

fn read<C: Command>(shell: Shell, output: &Value) -> Option<C::Output> {
    let output = aulora_api::read::<C::Output>(output);
    if output.is_none() {
        shell.tell(UNREADABLE);
    }
    output
}

/// Runs a command and shows why, if it is refused. Without the page's
/// connection it waits for one.
pub async fn act<C: Command>(shell: Shell, command: &C) -> Option<C::Output> {
    let args = serde_json::to_value(command).unwrap_or_default();
    let output = act_as(shell, Order::of::<C>(), args).await?;
    read::<C>(shell, &output)
}

/// For a click: runs the command, then `done` with its output.
pub fn run<C: Command>(shell: Shell, command: C, done: impl FnOnce(C::Output) + 'static) {
    let args = serde_json::to_value(&command).unwrap_or_default();
    let done = move |output: &Value| {
        if let Some(output) = read::<C>(shell, output) {
            done(output);
        }
    };
    run_as(shell, Order::of::<C>(), args, Box::new(done));
}

/// Deletes the account. Whatever comes of it, the shell clears this browser if the account is
/// or may be gone.
pub(crate) fn delete_account(shell: Shell) {
    spawn_local(async move {
        if let Err(failure) = with_proof(|| shell.delete_account()).await
            && failure.code != Code::SignInRequired
        {
            shell.tell(failure.message);
        }
    });
}

/// Above every view: nothing until the server wants a proof for the first time. If the dialog
/// can't be loaded, whatever waits for the proof is refused as if somebody had closed it, and the
/// next click tries again.
pub(crate) fn above(shell: Shell) -> AnyView {
    let prover = PROVER.get().expect("begin ran first");
    on_first_use(shell, prover.part, vec![prover.open], Box::new(|| {}))
}

/// The dialog. Only for the part.
pub fn proof(shell: Shell) -> AnyView {
    view! { <Prove shell /> }.into_any()
}

#[component]
fn Prove(shell: Shell) -> impl IntoView {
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
