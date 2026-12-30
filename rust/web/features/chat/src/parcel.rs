//! Messages that wait for their files. Each has left the field with its files, and later
//! messages go ahead of it. It leaves by itself once every file has arrived and every
//! question about one is answered.
//!
//! They belong to the open channel, also those of a thread, so closing the thread stops
//! nothing. The files are only in the page: before a reload the browser asks. The words are
//! a draft of their own until the message is on its way, and come back into the field.
use crate::{outbox::outbox, parts, room::Room};
use aulora_api::{
    Id, attachments,
    chat::{MAX_ATTACHMENTS, Message, SendMessage},
};
use aulora_web_attachments::{Load, Tray};
use aulora_web_shell::{Draft, piece};
use aulora_web_ui::{For, Show};
use aulora_web_workspace::chat_stream;
use leptos::{html::Textarea, prelude::*, reactive::owner::WeakOwner};
use std::time::Duration;

const LOST: &str = "The files of a message were lost when the page was closed. Its words are \
                    in the field again.";
/// No draft has this revision, so none is cleared.
const NO_DRAFT: (&str, u64) = ("", u64::MAX);

/// What was written, when somebody sent it.
#[derive(Clone)]
pub struct Written {
    /// Without its files.
    pub message: SendMessage,
    /// A reply goes to the channel too.
    pub also: bool,
    pub quoting: Option<Message>,
}

#[derive(Clone, Copy)]
struct Parcel {
    tray: Tray,
    written: StoredValue<Written>,
    /// Why it couldn't leave, although its files are there.
    problem: RwSignal<Option<String>>,
    /// Somebody has just sent it, so a question about a file gets the focus.
    fresh: StoredValue<bool>,
}

/// The words of what waits in one place, in case the page goes.
type Kept = (Option<Id>, Draft);

/// What waits in one channel and its threads.
#[derive(Clone, Copy)]
pub struct Parcels {
    /// Not a strong one, or the channel would keep itself.
    owner: StoredValue<WeakOwner>,
    all: RwSignal<Vec<Parcel>>,
    kept: StoredValue<Vec<Kept>>,
}

/// Where the next message is written.
#[derive(Clone, Copy)]
pub struct Field {
    pub draft: Draft,
    pub node: NodeRef<Textarea>,
    pub tray: RwSignal<Tray>,
    pub quoting: RwSignal<Option<Message>>,
    pub also: RwSignal<bool>,
}

impl Field {
    /// Whether something can be put back into it.
    pub fn is_empty(self) -> Memo<bool> {
        Memo::new(move |_| {
            self.draft.text.with(|text| text.trim().is_empty()) && self.tray.get().is_empty()
        })
    }
}

impl Parcels {
    pub fn new() -> Self {
        let owner = Owner::current().expect("a view that is being built");
        Self {
            owner: StoredValue::new(owner.downgrade()),
            all: RwSignal::new(vec![]),
            kept: StoredValue::new(vec![]),
        }
    }

    /// Runs something whose signals live as long as the channel is open.
    fn within<T>(&self, work: impl FnOnce() -> T) -> T {
        let owner = self.owner.with_value(WeakOwner::upgrade);
        owner.expect("the channel is open").with(work)
    }

    /// For the next message. It can outlive a thread's own view.
    pub fn tray(&self, room: Room) -> Tray {
        self.within(|| {
            let place = attachments::Place::Channel(room.id());
            Tray::new(place, MAX_ATTACHMENTS, None)
        })
    }

    /// The draft that keeps the words, and what an earlier page left in it.
    fn kept(&self, room: Room, thread: Option<&Id>) -> (Draft, Option<String>) {
        let known = self.kept.with_value(|kept| {
            let own = kept.iter().find(|(of, _)| of.as_ref() == thread);
            own.map(|(_, draft)| *draft)
        });
        if let Some(draft) = known {
            return (draft, None);
        }
        let place = thread.map(ToString::to_string).unwrap_or_default();
        let draft = self.within(|| {
            let stream = chat_stream(&room.id());
            Draft::new(room.shell, stream, format!("{place}:files"))
        });
        self.kept
            .update_value(|kept| kept.push((thread.cloned(), draft)));
        let left = draft.text.get_untracked();
        (draft, Some(left).filter(|left| !left.is_empty()))
    }

