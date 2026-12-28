//! Death before and after every durable step and every provider call, then a
//! restart that must reach the same result: in process at every point, and as
//! real killed processes.

mod common;

use aulora_drive_sync::{Grantee, LinkState, Role};
use aulora_files::Choice;
use common::{services, *};
use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    sync::{Arc, atomic::AtomicU64, atomic::Ordering::SeqCst},
};

const U: &str = "synthetic-U";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scenario {
    Push,
    /// The final reply is lost: a status query settles it.
    LostReply,
    /// Half the final chunk arrives: a resume finishes it.
    Resume,
    Pull,
    /// A competitor lands in the window: paired, and the competitor recovered.
    Race,
    /// Both sides changed: a copy is made and shared.
    Diverged,
    /// A person resolved that, and the resolution goes to Drive.
    Delivered,
    Retire,
}

use Scenario::*;

impl Scenario {
    /// `prepare` from within itself.
    fn prepare_now(self, world: &World) -> std::pin::Pin<Box<dyn Future<Output = ()> + '_>> {
        Box::pin(self.prepare(world))
    }

    /// Everything up to the work that is then interrupted.
    async fn prepare(self, world: &World) {
        match self {
            Push => drop(world.save(&pdf(U)).await),
            LostReply => {
                world
                    .fake
                    .fault(Kind::Final, 0, Effect::Lose(Failure::Transport));
                world.save(&pdf(U)).await;
            }
            Resume => {
                world.fake.fault(Kind::Final, 0, Effect::Accept(8));
                world.save(&pdf(U)).await;
            }
            Pull => {
                world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
                world.engine.poll().await.unwrap();
            }
            Race => {
                let file = world.drive_file.clone();
                world.fake.set_hook(move |fake, kind, side| {
                    let fresh = fake.revisions_of(&file).len() == 1;
                    if (kind, side) == (Kind::Final, Side::Before) && fresh {
                        fake.edit(&file, &pdf("synthetic-B"));
                    }
                });
                world.save(&pdf(U)).await;
            }
            Diverged => {
                let theo = Grantee::User("theo@example.test".into());
                world.fake.allow(&world.drive_file, theo, Role::Reader);
                world.fake.edit(&world.drive_file, &pdf("synthetic-B"));
                world.save(&pdf(U)).await;
                world.engine.poll().await.unwrap();
            }
            Delivered => {
                Diverged.prepare_now(world).await;
                world.sync().await;
                world.resolve(Choice::Head).await;
            }
            Retire => {
                world.push(U).await;
                world.clock.advance(8 * DAY);
                world.engine.poll().await.unwrap();
            }
        }
    }
}

/// What a restart must reach again. Session counts differ, since a push that
/// died before its final chunk begins again.
#[derive(Debug, PartialEq, Eq)]
struct Outcomes {
    state: LinkState,
    reasons: Vec<String>,
    drive: Vec<u8>,
    aulora: Vec<u8>,
    paired: Vec<u8>,
    writes: usize,
    imports: i64,
    /// Whether a conflicted copy was made and delivered.
    copied: Option<bool>,
    /// What was recovered, and how many pins that cost.
    captured: Vec<Vec<u8>>,
    pins: usize,
    owed: Vec<String>,
    gaps: Vec<String>,
    unretired: bool,
}

async fn outcomes(world: &World) -> Outcomes {
    let status = world.status().await;
    let unretired = "SELECT count(*) FROM drive_sessions
                     WHERE link_id=$1 AND state='reconciled' AND NOT retired";
    let imports = "SELECT count(*) FROM drive_imports WHERE link_id=$1";
    let mut captured = Vec::new();
    for capture in &status.captures {
        captured.push(world.bytes(capture.revision).await);
    }
    let pins = world.fake.state().pins_of(&world.drive_file);
    assert_eq!(status.copy.is_some(), world.fake.copy().is_some());
    Outcomes {
        copied: status.copy.as_ref().map(|c| c.delivered),
        captured,
        pins,
        state: status.state,
        reasons: status.reasons,
        drive: world.fake.head_bytes(&world.drive_file),
        aulora: world.head_bytes().await,
        paired: world.bytes(status.revision).await,
        writes: world.fake.aulora_writes(&world.drive_file).len(),
        imports: world.count(imports).await,
        owed: world.owed().await,
        gaps: world.gaps().await,
        unretired: world.count(unretired).await > 0,
    }
}

