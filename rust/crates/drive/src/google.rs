//! Google Drive as this person has it: whether it is connected, what they picked there, their
//! documents, and what the sync has to tell them. Connecting itself is the matter of the
//! connections, which open the browser and come back.

use aulora_api::{
    Failure, Id,
    connections::{Connection, Connections, Disconnect, Service, State},
    files::{
        AddGoogle, AffectedLink, CopyGoogle, DriveHistory, FilePlace, Format, GetDriveHistory,
        GetGoogleFiles, GetNotices, GetPicked, GetTerms, GoogleFile, Import, Link, Notice, Once,
        Person, Picked, PreviewDisconnect, RefreshCopy, RemoveGoogle, Terms,
    },
};
use aulora_client_files::save::Work;

use crate::{
    Fresh, Now, Say,
    hub::{Acted, Asked, Hub, NO_CHANCE, OFFLINE},
    words::refusal,
};

const NO_TERMS: &str = "Read first what linking a file means.";
const NO_HISTORY: &str = "Look first at how many versions Google Drive has of this file.";
const NOT_REVIEWED: &str = "Look first at the files that stop being the same.";

#[derive(Default)]
pub struct Google {
    views: u32,
    connection: Option<Connection>,
    files: Vec<GoogleFile>,
    fresh: Fresh,
    picks: Option<Vec<Picked>>,
    picking: bool,
    terms: Option<Terms>,
    /// Of the picked file that somebody may link, by Drive's ID. Nothing if Drive didn't say.
    history: Option<(String, Result<DriveHistory, String>)>,
    affected: Option<Vec<AffectedLink>>,
    notices: Vec<Notice>,
}

impl Google {
    /// Nothing until the server has said it.
    pub fn connection(&self) -> Option<&Connection> {
        self.connection.as_ref()
    }

    pub fn is_connected(&self) -> bool {
        let state = self.connection.as_ref().map(|it| it.state);
        state == Some(State::Active)
    }

    /// Google Docs, Sheets and Slides of this person. Nobody else sees them.
    pub fn files(&self) -> &[GoogleFile] {
        &self.files
    }

    pub fn fresh(&self) -> &Fresh {
        &self.fresh
    }

    /// What was picked in Google's picker, latest first. `None` while that is looked up.
    pub fn picks(&self) -> Option<&[Picked]> {
        self.picks.as_deref()
    }

    /// To be shown in full before a file is linked.
    pub fn terms(&self) -> Option<&Terms> {
        self.terms.as_ref()
    }

    /// What Drive's history of this picked file holds, once the server has asked, or why it can't
    /// say so. To be shown with the terms. Nothing is linked without it.
    pub fn history(&self, drive_file: &str) -> Option<Result<&DriveHistory, &str>> {
        let (own, history) = self.history.as_ref()?;
        (own == drive_file).then_some(history.as_ref().map_err(String::as_str))
    }

    /// Links that stop with the connection. Show them before somebody disconnects.
    pub fn affected(&self) -> Option<&[AffectedLink]> {
        self.affected.as_deref()
    }

    /// Newest first.
    pub fn notices(&self) -> &[Notice] {
        &self.notices
    }

    pub(crate) fn open(&mut self, hub: &mut Hub) {
        self.views += 1;
        if self.views == 1 {
            self.read(hub);
        }
    }

    pub(crate) fn close(&mut self) {
        self.views = self.views.saturating_sub(1);
        if self.views == 0 {
            (self.picks, self.affected) = (None, None);
        }
    }

    fn read(&mut self, hub: &mut Hub) {
        if hub.is_online() {
            hub.ask(Connections {}, Asked::Connections);
            hub.ask(GetGoogleFiles {}, Asked::GoogleFiles);
        }
    }

    pub(crate) fn online(&mut self, hub: &mut Hub) {
        // The list of entries depends on it, whatever is open.
        hub.ask(Connections {}, Asked::Connections);
        hub.ask(GetNotices {}, Asked::Notices);
        if self.views > 0 {
            hub.ask(GetGoogleFiles {}, Asked::GoogleFiles);
        }
    }

