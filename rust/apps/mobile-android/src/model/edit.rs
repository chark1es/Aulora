//! An unfinished edit of a message added on this device. The conversation's
//! draft and pending reply are kept apart from it, in the chat.

use aulora_chat::Chat;

#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    conversation: usize,
    pub message: usize,
    /// The message when the edit started. Save refuses to replace anything else.
    pub original: String,
    /// What the editor held when Rust last read it.
    pub text: String,
}

impl Edit {
    /// Nothing for a sample message, or a row that doesn't exist.
    pub fn start(chat: &Chat, message: usize) -> Option<Self> {
        if !chat.can_edit(message) {
            return None;
        }
        let original = chat.messages().get(message)?.body.clone();
        Some(Self {
            conversation: chat.selected()?,
            message,
            text: original.clone(),
            original,
        })
    }

    pub fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    pub fn is_unchanged(&self) -> bool {
        self.text == self.original
    }

    /// Replaces the whole message, including any quote at its start. False leaves
    /// the chat unchanged, as for blank text.
    pub fn save(&self, chat: &mut Chat) -> bool {
        chat.selected() == Some(self.conversation)
            && chat.replace_sent(self.message, &self.original, self.text.clone())
    }

    /// For Android's saved state. The place is counted from the newest message,
    /// because saved state can drop older ones.
    pub fn to_saved(&self, chat: &Chat) -> [String; 3] {
        let place = chat.messages().len().saturating_sub(self.message);
        [place.to_string(), self.original.clone(), self.text.clone()]
    }

    /// Finds the edit again. The app keeps only so much history, so the message itself
    /// can be gone. What was typed then goes after the draft, because losing it would be
    /// worse than finding it there.
    pub fn restore(chat: &mut Chat, saved: [String; 3]) -> Option<Self> {
        let [_, original, text] = saved.clone();
        let edit = Self::from_saved(chat, saved);
        if edit.is_none() && text != original && !text.trim().is_empty() {
            let draft = chat.draft();
            let draft = if draft.trim().is_empty() {
                text
            } else {
                format!("{draft}\n\n{text}")
            };
            chat.edit(draft);
        }
        edit
    }

    /// Nothing if the open conversation no longer has the message.
    fn from_saved(chat: &Chat, [place, original, text]: [String; 3]) -> Option<Self> {
        let message = chat.messages().len().checked_sub(place.parse().ok()?)?;
        let edit = Self::start(chat, message)?;
        (edit.original == original).then_some(Self { text, ..edit })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::saved::Saved;

    fn send(chat: &mut Chat, text: &str) -> usize {
        chat.edit(text.into());
        assert!(chat.send());
        chat.messages().len() - 1
    }

    #[test]
    fn saving_replaces_the_quote_too_and_keeps_the_draft_and_reply() {
        let mut chat = Chat::default();
        chat.open(1);
        chat.reply_to(0);
        let message = send(&mut chat, "Added.");
        chat.edit("unsent".into());
        chat.reply_to(1);
        let reply = chat.replying_to().cloned();

        let mut edit = Edit::start(&chat, message).unwrap();
        assert!(edit.text.starts_with("> Nina Vale: "));
        assert!(edit.text.ends_with("\nAdded."));
        assert!(edit.is_unchanged());
        edit.text = "  Packed 👩🏽‍💻\n".into();
        assert!(!edit.is_unchanged());
        assert!(edit.save(&mut chat));
        assert_eq!(chat.messages()[message].body, "  Packed 👩🏽‍💻\n");
        assert_eq!(chat.messages().len(), message + 1);
        assert_eq!(chat.draft(), "unsent");
        assert_eq!(chat.replying_to().cloned(), reply);
    }

    #[test]
    fn samples_blank_text_and_edits_from_elsewhere_are_refused() {
        let mut chat = Chat::default();
        assert_eq!(Edit::start(&chat, 0), None);
        chat.open(3);
        assert_eq!(Edit::start(&chat, 0), None);

        // Both conversations have the same text in the same row.
        send(&mut chat, "same");
        chat.open(4);
        let message = send(&mut chat, "same");
        let mut edit = Edit::start(&chat, message).unwrap();
        edit.text = " \n\u{2003}".into();
        assert!(!edit.save(&mut chat));
        edit.text = "changed".into();
        chat.open(3);
        assert!(!edit.save(&mut chat));
        chat.back();
        assert!(!edit.save(&mut chat));
        for conversation in [3, 4] {
            chat.open(conversation);
            assert_eq!(chat.messages()[message].body, "same");
        }
        assert!(edit.save(&mut chat));
        // The message no longer has the text that this edit started from.
        edit.text = "again".into();
        assert!(!edit.save(&mut chat));
        assert_eq!(chat.messages()[message].body, "changed");
    }

    #[test]
    fn an_edit_finds_its_message_after_saved_state_drops_older_ones() {
        let mut chat = Chat::default();
        chat.open(2);
        for _ in 0..60 {
            send(&mut chat, &"x".repeat(4000));
        }
        let message = chat.messages().len() - 2;
        let mut edit = Edit::start(&chat, message).unwrap();
        edit.text = "unfinished".into();
        let saved = edit.to_saved(&chat);

        let mut restored = Saved::capture(&chat).restore();
        assert!(restored.messages().len() < chat.messages().len());
        let edit = Edit::from_saved(&restored, saved.clone()).unwrap();
        assert_eq!(edit.message, restored.messages().len() - 2);
        assert_eq!(edit.text, "unfinished");

        restored.open(1);
        assert_eq!(Edit::from_saved(&restored, saved), None);
    }

    #[test]
    fn what_was_typed_outlives_the_message_that_it_was_for() {
        let mut chat = Chat::default();
        chat.open(2);
        let message = send(&mut chat, "old");
        for _ in 0..60 {
            send(&mut chat, &"x".repeat(4000));
        }
        let mut edit = Edit::start(&chat, message).unwrap();
        let unchanged = edit.to_saved(&chat);
        edit.text = "hours of work".into();
        let saved = edit.to_saved(&chat);
        for (draft, expected) in [("", "hours of work"), ("draft", "draft\n\nhours of work")] {
            chat.edit(draft.into());
            let mut restored = Saved::capture(&chat).restore();
            assert_eq!(Edit::restore(&mut restored, saved.clone()), None);
            assert_eq!(restored.draft(), expected);
        }
        let mut restored = Saved::capture(&chat).restore();
        assert_eq!(Edit::restore(&mut restored, unchanged), None);
        assert_eq!(restored.draft(), "draft");
        // With its message still there, the draft stays as it is.
        assert!(Edit::restore(&mut chat, saved).is_some());
        assert_eq!(chat.draft(), "draft");
    }
}
