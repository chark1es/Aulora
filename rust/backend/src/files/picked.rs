//! Files that somebody has just picked in Google Drive: what they are, and a copy of one
//! that isn't linked. Only the person who picked them learns of them.
use super::{
    act::{Act, author},
    drive::{from_sync, sync, throttle},
    from_log,
    host::{access, actor},
    log, native,
    rights::{self, Hold},
    to_format,
};
use crate::{Caller, Error, Result, State, access as policy, connections, stored_id};
use aulora_api::{
    Id,
    files::{self as api, DriveHistory, Format, Picked, PickedFile, PickedUse, Saved},
};
use aulora_drive_sync::{DriveError, Metadata};
use futures_util::future::join_all;
use std::collections::HashMap;

/// How many files Drive is asked about at the same time.
const AT_ONCE: usize = 8;
/// As the log has it, in bytes.
const LONGEST: usize = 255;

/// What the end of a name says. `None` can still be text, such as a script.
fn by_name(name: &str) -> Option<Format> {
    let (_, end) = name.rsplit_once('.')?;
    Some(match end.to_ascii_lowercase().as_str() {
        "docx" => Format::Docx,
        "xlsx" => Format::Xlsx,
        "pptx" => Format::Pptx,
        "pdf" => Format::Pdf,
        "png" => Format::Png,
        "jpg" | "jpeg" => Format::Jpeg,
        "gif" => Format::Gif,
        "webp" => Format::Webp,
        "txt" | "md" | "markdown" | "csv" | "tsv" | "json" => Format::Text,
        _ => return None,
    })
}

/// What can be done with a file, and why not more.
fn judge(meta: &Metadata) -> (PickedUse, Option<&'static str>) {
    if meta.trashed {
        return (PickedUse::Nothing, Some("It is in Google Drive's trash."));
    }
    if meta.google_native {
        let why = "Google's own files stay in Google Drive.";
        return (PickedUse::Nothing, Some(why));
    }
    match by_name(&meta.name) {
        Some(Format::Docx | Format::Xlsx | Format::Pptx | Format::Pdf) => (PickedUse::Link, None),
        Some(_) => {
            let why = "Only Office files and PDFs can stay the same here and in Google Drive.";
            (PickedUse::Copy, Some(why))
        }
        None => {
            let why = "Its name doesn't say what it is. It can be copied if it is text.";
            (PickedUse::Copy, Some(why))
        }
    }
}

/// `None` if Drive didn't answer, which can be another in a moment.
async fn look(state: &State, pick: &connections::Pick) -> Option<PickedFile> {
    let engine = sync(state).await.ok()?;
    match engine.look(pick.connection.as_str(), &pick.file).await {
        Ok(meta) => {
            let (mut can, why) = judge(&meta);
            // Which of Google's kinds it is takes another question.
            if meta.google_native && !meta.trashed {
                let google = native::look(state, pick.connection.as_str(), &pick.file).await;
                if native::kind_of(&google.ok()?.0.mime).is_some() {
                    can = PickedUse::Google;
                }
            }
            Some(PickedFile {
                name: Some(meta.name),
                can,
                why: why.map(str::to_owned),
            })
        }
        Err(aulora_drive_sync::Error::Drive(DriveError::Denied | DriveError::NotFound)) => {
            let why = "Google Drive gives no access to it any more. Pick it again.";
            Some(PickedFile {
                name: None,
                can: PickedUse::Nothing,
                why: Some(why.into()),
            })
        }
        Err(_) => None,
    }
}

