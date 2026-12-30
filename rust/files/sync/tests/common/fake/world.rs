//! What happens in Drive besides Aulora: other users, sharing, removal, purges.

use super::{
    Fake,
    state::{Entry, File, Grant, Rev, Write, Writer},
};
use crate::common::runner;
use aulora_drive_sync::{Account, Grantee, Role};

/// `grant-mira`, and `grant-mira-2` after she connects again, are Mira's.
pub(super) fn account_of(grant: &str) -> Account {
    let name = grant.trim_start_matches("grant-");
    let name = name.split('-').next().unwrap_or(name);
    Account {
        id: format!("account-{name}"),
        address: format!("{name}@example.test"),
    }
}

/// Milliseconds since 1970 as Drive writes them, from 2026 on. Good to 2099,
/// where every fourth year is a leap year.
pub fn rfc3339(ms: i64) -> String {
    let (days, of_day) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    // From 1 March 2024, so that a leap day ends its cycle.
    let since = days - 19_783;
    let year = (4 * since + 3) / 1461;
    let of_year = since - year * 1461 / 4;
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let (month, year) = match month < 10 {
        true => (month + 3, 2024 + year),
        false => (month - 9, 2025 + year),
    };
    let (seconds, ms) = (of_day / 1000, of_day % 1000);
    let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{ms:03}Z")
}

/// The other way, for a time of that form.
fn millis(text: &str) -> Option<i64> {
    let part = |from: usize, to: usize| text.get(from..to)?.parse::<i64>().ok();
    let (year, month, day) = (part(0, 4)?, part(5, 7)?, part(8, 10)?);
    let (month, year) = match month > 2 {
        true => (month - 3, year - 2024),
        false => (month + 9, year - 2025),
    };
    let days = 19_783 + year * 1461 / 4 + (153 * month + 2) / 5 + day - 1;
    let of_day = part(11, 13)? * 3_600_000 + part(14, 16)? * 60_000 + part(17, 19)? * 1000;
    (year < 75)
        .then(|| Some(days * 86_400_000 + of_day + part(20, 23)?))
        .flatten()
}

impl Fake {
    /// A new file in My Drive or a shared drive, shared with `grant`.
    pub fn create(&self, id: &str, drive: Option<&str>, grant: &str, bytes: &[u8]) {
        let file = File {
            id: id.into(),
            name: format!("{id}.pdf"),
            drive: drive.map(str::to_owned),
            revisions: Vec::new(),
            version: 10,
            trashed: false,
            can_modify: true,
            can_share: true,
            google: false,
            permissions: Vec::new(),
            made_by: None,
            past: Vec::new(),
            stale_left: 0,
            stale_at: 0,
        };
        self.state().files.insert(id.into(), file);
        self.share(grant, id);
        // On a shared drive the holder is a member like the others.
        let role = match drive {
            Some(_) => Role::Organizer,
            None => Role::Owner,
        };
        let holder = account_of(grant).address;
        self.allow(id, Grantee::User(holder), role);
        self.write(id, bytes, Writer::Other("owner".into()));
    }

    /// `drive.file`: a grant reaches only files picked or created with it.
    pub fn share(&self, grant: &str, file: &str) {
        let account = account_of(grant);
        let mut state = self.state();
        let grant = state.grants.entry(grant.into()).or_insert_with(|| Grant {
            files: Default::default(),
            lost: Default::default(),
            revoked: false,
            account,
        });
        grant.files.insert(file.into());
        grant.lost.remove(file);
    }

    /// Another user's content write. Returns the new revision's ID.
    pub fn edit(&self, file: &str, bytes: &[u8]) -> String {
        self.write(file, bytes, Writer::Other("writer-b".into()))
    }

    /// The same by somebody whose account Drive names.
    pub fn edit_by(&self, file: &str, bytes: &[u8], account: &str) -> String {
        self.write(file, bytes, Writer::Other(account.into()))
    }

    pub(super) fn write(&self, file: &str, bytes: &[u8], writer: Writer) -> String {
        let now = self.clock.now();
        let mut state = self.state();
        let id = format!("r{:05}", state.next_id);
        state.next_id += 1;
        let missed = state.chance(u64::from(state.stale_reads) + 1) as u32;
        let hidden = state.chance(3) == 1;
        let listed_from = now + if hidden { state.listing_lag_ms } else { 0 };
        let ties = state.ties;
        let unknown_left = state.chance(u64::from(state.unknown_reads) + 1) as u32;
        let old_left = state.chance(u64::from(state.old_copies) + 1) as u32;
        let purge_at = state.purge_at;
        let entry = state.files.get_mut(file).expect("a known file");
        // Drive's own clock never gives two writes of a file one time.
        let last = entry.revisions.last().and_then(|r| millis(&r.modified));
        let modified = match last.filter(|_| !ties) {
            Some(last) => now.max(last + 1),
            None => now,
        };
        let displaced = entry
            .revisions
            .iter()
            .rev()
            .find(|r| !r.gone)
            .map(|r| r.id.clone());
        entry.revisions.push(Rev {
            id: id.clone(),
            bytes: bytes.to_vec(),
            modified: rfc3339(modified),
            made: rfc3339(modified),
            user: match &writer {
                Writer::Aulora(_) => Some("holder".into()),
                Writer::Other(name) => Some(name.clone()),
            },
            gone: false,
            listed_from,
            pinned: false,
            pin_shown_from: 0,
            unknown_left,
            old_left,
        });
        entry.purge(purge_at);
        entry.version += 2;
        entry.past.push((id.clone(), entry.version));
        entry.lag(missed);
        runner::tell(|| format!("  Drive has {id} by {writer:?}, for {missed} reads unseen"));
        state.history.push(Write {
            file: file.into(),
            revision: id.clone(),
            writer,
            displaced,
            at: now,
            sent_seq: None,
        });
        drop(state);
        self.changed(file, false);
        id
    }

