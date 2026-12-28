//! What checkpoint C wants to see with real accounts: ten races on each kind of drive that Aulora
//! has to find by itself, the eight failures, how long an upload stays open, and many linked files.
//! `examples/live.rs` runs it against Google, and `tests/live_run.rs` against the stand-in.
#![allow(dead_code)]

pub mod hands;
pub mod watched;

use crate::common::{Base, pdf};
use aulora_drive_sync::{Engine, JobKind, LinkState, LinkStatus, Pick, Setup, Time};
use aulora_files::{Actor, Member, S3, Save};
use aulora_google_drive::{Endpoint, GoogleDrive, NoTrace, Quota, Tokens};
use hands::{A, Hands};
use std::{
    collections::BTreeMap,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicI64, AtomicU64, Ordering::SeqCst},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use watched::{Fault, Race, Watched};

type Failed = String;

const MINUTE: i64 = 60_000;
/// As the server sends them.
pub const CHUNK: u64 = 8 * 1024 * 1024;
/// What Aulora leaves free for others is above this.
const PINS: usize = 180;
/// The plan's number of refusals over the limit, among many files.
pub const REFUSALS: u32 = 20;

/// The time, without the minutes in which nothing would happen.
pub struct Clock {
    skipped: AtomicI64,
    /// Against a stand-in nobody has to wait for anything.
    fast: bool,
}

impl aulora_files::Clock for Clock {
    fn now_ms(&self) -> i64 {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.map_or(0, |now| now.as_millis());
        i64::try_from(now).unwrap_or(i64::MAX) + self.skipped.load(SeqCst)
    }
}

impl Time for Clock {
    fn sleep(&self, ms: i64) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            if self.fast {
                self.skipped.fetch_add(ms.max(0), SeqCst);
                tokio::task::yield_now().await;
            } else {
                tokio::time::sleep(Duration::from_millis(ms.max(0).unsigned_abs())).await;
            }
        })
    }
}

struct Ids;

impl aulora_drive_sync::Ids for Ids {
    fn next(&self) -> u128 {
        rand::random()
    }
}

/// Where Google is, and who the two people are.
pub struct Place {
    pub origin: String,
    pub tokens: Arc<dyn Tokens>,
    /// B's address.
    pub address: String,
    /// On which kind of drive this runs: on that shared one, or in My Drive.
    pub shared: Option<String>,
    /// Bytes in each part of an upload.
    pub chunk: u64,
    pub fast: bool,
}

/// One line of the report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub what: String,
    pub got: usize,
    pub of: usize,
    /// Numbers that nobody passes or fails, and why something is missing.
    pub notes: Vec<String>,
}

impl Line {
    pub fn is_passed(&self) -> bool {
        self.got == self.of && self.of > 0
    }
}

/// A server of its own, with a new database.
pub struct Run {
    base: Base,
    clock: Arc<Clock>,
    engine: Engine<Watched, S3>,
    pub drive: Arc<Watched>,
    pub hands: Arc<Hands>,
    mira: Actor,
    grant: String,
    shared: Option<String>,
    /// In the name of each file, so that everybody sees where it comes from.
    name: String,
    next: AtomicU64,
}

/// One linked file.
struct Linked {
    drive_file: String,
    file: String,
    link: String,
}

/// Bytes that no other version has.
fn content(text: &str, least: usize) -> Vec<u8> {
    let own = format!("{text} {:032x}", rand::random::<u128>());
    pdf(&format!("{own} {}", "x".repeat(least)))
}

impl Run {
    pub async fn new(place: Place) -> Result<Self, Failed> {
        let clock = Arc::new(Clock {
            skipped: AtomicI64::new(0),
            fast: place.fast,
        });
        let endpoint = Endpoint {
            origin: place.origin.clone(),
        };
        let google = GoogleDrive::new(
            endpoint,
            place.tokens.clone(),
            Quota::default(),
            Arc::new(NoTrace),
        );
        let google = Arc::new(google.map_err(|_| "no client for Google")?);
        let hands = Hands::new(google, place.origin, place.tokens, place.address);
        let hands = Arc::new(hands);
        let drive = Arc::new(Watched::new(hands.clone()));
        let base = Base::new().await;
        let engine = Engine::new(Setup {
            pool: base.pool.clone(),
            files: base.files.clone(),
            drive: drive.clone(),
            time: clock.clone(),
            ids: Arc::new(Ids),
            keys: base.keys.clone(),
            inbox: base.inboxes.clone(),
            chunk: place.chunk,
        });
        let engine = engine.map_err(said)?;
        let mira = base.actor("mira").await;
        let grant = engine.add_grant(&mira, A).await.map_err(said)?;
        Ok(Self {
            base,
            clock,
            engine,
            drive,
            hands,
            mira,
            grant,
            shared: place.shared,
            name: format!("Aulora check {:08x}", rand::random::<u32>()),
            next: AtomicU64::new(1),
        })
    }

