//! Uploads, downloads and what other features do with them, on a real server with a
//! store in memory.
#[path = "../../tests/bucket/mod.rs"]
pub(crate) mod bucket;

use super::*;
use crate::{
    Caller, chat, execute, modules, query, run_next,
    seats::{PATIENCE, STALLED},
    support::{Fixture, call, server_with},
};
use aulora_api::{
    Code, Command, Query,
    attachments::{
        Attachment, Discard, Finish, Get, GetLimits, GetProgress, PART, Start, Started, Variant,
        part,
    },
};
use aulora_api::{
    chat::{Delete, SendMessage},
    people::{GetProfile, RemoveAvatar},
};
use axum::{
    extract::{Path, State as Shared},
    http::HeaderMap,
};
use bucket::{Bucket, Fault};
use futures_util::future::join_all;
use serde_json::json;
use sqlx::AssertSqlSafe;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nsynthetic picture";
const HOUR: i64 = 60 * 60 * 1000;
const DAY: i64 = 24 * HOUR;

pub(crate) fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

pub(crate) fn code<T: std::fmt::Debug>(result: Result<T>) -> Code {
    result.unwrap_err().code()
}

pub(crate) struct World {
    pub server: Fixture,
    pub bucket: Arc<Bucket>,
    pub http: reqwest::Client,
}

/// `owner`, `mira`, `theo` and `vera` are members. `open` is a public channel, and
/// `secret` a private one with Mira and Theo in it. `stranger` is no member.
pub(crate) async fn world() -> Option<World> {
    world_with(&[]).await
}

pub(crate) async fn world_with(env: &[(&str, &str)]) -> Option<World> {
    let bucket = Arc::new(Bucket::default());
    let server = server_with(modules(), |settings| {
        bucket.install(settings);
        for (name, value) in env {
            settings.env = settings.env.with(name, value);
        }
    })
    .await?;
    for name in ["owner", "mira", "theo", "vera", "stranger"] {
        server.sign_in(name).await;
    }
    let everyone = access::Permissions::of(&[
        access::Permission::ViewChannel,
        access::Permission::ReadHistory,
        access::Permission::SendMessages,
        access::Permission::AttachFiles,
    ]);
    let sql = format!(
        "UPDATE workspace SET id = 'w', claimed_at = 1;
         INSERT INTO roles (id, name, position, permissions)
            VALUES ('everyone', 'everyone', 0, {});
         INSERT INTO members (user_id, owner, joined_at) VALUES
            ('owner', true, 1), ('mira', false, 2), ('theo', false, 3), ('vera', false, 4);
         INSERT INTO channels (id, kind, name, private, created_at) VALUES
            ('open', 'text', '', false, 1), ('secret', 'text', '', true, 1);
         INSERT INTO channel_members VALUES ('secret', 'mira', 1), ('secret', 'theo', 1);",
        everyone.bits()
    );
    let world = World {
        server,
        bucket,
        http: reqwest::Client::new(),
    };
    world.sql(&sql).await;
    Some(world)
}

/// An answer to a download.
pub(crate) struct Got {
    pub status: u16,
    pub headers: reqwest::header::HeaderMap,
    pub body: Vec<u8>,
}

impl World {
    pub(crate) async fn sql(&self, text: &str) {
        sqlx::raw_sql(AssertSqlSafe(text))
            .execute(self.server.state.pool())
            .await
            .unwrap();
    }

    pub(crate) async fn count(&self, text: &str) -> i64 {
        sqlx::query_scalar(AssertSqlSafe(text))
            .fetch_one(self.server.state.pool())
            .await
            .unwrap()
    }

    pub(crate) async fn run<C: Command>(&self, user: &str, command: C) -> Result<C::Output> {
        let (caller, _) = self.server.sign_in(user).await;
        self.run_as(&caller, &format!("op-{}", rand::random::<u64>()), &command)
            .await
    }

    pub(crate) async fn run_as<C: Command>(
        &self,
        caller: &Caller,
        op: &str,
        command: &C,
    ) -> Result<C::Output> {
        let call = call(op, self.server.now(), command);
        let output = execute(&self.server.state, caller, &call).await?;
        Ok(serde_json::from_value(output)?)
    }

    pub(crate) async fn ask<Q: Query>(&self, caller: &Caller, question: Q) -> Result<Q::Output> {
        let args = serde_json::to_value(question)?;
        let output = query(&self.server.state, caller, Q::NAME, args).await?;
        Ok(serde_json::from_value(output)?)
    }

    pub(crate) async fn put(&self, token: &str, path: &str, bytes: &[u8]) -> u16 {
        let url = format!("http://{}{path}", self.server.address);
        let sent = self.http.put(url).bearer_auth(token).body(bytes.to_vec());
        sent.send().await.unwrap().status().as_u16()
    }

    pub(crate) async fn get(&self, path: &str, range: Option<&str>) -> Got {
        let mut asked = self
            .http
            .get(format!("http://{}{path}", self.server.address));
        if let Some(range) = range {
            asked = asked.header("range", range);
        }
        let answer = asked.send().await.unwrap();
        Got {
            status: answer.status().as_u16(),
            headers: answer.headers().clone(),
            body: answer.bytes().await.map(|b| b.to_vec()).unwrap_or_default(),
        }
    }

    pub(crate) async fn start(
        &self,
        user: &str,
        place: Place,
        mime: &str,
        bytes: &[u8],
    ) -> Result<Started> {
        let start = Start {
            place,
            name: "Report é.png".into(),
            mime: mime.into(),
            size: bytes.len() as u64,
            dimensions: Some("2x2".into()),
            blurhash: None,
            thumbnail_size: None,
        };
        self.run(user, start).await
    }

    /// A finished upload.
    pub(crate) async fn upload(&self, user: &str, place: Place, mime: &str, bytes: &[u8]) -> Id {
        let started = self.start(user, place, mime, bytes).await.unwrap();
        let (_, token) = self.server.sign_in(user).await;
        for (index, bytes) in bytes.chunks(PART as usize).enumerate() {
            let path = part(&started.id, Variant::Original, index as u32);
            assert_eq!(self.put(&token, &path, bytes).await, 204);
        }
        self.run(user, Finish { id: started.id }).await.unwrap()
    }

    /// As a feature does it, inside its own command.
    pub(crate) async fn attach(
        &self,
        user: &str,
        holder: &str,
        place: Place,
        ids: &[Id],
    ) -> Result<()> {
        let (caller, _) = self.server.sign_in(user).await;
        let mut ctx = Ctx::begin(&self.server.state, None).await?;
        let (user, now) = (caller.user, ctx.now);
        attach(ctx.db(), &user, held_by(holder), &place, ids, now).await?;
        ctx.commit().await
    }

    pub(crate) async fn release(&self, holder: &str) {
        let mut ctx = Ctx::begin(&self.server.state, None).await.unwrap();
        let now = ctx.now;
        release(ctx.db(), held_by(holder), None, now).await.unwrap();
        ctx.commit().await.unwrap();
    }

    pub(crate) async fn see(&self, user: &str, file: &Id) -> Option<Attachment> {
        let (caller, _) = self.server.sign_in(user).await;
        let ids = vec![file.clone()];
        self.ask(&caller, Get { ids }).await.unwrap().pop()
    }

    pub(crate) async fn sweep(&self) {
        self.sql(
            "UPDATE jobs SET run_at = 0 WHERE kind = 'attachments.sweep';
             DELETE FROM jobs WHERE kind <> 'attachments.sweep'",
        )
        .await;
        assert!(run_next(&self.server.state).await.unwrap());
        assert_eq!(
            self.count("SELECT count(*) FROM jobs WHERE error IS NOT NULL")
                .await,
            0
        );
    }
}

fn held_by(id: &str) -> Holder<'_> {
    Holder {
        feature: "chat",
        id,
    }
}

fn channel(name: &str) -> Place {
    Place::Channel(id(name))
}