/// The files here that are linked to these and that this person may read.
async fn linked(
    state: &State,
    user: &Id,
    picks: &[connections::Pick],
) -> Result<HashMap<String, Id>> {
    let files: Vec<&str> = picks.iter().map(|pick| pick.file.as_str()).collect();
    let mut db = state.pool().acquire().await?;
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT drive_file_id, file_id FROM drive_links WHERE drive_file_id = ANY($1)
         AND ended_at IS NULL ORDER BY id",
    )
    .bind(files)
    .fetch_all(&mut *db)
    .await?;
    let mut linked = HashMap::new();
    for (drive_file, file) in rows {
        match rights::reads(&mut db, user, &file, Hold::No, state.now()).await {
            Ok(_) => {
                linked.entry(drive_file).or_insert(stored_id(file)?);
            }
            Err(Error::Failure(_)) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(linked)
}

impl Act for api::GetPicked {
    async fn act(self, state: &State, caller: &Caller) -> Result<Vec<Picked>> {
        throttle(state, caller).await?;
        let user = &caller.user;
        let picks = {
            let mut db = state.pool().acquire().await?;
            policy::member(&mut db, user, false, state.now()).await?;
            connections::picks(&mut db, user, state.now()).await?
        };
        if picks.is_empty() {
            return Ok(Vec::new());
        }
        sync(state).await?;
        let mut linked = linked(state, user, &picks).await?;
        let mut seen = Vec::with_capacity(picks.len());
        for some in picks.chunks(AT_ONCE) {
            let mut asked = Vec::with_capacity(some.len());
            for pick in some {
                asked.push(look(state, pick));
            }
            seen.extend(join_all(asked).await);
        }
        let picked = picks.into_iter().zip(seen).map(|(pick, seen)| Picked {
            linked: linked.remove(&pick.file),
            connection: pick.connection,
            drive_file: pick.file,
            until: pick.at + connections::PICKED_MS,
            seen,
        });
        Ok(picked.collect())
    }
}

impl Act for api::GetDriveHistory {
    async fn act(self, state: &State, caller: &Caller) -> Result<DriveHistory> {
        throttle(state, caller).await?;
        {
            let mut db = state.pool().acquire().await?;
            let (user, now) = (&caller.user, state.now());
            policy::member(&mut db, user, false, now).await?;
            connections::require_pick(&mut db, user, &self.connection, &self.drive_file, now)
                .await?;
        }
        let engine = sync(state).await?;
        let found = engine.depth(self.connection.as_str(), &self.drive_file);
        Ok(history(&found.await.map_err(from_sync)?))
    }
}

pub(super) fn history(pins: &aulora_drive_sync::Pins) -> DriveHistory {
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    DriveHistory {
        versions: count(pins.listed),
        pinned: count(pins.pinned),
        unpinned: count(pins.unpinned),
        headroom: count(pins.headroom),
        early_purge: pins.early_purge,
    }
}

/// Before a file is linked. A repeat of what is linked already needs no new pick. Whoever can't
/// read the file hears the same as if it wasn't linked.
pub(super) async fn may_link(state: &State, caller: &Caller, link: &api::Link) -> Result<()> {
    let mut db = state.pool().acquire().await?;
    let there: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM drive_links WHERE file_id = $1 AND drive_file_id = $2)",
    )
    .bind(link.file.as_str())
    .bind(&link.drive_file)
    .fetch_one(&mut *db)
    .await?;
    let (user, now) = (&caller.user, state.now());
    if there {
        match rights::reads(&mut db, user, link.file.as_str(), Hold::No, now).await {
            Ok(_) => return Ok(()),
            Err(Error::Failure(_)) => {}
            Err(e) => return Err(e),
        }
    }
    connections::require_pick(&mut db, user, &link.connection, &link.drive_file, now).await
}

/// Drive takes names that the log doesn't.
pub(super) fn name_of(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let name = name.trim();
    if name.is_empty() {
        return "File".into();
    }
    if name.len() <= LONGEST {
        return name.to_owned();
    }
    // The end says what it is, unless it is no ending at all.
    let (stem, end) = match name.rfind('.') {
        Some(at) if name.len() - at <= 16 => name.split_at(at),
        _ => (name, ""),
    };
    let mut most = LONGEST - end.len();
    while !stem.is_char_boundary(most) {
        most -= 1;
    }
    format!("{}{end}", stem[..most].trim_end())
}

