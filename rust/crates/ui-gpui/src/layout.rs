use super::*;

impl Shell {
    fn divider_control(&self, left: f32, w: &Window, cx: &Context<Self>) -> Control {
        let width = self.width(w);
        let percent = |x: f32| 100. * f64::from(x) / f64::from(width);
        let entity = cx.weak_entity();
        row()
            .id("divider")
            .stable("divider")
            .track_focus(&self.divider)
            .role(Role::Splitter)
            .aria_label("Resize panes")
            .aria_orientation(accesskit::Orientation::Vertical)
            .aria_numeric_value(percent(left))
            .aria_value(format!("{:.1}%", percent(left)))
            .aria_numeric_value_step(percent(16.))
            .aria_min_numeric_value(percent(MIN_PANE))
            .aria_max_numeric_value(percent(width - MIN_PANE))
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
            .left(px(left - 6.))
            .top_0()
            .w(s(3))
            .h_full()
            .justify_center()
            .cursor_col_resize()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, w, cx| {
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
                    .w(px(if focused { 4. } else { 2. }))
                    .bg(c(t::ACCENT)),
            )
            .when(!focused, |x| {
                x.child(
                    div()
                        .absolute()
                        .w(s(1))
                        .h(s(10))
                        .rounded_full()
                        .group_hover("divider", |x| x.bg(c(t::ACCENT_TEXT))),
                )
            });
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
            .w(px(width))
            .h_full()
            .flex_none()
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.workspace.focus(id);
                    cx.notify()
                }),
            )
            .child(self.strip(leaf, w, cx))
            .child(self.tab_content(tab, w, cx))
    }
    fn tab_content(&self, tab: Tab, w: &Window, cx: &Context<Self>) -> Div {
        match tab {
            DESIGN => self.chat(w, cx),
            ROADMAP => self.document(cx),
            GENERAL => col()
                .flex_1()
                .p_5()
                .child(channel_title("heading.general", "general"))
                .child(spacer())
                .child(
                    div()
                        .p_3()
                        .mb_4()
                        .rounded_lg()
                        .bg(c(t::SURFACE_2))
                        .when(self.general.focus_handle(cx).is_focused(w), |x| {
                            x.shadow(ring())
                        })
                        .child(self.general.clone()),
                ),
            _ => col().flex_1().p_3().child(
                col()
                    .id("preview")
                    .stable(format!("preview.{}", tab.0))
                    .track_focus(&self.previews[&tab])
                    .role(Role::Article)
                    .aria_label(navigation::title(tab))
                    .focus(|x| x.shadow(ring()))
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(heading(navigation::title(tab)))
                    .child(label("Preview unavailable in this shell").text_color(c(t::TEXT_MUTED))),
            ),
        }
    }

    fn workspace_body(&self, width: f32, w: &Window, cx: &mut Context<Self>) -> Div {
        let split = self.workspace.split(width);
        let mut body = row().relative().flex_1().min_w_0().h_full();
        if let Some(left) = split {
            body = body
                .child(self.pane(CHAT, left, w, cx))
                .child(self.pane(DRIVE, width - left, w, cx))
                .child(self.divider(left, w, cx));
        } else if let Node::Leaf(leaf) = self.workspace.root() {
            body = body.child(self.pane(leaf.id, width, w, cx))
        }
        body
    }

    fn application(&self, body: Div, cx: &Context<Self>) -> Control {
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
                    .child(self.rail())
                    .when(self.sidebar, |x| x.child(self.sidebar(cx)))
                    .child(body),
            )
            .children(resize_edges())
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
        self.application(body, cx)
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
