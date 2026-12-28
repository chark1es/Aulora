//! What a picture says beside what can be seen: where it was taken, when and with what. A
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
use std::{collections::BTreeSet, io::Cursor};

/// More versions, or more bytes in all, aren't looked at.
const MOST_VERSIONS: usize = 100;
const MOST_BYTES: i64 = 200 * 1024 * 1024;

const NOT_CLEAN: &str = "The place and camera data can't be removed from this file.";
const NO_PICTURE: &str = "Only pictures can be copied without place and camera data.";

/// Whether this kind of file is looked at.
fn is_picture(format: Format) -> bool {
    match format {
        Format::Png | Format::Jpeg | Format::Gif | Format::Webp => true,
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

fn finding(outcome: Option<&Outcome>) -> Finding {
    match outcome {
        Some(Outcome::Clean(_)) => Finding::default(),
        Some(Outcome::Cleaned(plan)) => {
            let tells = plan.tells();
            Finding {
                place: tells.place,
                camera: tells.camera,
                unsure: false,
            }
        }
        // It was stored as a picture, so one that nobody knows is no good sign.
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
        if !is_picture(format(state, &self.file).await?) {
            return Ok(told);
        }
        let mut versions = Vec::new();
        loop {
            let after = versions
                .last()
                .map_or(0, |last: &aulora_files::Revision| last.id);
            let more = log.history(&actor, file, after).await.map_err(from_log)?;
            let is_last = more.is_empty();
            versions.extend(more);
            if is_last || versions.len() > 10 * MOST_VERSIONS {
                break;
            }
        }
        // The current one first, and then the latest.
        versions.sort_by_key(|own| (own.id != head.id, std::cmp::Reverse(own.id)));
        let _room = state.files().room().await?;
        let (mut looked, mut read) = (BTreeSet::new(), 0);
        for own in versions {
            // Nobody can open one whose content is gone, and the same content says the same.
            if !own.retained || own.lost || !looked.insert(own.digest) {
                continue;
            }
            let is_head = own.id == head.id;
            read += own.length;
            let found = if looked.len() > MOST_VERSIONS || (read > MOST_BYTES && !is_head) {
                finding(None)
            } else {
                let bytes = version(state, &actor, &self.file, own.id).await?;
                finding(outcome(bytes).await.0.as_ref())
            };
            let part = if is_head {
                &mut told.current
            } else {
                &mut told.older
            };
            *part = both(*part, found);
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
        let _room = state.files().room().await?;
        // Whoever can't read the original gets no further than this.
        let bytes = version(state, &actor, &self.file, self.revision).await?;
        let format = format(state, &self.file).await?;
        if !is_picture(format) {
            return Err(Error::invalid(NO_PICTURE));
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
            assert!(finding(outcome.as_ref()).unsure, "{odd:?}");
            assert_eq!(back, odd);
        }
        assert!(finding(None).unsure);
    }

    #[test]
    fn several_versions_say_what_any_of_them_says() {
        let place = Finding {
            place: true,
            ..Finding::default()
        };
        let all = both(place, finding(None));
        assert!(all.place && all.unsure && !all.camera);
        assert!(both(Finding::default(), Finding::default()).is_empty());
    }
}
