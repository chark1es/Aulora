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
        let colors = self.colors();
        let focused = self.split_handle(split.index).is_focused(w);
        let mut bar = self
            .divider_control(split, cx)
            .absolute()
            .left(d(split.x + split.left - 12.))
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
                    .bg(c(colors.border))
                    .group_hover("divider", |x| x.w(s(1)).bg(c(colors.control)))
                    .when(
                        focused || self.resizing.is_some_and(|s| s.index == split.index),
                        |x| x.w(s(1)).bg(c(colors.control)),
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
                SharedString::from(format!("{}, focused", self.pane_name(id)))
            } else {
                self.pane_name(id).into()
            })
            .w(d(width))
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
            .when(cx.has_active_drag(), |x| {
                x.child(self.merge_zone(id, cx))
                    .child(self.drop_zone(id, true, cx))
                    .child(self.drop_zone(id, false, cx))
            })
    }
    fn tab_content(&self, tab: Tab, width: f32, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.colors();
        let route = self.views.routes[&tab];
        if self.detached {
            return col().flex_1().items_center().justify_center().child(
                control(colors, "open", "Open a conversation or document")
                    .track_focus(&self.open_button)
                    .px_3()
                    .bg(c(colors.surface_2))
                    .hover(|x| x.bg(c(colors.surface_3)))
                    .h(s(8))
                    .child("Open a conversation or document")
                    .on_click(cx.listener(|this, _, w, cx| this.palette(true, w, cx))),
            );
        }
        if let Some(screen) = self.views.screens.get(&tab) {
            return col()
                .flex_1()
                .min_h_0()
                .child(self.landmark(tab, screen.view()));
        }
        match route {
            ROADMAP => return self.document(tab, w, cx),
            BOARD => return self.board(tab, width, w, cx),
            NOTES => return self.notes(tab, width, w, cx),
            CALENDAR | MEETINGS => return self.schedule(tab, width, w, cx),
            _ => {}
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
                            .shadow(elevation(colors))
                            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                this.directory_overlay = None;
                                cx.notify()
                            })),
                    )
                });
        }
        self.preview(tab, cx)
    }
    /// Names a feature's view for readers, as the sample views name theirs.
    fn landmark(&self, tab: Tab, view: AnyView) -> Control {
        col()
            .id(("screen", tab.0 as usize))
            .stable(format!("screen.{}", tab.0))
            .role(Role::Group)
            .aria_label(self.tab_title(tab))
            .size_full()
            .child(view)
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
            .when(self.covered() || w.has_active_prompt(), |x| {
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
            .child(self.chrome(w, cx))
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .when(self.server_list, |x| x.child(self.servers(w, cx)))
                    .child(self.rail(w, cx))
                    .child(body),
            )
            .child(self.connector(w))
            // Nothing to resize while the window fills the screen.
            .when(!w.is_fullscreen() && !w.is_maximized(), |x| {
                x.children(resize_edges())
            })
    }
    fn application(&self, body: Div, w: &mut Window, cx: &Context<Self>) -> Control {
        let colors = self.colors();
        col()
            .id("aulora")
            .role(Role::Application)
            .aria_label("Aulora")
            .size_full()
            .bg(c(colors.bg))
            .text_color(c(colors.text))
            .font_family(t::BODY)
            .text_size(fs(FontSize::Ui))
            .line_height(d(20.))
            .capture_key_down(cx.listener(Self::talk_down))
            .capture_key_up(cx.listener(Self::talk_up))
            // A button takes what stands in the field, and it can be pressed without the keyboard.
            .capture_any_mouse_down(|_, _, cx| input::end_word(cx))
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, w, cx| {
                if let Some(split) = this.resizing
                    && e.dragging()
                {
                    let left = e.position.x.as_f32() / zoom() - this.offset() - split.x;
                    split.resize(&mut this.workspace, left);
                    cx.notify();
                    this.record("move", e.position, w, cx);
                } else if this.observer.is_some() && e.pressed_button.is_none() {
                    this.record("probe", e.position, w, cx);
                }
            }))
            // Mouse only: the bar between the panes has the arrow keys.
            .on_mouse_up(MouseButton::Left, cx.listener(Self::end_resize))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::context_click))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::end_resize))
            // First, so its listener runs before any row's.
            .child(Self::alt_press_watch(cx))
            .child(self.background(body, w, cx))
            .children(self.search_panel(w, cx))
            .when_some(self.popup.as_ref(), |x, p| x.child(self.overlay(p, w, cx)))
            .children(self.floating())
            .child(self.live_region(w, cx))
            .children(self.arrival_status())
            .when_some(self.feedback.toast, |x, message| {
                x.child(Self::toast(colors, message))
            })
    }
}

impl Shell {
    /// Per-frame work before the views render. Returns the live diagnostic
    /// marker, if any.
    fn begin_frame(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        if std::mem::take(&mut self.arrived) {
            if self.stands_in(cx).is_some() {
                // They can name what the page has just taken the place of.
                self.set_popup(None, w);
                self.lookup = lookup::Search::default();
            }
            self.update_conversation(w);
            let (shell, before) = (cx.weak_entity(), w.focused(cx));
            // It changes the search field, which is drawn in this frame too.
            w.defer(cx, move |w, cx| {
                let _ = shell.update(cx, |shell, cx| {
                    if shell.stands_in(cx).is_some() {
                        shell.search.update(cx, |field, cx| field.reset(w, cx));
                    }
                    // A page can have gone back to a place of its own while it was drawn, such
                    // as the field that someone was in before the window went to the tray.
                    if w.focused(cx) == before {
                        shell.focus_server(w, cx);
                    } else {
                        shell.name_server(w, cx);
                    }
                });
            });
        }
        if std::mem::take(&mut self.refocus) {
            w.focus(&self.target(self.workspace.current().active(), cx), cx);
        }
        dialog::hold_focus(w, cx);
        self.dismiss_abandoned_menu(w, cx);
        self.refresh_lookup(w, cx);
        self.expect_message_button();
        self.settle_pages(w, cx);
        self.live_frame(w, cx)
    }
}

impl Render for Shell {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        w.set_rem_size(scale::rem());
        #[cfg(test)]
        {
            self.frames += 1;
        }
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
        if let Some(phrase) = self.trace.as_mut().and_then(trace::Trace::phrase) {
            self.open_find(Some(phrase.into()), w, cx);
        }
        if self.has_cover() {
            dialog::hold_focus(w, cx);
            return self.cover_page(w, cx).into_any_element();
        }
        let marker = self.begin_frame(w, cx);
        let page = self.stands_in(cx).map(|page| page.view.clone());
        let body = match page {
            Some(page) => row().relative().flex_1().min_w_0().h_full().child(page),
            None => self.workspace_body(width, w, cx),
        };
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
            // Mouse only: every system has keys of its own to resize a window.
            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                cx.stop_propagation();
                w.start_window_resize(edge)
            })
    })
}
