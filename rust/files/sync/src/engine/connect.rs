//! Disconnecting a grant, connecting the same account again, and picking its files
//! again; and going on after a file was away. Consent restores no file by itself,
//! and nothing is made again in the place of one that is gone.

use super::{
    Engine,
    access::{DISCONNECTED, GOOGLE_NOW, MOVED, PICK_AGAIN, REFUSED, RESUMABLE},
    call::{Budget, Held, point},
    drain::Log,
};
use crate::{
    Account, Call, Drive, Error, Metadata,
    rules::REQUEST_MS,
    store::{self, Counter, Link, LinkState},
};
use aulora_files::{Actor, ObjectStore};
use sqlx::PgConnection;
use std::collections::BTreeSet;

const HOLDER_FOLLOWS: &str = "the file was moved in Drive, and only the person whose Google account is \
                              used can let the link follow it";

/// What a disconnect does to one link. Shown before it is confirmed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Affected {
    pub link: String,
    pub file: String,
    pub drive_file: String,
    /// Whose grant every push of it uses.
    pub writer: String,
    /// A save that has not reached Drive.
    pub unsent: bool,
    /// An upload that may still complete, or that waits for its review.
    pub uncertain: bool,
    /// The file is a conflicted copy. Whoever it is shared with keeps their access,
    /// and only its holder can end it in Drive.
    pub shared_copy: bool,
}

/// What became of one file that was picked again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Repicked {
    /// Its link goes on, once both sides have been compared.
    Resumed { link: String },
    /// No link of this grant waits for it. It is not taken for another.
    Unexpected,
    /// Drive does not let the grant use it, or it is somewhere else now.
    Refused(String),
}

const AFFECTED: &str = "SELECT l.id, l.file_id, l.drive_file_id, g.member,
      h.revision_id<>l.pair_revision AS unsent,
      EXISTS (SELECT FROM drive_sessions s WHERE s.link_id=l.id
        AND s.state IN ('active','outstanding')) AS uncertain, l.copy_of IS NOT NULL AS copy
    FROM drive_links l JOIN drive_grants g ON g.id=l.grant_id JOIN file_heads h USING (file_id)
    WHERE l.grant_id=$1 AND l.ended_at IS NULL ORDER BY l.id";

type Row = (String, String, String, String, bool, bool, bool);

async fn affected(db: &mut PgConnection, grant: &str) -> Result<Vec<Affected>, Error> {
    let rows = sqlx::query_as::<_, Row>(AFFECTED)
        .bind(grant)
        .fetch_all(db)
        .await?;
    let link = |(link, file, drive_file, writer, unsent, uncertain, shared_copy)| Affected {
        link,
        file,
        drive_file,
        writer,
        unsent,
        uncertain,
        shared_copy,
    };
    Ok(rows.into_iter().map(link).collect())
}

async fn grants_of(db: &mut PgConnection, member: &str) -> Result<Vec<String>, Error> {
    Ok(sqlx::query_scalar(
        "SELECT id FROM drive_grants WHERE member=$1 AND NOT revoked ORDER BY id",
    )
    .bind(member)
    .fetch_all(db)
    .await?)
}

/// Every link that ending all grants of a member stops. The server has checked who
/// asks.
pub async fn grants_stop(db: &mut PgConnection, member: &str) -> Result<Vec<Affected>, Error> {
    let mut links = Vec::new();
    for grant in grants_of(db, member).await? {
        links.extend(affected(db, &grant).await?);
    }
    Ok(links)
}

/// [`Engine::disconnect`] for all grants of a member, in the server's transaction,
/// which has to be at `READ COMMITTED`. Without `reviewed`, as when an account is
/// deleted, it is never refused.
pub async fn end_grants(
    db: &mut PgConnection,
    member: &str,
    reviewed: Option<&[String]>,
    at: i64,
) -> Result<(), Error> {
    let grants = grants_of(db, member).await?;
    end(db, &grants, reviewed, at).await
}