    /// A new file in Drive. Every other one is refused, also by [`Watched`].
    async fn make(&self, bytes: &[u8]) -> Result<String, Failed> {
        let name = format!("{} {}.pdf", self.name, self.next.fetch_add(1, SeqCst));
        self.hands
            .create(&name, self.shared.as_deref(), bytes)
            .await
    }

    async fn link(&self, drive_file: String) -> Result<Linked, Failed> {
        let file = format!("{:032x}", rand::random::<u128>());
        let pick = Pick {
            grant: self.grant.clone(),
            drive_file: drive_file.clone(),
            file: file.clone(),
            access: vec![Member {
                member: "mira".into(),
                editor: true,
            }],
        };
        let link = self.engine.pick(&self.mira, pick).await.map_err(said)?;
        Ok(Linked {
            drive_file,
            file,
            link,
        })
    }

    async fn linked(&self, text: &str) -> Result<Linked, Failed> {
        let made = self.make(&content(text, 0)).await?;
        self.link(made).await
    }

    async fn save(&self, linked: &Linked, bytes: &[u8]) -> Result<i64, Failed> {
        let files = &self.base.files;
        let head = files.head(&self.mira, &linked.file).await.map_err(said)?;
        let save = Save {
            file: linked.file.clone(),
            save: format!("s{}", self.next.fetch_add(1, SeqCst)),
            epoch: self.mira.epoch,
            base: head.id,
        };
        let saved = files.save(&self.mira, save, bytes).await;
        Ok(saved.map_err(said)?.revision)
    }

    async fn status(&self, linked: &Linked) -> Result<LinkStatus, Failed> {
        let status = self.engine.status(&self.mira, &linked.link).await;
        status.map_err(said)
    }

    async fn read(&self, linked: &Linked, revision: i64) -> Result<Vec<u8>, Failed> {
        let files = &self.base.files;
        let stream = files.bytes(&self.mira, &linked.file, revision).await;
        let (mut stream, mut bytes) = (stream.map_err(said)?, Vec::new());
        while let Some(part) = stream.next().await.map_err(said)? {
            bytes.extend_from_slice(part);
        }
        Ok(bytes)
    }

    /// Does what is due, and skips waits of up to twenty minutes.
    async fn settle(&self, links: usize) -> Result<(), Failed> {
        for _ in 0..links * 200 {
            if self.step().await?.is_some() {
                continue;
            }
            self.engine.schedule().await.map_err(said)?;
            if self.step().await?.is_some() {
                continue;
            }
            let now = aulora_files::Clock::now_ms(&*self.clock);
            match self.engine.next_due().await.map_err(said)? {
                Some(at) if at <= now + 20 * MINUTE => {
                    self.clock.skipped.fetch_add((at - now).max(1), SeqCst);
                }
                _ => return Ok(()),
            }
        }
        Err("Aulora didn't come to an end".into())
    }

    async fn step(&self) -> Result<Option<JobKind>, Failed> {
        let ran = self.engine.run_next("live").await.map_err(said)?;
        Ok(ran.map(|(kind, _)| kind))
    }

    /// Only the upload. Aulora hasn't looked yet at what it replaced.
    async fn push(&self) -> Result<(), Failed> {
        self.engine.schedule().await.map_err(said)?;
        for _ in 0..20 {
            match self.step().await? {
                Some(JobKind::Push) => return Ok(()),
                Some(_) => {}
                None => break,
            }
        }
        Err("no upload began".into())
    }

    /// B saves `theirs` between the last check and the end of the upload of `ours`.
    fn races(&self, linked: &Linked, theirs: &[u8]) {
        let mut plan = self.drive.plan();
        plan.saved.clear();
        plan.race = Some(Race {
            file: linked.drive_file.clone(),
            bytes: theirs.to_vec(),
        });
    }

    /// B's version of the last race.
    fn raced(&self) -> Result<String, Failed> {
        let mut plan = self.drive.plan();
        plan.race = None;
        let saved = plan.saved.pop();
        saved.unwrap_or_else(|| Err("nobody saved in between".into()))
    }

