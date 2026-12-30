//! The few parts that a page outside a tab is made of, such as the one for signing in.
//! They look and behave like the shell's own. Take the colors from the window, and give
//! every control an ID that is on screen only once.
use super::*;
use std::cell::{Cell, RefCell};

/// A distance that grows with the text size, in steps of four pixels.
pub fn space(units: u16) -> Pixels {
    s(units)
}

/// The size of [`muted`] text.
pub fn small() -> Pixels {
    fs(FontSize::Tiny)
}

/// The size of text that says nothing else of itself.
pub fn usual() -> Pixels {
    fs(FontSize::Ui)
}

pub fn color(color: Color) -> Rgba {
    c(color)
}

/// Asks before something that can't be undone: the question, what that means, and the word for yes.
///
/// `seen` stands for what the person sees of it now, and comes back with the yes. Until then others
/// can change it, and so can the same person in another window. So hand it on to whoever compares it,
/// and never act on what is there by then.
pub fn ask<T: 'static>(
    (question, detail, yes): (&str, &str, &str),
    seen: T,
    w: &mut Window,
    cx: &mut App,
    then: impl FnOnce(T, &mut App) + 'static,
) {
    let answers = [
        gpui::PromptButton::cancel("Cancel"),
        gpui::PromptButton::new(yes.to_owned()),
    ];
    let level = gpui::PromptLevel::Warning;
    let answer = w.prompt(level, question, Some(detail), &answers, cx);
    cx.spawn(async move |cx| {
        if matches!(answer.await, Ok(1)) {
            cx.update(|cx| then(seen, cx));
        }
    })
    .detach();
}

/// Read out by screen readers when it changes, and not seen. Empty says nothing.
pub fn spoken(id: impl Into<SharedString>, words: impl Into<SharedString>) -> Stateful<Div> {
    let (id, words) = (id.into(), words.into());
    div()
        .id(id.clone())
        .role(Role::Status)
        .aria_label(words)
        .a11y_synthetic_children(|builder| {
            let node = builder.parent_node();
            node.set_live(accesskit::Live::Polite);
        })
        .stable(id)
        .absolute()
        .size(px(1.))
}

/// One entry of a list that its reader goes through with the arrow keys. `spoken` is all
/// that is in it.
pub fn item(
    colors: Colors,
    id: impl Into<SharedString>,
    spoken: impl Into<SharedString>,
    focus: &FocusHandle,
) -> Stateful<Div> {
    let id = id.into();
    div()
        .id(id.clone())
        .stable(id)
        .role(Role::ListItem)
        .aria_label(spoken)
        .track_focus(focus)
        .focus_visible(|x| x.shadow(ring(colors)))
}

/// Several controls that are one stop for Tab, such as the entries of a list or the buttons of a
/// toolbar. The arrow keys go from one to the next, and Home and End to the first and the last.
/// So nobody has to pass all of them to get further, in either direction.
///
/// Give [`all`](Self::all) the controls in their order, and call [`key`](Self::key) for each key
/// that their container hears.
#[derive(Default)]
pub struct Walk {
    focus: RefCell<Vec<FocusHandle>>,
    /// How many there are now, and which of them Tab comes to.
    count: Cell<usize>,
    at: Cell<usize>,
    /// The one that had the keyboard when it was drawn last.
    here: Cell<Option<usize>>,
}

impl Walk {
    /// Tab comes to the one that has the keyboard, or else to the `chosen` one, or else to where
    /// somebody was before. `reveal` gets the number of one that the keyboard has just come to.
    pub fn all(
        &self,
        controls: impl IntoIterator<Item = Stateful<Div>>,
        chosen: Option<usize>,
        reveal: impl FnOnce(usize),
        w: &Window,
        cx: &App,
    ) -> Vec<Stateful<Div>> {
        let controls: Vec<_> = controls.into_iter().collect();
        let count = controls.len();
        let mut focus = self.focus.borrow_mut();
        while focus.len() < count {
            focus.push(cx.focus_handle());
        }
        let here = focus.iter().take(count).position(|own| own.is_focused(w));
        let at = here.or(chosen).unwrap_or(self.at.get());
        let at = at.min(count.saturating_sub(1));
        self.count.set(count);
        self.at.set(at);
        if self.here.replace(here) != here
            && let Some(here) = here
            && w.last_input_was_keyboard()
        {
            reveal(here);
        }
        let each = controls.into_iter().zip(&*focus).enumerate();
        each.map(|(own, (control, focus))| {
            control
                .track_focus(&focus.clone().tab_stop(own == at))
                .aria_position_in_set(own + 1)
                .aria_size_of_set(count)
        })
        .collect()
    }

