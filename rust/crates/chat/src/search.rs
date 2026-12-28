//! One row per conversation. Keep the preview and the optional message to
//! open together, so a match in an old message never opens at an unrelated row.
use super::{Chat, DIRECTORY, ME, Message};
use std::{ops::Range, sync::Arc};

/// A snapshot of matching rows in reading order. Clones share the row numbers
/// but navigate independently. Sends and edits leave these indices valid, but an
/// edit can change which rows match, so search again after one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Matches {
    rows: Arc<[usize]>,
    cursor: usize,
}

impl Matches {
    /// Start at the newest match. Empty searches have no cursor.
    pub fn new(rows: Vec<usize>) -> Option<Self> {
        let cursor = rows.len().checked_sub(1)?;
        Some(Self {
            rows: rows.into(),
            cursor,
        })
    }

    pub fn rows(&self) -> &[usize] {
        &self.rows
    }
    pub fn current(&self) -> usize {
        self.rows[self.cursor]
    }
    pub fn position(&self) -> usize {
        self.cursor + 1
    }
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn step(&mut self, newer: bool) -> usize {
        let count = self.len();
        self.cursor = (self.cursor + if newer { 1 } else { count - 1 }) % count;
        self.current()
    }

    /// Keep a selected row when an updated set still contains it.
    pub fn select(&mut self, row: usize) {
        if let Ok(cursor) = self.rows.binary_search(&row) {
            self.cursor = cursor;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    pub conversation: usize,
    /// Index into this conversation's history for this session. Rows never move.
    pub message: Option<usize>,
    pub preview: Option<String>,
    matches: Option<Matches>,
}

impl SearchHit {
    pub fn matches(&self) -> Option<Matches> {
        self.matches.clone()
    }
}

impl Chat {
    /// A matching draft wins. Otherwise show the newest matching message,
    /// or the ordinary directory row for a title-only match.
    pub fn search_hits(&self, query: &str) -> Vec<SearchHit> {
        let query = query.trim().to_lowercase();
        self.threads
            .iter()
            .enumerate()
            .filter_map(|(conversation, thread)| {
                let title = DIRECTORY[conversation].title;
                let ordinary = || SearchHit {
                    conversation,
                    message: None,
                    matches: None,
                    preview: self.preview(conversation),
                };
                if query.is_empty() {
                    return Some(ordinary());
                }
                if let Some(body) = matching_text(&thread.draft, &query) {
                    return Some(SearchHit {
                        conversation,
                        message: None,
                        matches: None,
                        preview: Some(line("Draft", body)),
                    });
                }
                let title_matches = title.to_lowercase().contains(&query);
                let messages = thread.history.messages();
                if let Some(matches) = message_matches(messages, title, &query) {
                    let index = matches.current();
                    let message = &messages[index];
                    let body = matching_text(&message.body, &query).unwrap_or(&message.body);
                    let sender = if message.author != title
                        && message.author.to_lowercase().contains(&query)
                    {
                        message.author
                    } else {
                        prefix(message, title)
                    };
                    return Some(SearchHit {
                        conversation,
                        message: Some(index),
                        matches: Some(matches),
                        preview: Some(line(sender, body)),
                    });
                }
                title_matches.then(ordinary)
            })
            .collect()
    }

    /// Matching messages in the open conversation, even when its draft also
    /// matches. A blank query matches none.
    pub fn selected_matches(&self, query: &str) -> Option<Matches> {
        let index = self.selected?;
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return None;
        }
        let messages = self.threads[index].history.messages();
        message_matches(messages, DIRECTORY[index].title, &query)
    }

    pub fn preview(&self, index: usize) -> Option<String> {
        let thread = self.threads.get(index)?;
        if !thread.draft.trim().is_empty() {
            return Some(line("Draft", &thread.draft));
        }
        let message = thread.history.messages().last()?;
        Some(line(
            prefix(message, DIRECTORY[index].title),
            message.unquoted(),
        ))
    }
}

/// The caller passes a lowercase query that isn't empty.
fn message_matches(messages: &[Message], title: &str, query: &str) -> Option<Matches> {
    let rows = messages
        .iter()
        .enumerate()
        .filter_map(|(index, message)| {
            // A direct conversation already names the sender in its title.
            let sender = message.author != title && message.author.to_lowercase().contains(query);
            (sender || message.body.to_lowercase().contains(query)).then_some(index)
        })
        .collect();
    Matches::new(rows)
}

fn prefix(message: &Message, title: &str) -> &'static str {
    match message.author {
        ME => "You",
        name if name == title => "",
        name => name,
    }
}

fn line(prefix: &str, body: &str) -> String {
    let mut line = String::new();
    if !prefix.is_empty() {
        line.push_str(prefix);
        line.push(':');
    }
    for word in body.split_whitespace() {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    line
}

/// Byte ranges in the original text. The query must already be lowercase.
/// Unicode lowercase can expand a character, so folded byte offsets cannot
/// be used to index the original string directly.
pub fn match_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    ranges(text, query, usize::MAX)
}

