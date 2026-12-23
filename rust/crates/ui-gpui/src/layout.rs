use super::*;

impl Shell {
    fn divider_range(split: splits::Split) -> (f64, f64, f64, f64) {
        let splits::Split { width, left, .. } = split;
        let percent = |x: f32| 100. * f64::from(x) / f64::from(width);
        let min = percent(split.min).ceil();
        let max = percent(split.max).floor();
        let (min, max) = if min > max {
            let lock = percent(left).round();
            (lock, lock)
        } else {
            (min, max)
        };
        let current = percent(left).round().clamp(min, max);
        (min, max, current, percent(16.))
    }
    fn divider_control(&self, split: splits::Split, cx: &Context<Self>) -> Control {
        let splits::Split {
            width, left, index, ..
        } = split;
        let (min, max, current, step) = Self::divider_range(split);
        let entity = cx.weak_entity();
        row()
            .id(("divider", index))
            .stable(
                [
                    "divider",
                    "divider.1",
                    "divider.2",
                    "divider.3",
                    "divider.4",
                    "divider.5",
                    "divider.6",
                ][index],
            )
            .track_focus(self.split_handle(index))
            .role(Role::Splitter)
            .aria_label("Resize panes")
            .aria_orientation(accesskit::Orientation::Vertical)
            .aria_numeric_value(current)
            .aria_value(format!("Left pane {current}%, {left:.0} pixels"))
            .aria_numeric_value_step(step)
            .aria_min_numeric_value(min)
            .aria_max_numeric_value(max)
            .on_a11y_action(AccessibleAction::SetValue, move |data, _, cx| {
                let value = match data {
                    Some(accesskit::ActionData::NumericValue(v)) => *v,
                    Some(accesskit::ActionData::Value(v)) => {
                        match v.trim_end_matches('%').parse() {
                            Ok(v) => v,
                            Err(_) => return,
                        }
                    }
                    _ => return,
                };
                let _ = entity.update(cx, |this, cx| {
                    split.resize(&mut this.workspace, value as f32 * width / 100.);
                    cx.notify()
                });
            })
    }
    fn divider(&self, split: splits::Split, w: &Window, cx: &mut Context<Self>) -> Control {
        let focused = self.split_handle(split.index).is_focused(w);
        let mut bar = self
            .divider_control(split, cx)
            .absolute()
            .left(px(split.x + split.left - 12.))
            .top_0()
            .w(s(6))
            .h_full()
            .justify_center()
            .cursor_col_resize()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, w, cx| {
                    this.remember(w, cx);
                    this.resizing = Some(split);
                    w.focus(this.split_handle(split.index), cx);
                    this.record("down", event.position, w, cx);
                    cx.notify();
                }),
            )
            .group("divider")
            .child(
                div()
                    .h_full()
                    .w(px(1.))
                    .bg(c(t::BORDER))
                    .group_hover("divider", |x| x.w(s(1)).bg(c(t::CONTROL)))
                    .when(
                        focused || self.resizing.is_some_and(|s| s.index == split.index),
                        |x| x.w(s(1)).bg(c(t::CONTROL)),
                    ),
            );
        for (action, delta) in [
            (AccessibleAction::Increment, 16.),
            (AccessibleAction::Decrement, -16.),
        ] {
            let entity = cx.weak_entity();
            bar = bar.on_a11y_action(action, move |_, _, cx| {
                let _ = entity.update(cx, |this, cx| {
                    split.resize(&mut this.workspace, split.left + delta);
                    cx.notify()
                });
            });
        }
        bar
    }
    fn pane(&self, id: Pane, width: f32, w: &Window, cx: &Context<Self>) -> Control {
        let leaf = self.workspace.root().leaf(id).unwrap();
        let tab = leaf.active();
        col()
            .id(("pane", id.0 as usize))
            .track_focus(&self.panes[&id])
            .stable(["left", "right", "pane.2", "pane.3"][id.0 as usize])
            .role(Role::Group)
            .aria_label(if self.workspace.focused() == id {
                [
                    "Left pane, focused",
                    "Right pane, focused",
                    "Pane 3, focused",
                    "Pane 4, focused",
                ][id.0 as usize]
            } else {
                ["Left pane", "Right pane", "Pane 3", "Pane 4"][id.0 as usize]
            })
            .w(px(width))
            .h_full()
            .flex_none()
            .overflow_hidden()
            .capture_any_mouse_down(cx.listener(move |this, _, w, cx| {
                this.remember(w, cx);
                this.workspace.focus(id);
                cx.notify()
            }))
            .child(self.strip(leaf, width, w, cx))
            .child(self.tab_content(tab, width, w, cx))
            .when(
                cx.has_active_drag()
                    && self.columns(self.width(w)).count < aulora_workspace::MAX_LEAVES,
                |x| {
                    x.child(self.drop_zone(id, true, cx))
                        .child(self.drop_zone(id, false, cx))
                },
            )
    }
    fn tab_content(&self, tab: Tab, width: f32, w: &Window, cx: &Context<Self>) -> Div {
        let route = self.views.routes[&tab];
        if self.detached {
            return col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_3()
                .child("Nothing is open in this pane")
                .child(
                    control("open", "Open a conversation or document")
                        .track_focus(&self.open_button)
                        .h(s(8))
                        .child("Open a conversation or document")
                        .on_click(cx.listener(|this, _, w, cx| this.palette(true, w, cx))),
                );
        }
        if route == ROADMAP {
            return self.document(tab, w, cx);
        }
        if feature(route) == DESIGN {
            let dock = width >= t::DIRECTORY_WIDTH + t::CONVERSATION_MIN;
            let overlay = !dock && self.directory_overlay == Some(tab);
            let visible = dock && !self.views.hidden.contains(&tab);
            return row()
                .relative()
                .flex_1()
                .min_h_0()
                .items_stretch()
                .when(visible, |x| x.child(self.directory(tab, w, cx)))
                .child(self.chat(tab, dock, w, cx))
                .when(overlay, |x| {
                    x.child(
                        self.directory(tab, w, cx)
                            .absolute()
                            .top(s(12))
                            .left_0()
                            .bottom_0()
                            .occlude()
                            .shadow(elevation())
                            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                this.directory_overlay = None;
                                cx.notify()
                            })),
                    )
                });
        }
        self.preview(tab)
    }
    pub(super) fn preview(&self, tab: Tab) -> Div {
        let name = navigation::title(self.views.routes[&tab]);
        col().flex_1().p_3().child(
            col()
                .id("preview")
                .stable(format!("preview.{}", tab.0))
                .track_focus(&self.views.previews[&tab])
                .role(Role::Article)
                .aria_label(name)
                .focus(|x| x.shadow(ring()))
                .flex_1()
                .items_center()
                .justify_center()
                .gap_3()
                .child(heading(name))
                .child(label("Preview unavailable in this shell").text_color(c(t::TEXT_MUTED))),
        )
    }
    pub(super) fn pane_width(&self, p: Pane, w: &Window) -> f32 {
        let width = self.width(w);
        let columns = self.columns(width);
        if columns.collapsed(width) {
            return width;
        }
        columns
            .iter()
            .find(|(id, _)| *id == p)
            .map_or(width, |(_, size)| size)
    }
    fn workspace_body(&self, width: f32, w: &Window, cx: &mut Context<Self>) -> Div {
        let columns = self.columns(width);
        let mut body = row().relative().flex_1().min_w_0().h_full();
        if columns.collapsed(width) {
            return body.child(self.pane(self.workspace.focused(), width, w, cx));
        }
        for (id, size) in columns.iter() {
            body = body.child(self.pane(id, size, w, cx));
        }
        for split in columns.splits.into_iter().flatten() {
            body = body.child(self.divider(split, w, cx));
        }
        body
    }
    fn background(&self, body: Div, w: &Window, cx: &Context<Self>) -> Control {
        col()
            .id("workspace")
            .size_full()
            .when(self.popup.is_some() && self.menu().is_none(), |x| {
                // Keep the rendered background available for focus restoration,
                // but remove it from platform reader navigation during a dialog.
                x.stable("background")
                    .role(Role::Group)
                    .aria_label("Workspace")
                    .a11y_synthetic_children(|b| {
                        let node = b.parent_node();
                        node.set_hidden();
                        #[cfg(test)]
                        if node.is_hidden() {
                            mirror_id(node);
                            node.set_role_description("hidden");
                        }
                    })
            })
            .child(self.chrome(cx))
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .when(self.server_list, |x| x.child(self.servers(cx)))
                    .child(self.rail(cx))
                    .child(body),
            )
            .child(self.connector(w))
            .children(resize_edges())
    }
    fn application(&self, body: Div, w: &mut Window, cx: &Context<Self>) -> Control {
        col()
            .id("aulora")
            .role(Role::Application)
            .aria_label("Aulora")
            .size_full()
            .bg(c(t::BG))
            .text_color(c(t::TEXT))
            .font_family(t::BODY)
            .text_size(fs(FontSize::Ui))
            .line_height(px(20.))
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, w, cx| {
                if let Some(split) = this.resizing
                    && e.dragging()
                {
                    let left = e.position.x.as_f32() - this.offset() - split.x;
                    split.resize(&mut this.workspace, left);
                    cx.notify();
                    this.record("move", e.position, w, cx);
                } else if this.observer.is_some() && e.pressed_button.is_none() {
                    this.record("probe", e.position, w, cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::end_resize))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::end_resize))
            // First, so its listener runs before any row's.
            .child(Self::alt_press_watch(cx))
            .child(self.background(body, w, cx))
            .when_some(self.popup.as_ref(), |x, p| x.child(self.overlay(p, w, cx)))
            .child(self.live_region(w, cx))
            .children(self.arrival_status())
            .when_some(self.feedback.toast, |x, message| {
                x.child(Self::toast(message))
            })
    }
}

