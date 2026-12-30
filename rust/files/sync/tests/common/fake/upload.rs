//! Resumable `files.update`: chunks, 308 with `Range`, status queries, expiry
//! (facts N and O). No precondition on the head exists (fact G).

use super::{
    Effect, Fake, Kind, Lie, Sender,
    state::{Pending, Session, Writer, md5_hex},
};
use aulora_drive_sync::{Call, Chunk, CompletedFile, DriveError, Reply, SessionUri, UploadReply};

/// Fact O: a week without use.
const TTL: i64 = 7 * 24 * 60 * 60_000;

impl Fake {
    pub(super) fn start_now(
        &self,
        call: &Call,
        file: &str,
        all_drives: bool,
        total: u64,
    ) -> Reply<SessionUri> {
        let effect = self.enter(Kind::StartUpload)?;
        self.files_call(call, file, all_drives)?;
        let now = self.clock.now();
        let mut state = self.state();
        let uri = format!("https://upload.invalid/{:05}", state.next_id);
        state.next_id += 1;
        let session = Session {
            uri: uri.clone(),
            file: file.into(),
            creates: None,
            grant: call.grant.clone(),
            total,
            data: Vec::new(),
            tag: None,
            committed: None,
            expired: false,
            touched: now,
            held: false,
            unanswered: false,
            stated: 0,
            payload_at: 0,
            sent_seq: None,
        };
        state.sessions.insert(uri.clone(), session);
        drop(state);
        self.leave(Kind::StartUpload, effect, SessionUri(uri))
    }

    /// Wait out a slow final chunk on the virtual clock, which the engine's
    /// own waits move. False if the sender's deadline closed the connection.
    pub(super) async fn in_flight(&self, start: i64, latency: i64, timeout: i64) -> bool {
        let until = start + latency.min(timeout);
        let mut spins = 0;
        while self.clock.now() < until {
            tokio::task::yield_now().await;
            spins += 1;
            if spins > 200 {
                self.clock.advance(500);
                spins = 0;
            }
        }
        latency <= timeout
    }

    pub(super) fn late_from(&self, uri: &SessionUri, chunk: &Chunk<'_>, ms: i64, sender: Sender) {
        let at = self.clock.now() + ms;
        self.state().pending.push(Pending {
            at,
            uri: uri.0.clone(),
            offset: chunk.offset,
            bytes: chunk.bytes.to_vec(),
            sent_seq: sender.sent_seq(),
        });
        self.save();
    }

    /// Payloads that outlived their sender take effect when their time comes.
    pub fn arrive(&self) {
        let now = self.clock.now();
        loop {
            let mut state = self.state();
            let Some(at) = state.pending.iter().position(|p| p.at <= now) else {
                return;
            };
            let pending = state.pending.remove(at);
            drop(state);
            let from = (pending.sent_seq, true);
            self.take(&pending.uri, pending.offset, &pending.bytes, from);
        }
    }

    /// Append what continues the upload, and commit once it is whole. With which send it
    /// was, and whether Aulora doesn't expect it any more.
    fn take(
        &self,
        uri: &str,
        offset: u64,
        bytes: &[u8],
        (sent_seq, irregular): (Option<i64>, bool),
    ) {
        let mut state = self.state();
        let Some(session) = state.sessions.get_mut(uri) else {
            return;
        };
        let have = session.data.len() as u64;
        if session.expired || session.committed.is_some() || offset > have {
            return;
        }
        let skip = ((have - offset) as usize).min(bytes.len());
        session.data.extend_from_slice(&bytes[skip..]);
        session.sent_seq = sent_seq;
        let whole = session.data.len() as u64 == session.total && !session.held;
        drop(state);
        if whole {
            self.commit_session(uri);
            if irregular {
                let mut state = self.state();
                let body = state.sessions[uri].committed.clone().unwrap();
                state.irregular.insert(body.revision);
            }
        }
    }