    /// Goes on by an arrow key, Home or End.
    pub fn key(&self, event: &KeyDownEvent, w: &mut Window, cx: &mut App) {
        let stroke = &event.keystroke;
        if stroke.modifiers != Modifiers::default() {
            return;
        }
        let focus = self.focus.borrow();
        let all = focus.iter().take(self.count.get());
        let Some(here) = all.clone().position(|own| own.is_focused(w)) else {
            return;
        };
        let last = all.len() - 1;
        let to = match stroke.key.as_str() {
            "up" | "left" => here.saturating_sub(1),
            "down" | "right" => (here + 1).min(last),
            "home" => 0,
            "end" => last,
            _ => return,
        };
        w.focus(&focus[to], cx);
        // Nothing around it scrolls by the same key, also at an end.
        cx.stop_propagation();
    }
}

/// Someone's first letter in a circle, until their picture is here.
pub fn face(colors: Colors, name: &str, units: u16) -> Div {
    let first = name.chars().next().map(|it| it.to_uppercase().to_string());
    super::row()
        .flex_none()
        .size(s(units))
        .justify_center()
        .rounded_full()
        .bg(c(colors.surface_3))
        .child(bold(first.unwrap_or_default()))
}

/// One of the app's own small pictures, `units` wide and high. Say in words what it means.
pub fn sign(colors: Colors, name: &str, units: u16) -> Svg {
    icon(colors, name).flex_none().size(s(units))
}

/// Someone's picture with a mark that says whether they are there. It has another shape for
/// each state, so that nobody has to tell colours apart.
pub fn presence(
    colors: Colors,
    face: impl IntoElement,
    units: u16,
    state: profile::Presence,
) -> Div {
    navigation::presence_of(colors, face.into_any_element(), units, state).flex_none()
}

/// How much a button stands out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// What Enter does. At most one on a page.
    Main,
    Other,
    /// Looks like a link in the text.
    Quiet,
}

/// A button with words. Without `enabled` it stays where it is, says so to screen readers
/// and does nothing, so don't give it an `on_click` then.
pub fn button(
    colors: Colors,
    id: impl Into<SharedString>,
    words: impl Into<SharedString>,
    kind: Kind,
    enabled: bool,
) -> Stateful<Div> {
    let words = words.into();
    let button = control(colors, id, words.clone())
        .min_h(s(9))
        .px_4()
        .child(words)
        .when(!enabled, |x| {
            x.a11y_synthetic_children(document::disable)
                .cursor_default()
                .text_color(c(colors.text_muted))
        });
    match kind {
        Kind::Main => button
            .bg(c(colors.surface_3))
            .border_color(c(colors.control))
            .font_weight(weight(Weight::Semibold))
            .when(enabled, |x| x.hover(|x| x.border_color(c(colors.text)))),
        Kind::Other => button
            .bg(c(colors.surface_2))
            .when(enabled, |x| x.hover(|x| x.bg(c(colors.surface_3)))),
        Kind::Quiet => button
            .px_1()
            .min_h(s(6))
            .underline()
            .text_color(c(colors.rail_text))
            .when(enabled, |x| x.hover(|x| x.text_color(c(colors.text)))),
    }
}

/// What someone can choose from while they write, above the field. The keyboard stays in the
/// field, so say the choice with [`spoken`]. What it belongs to is `relative`.
pub fn choices(
    colors: Colors,
    id: impl Into<SharedString>,
    name: impl Into<SharedString>,
) -> Stateful<Div> {
    let id = id.into();
    col()
        .id(id.clone())
        .stable(id)
        .role(Role::ListBox)
        .aria_label(name)
        .absolute()
        .left_0()
        .bottom_full()
        .mb_1()
        .w(s(80))
        .max_w_full()
        .p_1()
        .occlude()
        .rounded(s(2))
        .bg(c(colors.surface_1))
        .border_1()
        .border_color(c(colors.border))
        // Mouse only: the press must not take the keyboard from the field.
        .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
}

/// One of the [`choices`].
pub fn choice(
    colors: Colors,
    id: impl Into<SharedString>,
    words: impl Into<SharedString>,
    about: impl Into<SharedString>,
    chosen: bool,
) -> Stateful<Div> {
    let (id, words, about) = (id.into(), words.into(), about.into());
    super::row()
        .id(id.clone())
        .stable(id)
        .role(Role::ListBoxOption)
        .aria_label(format!("{words}, {about}"))
        .aria_selected(chosen)
        .cursor_pointer()
        .h(s(8))
        .px_2()
        .gap_2()
        .rounded(s(1))
        .hover(|x| x.bg(c(colors.surface_2)))
        .when(chosen, |x| x.bg(c(colors.surface_3)))
        .child(label(words).flex_1().min_w_0().truncate())
        .child(tiny(about).text_color(c(colors.text_muted)))
}

