//! What was open is there again at the next start. A page can end the app, such as by a file that
//! somebody has made for that, and would then do it at every start. So a [`Note`] lies on the disk
//! while the app tries to show it. If the next start finds that, the try ended badly, and the lists
//! are opened instead. An app that the system ended for its memory looks the same.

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

/// Lies on the disk while the app tries to show what was open.
pub struct Note {
    path: PathBuf,
    is_there: bool,
    /// An earlier run has left it, and this one hasn't shown anything yet.
    is_old: bool,
}

fn write(path: &Path) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(path, b"")
}

impl Note {
    /// Takes the place of [`Client::resume`], and has to come before anything else as well.
    /// `path` is a file of the app that nobody else uses. A system can start the app only for a
    /// push, and end it again without a word, so nothing is tried before [`Note::try_now`].
    pub fn begin(path: PathBuf, before: Option<Place>, client: &mut Client) -> Self {
        let is_there = path.exists();
        let before = before.unwrap_or_default();
        let has_pages = before.has_pages();
        if has_pages {
            client.trial = Trial::Waits;
        }
        client.resume(before);
        Self {
            path,
            is_there,
            is_old: is_there && has_pages,
        }
    }

    /// Somebody is about to see the app. Call it before it draws anything for that.
    pub fn try_now(&mut self, client: &mut Client) {
        if !matches!(client.trial, Trial::Waits | Trial::Open(_)) {
            return;
        }
        if std::mem::take(&mut self.is_old) {
            client.give_up_pages(true);
        } else if !self.is_there {
            self.is_there = write(&self.path).is_ok();
            if !self.is_there {
                // Nobody could tell next time that it went wrong.
                client.give_up_pages(false);
            }
        }
    }

    /// Call it after everything that the client did, once its [`Client::place`] is written down.
    pub fn follow(&mut self, client: &Client) {
        let is_over = match client.trial {
            Trial::Over => true,
            Trial::Closes => false,
            // Nobody sees the pages now, so nothing is tried until they do again.
            Trial::Waits | Trial::Open(_) => !client.is_shown && !self.is_old,
        };
        if self.is_there && is_over {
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
    /// The pages of the last run aren't shown. If they have `ended` the app, that is said.
    fn give_up_pages(&mut self, ended: bool) {
        let is_open = matches!(self.trial, Trial::Open(_));
        self.before.close();
        if is_open {
            // Nobody has seen them, because the app has only been in the background.
            self.panes.cut(|_| true);
        }
        self.trial = if ended { Trial::Closes } else { Trial::Over };
        if is_open {
            self.begin_trial();
        }
    }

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
