//! What survives process death and a cold launch: the open conversation, every
//! draft with its pending reply, and the newest messages added on this device.
//! Rotation keeps the whole chat in memory instead.
//!
//! `Saved` goes through Android's saved state, which exists only while Android
//! means to bring the same activity back. `Store` is the file that any other
//! launch starts from.

use std::cell::Cell;

use aulora_chat::{Chat, SessionFile};

/// Android passes saved state through a Binder buffer of about 1 MB that the
/// whole process shares, and overflowing it kills the app. This many bytes of
/// added messages are kept, newest first. Drafts and replies are always kept:
/// the composer caps each draft, and a reply is only a short excerpt.
const BUDGET: usize = 200_000;

/// The most a string takes in a parcel: its length, UTF-16 text, a terminator
/// and padding to four bytes.
fn parcel_size(text: &str) -> usize {
    text.encode_utf16().count() * 2 + 8
}

#[derive(Debug, Default, PartialEq)]
pub struct Saved {
    pub selected: Option<usize>,
    pub threads: Vec<Thread>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Thread {
    pub draft: String,
    /// The author and excerpt of the message being replied to.
    pub reply: Option<[String; 2]>,
    pub added: Vec<String>,
}

impl Saved {
    pub fn capture(chat: &Chat) -> Self {
        // Empty sample conversations do not consume the saved-state budget.
        let active = chat
            .changes()
            .filter(|thread| !thread.added.is_empty())
            .count();
        let share = BUDGET / active.max(1);
        let threads = chat
            .changes()
            .map(|thread| {
                let mut left = share;
                let mut added: Vec<String> = thread
                    .added
                    .iter()
                    .rev()
                    .map_while(|message| {
                        left = left.checked_sub(parcel_size(&message.body))?;
                        Some(message.body.clone())
                    })
                    .collect();
                added.reverse();
                Thread {
                    draft: thread.draft.into(),
                    reply: thread
                        .reply
                        .map(|reply| [reply.author.into(), reply.body.clone()]),
                    added,
                }
            })
            .collect();
        Self {
            selected: chat.selected(),
            threads,
        }
    }

    /// The Binder snapshot can hold less history than the on-disk cache.
    /// Restore older rows only if its entire suffix matches, retaining the
    /// activity's own draft, reply and selected conversation.
    pub fn recover(mut self, cached: &Chat) -> Chat {
        for (thread, cached) in self.threads.iter_mut().zip(cached.changes()) {
            let messages = cached.added;
            if !thread.added.is_empty()
                && messages.len() > thread.added.len()
                && messages
                    .iter()
                    .rev()
                    .zip(thread.added.iter().rev())
                    .all(|(m, saved)| m.body == *saved)
            {
                thread.added = messages.iter().map(|m| m.body.clone()).collect();
            }
        }
        self.restore()
    }

    pub fn restore(self) -> Chat {
        let mut chat = Chat::default();
        for (index, thread) in self.threads.into_iter().enumerate() {
            if !chat.open(index) {
                break;
            }
            for body in thread.added {
                chat.edit(body);
                chat.send();
            }
            chat.edit(thread.draft);
            if let Some([author, excerpt]) = thread.reply {
                chat.restore_reply(&author, &excerpt);
            }
        }
        chat.back();
        if let Some(index) = self.selected {
            chat.open(index);
        }
        chat
    }
}

/// The session file, or nothing if Android gave no directory for it. Failures
/// never reach the user: the session carries on in memory, and the next pause or
/// stop tries the file again.
pub struct Store {
    file: Option<SessionFile>,
    /// The file may hold activity that this session couldn't read.
    unread: Cell<bool>,
}

impl Store {
    /// For a launch without saved state.
    pub fn load(file: Option<SessionFile>) -> (Self, Chat) {
        let loaded = file.as_ref().and_then(|file| file.load().ok());
        let store = Self::resume(file, loaded.is_none());
        (store, loaded.flatten().unwrap_or_default())
    }

    /// For a session that continues from rotation or saved state, which is at
    /// least as recent as the file, so the file isn't read.
    pub fn resume(file: Option<SessionFile>, unread: bool) -> Self {
        Self {
            file,
            unread: Cell::new(unread),
        }
    }

    pub fn unread(&self) -> bool {
        self.unread.get()
    }