/// One sign of many, such as an emoji in a grid. The keyboard stays with the grid, so say what
/// is `chosen` with [`spoken`]. `name` is for screen readers. One that takes the keyboard itself
/// shows that.
pub fn cell(
    colors: Colors,
    id: impl Into<SharedString>,
    sign: impl Into<SharedString>,
    name: impl Into<SharedString>,
    chosen: bool,
) -> Stateful<Div> {
    let id = id.into();
    super::row()
        .id(id.clone())
        .stable(id)
        .role(Role::GridCell)
        .aria_label(name)
        .aria_selected(chosen)
        .cursor_pointer()
        .flex_none()
        .justify_center()
        .rounded(s(1))
        .text_size(fs(FontSize::Title))
        .hover(|x| x.bg(c(colors.surface_2)))
        .focus_visible(|x| x.shadow(ring(colors)))
        .when(chosen, |x| x.bg(c(colors.surface_3)))
        .child(sign.into())
}

/// A button that shows what the caller puts into it, such as a picture. `spoken` says what a
/// press does.
pub fn frame(
    colors: Colors,
    id: impl Into<SharedString>,
    spoken: impl Into<SharedString>,
) -> Stateful<Div> {
    control(colors, id, spoken)
}

/// Something to open that takes more than one line. `spoken` is all that is in it.
pub fn entry(
    colors: Colors,
    id: impl Into<SharedString>,
    spoken: impl Into<SharedString>,
) -> Stateful<Div> {
    control(colors, id, spoken)
        .w_full()
        .flex_col()
        .items_start()
        .justify_start()
        .gap_1()
        .px_2()
        .py_2()
        .hover(|x| x.bg(c(colors.surface_2)))
}

/// A heading that screen readers can jump to.
pub fn title(id: impl Into<SharedString>, words: impl Into<SharedString>) -> Stateful<Div> {
    let (id, words) = (id.into(), words.into());
    heading(words.clone())
        .whitespace_normal()
        .id(id.clone())
        .stable(id)
        .role(Role::Heading)
        .aria_level(1)
        .aria_label(words)
}

/// A paragraph inside something whose `aria_label` has its words too, such as a row or a
/// button. Screen readers pass over this one. Text that stands by itself is a [`paragraph`].
pub fn text(words: impl Into<SharedString>) -> Div {
    div().w_full().child(words.into())
}

/// A paragraph that screen readers find. The ID has to be on screen only once.
pub fn paragraph(id: impl Into<SharedString>, words: impl Into<SharedString>) -> Div {
    let (id, words): (SharedString, SharedString) = (id.into(), words.into());
    div().w_full().child(gpui::Text::new(id.into(), words))
}

/// A line that matters less than the one above it. Like [`text`], it is for eyes only, and a
/// [`note`] is for everybody.
pub fn muted(colors: Colors, words: impl Into<SharedString>) -> Div {
    text(words)
        .text_size(fs(FontSize::Tiny))
        .text_color(c(colors.text_muted))
}

/// A line that matters less, and that screen readers find.
pub fn note(colors: Colors, id: impl Into<SharedString>, words: impl Into<SharedString>) -> Div {
    paragraph(id, words)
        .text_size(fs(FontSize::Tiny))
        .text_color(c(colors.text_muted))
}

/// A heading for a part of the page.
pub fn section(id: impl Into<SharedString>, words: impl Into<SharedString>) -> Stateful<Div> {
    let (id, words) = (id.into(), words.into());
    bold(words.clone())
        .whitespace_normal()
        .id(id.clone())
        .stable(id)
        .role(Role::Heading)
        .aria_level(2)
        .aria_label(words)
}

/// Text that says what happened. Screen readers read it out when it changes, at once if
/// it is a `problem`.
pub fn status(
    colors: Colors,
    id: impl Into<SharedString>,
    words: impl Into<SharedString>,
    problem: bool,
) -> Stateful<Div> {
    let (id, words) = (id.into(), words.into());
    div()
        .id(id.clone())
        .role(if problem { Role::Alert } else { Role::Status })
        .aria_label(words.clone())
        .a11y_synthetic_children(move |builder| {
            let node = builder.parent_node();
            node.set_live(if problem {
                accesskit::Live::Assertive
            } else {
                accesskit::Live::Polite
            });
        })
        .stable(id)
        .w_full()
        .when(problem, |x| {
            x.p_3()
                .rounded(s(1))
                .bg(c(colors.surface_2))
                .border_1()
                .border_color(c(colors.control))
        })
        .when(!problem, |x| x.text_color(c(colors.text_muted)))
        .child(words)
}

