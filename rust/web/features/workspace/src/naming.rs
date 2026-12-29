//! What helps someone who writes: names to choose from after `@` or `#`, emojis after
//! `:`, and buttons that write these for them.
use crate::emoji::{code, emojis};
use aulora_client_chat::{
    Names, Token,
    mentions::{by_name, complete, suggest, token},
    text::{apart, fenced, from_utf16, to_utf16},
};
use aulora_client_emoji::shortcode;
use aulora_web_ui::{Assist, Show, composes, fresh_id, once_drawn};
use leptos::{ev::KeyboardEvent, html::Textarea, prelude::*};
use std::ops::Range;
use wasm_bindgen::JsCast;
use web_sys::{HtmlDocument, HtmlTextAreaElement};

const SUGGESTIONS: usize = 8;

/// What can stand after this mark, in the order of a list.
fn choices(names: &Names, mark: char) -> Vec<(String, String)> {
    let list = |list: &[(aulora_api::Id, String)], kind: &str| -> Vec<(String, String)> {
        list.iter()
            .map(|(_, name)| (name.clone(), kind.to_owned()))
            .collect()
    };
    if mark == '#' {
        return [
            list(&names.channels, "channel"),
            list(&names.categories, "category"),
        ]
        .concat();
    }
    let people = by_name(&names.people).into_iter().map(|(name, count)| {
        let kind = match count {
            1 => "person".into(),
            _ => format!("{count} people with this name"),
        };
        (name, kind)
    });
    let mut all: Vec<_> = people.chain(list(&names.roles, "role")).collect();
    if names.everyone {
        all.push(("everyone".into(), "all who can read this".into()));
        all.push(("here".into(), "all who are online".into()));
    }
    all
}

fn units(text: &str, at: usize) -> u32 {
    u32::try_from(to_utf16(text, at)).unwrap_or(u32::MAX)
}

/// Whether the colon in front of the caret is all that is new.
fn has_new_colon(before: &str, text: &str, caret: usize) -> bool {
    let Some((left, right)) = text.split_at_checked(caret) else {
        return false;
    };
    left.strip_suffix(':').is_some_and(|left| {
        before.len() == left.len() + right.len()
            && before.starts_with(left)
            && before.ends_with(right)
    })
}

/// The suggestions for one field.
#[derive(Clone, Copy)]
pub struct Naming {
    text: RwSignal<String>,
    node: NodeRef<Textarea>,
    /// Hears what is being looked for, and can ask the server for more names.
    wanted: Callback<Token>,
    open: RwSignal<Option<(Token, usize)>>,
    found: Memo<Vec<(String, String)>>,
    chosen: RwSignal<usize>,
    list: StoredValue<String>,
    /// What Escape closed. The key's own end would open it again.
    refused: StoredValue<Option<(Token, usize)>>,
    /// The text as it was when the caret was last heard of.
    before: StoredValue<String>,
}

impl Naming {
    pub fn new(
        text: RwSignal<String>,
        node: NodeRef<Textarea>,
        known: Signal<Names>,
        wanted: Callback<Token>,
    ) -> Self {
        let open = RwSignal::new(None::<(Token, usize)>);
        let found = Memo::new(move |_| {
            let Some((token, _)) = open.get() else {
                return vec![];
            };
            if token.mark == ':' {
                return emojis().suggest(&token.query, SUGGESTIONS);
            }
            let all = known.with(|names| choices(names, token.mark));
            let best = suggest(&token.query, all.iter().map(|c| c.0.as_str()), SUGGESTIONS);
            best.into_iter()
                .map(|at| all[at].clone())
                .collect::<Vec<_>>()
        });
        let chosen = RwSignal::new(0);
        // More names can come while somebody chooses. The choice stays on its name, or Enter would
        // take somebody else from one moment to the next.
        Effect::new(move |before: Option<(Option<(Token, usize)>, Vec<_>)>| {
            let now = (open.get(), found.get());
            if let Some((token, names)) = before
                && token == now.0
                && names != now.1
            {
                let own = names.get(chosen.get_untracked());
                let at = own.and_then(|own| now.1.iter().position(|one| one == own));
                chosen.set(at.unwrap_or(0));
            }
            now
        });
        Self {
            text,
            node,
            wanted,
            open,
            found,
            chosen,
            list: StoredValue::new(fresh_id("names")),
            refused: StoredValue::new(None),
            before: StoredValue::new(String::new()),
        }
    }

    pub fn close(&self) {
        self.open.set(None);
    }

    fn option_id(&self, at: usize) -> String {
        self.list.with_value(|list| format!("{list}-{at}"))
    }

    fn accept(&self, at: usize) {
        let Some((token, caret)) = self.open.get_untracked() else {
            return;
        };
        let Some((name, _)) = self.found.with_untracked(|f| f.get(at).cloned()) else {
            return;
        };
        let (text, caret) = self.text.with_untracked(|text| {
            let caret = caret.min(text.len());
            if token.mark == ':' {
                shortcode::complete(text, token.start, caret, &name)
            } else {
                complete(text, caret, &token, &name)
            }
        });
        if token.mark == ':' {
            emojis().used(&name);
        }
        let caret = units(&text, caret);
        self.close();
        if let Some(area) = self.node.get_untracked() {
            area.set_value(&text);
            let _ = area.focus();
            let _ = area.set_selection_range(caret, caret);
        }
        self.text.set(text);
    }

