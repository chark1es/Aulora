//! Adapted from GPUI 0.3.0 examples/input.rs, Copyright 2022 - 2025 Zed Industries, Inc.
//! Apache-2.0, see GPUI-LICENSE-APACHE. Adds Aulora styling, accessibility,
//! caret scrolling and composer-specific key bindings.
use super::*;
// The parent callback runs immediately after its child prepaints. Use the
// current shaped line, including the scroll offset, never the previous paint.
type RunLayout = Rc<RefCell<Option<(ShapedLine, Bounds<Pixels>)>>>;

fn boundaries(text: &str) -> Vec<usize> {
    let mut bytes = vec![];
    for (i, g) in text.grapheme_indices(true) {
        if g.len() <= u8::MAX as usize {
            bytes.push(i);
        } else {
            // AccessKit character lengths are u8. Preserve every byte even
            // for pathological clusters with hundreds of combining marks.
            bytes.extend(g.char_indices().map(|(j, _)| i + j));
        }
    }
    bytes.push(text.len());
    bytes
}

fn text_run(
    text: &str,
    line: &ShapedLine,
    bounds: Bounds<Pixels>,
    scale: f32,
    bytes: &[usize],
) -> accesskit::Node {
    let mut node = accesskit::Node::new(accesskit::Role::TextRun);
    node.set_value(text);
    node.set_text_direction(accesskit::TextDirection::LeftToRight);
    let offsets: Vec<_> = bytes
        .iter()
        .map(|&i| line.x_for_index(i).as_f32() * scale)
        .collect();
    node.set_character_lengths(
        bytes
            .windows(2)
            .map(|p| (p[1] - p[0]) as u8)
            .collect::<Vec<_>>(),
    );
    node.set_character_positions(&offsets[..offsets.len() - 1]);
    node.set_character_widths(offsets.windows(2).map(|p| p[1] - p[0]).collect::<Vec<_>>());
    let x0 = bounds.left().as_f32() * scale;
    node.set_bounds(accesskit::Rect {
        x0: x0.into(),
        x1: (x0 + offsets.last().unwrap()).into(),
        y0: (bounds.top().as_f32() * scale).into(),
        y1: (bounds.bottom().as_f32() * scale).into(),
    });
    node
}

struct TextElement {
    layout: RunLayout,
    input: Entity<TextInput>,
}

struct PrepaintState {
    bounds: Bounds<Pixels>,
    line: Option<ShapedLine>,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

fn marked_runs(run: TextRun, marked_range: Option<&Range<usize>>) -> Vec<TextRun> {
    if let Some(marked_range) = marked_range {
        vec![
            TextRun {
                len: marked_range.start,
                ..run.clone()
            },
            TextRun {
                len: marked_range.end - marked_range.start,
                underline: Some(UnderlineStyle {
                    color: Some(run.color),
                    thickness: px(1.0),
                    wavy: false,
                }),
                ..run.clone()
            },
            TextRun {
                len: run.len - marked_range.end,
                ..run
            },
        ]
        .into_iter()
        .filter(|run| run.len > 0)
        .collect()
    } else {
        vec![run]
    }
}

fn shape(input: &TextInput, window: &Window) -> ShapedLine {
    let content = input.content.clone();
    let style = window.text_style();

    let (display_text, text_color) = if content.is_empty() {
        (
            input.placeholder.clone(),
            rgb(aulora_tokens::TEXT_MUTED.0).into(),
        )
    } else {
        (content, style.color)
    };

    let run = TextRun {
        len: display_text.len(),
        font: style.font(),
        color: text_color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let runs = marked_runs(run, input.marked_range.as_ref());
    let font_size = style.font_size.to_pixels(window.rem_size());
    window
        .text_system()
        .shape_line(display_text, font_size, &runs, None)
}
fn selection_quads(
    line: &ShapedLine,
    bounds: Bounds<Pixels>,
    cursor_pos: Pixels,
    selected_range: Range<usize>,
) -> (Option<PaintQuad>, Option<PaintQuad>) {
    if selected_range.is_empty() {
        (
            None,
            Some(fill(
                Bounds::new(
                    point(bounds.left() + cursor_pos, bounds.top()),
                    size(px(2.), bounds.bottom() - bounds.top()),
                ),
                rgb(aulora_tokens::ACCENT.0),
            )),
        )
    } else {
        (
            Some(fill(
                Bounds::from_corners(
                    point(
                        bounds.left() + line.x_for_index(selected_range.start),
                        bounds.top(),
                    ),
                    point(
                        bounds.left() + line.x_for_index(selected_range.end),
                        bounds.bottom(),
                    ),
                ),
                rgba(0xff9b6855),
            )),
            None,
        )
    }
}
impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let selected_range = input.selected_range.clone();
        let cursor = input.cursor_offset();
        let line = shape(input, window);
        let cursor_pos = line.x_for_index(cursor);
        let mut bounds = bounds;
        bounds.origin.x -= (cursor_pos + px(2.) - bounds.size.width).max(px(0.));
        let (selection, cursor) = selection_quads(&line, bounds, cursor_pos, selected_range);
        self.layout.replace(Some((line.clone(), bounds)));
        PrepaintState {
            bounds,
            line: Some(line),
            cursor,
            selection,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        viewport: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let bounds = prepaint.bounds;
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(viewport, self.input.clone()),
            cx,
        );
        if let Some(selection) = prepaint.selection.take() {
            window.paint_quad(selection)
        }
        let line = prepaint.line.take().unwrap();
        line.paint(
            bounds.origin,
            window.line_height(),
            gpui::TextAlign::Left,
            None,
            window,
            cx,
        )
        .unwrap();

        if focus_handle.is_focused(window)
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }

