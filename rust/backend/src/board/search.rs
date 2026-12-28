//! Finding cards on every board that someone may see.
//!
//! Titles and descriptions are sealed, so the database can only filter by the
//! other fields. The server opens the cards that are left, a page at a time,
//! and looks for the text itself. It keeps no index of the words.
use super::{
    cards::{self, Card},
    see, viewer,
};
use crate::{
    Answer, Error, Result, View,
    access::Permission,
    content::{self, fold},
};
use aulora_api::{
    access::Cursor,
    board::{CardHit, CardPage, SearchCards},
};
use sqlx::AssertSqlSafe;

/// How many cards one page opens.
const SCAN: i64 = 100;

impl Answer for SearchCards {
    async fn run(self, view: &mut View) -> Result<CardPage> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let member = viewer(view.db(), &user, now).await?;
        if let Some(board) = &self.board {
            see(view.db(), &user, board, now).await?;
        }
        if self.text.len() > 1000
            || self.assignees.len().max(self.labels.len()) > 200
            || self.priorities.len() > 5
        {
            return Err(Error::invalid("That search is too long."));
        }
        let priorities: Vec<&str> = self
            .priorities
            .iter()
            .map(|priority| cards::priority_name(*priority))
            .collect();
        let (at, id) = content::position(self.before);
        let sql = format!(
            "{} JOIN boards b ON b.id = c.board_id
             WHERE b.deleted_at IS NULL AND ($1::text IS NULL OR b.id = $1)
             AND (NOT b.private OR $2 OR EXISTS (SELECT 1 FROM board_members m
                WHERE m.board_id = b.id AND m.user_id = $3))
             AND (c.archived OR ($1::text IS NULL AND b.archived)) = $4
             AND ((cardinality($5::text[]) = 0 AND NOT $6) OR c.assignees && $5
                OR ($6 AND cardinality(c.assignees) = 0))
             AND (cardinality($7::text[]) = 0 OR c.label_ids && $7)
             AND (cardinality($8::text[]) = 0 OR c.priority = ANY($8))
             AND ($9::bigint IS NULL OR (c.updated_at, c.id) < ($9, $10))
             ORDER BY c.updated_at DESC, c.id DESC LIMIT $11",
            cards::SELECT
        );
        let mut found: Vec<Card> = sqlx::query_as(AssertSqlSafe(sql))
            .bind(self.board.as_ref().map(|id| id.as_str()))
            .bind(member.has(Permission::ManageKanban))
            .bind(user.as_str())
            .bind(self.archived)
            .bind(super::texts_of(&self.assignees))
            .bind(self.unassigned)
            .bind(self.labels)
            .bind(priorities)
            .bind(at)
            .bind(id)
            .bind(SCAN + 1)
            .fetch_all(view.db())
            .await?;
        let more = found.len() > SCAN as usize;
        found.truncate(SCAN as usize);
        let next = found.last().filter(|_| more).map(|last| {
            let (at, id) = last.place();
            Cursor { at, id }
        });
        let wanted = fold(self.text.trim());
        let hits = found
            .into_iter()
            .filter_map(|card| {
                let texts = card.texts(&state);
                let matches = wanted.is_empty()
                    || texts.as_ref().is_some_and(|texts| {
                        fold(&texts.title).contains(&wanted) || fold(&texts.notes).contains(&wanted)
                    });
                matches.then(|| CardHit {
                    board: card.board.clone(),
                    card: cards::summary(card, texts.as_ref()),
                })
            })
            .collect();
        Ok(CardPage { hits, next })
    }
}
