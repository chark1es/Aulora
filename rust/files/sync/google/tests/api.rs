//! Every method over HTTP: what goes on the wire, what comes back, and what a
//! failure means to the engine.

mod google;

use aulora_drive_sync::{
    Call, ChangesQuery, Chunk, Drive, DriveError, Grant, Grantee, NewFile, Role, SessionUri,
    UploadReply,
};
use aulora_google_drive::{
    AccessToken, Endpoint, Event, GoogleDrive, Quota, TokenError, TokenReply, Tokens, Trace,
};
use google::{Does, Google};
use std::{
    sync::{Arc, Mutex, atomic::AtomicU32, atomic::AtomicU64, atomic::Ordering::SeqCst},
    time::{Duration, Instant},
};

const FILE: &str = "file-1";
const DRIVE: &str = "drive-1";
const SECRET: &str = "token-1";

/// Hands out `token-1` until it is refused, and then `token-2`.
#[derive(Default)]
struct Grants {
    refreshed: AtomicU32,
    revoked: bool,
    /// How long each token takes.
    slow_ms: AtomicU64,
}

impl Tokens for Grants {
    fn access<'a>(&'a self, _: &'a str, rejected: Option<&'a AccessToken>) -> TokenReply<'a> {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(self.slow_ms.load(SeqCst))).await;
            if self.revoked {
                return Err(TokenError::Revoked);
            }
            if rejected.is_some() {
                self.refreshed.fetch_add(1, SeqCst);
            }
            let second = self.refreshed.load(SeqCst) > 0;
            Ok(AccessToken(if second { "token-2" } else { SECRET }.into()))
        })
    }
}

#[derive(Default)]
struct Kept(Mutex<Vec<Event>>);

impl Trace for Kept {
    fn record(&self, event: Event) {
        self.0.lock().unwrap().push(event);
    }
}

struct Rig {
    google: Google,
    drive: GoogleDrive,
    grants: Arc<Grants>,
    trace: Arc<Kept>,
    shared: bool,
}

impl Rig {
    async fn new(shared: bool) -> Self {
        Self::with(shared, Grants::default()).await
    }

    async fn with(shared: bool, grants: Grants) -> Self {
        let google = Google::start().await;
        google.create(FILE, shared.then_some(DRIVE), b"synthetic-P");
        let (grants, trace) = (Arc::new(grants), Arc::new(Kept::default()));
        let endpoint = Endpoint {
            origin: google.origin.clone(),
        };
        let quota = Quota::default();
        let drive = GoogleDrive::new(endpoint, grants.clone(), quota, trace.clone()).unwrap();
        Self {
            google,
            drive,
            grants,
            trace,
            shared,
        }
    }

    fn call(&self) -> Call {
        self.within(10_000)
    }

    fn within(&self, timeout_ms: i64) -> Call {
        Call {
            grant: "grant-mira".into(),
            timeout_ms,
            shared_drive: self.shared.then(|| DRIVE.to_owned()),
        }
    }

    async fn session(&self, total: u64) -> SessionUri {
        let call = self.call();
        let opened = self.drive.start_upload(&call, FILE, self.shared, total);
        opened.await.unwrap()
    }

    async fn put(
        &self,
        uri: &SessionUri,
        offset: u64,
        total: u64,
        bytes: &[u8],
    ) -> Result<UploadReply, DriveError> {
        let chunk = Chunk {
            offset,
            total,
            bytes,
            leave_ms: None,
        };
        self.drive.send_chunk(&self.call(), "s", uri, chunk).await
    }

    fn allowed(&self) {
        let violations = self.google.state().violations.clone();
        assert!(violations.is_empty(), "{violations:?}");
    }
}

/// A test for each drive type.
macro_rules! both {
    ($name:ident, |$rig:ident| $body:block) => {
        mod $name {
            use super::*;
            async fn case($rig: Rig) $body
            #[tokio::test]
            async fn my_drive() {
                case(Rig::new(false).await).await;
            }
            #[tokio::test]
            async fn shared_drive() {
                case(Rig::new(true).await).await;
            }
        }
    };
}

