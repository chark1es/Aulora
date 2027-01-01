//! Texts of a card that someone changes: its title, the lines of its checklist,
//! and its description. What was typed stays until it is saved.
use crate::{
    card::{Unsaved, Whole, board_stream},
    tools::{Tool, form},
};
use aulora_api::decode;
use aulora_client_board::{Change, Writing};
use aulora_client_chat::document::{Tick, ticked};
use aulora_web_shell::clear_draft;
use aulora_web_ui::{Show, TextField, composes, focus_when_drawn};
use aulora_web_workspace::document;
use leptos::{ev::KeyboardEvent, html::Textarea, prelude::*, task::spawn_local};
use serde::{Deserialize, Serialize};

/// A line that isn't saved, as a draft of the card. So a refused one is still there after the card
/// or its form was closed, and after somebody else has archived the card and brought it back.
#[derive(Serialize, Deserialize)]
struct Kept {
    /// Which line of which card it is, for [`lost_lines`]: nobody can ask the store for that.
    #[serde(default)]
    at: String,
    base: String,
    text: String,
    /// What was sent, while the form that sent it knew no answer. The server can have it by now,
    /// and then everything else is a change of that, also the text from before.
    #[serde(default)]
    sent: Option<String>,
    /// Why it isn't saved. Nothing while nobody has said that.
    why: Option<String>,
}

/// Where the draft of a line of the checklist is on its card.
pub fn item_slot(item: &str) -> String {
    format!("item:{item}")
}

/// What somebody wrote in a line of the checklist that isn't there any more, so that its form can't
/// open.
#[derive(Clone, PartialEq)]
pub struct Lost {
    pub item: String,
    pub text: String,
}

/// All of those on this card, as this browser has them. `has` says which lines are still there.
pub fn lost_lines(whole: Whole, has: impl Fn(&str) -> bool) -> Vec<Lost> {
    let Some(stream) = whole.held(|card| Some(board_stream(&card.board))) else {
        return vec![];
    };
    let Some(local) = whole.open.shell.local() else {
        return vec![];
    };
    let found = local.with(|store| store.drafts(&stream));
    let texts = found.map(|found| found.texts).unwrap_or_default();
    let own = whole.id.with_value(|id| format!("{id}/{}", item_slot("")));
    let lost = |text: &String| {
        let kept = decode::<Kept>(text.as_bytes())?;
        let item = kept.at.strip_prefix(&own)?.to_owned();
        let has_words = kept.text != kept.base && !kept.text.trim().is_empty();
        (has_words && !has(&item)).then_some(Lost {
            item,
            text: kept.text,
        })
    };
    texts.iter().filter_map(lost).collect()
}

/// Nobody needs it any more.
pub fn forget_line(whole: Whole, item: &str) {
    let stream = untrack(|| whole.held(|card| Some(board_stream(&card.board))));
    if let Some((stream, local)) = stream.zip(whole.open.shell.local()) {
        let slot = whole
            .id
            .with_value(|id| format!("{id}/{}", item_slot(item)));
        local.with(|store| clear_draft(store, &stream, &slot));
    }
}

const EARLIER: &str = "You began this change earlier. It isn't saved yet.";

/// The server takes the blanks around a line away.
fn is_line(there: Option<&String>, own: &str) -> bool {
    there.is_some_and(|there| there.trim() == own.trim())
}

