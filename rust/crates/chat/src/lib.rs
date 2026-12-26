//! Offline conversations for the native shells. Each Chat belongs to one
//! session. SessionFile is an optional local cache for the mobile previews.

mod search;
pub use search::{Matches, SearchHit, match_ranges, matching_text};
mod session;
pub use session::SessionFile;

pub struct Conversation {
    pub title: &'static str,
    seed: &'static [(&'static str, &'static str)],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub author: &'static str,
    pub body: String,
}

pub const DESIGN: Conversation = Conversation {
    title: "#design-review",
    seed: &[
        (
            "Mira Solen",
            "The new field guide is ready! I used the cover palette for the maps.",
        ),
        (
            "Theo Park",
            "The contour lines are much easier to read now. Can we test the offline maps on the July field trip?",
        ),
        (
            "Eli Rowan",
            "Yes, let’s move the beta up a week. @Nina could you update the roadmap while we’re on the call?",
        ),
        (
            "Nina Vale",
            "Done! July 12 gives us six days to test before we head out.",
        ),
    ],
};
pub const GENERAL: Conversation = Conversation {
    title: "#general",
    seed: &[
        (
            "Nina Vale",
            "The packing list is in Notes. Please add anything we missed.",
        ),
        ("Mira Solen", "I’ll bring spare batteries and a paper map."),
    ],
};
pub const THEO: Conversation = Conversation {
    title: "Theo Park",
    seed: &[
        (
            "Theo Park",
            "Can you check the northern loop on your phone?",
        ),
        ("Eli Rowan", "The switchbacks are a little hard to read."),
        ("Theo Park", "Thanks! I’ll try a heavier line."),
    ],
};
// Keep the original three entries first. Mobile session files and Android
// saved instances use these directory positions.
pub const DIRECTORY: [Conversation; 10] = [
    DESIGN,
    GENERAL,
    THEO,
    Conversation {
        title: "#announcements",
        seed: &[("Nina Vale", "The launch brief is ready to review.")],
    },
    Conversation {
        title: "#engineering",
        seed: &[("Eli Rowan", "The offline build is ready for testing.")],
    },
    Conversation {
        title: "#product",
        seed: &[("Liv Chen", "Let’s check the route sharing milestone.")],
    },
    Conversation {
        title: "#studio-leads",
        seed: &[("Nina Vale", "I’ll bring the launch schedule.")],
    },
    Conversation {
        title: "Mira Solen",
        seed: &[("Mira Solen", "Which cover do you prefer?")],
    },
    Conversation {
        title: "Nina Vale",
        seed: &[("Nina Vale", "I updated the milestones.")],
    },
    Conversation {
        title: "Liv Chen",
        seed: &[("Liv Chen", "I can help with the field test.")],
    },
];
const ME: &str = "Eli Rowan";

/// In split views several editors can target the same history. Callers
/// supply committed text only and keep the native selection in the view.
#[derive(Clone, Default)]
pub struct History {
    messages: Vec<Message>,
    /// The leading sample rows, which nobody can edit. Every later row was
    /// sent here.
    seeded: usize,
    /// How many edits this copy includes. See [`History::catch_up`].
    edits: u64,
}

impl Conversation {
    pub fn sample_messages(&self) -> &'static [(&'static str, &'static str)] {
        self.seed
    }

    pub fn history(&self) -> History {
        History {
            messages: self
                .seed
                .iter()
                .map(|&(author, body)| Message {
                    author,
                    body: body.into(),
                })
                .collect(),
            seeded: self.seed.len(),
            edits: 0,
        }
    }
}

impl History {
    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    /// How many edits this copy includes. If `catch_up` leaves it alone, rows
    /// were only appended.
    pub fn edits(&self) -> u64 {
        self.edits
    }

    /// Update a window's copy from the shared history it was cloned from, and
    /// return whether any row changed. Rows are only appended or edited in
    /// place, so existing rows are compared only after an edit. Make every
    /// edit in the shared history: copies edited apart can have equal counts.
    pub fn catch_up(&mut self, source: &Self) -> bool {
        let Some(new) = source.messages.get(self.messages.len()..) else {
            return false;
        };
        let mut changed = !new.is_empty();
        if self.edits != source.edits {
            self.edits = source.edits;
            for (old, current) in self.messages.iter_mut().zip(&source.messages) {
                if old != current {
                    old.clone_from(current);
                    changed = true;
                }
            }
        }
        self.messages.extend_from_slice(new);
        changed
    }

