//! The calendar: a day, a week, a month or a list, with the events at Google and the meetings
//! in Aulora. The rules are in `aulora-client-connections`, for every client. Everything at
//! Google is read and written by the server with the reader's own account.
#![cfg(target_family = "wasm")]
mod days;
mod details;
mod face;
mod form;
mod page;

use aulora_api::access::Addon;
use aulora_web_shell::{Feature, Place, Route, Shell, View};
use aulora_web_workspace::{for_members, workspace};
use leptos::prelude::*;

pub struct Calendar;

impl Feature for Calendar {
    fn name(&self) -> &'static str {
        "calendar"
    }
    fn label(&self) -> Option<&'static str> {
        Some("Calendar")
    }
    fn home(&self) -> Route {
        Route::Calendar
    }
}

impl View for Calendar {
    fn shown(&self, _: Shell) -> Signal<bool> {
        Signal::derive(|| has(Addon::Calendar))
    }

    fn view(&self, shell: Shell, place: Place) -> AnyView {
        for_members(shell, move || page::page(shell, place))
    }
}

/// Whether this workspace has it switched on. Tracks it.
fn has(addon: Addon) -> bool {
    let about = workspace().about();
    about.with(|about| {
        let about = about.as_ref();
        about.is_some_and(|about| about.addons.contains(&addon))
    })
}