/// One line to change, in place of what it shows. `now` is the text as the card shows it, or `None`
/// if it is gone. A change that is on its way is in there already, and not in `held`, which is what
/// the server has. `at` is the place of its draft on the card, and what that is about, such as
/// "Title of".
#[component]
pub fn LineForm(
    whole: Whole,
    label: &'static str,
    at: (String, &'static str),
    #[prop(into)] now: Signal<Option<String>>,
    held: Signal<Option<String>>,
    change: Callback<Writing, Change>,
    close: Callback<()>,
) -> impl IntoView {
    let begun = now.get_untracked().unwrap_or_default();
    let writing = StoredValue::new(Writing::new(&begun));
    let text = RwSignal::new(begun);
    let problem = RwSignal::new(None::<String>);
    let base = move || writing.with_value(|writing| writing.base.clone());
    let saving = RwSignal::new(false);
    // What has no answer yet, from here or from a form of this line that was closed meanwhile.
    let sent = RwSignal::new(None::<String>);
    let is_busy = Memo::new(move |_| saving.get() || now.get() != held.get());
    // Something was written after what was saved last.
    let left = RwSignal::new(false);
    let draft = whole.draft(&at.0, at.1, Some("text"));
    let place = whole.id.with_value(|id| format!("{id}/{}", at.0));
    draft.keeps(
        move || {
            // What it began from is another text after each save.
            saving.track();
            let (base, sent, why) = (base(), sent.get(), problem.get());
            let text = text.get();
            if text == base && sent.is_none() {
                return String::new();
            }
            let kept = Kept {
                at: place.clone(),
                base,
                text,
                sent,
                why,
            };
            serde_json::to_string(&kept).unwrap_or_default()
        },
        move |kept| {
            if kept.is_empty() {
                // Another form of the same line was open when the server took it.
                sent.set(None);
                if text.with(|text| *text != base()) {
                    text.set(base());
                    close.run(());
                }
                return;
            }
            let Some(kept) = decode::<Kept>(kept.as_bytes()) else {
                return;
            };
            let there = held.get();
            // It got there before the page or that form was closed.
            let is_in = |own: &String| is_line(there.as_ref(), own);
            let is_saved = kept.sent.as_ref().is_some_and(is_in);
            let is_open = kept.sent.is_some() && !is_saved;
            if is_in(&kept.text) && !is_open {
                return;
            }
            if text.with(|text| *text != base()) {
                // Something newer is in the field.
                let words = kept.text;
                return problem.set(Some(format!(
                    "You wrote “{words}” here earlier, and it wasn't saved."
                )));
            }
            let base = there.filter(|_| is_saved).unwrap_or(kept.base);
            if kept.text != base {
                problem.set(kept.why.or_else(|| Some(EARLIER.into())));
            }
            sent.set(kept.sent.filter(|_| is_open));
            text.set(kept.text.clone());
            writing.set_value(Writing {
                base,
                text: kept.text,
            });
        },
    );
    // Nothing is left of it as a draft either.
    let finish = move || {
        text.set(base());
        sent.set(None);
        draft.clear();
        close.run(());
    };
    // The server has what a closed form sent. That is this person's own, and nobody else's.
    Effect::new(move |_| {
        let (own, there) = (sent.get(), held.get());
        let Some(own) = own.filter(|own| !saving.get() && is_line(there.as_ref(), own)) else {
            return;
        };
        writing.update_value(|writing| writing.accept(&there.unwrap_or_default()));
        problem.set(None);
        if text.with_untracked(|text| text.trim() == own.trim()) {
            finish();
        } else {
            left.set(true);
            sent.set(None);
        }
    });
    let said = move || {
        if is_busy.get() {
            "Saving…"
        } else if left.get() {
            "That is saved. What you wrote since then isn't."
        } else {
            ""
        }
    };
    whole.open.shell.protect(Signal::derive(move || {
        saving.get() || text.with(|text| *text != base())
    }));
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        // One after the other, also after one from a form that is closed. What is typed meanwhile
        // stays in the field.
        if is_busy.get_untracked() {
            return;
        }
        writing.update_value(|writing| writing.text = text.get_untracked());
        problem.set(None);
        left.set(false);
        saving.set(true);
        let mine = writing.get_value();
        sent.set(Some(mine.text.clone()));
        let change = change.run(mine.clone());
        let shell = whole.open.shell;
        let user = shell.user().get_untracked();
        let words = mine.text.clone();
        let forgets = draft.forgets_form(move |kept| {
            decode::<Kept>(kept.as_bytes()).is_some_and(|kept| kept.text == words)
        });
        // Nothing has changed if somebody went back to the old text and the server took no other.
        let gives_up = draft.forgets_form(|kept| {
            decode::<Kept>(kept.as_bytes()).is_some_and(|kept| kept.text == kept.base)
        });
        spawn_local(async move {
            let done = whole.change(change).await;
            if text.is_disposed() {
                // The card is closed, and this with it. The words are still a draft.
                let why = match done {
                    Ok(()) => return forgets(),
                    Err(Unsaved::Refused(why)) => why,
                    Err(Unsaved::Contested) => "Someone else changed it meanwhile.".into(),
                };
                gives_up();
                if shell.user().get_untracked() == user {
                    shell.tell(format!("“{}” wasn't saved. {why}", mine.text));
                }
                return;
            }
            saving.set(false);
            sent.set(None);
            match done {
                Ok(()) if text.with_untracked(|text| *text == mine.text) => {
                    writing.update_value(|writing| writing.accept(&mine.text));
                    finish();
                }
                Ok(()) => {
                    // The server takes blanks around it away.
                    let now = now.get_untracked();
                    let now = now.filter(|now| now.trim() == mine.text.trim());
                    writing.update_value(|writing| writing.accept(&now.unwrap_or(mine.text)));
                    left.set(true);
                }
                Err(Unsaved::Refused(why)) => problem.set(Some(why)),
                Err(Unsaved::Contested) => problem.set(Some(match now.get_untracked() {
                    Some(theirs) => {
                        writing.update_value(|writing| writing.accept(&theirs));
                        format!(
                            "Someone else wrote “{theirs}” meanwhile. Save again to replace it."
                        )
                    }
                    None => "Someone else removed this meanwhile.".into(),
                })),
            }
        });
    };
    view! {
        <form on:submit=save>
            <TextField label value=text />
            <p class="problem" role="alert">
                {move || problem.get().filter(|_| !is_busy.get())}
            </p>
            <p class="hint" role="status">
                {said}
            </p>
            <div class="actions">
                <button class="button primary" type="submit">
                    "Save"
                </button>
                <button class="button" type="button" on:click=move |_| finish()>
                    "Cancel"
                </button>
            </div>
        </form>
    }
}