    /// Puts back what an earlier page had to leave behind, also if this browser says late that
    /// there is something.
    pub fn restore(&self, room: Room, thread: Option<Id>, draft: Draft) {
        let (kept, left) = self.kept(room, thread.as_ref());
        let back = move |left: &str| {
            draft.text.update(|text| {
                if !text.trim().is_empty() {
                    text.push_str("\n\n");
                }
                text.push_str(left);
            });
            room.shell.tell(LOST);
        };
        if let Some(left) = left {
            back(&left);
            kept.text.set(String::new());
        }
        let parcels = *self;
        Effect::new(move |_| {
            let there = kept.text.get();
            let words = untrack(|| parcels.words(thread.as_ref()));
            let left = there.strip_suffix(words.as_str()).unwrap_or_default();
            let left = left.trim_end().to_owned();
            if !left.is_empty() {
                kept.text.set(words);
                untrack(|| back(&left));
            }
        });
    }

    /// What waits here.
    fn words(&self, thread: Option<&Id>) -> String {
        let words: Vec<String> = self.all.with_untracked(|all| {
            let bodies = all.iter().map(|one| {
                one.written.with_value(|written| {
                    let own = written.message.thread.as_ref() == thread;
                    own.then(|| written.message.body.clone())
                })
            });
            bodies.flatten().filter(|body| !body.is_empty()).collect()
        });
        words.join("\n\n")
    }

    fn keep(&self, room: Room, thread: Option<&Id>) {
        self.kept(room, thread).0.text.set(self.words(thread));
    }

    /// Takes a message whose files aren't all there. The tray goes along.
    pub fn wait(&self, room: Room, tray: Tray, written: Written) {
        let thread = written.message.thread.clone();
        let parcel = tray.within(|| Parcel {
            tray,
            written: StoredValue::new(written),
            problem: RwSignal::new(None),
            fresh: StoredValue::new(true),
        });
        let parcels = *self;
        self.all.update(|all| all.push(parcel));
        self.keep(room, thread.as_ref());
        tray.within(|| {
            Effect::new(move |_| {
                if let Load::Ready(files) = tray.load() {
                    untrack(|| parcels.leave(room, parcel, files));
                }
            });
        });
    }

    fn is_waiting(&self, parcel: &Parcel) -> bool {
        self.all
            .with_untracked(|all| all.iter().any(|one| one.is(parcel)))
    }

    /// Every file is there. Nothing leaves if somebody has taken the message back: its tray is in
    /// the field again then, and still tells of its files here.
    fn leave(&self, room: Room, parcel: Parcel, files: Vec<Id>) {
        if !self.is_waiting(&parcel) {
            return;
        }
        let Written { message, also, .. } = parcel.written.get_value();
        if message.body.is_empty() && files.is_empty() {
            // Somebody has removed all of its files.
            self.take(room, parcel);
            parcel.end();
            return;
        }
        let message = SendMessage {
            attachments: files,
            ..message
        };
        match outbox().send(message, also, NO_DRAFT) {
            Ok(()) => {
                self.take(room, parcel);
                parcel.end();
            }
            Err(problem) => parcel.problem.set(Some(problem)),
        }
    }

    fn take(&self, room: Room, parcel: Parcel) {
        let thread = parcel.written.with_value(|w| w.message.thread.clone());
        self.all.update(|all| all.retain(|one| !one.is(&parcel)));
        self.keep(room, thread.as_ref());
    }

    /// Puts it back into the field, which has to be empty.
    fn take_back(&self, room: Room, parcel: Parcel, field: Field) {
        if !self.is_waiting(&parcel) {
            return;
        }
        let Written {
            message,
            also,
            quoting,
        } = parcel.written.get_value();
        self.take(room, parcel);
        let before = field.tray.get_untracked();
        field.tray.set(parcel.tray);
        later(move || before.end());
        field.draft.text.set(message.body);
        field.quoting.set(quoting);
        field.also.set(also);
        room.shell
            .say("The message isn't sent. It is in the field again.");
        if let Some(area) = field.node.get_untracked() {
            let _ = area.focus();
        }
    }
}

/// Once the page shows nothing of it any more.
fn later(work: impl FnOnce() + 'static) {
    set_timeout(work, Duration::ZERO);
}

impl Parcel {
    fn is(&self, other: &Self) -> bool {
        self.written == other.written
    }

    /// Whether it goes to this thread, or to the channel itself.
    fn is_in(&self, thread: Option<&Id>) -> bool {
        self.written
            .with_value(|written| written.message.thread.as_ref() == thread)
    }

    fn end(self) {
        later(move || self.tray.end());
    }
}

/// What the part has to draw. It finds this in the context.
#[derive(Clone)]
struct Waits {
    room: Room,
    thread: Option<Id>,
    field: Field,
}