both!(a_file_is_read_with_its_drive_context, |rig| {
    let (call, shared) = (rig.call(), rig.shared);
    let head = rig.drive.head(&call, FILE, shared).await.unwrap();
    assert_eq!((head.size, head.version), (11, 12));
    assert_eq!(head.md5, google::md5_hex(b"synthetic-P"));
    let metadata = rig.drive.metadata(&call, FILE, shared).await.unwrap();
    assert_eq!(metadata.drive_id, shared.then(|| DRIVE.to_owned()));
    assert!(metadata.can_modify && metadata.can_share && !metadata.google_native);
    let bytes = rig.drive.download(&call, FILE, shared, 100).await.unwrap();
    assert_eq!(bytes, b"synthetic-P");
    let small = rig.drive.download(&call, FILE, shared, 10).await;
    assert_eq!(
        small,
        Err(DriveError::Unreadable),
        "never more than asked for"
    );
    for seen in rig.google.seen("/files/") {
        assert_eq!(seen.query.contains_key("supportsAllDrives"), shared);
    }
    rig.allowed();
});

both!(
    every_page_of_a_history_is_read_without_the_parameter,
    |rig| {
        for n in 0..4 {
            rig.google
                .write(FILE, format!("synthetic-{n}").as_bytes(), "account-theo");
        }
        let call = rig.call();
        let (mut page, mut ids) = (None, Vec::new());
        loop {
            let listed = rig.drive.list_revisions(&call, FILE, page.as_deref());
            let found = listed.await.unwrap();
            ids.extend(found.revisions.iter().map(|r| r.id.clone()));
            page = found.next;
            if page.is_none() {
                break;
            }
        }
        assert_eq!(ids.len(), 5);
        let entry = rig.drive.revision(&call, FILE, &ids[1]).await.unwrap();
        assert_eq!(entry.last_user.as_deref(), Some("account-theo"));
        assert!(!entry.keep_forever);
        let expired = rig.drive.list_revisions(&call, FILE, Some("old")).await;
        assert_eq!(expired.unwrap_err(), DriveError::PageExpired);
        // Fact T: Google has no such parameter here, and refuses unknown ones.
        let sent = rig.google.seen("/revisions");
        assert!(
            sent.iter()
                .all(|s| !s.query.contains_key("supportsAllDrives"))
        );
        rig.allowed();
    }
);

both!(only_a_pinned_revision_can_be_downloaded, |rig| {
    let old = rig.google.state().files[FILE].revisions[0].id.clone();
    rig.google.write(FILE, b"synthetic-B", "account-theo");
    let call = rig.call();
    let early = rig.drive.download_revision(&call, FILE, &old, 100).await;
    assert_eq!(early, Err(DriveError::Refused(403)));
    let pinned = rig.drive.pin_revision(&call, FILE, &old).await.unwrap();
    assert!(pinned.keep_forever && pinned.id == old);
    let bytes = rig.drive.download_revision(&call, FILE, &old, 100).await;
    assert_eq!(bytes.unwrap(), b"synthetic-P");
    let gone = rig.drive.revision(&call, FILE, "r-none").await;
    assert_eq!(gone, Err(DriveError::NotFound));
    rig.allowed();
});

both!(a_log_is_read_with_everything_its_drive_needs, |rig| {
    let drive = rig.shared.then_some(DRIVE);
    let call = rig.call();
    let token = rig.drive.start_page_token(&call, drive, rig.shared);
    let mut token = token.await.unwrap();
    for n in 0..3 {
        rig.google
            .write(FILE, format!("synthetic-{n}").as_bytes(), "account-theo");
    }
    rig.google
        .state()
        .changes
        .push(("elsewhere".into(), FILE.into(), false));
    let log = drive.unwrap_or("user").to_owned();
    rig.google.state().changes.push((log, FILE.into(), true));
    let mut seen = Vec::new();
    loop {
        let query = ChangesQuery {
            page_token: &token,
            drive_id: drive,
            all_drives: rig.shared,
            include_items_from_all_drives: rig.shared,
        };
        let page = rig.drive.list_changes(&call, &query).await.unwrap();
        seen.extend(page.changes);
        match (page.next, page.new_start) {
            (Some(next), _) => token = next,
            (None, Some(new_start)) => {
                assert_eq!(new_start, "7");
                break;
            }
            (None, None) => panic!("no token"),
        }
    }
    assert_eq!(seen.len(), 4, "of this log alone");
    assert!(seen[0].head.is_some() && seen[3].removed && seen[3].head.is_none());
    let query = ChangesQuery {
        page_token: "old",
        drive_id: drive,
        all_drives: rig.shared,
        include_items_from_all_drives: rig.shared,
    };
    let expired = rig.drive.list_changes(&call, &query).await;
    assert_eq!(expired.unwrap_err(), DriveError::PageExpired);
    rig.allowed();
});

