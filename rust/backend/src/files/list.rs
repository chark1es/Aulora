//! What people see of files. A list asks the policy once for each channel in it, not
//! once for each file.
use super::{
    LOST,
    act::token,
    change::KEPT_MS,
    edit, format_of, from_log,
    host::{actor, open_name},
    log,
    rights::{self, Hold},
};
use crate::{Answer, Error, Result, State, View, access, stored_id};
use access::{Permission, Scope};
use aulora_api::{
    Id,
    files::{
        Conflict, Conflicts, Content, File, FilePlace, Format, History, List, Open, Opened, Page,
        Person, Readable, Shelf, Version, Way,
    },
};
use sqlx::{AssertSqlSafe, PgConnection, Row as _, postgres::PgRow};
use std::collections::{HashMap, HashSet};

pub(super) const PAGE: i64 = 50;

pub(super) const FILE: &str =
    "SELECT f.id, f.name, f.format, d.owner, d.channel_id, d.created_at, d.deleted_at,
        h.revision_id, v.length, v.author, v.created_at AS saved_at, p.editor AS mine,
        (SELECT count(*) FROM file_conflicts c WHERE c.file_id = f.id AND c.resolved_by IS NULL)
            AS conflicts,
        EXISTS (SELECT FROM file_losses l WHERE l.revision_id = v.id) AS lost,
        ARRAY(SELECT q.user_id FROM file_people q WHERE q.file_id = f.id ORDER BY q.user_id)
            AS people,
        ARRAY(SELECT q.editor FROM file_people q WHERE q.file_id = f.id ORDER BY q.user_id)
            AS editors
    FROM files f JOIN file_details d ON d.file_id = f.id
    JOIN file_heads h ON h.file_id = f.id JOIN file_revisions v ON v.id = h.revision_id
    LEFT JOIN file_people p ON p.file_id = f.id AND p.user_id = $1
    WHERE d.purged_at IS NULL";

/// One reader, and what they may do in the channels seen so far.
pub(super) struct Eyes {
    user: Id,
    now: i64,
    active: bool,
    channels: HashMap<Id, Option<(bool, bool)>>,
}

impl Eyes {
    /// Refuses whoever isn't a member.
    pub(super) async fn open(db: &mut PgConnection, user: &Id, now: i64) -> Result<Self> {
        access::member(db, user, false, now).await?;
        let active = match access::member(db, user, true, now).await {
            Ok(_) => true,
            Err(Error::Failure(_)) => false,
            Err(e) => return Err(e),
        };
        Ok(Self {
            user: user.clone(),
            now,
            active,
            channels: HashMap::new(),
        })
    }

    /// Whether they may edit and manage what is in a channel, if they see it.
    async fn channel(&mut self, db: &mut PgConnection, id: &Id) -> Result<Option<(bool, bool)>> {
        if let Some(known) = self.channels.get(id) {
            return Ok(*known);
        }
        let scope = Scope::Channel(id.clone());
        let see = Permission::ViewChannel;
        let there = match access::allowed(db, &self.user, see, &scope, self.now).await {
            Ok(there) => Some((
                there.has(Permission::AttachFiles) && !there.is_archived(),
                there.has(Permission::ManageMessages),
            )),
            Err(Error::Failure(_)) => None,
            Err(e) => return Err(e),
        };
        self.channels.insert(id.clone(), there);
        Ok(there)
    }

