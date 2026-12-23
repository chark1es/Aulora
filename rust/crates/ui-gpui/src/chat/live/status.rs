//! The polite status region: arrival counts and the confirmations of the
//! reader's own acts.
use super::*;
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Batch {
    pending: HashSet<i64>,
    pub(super) spoken: String,
    timer: Option<Task<()>>,
    // A timer acts only while its generation is current, so a cancelled or
    // emptied batch can never speak early or consume a later batch.
    pub(super) generation: u64,
    /// A frame has drawn the current text. A confirmation stays until one
    /// has, so an arrival in the same frame cannot replace it unheard.
    pub(super) drawn: bool,
    /// The act being confirmed also moved focus. The confirmation waits for
    /// the frame after the one that draws the focus move, so it reaches the
    /// screen reader in a later update than the focus change.
    after_focus: Option<(AfterFocus, &'static str)>,
    /// Arrivals whose second has passed. Only a frame writes their count to
    /// the region, so a count in it has always been drawn.
    finished: HashSet<i64>,
    /// What had focus in the last frame.
    focus: Option<FocusHandle>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AfterFocus {
    Moving,
    Drawn,
}

impl Batch {
    pub(super) fn retain(&mut self, keep: &HashSet<i64>) {
        self.pending.retain(|seq| keep.contains(seq));
        self.finished.retain(|seq| keep.contains(seq));
        if self.pending.is_empty() {
            self.stop();
        }
    }

    // The wording names only a count, so it is true only for the
    // conversation in view of a focused window (WCAG 4.1.3).
    pub(super) fn cancel(&mut self) {
        self.pending.clear();
        self.finished.clear();
        self.stop();
    }

    pub(super) fn stop(&mut self) {
        self.timer = None;
        self.generation += 1;
    }

    /// Esc read every pending arrival, so the status region says that
    /// instead of their count.
    pub(super) fn marked_read(&mut self) {
        self.cancel();
        self.after_focus = None;
        self.say(jump::MARKED_READ.into());
    }

    /// Esc on the jump control: no count is spoken, and the confirmation
    /// follows the focus move a frame later.
    pub(super) fn marked_read_after_focus(&mut self) {
        self.cancel();
        self.confirm_after_focus(jump::MARKED_READ);
    }

    /// Says `text` once a frame has drawn the focus move. A pending arrival
    /// batch is kept and speaks after it.
    pub(super) fn confirm_after_focus(&mut self, text: &'static str) {
        self.say(String::new());
        self.after_focus = Some((AfterFocus::Moving, text));
    }

    /// Whether the region holds a confirmation of the reader's own act.
    pub(super) fn confirming(&self) -> bool {
        [jump::MARKED_READ, mark::MARKED_UNREAD].contains(&self.spoken.as_str())
    }

    pub(super) fn say(&mut self, text: String) {
        self.spoken = text;
        self.drawn = false;
    }

    /// Whether the region may change. A confirmation must be drawn first,
    /// including while it waits for a focus move to be drawn.
    pub(super) fn replaceable(&self) -> bool {
        (self.drawn || !self.confirming()) && self.after_focus.is_none()
    }

    /// Ends the running batch. Its count is spoken by the next frame that may.
    fn complete(&mut self) {
        self.finished.extend(self.pending.drain());
        self.stop();
    }

    /// Called once per frame, after anything in it that moves focus and
    /// before the status region renders. Speech that waits on a focus move
    /// waits for a frame in which focus stays put.
    pub(super) fn frame(&mut self, w: &mut Window, cx: &App) {
        let focus = w.focused(cx);
        let moved = focus != self.focus;
        self.focus = focus;
        match self.after_focus {
            Some((AfterFocus::Moving, text)) => {
                self.after_focus = Some((AfterFocus::Drawn, text));
                w.request_animation_frame();
            }
            Some((AfterFocus::Drawn, _)) if moved => w.request_animation_frame(),
            Some((AfterFocus::Drawn, text)) => {
                self.after_focus = None;
                self.say(text.into());
            }
            None => {}
        }
        self.speak_finished(w, moved);
        self.drawn = true;
    }

    /// Writes the count of the finished batches, unless a confirmation or a
    /// focus move has this frame.
    fn speak_finished(&mut self, w: &mut Window, moved: bool) {
        if self.finished.is_empty() {
            return;
        }
        if moved || !self.replaceable() {
            return w.request_animation_frame();
        }
        let text = count_text(self.finished.len());
        if self.spoken == text {
            // The same words again are not announced, so they clear first.
            self.say(String::new());
            w.request_animation_frame();
        } else {
            self.say(text);
            self.finished.clear();
        }
    }
}

// Capped like a count badge so a long absence never widens the status row.
pub(super) fn count_text(count: usize) -> String {
    match count {
        1 => "1 new message".into(),
        2..=99 => format!("{count} new messages"),
        _ => "99+ new messages".into(),
    }
}

impl Batch {
    pub(super) fn announce(&mut self, seq: i64, cx: &mut Context<Shell>) {
        self.pending.insert(seq);
        if self.timer.is_some() {
            return;
        }
        if self.replaceable() {
            self.say(String::new());
        }
        let generation = self.generation;
        self.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let _ = this.update(cx, |shell, cx| shell.end_batch(generation, cx));
        }));
    }
}

impl Shell {
    /// The batch timer. It speaks the count only while the batch that
    /// started it is current. A cancel or a later batch changes the
    /// generation, so a stale timer does nothing even if it still runs.
    pub(super) fn end_batch(&mut self, generation: u64, cx: &mut Context<Self>) {
        let Some(live) = &mut self.live else {
            return;
        };
        if live.arrivals.generation == generation {
            live.arrivals.complete();
            cx.notify();
        }
    }

    pub(crate) fn arrival_status(&self) -> Option<Control> {
        let message = self.live.as_ref()?.arrivals.spoken.clone();
        Some(
            div()
                .id("live-arrivals")
                .stable("live-arrivals")
                .role(Role::Status)
                .aria_label(message.clone())
                .aria_value(message)
                .a11y_synthetic_children(|builder| {
                    let node = builder.parent_node();
                    node.set_live(accesskit::Live::Polite);
                    #[cfg(test)]
                    {
                        mirror_id(node);
                        node.set_role_description(format!("{:?}", node.live().unwrap()));
                    }
                })
                .absolute()
                .size(px(1.)),
        )
    }
}
