//! Emojis outside of the picker: which ones someone used last, and `:codes:` in a
//! text. The list of all emojis is in a part of its own, with the picker. Nothing
//! here may name what needs the list, or it moves into the first screen.
use aulora_client_chat::{Token, text::prose};
use aulora_client_emoji::{Recent, Tone, recent::SETTING, shortcode};
use aulora_web_shell::{Part, Shared, Shell, piece};
use leptos::{prelude::*, task::spawn_local};
use std::cell::Cell;

/// What is loaded when somebody needs it.
#[derive(Clone, Copy)]
pub struct EmojiParts {
    /// Draws [`emoji_picker`](crate::emoji_picker).
    pub picker: Part,
    /// Runs [`emoji_list`](crate::emoji_list).
    pub list: Part,
}

/// Emojis for an unfinished code, at most so many, each with its whole code.
type Suggest = fn(&str, usize, Option<Tone>) -> Vec<(String, String)>;
/// The text after a colon that ends a code, and the caret.
type Closed = fn(&str, usize, Option<Tone>) -> Option<(String, usize)>;

/// What the list can do once it is here.
#[derive(Clone, Copy)]
pub(crate) struct List {
    pub suggest: Suggest,
    pub closed: Closed,
    pub spoken: fn(&str) -> String,
}

#[derive(Clone, Copy)]
pub struct Emojis {
    shell: Shell,
    parts: EmojiParts,
    pub(crate) list: Shared<Option<List>>,
    asked: Shared<bool>,
}

thread_local! {
    static EMOJIS: Cell<Option<Emojis>> = const { Cell::new(None) };
}

pub fn emojis() -> Emojis {
    EMOJIS.get().expect("begin ran first")
}

pub(crate) fn begin(shell: Shell, parts: EmojiParts) {
    EMOJIS.set(Some(Emojis {
        shell,
        parts,
        list: Shared::new(None),
        asked: Shared::new(false),
    }));
}

impl Emojis {
    /// The last ones and the skin tone of this account, in this browser.
    pub fn recent(&self) -> Recent {
        let text = self.shell.local().and_then(|local| {
            let text = local.with(|store| store.setting(SETTING));
            text.ok().flatten()
        });
        Recent::from_text(text.as_deref())
    }

    fn change(&self, change: impl FnOnce(&mut Recent)) {
        let Some(local) = self.shell.local() else {
            return;
        };
        let mut recent = self.recent();
        change(&mut recent);
        // It is only a shortcut. The shell says when nothing can be stored.
        let _ = local.with(|store| store.save_setting(SETTING, &recent.to_text()));
    }

    /// Call it for each emoji that someone sends or reacts with.
    pub fn used(&self, emoji: &str) {
        let list = self.list.get_untracked();
        let name = list.map(|list| (list.spoken)(emoji)).unwrap_or_default();
        self.change(|recent| recent.used(emoji, &name));
    }

    pub(crate) fn set_tone(&self, tone: Option<Tone>) {
        self.change(|recent| recent.tone = tone);
    }

    /// Loads the list, if that didn't happen yet.
    pub(crate) fn want(&self) {
        if self.asked.get_untracked() {
            return;
        }
        self.asked.set(true);
        let emojis = *self;
        spawn_local(async move {
            match (emojis.parts.list)().await {
                Some(begin) => {
                    let _ = begin(emojis.shell, None);
                }
                // The next code asks again.
                None => emojis.asked.set(false),
            }
        });
    }

    /// Follows the list, which can come later.
    pub(crate) fn suggest(&self, query: &str, most: usize) -> Vec<(String, String)> {
        let Some(list) = self.list.get() else {
            return vec![];
        };
        (list.suggest)(query, most, self.recent().tone)
    }

    /// Someone has just typed the colon in front of the caret. If it ends a code, this is
    /// where the code begins, and its emoji.
    pub(crate) fn closed(&self, text: &str, caret: usize) -> Option<(usize, String)> {
        let list = self.list.get_untracked()?;
        let before = text.get(..caret)?;
        let start = before.strip_suffix(':')?.rfind(':')?;
        if !is_told(before, start) {
            return None;
        }
        let (done, after) = (list.closed)(before, caret, self.recent().tone)?;
        Some((start, done.get(start..after)?.to_owned()))
    }
}

/// Whether the colon at `start` can begin an emoji. In code, quotes and links none does,
/// and neither in code that someone hasn't ended yet.
fn is_told(before: &str, start: usize) -> bool {
    let told = prose(before);
    told.as_bytes().get(start) == Some(&b':') && !told[..start].contains('`')
}

/// An unfinished `:smi` in front of the caret.
pub(crate) fn code(text: &str, caret: usize) -> Option<Token> {
    let shortcode::Token { start, query } = shortcode::token(text, caret)?;
    // Enter after `:-P` sends the face as it is.
    let face = query.starts_with('-') && query != "-1";
    (is_told(&text[..caret], start) && !face).then_some(Token {
        mark: ':',
        start,
        query,
    })
}

/// What the picker gets, through the context.
#[derive(Clone, Copy)]
pub(crate) struct Wish {
    pub open: RwSignal<bool>,
    pub choose: Callback<String>,
}

/// A dialog with every emoji. It counts the chosen one as used.
#[component]
pub fn EmojiPicker(open: RwSignal<bool>, on_choose: Callback<String>) -> impl IntoView {
    let Emojis { shell, parts, .. } = emojis();
    let wanted = Memo::new(move |before: Option<&bool>| before == Some(&true) || open.get());
    move || {
        wanted.get().then(|| {
            // In here, because a view can have more than one picker.
            provide_context(Wish {
                open,
                choose: on_choose,
            });
            piece(shell, parts.picker, "told")
        })
    }
}