    /// Whether this row was sent here. Sample rows never are, even those by
    /// the same author.
    pub fn can_edit(&self, index: usize) -> bool {
        (self.seeded..self.messages.len()).contains(&index)
    }

    /// Replace the whole stored body, including any quote, exactly as given.
    /// `expected` is the body the edit started from. Refuses a blank
    /// replacement, or a row that has changed since.
    pub fn replace_sent(&mut self, index: usize, expected: &str, replacement: String) -> bool {
        if !self.can_edit(index) || replacement.trim().is_empty() {
            return false;
        }
        let body = &mut self.messages[index].body;
        if body.as_str() != expected {
            return false;
        }
        *body = replacement;
        self.edits += 1;
        true
    }

    pub fn send(&mut self, draft: &mut String) -> bool {
        if draft.trim().is_empty() {
            return false;
        }
        self.messages.push(Message {
            author: ME,
            body: std::mem::take(draft),
        });
        true
    }
}

struct Thread {
    history: History,
    draft: String,
    /// The original's author and excerpt, copied when the reply started. A row
    /// number could name another message once the cache drops older ones.
    reply: Option<Message>,
}

/// What a session adds to one sample conversation.
pub struct Changes<'a> {
    pub draft: &'a str,
    /// See [`Chat::replying_to`].
    pub reply: Option<&'a Message>,
    pub added: &'a [Message],
}

/// Single-pane navigation. The directory has no implicit send target.
pub struct Chat {
    selected: Option<usize>,
    threads: [Thread; DIRECTORY.len()],
}

impl Default for Chat {
    fn default() -> Self {
        Self {
            selected: None,
            threads: DIRECTORY.map(|conversation| Thread {
                history: conversation.history(),
                draft: String::new(),
                reply: None,
            }),
        }
    }
}

impl Chat {
    pub fn conversations(&self) -> &'static [Conversation] {
        &DIRECTORY
    }

    /// State needed to resume a session after platform recreation. Omit
    /// the sample rows, which are always reloaded from the directory.
    pub fn changes(&self) -> impl ExactSizeIterator<Item = Changes<'_>> {
        self.threads
            .iter()
            .zip(&DIRECTORY)
            .map(|(thread, conversation)| Changes {
                draft: &thread.draft,
                reply: thread.reply.as_ref(),
                added: &thread.history.messages()[conversation.seed.len()..],
            })
    }

    /// Whether there is a draft, a pending reply or a sent message to lose.
    pub fn has_activity(&self) -> bool {
        self.changes().any(|thread| {
            !thread.draft.is_empty() || thread.reply.is_some() || !thread.added.is_empty()
        })
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn open(&mut self, index: usize) -> bool {
        if index >= self.threads.len() {
            return false;
        }
        self.selected = Some(index);
        true
    }

    pub fn back(&mut self) -> bool {
        self.selected.take().is_some()
    }

    pub fn messages(&self) -> &[Message] {
        self.selected
            .map_or(&[], |i| self.threads[i].history.messages())
    }

    pub fn draft(&self) -> &str {
        self.selected.map_or("", |i| &self.threads[i].draft)
    }

    pub fn edit(&mut self, text: String) {
        if let Some(i) = self.selected {
            self.threads[i].draft = text;
        }
    }

    /// The reply is part of this conversation's draft until it is sent or
    /// cancelled. An index without a message leaves an earlier reply alone.
    pub fn reply_to(&mut self, index: usize) -> bool {
        let Some(i) = self.selected else { return false };
        let thread = &mut self.threads[i];
        let Some(original) = thread.history.messages().get(index) else {
            return false;
        };
        thread.reply = Some(Message {
            author: original.author,
            body: original.excerpt(),
        });
        true
    }

    /// The original's author and excerpt, not its whole text. `quote` gives
    /// exactly what `send` will add.
    pub fn replying_to(&self) -> Option<&Message> {
        self.threads[self.selected?].reply.as_ref()
    }

    /// Puts back a reply that `changes` gave for the open conversation. The
    /// original can be gone by now. Refuses an author who never wrote here, or
    /// text that isn't an excerpt.
    pub fn restore_reply(&mut self, author: &str, excerpt: &str) -> bool {
        let Some(i) = self.selected else { return false };
        let seeded = DIRECTORY[i].seed.iter().map(|&(name, _)| name);
        let mut authors = std::iter::once(ME).chain(seeded);
        let Some(author) = authors.find(|&name| name == author) else {
            return false;
        };
        let reply = Message {
            author,
            body: excerpt.into(),
        };
        if reply.excerpt() != excerpt {
            return false;
        }
        self.threads[i].reply = Some(reply);
        true
    }

    /// Ends the open conversation's reply. Its draft and other replies stay.
    pub fn cancel_reply(&mut self) {
        if let Some(i) = self.selected {
            self.threads[i].reply = None;
        }
    }

    pub fn send(&mut self) -> bool {
        let Some(i) = self.selected else { return false };
        let thread = &mut self.threads[i];
        if thread.draft.trim().is_empty() {
            return false;
        }
        if let Some(original) = thread.reply.take() {
            thread.draft.insert_str(0, &original.quote());
        }
        thread.history.send(&mut thread.draft)
    }

    /// See [`History::can_edit`]. False when no conversation is open.
    pub fn can_edit(&self, index: usize) -> bool {
        self.selected
            .is_some_and(|i| self.threads[i].history.can_edit(index))
    }

    /// Edits a message in the open conversation. Its draft and pending reply
    /// stay as they are. See [`History::replace_sent`].
    pub fn replace_sent(&mut self, index: usize, expected: &str, replacement: String) -> bool {
        self.selected.is_some_and(|i| {
            self.threads[i]
                .history
                .replace_sent(index, expected, replacement)
        })
    }
}

