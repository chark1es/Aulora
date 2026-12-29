//! One history with two or three workers at once on two links of one log.

mod scheduler;
mod seen;

use crate::{
    common::*,
    history::{self, faults, pick, text},
};
use aulora_drive_sync::{LinkState, Planted};
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use scheduler::{Order, Park, Slot, quiesce};
use seen::Seen;
use std::sync::{Arc, Mutex, atomic::Ordering::SeqCst};

const WORKERS: [&str; 3] = ["worker-a", "worker-b", "worker-c"];

/// Where a worker stands when it found nothing to run.
const IDLE: &str = "idle";

/// Where a worker is worth keeping waiting: between a read and what it writes
/// down, and between a write and its commit.
const DELAYS: [&str; 6] = [
    "answer head",
    "recorded the pre-check",
    "record a payload send",
    "commit a changes page",
    "record observations",
    "stored a traversal",
];

/// A database of its own for one history, so that a seed goes the same way
/// whatever ran before it. A pool for each worker, and one for whatever the
/// world does while they run.
struct Rig {
    base: Base,
    workers: [Base; 3],
    env: Base,
}

impl Rig {
    async fn new() -> Self {
        let base = Base::new().await;
        let workers = [
            base.named(WORKERS[0]).await,
            base.named(WORKERS[1]).await,
            base.named(WORKERS[2]).await,
        ];
        let env = base.named("env").await;
        Self { base, workers, env }
    }

    async fn discard(self) {
        for base in self.workers.iter().chain([&self.env]) {
            base.pool.close().await;
        }
        self.base.discard().await;
    }
}

/// How far a push is, told from the points its worker has passed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    #[default]
    None,
    /// It has a session.
    Uploading,
    /// Its baseline is being listed.
    Listed,
    /// Its pre-check is under way: the next head read is the one that counts.
    Checking,
}

/// The decisions of a burst in which something may happen beside the workers. While somebody keeps
/// writing to a file with a long history, listed page by page, the work never ends. Once it is
/// quiet it has to, within as many again. Seeds 1285 and 1565 had 39 such writes in one burst on 29
/// December 2026, and looked like a loop.
const BUSY: u32 = 6_000;

struct Run {
    rig: Rig,
    worlds: [World; 2],
    /// Links that stopped or blocked and were replaced. Still judged.
    retired: Vec<World>,
    rng: ChaCha8Rng,
    bug: Option<Planted>,
    /// Which worker went on from which point, in order.
    trace: Vec<(usize, &'static str)>,
    errors: Arc<Mutex<Vec<String>>>,
    /// For how many more decisions each worker is kept where it stands.
    delayed: [u32; 3],
    /// Whether anything has happened since each worker last found nothing to do.
    news: [bool; 3],
    /// How far each worker's push is.
    push: [Stage; 3],
    seen: Seen,
}

impl Run {
    /// An engine that runs jobs until none is due, stopping at every point.
    async fn worker(&self, nth: usize) -> Slot {
        let park = Arc::new(Park::default());
        let world = &self.worlds[0];
        let mut base = self.rig.workers[nth].clone();
        base.files = base.files.clone().with_probe(park.probe());
        let start = world.starts.fetch_add(1, SeqCst);
        let shape = Shape {
            bug: self.bug,
            ..world.shape
        };
        let engine = base
            .engine_at(&world.fake, &world.clock, shape, start)
            .await;
        let engine = engine.with_probe(park.probe());
        let (errors, probe) = (self.errors.clone(), park.probe());
        let work = Box::pin(async move {
            let mut next = "ready";
            for _ in 0..200 {
                probe(next).await;
                let ran = match engine.schedule().await {
                    Ok(()) => engine.run_next(WORKERS[nth]).await,
                    Err(error) => Err(error),
                };
                runner::tell(|| format!("  {} job {ran:?}", WORKERS[nth]));
                next = match ran {
                    Ok(Some(_)) => "ready",
                    // Stays about: another may queue a job at any moment.
                    Ok(None) => IDLE,
                    Err(error) => {
                        errors.lock().unwrap().push(format!("{error:?}"));
                        return;
                    }
                };
            }
        });
        Slot::new(WORKERS[nth], park, work)
    }

    /// A save or a poll made while the workers run. It may have to wait for
    /// their locks, so it is scheduled beside them.
    async fn beside(&mut self) -> Slot {
        let saving = self.rng.random_bool(0.3);
        self.beside_with(saving).await
    }

