//! Revisions by ID: metadata, pins and bytes (facts B to G). Nothing here is
//! promised to be current: a reply may not have heard of a revision or a pin yet,
//! and a download may come from an old copy.

use super::{
    Effect, Failure, Fake, Kind,
    state::{Fate, File, PinRequest, Rev, md5_hex},
};
use crate::common::runner;
use aulora_drive_sync::{Call, DriveError, Reply, RevisionMeta, SyntheticDrive};

impl Rev {
    pub(super) fn entry(&self, now: i64) -> RevisionMeta {
        RevisionMeta {
            id: self.id.clone(),
            modified_time: self.modified.clone(),
            md5: md5_hex(&self.bytes),
            size: self.bytes.len() as u64,
            keep_forever: self.kept(now),
            last_user: self.user.clone(),
        }
    }
}

impl File {
    /// An upload to a file with this many unpinned revisions takes the oldest of
    /// them, never the head (fact C).
    pub(super) fn purge(&mut self, at: usize) {
        loop {
            let head = self.head_rev().id.clone();
            let old = |r: &&mut Rev| !r.gone && !r.pinned && r.id != head;
            let mut left: Vec<&mut Rev> = self.revisions.iter_mut().filter(old).collect();
            if left.len() < at || at == 0 {
                return;
            }
            left[0].gone = true;
        }
    }
}

impl Fake {
    /// The revision, as whatever copy answers knows it.
    fn known(&self, call: &Call, file: &str, revision: &str) -> Result<Rev, DriveError> {
        let found = self.reach(call, file)?;
        // No `supportsAllDrives` exists here (fact T, A10).
        if call.shared_drive != found.drive {
            self.violate(format!("the wrong shared-drive context for {revision}"));
        }
        let Some(rev) = found.revisions.iter().find(|r| r.id == revision) else {
            self.violate(format!("a call for a revision never named: {revision}"));
            return Err(DriveError::NotFound);
        };
        if rev.gone {
            return Err(DriveError::NotFound);
        }
        if rev.unknown_left > 0 {
            self.change(file, revision, |r| r.unknown_left -= 1);
            self.state().note("denied", revision);
            return Err(DriveError::NotFound);
        }
        Ok(rev.clone())
    }

    fn change(&self, file: &str, revision: &str, change: impl FnOnce(&mut Rev)) {
        let mut state = self.state();
        let revisions = &mut state.files.get_mut(file).unwrap().revisions;
        change(revisions.iter_mut().find(|r| r.id == revision).unwrap());
    }

    /// Note what was refused, for whoever judges the gap that comes of it.
    fn noted<T>(&self, what: &str, revision: &str, reply: Reply<T>) -> Reply<T> {
        if reply.is_err() {
            self.state().note(what, revision);
        }
        reply
    }

    pub(super) fn revision_now(&self, call: &Call, file: &str, id: &str) -> Reply<RevisionMeta> {
        let reply = self.read_revision(call, file, id);
        self.noted("not read", id, reply)
    }

    fn read_revision(&self, call: &Call, file: &str, id: &str) -> Reply<RevisionMeta> {
        let effect = self.enter(Kind::Revision)?;
        self.befall(file, id);
        let entry = self.known(call, file, id)?.entry(self.clock.now());
        let entry = self.leave(Kind::Revision, effect, entry)?;
        self.state().unread_pins.remove(id);
        self.disclose(id);
        Ok(entry)
    }

    fn befall(&self, file: &str, id: &str) {
        let mut state = self.state();
        let Some(found) = state.files.get(file) else {
            return;
        };
        let there = found.revisions.iter().any(|r| r.id == id && !r.gone);
        if !there || found.head_rev().id == id {
            return;
        }
        let Some(fate) = state.fate.take() else {
            return;
        };
        drop(state);
        runner::tell(|| format!("  Drive has {id}: {fate:?}"));
        match fate {
            Fate::Purged => self.purge(file, id),
            Fate::Unheard => {
                self.hide(id);
                self.change(file, id, |r| r.unknown_left = 3);
            }
            Fate::Unpinned => self.fault(Kind::Pin, 0, Effect::Fail(Failure::Refused)),
        }
    }

    pub(super) fn pin_now(&self, call: &Call, file: &str, id: &str) -> Reply<RevisionMeta> {
        self.note_request(file, id);
        let reply = self.set_pin(call, file, id);
        self.noted("not pinned", id, reply)
    }

    fn note_request(&self, file: &str, id: &str) {
        let mut state = self.state();
        let unread = !state.unread_pins.insert(id.into());
        let request = PinRequest {
            file: file.into(),
            revision: id.into(),
            at: self.clock.now(),
            was_head: state.files[file].head_rev().id == id,
            shown_as_head: state.shown_heads.contains(id),
            was_pinned: state.files[file].rev(id).pinned,
        };
        state.pin_requests.push(request);
        let blind = unread && state.one_worker;
        drop(state);
        if blind {
            self.violate(format!(
                "{id} asked to be pinned again, its flag not read since"
            ));
        }
    }

