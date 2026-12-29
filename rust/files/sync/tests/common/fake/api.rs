//! The read side of Drive: metadata, content, revisions and Changes.

use super::{
    Effect, Failure, Fake, Kind, Sender, Side,
    state::{self, Entry, File, Rev, State},
};
use aulora_drive_sync::{
    Account, Call, Change, ChangePage, ChangesQuery, Chunk, Drive, DriveError, Grant, Head,
    Metadata, NewFile, Permission, PermissionPage, Reply, RevisionMeta, RevisionPage, SessionUri,
    UploadReply,
};

impl Fake {
    /// Count the call, apply late arrivals, run the hook and take a fault that
    /// stops the request before it does anything.
    pub(super) fn enter(&self, kind: Kind) -> Result<Option<Effect>, DriveError> {
        self.arrive();
        self.hook(kind, Side::Before);
        match self.due(kind) {
            Some(Effect::Fail(failure)) => Err(failure.into()),
            effect => Ok(effect),
        }
    }

    pub(super) fn leave<T>(&self, kind: Kind, effect: Option<Effect>, reply: T) -> Reply<T> {
        self.hook(kind, Side::After);
        self.save();
        match effect {
            Some(Effect::Lose(failure)) => Err(failure.into()),
            _ => Ok(reply),
        }
    }

    /// The file, if the grant reaches it: one picked with it, or one that the app
    /// made with it, from the moment its last byte arrived, whether or not the
    /// answer did. Asking for one it never held is a call outside the plan, and so
    /// is asking for a file that another grant made or that nobody has made.
    pub(super) fn reach(&self, call: &Call, file: &str) -> Result<File, DriveError> {
        let state = self.state();
        let Some(grant) = state.grants.get(&call.grant) else {
            drop(state);
            self.violate(format!("an unknown grant {}", call.grant));
            return Err(DriveError::Denied);
        };
        if grant.revoked {
            return Err(DriveError::Denied);
        }
        if !grant.files.contains(file) {
            let theirs = |f: &File| f.made_by.as_ref().is_some_and(|by| *by != call.grant);
            let outside = state.files.get(file).is_none_or(theirs);
            drop(state);
            if outside {
                self.violate(format!("a call for a file never picked: {file}"));
            }
            return Err(DriveError::NotFound);
        }
        Ok(state.files[file].clone())
    }

    /// `supportsAllDrives` must go with every shared-drive call that has it,
    /// and with no My Drive call.
    pub(super) fn files_call(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
    ) -> Result<File, DriveError> {
        let found = self.reach(call, file)?;
        if call.shared_drive != found.drive {
            self.violate(format!("the wrong shared-drive context for {file}"));
        }
        if all_drives != found.drive.is_some() {
            self.violate(format!("supportsAllDrives={all_drives} for {file}"));
            if found.drive.is_some() {
                return Err(DriveError::NotFound);
            }
        }
        Ok(found)
    }

    fn check_log(&self, call: &Call, drive: Option<&str>, all_drives: bool) {
        if all_drives != drive.is_some() || call.shared_drive.as_deref() != drive {
            self.violate(format!("Changes parameters for {drive:?}: {all_drives}"));
        }
    }

    pub(super) fn disclose(&self, revision: &str) {
        self.state().disclosed.insert(revision.into());
    }

    fn metadata_now(&self, call: &Call, file: &str, all_drives: bool) -> Reply<Metadata> {
        let effect = self.enter(Kind::Metadata)?;
        if self.is_free(call, file) {
            return Err(DriveError::NotFound);
        }
        // Linking asks with the parameter before it knows where the file is.
        let found = self.reach(call, file)?;
        if found.drive.is_some() && !all_drives {
            self.violate(format!("no supportsAllDrives on metadata for {file}"));
            return Err(DriveError::NotFound);
        }
        let reply = Metadata {
            name: found.name,
            drive_id: found.drive,
            trashed: found.trashed,
            can_modify: found.can_modify,
            google_native: found.google,
            can_share: found.can_share,
        };
        self.leave(Kind::Metadata, effect, reply)
    }