    async fn beside_with(&mut self, saving: bool) -> Slot {
        let which = self.rng.random_range(0..2);
        let world = &self.worlds[which];
        let base = self.rig.env.clone();
        let bytes = pdf(&text(&mut self.rng));
        let (mira, file, shape) = (world.mira.clone(), world.file.clone(), world.shape);
        let start = world.starts.fetch_add(1, SeqCst);
        let engine = base
            .engine_at(&world.fake, &world.clock, shape, start)
            .await;
        let errors = self.errors.clone();
        let work = Box::pin(async move {
            let done = if saving {
                let head = base.files.head(&mira, &file).await;
                let save = head.map(|head| aulora_files::Save {
                    file: file.clone(),
                    save: format!("env-{start}"),
                    epoch: mira.epoch,
                    base: head.id,
                });
                match save {
                    Ok(save) => base.files.save(&mira, save, &bytes).await.map(drop),
                    Err(error) => Err(error),
                }
                // Access may have been taken away meanwhile.
                .or_else(|e| match e {
                    aulora_files::Error::Denied => Ok(()),
                    e => Err(format!("{e:?}")),
                })
            } else {
                engine.poll().await.map_err(|e| format!("{e:?}"))
            };
            if let Err(error) = done {
                errors.lock().unwrap().push(error);
            }
        });
        Slot::new("env", Arc::default(), work)
    }

    /// Another user writes to one of the two files.
    fn edit(&mut self) {
        let world = &self.worlds[self.rng.random_range(0..2)];
        let bytes = pdf(&text(&mut self.rng));
        world.fake.edit(&world.drive_file, &bytes);
    }

    /// Another user writes to the file whose push `next` is about to finish, and
    /// a drain is asked for. `next` mostly has to wait and see what comes of it.
    async fn disturb(&mut self, slots: &mut Vec<Slot>, next: usize, env: bool) {
        let bytes = pdf(&text(&mut self.rng));
        let fake = &self.worlds[0].fake;
        // A copy that is still being made is no file yet that anybody could write to, as seed 1254
        // tried on 29 December 2026.
        let file = {
            let state = fake.state();
            let mut files = state.sessions.values().rev().map(|s| &s.file);
            files.find(|f| state.files.contains_key(*f)).cloned()
        };
        if let Some(file) = file {
            fake.edit(&file, &bytes);
        }
        if !env {
            let beside = self.beside_with(false).await;
            slots.push(beside);
        }
        if self.rng.random_bool(0.7) {
            self.delayed[next] = self.rng.random_range(10..60);
        }
    }

    /// Something happens in the world, mostly while a push is under way.
    /// Says whether anything did.
    async fn happen(&mut self, slots: &mut Vec<Slot>, next: usize, at: &str) -> bool {
        // The window the rules are about: Drive has answered the pre-check, and
        // the chunk has not arrived.
        let near = self.push.get(next) == Some(&Stage::Checking)
            && ["answer head", "recorded the pre-check", "call final chunk"].contains(&at);
        let chance = if near { 0.3 } else { 0.006 };
        if !self.rng.random_bool(chance) {
            return false;
        }
        let env = slots.iter().any(|s| s.app == "env" && s.live());
        if near && self.rng.random_bool(0.8) {
            self.disturb(slots, next, env).await;
            return true;
        }
        match self.rng.random_range(0..40) {
            0..28 => {
                self.edit();
                if !env {
                    let beside = self.beside().await;
                    slots.push(beside);
                }
            }
            28..34 if !env => {
                let beside = self.beside().await;
                slots.push(beside);
            }
            34..36 => faults::arm(&self.worlds[0], &mut self.rng),
            36..38 => {
                let wait = *pick(&mut self.rng, &[2 * MINUTE + 20_000, 11 * MINUTE]);
                self.worlds[0].clock.advance(wait);
            }
            _ => {
                // A worker dies where it stands, and another starts.
                let nth = self.rng.random_range(0..WORKERS.len());
                let app = WORKERS[nth];
                if let Some(at) = slots.iter().position(|s| s.app == app && s.live())
                    && slots[at].park.standing().is_some()
                {
                    slots[at].kill();
                    self.seen.deaths += 1;
                    self.push[nth] = Stage::None;
                    let dead = self.rig.workers[nth].clone();
                    dead.die(&self.rig.base, app).await;
                    self.rig.workers[nth] = self.rig.base.named(app).await;
                    self.worlds[0].forget().await;
                    slots[at] = self.worker(nth).await;
                }
            }
        }
        true
    }

