use super::*;
// A disabled item stays focusable, so a reader can find it and hear why.
fn unavailable(row: Control) -> Control {
    row.cursor_default()
        .text_color(c(t::CONTROL))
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
        Menu::Message(..) => MESSAGE_MENU_WIDTH,
        _ => s(68),
    }
}
// 01g `.popover .item:focus-visible`: a ring inside the item, shown once the
// keyboard is in use.
fn item_ring(style: StyleRefinement) -> StyleRefinement {
    let style = style.shadow(vec![
        BoxShadow::new(px(0.), px(0.), c(t::FOCUS).into())
            .spread_radius(px(2.))
            .inset(),
    ]);
    // GPUI exposes painted quads to tests but not shadows, so mark the style.
    #[cfg(test)]
    let style = style.bg(TEST_RING);
    style
}
// Join and Jump sit under their own rules in the switcher.
fn ruled(item: Item) -> bool {
    matches!(item.action, Action::Jump) || item.label == "Join or create a server"
}
// 01g `.popover .sep`: full width, through the panel's padding.
fn menu_rule(i: usize) -> Div {
    div()
        .debug_selector(move || format!("menu.rule.{i}"))
        .h(px(1.))
        .flex_none()
        .my_1()
        .mx(-s(1))
        .bg(c(t::BORDER))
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
fn account_header(status: Control) -> Div {
    row()
        .debug_selector(|| "menu.header".into())
        .mx(-s(1))
        .py_3()
        .px_4()
        .gap_3()
        .border_b_1()
        .border_color(c(t::BORDER))
        .child(navigation::presence("eli", 10))
        .child(
            col()
                .child(label("Eli Rowan").font_weight(weight(Weight::Semibold)))
                .child(
                    status
                        .ml(-s(1))
                        .px_1()
                        .h(s(6))
                        .text_size(fs(FontSize::Tiny))
                        .text_color(c(t::TEXT_MUTED)),
                ),
        )
}
// 01g `.palette [role="presentation"]`.
fn group_heading(name: &'static str) -> Div {
    tiny(name)
        .line_height(relative(1.4))
        .pt_2()
        .px_2()
        .pb_1()
        .font_weight(weight(Weight::Semibold))
        .text_color(c(t::TEXT_MUTED))
}
// 01g `.palette-foot`: a 36px ruled strip.
fn palette_footer(text: &'static str) -> Div {
    row()
        .flex_none()
        .h(s(9))
        .px_4()
        .border_t_1()
        .border_color(c(t::BORDER))
        .child(tiny(text).text_color(c(t::TEXT_MUTED)))
}
// 01g `.popover`: 0 8px 24px, deeper than the action strip's elevation.
fn popover_shadow() -> Vec<BoxShadow> {
    vec![BoxShadow::new(px(0.), s(2), rgba(t::SHADOW_RGBA).into()).blur_radius(s(6))]
}
/// What a test sees painted behind a menu item that shows its ring.
#[cfg(test)]
pub(crate) const TEST_RING: Rgba = Rgba {
    r: 0.,
    g: 1.,
    b: 0.,
    a: 1.,
};
const MESSAGE_MENU_WIDTH: Pixels = px(t::space(48));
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
            .left((button.right() - MESSAGE_MENU_WIDTH).max(s(2)))
    }
    fn menu_row(&self, p: &Popup, i: usize, item: Item, cx: &Context<Self>) -> Control {
        let id = item.label;
        let disabled = p.menu.is_some_and(|menu| self.disabled(menu));
        let row = row()
            .id(("menu-item", i))
            .aria_label(match item.action {
                Action::Server(1) => "North Bay, 2 mentions",
                Action::Server(2) => "Open Trail, unread",
                _ => id,
            })
            .flex_none()
            .cursor_pointer()
            .rounded(s(1))
            .stable(format!("menu.{i}"))
            .debug_selector(move || format!("menu.{i}"))
            .track_focus(&p.handles[i])
            .focus_visible(item_ring)
            .role(Role::MenuItem)
            .w_full()
            .h(s(10))
            .justify_start()
            .px_3()
            .gap_3()
            .map(|x| {
                if disabled {
                    unavailable(x)
                } else {
                    x.hover(|x| x.bg(c(t::SURFACE_3))).on_click(cx.listener(
                        move |this, e: &ClickEvent, w, cx| this.choose(item, e.modifiers(), w, cx),
                    ))
                }
            });
        self.menu_content(row, p, i, item)
    }
    fn menu_content(&self, mut row: Control, p: &Popup, i: usize, item: Item) -> Control {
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
        self.menu_label(row, item, checked)
    }
    fn menu_label(&self, row: Control, item: Item, checked: Option<bool>) -> Control {
        let id = item.label;
        row.when(id == "Set a status message", |x| {
            x.gap_1().child(icon("pen").size(s(3)))
        })
        .when(id == "Join or create a server", |x| {
            x.child(icon("plus").size(s(5)))
        })
        .when(matches!(item.action, Action::Jump), |x| {
            x.text_size(fs(FontSize::Tiny))
                .justify_between()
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
                .when(v, |x| {
                    x.font_weight(weight(Weight::Semibold)).child(icon("check"))
                })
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
        .when(matches!(item.action, Action::Jump), |x| {
            x.h(s(9)).rounded_none()
        })
    }
    fn pane_start(&self, p: Pane, w: &Window) -> f32 {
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
        let panel = col()
            .absolute()
            .occlude()
            .rounded(s(2))
            .border_1()
            .border_color(c(t::BORDER))
            .bg(c(t::SURFACE_2))
            .shadow(popover_shadow());
        if let Some(menu) = p.menu {
            return self.menu_panel(menu, panel, p, w, cx);
        }
        self.palette_panel(panel, p, w, cx)
    }
    fn place_menu(&self, menu: Menu, panel: Div, w: &Window) -> Div {
        let left = self.offset();
        match menu {
            Menu::Servers | Menu::Elsewhere => {
                panel
                    .top(s(12))
                    .left(if self.server_list { s(3) } else { s(13) })
            }
            Menu::Account => panel.left(px(left) + s(2)).bottom(s(3)),
            Menu::Tabs(pane) => panel.top(s(22)).left(px(self.pane_start(pane, w)
                + self.pane_width(pane, w)
                - t::space(70))),
            Menu::Compose(tab) => {
                let p = self.workspace.root().owner(tab).unwrap();
                let dock = self.pane_width(p, w) >= t::DIRECTORY_WIDTH + t::CONVERSATION_MIN
                    && !self.views.hidden.contains(&tab);
                let x = self.pane_start(p, w)
                    + t::space(9)
                    + if dock { t::DIRECTORY_WIDTH } else { 0. };
                panel
                    .left(px(x.min(w.viewport_size().width.as_f32() - t::space(68))))
                    .bottom(s(25))
            }
            Menu::Message(tab, id) => self.beside_more(panel, tab, id, w),
        }
    }
    fn menu_panel(&self, menu: Menu, panel: Div, p: &Popup, w: &Window, cx: &Context<Self>) -> Div {
        div().absolute().inset_0().child(
            self.place_menu(menu, panel, w)
                .id("menu")
                .stable("menu")
                .debug_selector(|| "menu".into())
                .w(menu_width(menu))
                .max_h(w.viewport_size().height - s(24))
                .overflow_y_scroll()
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
        let mut entries = vec![];
        for (i, item) in self.menu_items(menu).into_iter().enumerate() {
            if ruled(item) {
                entries.push(menu_rule(i).into_any_element());
            }
            let entry = self.menu_row(p, i, item, cx);
            entries.push(if menu == Menu::Account && i == 0 {
                account_header(entry).into_any_element()
            } else {
                entry.into_any_element()
            });
        }
        entries
    }
    fn palette_panel(&self, panel: Div, p: &Popup, w: &Window, cx: &Context<Self>) -> Div {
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
            .pl(px(t::RAIL_WIDTH))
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
                    .child(palette_footer(footer)),
            )
    }
    // 01g `.palette-field`: an 8px inset, 48px frame on surface 1 that rings
    // while its input has focus.
    fn palette_field(&self, w: &Window, cx: &App) -> Div {
        let focused = self.query.focus_handle(cx).is_focused(w);
        row()
            .flex_none()
            .h(s(12))
            .m_2()
            .px_3()
            .gap_3()
            .bg(c(t::SURFACE_1))
            .border_1()
            .border_color(c(if focused { t::FOCUS } else { t::CONTROL }))
            .rounded(s(1))
            .when(focused, |x| {
                x.shadow(vec![
                    BoxShadow::new(px(0.), px(0.), c(t::FOCUS).into()).spread_radius(px(1.)),
                ])
            })
            .child(icon("search").text_color(c(t::TEXT_MUTED)))
            .child(spacer().child(self.query.clone()))
    }
    fn options(&self, items: &[Item], p: &Popup, w: &Window, cx: &Context<Self>) -> Control {
        col()
            .id("results")
            .stable("results")
            .role(Role::ListBox)
            .aria_label("Results")
            .when(items.is_empty(), |x| {
                x.child(
                    label("Nothing matches. Search message text instead.")
                        .p_2()
                        .text_color(c(t::TEXT_MUTED)),
                )
            })
            .max_h(w.viewport_size().height - s(60))
            .overflow_y_scroll()
            .px_2()
            .pb_2()
            .children(items.iter().copied().enumerate().map(|(i, item)| {
                col()
                    .when(i == 0 || items[i - 1].group() != item.group(), |x| {
                        x.when(i > 0, |x| x.mt_1())
                            .child(group_heading(item.group()))
                    })
                    .child(self.option(i, item, i == p.index, cx))
            }))
    }
    // 01g `.palette [role="option"]`: 36px, 8px inset, surface 3 when hovered
    // or selected; the meta is regular and muted.
    fn option(&self, i: usize, item: Item, selected: bool, cx: &Context<Self>) -> Control {
        row()
            .id(("option", i))
            .stable(format!("option.{i}"))
            .role(Role::ListBoxOption)
            .aria_label(item.label)
            .aria_selected(selected)
            .when(selected, |x| x.bg(c(t::SURFACE_3)).aria_active_descendant())
            .cursor_pointer()
            .hover(|x| x.bg(c(t::SURFACE_3)))
            .h(s(9))
            .px_2()
            .gap_3()
            .rounded(s(1))
            .font_weight(weight(Weight::Medium))
            .child(item.label)
            .child(spacer())
            .child(
                tiny(item.shortcut())
                    .font_weight(weight(Weight::Regular))
                    .text_color(c(t::TEXT_MUTED)),
            )
            .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
            .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                this.choose(item, e.modifiers(), w, cx)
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
    pub(crate) fn toast(message: &'static str) -> Div {
        div()
            .absolute()
            .child(message)
            .whitespace_nowrap()
            .bottom(s(6))
            .right(s(6))
            .bg(c(t::SURFACE_3))
            .border_1()
            .border_color(c(t::CONTROL))
            .p_3()
            .rounded(s(2))
    }
}