        self.input.update(cx, |input, _cx| {
            input.last_layout = Some(line);
            input.viewport = Some(viewport);
            input.text_x = bounds.left();
        });
    }
}

impl TextInput {
    fn editor(&self, cx: &Context<Self>) -> crate::Control {
        div()
            .flex()
            .when(self.marked_range.is_none(), |x| x.key_context("TextInput"))
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::show_character_palette))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .id("composer-input")
            .stable(self.id.clone())
            .role(gpui::Role::TextInput)
            .when(self.id == "query", |x| {
                x.role(gpui::Role::EditableComboBox).aria_expanded(true)
            })
            .aria_label(self.placeholder.clone())
            .aria_placeholder(self.placeholder.clone())
            .aria_value(self.content.clone())
    }
    #[cfg(test)]
    fn describe_selection(parent: &mut accesskit::Node) {
        crate::mirror_id(parent);
        let s = parent.text_selection().unwrap();
        parent.set_role_description(format!(
            "{}:{}",
            s.anchor.character_index, s.focus.character_index
        ));
    }
    fn selection_anchor(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.end
        } else {
            self.selected_range.start
        }
    }
    fn accessible_editor(
        &self,
        current: RunLayout,
        scale: f32,
        cx: &Context<Self>,
    ) -> crate::Control {
        let text = self.content.clone();
        let focus = self.cursor_offset();
        let anchor = self.selection_anchor();
        let entity = cx.weak_entity();
        let run_id = Rc::new(std::cell::Cell::new(None));
        let expected_id = run_id.clone();
        self.editor(cx)
            .a11y_synthetic_children(move |builder| {
                let Some((line, bounds)) = current.take() else {
                    return;
                };
                let bytes = boundaries(&text);
                let node = builder.synthetic_node_id("draft");
                run_id.set(Some(node));
                let position = |offset| TextPosition {
                    node,
                    character_index: bytes.partition_point(|&i| i < offset),
                };
                let selection = TextSelection {
                    anchor: position(anchor),
                    focus: position(focus),
                };
                let run = text_run(&text, &line, bounds, scale, &bytes);
                builder.push_child(node, run);
                let parent = builder.parent_node();
                parent.set_text_selection(selection);
                #[cfg(test)]
                Self::describe_selection(parent);
            })
            .on_a11y_action(accesskit::Action::SetTextSelection, move |data, w, cx| {
                let Some(accesskit::ActionData::SetTextSelection(s)) = data else {
                    return;
                };
                if Some(s.anchor.node) != expected_id.get() || s.anchor.node != s.focus.node {
                    return;
                }
                let _ = entity.update(cx, |field, cx| {
                    field.select_characters(s, w, cx);
                });
            })
    }
    fn select_characters(&mut self, s: &TextSelection, w: &Window, cx: &mut Context<Self>) {
        let bytes = boundaries(&self.content);
        if let (Some(&anchor), Some(&focus)) = (
            bytes.get(s.anchor.character_index),
            bytes.get(s.focus.character_index),
        ) {
            self.move_to(anchor, w, cx);
            self.select_to(focus, w, cx);
        }
    }
}
impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layout = RunLayout::default();
        self.accessible_editor(layout.clone(), window.scale_factor(), cx)
            .overflow_hidden()
            .w_full()
            .h(px(24.))
            .line_height(px(22.))
            .text_size(super::super::fs(if self.id.starts_with("composer") {
                super::super::FontSize::Copy
            } else {
                super::super::FontSize::Ui
            }))
            .child(TextElement {
                input: cx.entity(),
                layout,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scrolled_draft_hit_and_run_geometry() {
        let (mut view, shell) = crate::tests::shell();
        let input = view.update(|w, cx| {
            let input = shell.read(cx).input.clone();
            input.update(cx, |field, cx| {
                field.replace_text_in_range(
                    None,
                    &format!("{}Map", "🌲e\u{301}".repeat(100)),
                    w,
                    cx,
                )
            });
            input
        });
        view.run_until_parked();
        view.update(|w, cx| {
            input.update(cx, |field, cx| {
                let viewport = field.viewport.unwrap();
                assert!(field.text_x < viewport.left() - viewport.size.width);
                let line = field.last_layout.as_ref().unwrap();
                let bytes = boundaries(&field.content);
                let run = text_run(
                    &field.content,
                    line,
                    Bounds::new(point(field.text_x, viewport.top()), viewport.size),
                    2.,
                    &bytes,
                );
                assert_eq!(run.character_lengths().len(), 203);
                assert_eq!(&run.character_lengths()[..2], &[4, 3]);
                let i = field.content.len() - 1;
                let p = point(field.text_x + line.x_for_index(i), viewport.center().y);
                assert!(
                    (run.bounds().unwrap().x0 as f32 + run.character_positions().unwrap()[202]
                        - p.x.as_f32() * 2.)
                        .abs()
                        < 0.01
                );
                assert_eq!(field.character_index_for_point(p, w, cx), Some(402));
                assert_eq!(
                    field.character_index_for_point(point(viewport.left() - px(1.), p.y), w, cx),
                    None
                );
            })
        });
    }
}
