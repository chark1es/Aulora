//! What a window shows while the app waits for the disk before it ends. Mostly that is over
//! before anybody could see it.
use async_channel::Sender;
use aulora_ui_gpui::{
    Shell,
    kit::{self, Kind},
};
use gpui::{App, Context, FocusHandle, Focusable, Render, WeakEntity, Window, div, prelude::*};

const TITLE: &str = "Saving";
const SLOW: &str = "Aulora is still saving what you wrote, or signing you out. It closes by itself once \
    that is done.";
const LATE: &str = "This computer’s disk doesn’t answer, so the last of what you wrote may not be \
    saved. Aulora still closes by itself once it is.";
const INSTALLING: &str =
    "Aulora closes for a moment and opens again. Your messages and drafts stay.";
pub const ANYWAY: &str = "Close without waiting";

/// Why nobody can do anything in the windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waits {
    /// The app ends in a moment. There is nothing to read yet.
    Held,
    /// The disk needs longer.
    Slow,
    /// It needs so long that somebody may want to give up.
    Late,
    /// The new version takes the place of this one.
    Installing,
}

pub struct Saving {
    shell: WeakEntity<Shell>,
    waits: Waits,
    /// Nothing if nobody can end this.
    gives_up: Option<Sender<()>>,
    focus: FocusHandle,
}

impl Saving {
    pub fn new(
        shell: WeakEntity<Shell>,
        waits: Waits,
        gives_up: Option<Sender<()>>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            shell,
            waits,
            gives_up,
            focus: cx.focus_handle().tab_stop(true),
        }
    }
}

impl Focusable for Saving {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Saving {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.shell.read_with(cx, |shell, _| shell.cover_colors());
        let colors = colors.unwrap_or(aulora_tokens::Scheme::Dark.palette());
        let (title, words) = match self.waits {
            Waits::Held => return kit::page("saving", TITLE).track_focus(&self.focus),
            Waits::Slow => (TITLE, SLOW),
            Waits::Late => (TITLE, LATE),
            Waits::Installing => ("Installing", INSTALLING),
        };
        let is_late = self.waits == Waits::Late;
        kit::page("saving", title).track_focus(&self.focus).child(
            kit::column()
                .child(kit::title("saving.title", title))
                .child(kit::status(colors, "saving.status", words, is_late))
                .when(is_late && self.gives_up.is_some(), |x| {
                    let anyway = kit::button(colors, "saving.anyway", ANYWAY, Kind::Other, true);
                    x.child(
                        div()
                            .flex()
                            .child(anyway.on_click(cx.listener(|this, _, _, _| {
                                // It fails only if the app ends already.
                                if let Some(gives_up) = &this.gives_up {
                                    let _ = gives_up.try_send(());
                                }
                            }))),
                    )
                }),
        )
    }
}
