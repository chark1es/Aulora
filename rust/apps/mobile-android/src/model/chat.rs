//! The directory and the open conversation: rows, drafts, replies, edits and
//! search. Rows are named by an id that stays theirs while others come and go.

use aulora_chat::{Chat, Message};

use super::{
    archive::Archive,
    edit::Edit,
    search::{Search, Summary},
};

/// The conversation that a loaded archive belongs to.
const ARCHIVED: usize = 0;

/// Names a message for as long as its conversation is open. A message in the
/// chat has its index there. An archived one counts back from -2, because Android takes
/// -1 for a row without an id.
pub type RowId = i64;

/// Where someone was typing, for an activity that takes over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Typing {
    /// The start and end of the selection.
    pub cursor: (i32, i32),
    pub keyboard: bool,
}

#[derive(Default)]
pub struct ChatModel {
    pub chat: Chat,
    pub edit: Option<Edit>,
    pub search: Search,
    archive: Archive,
    /// The oldest message in view when the reader isn't at the end, and how much of it is
    /// above the list, from 0 to 1.
    pub reading: Option<(RowId, f32)>,
    /// In the field that is shown, if it had the focus.
    pub typing: Option<Typing>,
}

/// One message as a row shows it.
#[derive(Debug, PartialEq)]
pub struct MessageRow {
    pub author: &'static str,
    pub body: String,
    /// The search result that the reader is at.
    pub found: bool,
    pub editable: bool,
}

/// One conversation in the directory.
#[derive(Debug, PartialEq)]
pub struct ConversationRow {
    pub title: &'static str,
    pub preview: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Saving {
    Saved,
    /// The text is the same, which counts as Cancel.
    Unchanged,
    Blank,
    /// The message isn't what it was when the edit started.
    Refused,
    /// There is no edit, such as for the second half of a double tap.
    Nothing,
}

impl ChatModel {
    pub fn new(chat: Chat, edit: Option<Edit>) -> Self {
        Self {
            chat,
            edit,
            ..Self::default()
        }
    }

    pub fn load_archive(&mut self, size: usize) {
        self.archive = Archive::new(&self.chat.conversations()[ARCHIVED], size);
    }

    /// Nothing in the directory.
    pub fn title(&self) -> Option<&'static str> {
        let index = self.chat.selected()?;
        Some(self.chat.conversations()[index].title)
    }

    fn archived(&self) -> usize {
        if self.chat.selected() == Some(ARCHIVED) {
            self.archive.len()
        } else {
            0
        }
    }

    pub fn rows(&self) -> usize {
        self.archived() + self.chat.messages().len()
    }

    /// Doesn't check that the row exists.
    pub fn id(&self, position: usize) -> RowId {
        let archived = self.archived() as RowId;
        let own = position as RowId - archived;
        if own < 0 { own - 1 } else { own }
    }

    pub fn position(&self, id: RowId) -> Option<usize> {
        let own = match id {
            -1 => return None,
            ..-1 => id + 1,
            _ => id,
        };
        let position = usize::try_from(own + self.archived() as RowId).ok()?;
        (position < self.rows()).then_some(position)
    }

    fn message(&self, id: RowId) -> Option<&Message> {
        match usize::try_from(id) {
            Ok(index) => self.chat.messages().get(index),
            Err(_) if self.archived() > 0 => self.archive.get(usize::try_from(-(id + 2)).ok()?),
            Err(_) => None,
        }
    }

    pub fn row(&self, position: usize) -> Option<MessageRow> {
        let id = self.id(position);
        let message = self.message(id)?;
        let index = usize::try_from(id).ok();
        Some(MessageRow {
            author: message.author,
            body: message.body.clone(),
            found: index.is_some() && self.search.found() == index,
            editable: index.is_some_and(|index| self.chat.can_edit(index)),
        })
    }

    pub fn body(&self, position: usize) -> Option<String> {
        let message = self.message(self.id(position))?;
        Some(message.body.clone())
    }

    pub fn has_older(&self) -> bool {
        self.archived() > 0 && self.archive.has_older()
    }

    /// How many rows now come before what was the first one.
    pub fn load_older(&mut self) -> usize {
        if !self.has_older() {
            return 0;
        }
        self.archive
            .load_older(&self.chat.conversations()[ARCHIVED])
    }

    pub fn conversations(&self) -> usize {
        self.search.summary().matches
    }