/// A column in the middle of the page that scrolls if it doesn't fit.
pub fn page(id: impl Into<SharedString>, name: impl Into<SharedString>) -> Stateful<Div> {
    let id = id.into();
    col()
        .id(id.clone())
        .stable(id)
        .role(Role::Group)
        .aria_label(name)
        .size_full()
        .overflow_y_scroll()
        .items_center()
        .p_6()
}

/// What stands in the middle of a [`page`], one below the other.
pub fn column() -> Div {
    col().w_full().max_w(s(96)).my_auto().flex_none().gap_4()
}

/// How a [`row`] looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Row {
    /// It is what is shown beside the list.
    pub chosen: bool,
    /// Something new is in it.
    pub strong: bool,
    /// How much of that is for the reader.
    pub count: u32,
}

/// A list at the left of what it leads to.
pub fn side_list(
    colors: Colors,
    id: impl Into<SharedString>,
    name: impl Into<SharedString>,
) -> Stateful<Div> {
    let id = id.into();
    col()
        .id(id.clone())
        .stable(id)
        .role(Role::Navigation)
        .aria_label(name)
        .flex_none()
        .h_full()
        .w(d(t::DIRECTORY_WIDTH))
        .overflow_y_scroll()
        .p_2()
        .bg(c(colors.surface_1))
        .text_color(c(colors.rail_text))
}

/// The heading of a group that can be closed.
pub fn fold(
    colors: Colors,
    id: impl Into<SharedString>,
    words: impl Into<SharedString>,
    open: bool,
) -> Stateful<Div> {
    let words = words.into();
    control(colors, id, words.clone())
        .aria_expanded(open)
        .w_full()
        .justify_start()
        .h(s(8))
        .mt_3()
        .gap_2()
        .px_2()
        .text_color(c(colors.text_muted))
        .hover(|x| x.bg(c(colors.surface_3)))
        .child(icon(colors, if open { "down" } else { "right" }).size(s(3)))
        .child(
            tiny(words)
                .min_w_0()
                .truncate()
                .font_weight(weight(Weight::Semibold)),
        )
}

/// One entry of a [`side_list`]. `spoken` is what screen readers say, with all that the
/// marks at its end mean.
pub fn row(
    colors: Colors,
    id: impl Into<SharedString>,
    words: impl Into<SharedString>,
    spoken: impl Into<SharedString>,
    look: Row,
) -> Stateful<Div> {
    line(colors, id, None, words.into(), spoken, look)
}

/// The same with something before its words, such as a [`sign`] or a picture. Screen readers
/// pass over that.
pub fn led(
    colors: Colors,
    id: impl Into<SharedString>,
    lead: impl IntoElement,
    words: impl Into<SharedString>,
    spoken: impl Into<SharedString>,
    look: Row,
) -> Stateful<Div> {
    let lead = Some(lead.into_any_element());
    line(colors, id, lead, words.into(), spoken, look)
}

fn line(
    colors: Colors,
    id: impl Into<SharedString>,
    lead: Option<AnyElement>,
    words: SharedString,
    spoken: impl Into<SharedString>,
    look: Row,
) -> Stateful<Div> {
    control(colors, id, spoken)
        .aria_selected(look.chosen)
        .w_full()
        .justify_start()
        .h(s(8))
        .gap_2()
        .px_2()
        .font_weight(weight(Weight::Medium))
        .hover(|x| x.bg(c(colors.surface_2)))
        .when(look.strong || look.count > 0, |x| {
            x.font_weight(weight(Weight::Bold))
                .text_color(c(colors.text))
        })
        .when(look.chosen, |x| {
            x.bg(c(colors.surface_3)).text_color(c(colors.text))
        })
        .children(lead)
        .child(label(words).flex_1().min_w_0().truncate())
        .when(look.count > 0, |x| {
            x.child(navigation::badge(colors, look.count))
        })
        .when(look.count == 0 && look.strong, |x| {
            x.child(navigation::dot(colors))
        })
}

/// Where a [`slider`] is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slide {
    pub at: f64,
    pub most: f64,
    /// How far one press of an arrow key goes.
    pub step: f64,
}

