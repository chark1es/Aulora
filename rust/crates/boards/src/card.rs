//! One open card: everything on it, its comments, and what someone writes there.

use std::collections::BTreeMap;

use aulora_api::{
    Id,
    attachments::Attachment,
    board::{Activity, Card, CardSnapshot, Comment},
};
use aulora_api_client::Again;
use aulora_client_board::Detail;
use serde::{Deserialize, Serialize};

use crate::{Form, Fresh, Spot, cabinet::KeptCard, forms::Forms};

/// How long after a change the card is written down.
const PAUSE: u64 = 2000;

/// What is known of a file on a card. To open it, load it by its ID where the files of
/// messages come from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileInfo {
    pub id: Id,
    /// Nothing if it was stored without one, or can't be opened any more.
    pub name: Option<String>,
    pub mime: Option<String>,
    pub size: u64,
    pub uploader: Id,
    pub at: i64,
    /// There is a small picture of it.
    pub has_preview: bool,
}

impl From<Attachment> for FileInfo {
    fn from(file: Attachment) -> Self {
        Self {
            id: file.id,
            name: file.name,
            mime: file.mime,
            size: file.size,
            uploader: file.uploader,
            at: file.created_at,
            has_preview: file.thumbnail_url.is_some(),
        }
    }
}

/// A comment that isn't on the server yet. Show it above the others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewComment {
    /// Names it until the app ends, for [`Boards::send_again`](crate::Boards::send_again) and
    /// [`Boards::give_up`](crate::Boards::give_up).
    pub number: u64,
    pub text: String,
    /// Why the server didn't take it. Nothing while it is on its way.
    pub problem: Option<String>,
}

/// One card, for all views that show it.
#[derive(Debug)]
pub struct Sheet {
    pub(crate) id: Id,
    /// Known once the card is here, or from whoever opened it.
    pub(crate) board: Option<Id>,
    pub(crate) holds: u32,
    pub(crate) fresh: Fresh,
    /// When to ask for it again, if it is gone.
    pub(crate) again: Again,
    /// The last event that is in here. The same one can come twice.
    pub(crate) seq: i64,
    pub(crate) detail: Option<Detail>,
    /// With what is on its way.
    shown: Option<Card>,
    /// Only a part of the comments is kept on this device, and the server hasn't said more.
    pub(crate) cut: bool,
    pub(crate) forms: Forms<Spot>,
    pub(crate) coming: Vec<NewComment>,
    /// Asking for older comments.
    pub(crate) loading: bool,
    /// Nothing for a file that is gone, or not for this person.
    pub(crate) files: BTreeMap<Id, Option<FileInfo>>,
    /// Why nobody knows what the other files are. They are asked for again.
    pub(crate) unknown: Option<String>,
    /// When, and how often that has failed.
    pub(crate) files_at: Option<u64>,
    pub(crate) files_tries: u32,
    /// The store has said what it has.
    pub(crate) loaded: bool,
    /// It hasn't yet said whether it has the card, or on which board that is.
    pub(crate) reads: bool,
    /// When to write it down.
    pub(crate) due: Option<u64>,
}

impl Sheet {
    pub(crate) fn new(id: Id) -> Self {
        Self {
            id,
            board: None,
            holds: 0,
            fresh: Fresh::Loading,
            again: Again::default(),
            seq: 0,
            detail: None,
            shown: None,
            cut: false,
            forms: Forms::default(),
            coming: vec![],
            loading: false,
            files: BTreeMap::new(),
            unknown: None,
            files_at: None,
            files_tries: 0,
            loaded: false,
            reads: true,
            due: None,
        }
    }

    pub fn id(&self) -> &Id {
        &self.id
    }

    pub fn board(&self) -> Option<&Id> {
        self.board.as_ref()
    }

    pub fn fresh(&self) -> &Fresh {
        &self.fresh
    }

    /// The device is still looking whether it has the card, as in
    /// [`Open::is_reading`](crate::Open::is_reading).
    pub fn is_reading(&self) -> bool {
        self.reads
    }

    /// The card to show, with every change that isn't answered yet. Nothing until it is
    /// here, and once it is gone.
    pub fn card(&self) -> Option<&Card> {
        self.shown.as_ref()
    }

    /// Newest first.
    pub fn comments(&self) -> &[Comment] {
        self.detail
            .as_ref()
            .map(Detail::comments)
            .unwrap_or_default()
    }

    /// One's own comments that aren't on the server yet, in their order.
    pub fn coming(&self) -> &[NewComment] {
        &self.coming
    }

