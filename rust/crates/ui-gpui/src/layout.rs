use super::*;

impl Shell {
    fn divider_control(&self, left: f32, w: &Window, cx: &Context<Self>) -> Control {
        let width = self.width(w);
        let percent = |x: f32| 100. * f64::from(x) / f64::from(width);
        let min = percent(MIN_PANE.min(width * 0.5)).ceil().min(50.);
        let current = percent(left).round().clamp(min, 100. - min);
        let entity = cx.weak_entity();
        row()
            .id("divider")
            .stable("divider")
            .track_focus(&self.divider)
            .role(Role::Splitter)
            .aria_label("Resize panes")
            .aria_orientation(accesskit::Orientation::Vertical)
            .aria_numeric_value(current)
            .aria_value(format!("Left pane {current}%, {left:.0} pixels"))
            .aria_numeric_value_step(percent(16.))
            .aria_min_numeric_value(min)
            .aria_max_numeric_value(100. - min)
            .on_a11y_action(AccessibleAction::SetValue, move |data, w, cx| {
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
                    this.resize(value as f32 * this.width(w) / 100., w, cx)
                });
            })
    }
    fn divider(&self, left: f32, w: &Window, cx: &mut Context<Self>) -> Control {
        let focused = self.divider.is_focused(w);
        let mut bar = self
            .divider_control(left, w, cx)
            .absolute()
            .left(px(left - 12.))
            .top_0()
            .w(s(6))
            .h_full()
            .justify_center()
            .cursor_col_resize()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, w, cx| {
                    this.remember(w, cx);
                    this.resizing = true;
                    w.focus(&this.divider, cx);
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
                    .when(focused || self.resizing, |x| x.w(s(1)).bg(c(t::CONTROL))),
            );
        for (action, delta) in [
            (AccessibleAction::Increment, 16.),
            (AccessibleAction::Decrement, -16.),
        ] {
            let entity = cx.weak_entity();
            bar = bar.on_a11y_action(action, move |_, w, cx| {
                let _ = entity.update(cx, |this, cx| this.nudge(delta, w, cx));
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
            .stable(if id == CHAT { "left" } else { "right" })
            .role(Role::Group)
            .aria_label(match (id == CHAT, self.workspace.focused() == id) {
                (true, true) => "Left pane, focused",
                (true, false) => "Left pane",
                (false, true) => "Right pane, focused",
                _ => "Right pane",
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
    }
    fn tab_content(&self, tab: Tab, width: f32, w: &Window, cx: &Context<Self>) -> Div {
        let route = self.routes[&tab];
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
            return self.document(tab);
        }
        if feature(route) == DESIGN {
            let dock = width >= t::DIRECTORY_WIDTH + t::CONVERSATION_MIN;
            let overlay = !dock && self.directory_overlay == Some(tab);
            let visible = dock && !self.hidden.contains(&tab);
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
        let name = navigation::title(self.routes[&tab]);
        col().flex_1().p_3().child(
            col()
                .id("preview")
                .stable(format!("preview.{}", tab.0))
                .track_focus(&self.previews[&tab])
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
        if width < 640. {
            return width;
        }
        self.workspace
            .split(width)
            .map_or(width, |left| if p == CHAT { left } else { width - left })
    }
    fn workspace_body(&self, width: f32, w: &Window, cx: &mut Context<Self>) -> Div {
        let split = self.workspace.split(width);
        let mut body = row().relative().flex_1().min_w_0().h_full();
        if width < 640. {
            body = body.child(self.pane(self.workspace.focused(), width, w, cx))
        } else if let Some(left) = split {
            body = body
                .child(self.pane(CHAT, left, w, cx))
                .child(self.pane(DRIVE, width - left, w, cx))
                .child(self.divider(left, w, cx));
        } else if let Node::Leaf(leaf) = self.workspace.root() {
            body = body.child(self.pane(leaf.id, width, w, cx))
        }
        body
    }

    fn application(&self, body: Div, w: &Window, cx: &Context<Self>) -> Control {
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
                if this.resizing && e.dragging() {
                    this.resize(e.position.x.as_f32() - this.offset(), w, cx);
                    this.record("move", e.position, w, cx);
                } else if this.observer.is_some() && e.pressed_button.is_none() {
                    this.record("probe", e.position, w, cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::end_resize))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::end_resize))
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
            .when_some(self.popup.as_ref(), |x, p| x.child(self.overlay(p, w, cx)))
            .when(!self.announcement.is_empty(), |x| x.child(self.toast()))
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
                &self.timeline,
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
        let body = self.workspace_body(width, w, cx);
        self.application(body, w, cx)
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
