use super::*;

pub(super) struct Paper {
    pub focus: FocusHandle,
    pub anchor: FocusHandle,
    pub scroll: ScrollHandle,
    pub formatting: [FocusHandle; FORMATS.len()],
    entry: std::cell::Cell<usize>,
}
impl Paper {
    pub fn new(cx: &App) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            anchor: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            formatting: std::array::from_fn(|_| cx.focus_handle()),
            entry: std::cell::Cell::new(0),
        }
    }
}
fn view_id(tab: Tab, name: &'static str) -> SharedString {
    if tab == ROADMAP {
        name.into()
    } else {
        format!("{name}.view.{}", tab.0).into()
    }
}

fn sub(text: &'static str) -> Control {
    heading(text)
        .id(text)
        .role(Role::Heading)
        .aria_label(text)
        .aria_level(2)
        .text_size(fs(FontSize::Sub))
        .line_height(px(28.))
        .mt_6()
        .mb_3()
}
fn milestone_row(
    i: usize,
    name: &'static str,
    owner: &'static str,
    date: &'static str,
    image: &'static str,
) -> Control {
    let header = image.is_empty();
    let cell = |element: Div, j: usize, label: &'static str| {
        element
            .id(("cell", j))
            .role(if header {
                Role::ColumnHeader
            } else {
                Role::Cell
            })
            .aria_label(label)
            .aria_row_index(i)
            .aria_column_index(j)
    };
    row()
        .id(name)
        .role(Role::Row)
        .aria_row_index(i)
        .h(s(10))
        .px_3()
        .border_b_1()
        .border_color(c(t::RULE))
        .when(header, |x| {
            x.bg(c(t::SHADE))
                .h(s(9))
                .text_size(fs(FontSize::Tiny))
                .text_color(c(t::INK_MUTED))
                .font_weight(weight(Weight::Semibold))
        })
        .child(cell(div().flex_1().child(name), 0, name))
        .child(cell(
            row()
                .w(relative(0.27))
                .gap_2()
                .when(!header, |x| x.child(avatar(image, 5)))
                .child(owner),
            1,
            owner,
        ))
        .child(cell(label(date).w(relative(0.23)), 2, date))
}
fn table() -> Control {
    col()
        .id("milestones")
        .role(Role::Table)
        .aria_label("Launch milestones")
        .aria_row_count(4)
        .aria_column_count(3)
        .children(
            [
                ("Deliverable", "Owner", "Target date", ""),
                ("Offline maps beta", "Theo", "Jul 12", "theo"),
                ("Field guide redesign", "Mira", "Aug 6", "mira"),
                ("Route sharing", "Eli", "Sep 15", "eli"),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (name, owner, date, image))| milestone_row(i, name, owner, date, image)),
        )
}
fn task(tab: Tab, done: bool, text: &'static str) -> Control {
    row()
        .id(text)
        .stable(view_id(tab, text))
        .role(Role::CheckBox)
        .aria_label(text)
        .aria_toggled(if done { Toggled::True } else { Toggled::False })
        .a11y_synthetic_children(disable)
        .gap_2()
        .mb_3()
        .child(
            row()
                .size(s(4))
                .rounded(s(1))
                .border_1()
                .border_color(c(t::INK_MUTED))
                .when(done, |x| {
                    x.bg(c(t::EDITOR))
                        .child(icon("check").text_color(c(t::PAPER)))
                }),
        )
        .child(text)
}
pub(super) fn disable(builder: &mut A11ySubtreeBuilder) {
    let node = builder.parent_node();
    node.set_disabled();
    // GPUI's debug JSON omits AccessKit's disabled flag.
    #[cfg(test)]
    if node.is_disabled() {
        mirror_id(node);
        node.set_role_description("disabled");
    }
}
const READ_ONLY: &str = "Read only. Editing isn't available for this document.";
const FORMATS: [(&str, &str); 8] = [
    ("Undo", "undo"),
    ("Redo", "redo"),
    ("Paragraph", "down"),
    ("Bold", "bold"),
    ("Italic", "italic"),
    ("Underline", "under"),
    ("Insert link", "link"),
    ("Bulleted list", "list"),
];

impl Paper {
    fn focused_format(&self, w: &Window) -> Option<usize> {
        self.formatting
            .iter()
            .position(|handle| handle.is_focused(w))
    }

