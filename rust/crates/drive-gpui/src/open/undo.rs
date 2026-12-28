//! Taking back one's own last change of an Office file or a table, and making it again.

use aulora_api::documents::Content;
use aulora_client_files::steps::Go;
use aulora_drive::Drive;
use aulora_ui_gpui::kit;
use gpui::{Context, Div, KeyDownEvent, Stateful, Window, div, prelude::*};

use super::FileView;
use crate::paper::Shows as _;

const THEIRS: &str = "Somebody else has changed this file since your last change. Going back would take away what they did \
                      as well. The version from before can go beside the current one, and you decide between the two.";

impl FileView {
    /// A text has its own way back, in its field. Marks and pictures have theirs.
    fn has_steps(&self) -> bool {
        let held = self.paper.held.as_ref().filter(|_| self.looking.is_none());
        held.is_some_and(|held| {
            matches!(
                held.content,
                Content::Word(_) | Content::Workbook(_) | Content::Deck(_) | Content::Grid(_)
            )
        })
    }

    fn can_go(&self, go: Go, cx: &Context<Self>) -> bool {
        let online = self.files.read(cx).drive(cx).is_some_and(Drive::is_online);
        let way = self.sheet(cx).and_then(|sheet| sheet.way(go));
        online && self.has_steps() && way.is_some()
    }

    fn go(&mut self, go: Go, cx: &mut Context<Self>) {
        if !self.can_go(go, cx) || self.is_busy(cx) {
            return;
        }
        let way = self.sheet(cx).and_then(|sheet| sheet.way(go));
        if way.is_some_and(|way| way.beside) {
            self.asks_back = true;
            cx.notify();
        } else {
            self.step(go, false, cx);
        }
    }

    fn step(&mut self, go: Go, beside: bool, cx: &mut Context<Self>) {
        self.asks_back = false;
        let id = self.id.clone();
        self.act(cx, move |drive, now| {
            let begun = drive.step(&id, go, beside, now);
            begun.unwrap_or_else(|| (0, drive.tick(now)))
        });
        cx.notify();
    }

    pub(super) fn undo_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let (key, mods) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        let main = if cfg!(target_os = "macos") {
            mods.platform && !mods.control
        } else {
            mods.control && !mods.platform
        };
        if !main || mods.alt || !self.has_steps() {
            return false;
        }
        let go = match (key, mods.shift) {
            ("z", false) => Go::Back,
            ("z", true) => Go::Forth,
            ("y", false) if !cfg!(target_os = "macos") => Go::Forth,
            _ => return false,
        };
        if !event.is_held {
            self.go(go, cx);
        }
        true
    }

    pub(super) fn undo_buttons(&self, cx: &Context<Self>) -> Vec<Stateful<Div>> {
        if !self.has_steps() {
            return vec![];
        }
        [
            ("undo-step", "Undo", Go::Back),
            ("redo-step", "Redo", Go::Forth),
        ]
        .map(|(name, words, go)| {
            self.button(name, words, self.can_go(go, cx), cx, move |this, cx| {
                this.go(go, cx);
            })
        })
        .into()
    }

    /// Nothing that somebody else has written goes without a question.
    pub(super) fn undo_question(&self, cx: &Context<Self>) -> Option<Div> {
        if !self.asks_back {
            return None;
        }
        let colors = self.host.colors(cx);
        let beside = self.can_go(Go::Back, cx);
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap_2()
                .px_6()
                .py_3()
                .child(kit::status(colors, self.id("back-asks"), THEIRS, true))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(self.button(
                            "back-beside",
                            "Put it beside the current one",
                            beside,
                            cx,
                            |this, cx| this.step(Go::Back, true, cx),
                        ))
                        .child(self.button("back-leave", "Leave it", true, cx, |this, cx| {
                            this.asks_back = false;
                            cx.notify();
                        })),
                ),
        )
    }
}