both!(an_upload_goes_up_in_chunks_and_names_its_head, |rig| {
    let bytes = vec![b'a'; 300 * 1024];
    let (total, first) = (bytes.len() as u64, 256 * 1024);
    let uri = rig.session(total).await;
    let reply = rig.put(&uri, 0, total, &bytes[..first]).await;
    let received = first as u64;
    assert_eq!(reply, Ok(UploadReply::Incomplete { received }));
    assert_eq!(
        rig.google.head(FILE),
        b"synthetic-P",
        "nothing until the end"
    );
    let status = rig.drive.upload_status(&rig.call(), "s", &uri, total).await;
    assert_eq!(status, Ok(UploadReply::Incomplete { received }));
    let done = rig
        .put(&uri, received, total, &bytes[first..])
        .await
        .unwrap();
    let UploadReply::Done(Some(done)) = done else {
        panic!("{done:?}");
    };
    assert_eq!((done.id.as_str(), done.size), (FILE, total));
    assert_eq!(done.md5, google::md5_hex(&bytes));
    assert_eq!(rig.google.head(FILE), bytes);
    // Asked again, the session says the same.
    let again = rig.drive.upload_status(&rig.call(), "s", &uri, total).await;
    assert_eq!(again, Ok(UploadReply::Done(Some(done))));
    rig.allowed();
});

both!(
    a_session_that_holds_nothing_says_so_without_a_range,
    |rig| {
        let uri = rig.session(11).await;
        let status = rig.drive.upload_status(&rig.call(), "s", &uri, 11).await;
        assert_eq!(status, Ok(UploadReply::Incomplete { received: 0 }));
        rig.google.fault("PUT", "/upload/", Does::Take(5));
        let part = rig.put(&uri, 0, 11, b"synthetic-U").await;
        assert_eq!(part, Ok(UploadReply::Incomplete { received: 5 }));
        let rest = rig.put(&uri, 5, 11, b"etic-U").await.unwrap();
        assert!(matches!(rest, UploadReply::Done(Some(_))));
        assert_eq!(rig.google.head(FILE), b"synthetic-U");
        let id = rig.google.state().sessions.keys().next().unwrap().clone();
        rig.google.state().sessions.get_mut(&id).unwrap().expired = true;
        let gone = rig.drive.upload_status(&rig.call(), "s", &uri, 11).await;
        assert_eq!(gone, Err(DriveError::NotFound));
    }
);

both!(a_copy_is_made_private_and_shared_by_name, |rig| {
    let call = Call {
        shared_drive: None,
        ..rig.call()
    };
    let id = rig.drive.generate_id(&call).await.unwrap();
    let file = NewFile {
        id: &id,
        name: "Plan (Aulora conflict).pdf",
    };
    let uri = rig.drive.start_create(&call, &file, 11).await.unwrap();
    let missing = rig.drive.metadata(&call, &id, false).await;
    assert_eq!(
        missing.unwrap_err(),
        DriveError::NotFound,
        "not before its bytes"
    );
    let made = rig.put(&uri, 0, 11, b"synthetic-A").await.unwrap();
    assert!(matches!(made, UploadReply::Done(Some(_))));
    let twice = rig.drive.start_create(&call, &file, 11).await;
    assert_eq!(twice.unwrap_err(), DriveError::Exists);
    let who = Grantee::User("theo@example.test".into());
    let expires = Some("2027-02-01T00:00:00Z");
    let grant = Grant {
        who: &who,
        role: Role::Reader,
        expires,
        discoverable: false,
    };
    let given = rig.drive.grant(&call, &id, false, &grant).await.unwrap();
    assert_eq!((&given.who, given.role), (&who, Role::Reader));
    assert_eq!(given.expires.as_deref(), expires);
    let page = rig.drive.list_permissions(&call, &id, false, None).await;
    assert_eq!(page.unwrap().permissions.len(), 2);
    rig.drive
        .revoke(&call, &id, false, &given.id)
        .await
        .unwrap();
    let twice = rig.drive.revoke(&call, &id, false, &given.id).await;
    assert_eq!(twice, Err(DriveError::NotFound));
    let named = "Plan (Aulora conflict, resolved).pdf";
    rig.drive.rename(&call, &id, false, named).await.unwrap();
    assert_eq!(rig.google.state().files[&id].name, named);
    let call = rig.call();
    let theirs = rig.drive.list_permissions(&call, FILE, rig.shared, None);
    assert_eq!(theirs.await.unwrap().permissions[0].role, Role::Owner);
    rig.allowed();
});