/// Finish whatever a restart left queued, including rereads of Drive.
async fn finish(world: &World) {
    world.run().await;
    world.sync().await;
}

async fn reference(scenario: Scenario, base: &Base, seed: u64) -> (Outcomes, Vec<&'static str>) {
    let shape = Shape {
        seed,
        chunk: 16,
        shared: seed.is_multiple_of(2),
        bug: None,
    };
    let mut world = World::shaped(base.clone(), shape).await;
    scenario.prepare(&world).await;
    let points = world.points().await;
    finish(&world).await;
    world.check().await;
    let outcomes = outcomes(&world).await;
    base.retire_all().await;
    (outcomes, points)
}

/// Die at every `stride`-th point of the scenario, one world each.
async fn every_point(scenario: Scenario) {
    let base = Base::new().await;
    let (wanted, points) = reference(scenario, &base, 2).await;
    assert!(points.len() > 20, "{points:?}");
    let mut failures = Vec::new();
    let mut died = 0;
    for (index, point) in points.iter().enumerate() {
        let shape = Shape {
            seed: 100 + 2 * index as u64,
            chunk: 16,
            shared: true,
            bug: None,
        };
        let mut world = World::shaped(base.clone(), shape).await;
        scenario.prepare(&world).await;
        let reached = world.die_at_index(index as u64).await;
        died += usize::from(reached);
        finish(&world).await;
        let got = outcomes(&world).await;
        if let Err(broken) = check::invariants(&world).await {
            failures.push(format!("{index} {point}: {broken}"));
        } else if got != wanted {
            failures.push(format!("{index} {point}: {got:?}"));
        }
        base.retire_all().await;
    }
    assert!(
        failures.is_empty(),
        "wanted {wanted:?}\n{}",
        failures.join("\n")
    );
    // A trailing point or two may not recur once the fault is used up.
    assert!(
        died * 10 >= points.len() * 9,
        "{died} of {} points",
        points.len()
    );
    println!("{scenario:?}: {died} deaths at {} points", points.len());
}

#[tokio::test]
async fn death_at_every_point_of_a_push() {
    every_point(Push).await;
}

#[tokio::test]
async fn death_at_every_point_around_a_lost_reply() {
    every_point(LostReply).await;
}

#[tokio::test]
async fn death_at_every_point_of_a_resume() {
    every_point(Resume).await;
}

#[tokio::test]
async fn death_at_every_point_of_a_pull() {
    every_point(Pull).await;
}

#[tokio::test]
async fn death_at_every_point_of_a_raced_push() {
    every_point(Race).await;
}

#[tokio::test]
async fn death_at_every_point_of_a_divergence() {
    every_point(Diverged).await;
}

#[tokio::test]
async fn death_at_every_point_of_a_delivery() {
    every_point(Delivered).await;
}

#[tokio::test]
async fn death_at_every_point_of_a_retirement() {
    every_point(Retire).await;
}

const MARK: &str = "AT-CRASHPOINT";

/// The child. Without its variables it does nothing.
#[tokio::test]
async fn crash_child() {
    let Ok(index) = std::env::var("CRASH_INDEX") else {
        return;
    };
    let index: u64 = index.parse().unwrap();
    let var = services::var;
    let key: Vec<u8> = serde_json::from_str(&var("CRASH_KEY")).unwrap();
    let keys = Arc::new(Keys(key.try_into().unwrap()));
    let base = Base::open(var("CRASH_DATABASE"), var("CRASH_BUCKET"), keys).await;
    let clock = Clock::at(var("CRASH_NOW").parse().unwrap());
    let fake = Arc::new(Fake::load(clock.clone(), var("CRASH_FAKE").into()));
    fake.audit_with(base.pool.clone());
    let shape = Shape::default();
    let engine = base
        .engine_at(&fake, &clock, shape, 1_000_000 + index)
        .await;
    let seen = AtomicU64::new(0);
    let at = clock.clone();
    let probe: aulora_files::Probe = Arc::new(move |_| {
        let stop = seen.fetch_add(1, SeqCst) == index;
        let now = at.now();
        Box::pin(async move {
            if stop {
                println!("\n{MARK} {now}");
                std::future::pending::<()>().await;
            }
        })
    });
    let engine = engine.with_probe(probe);
    for _ in 0..400 {
        engine.schedule().await.unwrap();
        if engine.run_next("worker-a").await.unwrap().is_some() {
            continue;
        }
        match engine.next_due().await.unwrap() {
            Some(due) if due <= clock.now() + 20 * MINUTE => {
                clock.0.fetch_max(due, SeqCst);
            }
            _ => break,
        }
    }
    panic!("the child ran past its crash point");
}

