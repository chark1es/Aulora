//! What was open is there again at the next start. A page can end the app, such as by a file that
//! somebody has made for that, and would then do it at every start. So a [`Note`] lies on the disk
//! while the app tries. If the next start finds it, that try ended badly, and the lists are opened
//! instead. An app that the system ended for its memory looks the same.

use std::{
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};

use aulora_account::Now;

use crate::{Client, Place};

/// How long pages have to be on the screen until the app trusts them.
pub(crate) const SETTLED: u64 = 10_000;
pub(crate) const CLOSED: &str =
    "The last page was closed, because Aulora ended while showing it. You can open it again.";

/// How far the app is with what the last run left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Trial {
    /// There is nothing to try, or it went well.
    #[default]
    Over,
    /// It opens the pages as soon as the accounts are here.
    Waits,
    /// It doesn't open them, and says so then.
    Closes,
    /// They are open, and on the screen since then.
    Open(Option<u64>),
}

/// Lies on the disk while the app tries to open what was open.
pub struct Note {
    path: PathBuf,
    is_there: bool,
}

fn write(path: &Path) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(path, b"")
}

impl Note {
    /// Takes the place of [`Client::resume`], and has to come before anything else as well.
    /// `path` is a file of the app that nobody else uses.
    pub fn begin(path: PathBuf, before: Option<Place>, client: &mut Client) -> Self {
        let has_failed = path.exists();
        let mut before = before.unwrap_or_default();
        let mut is_there = has_failed;
        if before.has_pages() {
            if has_failed {
                before.close();
                client.trial = Trial::Closes;
            } else if write(&path).is_ok() {
                is_there = true;
                client.trial = Trial::Waits;
            } else {
                // Nobody could tell next time that it went wrong.
                before.close();
            }
        }
        client.resume(before);
        Self { path, is_there }
    }

    /// Call it after everything that the client did, once its [`Client::place`] is written down.
    pub fn follow(&mut self, client: &Client) {
        if self.is_there && client.trial == Trial::Over {
            let gone = fs::remove_file(&self.path);
            // If that fails, the next call tries again.
            self.is_there = gone.is_err_and(|why| why.kind() != ErrorKind::NotFound);
        }
    }
}

impl Place {
    fn has_pages(&self) -> bool {
        self.0.has_any()
    }

    /// Leaves only which workspace it was.
    fn close(&mut self) {
        self.0.cut(|_| true);
    }
}

impl Client {
    /// The accounts are here, and so are the pages, if they were to be opened.
    pub(crate) fn begin_trial(&mut self) {
        match std::mem::take(&mut self.trial) {
            Trial::Waits => self.trial = Trial::Open(None),
            Trial::Closes if !self.accounts.all().is_empty() => self.tell(CLOSED),
            Trial::Closes | Trial::Over | Trial::Open(_) => {}
        }
    }

    /// Ends the trial once the pages were on the screen for long enough, or once someone has gone
    /// back from them to a list.
    pub(crate) fn follow_trial(&mut self, now: Now) {
        let Trial::Open(since) = self.trial else {
            return;
        };
        let here = self.panes.here();
        let is_at_list = here.is_none_or(|here| self.panes.open(here).is_empty());
        if is_at_list || since.is_some_and(|since| now.ticks >= since + SETTLED) {
            self.trial = Trial::Over;
        } else if self.is_shown && since.is_none() {
            self.trial = Trial::Open(Some(now.ticks));
        }
    }

    /// Someone left the app in the usual way.
    pub(crate) fn leave_trial(&mut self) {
        if matches!(self.trial, Trial::Open(_)) {
            self.trial = Trial::Over;
        }
    }

    pub(crate) fn trial_wake(&self) -> Option<u64> {
        match self.trial {
            Trial::Open(since) => Some(since? + SETTLED),
            Trial::Over | Trial::Waits | Trial::Closes => None,
        }
    }
}