    fn format_button(&self, tab: Tab, index: usize) -> Control {
        let (name, glyph) = FORMATS[index];
        let handle = self.formatting[index]
            .clone()
            .tab_stop(index == self.entry.get());
        row()
            .id(name)
            .stable(view_id(tab, name))
            .role(Role::Button)
            .aria_label(name)
            .aria_description(READ_ONLY)
            .track_focus(&handle)
            .focus_visible(|x| x.shadow(ring()))
            .a11y_synthetic_children(move |builder| {
                disable(builder);
                if glyph == "down" {
                    let node = builder.parent_node();
                    node.set_has_popup(accesskit::HasPopup::Listbox);
                    #[cfg(test)]
                    if node.is_disabled() && node.has_popup() == Some(accesskit::HasPopup::Listbox)
                    {
                        node.set_role_description("disabled-listbox");
                    }
                }
            })
            .when(matches!(glyph, "bold" | "italic" | "under"), |x| {
                x.aria_toggled(if glyph == "bold" {
                    Toggled::True
                } else {
                    Toggled::False
                })
            })
            .h(s(7))
            .min_w(s(7))
            .justify_center()
            .rounded(s(1))
            .gap_1()
            .text_color(c(t::CONTROL))
            .when(glyph == "down", |x| x.px_2().child(tiny(name)))
            .child(icon(glyph).text_color(c(t::CONTROL)))
    }

    fn toolbar(&self, tab: Tab, w: &Window, cx: &Context<Shell>) -> Control {
        if let Some(index) = self.focused_format(w) {
            self.entry.set(index);
        }
        row()
            .id("formatting")
            .stable(view_id(tab, "formatting"))
            .role(Role::Toolbar)
            .aria_label("Formatting")
            .aria_description(READ_ONLY)
            .aria_orientation(accesskit::Orientation::Horizontal)
            .on_key_down(cx.listener(move |shell, event, w, cx| {
                shell.format_key(tab, event, w, cx);
            }))
            .h(s(10))
            .px_3()
            .gap_1()
            .flex_none()
            .border_b_1()
            .border_color(c(t::BORDER))
            .overflow_hidden()
            .children((0..FORMATS.len()).flat_map(|i| {
                let rule = matches!(i, 2 | 3).then(|| rule_v().mx_1().into_any_element());
                rule.into_iter()
                    .chain([self.format_button(tab, i).into_any_element()])
            }))
            .child(
                row()
                    .id("Read only")
                    .stable(view_id(tab, "Read only"))
                    .role(Role::Status)
                    .aria_label("Read only")
                    .ml_auto()
                    .gap_1()
                    .child(icon("lock").text_color(c(t::TEXT_MUTED)))
                    .child(tiny("Read only")),
            )
    }
}

