//! What is on each page.

mod account;
mod approve;
mod bots;
mod people;
mod server;
mod transcripts;
mod workspace;

use aulora_account::Account;
use aulora_api::Id;
use aulora_settings::{May, Page, Rights, Why};
use gpui::App;

pub(crate) use self::{
    approve::Compared, server::save_mail, transcripts::save as save_transcripts,
};
use crate::{form::Form, view::View};

pub(crate) fn draw(view: &mut View, page: &Page, form: &mut Form) {
    match page {
        Page::Profile => account::profile(view, form),
        Page::Security => account::security(view, form),
        Page::Devices => account::devices(view, form),
        Page::Workspace => workspace::workspace(view, form),
        Page::Channels => workspace::channels(view, form),
        Page::Channel(id) => workspace::channel(view, id, form),
        Page::Category(id) => workspace::category(view, id, form),
        Page::Roles => people::roles(view, form),
        Page::Role(id) => people::role(view, id, form),
        Page::People => people::people(view, form),
        Page::Person(id) => people::person(view, id, form),
        Page::Invites => people::invites(view, form),
        Page::Bans => people::bans(view, form),
        Page::Audit => people::audit(view, form),
        Page::Webhooks => bots::webhooks(view, form),
        Page::Bots => bots::bots(view, form),
        Page::Bot(id) => bots::bot(view, id, form),
        Page::Revision(bot, revision) => approve::revision(view, bot, *revision, form),
        Page::BotTokens => bots::tokens(view, form),
        Page::Transcripts => transcripts::transcripts(view, form),
        Page::Overview => server::overview(view, form),
        Page::Storage => server::storage(view, form),
        Page::Variables => server::variables(view, form),
        Page::SignIn => server::sign_in(view, form),
        Page::Mail => server::mail(view, form),
        Page::Backups => server::backups(view, form),
        Page::Updates => server::updates(view, form),
        Page::License => server::license(view, form),
    }
}

/// Asks what this person may do, or whatever else depends on their workspace.
fn about<R>(view: &View, cx: &App, ask: impl FnOnce(&Account, &Rights) -> R) -> Result<R, Why> {
    let model = view.model.as_ref().ok_or(Why::Unknown)?.read(cx);
    let account = model.access.workspace(cx).ok_or(Why::NotMember)?;
    let now = model.access.now(cx);
    let rights = model.settings.rights(account, now)?;
    Ok(ask(account, &rights))
}

fn may(view: &View, cx: &App, ask: impl FnOnce(&Rights) -> May) -> May {
    about(view, cx, |_, rights| ask(rights))?
}

fn called(view: &View, person: &Id, cx: &App) -> String {
    let model = view.model.as_ref();
    model.map_or("…".into(), |model| model.read(cx).called(person, cx))
}
