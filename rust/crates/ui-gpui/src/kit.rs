//! The few parts that a page outside a tab is made of, such as the one for signing in.
//! They look and behave like the shell's own. Take the colors from the window, and give
//! every control an ID that is on screen only once.
use super::*;

/// A distance that grows with the text size, in steps of four pixels.
pub fn space(units: u16) -> Pixels {
    s(units)
}

/// The size of [`muted`] text.
pub fn small() -> Pixels {
    fs(FontSize::Tiny)
}

pub fn color(color: Color) -> Rgba {
    c(color)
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
/// is `chosen` with [`spoken`]. `name` is for screen readers.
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
        .child(label(words).flex_1().min_w_0().truncate())
        .when(look.count > 0, |x| {
            x.child(navigation::badge(colors, look.count))
        })
        .when(look.count == 0 && look.strong, |x| {
            x.child(navigation::dot(colors))
        })
}
