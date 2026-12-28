//! Whoever may see the original may see its conflicted copy, for as long and with
//! as much, and nobody else. Looked at before any byte goes to the copy, when
//! either file changes, when a grant ends, and every hour, also once the conflict
//! is over.

use super::{
    Engine,
    access::PICK_AGAIN,
    call::{point, request},
    worker::{Claim, Outcome},
};
use crate::{
    Call, Drive, DriveError, Error, Grant, Permission,
    rules::{
        PUSH_DEADLINE_MS,
        account::rfc3339,
        budget::Phase,
        sharing::{self, Access, Repair},
    },
    store::{self, COPY_ACCESS, JobKind, Link, LinkState, NewJob},
};
use aulora_files::ObjectStore;

/// How long a copy's access goes without a look.
const LOOK_MS: i64 = 60 * 60_000;
/// Rounds of repairs before the difference is a person's to end.
const ROUNDS: usize = 3;

/// Why a copy is not delivered.
struct Withheld {
    why: &'static str,
    /// Access that somebody else gave, which only a person can end.
    foreign: Vec<Access>,
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    pub(crate) async fn schedule_shares(&self) -> Result<(), Error> {
        let now = self.now();
        let mut db = self.pool.acquire().await?;
        let due = store::to_share(&mut db).await?.into_iter();
        for (link, _) in due.filter(|(_, at)| *at <= now) {
            let job = NewJob {
                kind: JobKind::Share,
                link: &link,
                session: None,
                not_before: now,
                deadline: now + PUSH_DEADLINE_MS,
                queued: None,
            };
            store::enqueue(&mut db, job).await?;
        }
        Ok(())
    }

    pub(crate) async fn run_share(&self, claim: &Claim) -> Result<Outcome, Error> {
        // First, so that whatever comes of it the next look is an hour away.
        let (mut db, link) = self.fenced(claim).await?;
        store::put_off_copy(&mut db, &link.id, self.now() + LOOK_MS).await?;
        self.commit(db, "look at the copy's access").await?;
        let mut db = self.pool.acquire().await?;
        // Whether the holder may still edit in Aulora changes nothing about who may
        // see the copy: access that ended has to end there too.
        let away = link.grant_revoked || store::has_halt(&mut db, &link.id, PICK_AGAIN).await?;
        drop(db);
        if link.copy_of.is_none() || away {
            return Ok(Outcome::Done);
        }
        self.settle_access(claim).await?;
        Ok(Outcome::Done)
    }

    /// Bring the copy's access to the original's and say whether they are equal.
    /// While they are not, nothing more goes to the copy, and its holder is told.
    pub(crate) async fn settle_access(&self, claim: &Claim) -> Result<bool, Error> {
        let copy = &claim.link;
        let original = copy.copy_of.as_deref().ok_or(Error::Invalid("no copy"))?;
        let mut db = self.pool.acquire().await?;
        let original = store::load_link(&mut db, original).await?;
        drop(db);
        let now = rfc3339(self.now());
        // What cannot be read cannot be matched: then nobody else sees the copy.
        let seen = self.original_access(claim, &original).await?;
        let wanted = seen
            .as_ref()
            .map(|p| sharing::wanted(p, &copy.address, &now))
            .unwrap_or_default();
        let call = self.copy_context(copy);
        let mut withheld = None;
        for _ in 0..ROUNDS {
            let has = self
                .permissions(claim, &call, &copy.drive_file, false)
                .await?;
            let ours = self.ours(claim, &has).await?;
            let found = sharing::compare(&wanted, &has, &ours, &copy.address, &now);
            withheld = match (&seen, found.equal()) {
                (Some(_), true) => None,
                (None, _) => Some(Withheld {
                    why: "who may see the original cannot be read",
                    foreign: found.foreign,
                }),
                _ => Some(Withheld {
                    why: match found.foreign.is_empty() {
                        true => "Drive did not share the copy as the original is",
                        false => "somebody without access to the original can see the copy",
                    },
                    foreign: found.foreign,
                }),
            };
            if found.repairs.is_empty() || !self.repair(claim, &call, &found.repairs).await? {
                break;
            }
        }
        self.record_access(claim, &original, &wanted, withheld)
            .await
    }

    fn copy_context(&self, copy: &Link) -> Call {
        Call {
            shared_drive: None,
            ..request(copy)
        }
    }

    /// Every permission on the original, or nothing if this grant may not read
    /// them, or the original is gone or in the trash.
    async fn original_access(
        &self,
        claim: &Claim,
        original: &Link,
    ) -> Result<Option<Vec<Permission>>, Error> {
        let call = request(original);
        let (file, shared) = (&original.drive_file, original.shared());
        let budget = claim.budget(Phase::Job);
        let found = self
            .call(budget, point!("metadata"), || {
                self.drive.metadata(&call, file, shared)
            })
            .await;
        let listed = match found {
            Ok(found) if found.trashed || found.drive_id != original.drive_id => return Ok(None),
            Ok(_) => self.permissions(claim, &call, file, shared).await,
            Err(error) => Err(error),
        };
        match listed {
            Ok(permissions) => Ok(Some(permissions)),
            Err(Error::Drive(
                DriveError::NotFound | DriveError::Denied | DriveError::Refused(_),
            )) => Ok(None),
            Err(error) => Err(error),
        }
    }