    /// One race: whether Aulora found and kept B's version by itself, and whether Google has it.
    async fn race(&self, nth: usize) -> (Result<(), Failed>, bool) {
        let theirs = content(&format!("B {nth}"), 0);
        let mut raced = None;
        let found = self.found(nth, &theirs, &mut raced).await;
        let there = match &raced {
            Some((file, revision)) => self.hands.is_in_history(file, revision, &theirs).await,
            None => false,
        };
        (found, there)
    }

    async fn found(
        &self,
        nth: usize,
        theirs: &[u8],
        raced: &mut Option<(String, String)>,
    ) -> Result<(), Failed> {
        let linked = self.linked(&format!("P {nth}")).await?;
        let before = self.status(&linked).await?.revision;
        let ours = content(&format!("U {nth}"), 0);
        self.races(&linked, theirs);
        let saved = self.save(&linked, &ours).await?;
        self.settle(1).await?;
        let revision = self.raced()?;
        *raced = Some((linked.drive_file.clone(), revision.clone()));

        let status = self.status(&linked).await?;
        let mut kept = status.captures.iter();
        let kept = kept.find(|one| one.drive_revision == revision);
        let kept = kept.ok_or_else(|| format!("B's version is missing: {}", told(&status)))?;
        same(
            &self.read(&linked, kept.revision).await?,
            theirs,
            "B's version",
        )?;
        let files = &self.base.files;
        let parents = files
            .revision(&self.mira, &linked.file, kept.revision)
            .await;
        if parents.map_err(said)?.parents != [before] {
            return Err("B's version hangs off another one".into());
        }
        if status.revision != saved {
            return Err(format!(
                "Aulora's version isn't the last: {}",
                told(&status)
            ));
        }
        let drive = self.hands.bytes(&linked.drive_file).await?;
        same(&drive, &ours, "the file in Drive")
    }

    /// `count` races, one after another, each with a file of its own.
    pub async fn ten_races(&self, count: usize) -> Line {
        let (mut got, mut there, mut notes) = (0, 0, Vec::new());
        for nth in 1..=count {
            let (found, kept) = self.race(nth).await;
            there += usize::from(kept);
            match found {
                Ok(()) => got += 1,
                Err(why) => notes.push(format!("race {nth}: {why}")),
            }
        }
        notes.push(format!(
            "Google still has {there} of {count} in its own history. Aulora didn't get that answer"
        ));
        Line {
            what: "Races that Aulora found by itself, byte for byte".into(),
            got,
            of: count,
            notes,
        }
    }

    /// One of the plan's eight failures. Whether Aulora says exactly that, and goes on.
    async fn failure(&self, nth: usize) -> Result<(), Failed> {
        let made = self.make(&content("P", 0)).await?;
        if nth == 5 {
            // Real ones, on a file that is thrown away afterwards.
            for at in 0..PINS {
                let revision = self
                    .hands
                    .write(&made, &content(&at.to_string(), 0))
                    .await?;
                self.hands.pin(&made, &revision).await?;
            }
        }
        let linked = self.link(made).await?;
        let before = self.status(&linked).await?;
        self.drive.set(match nth {
            3 => Some(Fault::NoPin),
            4 => Some(Fault::NoDownload),
            6 => Some(Fault::OtherBytes),
            7 => Some(Fault::NoBoundary(before.drive_revision.clone())),
            8 => Some(Fault::NoAnswer),
            _ => None,
        });
        let theirs = content("B", 0);
        if nth != 8 {
            self.races(&linked, &theirs);
        }
        self.save(&linked, &content("U", 0)).await?;
        if nth <= 2 {
            self.push().await?;
        } else {
            self.settle(1).await?;
        }
        let revision = match nth {
            8 => None,
            _ => Some(self.raced()?),
        };
        if let (1 | 2, Some(id)) = (nth, &revision) {
            let id = id.clone();
            self.drive.set(Some(match nth {
                1 => Fault::Omitted(id),
                _ => Fault::Gone(id),
            }));
            self.settle(1).await?;
        }
        self.drive.set(None);

        let status = self.status(&linked).await?;
        let (reason, detail, about) = FAILURES[nth - 1].1;
        let told_so = status.gaps.iter().any(|gap| {
            gap.reason == reason
                && gap.detail.starts_with(detail)
                && (!about || gap.revision == revision)
        });
        if !told_so {
            return Err(format!("Aulora doesn't say so: {}", told(&status)));
        }
        if nth == 8 {
            // Nothing goes on, and nothing is sent again, before a person has looked.
            let waits = status.state == LinkState::Stopped && status.revision == before.revision;
            return waits.then_some(()).ok_or_else(|| told(&status));
        }
        let next = content("next", 0);
        let saved = self.save(&linked, &next).await?;
        self.settle(1).await?;
        let status = self.status(&linked).await?;
        if status.state == LinkState::Stopped || status.revision != saved {
            return Err(format!("it doesn't go on: {}", told(&status)));
        }
        same(
            &self.hands.bytes(&linked.drive_file).await?,
            &next,
            "the file in Drive",
        )
    }