    fn head_now(&self, call: &Call, file: &str, all_drives: bool) -> Reply<Head> {
        let effect = self.enter(Kind::Head)?;
        let found = self.files_call(call, file, all_drives)?;
        let lagging = found.stale_left > 0;
        if let Some(file) = self.state().files.get_mut(file).filter(|_| lagging) {
            file.stale_left -= 1;
        }
        let back = match effect {
            Some(Effect::Stale(back)) => Some(found.past.len().saturating_sub(back + 1)),
            _ => lagging.then_some(found.stale_at),
        };
        let head = match back.map(|at| &found.past[at]) {
            Some((revision, version)) => found.head_as(revision, *version),
            None => found.head(),
        };
        let head = self.leave(Kind::Head, effect, head)?;
        self.disclose(&head.revision);
        self.state().shown_heads.insert(head.revision.clone());
        Ok(head)
    }

    fn download_now(&self, call: &Call, file: &str, all: bool, max: usize) -> Reply<Vec<u8>> {
        let effect = self.enter(Kind::Download)?;
        let found = self.files_call(call, file, all)?;
        // The copy that serves the bytes need not be the one that answered before.
        let lagging = found.stale_left > 0 && self.state().stale_downloads;
        let back = match effect {
            Some(Effect::Stale(back)) => Some(found.past.len().saturating_sub(back + 1)),
            _ => lagging.then_some(found.stale_at),
        };
        let bytes = match back.map(|at| &found.past[at]) {
            Some((revision, _)) => found.rev(revision).bytes.clone(),
            None => found.head_rev().bytes.clone(),
        };
        if bytes.len() > max {
            return Err(DriveError::Unreadable);
        }
        self.leave(Kind::Download, effect, bytes)
    }

    fn list_now(&self, call: &Call, file: &str, page: Option<&str>) -> Reply<RevisionPage> {
        let effect = self.enter(Kind::List)?;
        // No `supportsAllDrives` exists here (fact T, A10).
        let found = self.reach(call, file)?;
        if call.shared_drive != found.drive {
            self.violate(format!("the wrong shared-drive context listing {file}"));
        }
        let now = self.clock.now();
        let mut state = self.state();
        let shown = |s: &State, r: &Rev| !s.hidden.contains(&r.id) && r.listed_from <= now;
        for left_out in found.revisions.iter().filter(|r| !r.gone) {
            if !shown(&state, left_out) {
                state.note("left out", &left_out.id);
            }
        }
        let mut entries: Vec<RevisionMeta> = found
            .revisions
            .iter()
            .filter(|r| !r.gone && shown(&state, r))
            .map(|r| r.entry(now))
            .collect();
        let (order, size) = (state.order, state.page_size.max(1));
        drop(state);
        match order {
            1 => entries.reverse(),
            2 => entries.sort_by_key(|r| state::md5_hex(r.id.as_bytes())),
            _ => {}
        }
        let from: usize = page.map_or(0, |p| p.parse().unwrap());
        let to = entries.len().min(from + size);
        let next = (to < entries.len()).then(|| to.to_string());
        let revisions = entries[from.min(to)..to].to_vec();
        let page = self.leave(Kind::List, effect, RevisionPage { revisions, next })?;
        for entry in &page.revisions {
            self.disclose(&entry.id);
        }
        Ok(page)
    }

    fn start_token_now(&self, call: &Call, drive: Option<&str>, all: bool) -> Reply<String> {
        let effect = self.enter(Kind::StartToken)?;
        self.check_log(call, drive, all);
        let log = drive.unwrap_or("user");
        let token = format!("{log}:{}", self.state().shown(log, self.clock.now()).1);
        self.leave(Kind::StartToken, effect, token)
    }