impl Act for api::Import {
    async fn act(self, state: &State, caller: &Caller) -> Result<Saved> {
        throttle(state, caller).await?;
        let actor = author(state, caller, &self.once)?;
        let log = log(state).await?;
        // The save's own name says what was asked. So a repeat is known without asking
        // Drive, where the file can be another one by now, and nothing else can take its
        // place under the same ID.
        let asked = (
            &caller.user,
            &self.once.save,
            &self.connection,
            &self.drive_file,
            &self.place,
            &self.people,
        );
        let digest = log.digests().tag("import", &serde_json::to_vec(&asked)?);
        let save: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        let _turn = state.files().turn(format!("import:{}", self.file)).await?;
        if let Some(done) = done(state, caller, &self.file, &save).await? {
            return Ok(done);
        }
        if actor.epoch != self.once.epoch {
            return Err(from_log(aulora_files::Error::Expired));
        }
        {
            let mut db = state.pool().acquire().await?;
            let (user, now) = (&caller.user, state.now());
            policy::member(&mut db, user, true, now).await?;
            connections::require_pick(&mut db, user, &self.connection, &self.drive_file, now)
                .await?;
        }
        let engine = sync(state).await?;
        let _room = state.files().room(&caller.user).await?;
        let fetched = engine.fetch(self.connection.as_str(), &self.drive_file);
        let (meta, bytes) = fetched.await.map_err(from_sync)?;
        let command = aulora_files::Create {
            file: self.file.to_string(),
            save,
            epoch: self.once.epoch,
            name: name_of(&meta.name),
            format: to_format(by_name(&meta.name).unwrap_or(Format::Text)),
            access: access(&caller.user, &self.place, &self.people),
        };
        let made = log.create(&actor, command, &bytes).await;
        super::act::saved(made.map_err(from_log)?)
    }
}

/// What the same request came to before. Whoever can't read the file any more hears
/// nothing of it.
pub(super) async fn done(
    state: &State,
    caller: &Caller,
    file: &Id,
    save: &str,
) -> Result<Option<Saved>> {
    // Given back before the log takes one of its own.
    let mut db = state.pool().acquire().await?;
    let row: Option<(i64, i64, Option<i64>)> = sqlx::query_as(
        "SELECT revision_id, head_id, conflict_id FROM file_receipts
         WHERE file_id = $1 AND save_id = $2 AND revision_id IS NOT NULL AND head_id IS NOT NULL",
    )
    .bind(file.as_str())
    .bind(save)
    .fetch_optional(&mut *db)
    .await?;
    let Some((revision, head, conflict)) = row else {
        return Ok(None);
    };
    rights::reads(&mut db, &caller.user, file.as_str(), Hold::No, state.now()).await?;
    drop(db);
    // Also says that the session is still good.
    let (log, actor) = (log(state).await?, actor(caller, 0));
    let known = log.revision(&actor, file.as_str(), revision).await;
    known.map_err(from_log)?;
    Ok(Some(Saved {
        revision,
        head,
        conflict,
        fork: None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_from_drive_fits_the_log_and_keeps_its_end() {
        assert_eq!(name_of(" Plan\u{7}\n.pdf "), "Plan.pdf");
        assert_eq!(name_of("\n \t"), "File");
        let long = name_of(&format!("{}.docx", "é".repeat(300)));
        assert!(long.len() <= LONGEST && long.len() > LONGEST - 3);
        assert!(long.ends_with("é.docx"));
        let odd = name_of(&format!("a.{}", "b".repeat(300)));
        assert_eq!(odd.len(), LONGEST);
    }

    #[test]
    fn only_office_files_and_pdfs_can_be_linked() {
        let meta = |name: &str| Metadata {
            name: name.into(),
            drive_id: None,
            trashed: false,
            can_modify: true,
            google_native: false,
            can_share: true,
        };
        for (name, can) in [
            ("a.DOCX", PickedUse::Link),
            ("a.b.pdf", PickedUse::Link),
            ("a.jpg", PickedUse::Copy),
            ("a.csv", PickedUse::Copy),
            ("Makefile", PickedUse::Copy),
        ] {
            assert_eq!(judge(&meta(name)).0, can, "{name}");
        }
        let gone = Metadata {
            trashed: true,
            ..meta("a.pdf")
        };
        assert_eq!(judge(&gone).0, PickedUse::Nothing);
        let native = Metadata {
            google_native: true,
            ..meta("a.docx")
        };
        assert_eq!(judge(&native).0, PickedUse::Nothing);
    }
}