/// What waits in the channel, or in one of its threads. Nothing waits without a file, so what
/// draws it is in the part that draws the files, and that is there by then.
#[component]
pub fn WaitingForFiles(
    room: Room,
    #[prop(optional_no_strip)] thread: Option<Id>,
    field: Field,
) -> impl IntoView {
    let waits = Waits {
        room,
        thread,
        field,
    };
    let own = waits.clone();
    let is_used = Memo::new(move |_| {
        let here = |one: &Parcel| one.is_in(own.thread.as_ref());
        room.parcels.all.with(|all| all.iter().any(here))
    });
    move || {
        is_used.get().then(|| {
            provide_context(waits.clone());
            piece(room.shell, parts().waiting, "waiting")
        })
    }
}

/// Draws that. Only for the part.
pub fn waiting() -> AnyView {
    let Some(waits) = use_context::<Waits>() else {
        return ().into_any();
    };
    let Waits {
        room,
        thread,
        field,
    } = waits;
    view! { <Waiting room thread field /> }.into_any()
}

#[component]
fn Waiting(
    room: Room,
    #[prop(optional_no_strip)] thread: Option<Id>,
    field: Field,
) -> impl IntoView {
    let parcels = room.parcels;
    let own = Memo::new_with_compare(
        move |_| {
            parcels.all.with(|all| {
                let here = |one: &&Parcel| one.is_in(thread.as_ref());
                all.iter().filter(here).copied().collect::<Vec<_>>()
            })
        },
        |before, now| {
            let same = |before: &Vec<Parcel>, now: &Vec<Parcel>| {
                before.len() == now.len() && before.iter().zip(now).all(|(a, b)| a.is(b))
            };
            !before
                .zip(now)
                .is_some_and(|(before, now)| same(before, now))
        },
    );
    let field_is_empty = field.is_empty();
    let row = move |parcel: Parcel| {
        let tray = parcel.tray;
        let body = parcel.written.with_value(|w| w.message.body.clone());
        // Leads to a question when somebody has just sent this, and to the next one after an
        // answer. Not at other times: they can be writing the next message.
        Effect::new(move |before: Option<usize>| {
            let (questions, asked) = (tray.questions(), before.unwrap_or(0));
            let fresh = parcel.fresh.try_update_value(std::mem::take) == Some(true);
            if questions > 0 && (fresh || questions < asked) {
                tray.focus_question();
            } else if questions > asked {
                room.shell
                    .say("A message waits for your answer about one of its files");
            } else if asked > 0 && questions == 0 {
                // Its buttons are gone, and the focus with them.
                if let Some(area) = field.node.get_untracked() {
                    let _ = area.focus();
                }
            }
            questions
        });
        tray.leave.set_value(Some(Callback::new(move |()| {
            if field_is_empty.get_untracked() {
                parcels.take_back(room, parcel, field);
            }
        })));
        let state = move || match tray.load() {
            Load::Asking => "It is sent once you have answered the question about a file.",
            Load::Stuck => "One of the files can't be sent. Try it again, or remove it.",
            Load::Coming => "It is sent as soon as the files have arrived.",
            Load::Ready(_) => "",
        };
        let again = move |_| {
            if let Load::Ready(files) = untrack(|| tray.load()) {
                parcel.problem.set(None);
                parcels.leave(room, parcel, files);
            }
        };
        view! {
            <li class="unsent">
                {(!body.is_empty()).then(|| view! { <p dir="auto">{body}</p> })} {tray.draw()}
                <p class="hint" role="status">
                    {state}
                </p>
                <p class="problem" role="alert">
                    {move || parcel.problem.get()}
                </p>
                <div class="actions">
                    <Show when=move || parcel.problem.with(Option::is_some)>
                        <button class="button" type="button" on:click=again>
                            "Try again"
                        </button>
                    </Show>
                    <Show when=move || field_is_empty.get()>
                        <button
                            class="button"
                            type="button"
                            on:click=move |_| parcels.take_back(room, parcel, field)
                        >
                            "Change it"
                        </button>
                    </Show>
                    <button
                        class="button"
                        type="button"
                        on:click=move |_| {
                            parcels.take(room, parcel);
                            parcel.end();
                        }
                    >
                        "Discard"
                    </button>
                </div>
            </li>
        }
    };
    view! {
        <Show when=move || own.with(|own| !own.is_empty())>
            <ul class="waiting" role="list" aria-label="Waiting for files">
                <For each=move || own.get() key=|parcel| parcel.tray.number() children=row />
            </ul>
        </Show>
    }
}
