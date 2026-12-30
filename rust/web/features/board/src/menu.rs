//! The menu of a card on its board, and what the open card offers in the same
//! way.
use crate::model::Open;
use aulora_api::{
    Id,
    board::{ArchiveCard, DeleteCard},
};
use aulora_web_identity::run;
use aulora_web_shell::{Route, Shell};
use aulora_web_ui::{Icon, Menu, MenuItem, Question, icons};
use aulora_web_workspace::copy;
use leptos::{ev::MouseEvent, prelude::*};

pub fn share(shell: Shell, board: Id, card: Id) {
    let route = Route::Card { board, card };
    if let Ok(origin) = window().location().origin() {
        copy(shell, format!("{origin}{route}"));
    }
}

pub fn archive(shell: Shell, card: Id, archived: bool) {
    run(shell, ArchiveCard { card, archived }, |()| {});
}

/// Whoever has the card open goes back to its board. `revision` is the one that they saw when they
/// were asked.
pub fn delete(shell: Shell, board: Id, card: Id, revision: i64) {
    let revision = Some(revision);
    let from = shell.route().get_untracked();
    let is_open = matches!(&from, Some(Route::Card { card: open, .. }) if *open == card);
    run(shell, DeleteCard { card, revision }, move |()| {
        if is_open {
            shell.follow(from.as_ref(), &Route::Board(board));
        }
    });
}

/// `revision` is that of the card, as the person sees it.
#[component]
pub fn AskToDelete(
    open: RwSignal<bool>,
    revision: Callback<(), Option<i64>>,
    on_yes: Callback<Option<i64>>,
) -> impl IntoView {
    view! {
        <Question
            open
            about=revision
            title="Delete this card?"
            text="Its comments and files go with it. It can't be brought back."
            action="Delete the card"
            on_yes
        />
    }
}

/// One for the whole board. A right click on any card opens it.
#[derive(Clone, Copy)]
pub struct CardMenu {
    open: Open,
    board: StoredValue<Id>,
    menu: Menu,
    /// Opens the dialog that moves this card.
    moving: RwSignal<Option<Id>>,
    deleting: RwSignal<bool>,
    card: StoredValue<Option<Id>>,
}

impl CardMenu {
    pub fn new(open: Open, board: StoredValue<Id>, moving: RwSignal<Option<Id>>) -> Self {
        Self {
            open,
            board,
            menu: Menu::default(),
            moving,
            deleting: RwSignal::new(false),
            card: StoredValue::new(None),
        }
    }

    pub fn asked(&self, event: &MouseEvent) {
        let Some(tile) = Menu::asked(event, "[data-card]") else {
            return;
        };
        let id = tile.get_attribute("data-card").and_then(Id::new);
        let card = id.and_then(|id| untrack(|| self.open.card(&id)));
        let Some(card) = card else { return };
        self.card.set_value(Some(card.id.clone()));
        let own = *self;
        let item = |icon: Icon, name: &str, act: fn(Shell, Id, Id, CardMenu)| {
            let (shell, board, card) = (own.open.shell, own.board, card.id.clone());
            MenuItem::new(name, move || {
                act(shell, board.get_value(), card.clone(), own);
            })
            .icon(icon)
        };
        let arranges = untrack(|| self.open.may(|rights| rights.arrange().is_ok()));
        let manages = untrack(|| self.open.may(|rights| rights.manage().is_ok()));
        let mut items = vec![item(icons::RIGHT, "Open", |shell, board, card, _| {
            shell.go(&Route::Card { board, card });
        })];
        if arranges {
            items.push(item(icons::SWITCH, "Move", |_, _, card, own| {
                own.moving.set(Some(card))
            }));
        }
        items.push(item(icons::LINK, "Copy link", |shell, board, card, _| {
            share(shell, board, card);
        }));
        if arranges {
            items.push(item(icons::ARCHIVE, "Archive", |shell, _, card, _| {
                archive(shell, card, true);
            }));
        }
        if manages {
            let ask = item(icons::TRASH, "Delete", |_, _, _, own| {
                own.deleting.set(true)
            });
            items.push(ask.danger(true));
        }
        self.menu.open(event, &tile, card.title.clone(), items);
    }

    pub fn draw(self) -> AnyView {
        let shell = self.open.shell;
        let revision = Callback::new(move |()| {
            let card = self.card.get_value()?;
            Some(self.open.card(&card)?.revision)
        });
        let on_yes = Callback::new(move |revision: Option<i64>| {
            if let (Some(card), Some(revision)) = (self.card.get_value(), revision) {
                delete(shell, self.board.get_value(), card, revision);
            }
        });
        view! {
            {self.menu.draw()}
            <AskToDelete open=self.deleting revision on_yes />
        }
        .into_any()
    }
}