    /// `None` for a file that they may not know of.
    pub(super) async fn see(
        &mut self,
        state: &State,
        db: &mut PgConnection,
        row: &PgRow,
    ) -> Result<Option<File>> {
        let owner = stored_id(row.try_get("owner")?)?;
        let channel: Option<String> = row.try_get("channel_id")?;
        let channel = channel.map(stored_id).transpose()?;
        let mine: Option<bool> = row.try_get("mine")?;
        let there = match &channel {
            Some(id) => self.channel(db, id).await?,
            None => None,
        };
        let own = owner == self.user;
        if !own && there.is_none() && mine.is_none() {
            return Ok(None);
        }
        let (edits, manages) = there.unwrap_or_default();
        let deleted_at: Option<i64> = row.try_get("deleted_at")?;
        let can_manage = self.active && (own || manages);
        if deleted_at.is_some() && !can_manage {
            return Ok(None);
        }
        let id: String = row.try_get("id")?;
        let sealed: String = row.try_get("name")?;
        let names: Vec<String> = row.try_get("people")?;
        let editors: Vec<bool> = row.try_get("editors")?;
        let mut people = Vec::with_capacity(names.len());
        for (user, edit) in names.into_iter().zip(editors) {
            let user = stored_id(user)?;
            if user != owner {
                people.push(Person { user, edit });
            }
        }
        Ok(Some(File {
            name: open_name(state, &id, &sealed),
            format: format_of(row.try_get("format")?)?,
            place: channel.map_or(FilePlace::Private, FilePlace::Channel),
            people,
            revision: row.try_get("revision_id")?,
            size: row.try_get("length")?,
            saved_by: stored_id(row.try_get("author")?)?,
            saved_at: row.try_get("saved_at")?,
            created_at: row.try_get("created_at")?,
            can_edit: self.active && deleted_at.is_none() && (own || edits || mine == Some(true)),
            can_manage,
            conflicts: u32::try_from(row.try_get::<i64, _>("conflicts")?).unwrap_or(u32::MAX),
            lost: row.try_get("lost")?,
            deleted_at,
            owner,
            id: stored_id(id)?,
        }))
    }
}

/// One file as `user` sees it.
pub(super) async fn one(
    state: &State,
    db: &mut PgConnection,
    user: &Id,
    file: &Id,
    now: i64,
) -> Result<File> {
    let mut eyes = Eyes::open(db, user, now).await?;
    let sql = format!("{FILE} AND d.deleted_at IS NULL AND f.id = $2");
    let row = sqlx::query(AssertSqlSafe(sql))
        .bind(user.as_str())
        .bind(file.as_str())
        .fetch_optional(&mut *db)
        .await?
        .ok_or_else(Error::not_found)?;
    eyes.see(state, db, &row)
        .await?
        .ok_or_else(Error::not_found)
}

/// The place in a list after its last file.
pub(super) fn cursor(text: Option<&str>) -> Result<(i64, String)> {
    let Some(text) = text else {
        return Ok((i64::MAX, String::from("~")));
    };
    let read = text.split_once('.').and_then(|(at, id)| {
        let id = Id::new(id)?;
        Some((at.parse().ok()?, id.to_string()))
    });
    read.ok_or_else(|| Error::invalid("That isn't a page of this list."))
}

/// The channels whose files somebody may read.
pub(super) async fn reach(db: &mut PgConnection, user: &Id, now: i64) -> Result<Vec<String>> {
    let seen = access::visible_channels(db, user, now).await?;
    Ok(seen.into_iter().map(|(id, _)| id.to_string()).collect())
}

impl Answer for List {
    async fn run(self, view: &mut View) -> Result<Page> {
        let (state, user, now) = (view.state.clone(), view.caller.user.clone(), view.now);
        page(
            &state,
            view.db(),
            &user,
            &self.place,
            self.after.as_deref(),
            now,
        )
        .await
    }
}

