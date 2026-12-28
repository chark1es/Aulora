//! Transcripts of calls: writing them, reading them, and their summaries. The
//! README has the rules, and what the program behind [`runtime`] has to do.
mod endpoint;
mod ingest;
mod library;
mod runtime;
mod service;
mod session;
mod settings;
mod stream;
mod summary;
mod voice;

pub(super) use endpoint::check as check_address;
pub(crate) use service::ask_transcriber;
pub use service::{TranscriberHealth, transcriber_health};
pub(super) use session::{arrived, block, call_ended, check_addon, departed};
pub(crate) use settings::summary_problem;
pub(super) use voice::{guest_is_out, guest_opts_out, guest_ticket};

use runtime::Runtime;

use crate::{
    Ctx, Job, Module, Result, Run, State,
    access::{self, Member, Permission, Scope},
};
use aulora_api::{Id, access::Addon, transcripts as api};
use axum::Router;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use std::time::Duration;

/// The stream of the newest transcripts. `transcript:<id>` follows one.
const LIBRARY: &str = "transcripts";

pub(super) fn add(module: Module) -> Module {
    module
        .stream::<stream::Newest>()
        .stream::<stream::Live>()
        .job::<session::Finish>()
        .job::<summary::Write>()
        .job::<service::Install>()
        .job::<Sweep>()
        .command::<api::StartTranscript>()
        .command::<api::StopTranscript>()
        .command::<api::OptOut>()
        .command::<api::RenameTranscript>()
        .command::<api::EditLine>()
        .command::<api::EditSummary>()
        .command::<api::Summarize>()
        .command::<api::DeleteTranscript>()
        .command::<api::InstallModel>()
        .query::<api::ListTranscripts>()
        .query::<api::GetTranscript>()
        .query::<api::ListLines>()
        .query::<api::SearchTranscripts>()
        .query::<api::ExportTranscript>()
        .query::<api::GetAudioTicket>()
        .query::<api::GetService>()
        .query::<api::GetTranscriptionSettings>()
}

pub(super) fn routes() -> Router<State> {
    service::routes().merge(settings::routes())
}

/// What a member may do with every transcript.
#[derive(Clone, Copy, Debug)]
struct Reader {
    reads: bool,
    manages: bool,
}

impl Reader {
    fn new(member: &Member) -> Self {
        Self {
            reads: member.has(Permission::ViewTranscripts),
            manages: member.has(Permission::ManageTranscription),
        }
    }
    /// As in 1.x, whoever started a transcript may correct it too.
    fn edits(self, user: &Id, started_by: &Id) -> bool {
        self.reads && (self.manages || user == started_by)
    }
}

/// For a view. Whoever may read transcripts reads all of them, as in 1.x,
/// whatever channel the call was in.
async fn reader(db: &mut PgConnection, user: &Id, now: i64) -> Result<Reader> {
    access::require_addon(db, Addon::Transcription).await?;
    let (view, workspace) = (Permission::ViewTranscripts, Scope::Workspace);
    let member = access::allowed(db, user, view, &workspace, now).await?;
    Ok(Reader::new(&member))
}

/// A member who isn't in a timeout, for what depends on more than a permission.
/// Keeps the answer true until the command commits.
async fn present(ctx: &mut Ctx) -> Result<Member> {
    let (user, now) = (ctx.user()?, ctx.now);
    let member = access::enter(ctx.db(), &user, &Scope::Workspace, now).await?;
    access::participates(&member, now)?;
    Ok(member)
}

/// The same inside a command, for someone who isn't in a timeout.
async fn writer(ctx: &mut Ctx) -> Result<Reader> {
    access::require_addon(ctx.db(), Addon::Transcription).await?;
    let reader = Reader::new(&present(ctx).await?);
    match reader.reads {
        true => Ok(reader),
        false => Err(crate::Error::denied()),
    }
}

/// Its state, title or summary changed, or it is gone.
fn changed(ctx: &mut Ctx, transcript: &Id) {
    ctx.emit(LIBRARY, "transcript", json!({"id": transcript}));
    ctx.emit(format!("transcript:{transcript}"), "transcript", json!({}));
}

fn service_changed(ctx: &mut Ctx) {
    ctx.emit(LIBRARY, "service", json!({}));
}

/// Finds what lost jobs left behind, and deletes what has been kept long enough.
#[derive(Serialize, Deserialize)]
struct Sweep {}

impl Job for Sweep {
    const KIND: &'static str = "transcripts.sweep";
    const EVERY: Option<Duration> = Some(Duration::from_secs(60));

    fn periodic() -> Option<Self> {
        Some(Self {})
    }

    async fn run(self, run: &Run) -> Result<()> {
        let state = &run.state;
        endpoint::complain(state.env());
        // One that fails must not stop the others, or keep this job from its turn.
        for result in [
            session::sweep(state).await,
            library::purge(state).await,
            summary::sweep(state).await,
            service::sweep(state).await,
        ] {
            if let Err(e) = result {
                drop(e.into_failure());
            }
        }
        Ok(())
    }
}