    /// An unread file is only replaced once there is new activity to keep.
    pub fn save(&self, chat: &Chat) {
        let Some(file) = &self.file else { return };
        if self.unread.get() && !chat.has_activity() {
            return;
        }
        if file.save(chat).is_ok() {
            self.unread.set(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{env, fs, process};

    use super::*;

    fn with_draft(draft: &str) -> Chat {
        let mut chat = Chat::default();
        chat.open(1);
        chat.edit(draft.into());
        chat
    }

    #[test]
    fn an_unread_file_is_replaced_only_by_new_activity() {
        let path = env::temp_dir().join(format!("aulora-android-store-{}", process::id()));
        let file = SessionFile::new(path.clone());
        // A directory in its place makes reading fail.
        fs::create_dir(&path).unwrap();
        let (store, chat) = Store::load(Some(file.clone()));
        assert!(store.unread());
        assert_eq!(chat.selected(), None);
        fs::remove_dir(&path).unwrap();

        file.save(&with_draft("earlier")).unwrap();
        store.save(&chat);
        // Rotation keeps the file protected.
        let store = Store::resume(Some(file.clone()), store.unread());
        store.save(&chat);
        assert_eq!(file.load().unwrap().unwrap().draft(), "earlier");

        store.save(&with_draft("later"));
        assert!(!store.unread());
        let (store, chat) = Store::load(Some(file.clone()));
        assert_eq!(chat.draft(), "later");

        // Clearing a draft that was read is a change to keep.
        store.save(&Chat::default());
        assert_eq!(Store::load(Some(file)).1.draft(), "");
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn drafts_added_messages_and_the_open_conversation_come_back() {
        let mut chat = Chat::default();
        chat.open(0);
        let seeded = chat.messages().len();
        chat.edit("first".into());
        chat.send();
        chat.edit("  مرحبا 👩🏽‍💻\n".into());
        chat.open(2);
        chat.edit("later".into());

        let mut restored = Saved::capture(&chat).restore();
        assert_eq!(restored.selected(), Some(2));
        assert_eq!(restored.draft(), "later");
        restored.open(0);
        assert_eq!(restored.draft(), "  مرحبا 👩🏽‍💻\n");
        assert_eq!(restored.messages().len(), seeded + 1);
        assert_eq!(restored.messages()[seeded].body, "first");
        restored.back();
        assert_eq!(Saved::capture(&restored).selected, None);
    }

    #[test]
    fn a_long_history_keeps_its_newest_messages_and_the_draft() {
        // Short messages cost mostly overhead, long ones mostly text.
        for (count, filler) in [(40, 3996), (20_000, 0)] {
            let mut chat = Chat::default();
            chat.open(1);
            for number in 0..count {
                chat.edit(format!("{number:05}{}", "x".repeat(filler)));
                chat.send();
            }
            chat.edit("draft".into());
            let saved = Saved::capture(&chat);
            let Thread { draft, added, .. } = &saved.threads[1];
            assert_eq!(draft, "draft");
            assert!(
                added
                    .last()
                    .unwrap()
                    .starts_with(&format!("{:05}", count - 1))
            );
            let size: usize = added.iter().map(|body| parcel_size(body)).sum();
            let share = BUDGET;
            assert!(size <= share && size + parcel_size(&added[0]) > share);
        }
    }

    #[test]
    fn process_restore_keeps_older_cached_messages_and_the_activity_draft() {
        let mut chat = Chat::default();
        for index in 0..10 {
            chat.open(index);
            for n in 0..3 {
                chat.edit(format!("{n}{}", "a".repeat(3999)));
                assert!(chat.send());
            }
        }
        let mut saved = Saved::capture(&chat);
        assert_eq!(saved.threads[9].added.len(), 2);
        saved.threads[9].draft = "unfinished".into();
        // A reply cancelled after the file was written stays cancelled.
        chat.reply_to(0);
        let restored = saved.recover(&chat);
        assert_eq!(restored.changes().nth(9).unwrap().added.len(), 3);
        assert_eq!(restored.draft(), "unfinished");
        assert!(restored.replying_to().is_none());
    }

    #[test]
    fn each_reply_comes_back_even_without_its_original() {
        let mut chat = Chat::default();
        chat.open(1);
        chat.reply_to(0);
        let general = chat.replying_to().cloned();
        chat.open(2);
        let first = chat.messages().len();
        for number in 0..60 {
            chat.edit(format!("{number:02}{}", "x".repeat(3998)));
            chat.send();
        }
        chat.reply_to(first);
        chat.edit("answer".into());
        let quote = chat.replying_to().unwrap().quote();

        let saved = Saved::capture(&chat);
        assert!(!saved.threads[2].added[0].starts_with("00"));
        let mut restored = saved.restore();
        assert_eq!(restored.draft(), "answer");
        assert!(restored.send());
        let sent = &restored.messages().last().unwrap().body;
        assert_eq!(*sent, format!("{quote}answer"));
        restored.open(1);
        assert_eq!(restored.replying_to().cloned(), general);
    }

    #[test]
    fn saved_state_for_a_missing_conversation_is_ignored() {
        let saved = Saved {
            selected: Some(99),
            threads: (0..99).map(|_| Thread::default()).collect(),
        };
        assert_eq!(saved.restore().selected(), None);
    }
}