pub(super) async fn page(
    state: &State,
    db: &mut PgConnection,
    user: &Id,
    shelf: &Shelf,
    after: Option<&str>,
    now: i64,
) -> Result<Page> {
    let mut eyes = Eyes::open(db, user, now).await?;
    let (at, id) = cursor(after)?;
    let (filter, keys): (&str, Vec<String>) = match shelf {
        Shelf::Mine => (
            "d.deleted_at IS NULL AND (d.owner = $1 OR p.user_id IS NOT NULL) AND $4 = $4",
            Vec::new(),
        ),
        Shelf::Channel(id) => {
            if eyes.channel(db, id).await?.is_none() {
                return Err(Error::not_found());
            }
            (
                "d.deleted_at IS NULL AND d.channel_id = ANY($4)",
                vec![id.to_string()],
            )
        }
        Shelf::Recent => (
            "d.deleted_at IS NULL
                AND (d.owner = $1 OR p.user_id IS NOT NULL OR d.channel_id = ANY($4))",
            reach(db, user, now).await?,
        ),
        Shelf::Deleted => {
            let seen = access::visible_channels(db, user, now).await?;
            let managed = seen
                .into_iter()
                .filter(|(_, rights)| rights.has(Permission::ManageMessages));
            (
                "d.deleted_at > $5 AND (d.owner = $1 OR d.channel_id = ANY($4))",
                managed.map(|(id, _)| id.to_string()).collect(),
            )
        }
    };
    // The filter is one of those above. Each names the last two values, so that they can
    // always be bound.
    let sql = format!(
        "{FILE} AND {filter} AND $5::bigint IS NOT NULL AND (v.created_at, f.id) < ($2, $3)
         ORDER BY v.created_at DESC, f.id DESC LIMIT {PAGE}"
    );
    let rows = sqlx::query(AssertSqlSafe(sql))
        .bind(user.as_str())
        .bind(at)
        .bind(id)
        .bind(&keys)
        .bind(now - KEPT_MS)
        .fetch_all(&mut *db)
        .await?;
    let mut files = Vec::with_capacity(rows.len());
    for row in &rows {
        files.extend(eyes.see(state, db, row).await?);
    }
    let next = match rows.last() {
        Some(last) if rows.len() as i64 == PAGE => {
            let (at, id): (i64, String) = (last.try_get("saved_at")?, last.try_get("id")?);
            Some(format!("{at}.{id}"))
        }
        _ => None,
    };
    Ok(Page { files, next })
}

/// What a tab can offer, and why not more.
fn way(state: &State, file: &File) -> (Way, Option<String>) {
    let because = |why: &str| Some(why.to_owned());
    if file.name.is_none() {
        return (
            Way::Unsupported,
            because("Its name can't be read any more."),
        );
    }
    if file.lost {
        return (Way::Unsupported, because(LOST));
    }
    if file.format == Format::Gif {
        return (
            Way::View,
            because("An edit would lose what moves in the picture."),
        );
    }
    match file.format {
        Format::Film => return (Way::View, because("A film can't be changed here.")),
        Format::Sound => return (Way::View, because("A sound can't be changed here.")),
        Format::Other => {
            let why = "Files of this kind have no preview. Save it to open it.";
            return (Way::Unsupported, because(why));
        }
        _ => {}
    }
    // Whether this very file can be edited, a view of it says.
    let editable = edit::editor(state, file.format).is_some();
    match (editable, file.can_edit) {
        (true, true) => (Way::EditOriginal, None),
        (true, false) => (
            Way::SaveCopy,
            because("You can read this file, but not change it."),
        ),
        (false, _) => (
            Way::View,
            because("This server can't edit files of this kind yet."),
        ),
    }
}

impl Answer for Open {
    async fn run(self, view: &mut View) -> Result<Opened> {
        let (state, caller, now) = (view.state.clone(), view.caller.clone(), view.now);
        let file = one(&state, view.db(), &caller.user, &self.file, now).await?;
        let links: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM drive_links WHERE file_id = $1 AND ended_at IS NULL ORDER BY id",
        )
        .bind(file.id.as_str())
        .fetch_all(view.db())
        .await?;
        let (way, reason) = way(&state, &file);
        let url = match file.lost {
            true => None,
            false => Some(token(&state, &caller, &file.id, file.revision)?),
        };
        Ok(Opened {
            url,
            copy_of: super::native::copy_of(view.db(), &caller.user, &file.id).await?,
            links: links.into_iter().map(stored_id).collect::<Result<_>>()?,
            file,
            way,
            reason,
        })
    }
}