/// Bytes that differ from part to part.
fn long(length: usize) -> Vec<u8> {
    let mut bytes: Vec<u8> = (0..length).map(|i| (i / 1000 % 251) as u8).collect();
    bytes[..PNG.len()].copy_from_slice(PNG);
    bytes
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_goes_in_sealed_and_comes_out_whole() {
    let Some(world) = world().await else { return };
    let bytes = long(2 * PART as usize + 100);
    let file = world.upload("mira", Place::Own, "image/png", &bytes).await;
    // Three objects, none of which holds anything readable.
    let keys = world.bucket.keys();
    assert_eq!(keys.len(), 3);
    for key in &keys {
        let stored = world.bucket.object(key).unwrap();
        assert!(!stored.windows(9).any(|w| w == b"synthetic"));
    }
    let row: String = sqlx::query_scalar("SELECT name || mime || dimensions FROM attachments")
        .fetch_one(world.server.state.pool())
        .await
        .unwrap();
    assert!(!row.contains("Report") && !row.contains("image/png") && !row.contains("2x2"));

    let seen = world.see("mira", &file).await.unwrap();
    assert_eq!(seen.name.as_deref(), Some("Report é.png"));
    assert_eq!(seen.mime.as_deref(), Some("image/png"));
    assert_eq!(seen.size, bytes.len() as u64);
    let got = world.get(&seen.url, None).await;
    assert_eq!((got.status, got.body == bytes), (200, true));
    assert_eq!(got.headers["content-type"], "image/png");
    assert_eq!(got.headers["cache-control"], "private, no-store");
    assert_eq!(got.headers["x-content-type-options"], "nosniff");

    // Across the seam between two parts.
    let (from, to) = (PART as usize - 5, PART as usize + 4);
    let got = world
        .get(&seen.url, Some(&format!("bytes={from}-{to}")))
        .await;
    assert_eq!((got.status, got.body), (206, bytes[from..=to].to_vec()));
    assert_eq!(
        got.headers["content-range"],
        format!("bytes {from}-{to}/{}", bytes.len()).as_str()
    );
    // Only the parts that hold it are fetched.
    let before = world.bucket.count("GET");
    let got = world.get(&seen.url, Some("bytes=-10")).await;
    assert_eq!(got.body, bytes[bytes.len() - 10..]);
    assert_eq!(world.bucket.count("GET"), before + 1);
    let got = world.get(&seen.url, Some("bytes=999999999-")).await;
    assert_eq!(got.status, 416);
    world.server.close().await;
}

/// Until this is so. Nobody waits for it longer than for a place.
async fn until(what: &str, so: impl Fn() -> bool) {
    let begun = Instant::now();
    while !so() {
        assert!(begun.elapsed() < PATIENCE, "it takes too long until {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// What the server has in memory is what it read from the storage, a part for each place.
#[tokio::test(flavor = "multi_thread")]
async fn readers_that_stop_fill_no_memory_and_keep_nobody_from_a_photo() {
    let Some(world) = world().await else { return };
    let film = long(PART as usize);
    let film = world.upload("mira", Place::Own, "video/mp4", &film).await;
    let photo = world.upload("theo", Place::Own, "image/png", PNG).await;
    let url = world.see("mira", &film).await.unwrap().url;
    let theirs = world.see("theo", &photo).await.unwrap().url;
    let token = url.rsplit('/').next().unwrap();
    let before = world.bucket.count("GET");
    let begun = Instant::now();
    let readers = (0..600).map(|_| {
        let (state, token) = (world.server.state.clone(), token.to_owned());
        tokio::spawn(async move {
            // They have the headers, and never take a byte.
            let headers = HeaderMap::new();
            let answer = serve::download(Shared(state), Path(token), headers).await;
            std::future::pending::<()>().await;
            drop(answer);
        })
    });
    let readers: Vec<_> = readers.collect();
    let parts = || world.bucket.count("GET") - before;
    until("all of their places are taken", || {
        parts() >= DOWNLOADS_EACH
    })
    .await;
    // Somebody else doesn't wait for any of them.
    let asked = Instant::now();
    assert_eq!(world.get(&theirs, None).await.body, PNG);
    assert!(asked.elapsed() < PATIENCE / 2);
    let most = |begun: Instant| {
        let turns = 1 + begun.elapsed().as_secs() / STALLED.as_secs();
        // With the photo.
        1 + DOWNLOADS_EACH * usize::try_from(turns).unwrap()
    };
    assert!(parts() <= most(begun), "{} parts", parts());
    // Whoever has stopped loses the place, and the next ones get it.
    until("the next ones have a place", || {
        parts() > 1 + DOWNLOADS_EACH
    })
    .await;
    assert!(begun.elapsed() >= STALLED);
    assert!(parts() <= most(begun), "{} parts", parts());
    for reader in readers {
        reader.abort();
    }
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_that_nobody_reads_ends_and_a_film_goes_on_elsewhere() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let Some(world) = world().await else { return };
    let bytes = long(3 * PART as usize);
    let film = world.upload("mira", Place::Own, "video/mp4", &bytes).await;
    let url = world.see("mira", &film).await.unwrap().url;
    let open = async || {
        let address = world.server.address.to_string();
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        let ask = format!("GET {url} HTTP/1.1\r\nhost: aulora\r\n\r\n");
        stream.write_all(ask.as_bytes()).await.unwrap();
        stream
    };
    // A player that somebody pulls to and fro leaves many behind. The last one plays.
    for _ in 0..2 * DOWNLOADS_EACH {
        let mut left = open().await;
        left.read_u8().await.unwrap();
    }
    let from = 2 * PART as usize + 7;
    let asked = Instant::now();
    let got = world.get(&url, Some(&format!("bytes={from}-"))).await;
    assert_eq!((got.status, got.body == bytes[from..]), (206, true));
    assert!(asked.elapsed() < STALLED, "it waited for those");

    // One that stays and reads nothing gets less than was promised, and then an end.
    let mut stopped = open().await;
    tokio::time::sleep(STALLED * 2).await;
    let mut got = Vec::new();
    let end = tokio::time::timeout(STALLED, stopped.read_to_end(&mut got)).await;
    assert!(end.is_ok(), "it stays open");
    assert!(!got.is_empty() && got.len() < bytes.len(), "{}", got.len());
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_stops_in_a_part_keeps_nobody_from_uploading() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let Some(world) = world().await else { return };
    let bytes = long(PART as usize);
    let open = world.start("mira", Place::Own, "image/png", &bytes).await;
    let path = part(&open.unwrap().id, Variant::Original, 0);
    let (_, token) = world.server.sign_in("mira").await;
    let photo = world.upload("mira", Place::Own, "image/png", PNG).await;
    let stop = async || {
        let address = world.server.address.to_string();
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        let head = format!(
            "PUT {path} HTTP/1.1\r\nhost: aulora\r\nauthorization: Bearer {token}\r\n\
             content-length: {PART}\r\n\r\n"
        );
        stream.write_all(head.as_bytes()).await.unwrap();
        stream.write_all(&bytes[..1000]).await.unwrap();
        stream
    };
    let begun = Instant::now();
    let mut stopped = vec![];
    for _ in 0..3 * UPLOADS_EACH {
        stopped.push(stop().await);
    }
    tokio::time::sleep(STALLED / 3).await;
    // Neither somebody else nor her own downloads wait for them.
    let asked = Instant::now();
    world.upload("theo", Place::Own, "image/png", PNG).await;
    let url = world.see("mira", &photo).await.unwrap().url;
    assert_eq!(world.get(&url, None).await.body, PNG);
    assert!(asked.elapsed() < STALLED, "they waited for those");
    // Whoever sends nothing loses the place, so her own next part has its turn.
    assert_eq!(world.put(&token, &path, &bytes).await, 204);
    assert!(begun.elapsed() >= STALLED);
    let mut answer = vec![0; 12];
    stopped[0].read_exact(&mut answer).await.unwrap();
    assert_eq!(answer, b"HTTP/1.1 503");
    world.server.close().await;
}

/// The whole part is on its way, and an answer that comes before its end can get lost.
#[tokio::test(flavor = "multi_thread")]
async fn a_part_that_nobody_takes_is_refused_so_that_the_client_hears_it() {
    let Some(world) = world().await else { return };
    let bytes = long(PART as usize);
    let open = world.start("mira", Place::Own, "image/png", &bytes).await;
    let id = open.unwrap().id;
    let (_, mira) = world.server.sign_in("mira").await;
    let (_, theo) = world.server.sign_in("theo").await;
    let first = part(&id, Variant::Original, 0);
    for _ in 0..5 {
        assert_eq!(world.put(&theo, &first, &bytes).await, 404);
        let other = part(&id, Variant::Original, 1);
        assert_eq!(world.put(&mira, &other, &bytes).await, 404);
        assert_eq!(world.put(&mira, &first, &bytes[1..]).await, 400);
    }
    assert_eq!(world.put(&mira, &first, &bytes).await, 204);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_channel_full_of_pictures_loads_all_of_them() {
    let Some(world) = world_with(&[("UPLOAD_RATE_LIMIT", "1000")]).await else {
        return;
    };
    let picture = |at: usize| {
        let mut bytes = long(200_000);
        bytes.extend(at.to_string().bytes());
        bytes
    };
    let mut ids = vec![];
    for at in 0..40 {
        let bytes = picture(at);
        ids.push(world.upload("mira", Place::Own, "image/png", &bytes).await);
    }
    let (caller, _) = world.server.sign_in("mira").await;
    let seen = world.ask(&caller, Get { ids }).await.unwrap();
    assert_eq!(seen.len(), 40);
    let all = join_all(seen.iter().map(|one| world.get(&one.url, None))).await;
    for (at, got) in all.iter().enumerate() {
        assert_eq!((got.status, got.body == picture(at)), (200, true), "{at}");
    }
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_interrupted_upload_goes_on_where_it_stopped() {
    let Some(world) = world().await else { return };
    let bytes = long(PART as usize + 10);
    let (first, second) = bytes.split_at(PART as usize);
    let upload = world
        .start("mira", Place::Own, "image/png", &bytes)
        .await
        .unwrap();
    assert_eq!((upload.parts, upload.part_size), (2, PART));
    let (caller, token) = world.server.sign_in("mira").await;
    let path = |index| part(&upload.id, Variant::Original, index);
    // The store got the first try, and the answer was lost.
    world.bucket.fault("PUT", Fault::Lost);
    assert_eq!(world.put(&token, &path(0), first).await, 503);
    let progress = GetProgress {
        id: upload.id.clone(),
    };
    let seen = world.ask(&caller, progress.clone()).await.unwrap();
    assert_eq!((seen.finished, seen.original), (false, vec![]));
    let finish = Finish {
        id: upload.id.clone(),
    };
    assert_eq!(
        code(world.run("mira", finish.clone()).await),
        Code::Conflict
    );
    // Parts come in any order, twice, and only with the right length.
    assert_eq!(world.put(&token, &path(1), second).await, 204);
    assert_eq!(world.put(&token, &path(0), first).await, 204);
    assert_eq!(world.put(&token, &path(0), first).await, 204);
    assert_eq!(world.put(&token, &path(1), first).await, 400);
    assert_eq!(world.put(&token, &path(2), second).await, 404);
    let seen = world.ask(&caller, progress).await.unwrap();
    assert_eq!(seen.original, [0, 1]);
    // A repeated operation gets the first answer, and another one the same.
    for op in ["one", "one", "two"] {
        let done = world.run_as(&caller, op, &finish).await.unwrap();
        assert_eq!(done, upload.id);
    }
    assert_eq!(world.put(&token, &path(0), first).await, 409);
    let seen = world.see("mira", &upload.id).await.unwrap();
    assert_eq!(world.get(&seen.url, None).await.body, bytes);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn size_type_and_place_are_checked_by_the_server() {
    let Some(world) = world_with(&[("UPLOAD_MAX_BYTES", "1000")]).await else {
        return;
    };
    let (caller, token) = world.server.sign_in("mira").await;
    let limits = world.ask(&caller, GetLimits {}).await.unwrap();
    assert_eq!(limits.max_bytes, 1000);
    let too_large = world
        .start("mira", Place::Own, "image/png", &[0; 1001])
        .await;
    assert_eq!(code(too_large), Code::Invalid);
    // The limit that an owner saved in administration wins over the server's.
    world
        .sql("UPDATE storage_limits SET quota_bytes = 0, max_upload_bytes = 2000")
        .await;
    world
        .start("mira", Place::Own, "image/png", &[0; 1001])
        .await
        .unwrap();

    // A page that says it is a picture is only ever saved.
    let page = b"<script>alert(1)</script>";
    let file = world.upload("mira", Place::Own, "image/png", page).await;
    let seen = world.see("mira", &file).await.unwrap();
    assert_eq!(seen.mime.as_deref(), Some("application/octet-stream"));
    let got = world.get(&seen.url, None).await;
    assert_eq!(got.headers["content-type"], "application/octet-stream");
    assert!(
        got.headers["content-disposition"]
            .to_str()
            .unwrap()
            .starts_with("attachment")
    );

    // Not into a channel one isn't in, and nobody else's upload.
    let hidden = world
        .start("vera", channel("secret"), "image/png", PNG)
        .await;
    assert_eq!(code(hidden), Code::NotFound);
    assert!(
        world
            .start("stranger", Place::Own, "image/png", PNG)
            .await
            .is_err()
    );
    let theirs = world
        .start("theo", Place::Own, "image/png", PNG)
        .await
        .unwrap();
    let path = part(&theirs.id, Variant::Original, 0);
    assert_eq!(world.put(&token, &path, PNG).await, 404);
    assert_eq!(world.put("token-nobody", &path, PNG).await, 401);
    let finish = Finish {
        id: theirs.id.clone(),
    };
    assert_eq!(code(world.run("mira", finish).await), Code::NotFound);
    let discard = Discard { id: theirs.id };
    assert_eq!(code(world.run("mira", discard).await), Code::NotFound);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_right_or_in_a_timeout_nothing_is_uploaded() {
    let Some(world) = world().await else { return };
    let upload = world
        .start("mira", channel("open"), "image/png", PNG)
        .await
        .unwrap();
    let (_, token) = world.server.sign_in("mira").await;
    let path = part(&upload.id, Variant::Original, 0);
    world
        .sql("UPDATE members SET timeout_until = 9000000000000 WHERE user_id = 'mira'")
        .await;
    assert_eq!(world.put(&token, &path, PNG).await, 403);
    assert_eq!(
        code(world.start("mira", Place::Own, "image/png", PNG).await),
        Code::Denied
    );
    world
        .sql("UPDATE members SET timeout_until = NULL WHERE user_id = 'mira'")
        .await;
    assert_eq!(world.put(&token, &path, PNG).await, 204);
    let without = access::Permissions::of(&[access::Permission::ViewChannel]).bits();
    world
        .sql(&format!("UPDATE roles SET permissions = {without}"))
        .await;
    let finish = Finish { id: upload.id };
    assert_eq!(code(world.run("mira", finish).await), Code::Denied);
    assert_eq!(
        code(world.start("mira", Place::Own, "image/png", PNG).await),
        Code::Denied
    );
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_is_read_by_whoever_reads_its_channel() {
    let Some(world) = world().await else { return };
    let file = world.upload("mira", Place::Own, "image/png", PNG).await;
    assert!(
        world.see("theo", &file).await.is_none(),
        "nobody has it yet"
    );
    world
        .attach("mira", "m1", channel("secret"), std::slice::from_ref(&file))
        .await
        .unwrap();
    let theirs = world.see("theo", &file).await.unwrap();
    assert_eq!(world.get(&theirs.url, None).await.body, PNG);
    for outside in ["vera", "owner", "stranger"] {
        let (caller, _) = world.server.sign_in(outside).await;
        let ids = vec![file.clone()];
        let seen = world.ask(&caller, Get { ids }).await;
        assert!(seen.is_err() || seen.unwrap().is_empty(), "{outside}");
    }
    // A member of the channel uses it there again, and nowhere else.
    let same = std::slice::from_ref(&file);
    world
        .attach("theo", "m2", channel("secret"), same)
        .await
        .unwrap();
    let moved = world.attach("theo", "m3", channel("open"), same).await;
    assert_eq!(code(moved), Code::NotFound);
    let moved = world.attach("mira", "m3", channel("open"), same).await;
    assert_eq!(code(moved), Code::NotFound);

    // Out of the channel, the address from before ends too.
    world
        .sql("DELETE FROM channel_members WHERE user_id = 'theo'")
        .await;
    assert_eq!(world.get(&theirs.url, None).await.status, 404);
    assert!(world.see("theo", &file).await.is_none());
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_file_says_nothing_about_the_others_beside_it() {
    let Some(world) = world().await else { return };
    let there = world.upload("mira", Place::Own, "image/png", PNG).await;
    let deleted = world.upload("mira", Place::Own, "image/png", PNG).await;
    for (holder, file) in [("m1", &there), ("m2", &deleted)] {
        world
            .attach(
                "mira",
                holder,
                channel("secret"),
                std::slice::from_ref(file),
            )
            .await
            .unwrap();
    }
    world.release("m2").await;
    let open = world.start("mira", channel("secret"), "image/png", PNG);
    let open = open.await.unwrap().id;
    let mut ids = [there.clone(), deleted.clone(), open];
    for _ in 0..ids.len() {
        ids.rotate_left(1);
        for (user, mut sees) in [
            ("theo", vec![there.clone()]),
            // Whoever uploaded it still has it for a day.
            ("mira", vec![there.clone(), deleted.clone()]),
        ] {
            let (caller, _) = world.server.sign_in(user).await;
            let found = world.ask(&caller, Get { ids: ids.to_vec() }).await.unwrap();
            let mut found: Vec<Id> = found.into_iter().map(|file| file.id).collect();
            found.sort();
            sees.sort();
            assert_eq!(found, sees, "{user} asks for {ids:?}");
        }
    }
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_address_ends_with_its_time_its_session_and_its_account() {
    let Some(world) = world().await else { return };
    let file = world.upload("mira", Place::Own, "image/png", PNG).await;
    let url = async || world.see("mira", &file).await.unwrap().url;
    let first = url().await;
    assert_eq!(world.get(&first, None).await.status, 200);
    world.server.advance(link::LASTS_MS);
    assert_eq!(world.get(&first, None).await.status, 403);
    for end in [
        "UPDATE sessions SET revoked_at = 1",
        "UPDATE users SET disabled_at = 1 WHERE id = 'mira'",
    ] {
        let url = url().await;
        assert_eq!(world.get(&url, None).await.status, 200);
        world.sql(end).await;
        assert_eq!(world.get(&url, None).await.status, 403, "{end}");
        world.sql("UPDATE users SET disabled_at = NULL").await;
    }
    // A token can't be made up or changed, and names nothing.
    let url = url().await;
    let (path, token) = url.rsplit_once('/').unwrap();
    assert!(!token.contains(file.as_str()));
    let mut changed = token.to_owned().into_bytes();
    let last = changed.len() - 2;
    changed[last] = if changed[last] == b'A' { b'B' } else { b'A' };
    let changed = String::from_utf8(changed).unwrap();
    for bad in [changed.as_str(), "x", "a.b"] {
        assert_eq!(world.get(&format!("{path}/{bad}"), None).await.status, 403);
    }
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_or_missing_part_is_never_given_out() {
    let Some(world) = world().await else { return };
    let bytes = long(PART as usize + 10);
    let file = world.upload("mira", Place::Own, "image/png", &bytes).await;
    let url = world.see("mira", &file).await.unwrap().url;
    let keys: Vec<String> = sqlx::query_scalar("SELECT key FROM attachment_parts ORDER BY idx")
        .fetch_all(world.server.state.pool())
        .await
        .unwrap();
    let second = world.bucket.object(&keys[1]).unwrap();
    // The first part in the place of the second.
    world
        .bucket
        .change(&keys[1], world.bucket.object(&keys[0]).unwrap());
    let got = world.get(&url, None).await;
    assert!(got.body.len() < bytes.len(), "the connection breaks off");
    let mut altered = second.clone();
    let last = altered.len() - 1;
    altered[last] ^= 1;
    world.bucket.change(&keys[1], altered);
    assert!(world.get(&url, Some("bytes=-5")).await.body.is_empty());
    world.bucket.change(&keys[1], second);
    // One failure of the store is tried again.
    world.bucket.fault("GET", Fault::Down);
    assert_eq!(world.get(&url, None).await.body, bytes);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_nothing_holds_goes_and_its_bytes_wait_for_the_backups() {
    let Some(world) = world().await else { return };
    let kept = world.upload("mira", Place::Own, "image/png", PNG).await;
    let own = std::slice::from_ref(&kept);
    world
        .attach("mira", "m1", channel("open"), own)
        .await
        .unwrap();
    let unused = world.upload("mira", Place::Own, "image/png", PNG).await;
    let abandoned = world
        .start("mira", Place::Own, "image/png", PNG)
        .await
        .unwrap();
    // A copy shares the bytes and lives on its own.
    let (caller, _) = world.server.sign_in("theo").await;
    let mut ctx = Ctx::begin(&world.server.state, Some(caller)).await.unwrap();
    let copies = copy(&mut ctx, own).await.unwrap();
    let (theo, now, there) = (id("theo"), ctx.now, channel("secret"));
    attach(ctx.db(), &theo, held_by("m9"), &there, &copies, now)
        .await
        .unwrap();
    assert_eq!(held(ctx.db(), held_by("m9")).await.unwrap(), copies);
    ctx.commit().await.unwrap();
    assert_eq!(world.bucket.keys().len(), 2);

    world.server.advance(DAY - HOUR);
    world.sweep().await;
    assert_eq!(world.count("SELECT count(*) FROM attachments").await, 4);
    world.server.advance(HOUR);
    world.sweep().await;
    let left: Vec<String> = sqlx::query_scalar("SELECT id FROM attachments ORDER BY id")
        .fetch_all(world.server.state.pool())
        .await
        .unwrap();
    assert_eq!(left.len(), 2);
    assert!(!left.contains(&unused.to_string()) && !left.contains(&abandoned.id.to_string()));
    assert_eq!(world.bucket.keys().len(), 2, "a backup may still name it");
    world.server.advance(7 * DAY);
    // Not while a backup runs, either.
    let mut backup = world.server.state.pool().acquire().await.unwrap();
    sqlx::query("SELECT pg_advisory_lock(hashtextextended('aulora.backup', 0))")
        .execute(&mut *backup)
        .await
        .unwrap();
    world.sweep().await;
    assert_eq!(world.bucket.keys().len(), 2);
    sqlx::query("SELECT pg_advisory_unlock(hashtextextended('aulora.backup', 0))")
        .execute(&mut *backup)
        .await
        .unwrap();
    // The end of the test waits for every connection.
    drop(backup);
    // The store refuses once. The next sweep does it.
    world.bucket.fault("DELETE", Fault::Refused);
    world
        .sql("UPDATE jobs SET run_at = 0 WHERE kind = 'attachments.sweep'")
        .await;
    assert!(run_next(&world.server.state).await.unwrap());
    assert_eq!(world.bucket.keys().len(), 2);
    world.sql("UPDATE jobs SET error = NULL").await;
    world.sweep().await;
    assert_eq!(world.bucket.keys().len(), 1);

    // The message goes. The copy still has the bytes.
    world.release("m1").await;
    world.server.advance(DAY);
    world.sweep().await;
    world.server.advance(8 * DAY);
    world.sweep().await;
    let seen = world.see("theo", &copies[0]).await.unwrap();
    assert_eq!(world.get(&seen.url, None).await.body, PNG);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn backups_find_every_object_and_its_digest() {
    use sha2::{Digest, Sha256};
    let Some(world) = world().await else { return };
    let file = world
        .upload("mira", Place::Own, "image/png", &long(PART as usize + 1))
        .await;
    let rows: Vec<(String, Vec<u8>, i64)> =
        sqlx::query_as("SELECT key, sha256, bytes FROM stored_objects_attachments ORDER BY key")
            .fetch_all(world.server.state.pool())
            .await
            .unwrap();
    assert_eq!(rows.len(), 2);
    for (key, sha256, bytes) in rows {
        let object = world.bucket.object(&key).unwrap();
        assert_eq!(sha256, Sha256::digest(&object).to_vec());
        assert_eq!(bytes, object.len() as i64);
    }
    world.run("mira", Discard { id: file }).await.unwrap();
    assert_eq!(
        world
            .count("SELECT count(*) FROM stored_objects_attachments")
            .await,
        0
    );
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_commands_for_one_file_keep_one_answer() {
    let Some(world) = world().await else { return };
    let file = world.upload("mira", Place::Own, "image/png", PNG).await;
    let ids = std::slice::from_ref(&file);
    // Into two channels at once: one wins, and the other says so.
    let (a, b) = tokio::join!(
        world.attach("mira", "m1", channel("open"), ids),
        world.attach("mira", "m2", channel("secret"), ids),
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    assert_eq!(world.count("SELECT count(*) FROM attachment_uses").await, 1);
    let used = world.run("mira", Discard { id: file.clone() }).await;
    assert_eq!(code(used), Code::Conflict);

    // A part that arrives while its session ends isn't kept.
    let upload = world
        .start("mira", Place::Own, "image/png", PNG)
        .await
        .unwrap();
    let (_, token) = world.server.sign_in("mira").await;
    world.sql("UPDATE sessions SET revoked_at = 1").await;
    let path = part(&upload.id, Variant::Original, 0);
    assert_eq!(world.put(&token, &path, PNG).await, 401);
    assert_eq!(
        world.count("SELECT count(*) FROM attachment_parts").await,
        1
    );
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_preview_is_a_small_picture_beside_the_file() {
    let Some(world) = world().await else { return };
    let start = |size| Start {
        place: Place::Own,
        name: "a.mp4".into(),
        mime: "video/mp4".into(),
        size: 12,
        dimensions: None,
        blurhash: Some("LEHV6nWB2yk8".into()),
        thumbnail_size: Some(size),
    };
    let huge = world.run("mira", start(api::MAX_THUMBNAIL + 1)).await;
    assert_eq!(code(huge), Code::Invalid);
    let upload = world.run("mira", start(PNG.len() as u64)).await.unwrap();
    let (_, token) = world.server.sign_in("mira").await;
    let path = part(&upload.id, Variant::Original, 0);
    assert_eq!(world.put(&token, &path, b"\0\0\0\x18ftypisom").await, 204);
    let path = part(&upload.id, Variant::Thumbnail, 0);
    let page = vec![b'<'; PNG.len()];
    assert_eq!(world.put(&token, &path, &page).await, 400);
    let finish = Finish {
        id: upload.id.clone(),
    };
    assert_eq!(
        code(world.run("mira", finish.clone()).await),
        Code::Conflict
    );
    assert_eq!(world.put(&token, &path, PNG).await, 204);
    world.run("mira", finish).await.unwrap();
    let seen = world.see("mira", &upload.id).await.unwrap();
    assert_eq!(seen.blurhash.as_deref(), Some("LEHV6nWB2yk8"));
    let got = world.get(&seen.thumbnail_url.unwrap(), None).await;
    assert_eq!(got.headers["content-type"], "image/png");
    assert_eq!(got.body, PNG);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_logo_is_for_everybody_and_a_profile_picture_for_members() {
    let Some(world) = world().await else { return };
    let path = api::LOGO;
    assert_eq!(world.get(path, None).await.status, 404);
    let denied = world
        .start("mira", Place::Workspace, "image/png", PNG)
        .await;
    assert_eq!(code(denied), Code::Denied);
    let logo = world
        .upload("owner", Place::Workspace, "image/png", PNG)
        .await;
    let set = |file: &Id| SetLogo {
        attachment: Some(file.clone()),
    };
    assert_eq!(code(world.run("mira", set(&logo)).await), Code::Denied);
    let page = world
        .upload("owner", Place::Workspace, "text/html", b"<p>")
        .await;
    assert_eq!(code(world.run("owner", set(&page)).await), Code::Invalid);
    assert_eq!(world.get(path, None).await.status, 404, "nothing half done");
    world.run("owner", set(&logo)).await.unwrap();
    let got = world.get(path, None).await;
    assert_eq!((got.status, got.body), (200, PNG.to_vec()));

    // However many come, it is read from the storage once.
    let read = world.bucket.count("GET");
    let visitors = join_all((0..50).map(|_| world.get(path, Some("bytes=1-4")))).await;
    assert!(
        visitors
            .iter()
            .all(|got| (got.status, &got.body[..]) == (206, &PNG[1..5]))
    );
    assert_eq!(world.bucket.count("GET"), read);
    // Another one takes its place at once, also for those who come together.
    let other = [PNG, b" of another logo"].concat();
    let second = world
        .upload("owner", Place::Workspace, "image/png", &other)
        .await;
    world.run("owner", set(&second)).await.unwrap();
    let visitors = join_all((0..50).map(|_| world.get(path, None))).await;
    assert!(visitors.iter().all(|got| got.body == other));
    assert_eq!(world.bucket.count("GET"), read + 1);
    world
        .run("owner", SetLogo { attachment: None })
        .await
        .unwrap();
    assert_eq!(world.get(path, None).await.status, 404);

    let face = world.upload("mira", Place::Profile, "image/png", PNG).await;
    world
        .attach("mira", "mira", Place::Profile, std::slice::from_ref(&face))
        .await
        .unwrap();
    assert!(world.see("vera", &face).await.is_some());
    let stolen = world
        .attach("vera", "vera", Place::Profile, std::slice::from_ref(&face))
        .await;
    assert_eq!(code(stolen), Code::NotFound);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_row_of_1x_opens_as_it_is() {
    let Some(world) = world().await else { return };
    let state = &world.server.state;
    let context = aulora_crypto::Context::file("kg2upload");
    let sealed = state.keys().seal_bytes(&context, PNG).unwrap();
    let name = store::seal(state, store::NAME, "old.png").unwrap();
    let mime = store::seal(state, store::MIME, "image/png").unwrap();
    let sha256 = {
        use sha2::{Digest, Sha256};
        Sha256::digest(&sealed).to_vec()
    };
    let mut ctx = Ctx::begin(state, None).await.unwrap();
    sqlx::query(
        "INSERT INTO attachments (id, uploader, place, place_id, state, size, name, mime, created_at)
         VALUES ('jd7old', 'mira', 'channel', 'open', 'ready', $1, $2, $3, 5)",
    )
    .bind(PNG.len() as i64)
    .bind(name)
    .bind(mime)
    .execute(ctx.db())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO attachment_objects VALUES ('a/old', 'kg2upload', $1, 'stored', $2, $3, 5)",
    )
    .bind(PNG.len() as i64)
    .bind(sha256)
    .bind(sealed.len() as i64)
    .execute(ctx.db())
    .await
    .unwrap();
    ctx.commit().await.unwrap();
    world
        .sql("INSERT INTO attachment_parts VALUES ('jd7old', 'original', 0, 'a/old')")
        .await;
    world.bucket.change("a/old", sealed);
    let seen = world.see("theo", &id("jd7old")).await.unwrap();
    assert_eq!(
        (seen.name.as_deref(), seen.created_at),
        (Some("old.png"), 5)
    );
    assert_eq!(world.get(&seen.url, None).await.body, PNG);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_storage_an_upload_is_refused_at_once() {
    let Some(server) = server_with(modules(), |_| {}).await else {
        return;
    };
    let (caller, _) = server.sign_in("owner").await;
    sqlx::raw_sql(
        "UPDATE workspace SET id = 'w', claimed_at = 1;
         INSERT INTO members (user_id, owner, joined_at) VALUES ('owner', true, 1)",
    )
    .execute(server.state.pool())
    .await
    .unwrap();
    let start = json!({"place": {"kind": "own"}, "name": "a", "mime": "a/b", "size": 1});
    let start: Start = serde_json::from_value(start).unwrap();
    let refused = execute(&server.state, &caller, &call("op", server.now(), &start)).await;
    assert_eq!(code(refused), Code::Unavailable);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_shown_type_comes_back_as_what_it_was_sent_as() {
    let Some(world) = world().await else { return };
    for (mime, head) in content::tests::HEADS {
        let file = world.upload("mira", Place::Own, mime, head).await;
        let seen = world.see("mira", &file).await.unwrap();
        assert_eq!(seen.mime.as_deref(), Some(*mime));
        let got = world.get(&seen.url, None).await;
        assert_eq!(got.headers["content-type"], *mime);
        let shown = got.headers["content-disposition"].to_str().unwrap();
        assert!(shown.starts_with("inline"), "{mime}: {shown}");
        assert_eq!(got.body, *head);
    }
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_deletes_a_file_that_is_shown_whatever_its_place() {
    let Some(world) = world().await else { return };
    let gone = async |user: &str, file: &Id| world.see(user, file).await.is_none();
    let places = [
        ("mira", Place::Own),
        ("mira", channel("secret")),
        ("mira", Place::Profile),
        ("owner", Place::Workspace),
    ];
    // Held through `attach`, by any feature.
    for (n, (user, place)) in places.iter().enumerate() {
        let file = world.upload(user, place.clone(), "image/png", PNG).await;
        let holder = format!("h{n}");
        let ids = std::slice::from_ref(&file);
        world
            .attach(user, &holder, place.clone(), ids)
            .await
            .unwrap();
        let discard = Discard { id: file.clone() };
        let refused = world.run(user, discard.clone()).await;
        assert_eq!(code(refused), Code::Conflict, "{place:?}");
        assert!(!gone(user, &file).await, "{place:?}");
        world.release(&holder).await;
        world.run(user, discard).await.unwrap();
        assert!(gone(user, &file).await, "{place:?}");
    }

    // Shown by a feature that keeps a list of its own.
    world.sql("CREATE TABLE test_shown (file text)").await;
    for (user, place) in &places {
        let file = world.upload(user, place.clone(), "image/png", PNG).await;
        world
            .sql(&format!("INSERT INTO test_shown VALUES ('{file}')"))
            .await;
        let discard = Discard { id: file.clone() };
        let refused = world.run(user, discard.clone()).await;
        assert_eq!(code(refused), Code::Conflict, "{place:?}");
        world.server.advance(2 * DAY);
        world.sweep().await;
        assert!(!gone(user, &file).await, "{place:?}");
        world.sql("DELETE FROM test_shown").await;
        // The sweep asks again a day later.
        world.server.advance(DAY);
        world.sweep().await;
        assert!(gone(user, &file).await, "{place:?}");
    }
    world.server.close().await;
}

fn with_files(channel: &str, files: &[&Id]) -> SendMessage {
    SendMessage {
        channel: id(channel),
        body: "look".into(),
        thread: None,
        reply_to: None,
        attachments: files.iter().map(|file| (*file).clone()).collect(),
        mentions: Default::default(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_takes_its_files_along_and_lets_go_of_them() {
    let Some(world) = world().await else { return };
    let one = world.upload("mira", Place::Own, "image/png", PNG).await;
    let two = world.upload("mira", Place::Own, "image/png", PNG).await;
    let theirs = world.upload("theo", Place::Own, "image/png", PNG).await;
    let elsewhere = world
        .upload("mira", channel("open"), "image/png", PNG)
        .await;
    let open = world.start("mira", Place::Own, "image/png", PNG).await;
    let open = open.unwrap().id;
    // One that may not be used refuses the message, and the good one beside it stays free.
    for bad in [&theirs, &elsewhere, &open, &id("missing")] {
        let refused = world.run("mira", with_files("secret", &[&one, bad])).await;
        assert_eq!(code(refused), Code::NotFound);
    }
    let messages = "SELECT count(*) FROM messages";
    let uses = "SELECT count(*) FROM attachment_uses";
    assert_eq!(
        (world.count(messages).await, world.count(uses).await),
        (0, 0)
    );

    // Sent twice under one operation, it is one message, with the files in their order.
    let (caller, _) = world.server.sign_in("mira").await;
    let send = with_files("secret", &[&two, &one]);
    let sent = world.run_as(&caller, "send", &send).await.unwrap();
    assert_eq!(world.run_as(&caller, "send", &send).await.unwrap(), sent);
    let mut db = world.server.state.pool().acquire().await.unwrap();
    let kept = held(&mut db, held_by(sent.id.as_str())).await.unwrap();
    assert_eq!(kept, [two.clone(), one.clone()]);
    drop(db);
    assert!(world.see("vera", &one).await.is_none());
    let url = world.see("theo", &one).await.unwrap().url;
    assert_eq!(world.get(&url, None).await.body, PNG);

    // With the message its files are gone for everybody else, at once.
    let delete = Delete {
        message: sent.id.clone(),
    };
    world.run("mira", delete).await.unwrap();
    assert_eq!(world.count(uses).await, 0);
    assert!(world.see("theo", &one).await.is_none());
    assert_eq!(world.get(&url, None).await.status, 404);
    let reused = world.run("theo", with_files("secret", &[&one])).await;
    assert_eq!(code(reused), Code::NotFound);
    world.server.advance(DAY);
    world.sweep().await;
    assert!(world.see("mira", &one).await.is_none());
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_sends_files_with_the_rights_of_the_author() {
    let Some(world) = world().await else { return };
    let send = async |author: &str, file: &Id| -> Result<Id> {
        let mut ctx = Ctx::begin(&world.server.state, None).await?;
        let message = with_files("open", &[file]);
        let sent = chat::send(&mut ctx, &id(author), message).await?;
        ctx.commit().await?;
        Ok(sent.id)
    };
    let file = world.upload("mira", Place::Own, "image/png", PNG).await;
    assert_eq!(code(send("theo", &file).await), Code::NotFound);
    send("mira", &file).await.unwrap();
    assert!(world.see("vera", &file).await.is_some());
    // The right to attach may have gone since the upload.
    let late = world.upload("mira", Place::Own, "image/png", PNG).await;
    let without = access::Permissions::of(&[
        access::Permission::ViewChannel,
        access::Permission::SendMessages,
    ]);
    world
        .sql(&format!(
            "UPDATE roles SET permissions = {}",
            without.bits()
        ))
        .await;
    assert_eq!(code(send("mira", &late).await), Code::Denied);

    // A channel that is deleted lets go of everything in it.
    let mut ctx = Ctx::begin(&world.server.state, None).await.unwrap();
    chat::channel_deleted(&mut ctx, &id("open")).await.unwrap();
    ctx.commit().await.unwrap();
    world
        .sql("DELETE FROM jobs WHERE kind <> 'chat.purge'")
        .await;
    assert!(run_next(&world.server.state).await.unwrap());
    let uses = "SELECT count(*) FROM attachment_uses";
    assert_eq!(world.count(uses).await, 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picture_stays_while_somebody_or_the_workspace_shows_it() {
    let Some(world) = world().await else { return };
    let face = async |user: &str| world.upload(user, Place::Profile, "image/png", PNG).await;
    let set = |file: &Id| SetAvatar {
        attachment: file.clone(),
    };
    let shown = async || -> Option<Id> {
        let (caller, _) = world.server.sign_in("vera").await;
        let ask = GetProfile { user: id("mira") };
        world.ask(&caller, ask).await.unwrap().person.avatar
    };
    let (first, second) = (face("mira").await, face("mira").await);
    world.run("mira", set(&first)).await.unwrap();
    assert_eq!(shown().await, Some(first.clone()));
    let logo = Place::Workspace;
    let logo = world.upload("owner", logo, "image/png", PNG).await;
    let take = SetLogo {
        attachment: Some(logo.clone()),
    };
    world.run("owner", take).await.unwrap();

    // Not somebody else's, not one for another place, not a page, and not an open upload.
    let page = b"<script>";
    let page = world
        .upload("mira", Place::Profile, "image/png", page)
        .await;
    let own = world.upload("mira", Place::Own, "image/png", PNG).await;
    let open = world.start("mira", Place::Profile, "image/png", PNG).await;
    for (file, expected) in [
        (&face("theo").await, Code::NotFound),
        (&own, Code::NotFound),
        (&open.unwrap().id, Code::NotFound),
        (&id("missing"), Code::NotFound),
        (&page, Code::Invalid),
    ] {
        assert_eq!(code(world.run("mira", set(file)).await), expected);
        assert_eq!(shown().await, Some(first.clone()), "nothing half done");
    }
    let discard = Discard { id: first.clone() };
    assert_eq!(code(world.run("mira", discard).await), Code::Conflict);

    // However often the sweep comes, what is shown stays.
    for _ in 0..3 {
        world.server.advance(10 * DAY);
        world.sweep().await;
        assert!(world.see("vera", &first).await.is_some());
        assert_eq!(world.get(api::LOGO, None).await.body, PNG);
        assert!(world.see("mira", &second).await.is_none(), "never shown");
    }
    assert_eq!(shown().await, Some(first.clone()));

    // A replaced picture goes at the next sweep, and a removed one within a day.
    let next = face("mira").await;
    world.run("mira", set(&next)).await.unwrap();
    world.sweep().await;
    assert!(world.see("mira", &first).await.is_none());
    assert!(world.see("vera", &next).await.is_some());
    world.run("mira", set(&next)).await.unwrap();
    world.sweep().await;
    assert!(world.see("vera", &next).await.is_some(), "set twice");
    world.run("mira", RemoveAvatar {}).await.unwrap();
    assert_eq!(shown().await, None);
    world.server.advance(DAY);
    world.sweep().await;
    assert!(world.see("mira", &next).await.is_none());
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn uploads_stop_at_the_quota_also_two_at_once() {
    let Some(world) = world().await else { return };
    let used = async || {
        let mut db = world.server.state.pool().acquire().await.unwrap();
        room::stored(&mut db).await.unwrap().used
    };
    let limit = async |quota: i64| {
        world
            .sql(&format!(
                "UPDATE storage_limits SET quota_bytes = {quota}, max_upload_bytes = 1024"
            ))
            .await;
    };
    let start = |size: u64, preview: Option<u64>| Start {
        place: Place::Own,
        name: "a.png".into(),
        mime: "image/png".into(),
        size,
        dimensions: None,
        blurhash: None,
        thumbnail_size: preview,
    };
    limit(2048).await;
    // The whole size counts before the first byte is there, and so does the preview.
    let open = world.run("mira", start(1000, Some(100))).await.unwrap();
    assert_eq!(used().await, 1100);
    let refused = world.run("theo", start(949, None)).await.unwrap_err();
    assert_eq!(refused.code(), Code::Conflict);
    assert_eq!(refused.into_failure().message, room::FULL);
    let refused = world.run("theo", start(900, Some(49))).await;
    assert_eq!(code(refused), Code::Conflict);
    // Either of the two fits, and both don't.
    for _ in 0..5 {
        let (one, two) = tokio::join!(
            world.run("mira", start(600, None)),
            world.run("theo", start(600, None))
        );
        assert_ne!(one.is_ok(), two.is_ok());
        assert_eq!(used().await, 1700);
        let (user, made) = match one {
            Ok(made) => ("mira", made),
            Err(_) => ("theo", two.unwrap()),
        };
        world.run(user, Discard { id: made.id }).await.unwrap();
    }
    world.run("mira", Discard { id: open.id }).await.unwrap();
    assert_eq!(used().await, 0);

    // What is complete counts once, a copy shares its bytes, and a part that came
    // twice isn't counted twice.
    let bytes = [PNG, &[0; 500]].concat();
    let size = bytes.len() as i64;
    let open = world.start("mira", Place::Own, "image/png", &bytes).await;
    let id = open.unwrap().id;
    let (caller, token) = world.server.sign_in("mira").await;
    for _ in 0..2 {
        let path = part(&id, Variant::Original, 0);
        assert_eq!(world.put(&token, &path, &bytes).await, 204);
        assert_eq!(used().await, size);
    }
    let id = world.run("mira", Finish { id }).await.unwrap();
    assert_eq!(used().await, size);
    let mut ctx = Ctx::begin(&world.server.state, Some(caller)).await.unwrap();
    copy(&mut ctx, std::slice::from_ref(&id)).await.unwrap();
    ctx.commit().await.unwrap();
    assert_eq!(used().await, size);
    // Without a quota nobody counts.
    limit(0).await;
    world.run("theo", start(1024, None)).await.unwrap();
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn uploading_and_deleting_again_and_again_ends_too() {
    let Some(world) = world().await else { return };
    world
        .sql("UPDATE storage_limits SET quota_bytes = 2048, max_upload_bytes = 1024")
        .await;
    let stored = async || {
        let mut db = world.server.state.pool().acquire().await.unwrap();
        let stored = room::stored(&mut db).await.unwrap();
        (stored.used, stored.deleted)
    };
    let bytes = [PNG, &[0; 600]].concat();
    let size = bytes.len() as i64;
    let mut deleted = 0;
    while deleted <= 2048 {
        let id = world.upload("mira", Place::Own, "image/png", &bytes).await;
        assert_eq!(stored().await, (size, deleted));
        world.run("mira", Discard { id }).await.unwrap();
        deleted += size;
        // It made room at once.
        assert_eq!(stored().await, (0, deleted));
    }
    // Nothing is in use, and still nobody gets in, also not two at once.
    let (one, two) = tokio::join!(
        world.start("mira", Place::Own, "image/png", &bytes),
        world.start("theo", Place::Own, "image/png", PNG)
    );
    for refused in [one, two] {
        let refused = refused.unwrap_err();
        assert_eq!(refused.code(), Code::Conflict);
        let why = refused.into_failure().message;
        assert!(why.contains("becomes free in about 7 days"), "{why}");
    }
    // Once the bytes are gone from the bucket there is room again.
    world.server.advance(7 * DAY + HOUR);
    world.sweep().await;
    assert_eq!(stored().await, (0, 0));
    assert!(world.bucket.keys().is_empty());
    let start = world.start("mira", Place::Own, "image/png", &bytes).await;
    start.unwrap();
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn somebody_can_begin_many_uploads_at_once_and_some_each_second() {
    let begun = async |world: &World| {
        let mut begun = 0;
        loop {
            match world.start("mira", Place::Own, "image/png", PNG).await {
                Ok(_) => begun += 1,
                Err(refused) => {
                    assert_eq!(refused.code(), Code::RateLimited);
                    return begun;
                }
            }
        }
    };
    // The clock stands still, so none come back meanwhile.
    let Some(world) = world().await else { return };
    assert_eq!(begun(&world).await, 300);
    // It is only about her, and ten come back each second.
    let other = world.start("theo", Place::Own, "image/png", PNG).await;
    other.unwrap();
    world.server.advance(1_000);
    assert_eq!(begun(&world).await, 10);
    world.server.close().await;
    // What an owner has set stays.
    let own = [("UPLOAD_RATE_LIMIT", "5")];
    let Some(world) = world_with(&own).await else {
        return;
    };
    assert_eq!(begun(&world).await, 5);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sending_a_part_again_and_again_ends_too() {
    let Some(world) = world().await else { return };
    let quota = 2048;
    world
        .sql(&format!(
            "UPDATE storage_limits SET quota_bytes = {quota}, max_upload_bytes = 1024"
        ))
        .await;
    let deleted = async || {
        let mut db = world.server.state.pool().acquire().await.unwrap();
        room::stored(&mut db).await.unwrap().deleted
    };
    let bytes = [PNG, &[0; 600]].concat();
    let size = bytes.len() as i64;
    let open = world.start("mira", Place::Own, "image/png", &bytes).await;
    let id = open.unwrap().id;
    let (_, token) = world.server.sign_in("mira").await;
    let path = part(&id, Variant::Original, 0);
    assert_eq!(world.put(&token, &path, &bytes).await, 204);
    while deleted().await <= quota {
        assert_eq!(world.put(&token, &path, &bytes).await, 204);
    }
    // Everything that was replaced is still in the bucket, and no more gets there.
    let objects = world.bucket.keys().len();
    assert_eq!(world.put(&token, &path, &bytes).await, 409);
    assert_eq!(world.bucket.keys().len(), objects);
    assert!(deleted().await <= quota + size);
    // What arrived before is as good as ever.
    world.run("mira", Finish { id }).await.unwrap();

    // Of several that come together only one is the first, although none has arrived yet.
    world
        .sql("DELETE FROM attachment_objects WHERE state = 'doomed'")
        .await;
    let open = world.start("mira", Place::Own, "image/png", PNG).await;
    let path = part(&open.unwrap().id, Variant::Original, 0);
    world
        .sql(
            "INSERT INTO attachment_objects (key, record, size, state, changed_at)
             VALUES ('a/old', '', 4096, 'doomed', 1)",
        )
        .await;
    let put = || world.put(&token, &path, PNG);
    let mut answers = <[u16; 4]>::from(tokio::join!(put(), put(), put(), put()));
    answers.sort_unstable();
    assert_eq!(answers, [204, 409, 409, 409]);

    // Without a limit of the storage it is one of time, for each person.
    world
        .sql("UPDATE storage_limits SET quota_bytes = 0; DELETE FROM rate_limits")
        .await;
    for (user, tries) in [("mira", 31), ("theo", 2)] {
        let open = world.start(user, Place::Own, "image/png", &bytes).await;
        let path = part(&open.unwrap().id, Variant::Original, 0);
        let (_, token) = world.server.sign_in(user).await;
        for _ in 0..tries {
            assert_eq!(world.put(&token, &path, &bytes).await, 204);
        }
        let last = world.put(&token, &path, &bytes).await;
        assert_eq!(last, if user == "mira" { 429 } else { 204 });
    }
    world.server.close().await;
}

/// The board keeps its own list of what its cards show, and answers for it.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_of_a_board_lives_as_long_as_a_card_shows_it() {
    use aulora_api::board::{AttachFile, CreateBoard, CreateCard, DetachFile, GetCard, ShareBoard};
    let Some(world) = world().await else {
        return;
    };
    let rights: i64 = (1 << 30) | (1 << 31);
    world
        .sql(&format!(
            "UPDATE roles SET permissions = permissions | {rights};
             UPDATE workspace SET settings = '{{\"addons\":[\"kanban\"]}}'"
        ))
        .await;
    let new = CreateBoard {
        name: "Launch".into(),
        private: true,
        members: vec![id("mira"), id("vera")],
    };
    let board = world.run("owner", new).await.unwrap();
    let new = CreateCard {
        board: board.clone(),
        column: "todo".into(),
        title: "Plan".into(),
        github_link: None,
    };
    let card = world.run("mira", new).await.unwrap();
    let place = || Place::Board(board.clone());
    let refused = world.start("theo", place(), "image/png", PNG).await;
    assert_eq!(code(refused), Code::NotFound);
    let file = world.upload("mira", place(), "image/png", PNG).await;
    let spare = world.upload("mira", place(), "image/png", PNG).await;
    let attach = AttachFile {
        card: card.clone(),
        file: file.clone(),
    };
    world.run("mira", attach).await.unwrap();
    let (caller, _) = world.server.sign_in("vera").await;
    let shown = world.ask(&caller, GetCard { card: card.clone() }).await;
    assert_eq!(shown.unwrap().files, std::slice::from_ref(&file));
    assert!(world.see("vera", &file).await.is_some());
    assert!(world.see("theo", &file).await.is_none());

    // Nobody can take it from the card behind the board's back.
    let discard = |id: &Id| Discard { id: id.clone() };
    let refused = world.run("mira", discard(&file)).await;
    assert_eq!(code(refused), Code::Conflict);
    // After a day only what a card shows is left.
    for _ in 0..2 {
        world.server.advance(DAY + HOUR);
        world.sweep().await;
        assert!(world.see("mira", &file).await.is_some());
        assert!(world.see("mira", &spare).await.is_none());
    }
    assert_eq!(world.count("SELECT count(*) FROM board_files").await, 1);

    // Whoever leaves the board loses its files too.
    let share = ShareBoard {
        board: board.clone(),
        revision: 0,
        private: true,
        members: vec![id("mira")],
    };
    world.run("owner", share).await.unwrap();
    assert!(world.see("vera", &file).await.is_none());

    // Taken off the card, it goes with the next sweep and without another day.
    let detach = DetachFile {
        card,
        file: file.clone(),
    };
    world.run("mira", detach).await.unwrap();
    world.server.advance(HOUR);
    world.sweep().await;
    assert!(world.see("mira", &file).await.is_none());
    let left = "SELECT (SELECT count(*) FROM board_files)
        + (SELECT count(*) FROM board_files_released)";
    assert_eq!(world.count(left).await, 0);
    // An upload that is given up is forgotten by the board as well.
    let file = world.upload("mira", place(), "image/png", PNG).await;
    world.run("mira", discard(&file)).await.unwrap();
    assert_eq!(world.count(left).await, 0);
    world.server.close().await;
}

/// Whoever may not read a file learns nothing about it, not even that it exists.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_someone_may_not_read_is_like_one_that_is_not_there() {
    use aulora_api::board::CreateBoard;
    let Some(world) = world().await else { return };
    let addons = |on: &str| format!("UPDATE workspace SET settings = '{{\"addons\":[{on}]}}'");
    world.sql(&addons("\"kanban\"")).await;
    let new = CreateBoard {
        name: "Launch".into(),
        private: true,
        members: Vec::new(),
    };
    let board = world.run("owner", new).await.unwrap();
    // Asks for its pages, which says why not. No picture has any, but only whoever may read it
    // hears that.
    let ask = async |user: &str, file: &Id| {
        let (caller, _) = world.server.sign_in(user).await;
        let (state, session) = (&world.server.state, &caller.session);
        let answer = pdf::check(state, &caller.user, session, file, u64::MAX).await;
        answer.unwrap_err().into_failure()
    };
    let hidden = async |user: &str, file: &Id, what: &str| {
        let unknown = ask(user, &id("nowhere")).await;
        assert_eq!(unknown.code, Code::NotFound);
        assert_eq!(ask(user, file).await, unknown, "{user}: {what}");
    };
    let mut files = Vec::new();
    // Where it is, who uploads it, who else may read it, and who may not. Nobody but the owner
    // may see boards.
    let cases: [(&str, Place, &str, &str, &[&str]); 6] = [
        ("own", Place::Own, "mira", "mira", &["theo", "owner"]),
        (
            "secret",
            channel("secret"),
            "mira",
            "theo",
            &["vera", "owner"],
        ),
        ("open", channel("open"), "mira", "vera", &[]),
        (
            "board",
            Place::Board(board),
            "owner",
            "owner",
            &["mira", "vera"],
        ),
        ("profile", Place::Profile, "mira", "vera", &[]),
        ("logo", Place::Workspace, "owner", "vera", &[]),
    ];
    for (what, place, uploader, reader, others) in cases {
        let file = if matches!(place, Place::Channel(_)) {
            let file = world.upload(uploader, Place::Own, "image/png", PNG).await;
            let sent = std::slice::from_ref(&file);
            world.attach(uploader, what, place, sent).await.unwrap();
            file
        } else {
            world.upload(uploader, place, "image/png", PNG).await
        };
        assert_eq!(ask(reader, &file).await.code, Code::Invalid, "{what}");
        for user in others.iter().copied().chain(["stranger"]) {
            hidden(user, &file, what).await;
        }
        files.push(file);
    }
    let [_, secret, open, card, profile, _] = &files[..] else {
        unreachable!("six places");
    };
    // Theo stays in the private channel, but none of its files is for him any more.
    world.sql("UPDATE roles SET permissions = 0").await;
    hidden("theo", secret, "without a right in a channel").await;
    hidden("vera", open, "without any right").await;
    assert_eq!(ask("vera", profile).await.code, Code::Invalid);
    world.sql(&addons("")).await;
    hidden("owner", card, "while boards are off").await;
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_object_that_stays_doesnt_keep_the_others() {
    let Some(world) = world().await else {
        return;
    };
    for _ in 0..3 {
        world.upload("mira", Place::Own, "image/png", PNG).await;
    }
    world.server.advance(DAY);
    world.sweep().await;
    world.server.advance(8 * DAY);
    world.bucket.fault("DELETE", Fault::Refused);
    world.sweep().await;
    assert_eq!(world.bucket.keys().len(), 1);
    world.sweep().await;
    assert!(world.bucket.keys().is_empty());
    world.server.close().await;
}