    fn commit_session(&self, uri: &str) {
        let session = self.state().sessions[uri].clone();
        if let Some(name) = &session.creates {
            self.create_from(&session, name);
        }
        let writer = match &session.creates {
            // No push: what a copy is made with.
            Some(_) => Writer::Other("holder".into()),
            None => Writer::Aulora(session.tag.clone().unwrap_or_default()),
        };
        let revision = self.write(&session.file, &session.data, writer);
        let mut state = self.state();
        let write = state.history.iter_mut().find(|w| w.revision == revision);
        write.expect("it was just written").sent_seq = session.sent_seq;
        let version = state.files[&session.file].version;
        let body = CompletedFile {
            id: session.file.clone(),
            revision,
            md5: md5_hex(&session.data),
            size: session.data.len() as u64,
            version,
        };
        let entry = state.sessions.get_mut(uri).unwrap();
        entry.committed = Some(body);
        entry.held = false;
    }

    /// The bytes a full-range session holds are committed after all (K14).
    pub fn release_held(&self) {
        let held: Vec<String> = self
            .state()
            .sessions
            .values()
            .filter(|s| s.held)
            .map(|s| s.uri.clone())
            .collect();
        for uri in held {
            self.commit_session(&uri);
        }
    }

    /// A stale worker's send that got past its fence (L5): the rest of the
    /// bytes, straight to Drive.
    pub fn stale_send(&self, tag: &str, bytes: &[u8]) {
        let uri = self
            .state()
            .sessions
            .values()
            .find(|s| s.tag.as_deref() == Some(tag))
            .map(|s| s.uri.clone())
            .expect("a session with that tag");
        self.take(&uri, 0, bytes, (None, true));
        self.save();
    }

    pub fn expire_sessions(&self) {
        for session in self.state().sessions.values_mut() {
            session.expired = true;
        }
    }

    /// The body as a reply states it: the upload's own revision, or, if Drive
    /// reports state at reply time, whatever is head by then (A4).
    fn body(&self, uri: &str) -> CompletedFile {
        let state = self.state();
        let session = state.sessions[uri].clone();
        let mut body = session.committed.clone().expect("completed");
        if state.body_names_latest {
            let head = state.files[&session.file].head();
            body = CompletedFile {
                id: head.id,
                revision: head.revision,
                md5: head.md5,
                size: head.size,
                version: head.version,
            };
        }
        body
    }

    fn lie(&self, uri: &str, lie: Lie, mut body: CompletedFile) -> CompletedFile {
        let state = self.state();
        match lie {
            Lie::OtherFile => body.id = "syn-md-file-9".into(),
            Lie::OtherBytes => body.md5 = md5_hex(b"other"),
            Lie::OldHead => {
                let revision = &state.sessions[uri].committed.as_ref().unwrap().revision;
                let write = state.history.iter().find(|w| w.revision == *revision);
                body.revision = write.unwrap().displaced.clone().unwrap();
            }
        }
        body
    }

    fn progress(&self, uri: &str, effect: Option<Effect>) -> UploadReply {
        let state = self.state();
        let session = &state.sessions[uri];
        if session.committed.is_none() {
            return UploadReply::Incomplete {
                received: session.data.len() as u64,
            };
        }
        drop(state);
        let mut body = self.body(uri);
        if let Some(Effect::Body(lie)) = effect {
            body = self.lie(uri, lie, body);
        }
        UploadReply::Done((effect != Some(Effect::NoBody)).then_some(body))
    }

    fn open_session(&self, call: &Call, tag: &str, uri: &str) -> Result<Session, DriveError> {
        let now = self.clock.now();
        let mut state = self.state();
        let Some(session) = state.sessions.get_mut(uri) else {
            return Err(DriveError::NotFound);
        };
        if session.expired || now - session.touched >= TTL {
            session.expired = true;
            return Err(DriveError::NotFound);
        }
        session.touched = now;
        session.tag.get_or_insert_with(|| tag.into());
        let found = session.clone();
        drop(state);
        if found.grant != call.grant {
            self.violate("a session used with another grant");
        }
        Ok(found)
    }