    /// Whether there are older comments than those. Then offer to load them.
    pub fn has_older(&self) -> bool {
        self.cut
            || self
                .detail
                .as_ref()
                .is_some_and(|detail| detail.older().is_some())
    }

    pub fn is_loading_older(&self) -> bool {
        self.loading
    }

    /// Newest first.
    pub fn activity(&self) -> &[Activity] {
        self.detail
            .as_ref()
            .map(Detail::activity)
            .unwrap_or_default()
    }

    /// What is known of a file of this card. `Some(None)` if it is gone.
    pub fn file(&self, file: &Id) -> Option<Option<&FileInfo>> {
        self.files.get(file).map(Option::as_ref)
    }

    /// Why [`Self::file`] knows nothing about a file. It is asked for again after a while, or
    /// with [`Boards::look_again`](crate::Boards::look_again). Without a reason it is on its way.
    pub fn file_problem(&self) -> Option<&str> {
        self.unknown.as_deref()
    }

    /// What someone writes in this place.
    pub fn form(&self, spot: &Spot) -> Option<&Form> {
        self.forms.get(spot)
    }

    /// The text to show in a field: what someone writes there, or else what is saved.
    pub fn text(&self, spot: &Spot) -> &str {
        match self.forms.get(spot) {
            Some(form) => &form.writing.text,
            None => self.saved(spot).unwrap_or_default(),
        }
    }

    /// What the server has in this place. Nothing if the place is gone.
    pub fn saved(&self, spot: &Spot) -> Option<&str> {
        let detail = self.detail.as_ref()?;
        let card = detail.held();
        match spot {
            Spot::Title => Some(&card.summary.title),
            Spot::Notes => Some(&card.notes),
            Spot::Comment | Spot::NewItem => Some(""),
            Spot::EditComment(id) => {
                let own = detail.comments().iter().find(|own| own.id == *id)?;
                own.body.as_deref()
            }
            Spot::Item(id) => {
                let own = card.checklist.iter().find(|own| own.id == *id)?;
                Some(&own.text)
            }
        }
    }

    /// Whether the place of a text is gone from the card. A comment that isn't here can also be
    /// an older one.
    pub(crate) fn is_stray(&self, spot: &Spot) -> bool {
        let Some(detail) = &self.detail else {
            return false;
        };
        let is_known = match spot {
            Spot::EditComment(comment) => detail.has_lost(comment) || !self.has_older(),
            _ => true,
        };
        is_known && self.saved(spot).is_none()
    }

    pub(crate) fn replace(&mut self, snapshot: CardSnapshot) {
        match &mut self.detail {
            Some(detail) => detail.replace(snapshot),
            None => self.detail = Some(Detail::new(snapshot)),
        }
        self.cut = false;
        self.redraw();
    }

    pub(crate) fn redraw(&mut self) {
        self.shown = self.detail.as_ref().map(Detail::card);
    }

    /// What its files are is asked for at once, if that didn't work before.
    pub(crate) fn ask_again(&mut self, now: u64) {
        if self.unknown.is_some() {
            (self.files_at, self.files_tries) = (Some(now), 0);
        }
    }

    /// It is written down soon.
    pub(crate) fn touch(&mut self, now: u64) {
        self.redraw();
        self.due.get_or_insert(now + PAUSE);
    }

    /// Somebody has written here before the store has said what it has of this card. Until then
    /// nothing of it can be written down, so it must not go.
    pub(crate) fn waits_for_store(&self) -> bool {
        !self.loaded && !self.fresh.is_gone() && self.forms.has_unsaved()
    }

    /// What was written over something that has another text now, or that is gone.
    pub(crate) fn meet(&mut self, now: u64) {
        let is_fresh = self.fresh == Fresh::Now;
        if let Some(detail) = &self.detail {
            let lines = &detail.held().checklist;
            let is_there = |id: &str| lines.iter().any(|own| own.id == id);
            self.forms.meet_new(&Spot::NewItem, is_there, is_fresh, now);
        }
        let spots: Vec<Spot> = self.forms.iter().map(|(spot, _)| spot.clone()).collect();
        for spot in spots {
            let Some(theirs) = self.saved(&spot).map(str::to_owned) else {
                continue;
            };
            self.forms.meet(&spot, &theirs, is_fresh, now);
        }
    }

    pub(crate) fn kept(&self, at: i64) -> Option<Box<KeptCard>> {
        let detail = self.detail.as_ref()?;
        let files = self.files.values().flatten().cloned().collect();
        Some(Box::new(KeptCard {
            card: detail.held().clone(),
            comments: detail.comments().to_vec(),
            older: self.has_older(),
            activity: detail.activity().to_vec(),
            files,
            at,
        }))
    }
}
