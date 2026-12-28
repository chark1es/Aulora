//! Finding notes by their words.
//!
//! Titles and bodies are sealed and the server keeps no index of their words,
//! because an index would tell what the notes say. Each request opens a page of
//! notes, the last changed first, and ranks them as 1.x did. 1.x stopped after
//! the newest 300 notes and didn't say so. Here `next` leads to the older ones.
use super::read;
use crate::{
    Answer, Error, Result, State, View,
    content::{self, fold, words},
    stored_id,
};
use aulora_api::{
    access::Cursor,
    notes::{NoteHit, SearchNotes, SearchPage},
};
use aulora_crypto::scope;
use std::{cmp::Reverse, collections::HashSet};

/// Notes that one page opens, and the sealed bytes that it reads at most before
/// it stops early.
const SCAN: usize = 300;
const BYTES: usize = 16 << 20;
/// Read together. Long notes add up.
const CHUNK: i64 = 20;
const MAX_QUERY: usize = 200;
/// Characters on each side of the first match.
const AROUND: usize = 60;

type Row = (String, String, String, bool, i64);

fn terms(text: &str) -> Vec<String> {
    let mut terms: Vec<String> = words(text).map(|(_, word)| fold(word)).collect();
    terms.sort();
    terms.dedup();
    terms
}

/// Three for a whole word, less for the start of one, and five more if the title
/// has any of them. Zero is no match.
fn score(terms: &[String], title: &str, body: &str) -> u32 {
    let title: HashSet<String> = words(title).map(|(_, word)| fold(word)).collect();
    let all: HashSet<String> = words(body)
        .map(|(_, word)| fold(word))
        .chain(title.iter().cloned())
        .collect();
    let mut score = 0;
    for term in terms {
        if all.contains(term) {
            score += 3;
        }
        for word in &all {
            if word != term && word.starts_with(term.as_str()) {
                score = score.max(1) + 1;
            }
        }
    }
    let in_title = |term: &String| title.iter().any(|word| word.starts_with(term.as_str()));
    if score > 0 && terms.iter().any(in_title) {
        score += 5;
    }
    score
}

/// The text around the first match in the body, or else its start.
fn snippet(terms: &[String], title: &str, body: &str) -> String {
    let source = if body.trim().is_empty() { title } else { body };
    let at = words(source)
        .find(|(_, word)| {
            let word = fold(word);
            terms.iter().any(|term| word.starts_with(term.as_str()))
        })
        .map_or(0, |(at, _)| at);
    let start = source[..at]
        .char_indices()
        .rev()
        .nth(AROUND - 1)
        .map_or(0, |(start, _)| start);
    let end = source[at..]
        .char_indices()
        .nth(if at == 0 { 2 * AROUND } else { AROUND })
        .map_or(source.len(), |(end, _)| at + end);
    let (before, after) = (
        if start > 0 { "…" } else { "" },
        if end < source.len() { "…" } else { "" },
    );
    format!("{before}{}{after}", source[start..end].trim())
}

fn rank(state: &State, terms: &[String], rows: Vec<Row>) -> Result<Vec<NoteHit>> {
    let mut hits = Vec::new();
    for (id, title, body, archived, updated_at) in rows {
        let id = stored_id(id)?;
        let open = |sealed: &str| content::open(state, scope::NOTE_PAGE, &id, sealed);
        // One that can't be opened can't be found either.
        let (Some(title), Some(body)) = (open(&title), open(&body)) else {
            continue;
        };
        let score = score(terms, &title, &body);
        if score > 0 {
            hits.push(NoteHit {
                snippet: snippet(terms, &title, &body),
                id,
                title,
                score,
                archived,
                updated_at,
            });
        }
    }
    Ok(hits)
}

impl Answer for SearchNotes {
    async fn run(self, view: &mut View) -> Result<SearchPage> {
        read(view).await?;
        content::limit(&self.text, "A search", MAX_QUERY)?;
        let terms = terms(&self.text);
        let mut page = SearchPage {
            hits: Vec::new(),
            scanned: 0,
            next: None,
        };
        if terms.is_empty() {
            return Ok(page);
        }
        let (mut before, mut bytes) = (self.before, 0);
        loop {
            let (at, id) = content::position(before);
            let rows: Vec<Row> = sqlx::query_as(
                "SELECT id, title, body, archived, updated_at FROM notes
                 WHERE $1::bigint IS NULL OR (updated_at, id) < ($1, $2)
                 ORDER BY updated_at DESC, id DESC LIMIT $3",
            )
            .bind(at)
            .bind(id)
            .bind(CHUNK)
            .fetch_all(view.db())
            .await?;
            let last = rows.len() < CHUNK as usize;
            before = rows.last().map(|row| Cursor {
                at: row.4,
                id: row.0.clone(),
            });
            page.scanned += rows.len();
            bytes += rows.iter().map(|row| row.2.len()).sum::<usize>();
            // Opening and reading long notes would hold up other requests.
            let (state, wanted) = (view.state.clone(), terms.clone());
            let hits = tokio::task::spawn_blocking(move || rank(&state, &wanted, rows))
                .await
                // The cause could quote a note.
                .map_err(|_| Error::Internal(anyhow::anyhow!("a search panicked")))??;
            page.hits.extend(hits);
            if last {
                break;
            }
            if page.scanned >= SCAN || bytes >= BYTES {
                page.next = before;
                break;
            }
        }
        page.hits
            .sort_by_key(|hit| Reverse((hit.score, hit.updated_at)));
        Ok(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(query: &str, title: &str, body: &str) -> u32 {
        score(&terms(query), title, body)
    }

    #[test]
    fn whole_words_beat_beginnings_and_titles_beat_bodies() {
        assert_eq!(found("milk", "Groceries", "milk and eggs"), 3);
        assert_eq!(found("mil", "Groceries", "milk and eggs"), 2);
        assert_eq!(found("roadmap", "Roadmap", "planning"), 8);
        assert_eq!(found("ilk", "Groceries", "milk"), 0);
        assert_eq!(found("milk eggs", "Groceries", "milk and eggs"), 6);
        assert_eq!(found("milk tea", "Groceries", "milk and eggs"), 3);
        assert_eq!(found("CAFÉ", "", "cafe\u{301}"), 3);
        assert_eq!(found("a", "Groceries", "milk and eggs"), 2);
        assert!(terms(" .,! ").is_empty());
    }

    #[test]
    fn a_snippet_shows_the_match_in_whole_characters() {
        let body = format!("{} needle {}", "é ".repeat(100), "ü ".repeat(100));
        let text = snippet(&terms("need"), "Title", &body);
        assert!(text.starts_with('…') && text.ends_with('…'), "{text}");
        assert!(text.contains("needle"));
        assert!(text.chars().count() <= 2 * AROUND + 2);
        assert_eq!(snippet(&terms("title"), "Title", " "), "Title");
        assert_eq!(snippet(&terms("title"), "Title", "short"), "short");
    }
}
