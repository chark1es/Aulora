use super::*;

mod blocks;
use blocks::*;
pub(super) use blocks::{blocks as paper_blocks, paper_matches};
use lookup::layered;

pub(super) struct Paper {
    pub focus: FocusHandle,
    pub anchor: FocusHandle,
    pub scroll: ScrollHandle,
    pub tools: [FocusHandle; TOOLS.len()],
    entry: std::cell::Cell<usize>,
    reveal: Reveal,
}
impl Paper {
    pub fn new(cx: &App) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            anchor: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            tools: std::array::from_fn(|_| cx.focus_handle()),
            entry: std::cell::Cell::new(0),
            reveal: Reveal::default(),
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

fn block_heading(text: StyledText) -> Div {
    div()
        .child(text)
        .whitespace_nowrap()
        .font_weight(weight(Weight::Bold))
        .font_family(t::DISPLAY)
}
fn sub(shell: &Shell, tab: Tab, index: usize, text: &'static str) -> Control {
    block_heading(shell.found_text(tab, index, text, true))
        .id(text)
        .role(Role::Heading)
        .aria_label(text)
        .aria_level(2)
        .text_size(fs(FontSize::Sub))
        .line_height(px(28.))
        .mt_6()
        .mb_3()
        .children(shell.views.papers[&tab].tracker(index))
}
fn milestone_row(shell: &Shell, tab: Tab, i: usize, (cells, image): Milestone) -> Control {
    let colors = shell.colors();
    let header = image.is_empty();
    let [name, owner, date] = cells;
    let at = |j: usize| ROWS_AT + i * COLUMNS + j;
    let text = |j: usize| shell.found_text(tab, at(j), cells[j], true);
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
            .children(shell.views.papers[&tab].tracker(at(j)))
    };
    row()
        .id(name)
        .role(Role::Row)
        .aria_row_index(i)
        .h(s(10))
        .px_3()
        .border_b_1()
        .border_color(c(colors.rule))
        .when(header, |x| {
            x.bg(c(colors.shade))
                .h(s(9))
                .text_size(fs(FontSize::Tiny))
                .text_color(c(colors.ink_muted))
                .font_weight(weight(Weight::Semibold))
        })
        .child(cell(div().flex_1().child(text(0)), 0, name))
        .child(cell(
            row()
                .w(relative(0.27))
                .gap_2()
                .when(!header, |x| x.child(avatar(image, 5)))
                .child(text(1)),
            1,
            owner,
        ))
        .child(cell(
            div().child(text(2)).whitespace_nowrap().w(relative(0.23)),
            2,
            date,
        ))
}
fn table(shell: &Shell, tab: Tab) -> Control {
    col()
        .id("milestones")
        .role(Role::Table)
        .aria_label(MILESTONES)
        .aria_row_count(ROWS.len())
        .aria_column_count(COLUMNS)
        .children(
            ROWS.into_iter()
                .enumerate()
                .map(|(i, milestone)| milestone_row(shell, tab, i, milestone)),
        )
}
fn task(shell: &Shell, tab: Tab, i: usize, (done, text): (bool, &'static str)) -> Control {
    let colors = shell.colors();
    let index = TASKS_AT + i;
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
                .border_color(c(colors.ink_muted))
                .when(done, |x| {
                    x.bg(c(colors.editor))
                        .child(icon(colors, "check").text_color(c(colors.paper)))
                }),
        )
        .child(shell.found_text(tab, index, text, true))
        .children(shell.views.papers[&tab].tracker(index))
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
const TOOLS: [(&str, &str, &str); 2] = [
    ("find-document", "Find in document", "search"),
    ("copy-document", "Copy document text", "copy"),
];

impl Paper {
    fn focused_tool(&self, w: &Window) -> Option<usize> {
        self.tools.iter().position(|handle| handle.is_focused(w))
    }

    fn toolbar(&self, colors: Colors, tab: Tab, w: &Window, cx: &Context<Shell>) -> Control {
        if let Some(index) = self.focused_tool(w) {
            self.entry.set(index);
        }
        row()
            .id("document-tools")
            .stable(view_id(tab, "document-tools"))
            .role(Role::Toolbar)
            .aria_label("Document tools")
            .aria_orientation(accesskit::Orientation::Horizontal)
            .on_key_down(cx.listener(move |shell, event, w, cx| {
                shell.tool_key(tab, event, w, cx);
            }))
            .h(s(12))
            .px_4()
            .gap_1()
            .flex_none()
            .border_b_1()
            .border_color(c(colors.border))
            .child(tiny("Read only").mr_auto())
            .children(TOOLS.into_iter().enumerate().map(|(i, (id, name, glyph))| {
                let handle = self.tools[i].clone().tab_stop(i == self.entry.get());
                row()
                    .id(id)
                    .stable(view_id(tab, id))
                    .role(Role::Button)
                    .aria_label(name)
                    .track_focus(&handle)
                    .size(s(8))
                    .justify_center()
                    .rounded(s(1))
                    .cursor_pointer()
                    .hover(|x| x.bg(c(colors.surface_3)))
                    .focus_visible(|x| x.shadow(ring(colors)))
                    .child(icon(colors, glyph))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if i == 0 {
                            if let Some(owner) = s.workspace.root().owner(tab) {
                                s.workspace.focus(owner);
                                s.open_find(None, w, cx);
                            }
                        } else {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                blocks().collect::<Vec<_>>().join("\n"),
                            ));
                            s.speak("Document copied", cx);
                        }
                    }))
            }))
    }
}

