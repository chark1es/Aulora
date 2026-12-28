//! The rows of one screen while they are being put together.

use aulora_account::Account;

use crate::{
    Numbers,
    prose::Line,
    view::{Action, Row},
};

pub(crate) struct List<'a> {
    account: &'a Account,
    numbers: &'a mut Numbers,
    /// Goes in front of every key, because the same one can be on several screens.
    screen: String,
    pub rows: Vec<Row>,
}

impl<'a> List<'a> {
    /// `screen` names it among all of this account.
    pub fn new(account: &'a Account, numbers: &'a mut Numbers, screen: String) -> Self {
        Self {
            account,
            numbers,
            screen,
            rows: vec![],
        }
    }

    /// `key` names it while others come and go.
    pub fn row(
        &mut self,
        key: &str,
        title: impl Into<String>,
        detail: impl Into<String>,
    ) -> &mut Row {
        let key = format!("{} {key}", self.screen);
        self.rows.push(Row {
            id: self.numbers.of(self.account, key),
            title: title.into(),
            detail: detail.into(),
            ..Row::default()
        });
        let last = self.rows.len() - 1;
        &mut self.rows[last]
    }

    /// One that a tap does something with. `spoken` is what a screen reader calls that.
    pub fn tap(
        &mut self,
        key: &str,
        title: impl Into<String>,
        detail: impl Into<String>,
        action: Action,
        spoken: &'static str,
    ) -> &mut Row {
        let row = self.row(key, title, detail);
        row.tap = Some((action, spoken));
        row
    }

    /// What comes after a comma can change, and it stays the same heading.
    pub fn heading(&mut self, title: impl Into<String>) {
        let title = title.into();
        let name = title.split(',').next().unwrap_or_default();
        let key = format!("heading {name}");
        self.row(&key, title, "").is_heading = true;
    }

    /// One row of a longer text.
    pub fn line(&mut self, key: &str, line: Line) -> &mut Row {
        let row = self.row(key, "", "");
        *row = Row {
            id: row.id,
            ..line.into()
        };
        row
    }
}

impl From<Line> for Row {
    fn from(line: Line) -> Self {
        Self {
            detail: line.words,
            is_heading: line.prose.is_heading(),
            depth: line.depth,
            check: line.tick.map(|tick| tick.done),
            prose: Some(line.prose),
            ..Self::default()
        }
    }
}
