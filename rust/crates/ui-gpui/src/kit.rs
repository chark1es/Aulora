//! The few parts that a page outside a tab is made of, such as the one for signing in.
//! They look and behave like the shell's own. Take the colors from the window, and give
//! every control an ID that is on screen only once.
use super::*;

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

/// A paragraph.
pub fn text(words: impl Into<SharedString>) -> Div {
    div().w_full().child(words.into())
}

/// A line that matters less than the one above it.
pub fn muted(colors: Colors, words: impl Into<SharedString>) -> Div {
    text(words)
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