#[tokio::test]
async fn an_expired_token_is_refreshed_once() {
    let rig = Rig::new(false).await;
    rig.google.state().tokens = vec!["token-2".into()];
    let account = rig.drive.about(&rig.call()).await.unwrap();
    assert_eq!(account.id, "account-mira");
    assert_eq!(rig.grants.refreshed.load(SeqCst), 1);
    // A second refusal is the end of it.
    rig.google.state().tokens.clear();
    let sent = rig.google.state().seen.len();
    let refused = rig.drive.head(&rig.call(), FILE, false).await;
    assert_eq!(refused, Err(DriveError::Denied));
    assert_eq!(rig.google.state().seen.len(), sent + 2);
    let revoked = Grants {
        revoked: true,
        ..Grants::default()
    };
    let rig = Rig::with(false, revoked).await;
    let refused = rig.drive.head(&rig.call(), FILE, false).await;
    assert_eq!(refused, Err(DriveError::Denied));
    assert!(
        rig.google.state().seen.is_empty(),
        "nothing is sent without one"
    );
}

/// Bytes are never sent twice from here, whatever the answer was.
#[tokio::test]
async fn a_chunk_is_sent_once_whatever_happens() {
    let answers = [
        (Does::Fail(401, "authError"), Err(DriveError::Denied)),
        (
            Does::Fail(403, "userRateLimitExceeded"),
            Err(DriveError::RateLimited),
        ),
        (Does::Fail(503, "backendError"), Err(DriveError::Server)),
        // No status came: whether it is complete is what a status query asks.
        (Does::Lose, Err(DriveError::Transport)),
        // A 200 did, and its body broke off: a completion that names nothing (K2).
        (Does::Break, Ok(UploadReply::Done(None))),
    ];
    for (does, answer) in answers {
        let rig = Rig::new(false).await;
        let uri = rig.session(11).await;
        // A connection that has served a request is where a client may think that
        // the next one never left, and send it again.
        let call = rig.call();
        let asked = rig.drive.upload_status(&call, "session", &uri, 11).await;
        assert_eq!(asked, Ok(UploadReply::Incomplete { received: 0 }));
        rig.google.fault("PUT", "/upload/", does.clone());
        let sent = rig.put(&uri, 0, 11, b"synthetic-U").await;
        assert_eq!(sent, answer, "{does:?}");
        let puts = rig.google.seen("/upload/drive/v3/files");
        let puts = puts
            .iter()
            .filter(|s| !s.body.is_empty() && s.method == "PUT");
        assert_eq!(puts.count(), 1, "{does:?}");
    }
}