    pub async fn eight_failures(&self) -> Line {
        let (mut got, mut notes) = (0, Vec::new());
        for (at, (what, _)) in FAILURES.iter().enumerate() {
            let failed = self.failure(at + 1).await;
            self.drive.set(None);
            match failed {
                Ok(()) => got += 1,
                Err(why) => notes.push(format!("{what}: {why}")),
            }
        }
        notes.push(
            "All but F5 are made here: a wrapper changes what Google has answered. F5 is real, \
             with 180 kept versions"
                .into(),
        );
        Line {
            what: "Failures that Aulora names, and goes on".into(),
            got,
            of: FAILURES.len(),
            notes,
        }
    }

    /// Uploads of these sizes, `times` each: how long the last check and the end lie apart, and
    /// whether B sees anything of one before its last part.
    pub async fn windows(&self, sizes: &[usize], times: usize) -> Vec<Line> {
        let (mut got, mut notes) = (0, Vec::new());
        for &size in sizes {
            for _ in 0..times {
                match self.upload(size).await {
                    Ok(()) => got += 1,
                    Err(why) => notes.push(format!("{}: {why}", mib(size))),
                }
            }
        }
        match self.measured().await {
            Ok(measured) => notes.extend(measured),
            Err(why) => notes.push(why),
        }
        let (looks, changed) = self.drive.plan().looks;
        let sent = Line {
            what: "Uploads that arrived".into(),
            got,
            of: sizes.len() * times,
            notes,
        };
        let steady = Line {
            what: "Looks by B before the last part, with the old version still there".into(),
            got: (looks - changed) as usize,
            of: looks as usize,
            notes: Vec::new(),
        };
        vec![sent, steady]
    }

    async fn upload(&self, size: usize) -> Result<(), Failed> {
        let linked = self.linked("P").await?;
        let ours = content("U", size);
        let head = self.hands.head(&linked.drive_file).await?;
        self.drive.plan().steady = Some(head);
        let saved = self.save(&linked, &ours).await?;
        let done = self.settle(1).await;
        self.drive.plan().steady = None;
        done?;
        let status = self.status(&linked).await?;
        if status.revision != saved {
            return Err(told(&status));
        }
        let drive = self.hands.bytes(&linked.drive_file).await?;
        same(&drive, &ours, "the file in Drive")
    }

    /// The server's own report, `upload-windows.sql`.
    async fn measured(&self) -> Result<Vec<String>, Failed> {
        type Row = (String, Option<i32>, i64, i64, Option<i64>, Option<i64>);
        let report = include_str!("../../../upload-windows.sql");
        let sql = format!(
            "SELECT drive, up_to_mib, sent, missing, median, longest FROM ({report}) AS report"
        );
        let rows = sqlx::query_as::<_, Row>(sqlx::AssertSqlSafe(sql));
        let rows = rows.fetch_all(&self.base.pool).await.map_err(said)?;
        let ms = |time: Option<i64>| time.map_or_else(|| "–".into(), |ms| format!("{ms} ms"));
        let line = |(_, up_to, sent, missing, median, longest): Row| {
            let size = match up_to {
                Some(mib) => format!("up to {mib} MiB"),
                None => "larger".into(),
            };
            format!(
                "{size}: {sent} sent, {missing} without an answer. From the last check to the \
                 end: median {}, longest {}",
                ms(median),
                ms(longest)
            )
        };
        Ok(rows.into_iter().map(line).collect())
    }

    /// `count` linked files, changed on both sides while Google refuses 20 requests over its
    /// limit. Each is compared with a list that Aulora has no part in.
    pub async fn many(&self, count: usize, say: &dyn Fn(String)) -> Line {
        let mut notes = Vec::new();
        let got = self.counted(count, say, &mut notes).await;
        Line {
            what: "Linked files that end as a list of our own says".into(),
            got: got.unwrap_or_else(|why| {
                notes.push(why);
                0
            }),
            of: count,
            notes,
        }
    }