    pub(crate) fn offline(&mut self, hub: &mut Hub, now: Now) {
        self.fresh.ages(now.server);
        self.picking = false;
        hub.say(Say::Google);
    }

    /// An event of the person's own stream.
    pub(crate) fn event(&mut self, hub: &mut Hub, kind: &str) {
        match kind {
            "connection" => {
                self.affected = None;
                self.read(hub);
                if self.picks.is_some() {
                    self.pick(hub);
                }
            }
            "google_file" if self.views > 0 => {
                hub.ask(GetGoogleFiles {}, Asked::GoogleFiles);
            }
            "file_notice" => {
                hub.ask(GetNotices {}, Asked::Notices);
            }
            _ => {}
        }
    }

    pub(crate) fn connections(&mut self, hub: &mut Hub, answer: Result<Vec<Connection>, Failure>) {
        if let Ok(all) = answer {
            let own = |it: &Connection| it.service == Service::GoogleDrive;
            self.connection = all.into_iter().find(own);
            hub.say(Say::Google);
        }
    }

    pub(crate) fn listed(&mut self, hub: &mut Hub, answer: Result<Vec<GoogleFile>, Failure>) {
        match answer {
            Ok(files) => (self.files, self.fresh) = (files, Fresh::Now),
            Err(why) if hub.is_online() => hub.tell(refusal(&why)),
            Err(_) => {}
        }
        hub.say(Say::Google);
    }

    /// Looks up what was picked. Do it after somebody comes back from the picker.
    pub(crate) fn pick(&mut self, hub: &mut Hub) {
        if !hub.is_online() {
            return hub.tell(OFFLINE);
        }
        if !std::mem::replace(&mut self.picking, true) {
            hub.send(GetPicked {}, Asked::Picked);
        }
    }

    pub(crate) fn picked(&mut self, hub: &mut Hub, answer: Result<Vec<Picked>, Failure>) {
        self.picking = false;
        match answer {
            Ok(picks) => self.picks = Some(picks),
            Err(why) => hub.tell(refusal(&why)),
        }
        hub.say(Say::Google);
    }

    pub(crate) fn ask_terms(&mut self, hub: &mut Hub) {
        hub.ask(GetTerms {}, Asked::Terms);
    }

    pub(crate) fn ask_history(&mut self, hub: &mut Hub, pick: &Picked) {
        self.history = None;
        let question = GetDriveHistory {
            connection: pick.connection.clone(),
            drive_file: pick.drive_file.clone(),
        };
        hub.send(question, Asked::DriveHistory(pick.drive_file.clone()));
    }

    pub(crate) fn said_history(
        &mut self,
        hub: &mut Hub,
        drive_file: String,
        answer: Result<DriveHistory, Failure>,
    ) {
        self.history = Some((drive_file, answer.map_err(|why| refusal(&why))));
        hub.say(Say::Google);
    }

    pub(crate) fn said_terms(&mut self, hub: &mut Hub, answer: Result<Terms, Failure>) {
        match answer {
            Ok(terms) => self.terms = Some(terms),
            Err(why) => hub.tell(refusal(&why)),
        }
        hub.say(Say::Google);
    }

    pub(crate) fn noticed(&mut self, hub: &mut Hub, answer: Result<Vec<Notice>, Failure>) {
        if let Ok(notices) = answer {
            self.notices = notices;
            hub.say(Say::Google);
        }
    }

    /// Which links stop if somebody disconnects.
    pub(crate) fn preview(&mut self, hub: &mut Hub) {
        self.affected = None;
        hub.ask(PreviewDisconnect {}, Asked::Affected);
    }

    pub(crate) fn previewed(&mut self, hub: &mut Hub, answer: Result<Vec<AffectedLink>, Failure>) {
        match answer {
            Ok(affected) => self.affected = Some(affected),
            Err(why) => hub.tell(refusal(&why)),
        }
        hub.say(Say::Google);
    }

