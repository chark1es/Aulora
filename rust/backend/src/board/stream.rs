//! The live feeds: the list of boards, one board, and one card.
use super::{
    boards::{summary, whole},
    cards, comments, load_boards, see, viewer,
};
use crate::{
    Error, Event, Result, Stream, View,
    access::{Permission, superseded},
};
use aulora_api::{
    Id,
    board::{
        BoardChange, BoardSnapshot, BoardSummary, CardChange, CardSnapshot, ColumnOrder,
        CommentChange,
    },
};
use serde_json::Value;
use std::collections::HashMap;

fn key(key: &str) -> Result<Id> {
    Id::new(key).ok_or_else(Error::not_found)
}

fn subject(event: &Event) -> Option<Id> {
    Id::new(event.data["id"].as_str()?)
}

/// The subjects of one kind of event, each once.
fn subjects(events: &[Event], kind: &str) -> Vec<Id> {
    (0..events.len())
        .filter(|at| events[*at].kind == kind && !superseded(events, *at))
        .filter_map(|at| subject(&events[at]))
        .collect()
}

pub(super) struct Boards;
impl Stream for Boards {
    const PREFIX: &'static str = super::BOARDS;

    async fn authorize(view: &mut View, key: &str) -> Result<()> {
        if !key.is_empty() {
            return Err(Error::not_found());
        }
        let (user, now) = (view.caller.user.clone(), view.now);
        viewer(view.db(), &user, now).await?;
        Ok(())
    }

    async fn snapshot(view: &mut View, _: &str) -> Result<Value> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let member = viewer(view.db(), &user, now).await?;
        let boards: Vec<BoardSummary> = load_boards(view.db(), None)
            .await?
            .iter()
            .filter(|board| board.shows(&member))
            .map(|board| summary(&state, board))
            .collect();
        Ok(serde_json::to_value(boards)?)
    }

    async fn hydrate(view: &mut View, _: &str, events: &[Event]) -> Result<Vec<Option<Value>>> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let member = viewer(view.db(), &user, now).await?;
        let wanted = super::texts_of(&subjects(events, "board"));
        let mut seen = HashMap::new();
        for board in load_boards(view.db(), Some(&wanted)).await? {
            if board.shows(&member) {
                seen.insert(board.id.clone(), summary(&state, &board));
            }
        }
        let mut data = Vec::with_capacity(events.len());
        for event in events {
            let Some(id) = subject(event) else {
                data.push(None);
                continue;
            };
            let board = seen.get(&id).cloned();
            // Those who could see it learn that it is gone. The others don't
            // even learn that there was one.
            let told = match &event.data["gone"] {
                Value::Bool(all) => *all,
                Value::Array(people) => {
                    member.has(Permission::ManageKanban)
                        || people.iter().any(|person| person == user.as_str())
                }
                _ => false,
            };
            data.push(match board.is_some() || told {
                true => Some(serde_json::to_value(BoardChange { id, board })?),
                false => None,
            });
        }
        Ok(data)
    }
}

pub(super) struct Board;
impl Stream for Board {
    const PREFIX: &'static str = "board";

    async fn authorize(view: &mut View, board: &str) -> Result<()> {
        let (user, now) = (view.caller.user.clone(), view.now);
        see(view.db(), &user, &key(board)?, now).await?;
        Ok(())
    }

    async fn snapshot(view: &mut View, board: &str) -> Result<Value> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let (_, board) = see(view.db(), &user, &key(board)?, now).await?;
        let cards = cards::of_board(view.db(), &board.id)
            .await?
            .into_iter()
            .map(|card| {
                let texts = card.texts(&state);
                cards::summary(card, texts.as_ref())
            })
            .collect();
        Ok(serde_json::to_value(BoardSnapshot {
            board: whole(&state, board),
            cards,
        })?)
    }

    async fn hydrate(view: &mut View, board: &str, events: &[Event]) -> Result<Vec<Option<Value>>> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let id = key(board)?;
        // Read once for the whole batch, not once for each event.
        let mut found = HashMap::new();
        for card in cards::load(view.db(), &subjects(events, "card")).await? {
            if card.board == id {
                let texts = card.texts(&state);
                found.insert(card.id.clone(), cards::summary(card, texts.as_ref()));
            }
        }
        let mut data = Vec::with_capacity(events.len());
        for (at, event) in events.iter().enumerate() {
            if superseded(events, at) {
                data.push(None);
                continue;
            }
            data.push(match event.kind.as_str() {
                "board" => {
                    let (_, board) = see(view.db(), &user, &id, now).await?;
                    Some(serde_json::to_value(whole(&state, board))?)
                }
                "card" => match subject(event) {
                    Some(id) => {
                        let card = found.remove(&id);
                        Some(serde_json::to_value(CardChange { id, card })?)
                    }
                    None => None,
                },
                "column" => match event.data["id"].as_str() {
                    Some(column) => {
                        let cards = cards::order(view.db(), &id, column).await?;
                        let ids = cards.into_iter().map(|(id, _)| crate::stored_id(id));
                        Some(serde_json::to_value(ColumnOrder {
                            column: column.into(),
                            cards: ids.collect::<Result<_>>()?,
                        })?)
                    }
                    None => None,
                },
                _ => None,
            });
        }
        Ok(data)
    }
}

pub(super) struct Card;
impl Stream for Card {
    const PREFIX: &'static str = "card";

    async fn authorize(view: &mut View, card: &str) -> Result<()> {
        let (user, now) = (view.caller.user.clone(), view.now);
        cards::look(view.db(), &user, &key(card)?, now).await?;
        Ok(())
    }

    async fn snapshot(view: &mut View, card: &str) -> Result<Value> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let id = key(card)?;
        let (_, _, card) = cards::look(view.db(), &user, &id, now).await?;
        Ok(serde_json::to_value(CardSnapshot {
            card: cards::whole(&state, card),
            comments: comments::page(&state, view.db(), &id, None).await?,
            activity: comments::history(&state, view.db(), &id, None).await?,
        })?)
    }

    async fn hydrate(view: &mut View, card: &str, events: &[Event]) -> Result<Vec<Option<Value>>> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        let id = key(card)?;
        let wanted = super::texts_of(&subjects(events, "comment"));
        let mut found = HashMap::new();
        if !wanted.is_empty() {
            for comment in comments::load(&state, view.db(), &id, wanted).await? {
                found.insert(comment.id.clone(), comment);
            }
        }
        let wanted = super::texts_of(&subjects(events, "activity"));
        let mut lines = HashMap::new();
        if !wanted.is_empty() {
            for line in comments::history(&state, view.db(), &id, Some(wanted)).await? {
                lines.insert(line.id.clone(), line);
            }
        }
        let mut data = Vec::with_capacity(events.len());
        for (at, event) in events.iter().enumerate() {
            if superseded(events, at) {
                data.push(None);
                continue;
            }
            data.push(match (event.kind.as_str(), subject(event)) {
                ("card", _) => {
                    let (_, _, card) = cards::look(view.db(), &user, &id, now).await?;
                    Some(serde_json::to_value(cards::whole(&state, card))?)
                }
                ("comment", Some(id)) => {
                    let comment = found.remove(&id);
                    Some(serde_json::to_value(CommentChange { id, comment })?)
                }
                ("activity", Some(id)) => {
                    lines.remove(&id).map(serde_json::to_value).transpose()?
                }
                _ => None,
            });
        }
        Ok(data)
    }
}