    async fn nothing_due(&self) -> bool {
        let world = &self.worlds[0];
        let next = world.engine.next_due().await.unwrap();
        next.is_none_or(|at| at > world.clock.now())
    }

    /// The standing workers, without those being delayed while others can go.
    fn choices(&mut self, slots: &[Slot], order: &Order) -> Vec<usize> {
        let standing: Vec<usize> = (0..slots.len())
            .filter(|&i| slots[i].park.standing().is_some())
            .filter(|&i| order.holders.is_empty() || order.holders.contains(&slots[i].app))
            .collect();
        for &i in standing.iter().filter(|&&i| i < WORKERS.len()) {
            let at = slots[i].park.standing().unwrap_or_default();
            // A page seen but not committed is the longest worth holding.
            let chance = if at == "commit a changes page" {
                0.5
            } else {
                0.08
            };
            if self.delayed[i] == 0 && DELAYS.contains(&at) && self.rng.random_bool(chance) {
                self.delayed[i] = self.rng.random_range(4..60);
            }
        }
        let looking = self.rng.random_bool(0.04);
        let delayed = |i: usize| i < WORKERS.len() && self.delayed[i] > 0;
        let idle = |i: usize| slots[i].park.standing() == Some(IDLE);
        let bored = |i: usize| idle(i) && !self.news[i];
        let only = |keep: &dyn Fn(usize) -> bool| -> Vec<usize> {
            standing.iter().copied().filter(|&i| keep(i)).collect()
        };
        // Busy workers first; then idle ones, if there is any news to look for;
        // the delayed only when nobody else can go.
        let mut free = only(&|i| !delayed(i) && !bored(i) && (looking || !idle(i)));
        if free.is_empty() {
            free = only(&|i| !delayed(i) && !bored(i));
        }
        if free.is_empty() {
            // Only delayed ones are left: the shortest delay is over first.
            let left = |i: &usize| self.delayed.get(*i).copied().unwrap_or(0);
            let next = only(&|i| !bored(i)).into_iter().min_by_key(left);
            let over = next.as_ref().map_or(0, left);
            for left in &mut self.delayed {
                *left = left.saturating_sub(over);
            }
            free = next.into_iter().collect();
        }
        for left in &mut self.delayed {
            *left = left.saturating_sub(1);
        }
        if free.is_empty() { standing } else { free }
    }

    fn follow(&mut self, worker: usize, at: &str) {
        match self.news.get_mut(worker) {
            Some(news) if at == IDLE => *news = false,
            _ => self.news = [true; 3],
        }
        if let Some(stage) = self.push.get_mut(worker) {
            *stage = match (at, *stage) {
                ("journal the session", _) => Stage::Uploading,
                ("answer list revisions", Stage::Uploading) => Stage::Listed,
                ("answer metadata", Stage::Listed) => Stage::Checking,
                ("call final chunk" | "abandon the push" | "ready" | IDLE, _) => Stage::None,
                (_, stage) => stage,
            };
        }
        self.seen.pass(at);
    }

    /// Let the workers at it until all have run out of work.
    async fn burst(&mut self) {
        let count = self.rng.random_range(2..=WORKERS.len());
        let mut slots = Vec::new();
        for nth in 0..count {
            slots.push(self.worker(nth).await);
        }
        runner::tell(|| format!("a burst of {count} workers"));
        let mut last = 0;
        let mut order = Order::default();
        for decision in 0..2 * BUSY {
            quiesce(&self.rig.base, &mut slots, &mut order).await;
            self.seen
                .note(!order.holders.is_empty(), &slots, &self.push);
            let idle = |s: &Slot| !s.live() || s.park.standing() == Some(IDLE);
            if slots.iter().all(idle) && self.nothing_due().await {
                return;
            }
            let standing = self.choices(&slots, &order);
            if standing.is_empty() {
                continue;
            }
            // Mostly the same worker again: a race wants one to get far ahead.
            let next = if standing.contains(&last) && self.rng.random_bool(0.7) {
                last
            } else {
                *pick(&mut self.rng, &standing)
            };
            let at = slots[next].park.standing().unwrap();
            if decision < BUSY && self.happen(&mut slots, next, at).await {
                // Let it settle on its own, and choose again.
                self.news = [true; 3];
                continue;
            }
            runner::tell(|| format!("{next} goes on from {at}"));
            self.trace.push((next, at));
            self.follow(next, at);
            slots[next].release();
            last = next;
        }
        if std::env::var_os("SIM_SEED").is_some() {
            for slot in &slots {
                eprintln!(
                    "{} lives: {}, at {:?}",
                    slot.app,
                    slot.live(),
                    slot.park.standing()
                );
            }
            for world in &self.worlds {
                check::dump(world).await;
            }
        }
        panic!("a burst never ended");
    }

