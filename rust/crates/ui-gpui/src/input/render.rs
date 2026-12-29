//! Adapted from GPUI 0.3.0 examples/input.rs, Copyright 2022 - 2025 Zed Industries, Inc.
//! Apache-2.0, see GPUI-LICENSE-APACHE. Adds Aulora styling, accessibility,
//! caret scrolling and composer-specific key bindings.
use super::*;
// The parent callback runs immediately after its child prepaints. Use the
// current lines, including the scroll offset, never the previous paint.
type RunLayout = Rc<RefCell<Option<Drawn>>>;

/// The lines, and where on screen they are.
struct Drawn {
    lines: Rc<Lines>,
    origin: Point<Pixels>,
    height: Pixels,
}

impl Drawn {
    fn line(&self, i: usize) -> Bounds<Pixels> {
        let top = self.origin.y + self.height * i as f32;
        Bounds::new(point(self.origin.x, top), size(px(0.), self.height))
    }
    fn part(&self, i: usize, part: &Range<Pixels>) -> Bounds<Pixels> {
        let line = self.line(i);
        Bounds::from_corners(
            point(line.left() + part.start, line.top()),
            point(line.left() + part.end, line.bottom()),
        )
    }
}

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

/// One run of `text` that reads in a single direction. `bytes` holds the
/// boundaries of its characters. AccessKit measures from the run's reading edge.
/// `breaks` if it ends with a line break, which has no width.
fn text_run(
    text: &str,
    line: &VisualLine,
    bounds: Bounds<Pixels>,
    scale: f32,
    bytes: &[usize],
    breaks: bool,
) -> accesskit::Node {
    let run = bytes[0]..bytes[bytes.len() - 1];
    let shown = &bytes[..bytes.len() - usize::from(breaks)];
    let (extent, rtl) = line.extent(&(shown[0]..shown[shown.len() - 1]));
    let mut node = accesskit::Node::new(accesskit::Role::TextRun);
    node.set_value(&text[run]);
    node.set_text_direction(if rtl {
        accesskit::TextDirection::RightToLeft
    } else {
        accesskit::TextDirection::LeftToRight
    });
    let (mut positions, mut widths): (Vec<_>, Vec<_>) = shown[..shown.len() - 1]
        .iter()
        .map(|&i| {
            let character = line.character(i);
            let position = if rtl {
                extent.end - character.end
            } else {
                character.start - extent.start
            };
            (
                position.as_f32() * scale,
                (character.end - character.start).as_f32() * scale,
            )
        })
        .unzip();
    if breaks {
        positions.push((extent.end - extent.start).as_f32() * scale);
        widths.push(0.);
    }
    node.set_character_lengths(
        bytes
            .windows(2)
            .map(|p| (p[1] - p[0]) as u8)
            .collect::<Vec<_>>(),
    );
    node.set_character_positions(positions);
    node.set_character_widths(widths);
    node.set_bounds(accesskit::Rect {
        x0: ((bounds.left() + extent.start).as_f32() * scale).into(),
        x1: ((bounds.left() + extent.end).as_f32() * scale).into(),
        y0: (bounds.top().as_f32() * scale).into(),
        y1: (bounds.bottom().as_f32() * scale).into(),
    });
    node
}

/// Source ranges that each read in one direction, with their character
/// boundaries.
fn run_boundaries(text: &str, runs: Vec<Range<usize>>) -> Vec<Vec<usize>> {
    runs.into_iter()
        .map(|run| {
            boundaries(&text[run.clone()])
                .into_iter()
                .map(|i| run.start + i)
                .collect()
        })
        .collect()
}

struct TextElement {
    layout: RunLayout,
    input: Entity<TextInput>,
    /// What the last measurement made of the text, and for which width.
    measured: Rc<RefCell<Option<(Pixels, Shaped)>>>,
}

struct PrepaintState {
    origin: Point<Pixels>,
    scroll: Pixels,
    shaped: Shaped,
    cursor: Option<PaintQuad>,
    selection: Vec<PaintQuad>,
    /// Where the text being composed draws, by line.
    marked: Vec<(usize, Vec<Range<Pixels>>)>,
}

/// How far the lines have to be scrolled so that the caret's line is in view.
fn scroll_to(caret: Range<Pixels>, scroll: Pixels, view: Pixels) -> Pixels {
    scroll.min(caret.start).max(caret.end - view)
}