    /// A write whose client set the file's modified time (fact W).
    pub fn edit_timed(&self, file: &str, bytes: &[u8], time: &str) -> String {
        let id = self.edit(file, bytes);
        let mut state = self.state();
        let entry = state.files.get_mut(file).unwrap();
        let last = entry.revisions.last_mut().unwrap();
        (last.modified, last.made) = (time.into(), time.into());
        id
    }

    /// A change entry that shows `revision` as head at `version` (A9).
    pub fn report(&self, file: &str, revision: &str, version: i64) {
        let mut state = self.state();
        let entry = state.files[file].clone();
        let log = entry.drive.clone().unwrap_or_else(|| "user".into());
        let then = Some(entry.head_as(revision, version));
        let seq = state.next_seq;
        state.next_seq += 1;
        state.changes_show_past = true;
        state.logs.entry(log).or_default().push(Entry {
            seq,
            at: self.clock.now(),
            file: file.into(),
            removed: false,
            then,
        });
    }

    /// A change that is not content: `version` moves, the head does not.
    pub fn touch(&self, file: &str) {
        let mut state = self.state();
        let entry = state.files.get_mut(file).expect("a known file");
        entry.version += 1;
        let past = (entry.head_rev().id.clone(), entry.version);
        entry.past.push(past);
        entry.lag(0);
        drop(state);
        self.changed(file, false);
    }

    pub fn changed(&self, file: &str, removed: bool) {
        let mut state = self.state();
        let entry = state.files.get(file).expect("a known file");
        let log = entry.drive.clone().unwrap_or_else(|| "user".into());
        let then = (!removed).then(|| entry.head());
        let seq = state.next_seq;
        state.next_seq += 1;
        let coalesce = state.coalesce;
        let entries = state.logs.entry(log).or_default();
        if coalesce {
            entries.retain(|e| e.file != file);
        }
        entries.push(Entry {
            seq,
            at: self.clock.now(),
            file: file.into(),
            removed,
            then,
        });
    }

    pub fn trash(&self, file: &str) {
        self.state().files.get_mut(file).unwrap().trashed = true;
        self.touch(file);
    }

    /// Unshared or deleted: the grant no longer reaches it.
    pub fn remove(&self, file: &str) {
        for grant in self.state().grants.values_mut() {
            if grant.files.remove(file) {
                grant.lost.insert(file.into());
            }
        }
        self.changed(file, true);
    }

    /// Purge or delete a revision that is not the head (facts B, C and F).
    pub fn purge(&self, file: &str, revision: &str) {
        let mut state = self.state();
        let entry = state.files.get_mut(file).unwrap();
        assert!(entry.head_rev().id != revision, "the head is never purged");
        entry
            .revisions
            .iter_mut()
            .find(|r| r.id == revision)
            .unwrap()
            .gone = true;
    }

    /// Leave a revision out of every listing from now on (fact H).
    pub fn hide(&self, revision: &str) {
        self.state().hidden.insert(revision.into());
    }

    /// Every replica and the Changes log have caught up, for good.
    pub fn settle(&self) {
        let mut state = self.state();
        (state.changes_lag_ms, state.stale_reads) = (0, 0);
        (state.pin_lag_ms, state.unknown_reads, state.old_copies) = (0, 0, 0);
        for file in state.files.values_mut() {
            file.stale_left = 0;
            for revision in &mut file.revisions {
                (revision.unknown_left, revision.old_left) = (0, 0);
                revision.pin_shown_from = 0;
            }
        }
    }

    /// Listings leave nothing out any more.
    pub fn list_everything(&self) {
        let mut state = self.state();
        state.hidden.clear();
        state.listing_lag_ms = 0;
        for file in state.files.values_mut() {
            for revision in &mut file.revisions {
                revision.listed_from = 0;
            }
        }
    }

    pub fn head_of(&self, file: &str) -> String {
        self.state().files[file].head_rev().id.clone()
    }

    pub fn bytes_of(&self, file: &str, revision: &str) -> Vec<u8> {
        self.state().files[file].rev(revision).bytes.clone()
    }

    pub fn head_bytes(&self, file: &str) -> Vec<u8> {
        self.state().files[file].head_rev().bytes.clone()
    }

    /// Revisions on a file, oldest first.
    pub fn revisions_of(&self, file: &str) -> Vec<String> {
        self.state().files[file]
            .revisions
            .iter()
            .map(|r| r.id.clone())
            .collect()
    }

    /// The content writes made through Aulora's sessions.
    pub fn aulora_writes(&self, file: &str) -> Vec<Write> {
        self.state()
            .history
            .iter()
            .filter(|w| w.file == file && matches!(w.writer, Writer::Aulora(_)))
            .cloned()
            .collect()
    }

    pub fn violations(&self) -> Vec<String> {
        self.state().violations.clone()
    }
}