    fn changes_now(&self, call: &Call, query: &ChangesQuery<'_>) -> Reply<ChangePage> {
        let effect = self.enter(Kind::Changes)?;
        self.check_log(call, query.drive_id, query.all_drives);
        if query.include_items_from_all_drives != query.drive_id.is_some() {
            self.violate("includeItemsFromAllDrives on the wrong log");
        }
        let (log, from) = query.page_token.split_once(':').unwrap();
        if log != query.drive_id.unwrap_or("user") {
            self.violate("a token from another log");
        }
        let from: u64 = from.parse().unwrap();
        let state = self.state();
        if from < state.oldest_token {
            return Err(DriveError::PageExpired);
        }
        let grant = &state.grants[&call.grant];
        let seen = |file: &String| grant.files.contains(file) || grant.lost.contains(file);
        let (shown, after) = state.shown(log, self.clock.now());
        let entries: Vec<_> = shown
            .into_iter()
            .filter(|e| e.seq >= from && (e.removed || seen(&e.file)))
            .collect();
        let (changes, mut next, mut new_start) = page_of(&state, grant, log, &entries, after);
        if state.endless == Some(Kind::Changes) {
            (next, new_start) = (Some(query.page_token.to_owned()), None);
        }
        let page_size = state.page_size.max(1);
        let shows = entries.iter().take(page_size);
        let shows: Vec<(String, i64)> = shows.map(|e| (e.file.clone(), e.at)).collect();
        drop(state);
        let page = ChangePage {
            changes,
            next,
            new_start,
        };
        let page = self.leave(Kind::Changes, effect, page)?;
        for (file, at) in shows {
            self.shown_until(&file, at);
        }
        for change in &page.changes {
            if let Some(head) = &change.head {
                self.disclose(&head.revision);
            }
        }
        Ok(page)
    }

    /// What a delivered reply to a session's request names.
    fn told(&self, reply: Reply<UploadReply>) -> Reply<UploadReply> {
        if let Ok(UploadReply::Done(Some(body))) = &reply
            // A body for another file says nothing about this one.
            && self.state().files.contains_key(&body.id)
        {
            self.disclose(&body.revision);
        }
        reply
    }
}

/// One page of a log's entries, with the token that continues it.
fn page_of(state: &State, grant: &state::Grant, log: &str, entries: &[&Entry], after: u64) -> Page {
    let size = state.page_size.max(1);
    let changes: Vec<Change> = entries
        .iter()
        .take(size)
        .map(|e| (e, e.removed || grant.lost.contains(&e.file)))
        .map(|(e, removed)| Change {
            file_id: e.file.clone(),
            removed,
            head: match (removed, state.changes_show_past) {
                (true, _) => None,
                (false, true) => e.then.clone(),
                (false, false) => Some(state.files[&e.file].head()),
            },
        })
        .collect();
    let more = entries.len() > size;
    let next = more.then(|| format!("{log}:{}", entries[size].seq));
    let new_start = (!more).then(|| format!("{log}:{after}"));
    (changes, next, new_start)
}

type Page = (Vec<Change>, Option<String>, Option<String>);

impl Drive for Fake {
    fn chunk_multiple(&self) -> u64 {
        self.state().chunk_multiple
    }

    async fn about(&self, call: &Call) -> Reply<Account> {
        self.about_now(call)
    }

    async fn generate_id(&self, call: &Call) -> Reply<String> {
        self.id_now(call)
    }

    async fn start_create(
        &self,
        call: &Call,
        file: &NewFile<'_>,
        length: u64,
    ) -> Reply<SessionUri> {
        self.create_now(call, file, length)
    }

    async fn rename(&self, call: &Call, file: &str, all_drives: bool, name: &str) -> Reply<()> {
        self.rename_now(call, file, all_drives, name)
    }

    async fn list_permissions(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        page: Option<&str>,
    ) -> Reply<PermissionPage> {
        self.permissions_now(call, file, all_drives, page)
    }

