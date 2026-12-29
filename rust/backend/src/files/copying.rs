//! New files that are made of one version of another, with something changed. A client has either
//! asked before others can read a picture, or wants the marks of a PDF drawn into its pages.
use super::{
    act::{Act, author, editor, refused, saved, version, work},
    format_of, from_log,
    host::access,
    log,
    picked::done,
    rights,
    tells::throttle,
    to_format,
};
use crate::{Caller, Error, Result, State};
use aulora_api::{
    Id,
    files::{self as api, FilePlace, Format, Once, Person, Saved},
};

const NO_PDF: &str = "Only a PDF has marks that can be drawn into its pages.";

/// The caller may read the file.
pub(super) async fn format(state: &State, file: &Id) -> Result<Format> {
    let format: Option<String> = sqlx::query_scalar("SELECT format FROM files WHERE id = $1")
        .bind(file.as_str())
        .fetch_optional(state.pool())
        .await?;
    format_of(&format.ok_or_else(Error::not_found)?)
}

/// Which version becomes which new file.
pub(super) struct Copying<'a> {
    /// What is done to it, so that two kinds of copies are never taken for one.
    pub kind: &'static str,
    pub file: &'a Id,
    pub revision: i64,
    pub copy: &'a Id,
    pub once: &'a Once,
    pub name: &'a str,
    pub place: &'a FilePlace,
    /// Who had the original when somebody chose these. Nothing if the copy is for nobody else.
    pub seen: Option<&'a [Person]>,
    pub people: &'a [Person],
}

impl Copying<'_> {
    /// Makes it once, however often somebody asks. `change` gives the bytes of the new file.
    pub async fn make<F>(
        &self,
        state: &State,
        caller: &Caller,
        change: impl FnOnce(Format, Vec<u8>) -> F,
    ) -> Result<Saved>
    where
        F: Future<Output = Result<Vec<u8>>>,
    {
        throttle(state, caller).await?;
        let actor = author(state, caller, self.once)?;
        let log = log(state).await?;
        // As for a copy from Drive: the save's own name says what was asked, so a repeat is
        // known also after the rules for the change are other ones.
        let asked = (
            &caller.user,
            &self.once.save,
            (self.file, self.revision),
            self.name,
            self.place,
            self.people,
        );
        let digest = log.digests().tag(self.kind, &serde_json::to_vec(&asked)?);
        let save: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        let _turn = state.files().turn(format!("import:{}", self.copy)).await?;
        if let Some(done) = done(state, caller, self.copy, &save).await? {
            return Ok(done);
        }
        if actor.epoch != self.once.epoch {
            return Err(from_log(aulora_files::Error::Expired));
        }
        let _room = state.files().room(&caller.user).await?;
        // Whoever can't read the original gets no further than this.
        let bytes = version(state, &actor, self.file, self.revision).await?;
        let format = format(state, self.file).await?;
        if let Some(seen) = self.seen {
            let mut db = state.pool().acquire().await?;
            rights::are_still(&mut db, self.file.as_str(), seen).await?;
        }
        let bytes = change(format, bytes).await?;
        let command = aulora_files::Create {
            file: self.copy.to_string(),
            save,
            epoch: self.once.epoch,
            name: self.name.trim().to_owned(),
            format: to_format(format),
            access: access(&caller.user, self.place, self.people),
        };
        // It asks too whether the caller may add files there.
        let made = log.create(&actor, command, &bytes).await;
        saved(made.map_err(from_log)?)
    }
}

impl Act for api::CopyDrawn {
    async fn act(self, state: &State, caller: &Caller) -> Result<Saved> {
        let copying = Copying {
            kind: "copy-drawn",
            file: &self.file,
            revision: self.revision,
            copy: &self.copy,
            once: &self.once,
            name: &self.name,
            place: &FilePlace::Private,
            seen: None,
            people: &[],
        };
        let file = &self.file;
        let draw = |format: Format, bytes: Vec<u8>| async move {
            if format != Format::Pdf {
                return Err(Error::invalid(NO_PDF));
            }
            let engine = editor(state, file).await?;
            let drawn = work(move || engine.editor.drawn(&bytes)).await?;
            drawn.map_err(refused)
        };
        copying.make(state, caller, draw).await
    }
}