impl Shell {
    fn format_key(&mut self, tab: Tab, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let paper = &self.views.papers[&tab];
        let Some(i) = paper.focused_format(w) else {
            return;
        };
        let m = e.keystroke.modifiers;
        if m.shift || m.control || m.alt || m.platform {
            return;
        }
        let key = e.keystroke.key.as_str();
        let n = FORMATS.len();
        let next = match key {
            "left" => (i + n - 1) % n,
            "right" => (i + 1) % n,
            "home" => 0,
            "end" => n - 1,
            _ => return,
        };
        w.focus(&paper.formatting[next], cx);
        self.record(key, Point::default(), w, cx);
        cx.notify();
        cx.stop_propagation();
    }
}
fn rule_v() -> Div {
    div().flex_none().w(px(1.)).h(s(4)).bg(c(t::BORDER))
}
fn drive_header(tab: Tab) -> Div {
    row()
        .h(s(12))
        .flex_none()
        .pl_5()
        .pr_3()
        .gap_2()
        .border_b_1()
        .border_color(c(t::BORDER))
        .child("Drive")
        .child(icon("right").size(s(3)).text_color(c(t::TEXT_MUTED)))
        .child("Planning")
        .child(spacer())
        .child(portraits(&["nina", "mira"], 6).mr_2())
        .child(button("Comments", "comment").stable(view_id(tab, "Comments")))
        .child(
            control("share", "Share")
                .stable(view_id(tab, "share"))
                .group("share")
                .hover(|x| x.text_color(c(t::TEXT)))
                .gap_2()
                .px_3()
                .h(s(8))
                .bg(c(t::SURFACE_3))
                .text_color(c(t::TEXT_MUTED))
                .font_weight(weight(Weight::Semibold))
                .child(
                    icon("lock")
                        .text_color(c(t::TEXT_MUTED))
                        .group_hover("share", |x| x.text_color(c(t::TEXT))),
                )
                .child("Share"),
        )
        .child(button("Document options", "more").stable(view_id(tab, "Document options")))
}
fn introduction(shell: &Shell, tab: Tab, cx: &Context<Shell>, text: &'static str) -> Div {
    let focused = shell.workspace.current().active() == tab;
    let phrase = "plan a route, save a map, and find their way back";
    let start = text.find(phrase).unwrap();
    let selection = text.find("without a signal").unwrap();
    let paragraph = StyledText::new(text).with_highlights([
        (
            start..start + phrase.len(),
            HighlightStyle {
                background_color: Some(c(t::HIGHLIGHT).into()),
                ..Default::default()
            },
        ),
        (
            selection..text.len() - 1,
            HighlightStyle {
                font_weight: Some(weight(Weight::Semibold)),
                background_color: Some(c(if focused { t::SELECTION } else { t::RULE }).into()),
                ..Default::default()
            },
        ),
    ]);
    div()
        .relative()
        .line_height(px(21.))
        .child(paragraph)
        .child(
            control("anchor", "Go to Theo Park’s message at 10:25")
                .stable(view_id(tab, "anchor"))
                .track_focus(&shell.views.papers[&tab].anchor)
                .absolute()
                .left(-s(7))
                .top_5()
                .size(s(6))
                .border_0()
                .bg(c(t::HIGHLIGHT))
                .when(tab == ROADMAP, |x| x.child(shell.anchor.marker()))
                .on_click(cx.listener(move |shell, _, w, cx| shell.follow_thread(tab, w, cx)))
                .child(icon("comment").text_color(c(t::INK))),
        )
}
fn byline() -> Div {
    row()
        .mt_1()
        .mb_4()
        .gap_2()
        .text_color(c(t::INK_MUTED))
        .child(avatar("nina", 5))
        .child(tiny("Nina Vale"))
        .child(div().mx_2().w(px(1.)).h(s(4)).bg(c(t::RULE)))
        .child(tiny("July – September 2026"))
}
fn document_title() -> Control {
    heading("Q3 roadmap")
        .id("title")
        .role(Role::Heading)
        .aria_label("Q3 roadmap")
        .aria_level(1)
        .mt_4()
        .text_size(fs(FontSize::Title))
        .line_height(px(44.))
}
impl Shell {
    fn paper(&self, tab: Tab, cx: &Context<Self>) -> Control {
        let text = "This quarter, we’re taking Ridgeline off the grid. Hikers should be able to plan a route, save a map, and find their way back without a signal.";
        col()
            .id("paper")
            .stable(view_id(tab, "paper"))
            .role(Role::Article)
            .aria_label("Q3 roadmap, read only")
            .aria_description(text)
            .track_focus(&self.views.papers[&tab].focus)
            .flex_none()
            .w_full()
            .bg(c(t::PAPER))
            .text_color(c(t::INK))
            .shadow(elevation())
            .rounded(s(1))
            .focus_visible(|x| {
                x.shadow(vec![
                    BoxShadow::new(px(0.), px(0.), c(t::PAPER_FOCUS).into())
                        .spread_radius(px(4.))
                        .inset(),
                ])
            })
            .px_8()
            .pt_7()
            .pb_12()
            .child(art("valley").w_full().h(px(115.)).rounded(s(1)))
            .child(thread::fold(t::SURFACE_2, 4))
            .child(document_title())
            .child(byline())
            .child(introduction(self, tab, cx, text))
            .child(sub("Launch milestones"))
            .child(table())
            .child(sub("Before the field trip"))
            .child(task(
                tab,
                true,
                "Confirm the test route with our trail guides",
            ))
            .child(task(
                tab,
                false,
                "Download the full map pack on both mobile platforms",
            ))
    }
    pub(super) fn document(&self, tab: Tab, w: &Window, cx: &Context<Self>) -> Div {
        col()
            .flex_1()
            .min_h_0()
            .bg(c(t::SURFACE_1))
            .text_color(c(t::TEXT_MUTED))
            .child(drive_header(tab))
            .child(self.views.papers[&tab].toolbar(tab, w, cx))
            .child(
                col()
                    .flex_1()
                    .min_h_0()
                    .bg(c(t::SURFACE_2))
                    .id("page-scroll")
                    .track_scroll(&self.views.papers[&tab].scroll)
                    .overflow_y_scroll()
                    .px_5()
                    .pt_5()
                    .child(self.paper(tab, cx)),
            )
            .child(
                row()
                    .h(s(8))
                    .flex_none()
                    .px_4()
                    .gap_2()
                    .child(icon("cloud").text_color(c(t::SECONDARY)))
                    .child(tiny("Saved"))
                    .child(spacer())
                    .child(button("Zoom out", "minus").stable(view_id(tab, "Zoom out")))
                    .child(tiny("100%"))
                    .child(button("Zoom in", "plus").stable(view_id(tab, "Zoom in"))),
            )
    }
}