fn selection_quads(input: &TextInput, drawn: &Drawn) -> Vec<PaintQuad> {
    /// A line without text shows that it is selected with this.
    const EMPTY: Pixels = px(4.);
    let range = &input.selected_range;
    if range.is_empty() {
        return vec![];
    }
    let color = crate::ca(input.colors.get().field_selection);
    // One selection can cover separate places in mixed-direction text.
    let spans = drawn.lines.spans(range).into_iter();
    let spans = spans.flat_map(|(i, spans)| spans.into_iter().map(move |span| (i, span)));
    let empty = drawn.lines.iter().enumerate().filter_map(|(i, line)| {
        let at = line.bytes();
        (at.is_empty() && range.contains(&at.start)).then_some((i, px(0.)..EMPTY))
    });
    let parts = spans.chain(empty);
    parts
        .map(|(i, part)| fill(drawn.part(i, &part), color))
        .collect()
}
/// GPUI's own underline walks glyphs in source order and paints the wrong text
/// when they run right to left. Its position and style are otherwise the same.
fn paint_marked(
    spans: Vec<Range<Pixels>>,
    line: &ShapedLine,
    origin: Point<Pixels>,
    window: &mut Window,
) {
    let y = gpui::underline_y_offset(window.line_height(), line.ascent, line.descent);
    let style = UnderlineStyle {
        color: Some(window.text_style().color),
        thickness: px(1.0),
        wavy: false,
    };
    for span in spans {
        window.paint_underline(
            point(origin.x + span.start, origin.y + y),
            span.end - span.start,
            &style,
        );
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
        let height = window.line_height();
        let input = self.input.read(cx);
        if input.rows == 1 || input.hidden {
            style.size.height = height.into();
            return (window.request_layout(style, [], cx), ());
        }
        let (rows, input, measured) = (input.rows, self.input.clone(), self.measured.clone());
        let text = window.text_style();
        let layout = window.request_measured_layout(style, move |known, available, window, cx| {
            let available = match available.width {
                AvailableSpace::Definite(width) => Some(width),
                _ => None,
            };
            let width = known.width.or(available);
            let shaped = Shaped::new(input.read(cx), &text, width, window, cx);
            let lines = shaped.lines.len().min(rows);
            if let Some(width) = width {
                measured.replace(Some((width, shaped)));
            }
            size(width.unwrap_or_default(), height * lines as f32)
        });
        (layout, ())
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
        let height = window.line_height();
        let view = bounds.size;
        // Layout rounds, and the same text shouldn't break differently for that.
        let measured = self.measured.take();
        let measured = measured.filter(|(width, _)| (*width - view.width).abs() < px(1.));
        let shaped = measured.map(|(_, shaped)| shaped).unwrap_or_else(|| {
            Shaped::new(input, &window.text_style(), Some(view.width), window, cx)
        });
        let lines = shaped.visual();
        let caret = input.caret();
        let (line, x) = (lines.at(caret), lines.x(caret));
        let most = (height * lines.count() as f32 - view.height).max(px(0.));
        let mut scroll = input.scroll;
        if input.follow {
            let top = height * line as f32;
            scroll = scroll_to(top..top + height, scroll, view.height);
        }
        let scroll = scroll.clamp(px(0.), most);
        let aside = if input.rows == 1 || input.hidden {
            (x + shape::CARET - view.width).max(px(0.))
        } else {
            px(0.)
        };
        let drawn = Drawn {
            lines,
            origin: point(bounds.left() - aside, bounds.top() - scroll),
            height,
        };
        let marked = input.marked_range.as_ref();
        let marked = marked.map_or_else(Vec::new, |range| drawn.lines.spans(range));
        let cursor = input.selected_range.is_empty().then(|| {
            let accent = crate::c(input.colors.get().accent);
            fill(drawn.part(line, &(x..x + shape::CARET)), accent)
        });
        let selection = selection_quads(input, &drawn);
        let origin = drawn.origin;
        self.layout.replace(Some(drawn));
        PrepaintState {
            origin,
            scroll,
            shaped,
            cursor,
            selection,
            marked,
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
        let origin = prepaint.origin;
        let height = window.line_height();
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(viewport, self.input.clone()),
            cx,
        );
        for selection in prepaint.selection.drain(..) {
            window.paint_quad(selection)
        }
        let at = |i: usize| point(origin.x, origin.y + height * i as f32);
        for (i, (_, line)) in prepaint.shaped.lines.iter().enumerate() {
            let top = at(i).y;
            // A long draft has many more lines than are in view.
            if top < viewport.bottom() && top + height > viewport.top() {
                line.paint(at(i), height, gpui::TextAlign::Left, None, window, cx)
                    .unwrap();
            }
        }
        for (i, spans) in prepaint.marked.drain(..) {
            paint_marked(spans, &prepaint.shaped.lines[i].1, at(i), window);
        }

        if focus_handle.is_focused(window)
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }

        let (shaped, scroll) = (prepaint.shaped.clone(), prepaint.scroll);
        let style = window.text_style();
        self.input.update(cx, |input, _cx| {
            input.last_layout = Some(shaped);
            input.style = Some(style);
            input.line_height = height;
            input.viewport = Some(viewport);
            input.text_x = origin.x;
            input.text_y = origin.y;
            input.scroll = scroll;
        });
    }
}

