//! The Board of the desktop app: every board of a workspace, one board with its columns, one
//! card, and the settings of a board. What happens on them is decided in `aulora-boards`,
//! which the phones use too. See the README.

mod board;
mod card;
mod desk;
mod home;
mod model;
mod page;
mod people;
mod settings;
mod talk;
#[cfg(test)]
mod tests;

use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

use aulora_api::Id;
use aulora_ui_gpui::features::{Feature, Host, Manifest, Screen};
use aulora_workspace::Route;
use gpui::{App, AppContext as _, Entity, SharedString};

pub use self::model::{Disk, Model, Said, Save, Saving};
use self::page::{Page, PageScreen, Target};

/// The models of all accounts that someone has looked at, by the server's ID. They stay when
/// the last tab closes, because a move or a file can still be on its way.
type Models = Rc<RefCell<HashMap<String, Entity<Model>>>>;

/// Register it once, before the first window opens.
pub struct BoardFeature {
    disk: Arc<dyn Disk>,
    models: Models,
}

impl BoardFeature {
    pub fn new(disk: impl Disk) -> Self {
        Self {
            disk: Arc::new(disk),
            models: Rc::default(),
        }
    }
}

/// The page with every board.
pub fn home() -> Option<Route> {
    Route::home("board").ok()
}

fn route(kind: &str, id: &Id) -> Option<Route> {
    Route::object("board", kind, id.as_str()).ok()
}

impl Feature for BoardFeature {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "board",
            name: "Board",
            glyph: "board",
        }
    }

    fn title(&self, route: &Route) -> Option<SharedString> {
        match route.kind() {
            None => Some("Boards".into()),
            Some("board") => Some("Board".into()),
            Some("card") => Some("Card".into()),
            Some("settings") => Some("Board settings".into()),
            Some(_) => None,
        }
    }

    /// The boards that are known already. Looking for them here would connect every server.
    fn destinations(&self, server: &str, cx: &App) -> Vec<(SharedString, Route)> {
        let models = self.models.borrow();
        let boards = models
            .get(server)
            .and_then(|model| model.read(cx).boards(cx));
        let boards = boards.into_iter().flat_map(aulora_boards::Boards::list);
        let boards = boards.filter(|board| !board.archived && !board.name.is_empty());
        boards
            .filter_map(|board| Some((board.name.clone().into(), route("board", &board.id)?)))
            .collect()
    }

    fn open(&self, route: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        let id = route.id().and_then(Id::new);
        let target = match (route.kind(), id) {
            (Some("board"), Some(id)) => Target::Board(id),
            (Some("card"), Some(id)) => Target::Card(id),
            (Some("settings"), Some(id)) => Target::Settings(id),
            _ => Target::Home,
        };
        let (disk, models) = (self.disk.clone(), self.models.clone());
        let page = cx.new(|cx| Page::new(host, target, disk, models, cx));
        Rc::new(PageScreen(page))
    }
}