/// Kill a real process at the `index`-th point and return its clock then.
fn kill_at(world: &World, fake: &std::path::Path, index: u64) -> i64 {
    // nosemgrep - the test binary re-runs itself; nothing is decided by it.
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["crash_child", "--exact", "--nocapture", "--test-threads=1"])
        .env("CRASH_INDEX", index.to_string())
        .env("CRASH_DATABASE", &world.base.database)
        .env("CRASH_BUCKET", &world.base.bucket)
        .env(
            "CRASH_KEY",
            serde_json::to_string(&world.base.keys.0).unwrap(),
        )
        .env("CRASH_NOW", world.clock.now().to_string())
        .env("CRASH_FAKE", fake)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let output = BufReader::new(child.stdout.take().unwrap());
    let reached = output
        .lines()
        .find_map(|line| line.unwrap().strip_prefix(MARK).map(str::to_owned));
    child.kill().unwrap();
    child.wait().unwrap();
    reached
        .expect("the crash point was reached")
        .trim()
        .parse()
        .unwrap()
}

/// Kill a process at the first passing of each named point of the scenario.
async fn killed_processes(scenario: Scenario) {
    let base = Base::new().await;
    let (wanted, points) = reference(scenario, &base, 2).await;
    let mut names = std::collections::BTreeSet::new();
    let indexes: Vec<usize> = (0..points.len())
        .filter(|i| names.insert(points[*i]))
        .collect();
    let path = std::env::temp_dir().join(format!("aulora-fake-{}.json", base.database));
    for index in &indexes {
        let shape = Shape {
            seed: 100 + 2 * *index as u64,
            chunk: 16,
            shared: true,
            bug: None,
        };
        let mut world = World::shaped(base.clone(), shape).await;
        scenario.prepare(&world).await;
        world.fake.save_to(&path);
        let now = kill_at(&world, &path, *index as u64);
        world.clock.0.store(now, SeqCst);
        world.reload(&path).await;
        finish(&world).await;
        world.check().await;
        assert_eq!(outcomes(&world).await, wanted, "{}", points[*index]);
        base.retire_all().await;
    }
    std::fs::remove_file(&path).unwrap();
    println!(
        "{scenario:?}: killed a process at {} named points",
        indexes.len()
    );
}

#[tokio::test]
async fn killed_processes_reach_the_same_push() {
    killed_processes(LostReply).await;
}

#[tokio::test]
async fn killed_processes_reach_the_same_pull() {
    killed_processes(Pull).await;
}

/// Two workers on one link: one claims it, the other finds it taken.
#[tokio::test]
async fn two_workers_send_one_push() {
    for seed in 0..8 {
        let shape = Shape {
            seed,
            chunk: 16,
            shared: seed.is_multiple_of(2),
            bug: None,
        };
        let world = World::shaped(Base::new().await, shape).await;
        world.fake.state().reply_latency_ms = 3_000;
        world.save(&pdf(U)).await;
        world.engine.schedule().await.unwrap();
        let second = world.base.engine(&world, shape).await;
        let (a, b) = tokio::join!(
            world.engine.run_next("worker-a"),
            second.run_next("worker-b")
        );
        let ran = [a.unwrap(), b.unwrap()];
        assert_eq!(ran.iter().flatten().count(), 1, "{ran:?}");
        world.run().await;
        assert_eq!(world.fake.calls(Kind::Final), 1);
        world.check().await;
    }
}