impl TextInput {
    /// Whether it can have more than one line.
    fn is_area(&self) -> bool {
        self.rows > 1 && !self.hidden
    }
    fn editor(&self, cx: &Context<Self>) -> crate::Control {
        div()
            .flex()
            // Without `TextInput` the keys go to the input method that composes. `Typing` always
            // stands there: see `Shell::talk_down`.
            .key_context(match (self.marked_range.is_some(), self.is_area()) {
                (true, _) => "Typing",
                (false, true) if self.enters => "Typing TextInput TextArea TextPage",
                (false, true) => "Typing TextInput TextArea",
                (false, false) => "Typing TextInput",
            })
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
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_word_right))
            .on_action(cx.listener(Self::delete_to_start))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::show_character_palette))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::top))
            .on_action(cx.listener(Self::bottom))
            .on_action(cx.listener(Self::new_line))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .id("composer-input")
            .stable(self.id.clone())
            .role(if self.hidden {
                gpui::Role::PasswordInput
            } else if self.is_area() {
                gpui::Role::MultilineTextInput
            } else {
                gpui::Role::TextInput
            })
            .when(self.id == "query", |x| {
                x.role(gpui::Role::EditableComboBox).aria_expanded(true)
            })
            .aria_label(self.label.as_ref().unwrap_or(&self.placeholder).clone())
            .aria_placeholder(self.placeholder.clone())
            .aria_value(self.shown())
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
    fn selection_anchor(&self) -> Caret {
        if self.selected_range.is_empty() {
            self.caret()
        } else if self.selection_reversed {
            self.selected_range.end.into()
        } else {
            Caret {
                offset: self.selected_range.start,
                leading: true,
            }
        }
    }
    fn accessible_editor(
        &self,
        current: RunLayout,
        scale: f32,
        cx: &Context<Self>,
    ) -> crate::Control {
        let current_text = self.content.clone();
        let text = if self.is_area() {
            current_text.clone()
        } else {
            self.shown()
        };
        let hidden = self.hidden;
        let focus = self.caret();
        let anchor = self.selection_anchor();
        let entity = cx.weak_entity();
        let runs: Rc<RefCell<Vec<AccessibleRun>>> = Rc::default();
        let current_runs = runs.clone();
        self.editor(cx)
            .a11y_synthetic_children(move |builder| {
                let Some(drawn) = current.take().filter(|_| !hidden) else {
                    // A password has no text to read out or to move in.
                    #[cfg(test)]
                    crate::mirror_id(builder.parent_node());
                    return;
                };
                // Assistive technology reads runs in source order. Each run has
                // one direction, so mixed text needs several. A line break
                // belongs to the last run of its line.
                let mut shown: Vec<AccessibleRun> = vec![];
                for (i, line) in drawn.lines.iter().enumerate() {
                    let end = line.bytes().end;
                    let breaks = text[end..].starts_with('\n');
                    let mut runs = run_boundaries(&text, line.runs());
                    if breaks && let Some(last) = runs.last_mut() {
                        last.push(end + 1);
                    }
                    let first = shown.len();
                    let ids = first..first + runs.len();
                    let id = |i: usize| match i {
                        0 => builder.synthetic_node_id("draft"),
                        _ => builder.synthetic_node_id(("draft", i)),
                    };
                    let ids: Vec<_> = ids.map(id).collect();
                    let last = ids.len() - 1;
                    for (at, bytes) in runs.into_iter().enumerate() {
                        let breaks = breaks && at == last;
                        let mut run = text_run(&text, &line, drawn.line(i), scale, &bytes, breaks);
                        if at > 0 {
                            run.set_previous_on_line(ids[at - 1]);
                        }
                        if at < last {
                            run.set_next_on_line(ids[at + 1]);
                        }
                        builder.push_child(ids[at], run);
                        shown.push((ids[at], bytes));
                    }
                }
                let parent = builder.parent_node();
                parent.set_text_selection(TextSelection {
                    anchor: text_position(&text, &shown, anchor),
                    focus: text_position(&text, &shown, focus),
                });
                #[cfg(test)]
                Self::describe_selection(parent);
                runs.replace(shown);
            })
            .on_a11y_action(accesskit::Action::SetTextSelection, move |data, w, cx| {
                let Some(accesskit::ActionData::SetTextSelection(s)) = data else {
                    return;
                };
                let runs = current_runs.borrow();
                let (Some(anchor), Some(focus)) =
                    (text_caret(&runs, &s.anchor), text_caret(&runs, &s.focus))
                else {
                    return;
                };
                let _ = entity.update(cx, |field, cx| {
                    // These offsets belong to the text in the last frame.
                    if field.content == current_text {
                        field.move_to(anchor, w, cx);
                        field.select_to(focus, w, cx);
                    }
                });
            })
    }
}