    async fn grant(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        grant: &Grant<'_>,
    ) -> Reply<Permission> {
        self.give_now(call, file, all_drives, grant)
    }

    async fn revoke(&self, call: &Call, file: &str, all: bool, permission: &str) -> Reply<()> {
        self.take_now(call, file, all, permission)
    }

    async fn metadata(&self, call: &Call, file: &str, all_drives: bool) -> Reply<Metadata> {
        self.metadata_now(call, file, all_drives)
    }

    async fn head(&self, call: &Call, file: &str, all_drives: bool) -> Reply<Head> {
        self.head_now(call, file, all_drives)
    }

    async fn download(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        max: usize,
    ) -> Reply<Vec<u8>> {
        self.download_now(call, file, all_drives, max)
    }

    async fn list_revisions(
        &self,
        call: &Call,
        file: &str,
        page: Option<&str>,
    ) -> Reply<RevisionPage> {
        self.list_now(call, file, page)
    }

    async fn revision(&self, call: &Call, file: &str, revision: &str) -> Reply<RevisionMeta> {
        self.revision_now(call, file, revision)
    }

    async fn download_revision(
        &self,
        call: &Call,
        file: &str,
        revision: &str,
        max: usize,
    ) -> Reply<Vec<u8>> {
        self.media_now(call, file, revision, max)
    }

    async fn pin_revision(&self, call: &Call, file: &str, revision: &str) -> Reply<RevisionMeta> {
        self.pin_now(call, file, revision)
    }

    async fn start_page_token(
        &self,
        call: &Call,
        drive_id: Option<&str>,
        all_drives: bool,
    ) -> Reply<String> {
        self.start_token_now(call, drive_id, all_drives)
    }

    async fn list_changes(&self, call: &Call, query: &ChangesQuery<'_>) -> Reply<ChangePage> {
        self.changes_now(call, query)
    }

    async fn start_upload(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        length: u64,
    ) -> Reply<SessionUri> {
        self.start_now(call, file, all_drives, length)
    }

    async fn send_chunk(
        &self,
        call: &Call,
        session: &str,
        uri: &SessionUri,
        chunk: Chunk<'_>,
    ) -> Reply<UploadReply> {
        // The request leaves now, whatever the fake's own bookkeeping takes.
        let start = self.clock.now();
        if self
            .state()
            .sessions
            .get(&uri.0)
            .is_some_and(|s| s.creates.is_some())
        {
            return self.chunk_now(call, session, uri, &chunk, Sender::default());
        }
        let sender = self.audit(session, true).await;
        self.no_content_before_removal(uri);
        let last = chunk.offset + chunk.bytes.len() as u64 == chunk.total;
        if last {
            let window = 0..=aulora_drive_sync::rules::WINDOW_MS;
            if !chunk.leave_ms.is_some_and(|ms| window.contains(&ms)) {
                self.violate("a final chunk that may leave at any time");
            }
            let latency = self.state().final_latency_ms;
            self.state().final_in_flight = true;
            let arrived = self.in_flight(start, latency, call.timeout_ms).await;
            self.state().final_in_flight = false;
            if !arrived {
                self.late_from(uri, &chunk, latency - call.timeout_ms, sender);
                return Err(Failure::Timeout.into());
            }
        }
        let reply = self.chunk_now(call, session, uri, &chunk, sender);
        let delay = self.state().reply_latency_ms;
        if last
            && !self
                .in_flight(self.clock.now(), delay, call.timeout_ms)
                .await
        {
            return Err(Failure::Timeout.into());
        }
        self.told(reply)
    }

    async fn upload_status(
        &self,
        call: &Call,
        session: &str,
        uri: &SessionUri,
        total: u64,
    ) -> Reply<UploadReply> {
        let _ = self.audit(session, false).await;
        self.told(self.status_now(call, session, uri, total))
    }
}