impl Message {
    /// A self-contained quote stays readable after the referenced row ages
    /// out of the local cache. Only the sender's own text is quoted again.
    pub fn quote(&self) -> String {
        format!("> {}: {}\n", self.author, self.excerpt())
    }

    /// One line of at most 97 characters. An excerpt's own excerpt is the same.
    fn excerpt(&self) -> String {
        let mut excerpt = self
            .unquoted()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if let Some((end, _)) = excerpt.char_indices().nth(96) {
            excerpt.truncate(end);
            excerpt.push('…');
        }
        excerpt
    }

    fn unquoted(&self) -> &str {
        self.body
            .strip_prefix("> ")
            .and_then(|rest| rest.split_once('\n'))
            .map_or(self.body.as_str(), |(_, text)| text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_preserves_directory_indices_and_includes_drafts_and_older_messages() {
        let indices = |chat: &Chat, query: &str| {
            chat.search_hits(query)
                .into_iter()
                .map(|hit| hit.conversation)
                .collect::<Vec<_>>()
        };
        let mut chat = Chat::default();
        assert_eq!(
            indices(&chat, "  "),
            (0..DIRECTORY.len()).collect::<Vec<_>>()
        );
        assert_eq!(indices(&chat, "  THEO "), [0, 2]);
        assert_eq!(indices(&chat, "Mira"), [0, 1, 7]);
        assert_eq!(indices(&chat, "#GENERAL"), [1]);
        assert_eq!(indices(&chat, "packing list"), [1]);
        assert!(indices(&chat, "no such conversation").is_empty());
        chat.open(2);
        chat.edit("Ålesund and Montréal".into());
        assert_eq!(indices(&chat, "ÅLESUND"), [2]);
        chat.send();
        chat.edit("next".into());
        chat.send();
        chat.back();
        assert_eq!(indices(&chat, "montréal"), [2]);
        assert_eq!(chat.selected(), None);
    }

    #[test]
    fn directory_shows_the_draft_then_the_sent_message_without_changing_the_text() {
        let mut chat = Chat::default();
        assert_eq!(chat.preview(2).unwrap(), "Thanks! I’ll try a heavier line.");
        assert!(chat.preview(1).unwrap().starts_with("Mira Solen: "));
        assert_eq!(chat.preview(DIRECTORY.len()), None);
        chat.open(2);
        let draft = "  See you\n at 12 👩🏽‍💻";
        chat.edit(draft.into());
        chat.back();
        assert_eq!(chat.preview(2).unwrap(), "Draft: See you at 12 👩🏽‍💻");
        chat.open(2);
        assert!(chat.send());
        chat.edit("   ".into());
        assert_eq!(chat.preview(2).unwrap(), "You: See you at 12 👩🏽‍💻");
        assert_eq!(chat.messages().last().unwrap().body, draft);
    }

    #[test]
    fn switching_and_sending_keep_each_conversation_and_session_separate() {
        let mut chat = Chat::default();
        let draft = "  مرحبا 👩🏽‍💻\nsecond line  ";
        assert!(chat.open(0));
        let initial = chat.messages().len();
        chat.edit(draft.into());
        assert!(chat.back());
        assert_eq!(chat.draft(), "");
        assert!(chat.messages().is_empty());
        assert!(chat.open(2));
        assert_eq!(chat.draft(), "");
        chat.edit("later".into());
        assert!(chat.open(0));
        assert_eq!(chat.draft(), draft);
        assert!(chat.send());
        assert!(!chat.send());
        assert_eq!(chat.draft(), "");
        assert_eq!(chat.messages().len(), initial + 1);
        assert_eq!(chat.messages().last().unwrap().body, draft);
        assert!(chat.open(2));
        assert_eq!(chat.draft(), "later");
        let mut other = Chat::default();
        assert!(other.open(0));
        assert_eq!(other.messages().len(), initial);
        assert!(other.open(2));
        assert_eq!(other.draft(), "");
    }

    #[test]
    fn replying_preserves_drafts_and_does_not_cross_conversations() {
        let mut chat = Chat::default();
        chat.open(1);
        assert!(!chat.reply_to(99));
        assert!(chat.reply_to(0));
        assert!(!chat.send());
        assert!(chat.replying_to().is_some());
        chat.edit("I’ll check.".into());
        chat.cancel_reply();
        assert_eq!(chat.draft(), "I’ll check.");
        chat.reply_to(1);
        assert!(chat.send());
        let reply = chat.messages().last().unwrap();
        assert_eq!(
            reply.body,
            "> Mira Solen: I’ll bring spare batteries and a paper map.\nI’ll check."
        );
        assert!(chat.replying_to().is_none());
        assert_eq!(chat.preview(1).as_deref(), Some("You: I’ll check."));
        chat.reply_to(0);
        chat.back();
        chat.open(2);
        assert!(chat.replying_to().is_none());
    }

    #[test]
    fn a_pending_reply_waits_with_its_own_draft() {
        let mut chat = Chat::default();
        assert!(!chat.reply_to(0));
        chat.open(1);
        chat.reply_to(0);
        // The reply alone is worth saving, but it isn't text to show or find.
        assert!(chat.has_activity());
        assert!(chat.preview(1).unwrap().starts_with("Mira Solen: "));
        assert_eq!(chat.search_hits("packing list")[0].message, Some(0));
        let quote = chat.replying_to().unwrap().quote();
        assert_eq!(quote, chat.messages()[0].quote());

        chat.back();
        assert!(chat.replying_to().is_none());
        chat.cancel_reply();
        chat.open(2);
        for text in ["sent", "unsent"] {
            chat.reply_to(0);
            chat.edit(text.into());
            if text == "sent" {
                assert!(chat.send());
            }
        }
        assert!(!chat.reply_to(99));
        assert!(chat.replying_to().is_some());
        chat.cancel_reply();
        assert!(chat.replying_to().is_none());
        assert_eq!(chat.draft(), "unsent");

        chat.open(1);
        assert_eq!(chat.replying_to().unwrap().quote(), quote);
        chat.edit("Added.".into());
        assert!(chat.send());
        let sent = &chat.messages().last().unwrap().body;
        assert_eq!(*sent, format!("{quote}Added."));
        assert!(chat.replying_to().is_none());
    }

    #[test]
    fn only_an_excerpt_from_the_same_conversation_can_be_restored() {
        let mut chat = Chat::default();
        assert!(!chat.restore_reply("Theo Park", "Thanks!"));
        chat.open(2);
        for (author, excerpt) in [
            ("Nina Vale", "Thanks!"),
            ("", "Thanks!"),
            ("Theo Park", "two\nlines"),
            ("Theo Park", "x".repeat(98).as_str()),
        ] {
            assert!(!chat.restore_reply(author, excerpt));
            assert!(!chat.has_activity());
        }
        for author in ["Theo Park", ME] {
            assert!(chat.restore_reply(author, "Thanks!"));
            let quote = chat.replying_to().unwrap().quote();
            assert_eq!(quote, format!("> {author}: Thanks!\n"));
        }
    }

    #[test]
    fn only_an_unchanged_sent_message_can_be_replaced() {
        let mut chat = Chat::default();
        assert!(!chat.can_edit(0));
        assert!(!chat.replace_sent(0, "", "text".into()));
        chat.open(2);
        // Eli wrote this sample row, but not in this session.
        let sample = chat.messages()[1].clone();
        assert_eq!(sample.author, ME);
        assert!(!chat.can_edit(1));
        assert!(!chat.replace_sent(1, &sample.body, "text".into()));

        let sent = chat.messages().len();
        chat.reply_to(0);
        chat.edit("first".into());
        chat.send();
        chat.edit("unsent".into());
        chat.reply_to(sent);
        let reply = chat.replying_to().cloned();
        let original = chat.messages()[sent].body.clone();
        assert!(original.starts_with("> Theo Park: "));
        assert!(chat.can_edit(sent) && !chat.can_edit(sent + 1));
        assert!(!chat.replace_sent(sent + 1, &original, "text".into()));
        assert!(!chat.replace_sent(sent, "first", "text".into()));
        assert!(!chat.replace_sent(sent, &original, " \n\u{2003}".into()));
        assert_eq!(chat.messages()[sent].body, original);

        let edited = "  مرحبا 👩🏽‍💻\nsecond line  ";
        assert!(chat.replace_sent(sent, &original, edited.into()));
        assert!(!chat.replace_sent(sent, &original, "stale".into()));
        assert_eq!(chat.messages()[sent].body, edited);
        assert_eq!(chat.messages().len(), sent + 1);
        assert_eq!(chat.draft(), "unsent");
        assert_eq!(chat.replying_to().cloned(), reply);

        // The same row number in another conversation is another message.
        chat.open(1);
        assert!(!chat.can_edit(sent));
        assert!(!chat.replace_sent(sent, edited, "text".into()));
    }

    #[test]
    fn catching_up_copies_edits_and_new_messages() {
        let mut shared = GENERAL.history();
        let first = shared.messages().len();
        for body in ["one", "two"] {
            shared.send(&mut body.to_string());
        }
        let mut window = shared.clone();
        assert!(!window.catch_up(&shared));

        // An edit alone leaves the length unchanged.
        assert!(shared.replace_sent(first, "one", "ONE".into()));
        assert!(window.catch_up(&shared));
        assert_eq!(window.messages(), shared.messages());
        assert!(!window.catch_up(&shared));

        assert!(shared.replace_sent(first + 1, "two", "TWO".into()));
        shared.send(&mut "three".to_string());
        assert!(window.catch_up(&shared));
        assert_eq!(window.messages(), shared.messages());
        shared.send(&mut "four".to_string());
        assert!(window.catch_up(&shared));
        assert_eq!(window.messages(), shared.messages());
        assert!(!window.can_edit(first - 1) && window.can_edit(first));
        // An empty history has no sample rows to protect.
        let mut empty = History::default();
        empty.send(&mut "sent".to_string());
        assert!(empty.can_edit(0));
    }

    #[test]
    fn directory_and_invalid_actions_cannot_post_or_replace_a_draft() {
        let mut chat = Chat::default();
        assert!(!chat.back());
        chat.edit("stale edit".into());
        assert!(!chat.send());
        assert!(chat.open(1));
        assert_eq!(chat.draft(), "");
        chat.edit("\t\u{2003}".into());
        assert!(!chat.open(chat.conversations().len()));
        assert_eq!(chat.selected(), Some(1));
        assert!(!chat.send());
        assert_eq!(chat.draft(), "\t\u{2003}");
    }
}