type AccessibleRun = (accesskit::NodeId, Vec<usize>);

/// Where runs meet, `leading` picks the later one, as it does for the caret.
/// After a line break it is always the later one.
fn text_position(text: &str, runs: &[AccessibleRun], caret: Caret) -> TextPosition {
    let leading = caret.leading || text[..caret.offset].ends_with('\n');
    let i = runs
        .iter()
        .position(|(_, bytes)| {
            let end = bytes[bytes.len() - 1];
            caret.offset < end || (caret.offset == end && !leading)
        })
        .unwrap_or(runs.len() - 1);
    let (node, bytes) = &runs[i];
    TextPosition {
        node: *node,
        character_index: bytes.partition_point(|&i| i < caret.offset),
    }
}

fn text_caret(runs: &[AccessibleRun], position: &TextPosition) -> Option<Caret> {
    let (_, bytes) = runs.iter().find(|(node, _)| *node == position.node)?;
    Some(Caret {
        offset: *bytes.get(position.character_index)?,
        leading: position.character_index == 0,
    })
}
impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.end_with_focus(window, cx);
        let layout = RunLayout::default();
        self.accessible_editor(layout.clone(), window.scale_factor(), cx)
            .overflow_hidden()
            .w_full()
            .map(|x| {
                if self.is_area() {
                    x.min_h(crate::d(24.))
                } else {
                    x.h(crate::d(24.))
                }
            })
            .line_height(crate::d(22.))
            .text_size(super::super::fs(if self.id.starts_with("composer") {
                super::super::FontSize::Copy
            } else {
                super::super::FontSize::Ui
            }))
            .child(TextElement {
                input: cx.entity(),
                layout,
                measured: Rc::default(),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lines of the last frame.
    fn drawn(field: &TextInput) -> Rc<Lines> {
        field.last_layout.as_ref().unwrap().visual()
    }
    fn width(field: &TextInput) -> Pixels {
        field.last_layout.as_ref().unwrap().lines[0].1.width()
    }

    #[test]
    fn a_field_made_after_a_theme_change_draws_with_it() {
        let (mut view, shell) = crate::tests::shell();
        view.update(|w, cx| {
            shell.update(cx, |shell, cx| {
                shell.use_theme(aulora_tokens::Theme::Light, cx);
                shell.navigate(crate::fixture::GENERAL, w, cx);
            })
        });
        view.run_until_parked();
        view.update(|w, cx| {
            w.draw(cx).clear(cx);
            let shell = shell.read(cx);
            let made = shell.editor(shell.workspace.current().active());
            assert!(*made != shell.input);
            for field in [made, &shell.search] {
                assert_eq!(field.read(cx).colors.get(), &aulora_tokens::LIGHT);
            }
        });
    }
    #[test]
    fn scrolled_draft_hit_and_run_geometry() {
        let (mut view, shell) = crate::tests::shell();
        let input = view.update(|w, cx| {
            let input = shell.read(cx).input.clone();
            input.update(cx, |field, cx| {
                field.rows = 1;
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
                let line = &field.last_layout.as_ref().unwrap().lines[0].1;
                let lines = drawn(field);
                let bytes = boundaries(&field.content);
                let run = text_run(
                    &field.content,
                    &lines.iter().next().unwrap(),
                    Bounds::new(point(field.text_x, viewport.top()), viewport.size),
                    2.,
                    &bytes,
                    false,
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

    fn draft(text: &str) -> (gpui::VisualTestContext, Entity<TextInput>) {
        let (mut view, shell) = crate::tests::shell();
        let input = view.update(|w, cx| {
            let input = shell.read(cx).input.clone();
            input.update(cx, |field, cx| {
                field.replace_text_in_range(None, text, w, cx)
            });
            input
        });
        view.run_until_parked();
        (view, input)
    }

    #[test]
    fn arrows_follow_the_screen_in_right_to_left_text() {
        let (mut view, input) = draft("אבג");
        // Offsets are bytes. Each letter has two.
        for (key, range) in [
            ("home", 0..0),
            ("right", 0..0),
            ("left", 2..2),
            ("shift-left", 2..4),
            ("right", 2..2),
            ("shift-left", 2..4),
            ("left", 4..4),
            ("left", 6..6),
            ("left", 6..6),
            ("right", 4..4),
            ("end", 6..6),
        ] {
            view.simulate_keystrokes(key);
            view.run_until_parked();
            input.read_with(&view, |field, _| {
                assert_eq!(field.selected_range, range, "{key}");
            });
        }
        input.read_with(&view, |field, _| {
            let line = drawn(field);
            let x = |offset: usize| line.x(offset.into());
            assert!(x(0) > x(2) && x(2) > x(4) && x(4) > x(6));
        });
        // Deletion follows the text: backspace removes the letter before.
        view.simulate_keystrokes("left right backspace");
        input.read_with(&view, |field, _| assert_eq!(field.content.as_ref(), "אג"));
        view.simulate_keystrokes("home delete");
        input.read_with(&view, |field, _| assert_eq!(field.content.as_ref(), "ג"));
    }

    #[test]
    fn shift_selects_the_letter_across_a_direction_change() {
        let (mut view, input) = draft("aא");
        view.simulate_keystrokes("home right shift-right");
        input.read_with(&view, |field, _| {
            assert_eq!(&field.content[field.selected_range.clone()], "א");
        });
        view.simulate_keystrokes("shift-left");
        input.read_with(&view, |field, _| assert!(field.selected_range.is_empty()));
        view.simulate_keystrokes("home shift-right shift-right");
        input.read_with(&view, |field, _| assert_eq!(field.selected_range, 0..3));
        view.simulate_keystrokes("shift-left");
        input.read_with(&view, |field, _| assert_eq!(field.selected_range, 0..1));
    }

    #[test]
    fn a_click_puts_the_caret_beside_the_letter_it_hits() {
        let (mut view, input) = draft("abc אבג");
        view.update(|w, cx| {
            input.update(cx, |field, cx| {
                let viewport = field.viewport.unwrap();
                let lines = drawn(field);
                let line = lines.iter().next().unwrap();
                for (byte, letter) in field.content.clone().char_indices() {
                    let drawn = line.character(byte);
                    let width = drawn.end - drawn.start;
                    for (x, edge) in [
                        (drawn.start + width * 0.25, drawn.start),
                        (drawn.end - width * 0.25, drawn.end),
                    ] {
                        let at = point(field.text_x + x, viewport.center().y);
                        let caret = field.caret_at(at, w, cx);
                        assert!((lines.x(caret) - edge).abs() < px(0.01), "{letter}");
                        field.move_to(caret, w, cx);
                        assert_eq!(field.caret(), caret);
                    }
                }
            })
        });
    }

    #[test]
    fn a_click_before_the_next_frame_lands_in_the_new_text() {
        let (mut view, input) = draft("abcdefgh");
        view.update(|w, cx| {
            input.update(cx, |field, cx| {
                let viewport = field.viewport.unwrap();
                let end = width(field);
                for text in ["🏔️é山", "地図"] {
                    field.replace_text_in_range(Some(0..field.content.len()), text, w, cx);
                    // Nothing is painted in between.
                    for part in 0..=20 {
                        let x = field.text_x + end * (part as f32 / 20.);
                        let caret = field.caret_at(point(x, viewport.center().y), w, cx);
                        assert!(
                            field.content.is_char_boundary(caret.offset),
                            "{text} {part}"
                        );
                        field.move_to(caret, w, cx);
                        field.select_to(0, w, cx);
                    }
                }
            })
        });
    }

    #[test]
    fn mixed_text_and_a_composition_line_up_at_every_text_size() {
        use crate::settings::{Saved, Settings};
        let (mut view, input) = draft("map ⛰️ אבג e\u{301} ");
        view.update(|w, cx| {
            input.update(cx, |field, cx| {
                field.replace_and_mark_text_in_range(None, "地図", None, w, cx)
            })
        });
        let mut last = px(0.);
        for text_size in crate::TEXT_SIZES {
            view.update(|_, cx| {
                Settings::load(
                    &Saved {
                        text_size,
                        ..Saved::default()
                    },
                    cx,
                )
            });
            view.run_until_parked();
            view.update(|w, cx| {
                input.update(cx, |field, cx| {
                    let lines = drawn(field);
                    let line = lines.iter().next().unwrap();
                    let width = width(field);
                    assert!(width > last, "{text_size}% is no wider");
                    last = width;
                    let viewport = field.viewport.unwrap();
                    for (byte, letter) in field.content.clone().char_indices() {
                        let drawn = line.character(byte);
                        let middle = drawn.start + (drawn.end - drawn.start) * 0.25;
                        let at = point(field.text_x + middle, viewport.center().y);
                        let caret = field.caret_at(at, w, cx);
                        let x = lines.x(caret);
                        assert!(
                            (x - drawn.start).abs() < px(0.02),
                            "{letter:?} at {text_size}%"
                        );
                    }
                    // The input method puts its candidates beside this.
                    let marked = field.marked_text_range(w, cx).unwrap();
                    let bounds = field.bounds_for_range(marked, viewport, w, cx).unwrap();
                    assert!(bounds.size.width > px(0.));
                    assert!(bounds.size.height <= viewport.size.height + px(1.));
                })
            });
        }
    }

    #[test]
    fn delete_removes_whole_emoji_and_accents() {
        let parts = [
            "👩\u{200d}👧\u{200d}👦",
            "e\u{301}",
            "👍🏽",
            "🇫🇷",
            "1\u{fe0f}\u{20e3}",
        ];
        let (mut view, input) = draft(&parts.concat());
        for left in (0..parts.len()).rev() {
            view.simulate_keystrokes("backspace");
            input.read_with(&view, |field, _| {
                assert_eq!(field.content.as_ref(), parts[..left].concat());
            });
        }
        view.update(|w, cx| {
            input.update(cx, |field, cx| {
                field.replace_text_in_range(None, &parts.concat(), w, cx)
            })
        });
        view.run_until_parked();
        view.simulate_keystrokes("home");
        for left in 1..=parts.len() {
            view.simulate_keystrokes("shift-right delete");
            input.read_with(&view, |field, _| {
                assert_eq!(field.content.as_ref(), parts[left..].concat());
            });
        }
    }

    #[test]
    fn composition_bounds_follow_right_to_left_text() {
        let (mut view, input) = draft("אב");
        view.update(|w, cx| {
            input.update(cx, |field, cx| {
                field.replace_and_mark_text_in_range(None, "גד", None, w, cx)
            })
        });
        view.run_until_parked();
        view.update(|w, cx| {
            input.update(cx, |field, cx| {
                let viewport = field.viewport.unwrap();
                let width = width(field);
                let marked = field.bounds_for_range(2..4, viewport, w, cx).unwrap();
                let near = |a: Pixels, b: Pixels| (a - b).abs() < px(0.01);
                assert!(near(marked.left(), field.text_x));
                assert!(marked.size.width > px(0.) && marked.size.width < width);
                // The composition starts at its right edge and the caret is at
                // its left edge.
                let start = field.bounds_for_range(2..2, viewport, w, cx).unwrap();
                assert!(near(start.left(), marked.right()));
                let caret = field.bounds_for_range(4..4, viewport, w, cx).unwrap();
                assert!(near(caret.left(), marked.left()));
                assert_eq!(
                    field.selection_bounds_for_range(2..4, viewport, w, cx),
                    [marked]
                );
            })
        });
    }

    #[test]
    fn mixed_text_has_an_accessible_run_for_each_direction() {
        let (mut view, _) = draft("abc אבג");
        view.simulate_keystrokes("home");
        view.run_until_parked();
        let snapshot = crate::tests::tree(&mut view);
        let nodes = &snapshot["nodes"];
        let composer = &nodes[snapshot["gpui_focus"].as_str().unwrap()];
        let values: Vec<_> = composer["children"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| nodes[id.as_str().unwrap()]["aria"]["value"].clone())
            .collect();
        assert_eq!(values, ["abc ", "אבג"]);
    }

    #[test]
    fn right_to_left_runs_measure_from_their_right_edge() {
        let (mut view, input) = draft("abc אבג");
        view.update(|_, cx| {
            let field = input.read(cx);
            let lines = drawn(field);
            let line = lines.iter().next().unwrap();
            let runs = run_boundaries(&field.content, line.runs());
            assert_eq!(runs, [vec![0, 1, 2, 3, 4], vec![4, 6, 8, 10]]);
            let bounds = Bounds::new(point(px(5.), px(0.)), size(px(300.), px(22.)));
            let run = text_run(&field.content, &line, bounds, 2., &runs[1], false);
            assert_eq!(
                run.text_direction(),
                Some(accesskit::TextDirection::RightToLeft)
            );
            assert_eq!(run.character_lengths(), [2, 2, 2]);
            let positions = run.character_positions().unwrap();
            let widths = run.character_widths().unwrap();
            assert_eq!(positions[0], 0.);
            assert!(positions.is_sorted() && widths.iter().all(|w| *w > 0.));
            let rect = run.bounds().unwrap();
            let start = Caret {
                offset: 4,
                leading: true,
            };
            let right = (px(5.) + lines.x(start)).as_f32() * 2.;
            assert!((rect.x1 as f32 - right).abs() < 0.01);
            assert!((rect.width() as f32 - positions[2] - widths[2]).abs() < 0.01);

            let ids = [accesskit::NodeId(1), accesskit::NodeId(2)];
            let runs: Vec<_> = ids.into_iter().zip(runs).collect();
            for (offset, leading, node, character_index) in [
                (0, false, 1, 0),
                (4, false, 1, 4),
                (4, true, 2, 0),
                (10, true, 2, 3),
            ] {
                let position = text_position(&field.content, &runs, Caret { offset, leading });
                assert_eq!(position.node, accesskit::NodeId(node));
                assert_eq!(position.character_index, character_index);
                assert_eq!(text_caret(&runs, &position).unwrap().offset, offset);
            }
        });
    }

    #[test]
    fn a_line_break_belongs_to_the_run_before_it() {
        let (mut view, input) = draft("ab\n\nc");
        view.update(|_, cx| {
            let field = input.read(cx);
            let lines = drawn(field);
            let first = lines.iter().next().unwrap();
            let run = text_run(
                &field.content,
                &first,
                Bounds::default(),
                1.,
                &[0, 1, 2, 3],
                true,
            );
            assert_eq!(run.value(), Some("ab\n"));
            assert_eq!(run.character_lengths(), [1, 1, 1]);
            assert_eq!(run.character_widths().unwrap()[2], 0.);
        });
        let snapshot = crate::tests::tree(&mut view);
        let nodes = &snapshot["nodes"];
        let composer = &nodes[snapshot["gpui_focus"].as_str().unwrap()];
        assert_eq!(composer["aria"]["role"], "MultilineTextInput");
        let children = composer["children"].as_array().unwrap().iter();
        let values: Vec<_> = children
            .map(|id| nodes[id.as_str().unwrap()]["aria"]["value"].clone())
            .collect();
        assert_eq!(values, ["ab\n", "\n", "c"]);
        // Behind a break is the start of the next line.
        let ids = [1, 2, 3].map(accesskit::NodeId);
        let runs: Vec<_> = ids
            .into_iter()
            .zip([vec![0, 1, 2, 3], vec![3, 4], vec![4, 5]])
            .collect();
        for (offset, node, index) in [(2, 1, 2), (3, 2, 0), (4, 3, 0), (5, 3, 1)] {
            let at = text_position("ab\n\nc", &runs, offset.into());
            assert_eq!((at.node.0, at.character_index), (node, index), "{offset}");
        }
    }
}
