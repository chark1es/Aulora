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
pub const ANYWAY: &str = "Close without waiting";

pub struct Saving {
    shell: WeakEntity<Shell>,
    /// It has taken so long that somebody may want to give up.
    late: bool,
    gives_up: Sender<()>,
    focus: FocusHandle,
}

impl Saving {
    pub fn new(
        shell: WeakEntity<Shell>,
        late: bool,
        gives_up: Sender<()>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            shell,
            late,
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
        let words = if self.late { LATE } else { SLOW };
        kit::page("saving", TITLE).track_focus(&self.focus).child(
            kit::column()
                .child(kit::title("saving.title", TITLE))
                .child(kit::status(colors, "saving.status", words, self.late))
                .when(self.late, |x| {
                    let anyway = kit::button(colors, "saving.anyway", ANYWAY, Kind::Other, true);
                    x.child(
                        div()
                            .flex()
                            .child(anyway.on_click(cx.listener(|this, _, _, _| {
                                // It fails only if the app ends already.
                                let _ = this.gives_up.try_send(());
                            }))),
                    )
                }),
        )
    }
}
