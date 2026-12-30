//! The log's view of this server: sessions, members, roles and channels.
use super::rights::{self, Hold};
use crate::{Error, Inner, Result, State, attachments::room, bots, command::publish, stored_id};
use aulora_api::{
    Id,
    files::{FilePlace, Person},
};
use aulora_crypto::Context;
use aulora_files::{Access, Actor, Change, Host, Member, NewFile, Step};
use serde_json::json;
use sha2::{Digest as _, Sha256};
use sqlx::PgConnection;
use std::sync::Weak;

/// There is one workspace on each server.
const WORKSPACE: &str = "workspace";
/// How a channel stands in the log's list of readers. No account has a colon.
const CHANNEL: &str = "channel:";
/// The file that a fork is made of, in the same list. Whoever has left since may stand among its
/// readers, and gets nothing of the new one.
const FORK_OF: &str = "fork:";
/// Who had that other file when somebody chose the readers of the new one.
const SEEN: &str = "seen:";
pub(super) const NAME: &str = "file.log.name";
pub(super) const COPY: &str = "file.log.copy";

/// Weak, because the state holds the log and the log holds this.
pub(super) struct Desk(pub Weak<Inner>);

/// The caller of a request, for the log. It proves the session in each transaction.
pub(super) fn actor(caller: &crate::Caller, epoch: i64) -> Actor {
    let session = caller.session.as_str().as_bytes().to_vec();
    Actor::new(caller.user.as_str(), session, epoch)
}

/// Readers and editors, with the place among them, so that both are part of what a
/// save ID stands for.
pub(super) fn access(owner: &Id, place: &FilePlace, people: &[Person]) -> Vec<Member> {
    let member = |name: String, editor| Member {
        member: name,
        editor,
    };
    let mut list = vec![member(owner.to_string(), true)];
    let others = people.iter().filter(|person| person.user != *owner);
    list.extend(others.map(|person| member(person.user.to_string(), person.edit)));
    if let FilePlace::Channel(id) = place {
        list.push(member(format!("{CHANNEL}{id}"), true));
    }
    list
}

/// The same for a file that "keep both" makes of another one.
pub(super) fn fork_access(
    owner: &Id,
    place: &FilePlace,
    (seen, people): (&[Person], &[Person]),
    of: &Id,
) -> Vec<Member> {
    let mut list = access(owner, place, people);
    let marks = [
        format!("{FORK_OF}{of}"),
        format!("{SEEN}{}", named(seen.to_vec())),
    ];
    list.extend(marks.map(|member| Member {
        member,
        editor: false,
    }));
    list
}

/// The same for the people of a file, in whatever order they come.
fn named(people: Vec<Person>) -> String {
    let mut all: Vec<(Id, bool)> = people.into_iter().map(|own| (own.user, own.edit)).collect();
    all.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
    digest(&all)
}

pub(super) fn seal_name(state: &State, file: &str, name: &str) -> Result<String> {
    let context = Context::new(NAME).record(file);
    let sealed = state.keys().seal_string(&context, name);
    Ok(sealed.map_err(anyhow::Error::from)?)
}

pub(super) fn open_name(state: &State, file: &str, sealed: &str) -> Option<String> {
    let opened = state
        .keys()
        .open_string(&Context::new(NAME).record(file), sealed);
    opened
        .inspect_err(|e| eprintln!("a stored file name can't be opened: {e}"))
        .ok()
}