    pub(super) fn chunk_now(
        &self,
        call: &Call,
        tag: &str,
        uri: &SessionUri,
        chunk: &Chunk<'_>,
        sender: Sender,
    ) -> Reply<UploadReply> {
        let end = chunk.offset + chunk.bytes.len() as u64;
        let creates = self
            .state()
            .sessions
            .get(&uri.0)
            .is_some_and(|s| s.creates.is_some());
        let kind = if creates {
            Kind::Create
        } else if end == chunk.total {
            Kind::Final
        } else {
            Kind::Chunk
        };
        // The tag is known even if the request then fails.
        let found = self.open_session(call, tag, &uri.0)?;
        let effect = match self.enter(kind) {
            Ok(effect) => effect,
            Err(error) => {
                self.unanswered(&uri.0, error != DriveError::Unsent);
                return Err(error);
            }
        };
        // Nobody is to blame for not knowing what landed after they recorded
        // their send: a stalled worker's bytes, on a session since taken over.
        let overtaken = sender.taken_over && found.payload_at >= sender.recorded_at;
        let unaware = sender.paused || overtaken;
        if found.unanswered && !unaware {
            self.violate("payload sent again without asking what arrived");
        }
        // Judged against what the server last told the sender, not what may
        // have landed since from an earlier request.
        if chunk.offset != found.stated && !unaware {
            self.violate(format!(
                "payload at offset {} of a session last stated to hold {}",
                chunk.offset, found.stated
            ));
        }
        let now = self.clock.now();
        self.state().sessions.get_mut(&uri.0).unwrap().payload_at = now;
        let multiple = self.state().chunk_multiple;
        if kind == Kind::Chunk && !(chunk.bytes.len() as u64).is_multiple_of(multiple) {
            return Err(DriveError::Refused(400));
        }
        self.receive(&uri.0, chunk, effect, sender)
    }

    /// The commit of a stalled sender is one Aulora did not see coming.
    fn receive(
        &self,
        uri: &str,
        chunk: &Chunk<'_>,
        effect: Option<Effect>,
        sender: Sender,
    ) -> Reply<UploadReply> {
        let from = (sender.sent_seq(), sender.paused);
        let kind = match chunk.offset + chunk.bytes.len() as u64 == chunk.total {
            true => Kind::Final,
            false => Kind::Chunk,
        };
        match effect {
            Some(Effect::Late { ms }) => {
                self.unanswered(uri, true);
                self.late_from(&SessionUri(uri.into()), chunk, ms, sender);
                return Err(DriveError::Timeout);
            }
            Some(Effect::Hold) => {
                self.state().sessions.get_mut(uri).unwrap().held = true;
                self.take(uri, chunk.offset, chunk.bytes, from);
            }
            Some(Effect::Accept(n)) => {
                let n = (n as usize).min(chunk.bytes.len() - 1);
                self.take(uri, chunk.offset, &chunk.bytes[..n], from);
            }
            _ => self.take(uri, chunk.offset, chunk.bytes, from),
        }
        let reply = self.progress(uri, effect);
        let lost = matches!(effect, Some(Effect::Lose(_)));
        if !lost {
            self.stated(uri, &reply);
        }
        self.unanswered(uri, lost);
        self.leave(kind, effect, reply)
    }

    fn stated(&self, uri: &str, reply: &UploadReply) {
        if let Some(session) = self.state().sessions.get_mut(uri) {
            session.stated = match reply {
                UploadReply::Incomplete { received } => *received,
                UploadReply::Done(_) => session.total,
            };
        }
    }

    fn unanswered(&self, uri: &str, unanswered: bool) {
        if let Some(session) = self.state().sessions.get_mut(uri) {
            session.unanswered = unanswered;
        }
        self.save();
    }

    pub(super) fn status_now(
        &self,
        call: &Call,
        tag: &str,
        uri: &SessionUri,
        total: u64,
    ) -> Reply<UploadReply> {
        self.arrive();
        let found = self.open_session(call, tag, &uri.0);
        let effect = self.enter(Kind::Status)?;
        let found = found?;
        if found.total != total {
            self.violate("a status query with the wrong length");
        }
        let reply = self.progress(&uri.0, effect);
        if !matches!(effect, Some(Effect::Lose(_))) {
            self.stated(&uri.0, &reply);
            self.unanswered(&uri.0, false);
        }
        self.leave(Kind::Status, effect, reply)
    }
}