    /// Types over a part of the text, as if someone had done it: the browser's own undo
    /// takes it back. Not from inside the field's own `input` event.
    fn write(&self, area: &HtmlTextAreaElement, over: Range<usize>, with: &str, caret: usize) {
        let text = area.value();
        let _ = area.focus();
        let _ = area.set_selection_range(units(&text, over.start), units(&text, over.end));
        let page: HtmlDocument = document().unchecked_into();
        let done = page.exec_command_with_show_ui_and_value("insertText", false, with);
        if !matches!(done, Ok(true)) {
            let text = [&text[..over.start], with, &text[over.end..]].concat();
            area.set_value(&text);
            self.text.set(text);
        }
        let caret = units(&area.value(), over.start + caret);
        let _ = area.set_selection_range(caret, caret);
        self.caret(caret);
    }

    /// Lets `make` write something in place of what is selected. It gets the text and the
    /// selection, and returns the caret too.
    fn put(&self, make: impl FnOnce(&str, Range<usize>) -> (String, usize)) {
        let Some(area) = self.node.get_untracked() else {
            return;
        };
        let text = area.value();
        let place = |at: Option<u32>| at.map_or(text.len(), |at| from_utf16(&text, at as usize));
        let start = place(area.selection_start().ok().flatten());
        let end = place(area.selection_end().ok().flatten()).max(start);
        let (with, caret) = make(&text, start..end);
        self.write(&area, start..end, &with, caret);
    }

    /// Writes this where the caret is.
    pub fn insert(&self, piece: &str) {
        self.put(|_, _| (piece.to_owned(), piece.len()));
    }

    /// Writes `@` or `#`, which opens the names.
    pub fn name(&self, mark: char) {
        self.put(|text, over| {
            let with = apart(&text[..over.start], mark);
            let caret = with.len();
            (with, caret)
        });
    }

    /// Puts what is selected into a block of code, or begins one.
    pub fn code(&self) {
        self.put(fenced);
    }

    /// Someone may have just typed the end of a `:code:`.
    fn finish_code(&self, units: u32) {
        let text = self.text.get_untracked();
        let before = self
            .before
            .try_update_value(|before| std::mem::replace(before, text.clone()));
        let caret = from_utf16(&text, units as usize);
        if !before.is_some_and(|before| has_new_colon(&before, &text, caret)) {
            return;
        }
        let Some((start, emoji)) = emojis().closed(&text, caret) else {
            return;
        };
        let naming = *self;
        // The field is still telling of the colon.
        once_drawn(move || {
            let Some(area) = naming.node.try_get_untracked().flatten() else {
                return;
            };
            if area.value() == text {
                naming.write(&area, start..caret, &emoji, emoji.len());
                emojis().used(&emoji);
            }
        });
    }

    fn caret(&self, units: u32) {
        self.finish_code(units);
        let next = self.text.with_untracked(|text| {
            let caret = from_utf16(text, units as usize);
            // First, because a name can have blanks: `@Theo :smi`.
            let token = code(text, caret).or_else(|| token(text, caret));
            token.map(|token| (token, caret))
        });
        if next.is_some() && self.refused.with_value(|refused| *refused == next) {
            return;
        }
        self.refused.set_value(None);
        if self.open.with_untracked(|open| *open != next) {
            if let Some((token, _)) = &next {
                if token.mark == ':' {
                    emojis().want();
                } else {
                    self.wanted.run(token.clone());
                }
            }
            self.chosen.set(0);
            self.open.set(next);
        }
    }

    fn key(&self, event: &KeyboardEvent) -> bool {
        let count = self.found.with_untracked(Vec::len);
        if count == 0 || composes(event) {
            return false;
        }
        match event.key().as_str() {
            "ArrowDown" => self.chosen.update(|at| *at = (*at + 1) % count),
            "ArrowUp" => self.chosen.update(|at| *at = (*at + count - 1) % count),
            "Enter" | "Tab" if !event.shift_key() => self.accept(self.chosen.get_untracked()),
            "Escape" => {
                self.refused.set_value(self.open.get_untracked());
                self.close();
            }
            _ => return false,
        }
        true
    }

    /// For the composer that has the field.
    pub fn assist(&self) -> Assist {
        let naming = *self;
        let any = move || naming.found.with(|found| !found.is_empty());
        Assist {
            key: Callback::new(move |event: KeyboardEvent| naming.key(&event)),
            caret: Callback::new(move |units| naming.caret(units)),
            list: Signal::derive(move || any().then(|| naming.list.get_value())),
            chosen: Signal::derive(move || any().then(|| naming.option_id(naming.chosen.get()))),
        }
    }
}

/// The list itself. It belongs right above the composer.
#[component]
pub fn Suggestions(naming: Naming) -> impl IntoView {
    let found = naming.found;
    let row = move |(at, (name, kind)): (usize, (String, String))| {
        view! {
            <li
                id=naming.option_id(at)
                role="option"
                aria-selected=move || (naming.chosen.get() == at).to_string()
                on:mousedown=move |event| {
                    // The text keeps the focus.
                    event.prevent_default();
                    naming.accept(at);
                }
            >
                {name}
                " "
                <span class="hint">{kind}</span>
            </li>
        }
    };
    view! {
        <Show when=move || found.with(|f| !f.is_empty())>
            <ul class="names" role="listbox" aria-label="Suggestions" id=naming.list.get_value()>
                {move || found.get().into_iter().enumerate().map(row).collect_view()}
            </ul>
        </Show>
    }
}
