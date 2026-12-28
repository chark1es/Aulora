//! What files are called that another feature leads to, such as a card with a link.

use aulora_api::Id;
use aulora_client_files::words::clean;
use aulora_drive::Referred;
use aulora_feature::Access;
use gpui::{App, Context, Entity, Subscription};

use crate::model::{Files, files};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Name {
    /// Nobody has said yet, or there is no connection.
    Loading,
    Called(String),
    /// Deleted, or not for this person. Don't say which.
    Gone,
}

/// The files of one account, for whoever only wants to know their names.
pub struct Names(Entity<Files>);

impl Names {
    pub fn new(access: &Access, cx: &mut App) -> Self {
        Self(files(access, cx))
    }

    /// Asks for those that aren't known yet. Call it when links come into view, and again when
    /// [`observe`](Self::observe) speaks: after a new connection they are asked for once more.
    /// Never call it while drawing.
    pub fn need(&self, all: &[Id], cx: &mut App) {
        self.0.update(cx, |files, cx| {
            files.call(cx, |drive, now| drive.need(all, now));
        });
    }

    pub fn of(&self, file: &Id, cx: &App) -> Name {
        let drive = self.0.read(cx).drive(cx);
        match drive.and_then(|drive| drive.referred(file)) {
            Some(Referred::Here(file)) => {
                Name::Called(clean(file.name.as_deref().unwrap_or_default()))
            }
            Some(Referred::Gone) => Name::Gone,
            Some(Referred::Loading) | None => Name::Loading,
        }
    }

    /// Hears of every change, also of one that isn't about these files.
    pub fn observe<V: 'static>(
        &self,
        cx: &mut Context<V>,
        mut hears: impl FnMut(&mut V, &mut Context<V>) + 'static,
    ) -> Subscription {
        cx.observe(&self.0, move |this, _, cx| hears(this, cx))
    }
}