impl Answer for Readable {
    /// Five queries, however many files there are: who this is, their channels with the rights
    /// there, and the files. After a restart of the server every device asks at once.
    async fn run(self, view: &mut View) -> Result<Vec<Id>> {
        const MOST: usize = 200;
        let (user, now) = (view.caller.user.clone(), view.now);
        access::member(view.db(), &user, false, now).await?;
        if self.files.len() > MOST {
            return Err(Error::invalid("Ask about up to 200 files at once."));
        }
        // The same as `rights::reads` says of each. A private channel can be listed for somebody
        // whose role may not look into it.
        let seen = access::visible_channels(view.db(), &user, now).await?;
        let seen = seen.into_iter();
        let seen = seen.filter(|(_, rights)| rights.has(Permission::ViewChannel));
        let channels: Vec<String> = seen.map(|(id, _)| id.to_string()).collect();
        let asked: Vec<&str> = self.files.iter().map(Id::as_str).collect();
        let left: Vec<String> = sqlx::query_scalar(
            "SELECT d.file_id FROM file_details d
             LEFT JOIN file_people p ON p.file_id = d.file_id AND p.user_id = $1
             WHERE d.file_id = ANY($2) AND d.purged_at IS NULL AND d.deleted_at IS NULL
                AND (d.owner = $1 OR p.user_id IS NOT NULL OR d.channel_id = ANY($3))",
        )
        .bind(user.as_str())
        .bind(asked)
        .bind(channels)
        .fetch_all(view.db())
        .await?;
        let left: HashSet<String> = left.into_iter().collect();
        // Nobody learns whether another one is there at all.
        let mut files = self.files;
        files.retain(|file| left.contains(file.as_str()));
        Ok(files)
    }
}

impl Answer for History {
    async fn run(self, view: &mut View) -> Result<Vec<Version>> {
        // The log asks for access itself.
        let actor = actor(&view.caller, 0);
        let state = view.state.clone();
        let found = log(&state).await?;
        let found = found.history_in(view.db(), &actor, self.file.as_str(), self.after);
        let found = found.await;
        found
            .map_err(from_log)?
            .into_iter()
            .map(|version| {
                Ok(Version {
                    revision: version.id,
                    parents: version.parents,
                    author: stored_id(version.author)?,
                    at: version.created_at,
                    size: version.length,
                    kept: version.retained,
                    lost: version.lost,
                })
            })
            .collect()
    }
}

/// The versions of a file that wait for a decision.
pub(super) async fn open_conflicts(db: &mut PgConnection, file: &Id) -> Result<Vec<Conflict>> {
    let rows: Vec<(i64, i64, i64, bool)> = sqlx::query_as(
        "SELECT id, base, tip, branch IS NOT NULL FROM file_conflicts
         WHERE file_id = $1 AND resolved_by IS NULL ORDER BY id",
    )
    .bind(file.as_str())
    .fetch_all(db)
    .await?;
    let conflict = |(id, base, tip, from_drive)| Conflict {
        id,
        base,
        tip,
        from_drive,
    };
    Ok(rows.into_iter().map(conflict).collect())
}

impl Answer for Conflicts {
    async fn run(self, view: &mut View) -> Result<Vec<Conflict>> {
        let (user, now) = (view.caller.user.clone(), view.now);
        rights::reads(view.db(), &user, self.file.as_str(), Hold::No, now).await?;
        open_conflicts(view.db(), &self.file).await
    }
}

impl Answer for Content {
    async fn run(self, view: &mut View) -> Result<String> {
        let (state, caller, now) = (view.state.clone(), view.caller.clone(), view.now);
        let file = self.file.as_str();
        rights::reads(view.db(), &caller.user, file, Hold::No, now).await?;
        let known: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM file_revisions WHERE id = $1 AND file_id = $2)",
        )
        .bind(self.revision)
        .bind(file)
        .fetch_one(view.db())
        .await?;
        if !known {
            return Err(Error::not_found());
        }
        token(&state, &caller, &self.file, self.revision)
    }
}
