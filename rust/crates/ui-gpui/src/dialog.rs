//! Questions that hold everything else, such as what to do with unsaved work.
//! Linux has no dialogs for that, and the one GPUI draws there answers only to
//! the mouse. On macOS GPUI gives the keyboard to the last answer that isn't
//! Cancel, which is the one that loses work. So the shell brings its own.
use super::*;

#[cfg(test)]
mod tests;

/// Shows the questions of `Window::prompt` as the shell's own dialogs. Call
/// this after [`init`].
pub fn use_own_dialogs(cx: &mut App) {
    cx.set_prompt_builder(ask);
}

fn ask(
    _: PromptLevel,
    message: &str,
    detail: Option<&str>,
    answers: &[PromptButton],
    handle: PromptHandle,
    w: &mut Window,
    cx: &mut App,
) -> RenderablePromptHandle {
    let shell = w.root::<Shell>().flatten().map(|shell| shell.downgrade());
    let question = cx.new(|cx| Question {
        shell,
        message: message.to_owned().into(),
        detail: detail.map(|detail| detail.to_owned().into()),
        answers: answers
            .iter()
            .map(|answer| (answer.clone(), cx.focus_handle().tab_stop(true)))
            .collect(),
    });
    let window = w.window_handle().window_id();
    let open = &mut cx.default_global::<Questions>().0;
    open.retain(|_, question| question.upgrade().is_some());
    open.insert(window, question.downgrade());
    handle.with_view(question, w, cx)
}

/// The latest question of each window, for the shell behind it.
#[derive(Default)]
struct Questions(HashMap<WindowId, WeakEntity<Question>>);
impl Global for Questions {}

/// Takes the question of this window away, as if somebody had chosen the answer that changes nothing.
/// For one that shows what nobody may read any more.
pub fn withdraw_question(w: &Window, cx: &mut App) {
    let id = w.window_handle().window_id();
    let open = cx.try_global::<Questions>().and_then(|it| it.0.get(&id));
    if let Some(question) = open.and_then(|question| question.upgrade()) {
        question.update(cx, |question, cx| cx.emit(PromptResponse(question.safe())));
    }
}

/// Gives the keyboard back to an open question if something else has taken it.
/// Call this before the frame's first element. Elements report the focus to
/// screen readers as they are drawn, and there can be only one per frame.
pub(super) fn hold_focus(w: &mut Window, cx: &mut App) {
    if !w.has_active_prompt() {
        return;
    }
    let id = w.window_handle().window_id();
    let open = cx.try_global::<Questions>().and_then(|it| it.0.get(&id));
    if let Some(question) = open.and_then(|question| question.upgrade())
        && !question.read(cx).focused(w)
    {
        w.focus(&question.focus_handle(cx), cx);
    }
}

struct Question {
    /// Whose colors to use. It can be updating while the question opens, so
    /// read it only to draw.
    shell: Option<WeakEntity<Shell>>,
    message: SharedString,
    detail: Option<SharedString>,
    answers: Vec<(PromptButton, FocusHandle)>,
}

impl EventEmitter<PromptResponse> for Question {}

impl Focusable for Question {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.answers[self.safe()].1.clone()
    }
}

impl Question {
    /// The answer that changes nothing. It has focus at first, and Escape
    /// chooses it.
    fn safe(&self) -> usize {
        let mut answers = self.answers.iter();
        answers.position(|it| it.0.is_cancel()).unwrap_or(0)
    }

    fn focused(&self, w: &Window) -> bool {
        self.answers.iter().any(|it| it.1.is_focused(w))
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let count = self.answers.len();
        let step = match e.keystroke.key.as_str() {
            "escape" => {
                cx.emit(PromptResponse(self.safe()));
                return cx.stop_propagation();
            }
            "tab" if e.keystroke.modifiers.shift => count - 1,
            "left" | "up" => count - 1,
            "tab" | "right" | "down" => 1,
            _ => return,
        };
        let focused = self.answers.iter().position(|it| it.1.is_focused(w));
        let next = focused.map_or(self.safe(), |at| (at + step) % count);
        w.focus(&self.answers[next].1, cx);
        cx.stop_propagation();
        cx.notify();
    }

    fn answer(&self, colors: Colors, i: usize, cx: &Context<Self>) -> Control {
        let (button, focus) = &self.answers[i];
        control(colors, format!("answer.{i}"), button.label().clone())
            .track_focus(focus)
            .h(s(9))
            .px_4()
            .bg(c(colors.surface_3))
            .hover(|x| x.bg(c(colors.control)))
            .child(label(button.label().clone()))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(PromptResponse(i))))
    }
}

impl Render for Question {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shell = self.shell.as_ref().and_then(|shell| shell.upgrade());
        let colors = shell.map_or(Scheme::Dark.palette(), |shell| shell.read(cx).colors());
        row()
            .size_full()
            .justify_center()
            .p_4()
            .occlude()
            .bg(ca(colors.scrim))
            .font_family(t::BODY)
            .text_size(fs(FontSize::Ui))
            .line_height(d(20.))
            .text_color(c(colors.text))
            .child(
                col()
                    .id("question")
                    .stable("question")
                    .role(Role::AlertDialog)
                    .aria_label(self.message.clone())
                    .when_some(self.detail.clone(), |x, detail| x.aria_description(detail))
                    .a11y_synthetic_children(|b| {
                        let node = b.parent_node();
                        node.set_modal();
                        #[cfg(test)]
                        mirror_id(node);
                    })
                    .on_key_down(cx.listener(Self::key))
                    .w(s(100))
                    .max_w_full()
                    .max_h_full()
                    .overflow_y_scroll()
                    .p_5()
                    .gap_2()
                    .rounded(s(2))
                    .border_1()
                    .border_color(c(colors.border))
                    .bg(c(colors.surface_2))
                    .shadow(elevation(colors))
                    .child(
                        div()
                            .font_weight(weight(Weight::Semibold))
                            .child(self.message.clone()),
                    )
                    .children(
                        self.detail
                            .clone()
                            .map(|detail| div().text_color(c(colors.text_muted)).child(detail)),
                    )
                    .child(
                        row()
                            .flex_none()
                            .flex_wrap()
                            .justify_end()
                            .gap_2()
                            .mt_3()
                            .children((0..self.answers.len()).map(|i| self.answer(colors, i, cx))),
                    ),
            )
    }
}
