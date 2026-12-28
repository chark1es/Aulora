//! The I/O around the rules. No database lock is held across a provider call.

mod access;
mod beside;
mod call;
mod capture;
mod cleanup;
mod connect;
mod copy;
mod deliver;
mod drain;
mod end;
mod inspect;
mod link;
mod notice;
mod observe;
mod picked;
mod pin;
mod planted;
mod pull;
mod push;
mod review;
mod sharing;
mod status;
mod tagged;
mod watch;
mod worker;

#[cfg(feature = "synthetic")]
pub use cleanup::SyntheticDrive;
pub use connect::{Affected, Repicked, end_grants, grants_stop};
pub use link::Pick;
pub use notice::{Delivery, Inbox, Notice, Unreached};
pub use planted::Planted;
pub use status::{Capture, CopyStatus, GapNote, LinkStatus, Pins, links_of};
pub use worker::Outcome;

use crate::{
    Drive, Error,
    store::{self, Link},
};
use aulora_files::{Clock, Files, KeyProvider, ObjectStore, Probe};
use sqlx::{PgPool, Postgres, Transaction};
use std::{
    pin::Pin,
    sync::{Arc, atomic::AtomicI64},
};

/// The injected clock, which also waits, so that a run can be repeated.
pub trait Time: Clock {
    fn sleep(&self, ms: i64) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
}

/// The injected source of IDs and jitter.
pub trait Ids: Send + Sync + 'static {
    fn next(&self) -> u128;
}

/// What an engine is made of.
pub struct Setup<D, S> {
    pub pool: PgPool,
    pub files: Files<S>,
    pub drive: Arc<D>,
    pub time: Arc<dyn Time>,
    pub ids: Arc<dyn Ids>,
    /// Encrypts session URIs.
    pub keys: Arc<dyn KeyProvider>,
    pub inbox: Arc<dyn Inbox>,
    /// Bytes in each chunk: a multiple of the adapter's `chunk_multiple`, and at
    /// most 64 MiB. Anything else is refused, not adjusted.
    pub chunk: u64,
}

pub struct Engine<D, S> {
    pool: PgPool,
    files: Files<S>,
    drive: tagged::Tagged<D>,
    time: Arc<dyn Time>,
    ids: Arc<dyn Ids>,
    keys: Arc<dyn KeyProvider>,
    inbox: Arc<dyn Inbox>,
    chunk: u64,
    probe: Option<Probe>,
    planted: Option<Planted>,
    /// Until when Drive last asked to slow down. In-window reads are skipped.
    limited_until: AtomicI64,
    turns: worker::Turns,
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// The schema must already be migrated. Fails if the chunk does not suit the
    /// adapter.
    pub fn new(setup: Setup<D, S>) -> Result<Self, Error> {
        let (chunk, multiple) = (setup.chunk, setup.drive.chunk_multiple());
        // An adapter that states no multiple is refused too, not guessed at.
        if multiple == 0 || chunk == 0 || !chunk.is_multiple_of(multiple) {
            return Err(Error::Invalid("the chunk is no multiple of Drive's"));
        }
        if chunk > crate::rules::MAX_CHUNK {
            return Err(Error::Invalid("the chunk is over 64 MiB"));
        }
        Ok(Self {
            pool: setup.pool,
            drive: tagged::Tagged::new(setup.drive, setup.files.digests().clone()),
            files: setup.files,
            time: setup.time,
            ids: setup.ids,
            keys: setup.keys,
            inbox: setup.inbox,
            chunk,
            probe: None,
            planted: None,
            limited_until: AtomicI64::new(0),
            turns: worker::Turns::default(),
        })
    }

    /// Call `probe` before and after every durable step and provider call, so
    /// that tests can stop the process there.
    pub fn with_probe(mut self, probe: Probe) -> Self {
        self.probe = Some(probe);
        self
    }

    #[cfg(feature = "planted")]
    pub fn with_planted(mut self, bug: Planted) -> Self {
        self.planted = Some(bug);
        self
    }

    fn planted(&self, bug: Planted) -> bool {
        self.planted == Some(bug)
    }

    /// False only for the planted bug.
    fn ordered(&self) -> bool {
        !self.planted(Planted::UnorderedLedger)
    }

    /// Two planted bugs take what was recorded first for older.
    fn by_seq(&self) -> bool {
        self.planted(Planted::OlderBySeq) || !self.ordered()
    }

    async fn probe(&self, point: &'static str) {
        if let Some(probe) = &self.probe {
            probe(point).await;
        }
    }

    fn now(&self) -> i64 {
        self.time.now_ms()
    }

    fn id(&self) -> String {
        format!("{:032x}", self.ids.next())
    }

    /// A transaction that shares the gate. Whoever leaves one without an error
    /// rolls it back by hand: dropping it does so only when its connection is
    /// next used, and until then its locks are held.
    async fn begin(&self) -> Result<Transaction<'static, Postgres>, Error> {
        let mut db = aulora_files::tx::read_committed(&self.pool).await?;
        aulora_files::tx::gate(&mut db).await?;
        Ok(db)
    }

    /// The same, holding the claim's link (position 5 of the lock order) as it is
    /// now. `Stale` if another worker has the link.
    async fn fenced(
        &self,
        claim: &worker::Claim,
    ) -> Result<(Transaction<'static, Postgres>, Link), Error> {
        let mut db = self.begin().await?;
        let link = store::lock_link(&mut db, &claim.link.id, claim.generation).await?;
        Ok((db, link))
    }

    async fn commit(
        &self,
        db: Transaction<'static, Postgres>,
        step: &'static str,
    ) -> Result<(), Error> {
        self.probe(step).await;
        db.commit().await?;
        self.probe("committed").await;
        Ok(())
    }
}