/// The description, to read and to change. A change that wasn't saved is still
/// there after the page was closed.
#[component]
pub fn Description(whole: Whole) -> impl IntoView {
    // The words in a stored `Writing`.
    let draft = whole.draft("notes", "Description of", Some("text"));
    let writing = RwSignal::new(None::<Writing>);
    let sent = RwSignal::new(None::<String>);
    draft.keeps(
        move || {
            sent.with(|sent| {
                let stored = |own: &Writing| own.stored_over(sent.as_deref());
                writing.with(|own| own.as_ref().map(stored).unwrap_or_default())
            })
        },
        move |left| {
            let Some(left) = Writing::restored(left) else {
                return;
            };
            writing.update(|writing| {
                let typed = writing.as_mut().filter(|own| own.text != own.base);
                if let Some(own) = typed {
                    // They see both before they save it.
                    own.text = format!("{}\n\n{}", left.text, own.text);
                } else {
                    *writing = Some(left);
                }
            });
        },
    );
    let notes = Memo::new(move |_| {
        whole
            .card
            .with(|card| card.as_ref().map(|card| card.notes.clone()))
            .unwrap_or_default()
    });
    let may = Memo::new(move |_| whole.may_edit());
    let is_writing = Memo::new(move |_| writing.with(Option::is_some));
    let node = NodeRef::<Textarea>::new();
    let focused = focus_when_drawn(node);
    let begin = move |_| {
        focused.set_value(true);
        writing.set(Some(Writing::new(&notes.get_untracked())));
    };
    let tick = Callback::new(move |tick: Tick| {
        let base = notes.get_untracked();
        if let Some(text) = ticked(&base, tick) {
            whole.apply(Change::Notes(Writing { base, text }));
        }
    });
    let heading = aulora_web_ui::fresh_id("description");
    view! {
        <section aria-labelledby=heading.clone()>
            <h3 id=heading.clone()>"Description"</h3>
            <Show
                when=move || is_writing.get()
                fallback=move || {
                    view! {
                        <div class="document-text">
                            {move || document(&notes.get(), 3, may.get().then_some(tick))}
                        </div>
                        <Show when=move || notes.with(|notes| notes.trim().is_empty())>
                            <p class="hint">"No description yet."</p>
                        </Show>
                        <Show when=move || may.get()>
                            <button class="button" type="button" on:click=begin>
                                "Edit the description"
                            </button>
                        </Show>
                    }
                }
            >
                {form(
                    whole.open,
                    Tool::Notes {
                        whole,
                        writing,
                        sent,
                        notes,
                        may,
                        node,
                    },
                )}
            </Show>
        </section>
    }
}

