//! What a picture, a film or a sound says beside what can be seen and heard: where it was taken,
//! when and with what. A
//! client asks before others can read the file, and can have a copy that says nothing.
use super::{
    act::{Act, author, saved, version},
    format_of, from_log,
    host::{access, actor},
    log,
    picked::done,
    to_format,
};
use crate::{Caller, Error, Result, State, limit};
use aulora_api::{
    Id,
    files::{self as api, Finding, Format, Saved, Told},
};
use aulora_client_clean::{Outcome, plan};
use aulora_files::Revision;
use std::{collections::BTreeSet, io::Cursor};

/// More versions, or more bytes in all, aren't looked at.
const MOST_VERSIONS: usize = 100;
const MOST_BYTES: i64 = 200 * 1024 * 1024;
/// More of them aren't even listed.
const MOST_LISTED: usize = 1_000;

const NOT_CLEAN: &str = "The place and camera data can't be removed from this file.";
const NOT_LOOKED_AT: &str =
    "Only pictures, films and sounds can be copied without place and camera data.";

/// Whether this kind of file is looked at. Any other file can be a photo too, such as a HEIC.
fn is_looked_at(format: Format) -> bool {
    match format {
        Format::Png | Format::Jpeg | Format::Gif | Format::Webp => true,
        Format::Film | Format::Sound | Format::Other => true,
        Format::Docx | Format::Xlsx | Format::Pptx | Format::Pdf | Format::Text => false,
    }
}

/// The caller may read the file.
async fn format(state: &State, file: &Id) -> Result<Format> {
    let format: Option<String> = sqlx::query_scalar("SELECT format FROM files WHERE id = $1")
        .bind(file.as_str())
        .fetch_optional(state.pool())
        .await?;
    format_of(&format.ok_or_else(Error::not_found)?)
}

/// Looks at it away from the requests, since it can be large. Nothing if that went wrong.
async fn outcome(bytes: Vec<u8>) -> (Option<Outcome>, Vec<u8>) {
    let work = move || {
        let mut file = Cursor::new(bytes);
        let outcome = plan(&mut file).ok();
        (outcome, file.into_inner())
    };
    let done = tokio::task::spawn_blocking(work).await;
    done.unwrap_or_default()
}

fn finding(format: Format, outcome: Option<&Outcome>) -> Finding {
    match outcome {
        // It isn't one of those that say such things.
        Some(Outcome::Other) if matches!(format, Format::Sound | Format::Other) => {
            Finding::default()
        }
        Some(Outcome::Clean(_)) => Finding::default(),
        Some(Outcome::Cleaned(plan)) => {
            let tells = plan.tells();
            Finding {
                place: tells.place,
                camera: tells.camera,
                unsure: false,
            }
        }
        // It was stored as a picture or a film, so one that nobody knows is no good sign.
        Some(Outcome::Other | Outcome::Uncleanable(..)) | None => Finding {
            unsure: true,
            ..Finding::default()
        },
    }
}

fn both(a: Finding, b: Finding) -> Finding {
    Finding {
        place: a.place || b.place,
        camera: a.camera || b.camera,
        unsure: a.unsure || b.unsure,
    }
}

/// The older versions to look at, the latest first, and whether that is all of them. Nobody can
/// open one whose content is gone, and the same content says the same.
fn to_look_at(mut versions: Vec<Revision>, head: &Revision) -> (Vec<Revision>, bool) {
    versions.retain(|own| own.retained && !own.lost);
    versions.sort_by_key(|own| std::cmp::Reverse(own.id));
    // Unless it is gone, the current one was looked at already.
    let seen = (head.retained && !head.lost).then(|| head.digest.clone());
    let mut known: BTreeSet<Vec<u8>> = seen.into_iter().collect();
    versions.retain(|own| known.insert(own.digest.clone()));
    let mut bytes = 0;
    let fits = |own: &Revision| {
        bytes += own.length;
        bytes <= MOST_BYTES
    };
    let count = versions.len();
    let picked: Vec<Revision> = versions
        .into_iter()
        .take(MOST_VERSIONS)
        .take_while(fits)
        .collect();
    let whole = picked.len() == count;
    (picked, whole)
}

async fn throttle(state: &State, caller: &Caller) -> Result<()> {
    let mut db = state.pool().acquire().await?;
    let key = format!("files.tells:{}", caller.user);
    limit::take(&mut db, state.now(), &key, 30, 30).await
}

impl Act for api::GetTells {
    async fn act(self, state: &State, caller: &Caller) -> Result<Told> {
        throttle(state, caller).await?;
        let (log, actor) = (log(state).await?, actor(caller, 0));
        let file = self.file.as_str();
        // This says too whether the caller may read it.
        let head = log.head(&actor, file).await.map_err(from_log)?;
        let mut told = Told {
            revision: head.id,
            current: Finding::default(),
            older: Finding::default(),
        };
        let format = format(state, &self.file).await?;
        if !is_looked_at(format) {
            return Ok(told);
        }
        let _room = state.files().room(&caller.user).await?;
        // The current one for itself: the list begins with the oldest, and can be cut.
        if head.retained && !head.lost {
            let bytes = version(state, &actor, &self.file, head.id).await?;
            told.current = finding(format, outcome(bytes).await.0.as_ref());
        }
        let mut versions: Vec<Revision> = Vec::new();
        loop {
            let after = versions.last().map_or(0, |last| last.id);
            let more = log.history(&actor, file, after).await.map_err(from_log)?;
            if more.is_empty() {
                break;
            }
            versions.extend(more);
            if versions.len() > MOST_LISTED {
                told.older.unsure = true;
                break;
            }
        }
        let (picked, whole) = to_look_at(versions, &head);
        told.older.unsure |= !whole;
        for own in picked {
            let bytes = version(state, &actor, &self.file, own.id).await?;
            let found = finding(format, outcome(bytes).await.0.as_ref());
            told.older = both(told.older, found);
        }
        Ok(told)
    }
}

