use super::*;
impl Shell {
    fn menu_row(&self, p: &Popup, i: usize, item: Item, cx: &Context<Self>) -> Control {
        let id = item.label;
        let mut row = control(id, id)
            .stable(format!("menu.{i}"))
            .track_focus(&p.handles[i])
            .role(Role::MenuItem)
            .w_full()
            .h(s(10))
            .justify_start()
            .px_4()
            .gap_3()
            .hover(|x| x.bg(c(t::SURFACE_3)))
            .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                this.choose(item, e.modifiers(), w, cx)
            }));
        let checked = match item.action {
            Action::Server(j) => {
                row = row.child(monogram(SERVERS[j].0));
                Some(j == self.server)
            }
            Action::Tab(t) => Some(self.workspace.current().active() == t),
            Action::Setting => {
                row = row
                    .role(Role::MenuItemCheckBox)
                    .aria_toggled(self.server_list.into())
                    .child(icon("side"));
                None
            }
            _ if p.menu == Some(Menu::Account) && (1..=4).contains(&i) => Some(i == 1),
            _ => None,
        };
        row.when(matches!(item.action, Action::Jump), |x| {
            x.text_size(fs(FontSize::Tiny))
                .gap_1()
                .text_color(c(t::TEXT_MUTED))
                .child(id)
                .child(if cfg!(target_os = "macos") {
                    "⌘K"
                } else {
                    "Ctrl+K"
                })
        })
        .when(!matches!(item.action, Action::Jump), |x| {
            x.child(id).child(spacer())
        })
        .when_some(checked, |x, v| {
            x.role(Role::MenuItemRadio)
                .aria_toggled(v.into())
                .when(v, |x| x.child(icon("check")))
        })
        .when(matches!(item.action, Action::Server(1)), |x| {
            x.child(navigation::badge("2"))
        })
        .when(matches!(item.action, Action::Server(2)), |x| {
            x.child(navigation::dot())
        })
        .when(matches!(item.action, Action::Setting), |x| {
            x.child(if self.server_list { "On" } else { "Off" })
        })
        .when(
            matches!(item.action, Action::Jump) || id == "Join or create a server",
            |x| x.mt_1().h(s(11)).border_t_1().border_color(c(t::BORDER)),
        )
    }
    pub(crate) fn overlay(&self, p: &Popup, w: &Window, cx: &Context<Self>) -> Div {
        let panel = col()
            .absolute()
            .occlude()
            .rounded(s(2))
            .border_1()
            .border_color(c(t::BORDER))
            .bg(c(t::SURFACE_2))
            .shadow(elevation());
        if let Some(menu) = p.menu {
            let left = self.offset();
            let panel = match menu {
                Menu::Servers | Menu::Elsewhere => {
                    panel
                        .top(s(12))
                        .left(if self.server_list { s(3) } else { s(13) })
                }
                Menu::Account => panel.left(px(left)).bottom(s(4)),
                Menu::Compose => panel
                    .left(px(left
                        + 24.
                        + if self.pane_width(CHAT, w) >= 744. {
                            224.
                        } else {
                            0.
                        }))
                    .bottom(s(25)),
                Menu::Tabs(pane) => panel.top(s(22)).left(px(if pane == CHAT {
                    left + self.pane_width(CHAT, w)
                } else {
                    w.viewport_size().width.as_f32()
                } - 280.)),
            };
            return div().absolute().inset_0().child(
                panel
                    .id("menu")
                    .w(s(68))
                    .max_h(w.viewport_size().height - s(24))
                    .overflow_y_scroll()
                    .py_1()
                    .role(Role::Menu)
                    .aria_label(menu_name(menu))
                    .on_mouse_down_out(cx.listener(|this, _, w, cx| this.dismiss(w, cx)))
                    .children(
                        self.menu_items(menu)
                            .into_iter()
                            .enumerate()
                            .map(|(i, item)| self.menu_row(p, i, item, cx)),
                    ),
            );
        }
        let items = self.results(p.new, cx);
        let title = if p.new { "Open in new tab" } else { "Jump to" };
        let footer = if p.new {
            "Enter Open in new tab · Shift+Enter Other pane · Esc Close"
        } else {
            "Enter Open · Shift+Enter Other pane · Esc Close"
        };
        row()
            .absolute()
            .inset_0()
            .justify_center()
            .items_start()
            .occlude()
            .bg(rgba(t::SCRIM_RGBA))
            .child(
                div()
                    .id("scrim")
                    .absolute()
                    .inset_0()
                    .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx))),
            )
            .child(
                panel
                    .id("palette")
                    .role(Role::Dialog)
                    .aria_label(title)
                    .top(s(24))
                    .w(s(140))
                    .p_3()
                    .gap_2()
                    .a11y_synthetic_children(|b| b.parent_node().set_modal())
                    .child(
                        row()
                            .p_2()
                            .gap_2()
                            .border_1()
                            .border_color(c(t::FOCUS))
                            .child(icon("search"))
                            .child(spacer().child(self.query.clone())),
                    )
                    .child(
                        col()
                            .id("results")
                            .role(Role::ListBox)
                            .aria_label("Results")
                            .max_h(w.viewport_size().height - s(60))
                            .overflow_y_scroll()
                            .children(items.iter().copied().enumerate().map(|(i, item)| {
                                let command = matches!(
                                    item.action,
                                    Action::Cycle(_) | Action::Search | Action::Link
                                );
                                let hint = match item.action {
                                    Action::Cycle(true) => "Ctrl+Shift+Tab",
                                    Action::Cycle(false) => "Ctrl+Tab",
                                    Action::Search => "Ctrl+Shift+F",
                                    Action::Link => "Ctrl+Shift+L",
                                    _ => "",
                                };
                                col()
                                    .when(
                                        command
                                            && (i == 0
                                                || !matches!(
                                                    items[i - 1].action,
                                                    Action::Cycle(_)
                                                        | Action::Search
                                                        | Action::Link
                                                )),
                                        |x| x.child(tiny("Commands")),
                                    )
                                    .child(
                                        row()
                                            .id(("option", i))
                                            .stable(format!("option.{i}"))
                                            .role(Role::ListBoxOption)
                                            .aria_label(item.label)
                                            .aria_selected(i == p.index)
                                            .when(i == p.index, |x| {
                                                x.bg(c(t::SURFACE_3)).aria_active_descendant()
                                            })
                                            .h(s(8))
                                            .px_3()
                                            .child(item.label)
                                            .child(spacer())
                                            .child(tiny(hint))
                                            .on_mouse_down(MouseButton::Left, |_, w, _| {
                                                w.prevent_default()
                                            })
                                            .on_click(cx.listener(
                                                move |this, e: &ClickEvent, w, cx| {
                                                    this.choose(item, e.modifiers(), w, cx)
                                                },
                                            )),
                                    )
                            })),
                    )
                    .child(tiny(footer).text_color(c(t::TEXT_MUTED))),
            )
    }
    pub(crate) fn toast(&self) -> Control {
        label(self.announcement)
            .id("call-toast")
            .stable("call-toast")
            .role(Role::Status)
            .aria_label(self.announcement)
            .a11y_synthetic_children(|b| b.parent_node().set_live(accesskit::Live::Polite))
            .absolute()
            .bottom(s(6))
            .right(s(6))
            .bg(c(t::SURFACE_3))
            .border_1()
            .border_color(c(t::CONTROL))
            .p_3()
            .rounded(s(2))
    }
}