impl Shell {
    fn tool_key(&mut self, tab: Tab, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let paper = &self.views.papers[&tab];
        let Some(i) = paper.focused_tool(w) else {
            return;
        };
        let m = e.keystroke.modifiers;
        if m.shift || m.control || m.alt || m.platform {
            return;
        }
        let key = e.keystroke.key.as_str();
        let n = TOOLS.len();
        let next = match key {
            "left" => (i + n - 1) % n,
            "right" => (i + 1) % n,
            "home" => 0,
            "end" => n - 1,
            _ => return,
        };
        w.focus(&paper.tools[next], cx);
        self.record(key, Point::default(), w, cx);
        cx.notify();
        cx.stop_propagation();
    }
}
fn introduction(shell: &Shell, tab: Tab, cx: &Context<Shell>) -> Div {
    let text = INTRODUCTION;
    let colors = shell.colors();
    let focused = shell.workspace.current().active() == tab;
    let phrase = "plan a route, save a map, and find their way back";
    let start = text.find(phrase).unwrap();
    let selection = text.find("without a signal").unwrap();
    let marks = [
        (
            start..start + phrase.len(),
            HighlightStyle {
                background_color: Some(c(colors.highlight).into()),
                ..Default::default()
            },
        ),
        (
            selection..text.len() - 1,
            HighlightStyle {
                font_weight: Some(weight(Weight::Semibold)),
                background_color: Some(
                    c(if focused {
                        colors.selection
                    } else {
                        colors.rule
                    })
                    .into(),
                ),
                ..Default::default()
            },
        ),
    ];
    let found = shell.found_ranges(tab, INTRODUCTION_AT, text, true);
    let paragraph = StyledText::new(text).with_highlights(layered(&marks, &found));
    div()
        .relative()
        .line_height(px(21.))
        .child(paragraph)
        .children(shell.views.papers[&tab].tracker(INTRODUCTION_AT))
        .child(
            control(colors, "anchor", "Go to Theo Park’s message at 10:25")
                .stable(view_id(tab, "anchor"))
                .track_focus(&shell.views.papers[&tab].anchor)
                .absolute()
                .left(-s(7))
                .top_5()
                .size(s(6))
                .border_0()
                .bg(c(colors.highlight))
                .when(tab == ROADMAP, |x| x.child(shell.anchor.marker()))
                .on_click(cx.listener(move |shell, _, w, cx| shell.follow_thread(tab, w, cx)))
                .child(icon(colors, "comment").text_color(c(colors.ink))),
        )
}
fn byline(shell: &Shell, tab: Tab) -> Div {
    let colors = shell.colors();
    let text = |index: usize, text: &'static str| {
        div()
            .child(shell.found_text(tab, index, text, true))
            .whitespace_nowrap()
            .text_size(fs(FontSize::Tiny))
            .children(shell.views.papers[&tab].tracker(index))
    };
    row()
        .mt_1()
        .mb_4()
        .gap_2()
        .text_color(c(colors.ink_muted))
        .child(avatar("nina", 5))
        .child(text(AUTHOR_AT, AUTHOR))
        .child(div().mx_2().w(px(1.)).h(s(4)).bg(c(colors.rule)))
        .child(text(PERIOD_AT, PERIOD))
}
fn document_title(shell: &Shell, tab: Tab) -> Control {
    block_heading(shell.found_text(tab, TITLE_AT, TITLE, true))
        .id("title")
        .role(Role::Heading)
        .aria_label(TITLE)
        .aria_level(1)
        .mt_4()
        .text_size(fs(FontSize::Title))
        .line_height(px(44.))
        .children(shell.views.papers[&tab].tracker(TITLE_AT))
}
impl Shell {
    fn paper(&self, tab: Tab, cx: &Context<Self>) -> Control {
        let colors = self.colors();
        col()
            .id("paper")
            .stable(view_id(tab, "paper"))
            .role(Role::Article)
            .aria_label("Q3 roadmap, read only")
            .aria_description(INTRODUCTION)
            .track_focus(&self.views.papers[&tab].focus)
            .flex_none()
            .w_full()
            .bg(c(colors.paper))
            .text_color(c(colors.ink))
            .shadow(elevation(colors))
            .rounded(s(1))
            .focus_visible(|x| {
                x.shadow(vec![
                    BoxShadow::new(px(0.), px(0.), c(colors.paper_focus).into())
                        .spread_radius(px(4.))
                        .inset(),
                ])
            })
            .px_8()
            .pt_7()
            .pb_12()
            .child(art("valley").w_full().h(px(115.)).rounded(s(1)))
            .child(thread::fold(colors, colors.backdrop, 4))
            .child(document_title(self, tab))
            .child(byline(self, tab))
            .child(introduction(self, tab, cx))
            .child(sub(self, tab, MILESTONES_AT, MILESTONES))
            .child(table(self, tab))
            .child(sub(self, tab, FIELD_TRIP_AT, FIELD_TRIP))
            .children(
                TASKS
                    .into_iter()
                    .enumerate()
                    .map(|(i, item)| task(self, tab, i, item)),
            )
    }
    pub(super) fn document(&self, tab: Tab, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.colors();
        col()
            .flex_1()
            .min_h_0()
            .bg(c(colors.surface_1))
            .text_color(c(colors.text_muted))
            .child(self.views.papers[&tab].toolbar(colors, tab, w, cx))
            .children(self.find_bar(tab, cx))
            .child(
                col()
                    .flex_1()
                    .min_h_0()
                    .bg(c(colors.backdrop))
                    .id("page-scroll")
                    .track_scroll(&self.views.papers[&tab].scroll)
                    .overflow_y_scroll()
                    .px_5()
                    .pt_5()
                    .child(self.paper(tab, cx)),
            )
    }
}
