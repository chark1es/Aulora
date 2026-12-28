//! Telling people: one inbox entry for each push branch and member, with every
//! recovered version and every gap in it. What cannot reach whom it was meant for
//! goes to the grant holder, then to whoever linked the file.

use super::{
    Engine,
    access::AUDIENCE,
    worker::{Claim, Outcome},
};
use crate::{
    Drive, Error,
    rules::{PIN_LIMIT, PIN_ORDINARY, PUSH_DEADLINE_MS, capture::again_after, sharing::Access},
    store::{self, Audit, Item, JobKind, Link, NewJob, Undelivered},
};
use aulora_files::{Host, ObjectStore};
use sqlx::PgConnection;
use std::{collections::BTreeMap, pin::Pin};

/// How long after one reminder of a conflict comes the next.
const REMIND_MS: i64 = 24 * 60 * 60_000;

/// What a member reads. It names no content, only versions and why they matter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    /// The same for every delivery of one notice: a later one replaces it.
    pub id: String,
    /// `push`, `gap`, `conflict`, `reminder` or `access`.
    pub kind: String,
    pub file: String,
    pub lines: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unreached;

pub type Delivery<'a> = Pin<Box<dyn Future<Output = Result<(), Unreached>> + Send + 'a>>;

/// Members' inboxes, which the server keeps. Putting a notice with an ID that is
/// there already replaces it, so a delivery that is repeated after a crash leaves
/// one entry.
pub trait Inbox: Send + Sync + 'static {
    fn put<'a>(&'a self, member: &'a str, notice: &'a Notice) -> Delivery<'a>;
}