fn ranges(text: &str, query: &str, limit: usize) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    let folded = text.to_lowercase();
    let mut ranges: Vec<_> = folded
        .match_indices(query)
        .take(limit)
        .map(|(at, _)| at..at + query.len())
        .collect();
    if ranges.is_empty() || text.is_ascii() {
        return ranges;
    }
    let mut pos = 0;
    let mut chars = text.char_indices().peekable();
    for range in &mut ranges {
        let start = range.start;
        while let Some(&(at, ch)) = chars.peek() {
            let next = pos + ch.to_lowercase().map(char::len_utf8).sum::<usize>();
            if pos <= start && start < next {
                range.start = at;
            }
            if range.end <= next {
                range.end = at + ch.len_utf8();
                break;
            }
            chars.next();
            pos = next;
        }
    }
    ranges
}

/// Return enough context to show a late match in a truncated preview.
/// The caller passes a lowercase query.
pub fn matching_text<'a>(text: &'a str, query: &str) -> Option<&'a str> {
    let at = ranges(text, query, 1).first()?.start;
    if at < 36 {
        return Some(text);
    }
    let start = text[..at]
        .char_indices()
        .rev()
        .take(15)
        .find(|(_, c)| c.is_whitespace())
        .map_or(at, |(i, _)| i);
    Some(&text[start..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_wrap_in_reading_order_without_sharing_the_cursor() {
        let mut chat = Chat::default();
        chat.open(1);
        for text in ["map map", "other", "map"] {
            chat.edit(text.into());
            chat.send();
        }
        let hit = chat
            .search_hits("map")
            .into_iter()
            .find(|h| h.conversation == 1)
            .unwrap();
        let mut cursor = hit.matches().unwrap();
        assert_eq!(
            (cursor.current(), cursor.position(), cursor.len()),
            (4, 3, 3)
        );
        assert_eq!(cursor.step(true), 1);
        assert_eq!(cursor.step(false), 4);
        assert_eq!(cursor.step(false), 2);
        assert_eq!(hit.matches().unwrap().current(), 4);
        assert!(chat.search_hits("#general")[0].matches().is_none());
    }

    #[test]
    fn expanded_lowercase_offsets_stay_on_original_characters() {
        let text = "İİ and 🗺 Åå";
        assert_eq!(match_ranges(text, "i"), [0..2, 2..4]);
        let found: Vec<_> = match_ranges(text, "å")
            .into_iter()
            .map(|range| &text[range])
            .collect();
        assert_eq!(found, ["Å", "å"]);
    }

    #[test]
    fn previews_and_taps_agree_for_sender_body_and_draft() {
        let mut chat = Chat::default();
        let hit = chat.search_hits("packing list").pop().unwrap();
        assert_eq!((hit.conversation, hit.message), (1, Some(0)));
        assert!(hit.preview.unwrap().contains("packing list"));
        assert_eq!(chat.search_hits("Mira")[0].message, Some(0));
        assert_eq!(chat.search_hits("theo")[1].message, None);
        chat.open(1);
        chat.edit("Updated packing list".into());
        let draft = chat.search_hits("packing list").pop().unwrap();
        assert_eq!(draft.message, None);
        assert_eq!(
            draft.preview.as_deref(),
            Some("Draft: Updated packing list")
        );
        // The open conversation still finds its messages behind that draft.
        let behind = chat.selected_matches("packing list").unwrap();
        assert_eq!((behind.current(), behind.len()), (0, 1));
        chat.send();
        let newest = chat.search_hits("packing list").pop().unwrap();
        assert_eq!(newest.message, Some(chat.messages().len() - 1));
        assert_eq!(newest.preview.as_deref(), Some("You: Updated packing list"));
    }

    #[test]
    fn an_edit_changes_what_search_and_the_directory_find() {
        let mut chat = Chat::default();
        chat.open(1);
        chat.edit("northern loop".into());
        chat.send();
        let sent = chat.messages().len() - 1;
        assert!(chat.replace_sent(sent, "northern loop", "southern ridge".into()));
        assert!(
            !chat
                .search_hits("northern")
                .iter()
                .any(|h| h.conversation == 1)
        );
        let hit = chat.search_hits("southern").pop().unwrap();
        assert_eq!((hit.conversation, hit.message), (1, Some(sent)));
        assert_eq!(hit.preview.as_deref(), Some("You: southern ridge"));
        assert_eq!(chat.preview(1).as_deref(), Some("You: southern ridge"));
    }

    #[test]
    fn a_late_match_in_expanding_unicode_keeps_the_original_spelling() {
        let mut chat = Chat::default();
        chat.open(2);
        chat.edit(format!("{}\nÅlesund meeting", "İ🗺️".repeat(65)));
        chat.send();
        let hit = chat.search_hits("ålesund").pop().unwrap();
        assert_eq!(hit.preview.as_deref(), Some("You: Ålesund meeting"));
        assert_eq!(hit.message, Some(chat.messages().len() - 1));
    }
}
