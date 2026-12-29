//! One open board: its stream, and what someone does with it.
use crate::card::board_stream;
use aulora_api::{
    Id,
    board::{Board, BoardSnapshot, CardChange, CardSummary, ColumnOrder, UpdateBoard},
    read,
};
use aulora_client_board::{Live, Rights, Slot, Step};
use aulora_web_client::{StreamUpdate, Subscription};
use aulora_web_identity::act;
use aulora_web_shell::{Part, Shell};
use aulora_web_workspace::workspace;
use leptos::{prelude::*, task::spawn_local};

/// It lives as long as its view.
#[derive(Clone, Copy)]
pub struct Open {
    pub shell: Shell,
    /// See `tools.rs`.
    pub tools: Part,
    live: RwSignal<Option<Live>>,
    /// Deleted, or not for this person any more.
    pub gone: RwSignal<bool>,
    /// The card that the focus goes to. Its column is drawn as far as there.
    pub near: RwSignal<Option<Id>>,
    /// The server can't serve it now, so it may be out of date.
    pub behind: RwSignal<bool>,
    subscription: StoredValue<Option<Subscription>, LocalStorage>,
}

impl Open {
    pub fn new(shell: Shell, id: &Id, tools: Part) -> Self {
        let open = Self {
            shell,
            tools,
            live: RwSignal::new(None),
            gone: RwSignal::new(false),
            near: RwSignal::new(None),
            behind: RwSignal::new(false),
            subscription: StoredValue::new_local(None),
        };
        let stream = board_stream(id);
        let subscription = shell
            .live()
            .subscribe(&stream, move |update| open.hear(update));
        open.subscription.set_value(Some(subscription));
        on_cleanup(move || {
            open.subscription.try_set_value(None);
        });
        open
    }

    fn hear(&self, update: &StreamUpdate) {
        // A listener can be called once more after its view is gone.
        if self.live.is_disposed() {
            return;
        }
        match update {
            StreamUpdate::Snapshot { head, data } => {
                let Some(found) = read::<BoardSnapshot>(data) else {
                    return;
                };
                self.live.update(|live| match live {
                    Some(live) => live.replace(found, *head),
                    None => *live = Some(Live::new(found, *head)),
                });
            }
            StreamUpdate::Event {
                seq,
                kind,
                data: Some(data),
            } => {
                let change = |change: &dyn Fn(&mut Live)| {
                    self.live.update(|live| {
                        if let Some(live) = live {
                            change(live);
                        }
                    });
                };
                match kind.as_str() {
                    "board" => {
                        if let Some(board) = read::<Board>(data) {
                            change(&|live| live.board_changed(board.clone()));
                        }
                    }
                    "card" => {
                        if let Some(card) = read::<CardChange>(data) {
                            change(&|live| live.card_changed(card.clone()));
                        }
                    }
                    "column" => {
                        if let Some(order) = read::<ColumnOrder>(data) {
                            change(&|live| live.column_changed(order.clone(), *seq));
                        }
                    }
                    _ => {}
                }
            }
            StreamUpdate::Delayed => self.behind.set(true),
            StreamUpdate::Ready => self.behind.set(false),
            StreamUpdate::Closed(_) => {
                self.gone.set(true);
                self.live.set(None);
            }
            _ => {}
        }
    }

    /// Reads the board. Tracks it. `None` until it is here.
    pub fn read<T>(&self, read: impl FnOnce(&Live) -> T) -> Option<T> {
        self.live.with(|live| live.as_ref().map(read))
    }

    pub fn card(&self, id: &Id) -> Option<CardSummary> {
        self.read(|live| live.card(id).cloned()).flatten()
    }

    /// Asks the shared rules. False without a board or a member.
    pub fn may(&self, ask: impl FnOnce(Rights<'_>) -> bool) -> bool {
        let Some(me) = workspace().me().get() else {
            return false;
        };
        let now = self.shell.live().server_time();
        self.read(|live| {
            ask(Rights {
                me: &me,
                board: live.board(),
                now,
            })
        })
        .unwrap_or(false)
    }

    pub fn step(&self, card: &Id, step: Step) {
        let to = self
            .live
            .with_untracked(|live| live.as_ref()?.step(card, step));
        if let Some(to) = to {
            self.go(card, to);
        }
    }

    /// Moves a card at once, tells the server, and takes it back if refused.
    pub fn go(&self, card: &Id, to: Slot) {
        let sent = self.live.try_update(|live| live.as_mut()?.go(card, to));
        let Some(sent) = sent.flatten() else { return };
        self.say_place(card);
        let open = *self;
        spawn_local(async move {
            let done = act(open.shell, &sent).await;
            open.live.try_update(|live| {
                if let Some(live) = live {
                    live.answered(&sent, done);
                }
            });
        });
    }

    /// Changes the settings over what they are now. `done` hears whether it
    /// worked. If not, the page says why.
    pub fn set(
        &self,
        fill: impl FnOnce(&Board, &mut UpdateBoard),
        done: impl FnOnce(bool) + 'static,
    ) {
        let command = self.live.with_untracked(|live| {
            let board = live.as_ref()?.board();
            let mut command = UpdateBoard {
                board: board.id.clone(),
                revision: board.revision,
                name: None,
                description: None,
                columns: None,
                labels: None,
            };
            fill(board, &mut command);
            Some(command)
        });
        let Some(command) = command else { return };
        let open = *self;
        spawn_local(async move {
            let revision = act(open.shell, &command).await;
            if let Some(revision) = revision {
                open.live.try_update(|live| {
                    if let Some(live) = live {
                        live.board_saved(&command, revision);
                    }
                });
            }
            done(revision.is_some());
        });
    }

    /// Dragging and keys show a move. A screen reader has to hear it.
    fn say_place(&self, id: &Id) {
        let said = self.live.with_untracked(|live| {
            let live = live.as_ref()?;
            live.board().columns.iter().find_map(|column| {
                let held = live.column(&column.id);
                let at = held.iter().position(|card| card.id == *id)?;
                Some(format!(
                    "{}: {}, {} of {}",
                    held[at].title,
                    column.name,
                    at + 1,
                    held.len()
                ))
            })
        });
        if let Some(said) = said {
            self.shell.say(said);
        }
    }
}
