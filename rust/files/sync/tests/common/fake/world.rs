//! What happens in Drive besides Aulora: other users, sharing, removal, purges.

use super::{
    Fake,
    state::{Entry, File, Grant, Rev, Write, Writer},
};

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
            google: false,
            past: Vec::new(),
        };
        self.state().files.insert(id.into(), file);
        self.share(grant, id);
        self.write(id, bytes, Writer::Other("owner".into()));
    }

    /// `drive.file`: a grant reaches only files picked or created with it.
    pub fn share(&self, grant: &str, file: &str) {
        let mut state = self.state();
        let grant = state.grants.entry(grant.into()).or_insert_with(|| Grant {
            files: Default::default(),
            revoked: false,
        });
        grant.files.insert(file.into());
    }

    /// Another user's content write. Returns the new revision's ID.
    pub fn edit(&self, file: &str, bytes: &[u8]) -> String {
        self.write(file, bytes, Writer::Other("writer-b".into()))
    }

    pub(super) fn write(&self, file: &str, bytes: &[u8], writer: Writer) -> String {
        let now = self.clock.now();
        let mut state = self.state();
        let id = format!("r{:05}", state.next_id);
        state.next_id += 1;
        let entry = state.files.get_mut(file).expect("a known file");
        let displaced = entry
            .revisions
            .iter()
            .rev()
            .find(|r| !r.gone)
            .map(|r| r.id.clone());
        entry.revisions.push(Rev {
            id: id.clone(),
            bytes: bytes.to_vec(),
            modified: format!("t{now:020}"),
            user: match &writer {
                Writer::Aulora(_) => Some("holder".into()),
                Writer::Other(name) => Some(name.clone()),
            },
            gone: false,
        });
        entry.version += 2;
        entry.past.push((id.clone(), entry.version));
        state.history.push(Write {
            file: file.into(),
            revision: id.clone(),
            writer,
            displaced,
            at: now,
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
        entry.revisions.last_mut().unwrap().modified = time.into();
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
            grant.files.remove(file);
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