/// Loaded with the first change: see `tools.rs`.
#[component]
pub fn NotesForm(
    whole: Whole,
    writing: RwSignal<Option<Writing>>,
    /// What is on its way. It is shown as the card's already, and isn't theirs.
    sent: RwSignal<Option<String>>,
    notes: Memo<String>,
    may: Memo<bool>,
    node: NodeRef<Textarea>,
) -> impl IntoView {
    let problem = RwSignal::new(None::<String>);
    let id = aulora_web_ui::fresh_id("notes");
    let text = move || writing.with(|w| w.as_ref().map(|w| w.text.clone()).unwrap_or_default());
    // Shown as soon as the other one has saved, and not only after a refusal.
    let contested = Memo::new(move |_| {
        writing.with(|w| {
            w.as_ref().is_some_and(|w| {
                notes.with(|now| w.is_contested(now) && sent.with(|s| s.as_ref() != Some(now)))
            })
        })
    });
    let save = move || {
        // One after the other. What is typed meanwhile stays in the field.
        if sent.with_untracked(Option::is_some) {
            return;
        }
        let Some(mine) = writing.get_untracked() else {
            return;
        };
        problem.set(None);
        sent.set(Some(mine.text.clone()));
        spawn_local(async move {
            let done = whole.change(Change::Notes(mine.clone())).await;
            sent.try_set(None);
            if problem.is_disposed() {
                return;
            }
            match done {
                // Someone can have written on meanwhile.
                Ok(()) => writing.update(|writing| {
                    if let Some(now) = writing.take_if(|now| now.text != mine.text) {
                        *writing = Some(Writing {
                            base: mine.text,
                            text: now.text,
                        });
                    } else {
                        *writing = None;
                    }
                }),
                // Theirs stands beside it by now.
                Err(Unsaved::Contested) => {}
                Err(Unsaved::Refused(why)) => problem.set(Some(why)),
            }
        });
    };
    let replace = move |_| {
        writing.update(|writing| {
            if let Some(writing) = writing {
                notes.with_untracked(|now| writing.accept(now));
            }
        });
        save();
    };
    let keys = move |event: KeyboardEvent| {
        if event.key() == "Enter" && (event.ctrl_key() || event.meta_key()) && !composes(&event) {
            event.prevent_default();
            save();
        }
    };
    view! {
        <Show when=move || contested.get()>
            <div class="theirs" role="status">
                <p>"Someone else has changed the description meanwhile. This is theirs:"</p>
                <div class="document-text">{move || document(&notes.get(), 4, None)}</div>
                <div class="actions">
                    <button class="button" type="button" on:click=replace>
                        "Replace it with mine"
                    </button>
                    <button class="button" type="button" on:click=move |_| writing.set(None)>
                        "Take theirs"
                    </button>
                </div>
            </div>
        </Show>
        <form on:submit=move |event| {
            event.prevent_default();
            save();
        }>
            <div class="field">
                <label for=id.clone()>"Description, with Markdown"</label>
                <textarea
                    id=id
                    rows="10"
                    autocomplete="off"
                    node_ref=node
                    prop:value=text
                    on:keydown=keys
                    on:input=move |event| {
                        let text = event_target_value(&event);
                        writing
                            .update(|writing| {
                                if let Some(writing) = writing {
                                    writing.text = text;
                                }
                            });
                    }
                ></textarea>
            </div>
            <Show when=move || !may.get()>
                <p class="problem">"You can't change this card any more. Copy what you need."</p>
            </Show>
            <p class="problem" role="alert">
                {move || problem.get()}
            </p>
            <div class="actions">
                <Show when=move || !contested.get()>
                    <button class="button primary" type="submit">
                        "Save"
                    </button>
                </Show>
                <button class="button" type="button" on:click=move |_| writing.set(None)>
                    "Discard my changes"
                </button>
            </div>
        </form>
    }
}