#[tokio::test]
async fn a_completion_that_lacks_a_field_names_nothing() {
    let bodies = ["", "{}", r#"{"id":"file-1"}"#, "<html>"];
    for body in bodies {
        let rig = Rig::new(false).await;
        let uri = rig.session(11).await;
        rig.google
            .fault("PUT", "/upload/", Does::Raw(200, None, body));
        let reply = rig.put(&uri, 0, 11, b"synthetic-U").await;
        assert_eq!(reply, Ok(UploadReply::Done(None)), "{body}");
    }
    let rig = Rig::new(false).await;
    let uri = rig.session(11).await;
    let odd = Does::Raw(308, Some(("range", "bytes=3-9")), "");
    rig.google.fault("PUT", "/upload/", odd);
    let reply = rig.put(&uri, 0, 11, b"synthetic-U").await;
    assert_eq!(reply, Err(DriveError::Unreadable));
}

/// R24: waiting for a token or for the end of a pause comes out of the time in which the last
/// chunk may leave, and Google never hears of one that is too late.
#[tokio::test]
async fn a_final_chunk_leaves_in_time_or_not_at_all() {
    let rig = Rig::new(false).await;
    let uri = rig.session(11).await;
    let put = async |leave_ms: i64| {
        let chunk = Chunk {
            offset: 0,
            total: 11,
            bytes: b"synthetic-U",
            leave_ms: Some(leave_ms),
        };
        rig.drive.send_chunk(&rig.call(), "s", &uri, chunk).await
    };
    rig.grants.slow_ms.store(400, SeqCst);
    assert_eq!(put(100).await, Err(DriveError::Unsent), "no token yet");
    let sent = put(5_000).await;
    assert!(matches!(sent, Ok(UploadReply::Done(Some(_)))), "{sent:?}");
    let left = rig.trace.0.lock().unwrap().last().unwrap().left;
    let waited = left.expect("it left");
    assert!(waited >= Duration::from_millis(400), "{waited:?}");

    let uri = rig.session(11).await;
    let limit = Does::Limit(429, "rateLimitExceeded", 5);
    rig.google.fault("GET", "/files/", limit);
    let read = rig.drive.head(&rig.call(), FILE, false).await;
    assert_eq!(read, Err(DriveError::RateLimited));
    let chunk = Chunk {
        offset: 0,
        total: 11,
        bytes: b"synthetic-V",
        leave_ms: Some(1_000),
    };
    let start = Instant::now();
    let sent = rig.drive.send_chunk(&rig.call(), "s", &uri, chunk).await;
    assert_eq!(sent, Err(DriveError::Unsent), "a pause of five seconds");
    assert!(start.elapsed() < Duration::from_secs(4));
    let state = rig.google.state();
    let puts = state.seen.iter().filter(|seen| seen.method == "PUT");
    assert_eq!(puts.count(), 1, "the one that was in time");
}

/// The connection is closed when a deadline passes, so nothing arrives later.
#[tokio::test]
async fn a_deadline_closes_the_connection() {
    let rig = Rig::new(false).await;
    let uri = rig.session(11).await;
    rig.google.fault("PUT", "/upload/", Does::Hang);
    let chunk = Chunk {
        offset: 0,
        total: 11,
        bytes: b"synthetic-U",
        leave_ms: None,
    };
    let start = Instant::now();
    let sent = rig
        .drive
        .send_chunk(&rig.within(300), "s", &uri, chunk)
        .await;
    assert_eq!(sent, Err(DriveError::Timeout));
    assert!(start.elapsed() < Duration::from_secs(5));
    for _ in 0..200 {
        if rig.google.state().cut == 1 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the server never saw the connection close");
}

#[tokio::test]
async fn a_token_goes_to_no_other_origin() {
    let rig = Rig::new(false).await;
    let elsewhere = Google::start().await;
    let away = format!("{}/upload/drive/v3/files?upload_id=x", elsewhere.origin);
    let away: &'static str = Box::leak(away.into_boxed_str());
    let answer = Does::Raw(200, Some(("location", away)), "");
    rig.google.fault("PATCH", "/upload/", answer);
    let opened = rig.drive.start_upload(&rig.call(), FILE, false, 11).await;
    assert_eq!(opened.unwrap_err(), DriveError::Unreadable);
    let stored = SessionUri(away.into());
    let sent = rig.put(&stored, 0, 11, b"synthetic-U").await;
    assert_eq!(sent, Err(DriveError::Refused(400)));
    let redirect = Does::Raw(302, Some(("location", away)), "");
    rig.google.fault("GET", "/files/", redirect);
    let read = rig.drive.head(&rig.call(), FILE, false).await;
    assert_eq!(read, Err(DriveError::Refused(302)));
    assert!(elsewhere.state().seen.is_empty());
}

#[tokio::test]
async fn a_limit_holds_the_next_request_back() {
    let rig = Rig::new(false).await;
    let limit = Does::Limit(403, "userRateLimitExceeded", 1);
    rig.google.fault("GET", "/files/", limit);
    let call = rig.call();
    let limited = rig.drive.head(&call, FILE, false).await;
    assert_eq!(limited, Err(DriveError::RateLimited));
    let seen = rig.google.state().seen.len();
    assert_eq!(seen, 1, "retrying is the engine's");
    // Longer than this request may take: it is not even sent.
    let early = rig.drive.head(&rig.within(200), FILE, false).await;
    assert_eq!(early, Err(DriveError::RateLimited));
    assert_eq!(rig.google.state().seen.len(), seen);
    let start = Instant::now();
    rig.drive.head(&call, FILE, false).await.unwrap();
    assert!(start.elapsed() > Duration::from_millis(500));
}

/// Whatever is done and however it fails, nothing that opens or names anything is
/// in the trace, in an error or in a `Debug`.
#[tokio::test]
async fn nothing_secret_is_ever_written_down() {
    let rig = Rig::new(true).await;
    let call = rig.call();
    let uri = rig.session(11).await;
    rig.google.fault("PUT", "/upload/", Does::Lose);
    let mut said = format!("{uri:?}");
    said += &format!("{:?}", rig.put(&uri, 0, 11, b"synthetic-U").await);
    rig.google
        .fault("GET", "/files/", Does::Fail(500, "backendError"));
    said += &format!("{:?}", rig.drive.head(&call, FILE, true).await);
    let who = Grantee::User("theo@example.test".into());
    let grant = Grant {
        who: &who,
        role: Role::Reader,
        expires: None,
        discoverable: false,
    };
    rig.google
        .fault("POST", "/permissions", Does::Fail(403, "forbidden"));
    said += &format!("{:?}", rig.drive.grant(&call, FILE, true, &grant).await);
    let events = rig.trace.0.lock().unwrap().clone();
    assert_eq!(events.len(), 4);
    said += &format!("{events:?} {:?}", AccessToken(SECRET.into()));
    for secret in [
        SECRET,
        "upload_id",
        "example.test",
        "synthetic-U",
        "127.0.0.1",
    ] {
        assert!(!said.contains(secret), "{secret} in {said}");
    }
    // What M0f's shared-drive traces assert (A10).
    assert!(
        events
            .iter()
            .all(|e| e.shared_drive.as_deref() == Some(DRIVE))
    );
    let revision = rig.drive.list_revisions(&call, FILE, None).await;
    revision.unwrap();
    let last = rig.trace.0.lock().unwrap().last().unwrap().clone();
    assert_eq!((last.method, last.all_drives), ("revisions.list", false));
    assert_eq!((last.status, last.outcome.as_str()), (Some(200), "ok"));
}

#[tokio::test]
async fn a_google_document_is_looked_at_and_exported_and_never_changed() {
    const PDF: &str = "application/pdf";
    for shared in [false, true] {
        let rig = Rig::new(shared).await;
        let drive = shared.then_some(DRIVE);
        rig.google.create_native("doc", drive, "document", "Plan");
        rig.google.write_native("doc", 7, PDF, b"synthetic");
        let found = rig.drive.native(&rig.call(), "doc").await.unwrap();
        assert_eq!(found.name, "Plan");
        assert_eq!(found.mime, "application/vnd.google-apps.document");
        assert_eq!(found.modified, "2027-01-01T00:00:07.000Z");
        assert_eq!(found.drive_id.as_deref(), drive);
        assert!(found.can_download && !found.trashed);
        let bytes = rig.drive.export(&rig.call(), "doc", PDF).await.unwrap();
        assert_eq!(bytes, b"synthetic");

        // Too large, not allowed, and not such a file at all.
        let large = vec![0; aulora_google_drive::MOST_EXPORT + 1];
        rig.google.write_native("doc", 8, PDF, &large);
        let refused = rig.drive.export(&rig.call(), "doc", PDF).await;
        assert_eq!(refused, Err(DriveError::Refused(403)));
        rig.google.write_native("doc", 9, PDF, b"synthetic");
        rig.google.state().natives.get_mut("doc").unwrap().locked = true;
        let found = rig.drive.native(&rig.call(), "doc").await.unwrap();
        assert!(!found.can_download);
        for file in ["doc", FILE] {
            let refused = rig.drive.export(&rig.call(), file, PDF).await;
            assert_eq!(refused, Err(DriveError::Refused(403)), "{file}");
        }
        let missing = rig.drive.export(&rig.call(), "../doc", PDF).await;
        assert_eq!(missing, Err(DriveError::NotFound));
        let state = rig.google.state();
        assert!(state.seen.iter().all(|request| request.method == "GET"));
        assert!(state.violations.is_empty(), "{:?}", state.violations);
    }
}

#[tokio::test]
async fn a_google_doc_is_changed_once_and_from_the_revision_that_was_seen() {
    let rig = Rig::new(false).await;
    rig.google.create_doc("doc", "Plan", &[("One", &["one"])]);
    let read = async || {
        let bytes = rig.drive.document(&rig.call(), "doc").await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        body["revisionId"].as_str().unwrap().to_owned()
    };
    let insert = |revision: &str, text: &str| {
        let place = serde_json::json!({"index": 1, "tabId": "t.0"});
        let request = serde_json::json!({"insertText": {"location": place, "text": text}});
        let control = serde_json::json!({"targetRevisionId": revision});
        serde_json::json!({"requests": [request], "writeControl": control})
    };
    let text = || rig.google.in_doc("doc", |doc| doc.text(0));
    let seen = read().await;
    let after = rig
        .drive
        .change_document(&rig.call(), "doc", &insert(&seen, "a"))
        .await;
    assert_eq!(after.unwrap(), Some(read().await));
    assert_eq!(text(), "aone\n");
    // An answer that is lost can hide a success, and nothing here tries again.
    rig.google.fault("POST", ":batchUpdate", Does::Lose);
    let lost = rig
        .drive
        .change_document(&rig.call(), "doc", &insert(&seen, "b"))
        .await;
    assert!(!aulora_google_drive::undone(lost.unwrap_err()));
    assert_eq!(rig.google.seen(":batchUpdate").len(), 2);
    assert_eq!(text().matches('b').count(), 1);
    // These say for certain that nothing was done.
    let before = text();
    let odd = rig
        .drive
        .change_document(&rig.call(), "doc", &insert("rev-0", "c"))
        .await;
    assert!(aulora_google_drive::undone(odd.unwrap_err()));
    rig.google.in_doc("doc", |doc| doc.read_only = true);
    let refused = rig
        .drive
        .change_document(&rig.call(), "doc", &insert(&seen, "d"))
        .await;
    assert_eq!(refused, Err(DriveError::Refused(403)));
    let missing = rig.drive.document(&rig.call(), "other").await;
    assert_eq!(missing, Err(DriveError::NotFound));
    assert_eq!(text(), before);
    let state = rig.google.state();
    assert!(state.violations.is_empty(), "{:?}", state.violations);
}

#[tokio::test]
async fn a_google_sheet_is_read_in_part_and_changed_once() {
    let rig = Rig::new(false).await;
    let mut sheet = google::sheets::Sheet::new(0, "It's", 20, 5);
    sheet.set(1, 1, serde_json::json!({"stringValue": "one"}));
    rig.google.create_book("book", "Budget", vec![sheet]);
    let ranges = ["'It''s'!B2:B3".to_owned(), "'It''s'!A1".to_owned()];
    let mask = "sheets(properties(title),data(startRow,rowData(values(userEnteredValue))))";
    let bytes = rig
        .drive
        .spreadsheet(&rig.call(), "book", &ranges, mask)
        .await;
    let body: serde_json::Value = serde_json::from_slice(&bytes.unwrap()).unwrap();
    // One answer for each range, in the same order, and nothing that wasn't named.
    let data = &body["sheets"][0]["data"];
    assert_eq!(data.as_array().unwrap().len(), 2);
    let cell = &data[0]["rowData"][0]["values"][0];
    assert_eq!(cell["userEnteredValue"]["stringValue"], "one");
    assert!(body.get("developerMetadata").is_none());
    let insert = |id: i64| {
        let range = serde_json::json!({"sheetId": 0, "dimension": "ROWS",
            "startIndex": 1, "endIndex": 2});
        let made = serde_json::json!({"metadataId": id, "metadataKey": "aulora",
            "metadataValue": "x", "location": {"spreadsheet": true}, "visibility": "PROJECT"});
        serde_json::json!({"requests": [
            {"createDeveloperMetadata": {"developerMetadata": made}},
            {"insertDimension": {"range": range, "inheritFromBefore": true}},
        ]})
    };
    let rows = || rig.google.state().books["book"].sheets[0].rows;
    let call = rig.call();
    // An answer that is lost can hide a success, and nothing here tries again.
    rig.google.fault("POST", ":batchUpdate", Does::Lose);
    let body = insert(5);
    let lost = rig.drive.change_spreadsheet(&call, "book", &body).await;
    assert!(!aulora_google_drive::undone(lost.unwrap_err()));
    assert_eq!((rig.google.seen(":batchUpdate").len(), rows()), (1, 21));
    // Whoever does gets a refusal, and all of the request with it.
    let again = rig.drive.change_spreadsheet(&call, "book", &body).await;
    assert_eq!(again, Err(DriveError::Refused(400)));
    assert_eq!(rows(), 21);
    let next = insert(6);
    let next = rig.drive.change_spreadsheet(&call, "book", &next).await;
    assert_eq!((next, rows()), (Ok(()), 22));
    let state = rig.google.state();
    assert!(state.violations.is_empty(), "{:?}", state.violations);
}

#[tokio::test]
async fn a_presentation_is_changed_only_at_the_revision_that_was_seen() {
    let rig = Rig::new(false).await;
    let deck = google::slides::Presentation::new(&[("slide_one", &["one"])]);
    rig.google.create_deck("deck", "Talk", deck);
    let call = rig.call();
    let read = async || {
        let mask = "revisionId,slides(objectId)";
        let bytes = rig.drive.presentation(&call, "deck", mask).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            body["slides"][0],
            serde_json::json!({"objectId": "slide_one"})
        );
        body["revisionId"].as_str().unwrap().to_owned()
    };
    let insert = |revision: &str| {
        serde_json::json!({
            "requests": [{"insertText": {"objectId": "slide_one_0", "insertionIndex": 0,
                "text": "a"}}],
            "writeControl": {"requiredRevisionId": revision},
        })
    };
    let text = || {
        let text =
            |deck: &mut google::slides::Presentation| deck.element("slide_one_0").unwrap().text();
        rig.google.in_deck("deck", text)
    };
    let seen = read().await;
    let body = insert(&seen);
    let after = rig.drive.change_presentation(&call, "deck", &body).await;
    let now = read().await;
    assert_eq!(after, Ok(Some(now.clone())));
    // The same again is refused, so a lost answer can't lead to two of them.
    let again = rig.drive.change_presentation(&call, "deck", &body).await;
    assert_eq!(again, Err(DriveError::Refused(400)));
    rig.google.fault("POST", ":batchUpdate", Does::Lose);
    let body = insert(&now);
    let lost = rig.drive.change_presentation(&call, "deck", &body).await;
    assert!(!aulora_google_drive::undone(lost.unwrap_err()));
    assert_eq!(rig.google.seen(":batchUpdate").len(), 3);
    assert_eq!(text(), "aaone");
    rig.google.in_deck("deck", |deck| deck.read_only = true);
    let refused = rig.drive.change_presentation(&call, "deck", &body).await;
    assert_eq!(refused, Err(DriveError::Refused(403)));
    let state = rig.google.state();
    assert!(state.violations.is_empty(), "{:?}", state.violations);
}

/// An ID with so many bytes around it that nobody asked for.
async fn padded(rig: &Rig, bytes: usize) -> Result<String, DriveError> {
    let body = format!(r#"{{"ids":["new-1"],"more":"{}"}}"#, "x".repeat(bytes));
    let answer = Does::Raw(200, None, Box::leak(body.into_boxed_str()));
    rig.google.fault("GET", "/files/generateIds", answer);
    rig.drive.generate_id(&rig.call()).await
}

#[tokio::test]
async fn an_answer_of_any_length_is_not_read_to_its_end() {
    let rig = Rig::new(false).await;
    let mib = 1024 * 1024;
    assert_eq!(padded(&rig, mib).await.unwrap(), "new-1");
    assert_eq!(padded(&rig, 16 * mib).await, Err(DriveError::Unreadable));
}
