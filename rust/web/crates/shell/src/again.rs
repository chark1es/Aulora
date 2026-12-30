//! Views whose access has ended, and may come back.
//!
//! The server ends a stream for good when somebody loses the right to read it, and says nothing in
//! it when they get it back. A view can stay in the page for long after that. So whoever follows
//! a stream in a view asks here to hear when it is worth another try.
use crate::{Place, Shell};
use aulora_web_client::{Link, StreamUpdate, Subscription};
use aulora_web_ui::Show;
use leptos::prelude::*;
use std::{rc::Rc, time::Duration};

/// The first pause between two tries. Each one after that is twice as long.
const FIRST: Duration = Duration::from_secs(5);
/// How often it grows: to a bit more than five minutes.
const MOST: u32 = 6;

#[derive(Clone, Copy)]
struct Again {
    ask: StoredValue<Rc<dyn Fn()>, LocalStorage>,
    tries: StoredValue<u32>,
    /// Another one whenever something has changed, so that an old pause ends nothing.
    turn: StoredValue<u32>,
}

/// Follows a stream for as long as its view lives, also after the server has ended it: see
/// [`again`]. `hear` gets a snapshot each time that it begins. After
/// [`StreamUpdate::Closed`] show nothing of it any more, and with the next snapshot all of it.
pub fn follow_stream(
    shell: Shell,
    stream: impl Into<String>,
    may: impl Fn() -> bool + 'static,
    hear: impl Fn(&StreamUpdate) + 'static,
) {
    let stream: String = stream.into();
    let hear = Rc::new(hear);
    let closed = RwSignal::new(false);
    let held = StoredValue::new_local(None::<Subscription>);
    let ask = move || {
        let hear = hear.clone();
        let new = shell.live().subscribe(&stream, move |update| {
            match update {
                StreamUpdate::Closed(_) => {
                    closed.try_set(true);
                }
                StreamUpdate::Snapshot { .. } if closed.try_get_untracked() == Some(true) => {
                    closed.try_set(false);
                }
                _ => {}
            }
            hear(update);
        });
        held.try_set_value(Some(new));
    };
    ask();
    on_cleanup(move || {
        held.try_set_value(None);
    });
    again(move || closed.get(), may, ask);
}

/// Runs `ask` when a view that is closed can be open again: as soon as `may` or anything that it
/// reads changes, and when the view is on screen again. Not every right can be seen here, such as
/// that to a private board or to one file. So it also tries by itself while the view is on
/// screen, with longer and longer pauses.
///
/// `may` is what this page knows of the right. Without it nobody asks. `ask` subscribes anew. The
/// view stays as it is until the server answers: `closed` may only become false with what the
/// server sends then, and not with the question. Call this once, in the view.
pub fn again(
    closed: impl Fn() -> bool + Send + Sync + 'static,
    may: impl Fn() -> bool + 'static,
    ask: impl Fn() + 'static,
) {
    // What belongs to no view is always there.
    let visible = use_context::<Place>().map(|place| place.visible);
    let ask: Rc<dyn Fn()> = Rc::new(ask);
    let own = Again {
        ask: StoredValue::new_local(ask),
        tries: StoredValue::new(0),
        turn: StoredValue::new(0),
    };
    let closed = Memo::new(move |_| closed());
    Effect::new(move |before: Option<bool>| {
        // All of them are read each time, or a change of one would go unheard.
        let is_closed = closed.get();
        let (may, seen) = (may(), visible.is_none_or(|visible| visible.get()));
        let turn = own.turn.get_value().wrapping_add(1);
        own.turn.set_value(turn);
        own.tries.set_value(0);
        if is_closed && may && seen {
            // Right after it was closed, what this page knows of the right can be older than that.
            if before == Some(true) {
                own.try_now();
            }
            own.wait(turn);
        }
        is_closed
    });
}

/// Why something couldn't be read, with a button that asks for it again. Nothing while all is
/// well. For as long as that stands there it is also asked for as in [`again`]: with longer and
/// longer pauses, and at once with the next connection.
///
/// `why` has to stay until the next answer, also while that is on its way.
pub fn failed(
    shell: Shell,
    why: impl Fn() -> Option<String> + Send + Sync + 'static,
    ask: impl Fn() + Send + Sync + 'static,
) -> AnyView {
    // Once for all of its uses.
    ask_again(shell, Signal::derive(why), Callback::new(move |()| ask()))
}

fn ask_again(shell: Shell, why: Signal<Option<String>>, ask: Callback<()>) -> AnyView {
    let link = shell.link();
    let online = move || link.get() == Link::Online;
    let is_failed = move || why.with(Option::is_some);
    again(is_failed, online, move || ask.run(()));
    view! {
        <p class="problem" role="alert">
            {move || why.get()}
        </p>
        <Show when=is_failed>
            <p>
                <button class="button" type="button" on:click=move |_| ask.run(())>
                    "Try again"
                </button>
            </p>
        </Show>
    }
    .into_any()
}

impl Again {
    fn try_now(self) {
        // Taken out, because it runs code that can use the store.
        if let Some(ask) = self.ask.try_get_value() {
            untrack(|| ask());
        }
    }

    fn wait(self, turn: u32) {
        let tries = self.tries.get_value();
        self.tries.set_value((tries + 1).min(MOST));
        set_timeout(
            move || {
                // Something has changed since, or the view is gone.
                if self.turn.try_get_value() != Some(turn) {
                    return;
                }
                // Nobody waits for it in a page in the background.
                if !document().hidden() {
                    self.try_now();
                }
                // The answer can have come at once.
                if self.turn.try_get_value() == Some(turn) {
                    self.wait(turn);
                }
            },
            FIRST * 2_u32.pow(tries),
        );
    }
}