    /// Converge, replace links that can no longer push, and queue saves, so
    /// that most bursts have pushes to interrupt.
    async fn prelude(&mut self) {
        self.worlds[0].fake.state().faults.clear();
        self.worlds[0].fake.clear_hook();
        self.worlds[0].sync().await;
        for which in 0..2 {
            let status = self.worlds[which].status().await;
            if status.state != LinkState::Active && self.rng.random_bool(0.8) {
                let fresh = self.worlds[which].sibling().await;
                let stopped = std::mem::replace(&mut self.worlds[which], fresh);
                self.retired.push(stopped);
            }
        }
        for world in &self.worlds {
            if self.rng.random_bool(0.85) {
                history::save(world, &mut self.rng).await;
            }
        }
        if self.rng.random_bool(0.3) {
            faults::arm(&self.worlds[0], &mut self.rng);
        }
        match self.rng.random_range(0..10) {
            0 => self.edit(),
            1 => {
                let wait = *pick(&mut self.rng, &[70 * MINUTE, 8 * DAY]);
                self.worlds[0].clock.advance(wait);
            }
            2 => self.worlds[0].engine.poll().await.unwrap(),
            _ => {}
        }
    }

    async fn judge(&self) -> Result<(), String> {
        if let Some(error) = self.errors.lock().unwrap().first() {
            return Err(format!("a worker failed: {error}"));
        }
        for world in self.worlds.iter().chain(&self.retired) {
            check::invariants(world).await?;
        }
        Ok(())
    }

    async fn play(&mut self) -> Result<(), String> {
        for _ in 0..self.rng.random_range(2..5) {
            self.prelude().await;
            self.burst().await;
            // A burst can end with a dead worker's push still leased. Judge
            // once the queue has had its turn.
            self.worlds[0].run().await;
            self.judge().await?;
        }
        for world in &self.worlds {
            history::settled(world).await?;
        }
        // Both links share the clock and the log.
        history::after_the_watches(&self.worlds[0]).await?;
        self.judge().await?;
        check::recovered(&self.worlds[1]).await?;
        check::matched(&self.worlds[1]).await
    }
}

pub use seen::REACHED;

/// Returns the schedule that was followed, and how the history ended.
pub async fn run(
    seed: u64,
    bug: Option<Planted>,
) -> (Vec<(usize, &'static str)>, Result<(), String>) {
    let rig = Rig::new().await;
    let mut rng = ChaCha8Rng::seed_from_u64(seed);
    let shape = Shape {
        shared: rng.random_bool(0.5),
        chunk: if rng.random_bool(0.5) { 16 } else { 4096 },
        seed,
        bug,
    };
    let world = World::shaped(rig.base.clone(), shape).await;
    let twin = world.sibling().await;
    {
        let mut state = world.fake.state();
        state.page_size = rng.random_range(1..4);
        state.order = rng.random_range(0..3);
        state.coalesce = rng.random_bool(0.8);
        state.changes_show_past = rng.random_bool(0.2);
        // Long enough for head reads beside the chunk, which then wait for the
        // ledger like any other writer.
        state.final_latency_ms = *pick(&mut rng, &[0, 0, 2_500]);
        state.reply_latency_ms = *pick(&mut rng, &[0, 0, 2_500]);
        history::lag(&mut state, &mut rng);
        state.one_worker = false;
    }
    let mut run = Run {
        rig,
        worlds: [world, twin],
        retired: Vec::new(),
        rng,
        bug,
        trace: Vec::new(),
        errors: Arc::default(),
        delayed: [0; 3],
        news: [true; 3],
        push: [Stage::None; 3],
        seen: Seen::default(),
    };
    let ended = run.play().await;
    if bug.is_none() {
        run.seen.add();
    }
    let (trace, rig) = (run.trace, run.rig);
    // A history that failed keeps its database.
    if ended.is_ok() {
        rig.discard().await;
    }
    (trace, ended)
}