async fn end(
    db: &mut PgConnection,
    grants: &[String],
    reviewed: Option<&[String]>,
    at: i64,
) -> Result<(), Error> {
    // Whoever links a file holds the grant's row, so none can appear now.
    sqlx::query("SELECT 1 FROM drive_grants WHERE id=ANY($1) ORDER BY id FOR UPDATE")
        .bind(grants)
        .execute(&mut *db)
        .await?;
    let mut links = BTreeSet::new();
    for grant in grants {
        links.extend(affected(db, grant).await?.into_iter().map(|l| l.link));
    }
    if reviewed.is_some_and(|reviewed| links != reviewed.iter().cloned().collect()) {
        return Err(Error::Invalid("other files are affected: look again"));
    }
    for link in &links {
        store::lock_ledger(db, link).await?;
    }
    sqlx::query("UPDATE drive_grants SET revoked=true WHERE id=ANY($1)")
        .bind(grants)
        .execute(&mut *db)
        .await?;
    for link in &links {
        for why in [DISCONNECTED, PICK_AGAIN] {
            store::halt(db, link, LinkState::Stopped, why, at).await?;
        }
    }
    // All but the pushes that still have to be judged.
    sqlx::query(
        "UPDATE drive_jobs j SET state='done' WHERE state='queued' AND (grant_id=ANY($1) OR
           (link_id IN (SELECT id FROM drive_links WHERE grant_id=ANY($1)) AND kind<>'notify'
            AND NOT EXISTS (SELECT FROM drive_pushes p WHERE p.operation=j.operation
              AND p.phase IN ('sending','completed'))))",
    )
    .bind(grants)
    .execute(&mut *db)
    .await?;
    sqlx::query("DELETE FROM drive_cursors WHERE grant_id=ANY($1)")
        .bind(grants)
        .execute(db)
        .await?;
    Ok(())
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// Whose a grant is, as Drive says.
    pub(crate) async fn account_of(&self, reference: &str) -> Result<Account, Error> {
        let call = Call {
            grant: reference.to_owned(),
            timeout_ms: REQUEST_MS,
            shared_drive: None,
        };
        Ok(self.once(point!("about"), self.drive.about(&call)).await?)
    }

    async fn own_grant(&self, actor: &Actor, grant: &str) -> Result<(String, bool), Error> {
        self.files.verify(actor).await?;
        sqlx::query_as::<_, (String, bool)>(
            "SELECT account,revoked FROM drive_grants WHERE id=$1 AND member=$2",
        )
        .bind(grant)
        .bind(&actor.member)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(Error::Invalid("unknown grant"))
    }

    /// Every link that a disconnect stops, in the actor's own and in shared
    /// workspaces, with what each still has to do.
    pub async fn disconnect_preview(
        &self,
        actor: &Actor,
        grant: &str,
    ) -> Result<Vec<Affected>, Error> {
        self.own_grant(actor, grant).await?;
        let mut db = self.pool.acquire().await?;
        affected(&mut db, grant).await
    }

    /// Stop using a grant. `reviewed` are the links the person was shown: if there
    /// are others by now, nothing happens and they are to look again.
    ///
    /// The credential is not used from here on, whatever is queued. A push whose
    /// last bytes may have arrived ends in G8. Everything in Aulora stays, and so
    /// does the list of files, for when they are picked again.
    pub async fn disconnect(
        &self,
        actor: &Actor,
        grant: &str,
        reviewed: &[String],
    ) -> Result<(), Error> {
        self.own_grant(actor, grant).await?;
        let at = self.now();
        let mut db = self.begin().await?;
        let grants = [grant.to_owned()];
        if let Err(error) = end(&mut db, &grants, Some(reviewed), at).await {
            db.rollback().await?;
            return Err(error);
        }
        self.commit(db, "disconnect the grant").await
    }

    /// The member's grant for this reference. An account that was connected before
    /// keeps its grant, whatever the reference was then, so that its links can go on.
    pub async fn connect(&self, actor: &Actor, reference: &str) -> Result<String, Error> {
        self.files.verify(actor).await?;
        let known = sqlx::query_scalar::<_, String>(
            "SELECT id FROM drive_grants WHERE member=$1 AND reference=$2 AND NOT revoked
             ORDER BY id LIMIT 1",
        )
        .bind(&actor.member)
        .bind(reference)
        .fetch_optional(&self.pool)
        .await?;
        if let Some(grant) = known {
            return Ok(grant);
        }
        let account = self.account_of(reference).await?;
        let again = sqlx::query_scalar::<_, String>(
            "UPDATE drive_grants SET revoked=false, reference=$3, address=$4 WHERE id=(
                SELECT id FROM drive_grants WHERE member=$1 AND account=$2
                ORDER BY revoked, id LIMIT 1 FOR UPDATE) RETURNING id",
        )
        .bind(&actor.member)
        .bind(&account.id)
        .bind(reference)
        .bind(&account.address)
        .fetch_optional(&self.pool)
        .await?;
        match again {
            Some(grant) => Ok(grant),
            None => self.add_grant(actor, reference).await,
        }
    }

    /// The same Drive account has consented again. Its files stay stopped until
    /// each has been picked again.
    pub async fn reconnect(
        &self,
        actor: &Actor,
        grant: &str,
        reference: &str,
    ) -> Result<(), Error> {
        let (account, revoked) = self.own_grant(actor, grant).await?;
        if !revoked {
            return Err(Error::Invalid("the grant is connected"));
        }
        let now = self.account_of(reference).await?;
        if now.id != account {
            return Err(Error::Invalid("this is another Drive account"));
        }
        sqlx::query(
            "UPDATE drive_grants SET revoked=false, reference=$2, address=$3
             WHERE id=$1 AND revoked",
        )
        .bind(grant)
        .bind(reference)
        .bind(&now.address)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The files that were picked again. Each has to be one that waits, and to
    /// answer. The rest stay stopped.
    pub async fn repick(
        &self,
        actor: &Actor,
        grant: &str,
        picked: &[String],
    ) -> Result<Vec<(String, Repicked)>, Error> {
        if self.own_grant(actor, grant).await?.1 {
            return Err(Error::Invalid("connect the grant again first"));
        }
        let mut answers = Vec::new();
        for file in picked.iter().collect::<BTreeSet<_>>() {
            let waiting = sqlx::query_scalar::<_, String>(
                "SELECT l.id FROM drive_links l JOIN drive_halts h ON h.link_id=l.id
                 WHERE l.grant_id=$1 AND l.drive_file_id=$2 AND h.closed_at IS NULL
                 AND h.reason=$3 AND l.ended_at IS NULL ORDER BY 1",
            )
            .bind(grant)
            .bind(file)
            .bind(PICK_AGAIN)
            .fetch_all(&self.pool)
            .await?;
            if waiting.is_empty() {
                answers.push((file.clone(), Repicked::Unexpected));
            }
            for link in waiting {
                let answer = match self.look_for(&link, false).await? {
                    Ok(()) => Repicked::Resumed { link },
                    Err(why) => Repicked::Refused(why),
                };
                answers.push((file.clone(), answer));
            }
        }
        Ok(answers)
    }

    /// An editor asks to go on with a file that was in the trash, moved, unshared
    /// or read-only. Only the holder of the grant can let the link follow a move: other
    /// people may see the file where it is now, and it is sent there in the holder's name.
    /// Who could see it before isn't known here, so nobody can tell that they are the same.
    pub async fn resume(&self, actor: &Actor, link: &str) -> Result<(), Error> {
        let mut db = self.pool.acquire().await?;
        let found = self.editable(&mut db, actor, link).await?;
        let away = store::has_halt(&mut db, &found.id, PICK_AGAIN).await?;
        drop(db);
        if away || found.cut_off {
            return Err(Error::Invalid("pick the file again first"));
        }
        let own = found.holder == actor.member;
        match self.look_for(&found.id, own).await? {
            Ok(()) => Ok(()),
            Err(why) if why == MOVED => Err(Error::Invalid(HOLDER_FOLLOWS)),
            Err(_) => Err(Error::Invalid("the Drive file is still out of reach")),
        }
    }

    /// Whether the grant can use the link's file now, and if so go on: a new token
    /// for its log first, then a pull that compares both sides.
    async fn look_for(&self, link: &str, moved: bool) -> Result<Result<(), String>, Error> {
        let mut db = self.pool.acquire().await?;
        let link = store::load_link(&mut db, link).await?;
        drop(db);
        // Whether it is on a shared drive is part of the question.
        let call = Call {
            grant: link.reference.clone(),
            timeout_ms: REQUEST_MS,
            shared_drive: link.drive_id.clone(),
        };
        let request = self.drive.metadata(&call, &link.drive_file, true);
        let found = match self.once(point!("metadata"), request).await {
            Ok(found) => found,
            Err(error) => return Ok(Err(error.to_string())),
        };
        if let Some(why) = refuses(&link, &found, moved) {
            return Ok(Err(why.into()));
        }
        let log = Log {
            grant: link.grant.clone(),
            reference: link.reference.clone(),
            name: found.drive_id.clone().unwrap_or_else(|| "user".into()),
        };
        let budget = Budget {
            job: 0,
            counter: Counter::Probe,
            deadline: 0,
            claim: Held::Nothing,
        };
        let token = match self.start_token(&log, budget).await {
            Ok(token) => token,
            Err(Error::Drive(error)) => return Ok(Err(error.to_string())),
            Err(error) => return Err(error),
        };
        let at = self.now();
        let mut db = self.begin().await?;
        store::lock_ledger(&mut db, &link.id).await?;
        let now = store::load_link(&mut db, &link.id).await?;
        if now.cut_off || now.reference != link.reference {
            db.rollback().await?;
            return Ok(Err("the grant was disconnected again".into()));
        }
        sqlx::query("INSERT INTO drive_cursors VALUES ($1,$2,$3) ON CONFLICT DO NOTHING")
            .bind(&log.grant)
            .bind(&log.name)
            .bind(token)
            .execute(&mut *db)
            .await?;
        sqlx::query("UPDATE drive_links SET drive_id=$2 WHERE id=$1")
            .bind(&link.id)
            .bind(&found.drive_id)
            .execute(&mut *db)
            .await?;
        for why in RESUMABLE.into_iter().chain([DISCONNECTED, PICK_AGAIN]) {
            store::lift(&mut db, &link.id, why, at).await?;
        }
        store::lift_those(&mut db, &link.id, REFUSED, at).await?;
        // What paused over it is due again.
        sqlx::query("UPDATE drive_jobs SET state='done' WHERE link_id=$1 AND state='paused'")
            .bind(&link.id)
            .execute(&mut *db)
            .await?;
        store::look_now(&mut db, &link.id, at).await?;
        store::look_at_copies(&mut db, std::slice::from_ref(&link.id), at).await?;
        self.queue_pull(&mut db, &link.id).await?;
        self.commit(db, "go on with the link").await?;
        Ok(Ok(()))
    }
}

/// Why this is not the file that the link was made for, or cannot be used.
fn refuses(link: &Link, found: &Metadata, moved: bool) -> Option<&'static str> {
    if found.trashed {
        Some("the Drive file is in the trash")
    } else if found.google_native {
        Some(GOOGLE_NOW)
    } else if found.drive_id != link.drive_id && !moved {
        Some(MOVED)
    } else {
        None
    }
}