    fn set_pin(&self, call: &Call, file: &str, id: &str) -> Reply<RevisionMeta> {
        let effect = self.enter(Kind::Pin)?;
        let known = self.known(call, file, id)?;
        let (pins, limit) = {
            let state = self.state();
            (state.pins_of(file), state.pin_limit)
        };
        if !self.state().files[file].can_modify {
            return Err(DriveError::Refused(403));
        }
        // No error is documented for the limit (fact V).
        if !known.pinned && pins >= limit {
            return Err(DriveError::Refused(403));
        }
        self.keep(file, id);
        let entry = RevisionMeta {
            keep_forever: true,
            ..self.state().files[file].rev(id).entry(self.clock.now())
        };
        self.leave(Kind::Pin, effect, entry)
    }

    /// Set the flag, whoever asks. It may take a while to show, and may count as
    /// a change of the file and of the revision (A7).
    fn keep(&self, file: &str, id: &str) {
        let now = self.clock.now();
        let (lag, touches) = {
            let state = self.state();
            let lags = state.chance(2) == 1;
            (if lags { state.pin_lag_ms } else { 0 }, state.pins_touch)
        };
        let new = !self.state().files[file].rev(id).pinned;
        if !new {
            return;
        }
        self.change(file, id, |r| {
            (r.pinned, r.pin_shown_from) = (true, now + lag);
            if touches {
                r.modified = super::rfc3339(now);
            }
        });
        if touches {
            self.touch(file);
        }
    }

    /// Another user marks a revision Keep Forever.
    pub fn pin(&self, file: &str, revision: &str) {
        self.keep(file, revision);
        self.save();
    }

    pub(super) fn media_now(
        &self,
        call: &Call,
        file: &str,
        id: &str,
        max: usize,
    ) -> Reply<Vec<u8>> {
        let reply = self.serve(call, file, id, max);
        self.noted("not served", id, reply)
    }

    fn serve(&self, call: &Call, file: &str, id: &str, max: usize) -> Reply<Vec<u8>> {
        let effect = self.enter(Kind::Media)?;
        let rev = self.known(call, file, id)?;
        // `download_restricted_for_revision` (fact D).
        if !rev.kept(self.clock.now()) {
            return Err(DriveError::Refused(403));
        }
        let mut bytes = rev.bytes.clone();
        if rev.old_left > 0 {
            self.change(file, id, |r| r.old_left -= 1);
            let state = self.state();
            let revisions = &state.files[file].revisions;
            let at = revisions.iter().position(|r| r.id == id).unwrap();
            bytes = revisions[at.saturating_sub(1)].bytes.clone();
        }
        match effect {
            Some(Effect::Garble) => bytes[0] ^= 1,
            Some(Effect::Truncate) => drop(bytes.pop()),
            _ => {}
        }
        if bytes != rev.bytes {
            self.state().note("served wrong", id);
        }
        if bytes.len() > max {
            return Err(DriveError::Unreadable);
        }
        self.leave(Kind::Media, effect, bytes)
    }

    /// Old revisions that other users pinned, `count` of them. Gives their IDs.
    pub fn fill_pins(&self, file: &str, count: usize) -> Vec<String> {
        // A month before now: older than anything written since.
        let then = self.clock.now() - 30 * 86_400_000;
        let mut state = self.state();
        let first = state.next_id;
        state.next_id += count as u64;
        let ids: Vec<String> = (first..first + count as u64)
            .map(|n| format!("p{n:05}"))
            .collect();
        let entry = state.files.get_mut(file).unwrap();
        let old = |(nth, id): (usize, &String)| Rev {
            id: id.clone(),
            bytes: format!("filler {id}").into_bytes(),
            modified: super::rfc3339(then + nth as i64),
            made: super::rfc3339(then + nth as i64),
            user: Some("writer-b".into()),
            gone: false,
            listed_from: 0,
            pinned: true,
            pin_shown_from: 0,
            unknown_left: 0,
            old_left: 0,
        };
        let filler: Vec<Rev> = ids.iter().enumerate().map(old).collect();
        entry.revisions.splice(0..0, filler);
        ids
    }

    /// The requests to pin one revision.
    pub fn pin_requests(&self, revision: &str) -> usize {
        let state = self.state();
        let of = |r: &&PinRequest| r.revision == revision;
        state.pin_requests.iter().filter(of).count()
    }

    pub fn is_pinned(&self, file: &str, revision: &str) -> bool {
        let state = self.state();
        let rev = state.files[file].rev(revision);
        rev.pinned && !rev.gone
    }
}

impl SyntheticDrive for Fake {
    async fn delete_revision(&self, call: &Call, file: &str, revision: &str) -> Reply<()> {
        self.known(call, file, revision)?;
        assert!(
            self.head_of(file) != revision,
            "the head is never deleted here"
        );
        self.change(file, revision, |r| r.gone = true);
        self.state().deleted.push(revision.into());
        self.save();
        Ok(())
    }
}
