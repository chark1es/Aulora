use super::*;
// A disabled item stays focusable, so a reader can find it and hear why.
fn unavailable(colors: Colors, row: Control) -> Control {
    row.cursor_default()
        .text_color(c(colors.control))
        .aria_description(chat::CANNOT_MARK)
        .a11y_synthetic_children(|builder| {
            #[cfg(test)]
            mirror_id(builder.parent_node());
            document::disable(builder)
        })
}
fn menu_width(menu: Menu) -> Pixels {
    match menu {
        Menu::Account => s(72),
        Menu::Message(..) => message_menu_width(),
        _ => s(68),
    }
}
// 01g `.popover .item:focus-visible`: a ring inside the item, shown once the
// keyboard is in use.
pub(super) fn item_ring(colors: Colors, style: StyleRefinement) -> StyleRefinement {
    let style = style.shadow(vec![
        BoxShadow::new(px(0.), px(0.), c(colors.focus).into())
            .spread_radius(px(2.))
            .inset(),
    ]);
    // GPUI exposes painted quads to tests but not shadows, so mark the style.
    #[cfg(test)]
    let style = style.bg(TEST_RING);
    style
}
// Join and Jump sit under their own rules in the switcher. In the account
// menu, rules keep the theme choice apart from the status choice.
fn ruled(item: &Item) -> bool {
    matches!(
        item.action,
        Action::Jump | Action::Setting | Action::UseTheme(Theme::Dark)
    ) || &*item.label == "Join or create a server"
}
// 01g `.popover .sep`: full width, through the panel's padding.
pub(super) fn menu_rule(colors: Colors, i: usize) -> Div {
    div()
        .debug_selector(move || format!("menu.rule.{i}"))
        .h(px(1.))
        .flex_none()
        .my_1()
        .mx(-s(1))
        .bg(c(colors.border))
}
fn modal(b: &mut A11ySubtreeBuilder) {
    let node = b.parent_node();
    node.set_modal();
    #[cfg(test)]
    if node.is_modal() {
        mirror_id(node);
        node.set_role_description("modal");
    }
}
// 01g `.account .who`: 12px inside the popover's 4px, so a 16px inset; `b`
// is semibold.
fn account_header(account: &profile::Account, face: Div, status: Control, colors: Colors) -> Div {
    row()
        .debug_selector(|| "menu.header".into())
        .mx(-s(1))
        .py_3()
        .px_4()
        .gap_3()
        .border_b_1()
        .border_color(c(colors.border))
        .child(face)
        .child(
            col()
                .child(label(account.name.clone()).font_weight(weight(Weight::Semibold)))
                .child(
                    status
                        .ml(-s(1))
                        .px_1()
                        .h(s(6))
                        .text_size(fs(FontSize::Tiny))
                        .text_color(c(colors.text_muted)),
                ),
        )
}
// 01g `.palette [role="presentation"]`.
fn group_heading(colors: Colors, name: &'static str) -> Div {
    tiny(name)
        .line_height(relative(1.4))
        .pt_2()
        .px_2()
        .pb_1()
        .font_weight(weight(Weight::Semibold))
        .text_color(c(colors.text_muted))
}
// 01g `.palette-foot`: a 36px ruled strip.
fn palette_footer(colors: Colors, text: &'static str) -> Div {
    row()
        .flex_none()
        .h(s(9))
        .px_4()
        .border_t_1()
        .border_color(c(colors.border))
        .child(tiny(text).text_color(c(colors.text_muted)))
}
// 01g `.popover`: 0 8px 24px, deeper than the action strip's elevation.
pub(super) fn popover_shadow(colors: Colors) -> Vec<BoxShadow> {
    vec![BoxShadow::new(px(0.), s(2), ca(colors.shadow).into()).blur_radius(s(6))]
}
/// What a test sees painted behind a menu item that shows its ring.
#[cfg(test)]
pub(crate) const TEST_RING: Rgba = Rgba {
    r: 0.,
    g: 1.,
    b: 0.,
    a: 1.,
};
fn message_menu_width() -> Pixels {
    s(48)
}
impl Shell {
    // Right edges aligned with "More actions", 4px under it, or above it
    // when the window ends there.
    fn beside_more(&self, panel: Div, tab: Tab, id: usize, w: &Window) -> Div {
        let Some(row) = self.message_row_of(tab, id) else {
            return panel;
        };
        let button = row.more.outer();
        // One item, the panel's padding and its border.
        let height = s(10) + s(2) + px(2.);
        let below = button.bottom() + s(1);
        let top = if below + height > w.viewport_size().height {
            button.top() - s(1) - height
        } else {
            below
        };
        panel
            .top(top)
            .left((button.right() - message_menu_width()).max(s(2)))
    }
    fn menu_row(&self, p: &Popup, i: usize, item: Item, cx: &Context<Self>) -> Control {
        let colors = self.colors();
        let id = item.label.clone();
        let action = item.action;
        let chosen = item.clone();
        let disabled = p.menu.is_some_and(|menu| self.disabled(menu));
        let row = row()
            .id(("menu-item", i))
            .aria_label(match action {
                Action::Server(i) => {
                    let server = self.profile.read(cx).at(i);
                    server.map_or(id, |server| server.label())
                }
                _ => id,
            })
            .flex_none()
            .cursor_pointer()
            .rounded(s(1))
            .stable(format!("menu.{i}"))
            .debug_selector(move || format!("menu.{i}"))
            .track_focus(&p.handles[i])
            .map(|row| match action {
                Action::Tab(_, Some(group)) => row.aria_description(group),
                _ => row,
            })
            .focus_visible(|x| item_ring(colors, x))
            .role(Role::MenuItem)
            .w_full()
            .h(s(10))
            .justify_start()
            .px_3()
            .gap_3()
            .map(|x| {
                if disabled {
                    unavailable(colors, x)
                } else {
                    x.hover(|x| x.bg(c(colors.surface_3))).on_click(cx.listener(
                        move |this, e: &ClickEvent, w, cx| {
                            this.choose(chosen.clone(), e.modifiers(), w, cx)
                        },
                    ))
                }
            });
        self.menu_content(row, p, i, item, cx)
    }
    fn menu_content(&self, mut row: Control, p: &Popup, i: usize, item: Item, cx: &App) -> Control {
        let colors = self.colors();
        let checked = match item.action {
            Action::Server(j) => Some(j == self.server),
            Action::Tab(t, None) => Some(self.workspace.current().active() == t),
            Action::UseTheme(theme) => Some(theme == self.theme),
            Action::Setting => {
                row = row
                    .role(Role::MenuItemCheckBox)
                    .aria_toggled(self.server_list.into())
                    .child(icon(colors, "side"));
                None
            }
            _ if p.menu == Some(Menu::Account) && (1..=4).contains(&i) => {
                let place = match self.account(cx).presence {
                    profile::Presence::Online => 1,
                    profile::Presence::Away => 2,
                    profile::Presence::DoNotDisturb => 3,
                    profile::Presence::Offline => 4,
                };
                Some(i == place)
            }
            _ => None,
        };
        self.menu_label(row, item, checked, cx)
    }
    fn menu_label(&self, row: Control, item: Item, checked: Option<bool>, cx: &App) -> Control {
        let colors = self.colors();
        let id = item.label;
        let server = match item.action {
            Action::Server(i) => self.profile.read(cx).at(i),
            _ => None,
        };
        row.when(&*id == "Set a status message", |x| {
            x.gap_1().child(icon(colors, "pen").size(s(3)))
        })
        .when(&*id == "Join or create a server", |x| {
            x.child(icon(colors, "plus").size(s(5)))
        })
        .when(matches!(item.action, Action::Jump), |x| {
            x.text_size(fs(FontSize::Tiny))
                .justify_between()
                .gap_1()
                .text_color(c(colors.text_muted))
                .child(id.clone())
                .child(settings::shortcut("jump", cx))
        })
        .when(!matches!(item.action, Action::Jump), |x| {
            if matches!(item.action, Action::Tab(..)) {
                x.child(label(id.clone()).min_w_0().truncate().flex_1())
            } else {
                x.child(id.clone()).child(spacer())
            }
        })
        .when_some(checked, |x, v| {
            x.role(Role::MenuItemRadio)
                .aria_toggled(v.into())
                .when(v, |x| {
                    x.font_weight(weight(Weight::Semibold))
                        .child(icon(colors, "check"))
                })
        })
        .when_some(server, |x, server| {
            if server.for_you > 0 {
                x.child(navigation::badge(colors, server.for_you))
            } else if server.unread {
                x.child(navigation::dot(colors))
            } else {
                x
            }
        })
        .when(matches!(item.action, Action::Setting), |x| {
            x.child(if self.server_list { "On" } else { "Off" })
        })
        .when(matches!(item.action, Action::Jump), |x| {
            x.h(s(9)).rounded_none()
        })
    }
    pub(super) fn pane_start(&self, p: Pane, w: &Window) -> f32 {
        let columns = self.columns(self.width(w));
        let mut x = self.offset();
        if !columns.collapsed(self.width(w)) {
            for (pane, width) in columns.iter() {
                if pane == p {
                    break;
                }
                x += width
            }
        }
        x
    }
    pub(crate) fn overlay(&self, p: &Popup, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.colors();
        let panel = col()
            .absolute()
            .occlude()
            .rounded(s(2))
            .border_1()
            .border_color(c(colors.border))
            .bg(c(colors.surface_2))
            .shadow(popover_shadow(colors));
        if let Some(menu) = p.menu {
            return self.menu_panel(menu, panel, p, w, cx);
        }
        self.palette_panel(panel, p, w, cx)
    }
    fn place_menu(&self, menu: Menu, panel: Div, w: &Window) -> Div {
        // The largest text leaves less room than a menu is wide.
        let view = w.viewport_size();
        let within = |left: Pixels| {
            let most = view.width - menu_width(menu).min(view.width - s(2)) - s(1);
            left.min(most).max(s(1))
        };
        match menu {
            Menu::Servers => panel.top(s(12)).left(within(s(4))),
            Menu::Account => panel.left(within(d(self.offset()) + s(2))).bottom(s(3)),
            Menu::Tabs(pane) => {
                let end = self.pane_start(pane, w) + self.pane_width(pane, w);
                panel.top(s(22)).left(within(d(end - t::space(70))))
            }
            Menu::Compose(tab) => {
                let p = self.workspace.root().owner(tab).unwrap();
                let dock = self.pane_width(p, w) >= t::DIRECTORY_WIDTH + t::CONVERSATION_MIN
                    && !self.views.hidden.contains(&tab);
                let x = self.pane_start(p, w)
                    + t::space(9)
                    + if dock { t::DIRECTORY_WIDTH } else { 0. };
                panel
                    .left(d(x).min(view.width - s(68)).max(s(1)))
                    .bottom(s(25))
            }
            Menu::Message(tab, id) => self.beside_more(panel, tab, id, w),
            Menu::Tab(_) | Menu::Field => {
                let at = self.context.at.get();
                let rows = self.popup.as_ref().map_or(0, |popup| popup.items.len());
                // With the panel's padding and border.
                let lowest = view.height - s(10) * rows as f32 - s(3);
                panel
                    .top((at.bottom() + s(1)).min(lowest).max(px(0.)))
                    .left(
                        at.left()
                            .min(view.width - menu_width(menu) - s(2))
                            .max(s(1)),
                    )
            }
        }
    }
    fn menu_panel(&self, menu: Menu, panel: Div, p: &Popup, w: &Window, cx: &Context<Self>) -> Div {
        div().absolute().inset_0().child(
            self.place_menu(menu, panel, w)
                .id("menu")
                .stable("menu")
                .debug_selector(|| "menu".into())
                .w(menu_width(menu).min(w.viewport_size().width - s(2)))
                .max_h(w.viewport_size().height - s(24))
                .overflow_y_scroll()
                .when_some(p.scroll.as_ref(), |x, scroll| x.track_scroll(scroll))
                .p_1()
                .role(Role::Menu)
                .aria_label(menu_name(menu))
                .on_mouse_down_out(cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                    // The opener's own click closes its menu (I-4).
                    if !this.on_opener(menu, e.position, w) {
                        this.dismiss(w, cx)
                    }
                }))
                .children(self.menu_entries(menu, p, cx))
                .children(self.stranded_check(menu, cx)),
        )
    }
    fn menu_entries(&self, menu: Menu, p: &Popup, cx: &Context<Self>) -> Vec<AnyElement> {
        let colors = self.colors();
        let mut entries = vec![];
        let mut group = None;
        for (i, item) in p.items.iter().cloned().enumerate() {
            let action = item.action;
            if ruled(&item) {
                entries.push(menu_rule(colors, i).into_any_element());
            }
            let entry = self.menu_row(p, i, item, cx);
            entries.push(if menu == Menu::Account && i == 0 {
                account_header(self.account(cx), self.face(10, cx), entry, colors)
                    .into_any_element()
            } else if let Action::Tab(_, Some(name)) = action
                && group != Some(name)
            {
                // Keep one scroll child per tab, including the first in a group.
                group = Some(name);
                col()
                    .flex_none()
                    .child(group_heading(colors, name))
                    .child(entry)
                    .into_any_element()
            } else {
                entry.into_any_element()
            });
        }
        entries
    }
    fn palette_panel(&self, panel: Div, p: &Popup, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.colors();
        let items = self.results(p.new, w, cx);
        let title = if p.new { "Open in new tab" } else { "Jump to" };
        let footer = if p.new {
            "Enter Open in new tab · Shift+Enter Other pane · Esc Close"
        } else {
            "Enter Open · Shift+Enter Other pane · Esc Close"
        };
        row()
            .absolute()
            .inset_0()
            .pl(d(t::RAIL_WIDTH))
            .justify_center()
            .items_start()
            .occlude()
            .bg(ca(colors.scrim))
            .child(
                // Mouse only: Escape closes it.
                div()
                    .id("scrim")
                    .absolute()
                    .inset_0()
                    .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx))),
            )
            .child(
                panel
                    .id("palette")
                    .stable("palette")
                    .role(Role::Dialog)
                    .aria_label(title)
                    .top(s(18))
                    .w(s(150))
                    .max_w(w.viewport_size().width - s(24))
                    .overflow_hidden()
                    .a11y_synthetic_children(modal)
                    .child(self.palette_field(w, cx))
                    .child(self.options(&items, p, w, cx))
                    .child(palette_footer(colors, footer)),
            )
    }
    // 01g `.palette-field`: an 8px inset, 48px frame on surface 1 that rings
    // while its input has focus.
    fn palette_field(&self, w: &Window, cx: &App) -> Div {
        let colors = self.colors();
        let focused = self.query.focus_handle(cx).is_focused(w);
        row()
            .flex_none()
            .h(s(12))
            .m_2()
            .px_3()
            .gap_3()
            .bg(c(colors.surface_1))
            .border_1()
            .border_color(c(if focused {
                colors.focus
            } else {
                colors.control
            }))
            .rounded(s(1))
            .when(focused, |x| {
                x.shadow(vec![
                    BoxShadow::new(px(0.), px(0.), c(colors.focus).into()).spread_radius(px(1.)),
                ])
            })
            .child(icon(colors, "search").text_color(c(colors.text_muted)))
            .child(spacer().child(input::themed(&self.query, colors, cx)))
    }
    fn options(&self, items: &[Item], p: &Popup, w: &Window, cx: &Context<Self>) -> Control {
        let colors = self.colors();
        col()
            .id("results")
            .stable("results")
            .role(Role::ListBox)
            .aria_label("Results")
            .when(items.is_empty(), |x| {
                x.child(
                    label("Nothing matches. Search message text instead.")
                        .p_2()
                        .text_color(c(colors.text_muted)),
                )
            })
            .max_h(w.viewport_size().height - s(60))
            .overflow_y_scroll()
            .when_some(p.scroll.as_ref(), |x, scroll| x.track_scroll(scroll))
            .px_2()
            .pb_2()
            .children(items.iter().cloned().enumerate().map(|(i, item)| {
                col()
                    .flex_none()
                    .when(i == 0 || items[i - 1].group() != item.group(), |x| {
                        x.when(i > 0, |x| x.mt_1())
                            .child(group_heading(colors, item.group()))
                    })
                    .child(self.option(i, item, i == p.index, cx))
            }))
    }
    // 01g `.palette [role="option"]`: 36px, 8px inset, surface 3 when hovered
    // or selected; the meta is regular and muted.
    fn option(&self, i: usize, item: Item, selected: bool, cx: &Context<Self>) -> Control {
        let colors = self.colors();
        let current = matches!(item.action, Action::UseTheme(theme) if theme == self.theme);
        row()
            .id(("option", i))
            .stable(format!("option.{i}"))
            .role(Role::ListBoxOption)
            .aria_label(if current {
                SharedString::from(format!("{}, current", item.label))
            } else {
                item.label.clone()
            })
            .aria_selected(selected)
            .when(selected, |x| {
                x.bg(c(colors.surface_3)).aria_active_descendant()
            })
            .cursor_pointer()
            .hover(|x| x.bg(c(colors.surface_3)))
            .h(s(9))
            .px_2()
            .gap_3()
            .rounded(s(1))
            .font_weight(weight(Weight::Medium))
            .child(item.label.clone())
            .child(spacer())
            .child(
                tiny(if current {
                    "Current".into()
                } else {
                    item.shortcut(cx)
                })
                .font_weight(weight(Weight::Regular))
                .text_color(c(colors.text_muted)),
            )
            .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
            .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                this.choose(item.clone(), e.modifiers(), w, cx)
            }))
    }
    pub(crate) fn live_region(&self, w: &mut Window, cx: &Context<Self>) -> Control {
        // Render an empty frame before restoring identical text on the same node.
        let message = if self.feedback.repeating {
            let generation = self.feedback.generation;
            cx.on_next_frame(w, move |this, _, cx| {
                if this.feedback.generation == generation {
                    this.feedback.repeating = false;
                    cx.notify();
                }
            });
            ""
        } else {
            self.feedback.announcement
        };
        div()
            .id("announce")
            .role(Role::Status)
            .aria_label(message)
            .when(!message.is_empty(), |x| x.aria_value(message))
            .a11y_synthetic_children(|builder| {
                let node = builder.parent_node();
                node.set_live(accesskit::Live::Polite);
                #[cfg(test)]
                node.set_role_description(format!("{:?}", node.live().unwrap()));
            })
            .absolute()
            .size(px(1.))
    }
    pub(crate) fn toast(colors: Colors, message: &'static str) -> Div {
        div()
            .absolute()
            .child(message)
            .whitespace_nowrap()
            .bottom(s(6))
            .right(s(6))
            .bg(c(colors.surface_3))
            .border_1()
            .border_color(c(colors.control))
            .p_3()
            .rounded(s(2))
    }
}