    async fn permissions(
        &self,
        claim: &Claim,
        call: &Call,
        file: &str,
        all_drives: bool,
    ) -> Result<Vec<Permission>, Error> {
        let mut all = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let found = self
                .call(claim.budget(Phase::Job), point!("list permissions"), || {
                    self.drive
                        .list_permissions(call, file, all_drives, page.as_deref())
                })
                .await?;
            all.extend(found.permissions);
            page = found.next;
            if page.is_none() {
                return Ok(all);
            }
            if self.now() >= claim.job.deadline {
                return Err(DriveError::Timeout.into());
            }
        }
    }

    /// The permissions on the copy that Aulora made. One whose answer was lost is
    /// known by who it is for and what it gives.
    async fn ours(&self, claim: &Claim, has: &[Permission]) -> Result<Vec<String>, Error> {
        let (mut db, link) = self.fenced(claim).await?;
        let grants = store::copy_grants(&mut db, &link.drive_file).await?;
        let mut ours: Vec<String> = grants.iter().filter_map(|g| g.1.clone()).collect();
        for (id, _, access) in grants.iter().filter(|g| g.1.is_none()) {
            let Ok(access) = serde_json::from_str::<Access>(access) else {
                continue;
            };
            let found = has
                .iter()
                .find(|p| !ours.contains(&p.id) && sharing::gives(p, &access));
            if let Some(permission) = found {
                store::name_grant(&mut db, *id, &permission.id).await?;
                ours.push(permission.id.clone());
            }
        }
        self.commit(db, "record the copy's permissions").await?;
        Ok(ours)
    }

    /// Whether every repair was made, or may have been. False once Drive refuses.
    async fn repair(&self, claim: &Claim, call: &Call, repairs: &[Repair]) -> Result<bool, Error> {
        for repair in repairs {
            let done = match repair {
                Repair::Remove(permission) => self.end_access(claim, call, permission).await?,
                Repair::Grant(access) => self.give_access(claim, call, access).await?,
            };
            if !done {
                return Ok(false);
            }
        }
        Ok(true)
    }

    async fn end_access(&self, claim: &Claim, call: &Call, id: &str) -> Result<bool, Error> {
        let file = &claim.link.drive_file;
        let (mut db, link) = self.fenced(claim).await?;
        self.renew(&mut db, &link.id).await?;
        self.commit(db, "go on with the copy's access").await?;
        let ended = self
            .call(claim.budget(Phase::Job), point!("end access"), || {
                self.drive.revoke(call, file, false, id)
            })
            .await;
        match ended {
            Ok(()) | Err(Error::Drive(DriveError::NotFound)) => {}
            Err(Error::Drive(_)) => return Ok(false),
            Err(error) => return Err(error),
        }
        let (mut db, _) = self.fenced(claim).await?;
        store::end_grants(&mut db, file, id, self.now()).await?;
        self.commit(db, "record ended access").await?;
        Ok(true)
    }

    async fn give_access(
        &self,
        claim: &Claim,
        call: &Call,
        access: &Access,
    ) -> Result<bool, Error> {
        let file = &claim.link.drive_file;
        let journal = serde_json::to_string(access).map_err(|_| Error::Invalid("access"))?;
        let (mut db, link) = self.fenced(claim).await?;
        let intent = store::intend_grant(&mut db, file, &journal, self.now()).await?;
        self.renew(&mut db, &link.id).await?;
        self.commit(db, "journal the copy's access").await?;
        let grant = Grant {
            who: &access.who,
            role: access.role,
            expires: access.expires.as_deref(),
            discoverable: access.discoverable,
        };
        let request = self.drive.grant(call, file, false, &grant);
        let reply = self.once(point!("give access"), request).await;
        let (mut db, _) = self.fenced(claim).await?;
        let made = match &reply {
            Ok(permission) => {
                store::name_grant(&mut db, intent, &permission.id).await?;
                true
            }
            // It may have been made: the next listing says.
            Err(error) if error.retryable() => true,
            Err(_) => {
                store::end_grant(&mut db, intent, self.now()).await?;
                false
            }
        };
        self.commit(db, "record given access").await?;
        if reply.is_err() && made {
            return self.back_off(claim.budget(Phase::Job)).await;
        }
        Ok(made)
    }

    async fn record_access(
        &self,
        claim: &Claim,
        original: &Link,
        wanted: &[Access],
        withheld: Option<Withheld>,
    ) -> Result<bool, Error> {
        let now = self.now();
        let next = sharing::next_expiry(wanted).unwrap_or(i64::MAX);
        let next = next.max(now + 1).min(now + LOOK_MS);
        let mut db = self.begin().await?;
        store::lock_links(&mut db, &original.id, Some(&claim.link.id)).await?;
        let copy = store::lock_link(&mut db, &claim.link.id, claim.generation).await?;
        let why = withheld.as_ref().map(|w| w.why);
        store::withhold(&mut db, &original.id, why, next).await?;
        match &withheld {
            None => {
                store::lift(&mut db, &copy.id, COPY_ACCESS, now).await?;
            }
            Some(withheld) => {
                let blocked = LinkState::Blocked;
                store::halt(&mut db, &copy.id, blocked, COPY_ACCESS, now).await?;
                self.tell_of_access(&mut db, &copy, withheld.why, &withheld.foreign)
                    .await?;
            }
        }
        self.commit(db, "record the copy's access").await?;
        Ok(withheld.is_none())
    }
}
