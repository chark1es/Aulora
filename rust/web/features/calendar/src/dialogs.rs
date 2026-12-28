//! What comes with the first dialog: the details of an entry, the form for an event with what
//! someone left unsaved, and the choice of calendars.
use crate::{
    calendars::settings,
    details::{About, details},
    face::{Face, Wish},
    form::{Desk, dialog, kept},
};
use aulora_web_ui::Dialog;
use leptos::prelude::*;

/// Over the days, from the context that the page gives.
pub fn dialogs() -> AnyView {
    let Some(face) = use_context::<Face>() else {
        return ().into_any();
    };
    let desk = Desk::new(face);
    let about = About {
        chosen: RwSignal::new(None),
        open: RwSignal::new(false),
    };
    let calendars = RwSignal::new(false);
    Effect::new(move |_| {
        let Some(wish) = face.wish.get() else { return };
        face.wish.set(None);
        match wish {
            Wish::Entry(key) => {
                about.chosen.set(Some(key));
                about.open.set(true);
            }
            Wish::New(at) => desk.write(at),
            Wish::Calendars => calendars.set(true),
        }
    });
    view! {
        {kept(desk)}
        {details(face, desk, about)}
        {dialog(desk)}
        <Dialog open=calendars title="Calendars">
            {settings(face, calendars)}
        </Dialog>
    }
    .into_any()
}
