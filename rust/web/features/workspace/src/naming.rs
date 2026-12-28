//! Names to choose from while someone writes `@` or `#`.
use aulora_client_chat::{
    Names, Token,
    mentions::{by_name, complete, suggest, token},
    text::{from_utf16, to_utf16},
};
use aulora_web_ui::{Assist, Show, fresh_id};
use leptos::{ev::KeyboardEvent, html::Textarea, prelude::*};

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
            let all = known.with(|names| choices(names, token.mark));
            let best = suggest(&token.query, all.iter().map(|c| c.0.as_str()), SUGGESTIONS);
            best.into_iter()
                .map(|at| all[at].clone())
                .collect::<Vec<_>>()
        });
        Self {
            text,
            node,
            wanted,
            open,
            found,
            chosen: RwSignal::new(0),
            list: StoredValue::new(fresh_id("names")),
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
        let (text, caret) = self
            .text
            .with_untracked(|text| complete(text, caret.min(text.len()), &token, &name));
        let caret = u32::try_from(to_utf16(&text, caret)).unwrap_or(u32::MAX);
        self.close();
        if let Some(area) = self.node.get_untracked() {
            area.set_value(&text);
            let _ = area.focus();
            let _ = area.set_selection_range(caret, caret);
        }
        self.text.set(text);
    }

    fn caret(&self, units: u32) {
        let next = self.text.with_untracked(|text| {
            let caret = from_utf16(text, units as usize);
            token(text, caret).map(|token| (token, caret))
        });
        if self.open.with_untracked(|open| *open != next) {
            if let Some((token, _)) = &next {
                self.wanted.run(token.clone());
            }
            self.chosen.set(0);
            self.open.set(next);
        }
    }

    fn key(&self, event: &KeyboardEvent) -> bool {
        let count = self.found.with_untracked(Vec::len);
        if count == 0 || event.is_composing() {
            return false;
        }
        match event.key().as_str() {
            "ArrowDown" => self.chosen.update(|at| *at = (*at + 1) % count),
            "ArrowUp" => self.chosen.update(|at| *at = (*at + count - 1) % count),
            "Enter" | "Tab" if !event.shift_key() => self.accept(self.chosen.get_untracked()),
            "Escape" => self.close(),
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
