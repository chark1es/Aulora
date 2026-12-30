//! One open card: its stream, and what someone changes on it.
use crate::{may_see, model::Open};
use aulora_api::{
    Code, Id,
    board::{Activity, Card, CardSnapshot, CardSummary, CommentChange, Comments, GetCard},
    read,
};
use aulora_client_board::{Change, Detail, Next, Rights};
use aulora_web_client::StreamUpdate;
use aulora_web_shell::{Draft, follow_stream};
use futures_channel::oneshot;
use leptos::{prelude::*, task::spawn_local};

/// How often others may be quicker before someone is told so.
const TRIES: usize = 5;

const GONE: &str = "This card isn't here any more.";

/// Why a change wasn't saved.
pub enum Unsaved {
    /// Somebody else changed the same thing meanwhile. It shows theirs now.
    Contested,
    /// In the server's words.
    Refused(String),
}

/// It lives as long as its view.
#[derive(Clone, Copy)]
pub struct Whole {
    pub open: Open,
    pub id: StoredValue<Id>,
    detail: RwSignal<Option<Detail>>,
    /// With what is on its way.
    pub card: Memo<Option<Card>>,
    /// Deleted, or not for this person any more.
    pub gone: RwSignal<bool>,
    /// Over once the last change has its answer.
    last: StoredValue<Option<oneshot::Receiver<()>>, LocalStorage>,
}

/// Also where the drafts of its cards are kept. They go when access to the board ends.
pub fn board_stream(board: &Id) -> String {
    format!("board:{board}")
}

impl Whole {
    pub fn new(open: Open, id: Id) -> Self {
        let detail = RwSignal::new(None::<Detail>);
        let stream = format!("card:{id}");
        let whole = Self {
            open,
            id: StoredValue::new(id),
            detail,
            card: Memo::new(move |_| detail.with(|detail| detail.as_ref().map(Detail::card))),
            gone: RwSignal::new(false),
            last: StoredValue::new_local(None),
        };
        follow_stream(open.shell, stream, may_see, move |update| {
            whole.hear(update);
        });
        whole
    }

    fn hear(&self, update: &StreamUpdate) {
        // A listener can be called once more after its view is gone.
        if self.detail.is_disposed() {
            return;
        }
        match update {
            StreamUpdate::Snapshot { data, .. } => {
                let Some(found) = read::<CardSnapshot>(data) else {
                    return;
                };
                self.detail.update(|detail| match detail {
                    Some(detail) => detail.replace(found),
                    None => *detail = Some(Detail::new(found)),
                });
                if self.gone.get_untracked() {
                    self.gone.set(false);
                }
            }
            StreamUpdate::Event {
                kind,
                data: Some(data),
                ..
            } => match kind.as_str() {
                "card" => {
                    if let Some(card) = read::<Card>(data) {
                        self.update(|detail| detail.received(card));
                    }
                }
                "comment" => {
                    if let Some(change) = read::<CommentChange>(data) {
                        self.update(|detail| detail.comment_changed(change));
                    }
                }
                "activity" => {
                    if let Some(activity) = read::<Activity>(data) {
                        self.update(|detail| detail.happened(activity));
                    }
                }
                _ => {}
            },
            StreamUpdate::Closed(_) => {
                self.hand_back();
                self.gone.set(true);
                self.detail.set(None);
            }
            _ => {}
        }
    }

    /// Nobody can finish them, so whoever wrote them gets their words back. The board's own
    /// drafts go with the board.
    fn hand_back(&self) {
        let card = self.detail.with_untracked(|detail| {
            let card = detail.as_ref()?.held();
            Some((card.board.clone(), card.summary.id.clone()))
        });
        if let Some((board, id)) = card {
            let shell = self.open.shell;
            shell.hand_back(&board_stream(&board), &format!("{id}/"));
        }
    }

    /// What someone writes on this card, such as a "Comment on" it. `field` is the one with
    /// the words, if the draft is JSON. Call it in a view, once the card is here.
    pub fn draft(self, part: &str, what: &'static str, field: Option<&'static str>) -> Draft {
        let place = self.card.with_untracked(|card| {
            let card = card.as_ref()?;
            let slot = format!("{}/{part}", card.summary.id);
            Some((board_stream(&card.board), slot))
        });
        let (stream, slot) = place.unwrap_or_default();
        let name = Signal::derive(move || {
            let board = self.open.read(|live| live.board().name.clone())?;
            let title = self
                .card
                .with(|card| card.as_ref().map(|card| card.summary.title.clone()))?;
            Some(format!("{what} “{title}” on the board “{board}”"))
        });
        Draft::new(self.open.shell, stream, slot).named(name, field)
    }