/// These people, and whether each may add files, as one short text that is another one as soon as
/// anything about them is.
fn digest(all: &[(Id, bool)]) -> String {
    let mut digest = Sha256::new();
    for (user, adds) in all {
        digest.update(format!("{user}:{adds}\n"));
    }
    let digest = digest.finalize();
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// What the log makes of an answer. It tells nobody why.
fn to_log(e: Error) -> aulora_files::Error {
    match e {
        Error::Database(e) => aulora_files::Error::Db(e),
        Error::Failure(failure) if failure.code == aulora_api::Code::Invalid => {
            aulora_files::Error::Invalid("the readers and editors aren't valid")
        }
        // Such as the list of its people, which was read before.
        Error::Failure(failure) if failure.code == aulora_api::Code::Conflict => {
            aulora_files::Error::Moved
        }
        Error::Failure(_) => aulora_files::Error::Denied,
        Error::Internal(e) => aulora_files::Error::Host(format!("{e:#}")),
    }
}

impl Desk {
    fn state(&self) -> Result<State> {
        let inner = self.0.upgrade();
        Ok(State(inner.ok_or_else(|| {
            anyhow::anyhow!("the server is shutting down")
        })?))
    }

    async fn session(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        lock: bool,
        now: i64,
    ) -> Result<Id> {
        let user = stored_id(actor.member.clone())?;
        if actor.credential().is_empty() {
            return Ok(user);
        }
        const READ: &str = "SELECT 1 FROM sessions s JOIN users u ON u.id = s.user_id
            WHERE s.id = $1 AND s.user_id = $2 AND s.revoked_at IS NULL AND s.expires_at > $3
            AND u.disabled_at IS NULL";
        const LOCK: &str = "SELECT 1 FROM sessions s JOIN users u ON u.id = s.user_id
            WHERE s.id = $1 AND s.user_id = $2 AND s.revoked_at IS NULL AND s.expires_at > $3
            AND u.disabled_at IS NULL FOR SHARE OF s, u";
        let session = std::str::from_utf8(actor.credential()).unwrap_or_default();
        sqlx::query(if lock { LOCK } else { READ })
            .bind(session)
            .bind(user.as_str())
            .bind(now)
            .fetch_optional(db)
            .await?
            .ok_or_else(Error::sign_in)?;
        Ok(user)
    }

    async fn use_file(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        file: &str,
        lock: bool,
    ) -> Result<Access> {
        let now = self.state()?.now();
        let user = self.session(db, actor, lock, now).await?;
        let hold = if lock { Hold::Yes } else { Hold::No };
        let right = rights::reads(db, &user, file, hold, now).await?;
        // A background job goes on through its holder's timeout.
        let editor = match actor.credential().is_empty() {
            true => rights::sends(db, &user, file, now).await?,
            false => right.edit,
        };
        Ok(Access {
            workspace: WORKSPACE.into(),
            editor,
        })
    }

    async fn new_file(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        new: &NewFile<'_>,
    ) -> Result<()> {
        let state = self.state()?;
        let (now, owner) = (state.now(), stored_id(actor.member.clone())?);
        let (mut place, mut people) = (FilePlace::Private, Vec::new());
        let (mut left, mut had) = (Vec::new(), None);
        for member in new.access {
            if let Some(of) = member.member.strip_prefix(FORK_OF) {
                left = rights::left(db, of).await?;
                had = Some(named(rights::others(db, of).await?));
                continue;
            }
            if let Some(seen) = member.member.strip_prefix(SEEN) {
                if had.as_deref() != Some(seen) {
                    return Err(Error::conflict(rights::OTHERS));
                }
                continue;
            }
            match member.member.strip_prefix(CHANNEL) {
                Some(id) => place = FilePlace::Channel(stored_id(id.to_owned())?),
                None => people.push(Person {
                    user: stored_id(member.member.clone())?,
                    edit: member.editor,
                }),
            }
        }
        people.retain(|person| !left.iter().any(|gone| gone == person.user.as_str()));
        // The caller's rights are locked already.
        rights::accepts(db, &owner, &place, now).await?;
        let added = sqlx::query(
            "INSERT INTO files (id, workspace, name, format) VALUES ($1, $2, $3, $4)
             ON CONFLICT (id) DO NOTHING",
        )
        .bind(new.file)
        .bind(new.workspace)
        .bind(seal_name(&state, new.file, new.name)?)
        .bind(new.format.as_str())
        .execute(&mut *db)
        .await?;
        if added.rows_affected() == 0 {
            return Err(Error::denied());
        }
        let channel = match &place {
            FilePlace::Private => None,
            FilePlace::Channel(id) => Some(id.as_str()),
        };
        sqlx::query(
            "INSERT INTO file_details (file_id, owner, channel_id, created_at)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(new.file)
        .bind(owner.as_str())
        .bind(channel)
        .bind(now)
        .execute(&mut *db)
        .await?;
        rights::set_people(db, new.file, &owner, &people).await?;
        let named = rights::named(db, new.file).await?;
        bots::let_in(db, &named, now).await
    }

    async fn tell(&self, db: &mut PgConnection, change: Change<'_>) -> Result<()> {
        let now = self.state()?.now();
        let Some(found) = rights::details(db, change.file, Hold::No).await? else {
            return Ok(());
        };
        let data = json!({"revision": change.revision, "conflict": change.conflict});
        publish(
            db,
            &format!("file:{}", change.file),
            vec![(change.kind, data)],
            now,
        )
        .await?;
        for shelf in rights::shelves(db, change.file, &found.place).await? {
            let news = json!({"file": change.file});
            publish(db, &shelf, vec![("file", news)], now).await?;
        }
        Ok(())
    }
}

impl Host for Desk {
    fn live<'a>(
        &'a self,
        db: &'a mut PgConnection,
        actor: &'a Actor,
        lock: bool,
    ) -> Step<'a, String> {
        Box::pin(async move {
            let live = async {
                let now = self.state()?.now();
                let user = self.session(db, actor, lock, now).await?;
                if lock {
                    rights::hold_policy(db).await?;
                }
                // Whoever is about to make a file takes part, which a timeout doesn't allow.
                crate::access::member(db, &user, lock, now).await
            };
            live.await.map_err(to_log)?;
            Ok(WORKSPACE.into())
        })
    }

    fn access<'a>(
        &'a self,
        db: &'a mut PgConnection,
        actor: &'a Actor,
        file: &'a str,
        lock: bool,
    ) -> Step<'a, Access> {
        Box::pin(async move { self.use_file(db, actor, file, lock).await.map_err(to_log) })
    }

    fn add<'a>(
        &'a self,
        db: &'a mut PgConnection,
        actor: &'a Actor,
        new: NewFile<'a>,
    ) -> Step<'a, ()> {
        Box::pin(async move { self.new_file(db, actor, &new).await.map_err(to_log) })
    }

    fn audience<'a>(&'a self, db: &'a mut PgConnection, file: &'a str) -> Step<'a, String> {
        Box::pin(async move {
            let audience = async {
                let found = rights::details(db, file, Hold::No).await?;
                let place = found.filter(|f| f.deleted_at.is_none()).map(|f| f.place);
                let people = rights::people(db, file).await?;
                // Whoever comes into a private channel, or gets more rights in it, is somebody
                // new. An open one is open to the whole workspace, also to who joins later.
                let readers = match &place {
                    Some(FilePlace::Channel(id)) => {
                        let now = self.state()?.now();
                        let inside = crate::access::insiders_of(db, id, now).await?;
                        inside.map_or_else(|| "everybody".into(), |all| digest(&all))
                    }
                    Some(FilePlace::Private) | None => String::new(),
                };
                let all = json!({"place": place, "people": people, "readers": readers});
                Ok::<_, Error>(all.to_string())
            };
            audience.await.map_err(to_log)
        })
    }

    fn reads<'a>(
        &'a self,
        db: &'a mut PgConnection,
        file: &'a str,
        member: &'a str,
    ) -> Step<'a, bool> {
        Box::pin(async move {
            let reads = async {
                let (now, user) = (self.state()?.now(), stored_id(member.to_owned())?);
                match rights::reads(db, &user, file, Hold::No, now).await {
                    Ok(_) => Ok(true),
                    Err(Error::Failure(_)) => Ok(false),
                    Err(e) => Err(e),
                }
            };
            reads.await.map_err(to_log)
        })
    }

    fn edits<'a>(
        &'a self,
        db: &'a mut PgConnection,
        file: &'a str,
        member: &'a str,
    ) -> Step<'a, bool> {
        Box::pin(async move {
            let edits = async {
                let (now, user) = (self.state()?.now(), stored_id(member.to_owned())?);
                rights::sends(db, &user, file, now).await
            };
            edits.await.map_err(to_log)
        })
    }

    /// A channel's file goes to Drive only if somebody agrees who manages the workspace.
    fn agrees<'a>(
        &'a self,
        db: &'a mut PgConnection,
        file: &'a str,
        member: &'a str,
    ) -> Step<'a, bool> {
        Box::pin(async move {
            let agrees = async {
                let (now, user) = (self.state()?.now(), stored_id(member.to_owned())?);
                rights::hold_policy(db).await?;
                let place = rights::details(db, file, Hold::Yes).await?.map(|f| f.place);
                let manages = match place {
                    None => return Ok(false),
                    Some(FilePlace::Private) => return Ok(true),
                    Some(FilePlace::Channel(_)) => crate::access::Permission::ManageWorkspace,
                };
                let scope = crate::access::Scope::Workspace;
                match crate::access::allowed(db, &user, manages, &scope, now).await {
                    Ok(_) => Ok(true),
                    Err(Error::Failure(_)) => Ok(false),
                    Err(e) => Err(e),
                }
            };
            agrees.await.map_err(to_log)
        })
    }

    fn manages<'a>(
        &'a self,
        db: &'a mut PgConnection,
        file: &'a str,
        member: &'a str,
    ) -> Step<'a, bool> {
        Box::pin(async move {
            let manages = async {
                let (now, user) = (self.state()?.now(), stored_id(member.to_owned())?);
                match rights::reads(db, &user, file, Hold::No, now).await {
                    Ok(right) => Ok(right.manage),
                    Err(Error::Failure(_)) => Ok(false),
                    Err(e) => Err(e),
                }
            };
            manages.await.map_err(to_log)
        })
    }

    fn reserve<'a>(&'a self, db: &'a mut PgConnection, bytes: i64) -> Step<'a, ()> {
        Box::pin(async move {
            let refused = async {
                let now = self.state()?.now();
                room::refusal(db, bytes, now).await
            };
            match refused.await.map_err(to_log)? {
                None => Ok(()),
                Some(why) => Err(aulora_files::Error::Full(why)),
            }
        })
    }

    fn seal(&self, name: &str) -> Result<String, aulora_files::Error> {
        let sealed = self.state().and_then(|state| {
            let sealed = state.keys().seal_string(&Context::new(COPY), name);
            Ok(sealed.map_err(anyhow::Error::from)?)
        });
        sealed.map_err(to_log)
    }

    fn open(&self, sealed: &str) -> Result<String, aulora_files::Error> {
        let opened = self.state().and_then(|state| {
            let opened = state.keys().open_string(&Context::new(COPY), sealed);
            Ok(opened.map_err(anyhow::Error::from)?)
        });
        opened.map_err(to_log)
    }

    fn announce<'a>(&'a self, db: &'a mut PgConnection, change: Change<'a>) -> Step<'a, ()> {
        Box::pin(async move { self.tell(db, change).await.map_err(to_log) })
    }
}