impl Shell {
    /// Per-frame work before the views render. Returns the live diagnostic
    /// marker, if any.
    fn begin_frame(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        self.dismiss_abandoned_menu(w, cx);
        self.expect_message_button();
        self.settle_pages(w, cx);
        self.live_frame(w, cx)
    }
}

impl Render for Shell {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let start = self.trace.as_ref().map(|_| std::time::Instant::now());
        let width = self.width(w);
        let sample = self.trace.as_mut().and_then(|trace| {
            trace.tick(
                start.unwrap(),
                &mut self.workspace,
                &self.views.timelines[&DESIGN].list,
                width,
                w,
            )
        });
        if let Some(trace) = &self.trace
            && trace.calibration
        {
            return div()
                .size_full()
                .font_family(t::BODY)
                .bg(white())
                .text_color(black())
                .text_size(px(80.))
                .child(format!("Frame {}", trace.number()))
                .when_some(sample, |x, sample| {
                    x.child(
                        canvas(|_, _, _| (), move |_, _, _, _| sample.finish())
                            .absolute()
                            .size(px(1.)),
                    )
                })
                .into_any_element();
        }
        if let Some(tab) = self.directory_overlay
            && let Some(p) = self.workspace.root().owner(tab)
            && self.pane_width(p, w) >= t::DIRECTORY_WIDTH + t::CONVERSATION_MIN
        {
            self.directory_overlay = None;
        }
        let marker = self.begin_frame(w, cx);
        let body = self.workspace_body(width, w, cx);
        self.application(body, w, cx)
            .when_some(marker, |x, m| x.child(m))
            .when_some(sample, |x, sample| {
                x.child(
                    canvas(|_, _, _| (), move |_, _, _, _| sample.finish())
                        .absolute()
                        .size(px(1.)),
                )
            })
            .into_any_element()
    }
}

// Client decorations on Linux leave initiation of native resize gestures to the client.
fn resize_edges() -> impl IntoIterator<Item = Div> {
    use ResizeEdge::*;
    [
        Top,
        Bottom,
        Left,
        Right,
        TopLeft,
        TopRight,
        BottomLeft,
        BottomRight,
    ]
    .map(|edge| {
        let horizontal = matches!(edge, Top | Bottom);
        let vertical = matches!(edge, Left | Right);
        div()
            .absolute()
            .size(s(1))
            .when(horizontal, |x| x.w_full().cursor_row_resize())
            .when(vertical, |x| x.h_full().cursor_col_resize())
            .when(matches!(edge, Top | TopLeft | TopRight), |x| x.top_0())
            .when(matches!(edge, Bottom | BottomLeft | BottomRight), |x| {
                x.bottom_0()
            })
            .when(matches!(edge, Left | TopLeft | BottomLeft), |x| x.left_0())
            .when(matches!(edge, Right | TopRight | BottomRight), |x| {
                x.right_0()
            })
            .occlude()
            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                cx.stop_propagation();
                w.start_window_resize(edge)
            })
    })
}