/// Whom a notice is meant for, in which role.
type Intended = Vec<(&'static str, String)>;

/// The link that a notice is about, and who says who may read its file.
#[derive(Clone, Copy)]
struct Of<'a> {
    host: &'a dyn Host,
    link: &'a str,
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// Turn what has happened since into notices, and queue their delivery.
    pub(crate) async fn schedule_notices(&self) -> Result<(), Error> {
        let mut db = self.pool.acquire().await?;
        let mut stories: BTreeMap<(String, String), Vec<Item>> = BTreeMap::new();
        for item in store::untold(&mut db).await? {
            let story = (item.link.clone(), item.subject.clone());
            stories.entry(story).or_default().push(item);
        }
        let now = self.now();
        let reminders = store::to_remind(&mut db).await?;
        drop(db);
        for ((link, subject), items) in stories {
            self.tell(&link, &subject, &items).await?;
        }
        for (id, link, due) in reminders.into_iter().filter(|r| r.2 <= now) {
            self.remind(id, &link, due).await?;
        }
        let mut db = self.pool.acquire().await?;
        let due = store::to_notify(&mut db).await?.into_iter();
        for (link, _) in due.filter(|(_, at)| *at <= now) {
            let job = NewJob {
                kind: JobKind::Notify,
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

    /// Whatever of these nobody has told yet, in the one notice of its push.
    async fn tell(&self, link: &str, subject: &str, items: &[Item]) -> Result<(), Error> {
        let at = self.now();
        let mut db = self.begin().await?;
        store::lock_ledger(&mut db, link).await?;
        let ended = store::load_link(&mut db, link).await?.ended;
        let recovered = items.iter().any(|i| i.id.starts_with("capture:"));
        let notice = store::notice(&mut db, link, "push", subject, at).await?;
        let mut lines = Vec::new();
        let mut intended: Intended = Vec::new();
        for item in items {
            if !store::told(&mut db, notice, &item.id).await? {
                continue;
            }
            lines.push(readable(&item.line, ended));
            if let Some(operation) = &item.operation
                && let Some(editor) = store::editor_of(&mut db, operation).await?
            {
                intended.push(("editor", editor));
            }
            if let Some(author) = &item.author {
                intended.push(("author", author.clone()));
            }
        }
        if lines.is_empty() {
            db.rollback().await?;
            return Ok(());
        }
        if intended.is_empty() || (recovered && !intended.iter().any(|i| i.0 == "author")) {
            // Nobody is known to have made it: the holder is told instead.
            intended.push(("author", String::new()));
        }
        store::add_lines(&mut db, notice, &lines).await?;
        self.route_all(&mut db, link, notice, intended).await?;
        self.commit(db, "write a notice").await
    }

    /// A conflict that nobody has resolved, once a day.
    async fn remind(&self, id: i64, link: &str, due: i64) -> Result<(), Error> {
        let at = self.now();
        let mut db = self.begin().await?;
        store::lock_ledger(&mut db, link).await?;
        let Some(nth) = store::reminded(&mut db, id, due, at + REMIND_MS).await? else {
            db.rollback().await?;
            return Ok(());
        };
        let subject = format!("{id}:{nth}");
        let notice = store::notice(&mut db, link, "reminder", &subject, at).await?;
        let line =
            "The versions in Aulora and in Drive still differ. Resolve the conflict to go on";
        store::add_lines(&mut db, notice, &[line.into()]).await?;
        let found = store::load_link(&mut db, link).await?;
        let editor = store::head_author(&mut db, &found.file).await?;
        let intended = vec![("editor", editor), ("holder", found.holder)];
        self.route_all(&mut db, link, notice, intended).await?;
        self.commit(db, "write a reminder").await
    }

    /// The copy may not be delivered. Its holder is the one who can repair that.
    pub(crate) async fn tell_of_access(
        &self,
        db: &mut PgConnection,
        copy: &Link,
        why: &str,
        foreign: &[Access],
    ) -> Result<(), Error> {
        let at = self.now();
        let mut lines = vec![format!("The conflicted copy is not up to date: {why}")];
        if !foreign.is_empty() {
            let n = foreign.len();
            lines.push(format!(
                "{n} permission(s) on it were not made by Aulora. End them in Drive"
            ));
        }
        let notice = store::notice(db, &copy.id, "access", &copy.id, at).await?;
        store::say(db, notice, &lines).await?;
        self.route_all(db, &copy.id, notice, vec![("holder", copy.holder.clone())])
            .await
    }

    /// Somebody else can use the file now. Only whoever's account the link uses can agree to
    /// them, so they are told, once for each time that it stops.
    pub(crate) async fn tell_of_audience(
        &self,
        db: &mut PgConnection,
        link: &Link,
    ) -> Result<(), Error> {
        let Some(since) = store::halted_since(db, &link.id, AUDIENCE).await? else {
            return Ok(());
        };
        let subject = format!("audience:{since}");
        let notice = store::notice(db, &link.id, "access", &subject, self.now()).await?;
        let line = "Other people can use this file now. Nothing goes to Drive in your name until \
                    you agree. Open the file to look at that";
        store::say(db, notice, &[line.into()]).await?;
        self.route_all(db, &link.id, notice, vec![("holder", link.holder.clone())])
            .await
    }

    /// The last places for pins of this file are kept for what Aulora itself displaces.
    pub(crate) async fn tell_of_reserve(
        &self,
        db: &mut PgConnection,
        link: &Link,
    ) -> Result<(), Error> {
        let notice = store::notice(db, &link.id, "access", "reserve", self.now()).await?;
        let line = format!(
            "Google Drive has room for {PIN_LIMIT} versions of a file that are kept for good, and \
             {PIN_ORDINARY} of them are used for this one. Aulora leaves the others for versions \
             that a save from here replaces. So if somebody saves several times in a row in \
             Google Drive, the versions in between are only in Google Drive's own history from \
             now on, mostly for 30 days. The last one of them comes here as before"
        );
        store::say(db, notice, &[line]).await?;
        self.route_all(db, &link.id, notice, vec![("holder", link.holder.clone())])
            .await
    }

    /// A conflicted copy was on its way to Drive when it was stopped. Aulora deletes nothing
    /// there, so whoever's account it is hears that it can be there, once for each link.
    pub(crate) async fn tell_of_left_copy(
        &self,
        db: &mut PgConnection,
        link: &Link,
    ) -> Result<(), Error> {
        let notice = store::notice(db, &link.id, "access", "copy", self.now()).await?;
        let line = "There can be a copy of this file in your Google Drive, with “Aulora conflict” \
                    in its name. Only you can see it, and nothing goes to it now. If a conflict \
                    of this file needs a copy again, Aulora uses this one. If you delete it, \
                    Aulora makes no other";
        store::say(db, notice, &[line.into()]).await?;
        self.route_all(db, &link.id, notice, vec![("holder", link.holder.clone())])
            .await
    }

    /// Whoever linked the file and whoever's account it uses hear that somebody else
    /// has ended the link. If a conflicted copy stays behind, nobody but them can still do
    /// something about who sees it: Aulora doesn't look after it any more.
    pub(crate) async fn tell_of_end(
        &self,
        db: &mut PgConnection,
        link: &Link,
        by: &str,
        copy: bool,
    ) -> Result<(), Error> {
        let mut intended = store::fallbacks(db, &link.id).await?.to_vec();
        intended.retain(|(_, member)| member != by);
        if intended.is_empty() {
            return Ok(());
        }
        let notice = store::notice(db, &link.id, "access", "ended", self.now()).await?;
        let mut lines = vec![
            "Somebody ended the link between this file and Google Drive. Both files stay as \
             they are, and nothing goes between them any more"
                .to_owned(),
        ];
        if copy {
            lines.push(
                "There is also a copy in your Google Drive, with “Aulora conflict” in its name. \
                 It stays shared with everybody who can see it now, also if they lose access to \
                 the original. You can delete it there, or change who sees it"
                    .to_owned(),
            );
        }
        store::say(db, notice, &lines).await?;
        self.route_all(db, &link.id, notice, intended).await
    }

    async fn route_all(
        &self,
        db: &mut PgConnection,
        link: &str,
        notice: i64,
        intended: Intended,
    ) -> Result<(), Error> {
        let of = Of {
            host: self.files.host(),
            link,
        };
        route(db, of, notice, intended, self.now()).await
    }

    /// Put each entry into its inbox. Whoever cannot be reached after three tries
    /// is replaced by the next one who should know.
    pub(crate) async fn run_notify(&self, claim: &Claim) -> Result<Outcome, Error> {
        let link = &claim.link.id;
        let mut db = self.pool.acquire().await?;
        let entries = store::undelivered(&mut db, link, self.now()).await?;
        drop(db);
        for entry in entries {
            let mut db = self.pool.acquire().await?;
            let allowed = store::may_read(self.files.host(), &mut db, link, &entry.member).await?;
            drop(db);
            let reached = allowed && self.put(&entry).await;
            self.probe("put into an inbox").await;
            let (mut db, _) = self.fenced(claim).await?;
            let at = self.now();
            if reached {
                store::mark_delivered(&mut db, &entry).await?;
                self.audit_all(&mut db, &entry, "delivered", None).await?;
            } else {
                let next = again_after(entry.tries + 1).filter(|_| allowed);
                store::mark_failed(&mut db, &entry, next.map(|wait| at + wait), at).await?;
                if next.is_none() {
                    let why = match allowed {
                        true => "delivery failed",
                        false => "no longer has access",
                    };
                    self.audit_all(&mut db, &entry, "failed", Some(why)).await?;
                    let roles = store::roles(&mut db, entry.notice, &entry.member).await?;
                    let given_up = std::slice::from_ref(&entry.member);
                    let host = self.files.host();
                    let of = Of { host, link };
                    for (role, intended) in roles {
                        let to = (role.as_str(), intended.as_str());
                        reroute(&mut db, of, entry.notice, to, why, given_up, at).await?;
                    }
                }
            }
            self.commit(db, "record a delivery").await?;
        }
        Ok(Outcome::Done)
    }

    async fn put(&self, entry: &Undelivered) -> bool {
        let notice = Notice {
            id: format!("drive-{}", entry.notice),
            kind: entry.kind.clone(),
            file: entry.file.clone(),
            lines: entry.lines.clone(),
        };
        self.inbox.put(&entry.member, &notice).await.is_ok()
    }

    async fn audit_all(
        &self,
        db: &mut PgConnection,
        entry: &Undelivered,
        outcome: &str,
        reason: Option<&str>,
    ) -> Result<(), Error> {
        for (role, intended) in store::roles(db, entry.notice, &entry.member).await? {
            let line = Audit {
                notice: entry.notice,
                role: &role,
                intended: &intended,
                actual: Some(&entry.member),
                reason,
                outcome,
            };
            store::audit(db, line, self.now()).await?;
        }
        Ok(())
    }
}

/// The first word of a conflict, to the last editor and to whoever Drive says
/// changed it. Inside the transaction that opens it.
pub(crate) async fn tell_of_conflict(
    host: &dyn Host,
    db: &mut PgConnection,
    link: &Link,
    revision: &str,
    at: i64,
) -> Result<(), Error> {
    let kind = "conflict";
    let subject = match &link.divergence {
        Some(open) => open.id.to_string(),
        None => store::divergence(db, &link.id)
            .await?
            .map_or_else(String::new, |d| d.id.to_string()),
    };
    let notice = store::notice(db, &link.id, kind, &subject, at).await?;
    let line = match link.copy_of {
        None => format!(
            "Drive and Aulora both changed. Drive's version {revision} is kept beside Aulora's"
        ),
        Some(_) => format!("Somebody edited the conflicted copy in Drive: {revision}. Review it"),
    };
    store::add_lines(db, notice, &[line]).await?;
    let editor = store::head_author(db, &link.file).await?;
    let author = store::last_user(db, &link.id, revision).await?;
    let intended = vec![("editor", editor), ("author", author.unwrap_or_default())];
    let link = &link.id;
    route(db, Of { host, link }, notice, intended, at).await
}

/// Queue an inbox entry for each person a notice is meant for, or for whoever
/// stands in for them. One member gets one entry, whatever their roles.
async fn route(
    db: &mut PgConnection,
    of: Of<'_>,
    notice: i64,
    intended: Intended,
    at: i64,
) -> Result<(), Error> {
    for (role, name) in intended {
        // An author is a Drive account. Everyone else is a member already.
        let (member, why) = match (role, name.as_str()) {
            ("author", "") => (None, "Drive names no author"),
            ("author", account) => (
                store::member_of(db, account).await?,
                "the author's Drive account is nobody's here",
            ),
            _ => (Some(name.clone()), ""),
        };
        let (member, why) = match member {
            Some(member) if store::may_read(of.host, db, of.link, &member).await? => {
                (Some(member), "")
            }
            Some(_) => (None, "no longer has access"),
            None => (None, why),
        };
        let Some(member) = member else {
            reroute(db, of, notice, (role, &name), why, &[], at).await?;
            continue;
        };
        store::address(db, notice, &member).await?;
        let line = Audit {
            notice,
            role,
            intended: &name,
            actual: Some(&member),
            reason: None,
            outcome: "queued",
        };
        store::audit(db, line, at).await?;
    }
    Ok(())
}

/// The holder, then the owner, of those who may read the file and have not been
/// given up. With neither, that nobody was told stays on record.
async fn reroute(
    db: &mut PgConnection,
    of: Of<'_>,
    notice: i64,
    (role, intended): (&str, &str),
    why: &str,
    given_up: &[String],
    at: i64,
) -> Result<(), Error> {
    let mut line = Audit {
        notice,
        role,
        intended,
        actual: None,
        reason: Some(why),
        outcome: "unreachable",
    };
    for (_, member) in store::fallbacks(db, of.link).await? {
        let failed = store::has_failed(db, notice, &member).await?;
        if failed
            || given_up.contains(&member)
            || !store::may_read(of.host, db, of.link, &member).await?
        {
            continue;
        }
        store::address(db, notice, &member).await?;
        (line.actual, line.outcome) = (Some(member.as_str()), "rerouted");
        return store::audit(db, line, at).await;
    }
    store::audit(db, line, at).await
}

/// A gap in words an editor can use. Its code stays, for whoever looks it up.
fn readable(line: &str, ended: bool) -> String {
    if ended && line.starts_with("G8 ") {
        // Nobody can review it any more.
        return format!(
            "Aulora couldn’t confirm that its save reached Drive before the link ended. The save \
             is in Aulora. Look in Drive whether it is there too ({line})"
        );
    }
    let known = [
        (
            "G1 ",
            "Drive's history left out a version that it had shown before",
        ),
        (
            "G2 ",
            "Drive no longer has a version that Aulora's save replaced",
        ),
        ("G3 ", "Drive did not let Aulora keep a replaced version"),
        (
            "G4 ",
            "Drive did not let Aulora download a replaced version",
        ),
        (
            "G5 ",
            "The file has no room for another kept version in Drive",
        ),
        (
            "G6 ",
            "A replaced version could not be verified, so it was not kept",
        ),
        (
            "G7 ",
            "Aulora couldn’t prove where this version falls in the file’s history",
        ),
        (
            "G8 ",
            "Aulora couldn’t confirm that its save reached Drive. Review it",
        ),
    ];
    let said = known.iter().find(|(code, _)| line.starts_with(code));
    said.map_or_else(|| line.to_owned(), |(_, text)| format!("{text} ({line})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gap_is_told_in_words_and_with_its_code() {
        let line = readable("G5 pin-headroom", false);
        assert!(line.starts_with("The file has no room") && line.ends_with("(G5 pin-headroom)"));
        assert_eq!(readable("Recovered r1", true), "Recovered r1");
        assert!(readable("G8 a", false).contains("Review it"));
        let over = readable("G8 a", true);
        assert!(
            !over.contains("Review") && over.ends_with("(G8 a)"),
            "{over}"
        );
    }
}
