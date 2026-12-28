//! The directory's filter, and the matching messages in the conversation a result
//! opened. A list position counts results, so rows and clicks use `hit` to find
//! what is behind one. All of this stays in memory.

use aulora_chat::{Chat, Matches, SearchHit};

#[derive(Default)]
pub struct Search {
    query: String,
    hits: Vec<SearchHit>,
    /// The matching messages in the open conversation, until something is sent.
    found: Option<Matches>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Summary {
    /// The field holds text, even if it is only spaces.
    pub active: bool,
    pub matches: usize,
}

impl Search {
    pub fn set(&mut self, chat: &Chat, query: String) {
        self.query = query;
        self.refresh(chat);
    }

    /// Drafts and sent messages change what matches and what each row shows.
    pub fn refresh(&mut self, chat: &Chat) {
        self.hits = chat.search_hits(&self.query);
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn summary(&self) -> Summary {
        Summary {
            active: !self.query.is_empty(),
            matches: self.hits.len(),
        }
    }

    pub fn hit(&self, position: usize) -> Option<&SearchHit> {
        self.hits.get(position)
    }

    /// Opens the conversation in a row, at its matching message if it has one.
    pub fn open(&mut self, chat: &mut Chat, position: usize) -> bool {
        let Some(hit) = self.hits.get(position) else {
            return false;
        };
        let opened = chat.open(hit.conversation);
        if opened {
            self.found = hit.matches();
        }
        opened
    }

    /// The matching message the reader is at.
    pub fn found(&self) -> Option<usize> {
        self.found.as_ref().map(Matches::current)
    }

    /// Where `found` is among the matches, counted from the oldest, and how many
    /// there are. A single match has nowhere else to go, so it has no place to show.
    pub fn place(&self) -> Option<(usize, usize)> {
        let found = self.found.as_ref().filter(|found| found.len() > 1)?;
        Some((found.position(), found.len()))
    }

    /// Moves `found` to the next match in one direction, around the ends.
    pub fn step(&mut self, newer: bool) {
        if let Some(found) = &mut self.found {
            found.step(newer);
        }
    }

    /// For when something is sent or the conversation is left.
    pub fn forget(&mut self) {
        self.found = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn searched(chat: &Chat, query: &str) -> Search {
        let mut search = Search::default();
        search.set(chat, query.into());
        search
    }

    #[test]
    fn a_filtered_position_opens_the_older_message_it_shows() {
        let mut chat = Chat::default();
        let mut search = searched(&chat, "northern loop");
        let preview = search.hit(0).unwrap().preview.clone().unwrap();
        assert!(preview.contains("northern loop"));
        assert!(!search.open(&mut chat, 1));
        assert_eq!((chat.selected(), search.found()), (None, None));

        assert!(search.open(&mut chat, 0));
        assert_eq!(chat.selected(), Some(2));
        let found = search.found().unwrap();
        assert!(found + 1 < chat.messages().len());
        assert!(chat.messages()[found].body.contains("northern loop"));
        assert_eq!(search.place(), None);

        search.forget();
        assert_eq!(search.found(), None);
        assert_eq!(search.query(), "northern loop");
    }

    #[test]
    fn stepping_visits_every_match_and_leaves_the_draft_alone() {
        let mut chat = Chat::default();
        chat.open(0);
        chat.edit("Offline maps work".into());
        chat.send();
        chat.back();
        let mut search = searched(&chat, "maps");
        assert!(search.open(&mut chat, 0));
        assert_eq!(search.found(), search.hit(0).unwrap().message);
        chat.edit("More maps".into());

        let at = |search: &Search| (search.found().unwrap(), search.place().unwrap());
        assert_eq!(at(&search), (4, (3, 3)));
        for (newer, message, place) in [
            (false, 1, 2),
            (false, 0, 1),
            (false, 4, 3),
            (true, 0, 1),
            (true, 1, 2),
        ] {
            search.step(newer);
            assert_eq!(at(&search), (message, (place, 3)));
            assert!(chat.messages()[message].body.contains("maps"));
        }
        assert_eq!(chat.draft(), "More maps");

        search.forget();
        search.step(true);
        assert_eq!((search.found(), search.place()), (None, None));

        chat.edit(String::new());
        chat.back();
        search.refresh(&chat);
        assert!(search.open(&mut chat, 0));
        assert_eq!(at(&search), (4, (3, 3)));
    }

    #[test]
    fn returning_to_the_results_shows_and_opens_a_new_draft() {
        let mut chat = Chat::default();
        let mut search = searched(&chat, "northern loop");
        chat.open(1);
        chat.edit("Ask about the northern loop".into());
        chat.back();
        search.refresh(&chat);
        assert_eq!(search.summary().matches, 2);
        let preview = search.hit(0).unwrap().preview.as_deref();
        assert_eq!(preview, Some("Draft: Ask about the northern loop"));

        // A draft is already in the message field, so there is nowhere to scroll.
        assert!(search.open(&mut chat, 0));
        assert_eq!((chat.selected(), search.found()), (Some(1), None));
        assert_eq!(search.place(), None);
        assert_eq!(chat.draft(), "Ask about the northern loop");
    }

    #[test]
    fn an_empty_search_or_a_title_opens_the_conversation_normally() {
        let mut chat = Chat::default();
        for (query, matches) in [("", chat.conversations().len()), ("#general", 1)] {
            let mut search = searched(&chat, query);
            let summary = Summary {
                active: !query.is_empty(),
                matches,
            };
            assert_eq!(search.summary(), summary);
            let hit = search.hit(0).unwrap();
            assert_eq!(hit.preview, chat.preview(hit.conversation));
            assert!(search.open(&mut chat, 0));
            assert_eq!(search.found(), None);
            chat.back();
        }
    }
}
