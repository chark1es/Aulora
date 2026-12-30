//! A card on a board, made from an issue or pull request. Whoever sees the board sees its
//! title from then on, so the person reads first what that is.

use aulora_api::{
    Failure, Id,
    board::{BoardSummary, Column, CreateCard},
    github::{GetPreview, Preview},
};
use aulora_api_client::{News, Reader};
use aulora_client_connections::card::question;
use serde::Deserialize;
use serde_json::Value;

use crate::{Ctx, Part, loaded::Loaded};

const BOARDS: &str = "boards";

fn stream(board: &Id) -> String {
    format!("board:{board}")
}

/// What the form shows, between [`Services::open_making`](crate::Services::open_making) and
/// [`Services::close_making`](crate::Services::close_making).
pub struct Making {
    url: String,
    /// How many views show it.
    views: usize,
    preview: Loaded<Preview>,
    /// Those that can take a card, by name.
    boards: Option<Vec<BoardSummary>>,
    board: Option<Id>,
    columns: Vec<Column>,
    column: Option<String>,
    closed: Option<Failure>,
    list: Option<Reader>,
    one: Option<Reader>,
}

impl Making {
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Nothing until the server has said it.
    pub fn boards(&self) -> Option<&[BoardSummary]> {
        self.boards.as_deref()
    }

    pub fn board(&self) -> Option<&Id> {
        self.board.as_ref()
    }

    /// Those of the chosen board.
    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    pub fn column(&self) -> Option<&str> {
        self.column.as_deref()
    }

    /// What it is called at GitHub, to begin with.
    pub fn title(&self) -> Option<&str> {
        Some(&self.preview.get()?.shared.title)
    }

    /// What others will see. Show it before the card is made. Nothing until that is known.
    pub fn question(&self) -> Option<String> {
        let preview = self.preview.get()?;
        Some(question(preview, "Everyone who can see the board"))
    }

    pub fn problem(&self) -> Option<&Failure> {
        self.preview.problem().or(self.closed.as_ref())
    }

    /// The command, once everything is there that it needs.
    pub(crate) fn command(&self, title: &str) -> Option<CreateCard> {
        self.preview.get()?;
        let title = title.trim();
        if title.is_empty() {
            return None;
        }
        Some(CreateCard {
            board: self.board.clone()?,
            column: self.column.clone()?,
            title: title.to_owned(),
            github_link: Some(self.url.clone()),
        })
    }

    pub(crate) fn open(ctx: &mut Ctx<'_>, url: &str) -> Self {
        let mut preview = Loaded::default();
        preview.asks(ctx.read(&GetPreview { url: url.into() }));
        let followed = ctx.accounts.follow(ctx.number, BOARDS, None, ctx.now);
        let list = ctx.sent(followed);
        ctx.changed(Part::GitHub);
        Self {
            url: url.into(),
            views: 1,
            preview,
            boards: None,
            board: None,
            columns: vec![],
            column: None,
            closed: None,
            list,
            one: None,
        }
    }

    /// Another view shows it too.
    pub(crate) fn join(&mut self, ctx: &mut Ctx<'_>) {
        self.views += 1;
        if self.preview.problem().is_some() {
            let question = GetPreview {
                url: self.url.clone(),
            };
            self.preview.asks(ctx.read(&question));
        }
        ctx.changed(Part::GitHub);
    }

    /// One view is gone. Says whether that was the last.
    pub(crate) fn is_last(&mut self) -> bool {
        self.views = self.views.saturating_sub(1);
        self.views == 0
    }

    pub(crate) fn close(self, ctx: &mut Ctx<'_>) {
        for reader in self.list.into_iter().chain(self.one) {
            ctx.unfollow(reader);
        }
        ctx.changed(Part::GitHub);
    }

    pub(crate) fn choose(&mut self, ctx: &mut Ctx<'_>, board: Option<&Id>) {
        if self.board.as_ref() == board {
            return;
        }
        if let Some(reader) = self.one.take() {
            ctx.unfollow(reader);
        }
        (self.columns, self.column) = (vec![], None);
        self.board = board.cloned();
        if let Some(board) = board {
            let followed = ctx
                .accounts
                .follow(ctx.number, &stream(board), None, ctx.now);
            self.one = ctx.sent(followed);
        }
        ctx.changed(Part::GitHub);
    }

    pub(crate) fn choose_column(&mut self, ctx: &mut Ctx<'_>, column: &str) {
        if self.columns.iter().any(|one| one.id == column) {
            self.column = Some(column.to_owned());
            ctx.changed(Part::GitHub);
        }
    }

    pub(crate) fn hears(&self, on: &str) -> bool {
        on == BOARDS || self.board.as_ref().is_some_and(|board| on == stream(board))
    }

    pub(crate) fn hear(&mut self, ctx: &mut Ctx<'_>, news: &News) {
        match news {
            News::Snapshot { stream, data, .. } if stream == BOARDS => {
                let mut boards = Vec::<BoardSummary>::deserialize(data).unwrap_or_default();
                boards.retain(|board| !board.archived);
                boards.sort_by_key(|board| board.name.to_lowercase());
                let known = |id: &Id| boards.iter().any(|board| board.id == *id);
                let board = self.board.clone().filter(known);
                let board = board.or_else(|| boards.first().map(|board| board.id.clone()));
                (self.boards, self.closed) = (Some(boards), None);
                self.choose(ctx, board.as_ref());
            }
            News::Snapshot { stream, data, .. } if self.hears(stream) => {
                self.take_columns(&data["board"]);
            }
            News::Event {
                stream,
                kind,
                data: Some(data),
                ..
            } if kind == "board" && stream != BOARDS && self.hears(stream) => {
                self.take_columns(data);
            }
            News::Closed { stream, error } if self.hears(stream) => {
                self.closed = Some(error.clone());
                (self.columns, self.column) = (vec![], None);
                if stream == BOARDS {
                    self.boards = Some(vec![]);
                    self.choose(ctx, None);
                }
            }
            _ => return,
        }
        ctx.changed(Part::GitHub);
    }

    fn take_columns(&mut self, board: &Value) {
        self.closed = None;
        self.columns = Vec::deserialize(&board["columns"]).unwrap_or_default();
        let there = |column: &String| self.columns.iter().any(|one| one.id == *column);
        let column = self.column.clone().filter(there);
        self.column = column.or_else(|| Some(self.columns.first()?.id.clone()));
    }

    pub(crate) fn answered(
        &mut self,
        ctx: &mut Ctx<'_>,
        ticket: u64,
        answer: &Result<String, Failure>,
    ) -> bool {
        let own = self.preview.answered(ticket, answer, ctx.server);
        if own {
            ctx.changed(Part::GitHub);
        }
        own
    }
}
