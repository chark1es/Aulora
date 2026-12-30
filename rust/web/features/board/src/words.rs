//! Texts of a card that someone changes: its title, the lines of its checklist,
//! and its description. What was typed stays until it is saved.
use crate::{
    card::{Unsaved, Whole},
    tools::{Tool, form},
};
use aulora_client_board::{Change, Writing};
use aulora_client_chat::document::{Tick, ticked};
use aulora_web_ui::{Show, TextField, composes, focus_when_drawn};
use aulora_web_workspace::document;
use leptos::{ev::KeyboardEvent, html::Textarea, prelude::*, task::spawn_local};

/// One line to change, in place of what it shows. `now` is the text as it is
/// saved, or `None` if it is gone.
#[component]
pub fn LineForm(
    whole: Whole,
    label: &'static str,
    #[prop(into)] now: Signal<Option<String>>,
    change: Callback<Writing, Change>,
    close: Callback<()>,
) -> impl IntoView {
    let begun = now.get_untracked().unwrap_or_default();
    let writing = StoredValue::new(Writing::new(&begun));
    let text = RwSignal::new(begun);
    let problem = RwSignal::new(None::<String>);
    let base = move || writing.with_value(|writing| writing.base.clone());
    let saving = RwSignal::new(false);
    // Something was written after what was saved last.
    let left = RwSignal::new(false);
    let said = move || {
        if saving.get() {
            "Saving…"
        } else if left.get() {
            "That is saved. What you wrote since then isn't."
        } else {
            ""
        }
    };
    whole
        .open
        .shell
        .protect(Signal::derive(move || text.with(|text| *text != base())));
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        // One after the other. What is typed meanwhile stays in the field.
        if saving.get_untracked() {
            return;
        }
        writing.update_value(|writing| writing.text = text.get_untracked());
        problem.set(None);
        left.set(false);
        saving.set(true);
        let mine = writing.get_value();
        let change = change.run(mine.clone());
        let shell = whole.open.shell;
        let user = shell.user().get_untracked();
        spawn_local(async move {
            let done = whole.change(change).await;
            if text.is_disposed() {
                // The card is closed, and this with it. Nobody else reads it.
                let why = match done {
                    Ok(()) => return,
                    Err(Unsaved::Refused(why)) => why,
                    Err(Unsaved::Contested) => "Someone else changed it meanwhile.".into(),
                };
                if shell.user().get_untracked() == user {
                    shell.tell(format!("“{}” wasn't saved. {why}", mine.text));
                }
                return;
            }
            saving.set(false);
            match done {
                Ok(()) if text.with_untracked(|text| *text == mine.text) => close.run(()),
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
                {move || problem.get()}
            </p>
            <p class="hint" role="status">
                {said}
            </p>
            <div class="actions">
                <button class="button primary" type="submit">
                    "Save"
                </button>
                <button class="button" type="button" on:click=move |_| close.run(())>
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
    let writing = RwSignal::new(Writing::restored(&draft.text.get_untracked()));
    let sent = RwSignal::new(None::<String>);
    Effect::new(move |_| {
        let kept = sent.with(|sent| {
            let stored = |own: &Writing| own.stored_over(sent.as_deref());
            writing.with(|own| own.as_ref().map(stored).unwrap_or_default())
        });
        if draft.text.with_untracked(|text| *text != kept) {
            draft.text.set(kept);
        }
    });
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