    /// The conversation's own place in the directory, which filtering keeps.
    pub fn conversation_id(&self, position: usize) -> Option<RowId> {
        let hit = self.search.hit(position)?;
        Some(hit.conversation as RowId)
    }

    pub fn conversation(&self, position: usize) -> Option<ConversationRow> {
        let hit = self.search.hit(position)?;
        Some(ConversationRow {
            title: self.chat.conversations()[hit.conversation].title,
            preview: hit.preview.clone().unwrap_or_default(),
        })
    }

    /// Opens the conversation in a row of the directory.
    pub fn open(&mut self, position: usize) -> bool {
        if self.search.summary().matches == 0 {
            self.search.refresh(&self.chat);
        }
        self.reading = None;
        self.typing = None;
        self.search.open(&mut self.chat, position)
    }

    /// Goes back to the directory.
    pub fn leave(&mut self) -> bool {
        self.edit = None;
        self.reading = None;
        self.typing = None;
        self.search.forget();
        self.chat.back()
    }

    /// Drafts and sent messages change what the directory shows.
    pub fn refresh(&mut self) {
        self.search.refresh(&self.chat);
    }

    pub fn filter(&mut self, query: String) -> (Summary, Summary) {
        let before = self.search.summary();
        self.search.set(&self.chat, query);
        (before, self.search.summary())
    }

    /// The text fields own their text while someone types, so this is what they
    /// held when Rust last looked.
    pub fn typed(&mut self, draft: String, edited: Option<String>) {
        self.chat.edit(draft);
        if let (Some(edit), Some(text)) = (&mut self.edit, edited) {
            edit.text = text;
        }
    }

    pub fn send(&mut self) -> bool {
        let sent = self.chat.send();
        if sent {
            self.search.forget();
        }
        sent
    }

    /// Starts a reply to the message in a row. Drafts stay as they are.
    pub fn reply(&mut self, position: usize) -> bool {
        let id = self.id(position);
        if let Ok(index) = usize::try_from(id) {
            return self.chat.reply_to(index);
        }
        // The chat doesn't hold archived messages, but it takes an excerpt.
        let Some(message) = self.message(id) else {
            return false;
        };
        let author = message.author;
        let quote = message.quote();
        let start = format!("> {author}: ");
        let excerpt = quote
            .strip_prefix(&start)
            .and_then(|rest| rest.strip_suffix('\n'))
            .unwrap_or_default()
            .to_owned();
        self.chat.restore_reply(author, &excerpt)
    }

    /// What a reply would quote, on one line. `quote` is exactly what Send adds.
    pub fn reply_preview(&self) -> Option<String> {
        let quote = self.chat.replying_to()?.quote();
        let quote = quote.strip_prefix("> ").unwrap_or(&quote);
        Some(format!("Replying to {}", quote.trim_end()))
    }

    pub fn start_edit(&mut self, position: usize) -> bool {
        let edit = usize::try_from(self.id(position))
            .ok()
            .and_then(|index| Edit::start(&self.chat, index));
        let started = edit.is_some();
        if started {
            self.edit = edit;
        }
        started
    }

    pub fn save_edit(&mut self) -> Saving {
        let Some(edit) = &self.edit else {
            return Saving::Nothing;
        };
        if edit.is_unchanged() {
            self.edit = None;
            return Saving::Unchanged;
        }
        if edit.is_blank() {
            return Saving::Blank;
        }
        if !edit.save(&mut self.chat) {
            return Saving::Refused;
        }
        self.edit = None;
        // The message may not match any more. As after Send, the results
        // themselves are searched again on the way back to them.
        self.search.forget();
        Saving::Saved
    }