    /// Only after [`Google::affected`] was shown: its links go along, so that the server knows
    /// what somebody has agreed to.
    pub(crate) fn disconnect(&mut self, hub: &mut Hub) -> Result<u64, String> {
        let affected = self.affected.as_ref().ok_or(NOT_REVIEWED)?;
        let reviewed = affected.iter().map(|it| it.link.to_string()).collect();
        let service = Service::GoogleDrive;
        Ok(hub.change(Disconnect { service, reviewed }, Acted::Disconnect))
    }

    /// A Google document of the picks comes into the person's own list.
    pub(crate) fn add(&mut self, hub: &mut Hub, pick: &Picked) -> u64 {
        let act = hub.number();
        let connection = pick.connection.clone();
        let drive_file = pick.drive_file.clone();
        let order = AddGoogle {
            connection,
            drive_file,
        };
        hub.send(order, Asked::AddGoogle(act));
        act
    }

    /// Keeps a picked file the same here and there. The person has read [`Google::terms`] and
    /// [`Google::history`].
    pub(crate) fn link(
        &mut self,
        hub: &mut Hub,
        pick: &Picked,
        place: FilePlace,
        people: Vec<Person>,
    ) -> Result<u64, String> {
        let terms = self.terms.as_ref().ok_or(NO_TERMS)?;
        if !matches!(self.history(&pick.drive_file), Some(Ok(_))) {
            return Err(NO_HISTORY.into());
        }
        let order = Link {
            connection: pick.connection.clone(),
            drive_file: pick.drive_file.clone(),
            file: hub.new_id().ok_or(NO_CHANCE)?,
            place,
            people,
            agreed: terms.id.clone(),
        };
        let act = hub.number();
        hub.send(order, Asked::Linked(act));
        Ok(act)
    }

    /// What came of either.
    pub(crate) fn came(&mut self, hub: &mut Hub, act: u64, answer: Result<(), Failure>) {
        // Other terms are in force by now, or the pick has ended.
        if answer.is_err() {
            self.terms = None;
        }
        let result = answer.map_err(|why| refusal(&why));
        hub.say(Say::Acted { act, result });
        self.read(hub);
        if self.picks.is_some() {
            self.pick(hub);
        }
    }

    pub(crate) fn remove(&mut self, hub: &mut Hub, google: &Id) -> u64 {
        let google = google.clone();
        hub.change(RemoveGoogle { google }, Acted::RemoveGoogle)
    }

    pub(crate) fn all_gone(&mut self, hub: &mut Hub) {
        let views = self.views;
        *self = Self {
            views,
            ..Self::default()
        };
        hub.say(Say::Google);
    }
}

/// One for the log of saves. Its epoch comes from the connection as it leaves.
pub(crate) fn once(hub: &Hub) -> Result<Once, String> {
    let save = hub.new_id().ok_or(NO_CHANCE)?;
    Ok(Once { save, epoch: 0 })
}

/// Copies a picked file into a new one here. Afterwards the two have nothing to do with each
/// other.
pub(crate) fn import(
    hub: &Hub,
    pick: &Picked,
    place: FilePlace,
    people: Vec<Person>,
) -> Result<Work, String> {
    Ok(Work::Import(Import {
        connection: pick.connection.clone(),
        drive_file: pick.drive_file.clone(),
        file: hub.new_id().ok_or(NO_CHANCE)?,
        once: once(hub)?,
        place,
        people,
    }))
}

/// Has Google write a document into a new file here.
pub(crate) fn copy(
    hub: &Hub,
    google: &Id,
    format: Format,
    place: FilePlace,
    people: Vec<Person>,
) -> Result<Work, String> {
    Ok(Work::CopyGoogle(CopyGoogle {
        google: google.clone(),
        format,
        file: hub.new_id().ok_or(NO_CHANCE)?,
        once: once(hub)?,
        place,
        people,
    }))
}

/// Fetches such a copy again.
pub(crate) fn refresh(hub: &Hub, file: &Id) -> Result<Work, String> {
    Ok(Work::RefreshCopy(RefreshCopy {
        file: file.clone(),
        once: once(hub)?,
    }))
}