    /// Does nothing without a card, or after its view is gone.
    fn update(&self, change: impl FnOnce(&mut Detail)) {
        self.detail.try_update(|detail| {
            if let Some(detail) = detail {
                change(detail);
            }
        });
    }

    /// Tracks the card and all that belongs to it.
    pub fn read<T>(&self, read: impl FnOnce(&Detail) -> T) -> Option<T> {
        self.detail.with(|detail| detail.as_ref().map(read))
    }

    /// Reads the card as the server has it, without what is on its way, and tracks that.
    pub fn held<T>(&self, read: impl FnOnce(&Card) -> Option<T>) -> Option<T> {
        self.detail.with(|detail| read(detail.as_ref()?.held()))
    }

    /// Asks the shared rules about this card. False while it isn't here.
    pub fn may(&self, ask: impl FnOnce(Rights<'_>, &CardSummary) -> bool) -> bool {
        self.card.with(|card| {
            card.as_ref()
                .is_some_and(|card| self.open.may(|rights| ask(rights, &card.summary)))
        })
    }

    pub fn may_edit(&self) -> bool {
        self.may(|rights, card| rights.edit(card).is_ok())
    }

    /// Shows the change at once, and saves it over whatever the card is by
    /// then. One goes after the other.
    pub async fn change(self, change: Change) -> Result<(), Unsaved> {
        let seen = self.card.try_get_untracked().flatten();
        let Some(seen) = seen else {
            return Err(Unsaved::Refused(GONE.into()));
        };
        let mut number = 0;
        self.update(|detail| number = detail.expect(change.clone()));
        let (done, over) = oneshot::channel::<()>();
        let before = self.last.try_update_value(|last| last.replace(over));
        if let Some(before) = before.flatten() {
            let _ = before.await;
        }
        let saved = self.save(&seen, &change).await;
        self.update(|detail| detail.settled(number));
        drop(done);
        saved
    }

    async fn save(&self, seen: &Card, change: &Change) -> Result<(), Unsaved> {
        let shell = self.open.shell;
        for _ in 0..TRIES {
            let now = self
                .detail
                .try_with_untracked(|detail| detail.as_ref().map(|detail| detail.held().clone()));
            let Some(now) = now.flatten() else {
                return Err(Unsaved::Refused(GONE.into()));
            };
            let command = match change.over(seen, &now) {
                Next::Send(command) => *command,
                Next::Nothing => return Ok(()),
                Next::Contested => return Err(Unsaved::Contested),
            };
            let failure = match shell.live().run(&command).await {
                Ok(revision) => {
                    self.update(|detail| detail.saved(&command, revision));
                    return Ok(());
                }
                Err(failure) => failure,
            };
            if failure.code != Code::Conflict {
                return Err(Unsaved::Refused(failure.message));
            }
            let question = GetCard {
                card: command.card.clone(),
            };
            match shell.http().ask(&question).await {
                // The conflict is about something else, such as a label that
                // the board doesn't have any more.
                Ok(found) if found.summary.revision == command.revision => {
                    return Err(Unsaved::Refused(failure.message));
                }
                Ok(found) => self.update(|detail| detail.received(found)),
                Err(failure) => return Err(Unsaved::Refused(failure.message)),
            }
        }
        Err(Unsaved::Refused(
            "Others are changing this card right now. Try again.".into(),
        ))
    }

    /// For a click, where nothing that was typed can get lost.
    pub fn apply(self, change: Change) {
        spawn_local(async move {
            if let Err(why) = self.tried(change).await {
                self.open.shell.tell(why);
            }
        });
    }

    /// The same for whoever has something to do after that. An error is why it isn't saved.
    pub async fn tried(self, change: Change) -> Result<(), String> {
        self.change(change).await.map_err(|unsaved| match unsaved {
            Unsaved::Contested => {
                "Someone else changed this at the same moment. The card shows theirs.".into()
            }
            Unsaved::Refused(why) => why,
        })
    }

    pub fn has_older(&self) -> bool {
        self.read(|detail| detail.older().is_some()) == Some(true)
    }

    pub fn load_older(self) {
        let before = self
            .detail
            .with_untracked(|detail| detail.as_ref()?.older().cloned());
        let Some(before) = before else { return };
        let card = self.id.get_value();
        spawn_local(async move {
            let question = Comments {
                card,
                before: Some(before.clone()),
            };
            match self.open.shell.http().ask(&question).await {
                Ok(page) => self.update(|detail| {
                    // A second click asks for the same page.
                    if detail.older() == Some(&before) {
                        detail.add_older(page);
                    }
                }),
                Err(failure) => self.open.shell.tell(failure.message),
            }
        });
    }
}