    /// The message to have in view when the conversation opens, if it isn't just
    /// the newest one.
    pub fn start_at(&self) -> Option<RowId> {
        let edited = self.edit.as_ref().map(|edit| edit.message as RowId);
        // Someone who scrolled away from an edit or a match stays where they went.
        self.reading
            .map(|(id, _)| id)
            .or(edited)
            .or(self.search.found().map(|index| index as RowId))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archived(size: usize) -> ChatModel {
        let mut model = ChatModel::default();
        model.load_archive(size);
        assert!(model.open(ARCHIVED));
        model
    }

    #[test]
    fn ids_stay_with_their_messages_while_older_ones_arrive() {
        let mut model = archived(300);
        let own = model.chat.messages().len();
        assert_eq!(model.rows(), 300 + own);
        assert_eq!((model.id(0), model.id(299)), (-301, -2));
        assert_eq!(model.id(300), 0);
        let read: Vec<_> = [0, 299, 300, 300 + own - 1]
            .map(|position| (model.id(position), model.row(position).unwrap()))
            .into();
        let added = model.load_older();
        assert!(added > 0);
        for (id, row) in read {
            let position = model.position(id).unwrap();
            assert_eq!(model.row(position).unwrap(), row);
        }
        assert_eq!(model.position(-302 - added as RowId), None);
        assert_eq!(model.position(own as RowId), None);
        // What Android gives a row that has none.
        assert_eq!((model.position(-1), model.message(-1)), (None, None));
    }

    #[test]
    fn only_one_conversation_has_the_archive() {
        let mut model = archived(300);
        assert!(model.leave());
        assert!(model.open(1));
        assert_eq!(model.rows(), model.chat.messages().len());
        assert!(!model.has_older());
        assert_eq!(model.load_older(), 0);
        assert_eq!(model.message(-2), None);
        // So a reply can't reach it from here either.
        assert_eq!(model.row(model.rows()), None);
    }

    #[test]
    fn an_archived_message_can_be_replied_to_and_copied_but_not_edited() {
        let mut model = archived(10);
        for position in 0..10 {
            let row = model.row(position).unwrap();
            assert!(!row.editable && !row.found);
            assert_eq!(model.body(position), Some(row.body));
            assert!(!model.start_edit(position));
            assert!(model.reply(position), "{position}");
            let preview = model.reply_preview().unwrap();
            assert!(preview.starts_with(&format!("Replying to {}: #", row.author)));
        }
        model.typed("Thanks".into(), None);
        assert!(model.send());
        let sent = model.row(model.rows() - 1).unwrap();
        assert!(sent.editable && sent.body.ends_with("\nThanks"));
        assert!(!model.reply(model.rows()));
    }

    #[test]
    fn saving_an_edit_ends_it_only_when_something_was_decided() {
        let mut model = ChatModel::default();
        assert_eq!(model.save_edit(), Saving::Nothing);
        model.open(1);
        model.typed("first".into(), None);
        assert!(model.send());
        let last = model.rows() - 1;
        assert!(model.start_edit(last));
        assert_eq!(model.start_at(), Some(last as RowId));
        model.typed("draft".into(), Some("  ".into()));
        assert_eq!(model.save_edit(), Saving::Blank);
        assert!(model.edit.is_some());
        model.typed("draft".into(), Some("second".into()));
        assert_eq!(model.save_edit(), Saving::Saved);
        assert_eq!(model.body(last).as_deref(), Some("second"));
        assert_eq!(model.chat.draft(), "draft");
        assert!(model.start_edit(last));
        assert_eq!(model.save_edit(), Saving::Unchanged);
        assert_eq!(model.save_edit(), Saving::Nothing);
    }

    #[test]
    fn a_reply_preview_names_the_sender_and_skips_an_older_quote() {
        let mut model = ChatModel::default();
        model.open(1);
        assert_eq!(model.reply_preview(), None);
        for draft in ["See you\n at 12 👩🏽‍💻", "> Theo Park: When?\nSee you at 12 👩🏽‍💻"]
        {
            model.typed(draft.into(), None);
            assert!(model.send());
            assert!(model.reply(model.rows() - 1));
            assert_eq!(
                model.reply_preview().unwrap(),
                "Replying to Eli Rowan: See you at 12 👩🏽‍💻"
            );
            model.chat.cancel_reply();
        }
    }

    #[test]
    fn a_reader_who_scrolled_away_from_a_match_stays_there() {
        let mut model = ChatModel::default();
        model.filter("maps".into());
        assert!(model.open(0));
        let found = model.start_at();
        assert!(found.is_some() && found != Some(3));
        model.reading = Some((3, 0.5));
        assert_eq!(model.start_at(), Some(3));
    }

    #[test]
    fn leaving_forgets_the_place_the_match_and_the_edit() {
        let mut model = ChatModel::default();
        model.filter("maps".into());
        assert!(model.open(0));
        assert!(model.start_at().is_some());
        model.typed("sent".into(), None);
        model.send();
        model.start_edit(model.rows() - 1);
        model.reading = Some((1, 0.));
        assert!(model.leave());
        assert_eq!(model.start_at(), None);
        assert!(model.edit.is_none());
        assert!(!model.leave());
    }
}