impl Act for api::CopyClean {
    async fn act(self, state: &State, caller: &Caller) -> Result<Saved> {
        throttle(state, caller).await?;
        let actor = author(state, caller, &self.once)?;
        let log = log(state).await?;
        // As for a copy from Drive: the save's own name says what was asked, so a repeat is
        // known also after the rules for cleaning have changed.
        let asked = (
            &caller.user,
            &self.once.save,
            (&self.file, self.revision),
            &self.name,
            &self.place,
            &self.people,
        );
        let digest = log
            .digests()
            .tag("copy-clean", &serde_json::to_vec(&asked)?);
        let save: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        let _turn = state.files().turn(format!("import:{}", self.copy)).await?;
        if let Some(done) = done(state, caller, &self.copy, &save).await? {
            return Ok(done);
        }
        if actor.epoch != self.once.epoch {
            return Err(from_log(aulora_files::Error::Expired));
        }
        let _room = state.files().room(&caller.user).await?;
        // Whoever can't read the original gets no further than this.
        let bytes = version(state, &actor, &self.file, self.revision).await?;
        let format = format(state, &self.file).await?;
        if !is_looked_at(format) {
            return Err(Error::invalid(NOT_LOOKED_AT));
        }
        let bytes = match outcome(bytes).await {
            (Some(Outcome::Clean(_)), bytes) => bytes,
            (Some(Outcome::Cleaned(plan)), bytes) => {
                let cleaned = plan.read(&mut Cursor::new(bytes), 0..plan.size());
                cleaned.map_err(|_| Error::invalid(NOT_CLEAN))?
            }
            _ => return Err(Error::invalid(NOT_CLEAN)),
        };
        let command = aulora_files::Create {
            file: self.copy.to_string(),
            save,
            epoch: self.once.epoch,
            name: self.name.trim().to_owned(),
            format: to_format(format),
            access: access(&caller.user, &self.place, &self.people),
        };
        // It asks too whether the caller may add files there.
        let made = log.create(&actor, command, &bytes).await;
        saved(made.map_err(from_log)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn what_nobody_can_look_at_never_counts_as_clean() {
        for odd in [&b""[..], b"no picture", b"\xff\xd8\xff\xe1\0"] {
            let (outcome, back) = outcome(odd.to_vec()).await;
            for format in [Format::Jpeg, Format::Film] {
                assert!(finding(format, outcome.as_ref()).unsure, "{odd:?}");
            }
            // An archive says nothing of the kind. A photo in there would.
            assert_eq!(
                finding(Format::Other, outcome.as_ref()).unsure,
                odd.starts_with(b"\xff\xd8"),
                "{odd:?}"
            );
            assert_eq!(back, odd);
        }
        for format in [Format::Png, Format::Film, Format::Sound, Format::Other] {
            assert!(finding(format, None).unsure, "{format:?}");
        }
    }

    fn revision(id: i64, digest: u8, length: i64) -> Revision {
        Revision {
            id,
            parents: vec![],
            author: "mira".into(),
            digest: vec![digest],
            length,
            created_at: id,
            retained: true,
            lost: false,
        }
    }

    #[test]
    fn versions_that_are_left_out_are_never_passed_over() {
        let head = revision(9, 1, 5);
        let ids = |(all, whole): (Vec<Revision>, bool)| {
            (all.iter().map(|own| own.id).collect::<Vec<_>>(), whole)
        };
        // The same content once, not that of the current one, and nothing that is gone.
        let gone = Revision {
            retained: false,
            ..revision(4, 4, 5)
        };
        let all = vec![
            revision(1, 2, 5),
            revision(2, 1, 5),
            revision(3, 2, 5),
            gone,
        ];
        assert_eq!(ids(to_look_at(all, &head)), (vec![3], true));
        // If the content of the current one is lost, nobody has looked at the same one yet.
        let lost = Revision {
            lost: true,
            ..revision(9, 1, 5)
        };
        assert_eq!(
            ids(to_look_at(vec![revision(2, 1, 5)], &lost)),
            (vec![2], true)
        );
        // Too large together, or too many: the latest are looked at, and it says that some aren't.
        let large = vec![revision(1, 2, 5), revision(2, 3, MOST_BYTES)];
        assert_eq!(ids(to_look_at(large, &head)), (vec![2], false));
        let many = (0..=MOST_VERSIONS as i64).map(|id| Revision {
            digest: id.to_be_bytes().to_vec(),
            ..revision(id, 0, 1)
        });
        let (picked, whole) = to_look_at(many.collect(), &head);
        assert_eq!(
            (picked.len(), picked[0].id, whole),
            (MOST_VERSIONS, 100, false)
        );
    }

    #[test]
    fn several_versions_say_what_any_of_them_says() {
        let place = Finding {
            place: true,
            ..Finding::default()
        };
        let all = both(place, finding(Format::Png, None));
        assert!(all.place && all.unsure && !all.camera);
        assert!(both(Finding::default(), Finding::default()).is_empty());
    }
}