impl Slide {
    /// Where a key leads. Nothing for all others.
    fn by_key(self, key: &str) -> Option<f64> {
        let to = match key {
            "left" | "down" => self.at - self.step,
            "right" | "up" => self.at + self.step,
            "pagedown" => self.at - self.step * 5.,
            "pageup" => self.at + self.step * 5.,
            "home" => 0.,
            "end" => self.most,
            _ => return None,
        };
        Some(self.within(to))
    }

    fn within(self, to: f64) -> f64 {
        to.clamp(0., self.most.max(0.))
    }

    fn part(self) -> f64 {
        if self.most > 0. {
            (self.at / self.most).clamp(0., 1.)
        } else {
            0.
        }
    }
}

/// A bar to pull at, from 0 to the most, with the mouse, the arrow keys or a screen reader.
/// `spoken` says what it is for, and `value` where it is, in words. `change` gets the new
/// place, and draws it by itself.
pub fn slider(
    colors: Colors,
    id: impl Into<SharedString>,
    spoken: impl Into<SharedString>,
    value: impl Into<SharedString>,
    slide: Slide,
    change: impl Fn(f64, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let id = id.into();
    let change = std::rc::Rc::new(change);
    let bar = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
    let measured = bar.clone();
    let pull = {
        let change = change.clone();
        move |x: Pixels, w: &mut Window, cx: &mut App| {
            let bar = bar.get();
            if bar.size.width > px(0.) {
                let part = f64::from((x - bar.origin.x) / bar.size.width);
                change(slide.within(part * slide.most), w, cx);
            }
        }
    };
    let pulled = pull.clone();
    let (keys, set, more, less) = (change.clone(), change.clone(), change.clone(), change);
    let line = |part: f64| {
        div()
            .h(s(1))
            .rounded_full()
            .w(relative(part as f32))
            .bg(c(colors.control))
    };
    div()
        .id(id.clone())
        .stable(id)
        .role(Role::Slider)
        .aria_label(spoken)
        .aria_value(value)
        .aria_numeric_value(slide.at)
        .aria_min_numeric_value(0.)
        .aria_max_numeric_value(slide.most)
        .aria_numeric_value_step(slide.step)
        .on_a11y_action(AccessibleAction::SetValue, move |data, w, cx| {
            if let Some(accesskit::ActionData::NumericValue(to)) = data {
                set(slide.within(*to), w, cx);
            }
        })
        .on_a11y_action(AccessibleAction::Increment, move |_, w, cx| {
            more(slide.within(slide.at + slide.step), w, cx);
        })
        .on_a11y_action(AccessibleAction::Decrement, move |_, w, cx| {
            less(slide.within(slide.at - slide.step), w, cx);
        })
        .focusable()
        .tab_stop(true)
        .cursor_pointer()
        .relative()
        .flex()
        .items_center()
        .h(s(6))
        .min_w(s(16))
        .rounded(s(1))
        .focus_visible(|x| x.shadow(ring(colors)))
        .on_key_down(move |event, w, cx| {
            let stroke = &event.keystroke;
            if stroke.modifiers != Modifiers::default() {
                return;
            }
            if let Some(to) = slide.by_key(&stroke.key) {
                keys(to, w, cx);
                cx.stop_propagation();
            }
        })
        .on_mouse_down(MouseButton::Left, move |event, w, cx| {
            pull(event.position.x, w, cx);
        })
        .on_mouse_move(move |event, w, cx| {
            if event.dragging() {
                pulled(event.position.x, w, cx);
            }
        })
        .child(
            div()
                .w_full()
                .h(s(1))
                .rounded_full()
                .bg(c(colors.surface_3))
                .child(line(slide.part())),
        )
        .child(
            canvas(move |bounds, _, _| measured.set(bounds), |_, (), _, _| {})
                .absolute()
                .size_full(),
        )
}

#[cfg(test)]
mod slider_tests {
    use super::Slide;

    #[test]
    fn keys_move_a_slider_within_its_ends() {
        let slide = Slide {
            at: 7.,
            most: 20.,
            step: 5.,
        };
        assert_eq!(slide.by_key("right"), Some(12.));
        assert_eq!(slide.by_key("pageup"), Some(20.));
        assert_eq!(slide.by_key("home"), Some(0.));
        assert_eq!(slide.by_key("pagedown"), Some(0.));
        assert_eq!(slide.by_key("a"), None);
        assert!((slide.part() - 0.35).abs() < 1e-9);
        let empty = Slide { most: 0., ..slide };
        assert_eq!((empty.part(), empty.by_key("end")), (0., Some(0.)));
    }
}