    async fn counted(
        &self,
        count: usize,
        say: &dyn Fn(String),
        notes: &mut Vec<String>,
    ) -> Result<usize, Failed> {
        let (mut links, mut list) = (Vec::new(), BTreeMap::new());
        for nth in 1..=count {
            let linked = self.linked(&format!("{nth}")).await?;
            links.push(linked);
            if nth.is_multiple_of(100) {
                say(format!("{nth} files are linked"));
            }
        }
        let refusals = REFUSALS.min(u32::try_from(count).unwrap_or(REFUSALS));
        self.drive.plan().limits = (refusals, 11);
        for round in 0..3 {
            for (nth, linked) in links.iter().enumerate() {
                let new = content(&format!("{round} {nth}"), 0);
                match (nth + round) % 3 {
                    0 => {
                        self.save(linked, &new).await?;
                    }
                    1 => {
                        self.hands.write(&linked.drive_file, &new).await?;
                    }
                    // Google's list of changes can name only the last of them.
                    _ => {
                        let first = content(&format!("{round} {nth} first"), 0);
                        self.hands.write(&linked.drive_file, &first).await?;
                        self.hands.write(&linked.drive_file, &new).await?;
                    }
                }
                list.insert(linked.drive_file.clone(), new);
            }
            self.changes_come(count).await?;
            say(format!("round {} of 3 is over", round + 1));
        }
        let mut same = 0;
        for linked in &links {
            match self.ends_as(linked, &list[&linked.drive_file]).await {
                Ok(()) => same += 1,
                Err(why) => notes.push(format!("{}: {why}", linked.drive_file)),
            }
        }
        let left = self.drive.plan().limits.0;
        let most = "SELECT max(greatest(retries,post_retries,probe_retries)) FROM drive_jobs";
        let most: Option<i32> = sqlx::query_scalar(most)
            .fetch_one(&self.base.pool)
            .await
            .map_err(said)?;
        let most = most.unwrap_or(0);
        notes.push(format!(
            "{} requests were refused over the limit, and no job was tried again more than {most} \
             times (5 are allowed)",
            refusals - left
        ));
        if left > 0 || most > 5 {
            return Err("that isn't what the plan asks for".into());
        }
        Ok(same)
    }

    /// Google's list of changes can lag, so it is asked until nothing new comes.
    async fn changes_come(&self, links: usize) -> Result<(), Failed> {
        for _ in 0..3 {
            self.engine.poll().await.map_err(said)?;
            self.settle(links).await?;
            aulora_drive_sync::Time::sleep(&*self.clock, 10_000).await;
        }
        Ok(())
    }

    async fn ends_as(&self, linked: &Linked, bytes: &[u8]) -> Result<(), Failed> {
        let status = self.status(linked).await?;
        if status.state != LinkState::Active {
            return Err(told(&status));
        }
        let drive = self.hands.bytes(&linked.drive_file).await?;
        same(&drive, bytes, "the file in Drive")?;
        same(
            &self.read(linked, status.revision).await?,
            bytes,
            "Aulora's",
        )
    }
}

/// The plan's names for the eight, and what Aulora has to say: the reason, how its words begin,
/// and whether it names B's version.
type Says = (&'static str, &'static str, bool);
const FAILURES: [(&str, Says); 8] = [
    (
        "F1, Google's list leaves a version out",
        ("G1", "a listing left it out", true),
    ),
    (
        "F2, a version is gone before Aulora has it",
        ("G2", "Drive no longer has it", true),
    ),
    (
        "F3, a version can't be kept for good",
        ("G3", "pin denied or failed", true),
    ),
    (
        "F4, a version can't be downloaded",
        ("G4", "download denied or failed", true),
    ),
    (
        "F5, no place for another version",
        ("G5", "pin-headroom", true),
    ),
    (
        "F6, other bytes than Google had said",
        ("G6", "byte verification failed", true),
    ),
    (
        "F7, the replaced version is missing in the list",
        ("G7", "missing boundary", false),
    ),
    (
        "F8, nobody says whether an upload arrived",
        ("G8", "completion unknown", false),
    ),
];

fn said(error: impl std::fmt::Display) -> Failed {
    error.to_string()
}

/// How a link stands, in one line, without a name or content.
fn told(status: &LinkStatus) -> String {
    let gaps = status.gaps.iter();
    let gaps: Vec<String> = gaps.map(|g| format!("{} {}", g.reason, g.detail)).collect();
    format!(
        "{:?}, reasons {:?}, waits {:?}, gaps {gaps:?}",
        status.state, status.reasons, status.notices
    )
}

fn same(found: &[u8], wanted: &[u8], what: &str) -> Result<(), Failed> {
    match found == wanted {
        true => Ok(()),
        false => Err(format!("{what} has other bytes")),
    }
}

fn mib(size: usize) -> String {
    format!("{} KiB", size / 1024)
}
