//! The Settings screen: appearance, the window and a list of shortcuts.
use super::*;
use crate::features::{Feature, Host, Manifest, Place, Screen};
use aulora_workspace::{Route, commands::COMMANDS};
use std::rc::Rc;

pub struct SettingsFeature;

impl Feature for SettingsFeature {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "settings",
            name: "Settings",
            glyph: "side",
        }
    }
    fn title(&self, route: &Route) -> Option<SharedString> {
        route.is_home().then(|| "Settings".into())
    }
    fn open(&self, _: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        Rc::new(SettingsScreen(cx.new(|cx| {
            cx.observe_global::<Settings>(|_, cx| cx.notify()).detach();
            SettingsView {
                host,
                focus: cx.focus_handle().tab_stop(true),
                scroll: ScrollHandle::new(),
            }
        })))
    }
}

struct SettingsScreen(Entity<SettingsView>);
impl Screen for SettingsScreen {
    fn revision(&self, _: &App) -> u64 {
        0
    }
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).focus.clone()
    }
}

struct SettingsView {
    host: Host,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

fn section(host: &Host, name: &'static str) -> Control {
    heading(name)
        .id(name)
        .stable(host.control_id(&format!("settings.{name}")))
        .role(Role::Heading)
        .aria_level(2)
        .aria_label(name)
        .mt_4()
}

/// A switch with its label, and a line on why it can't be changed if it can't.
fn switch(
    host: &Host,
    colors: Colors,
    id: &'static str,
    name: &'static str,
    note: Option<&'static str>,
    on: bool,
) -> Control {
    control(colors, id, name)
        .stable(host.control_id(&format!("settings.{id}")))
        .role(Role::Switch)
        .aria_toggled(on.into())
        // It keeps its place in the Tab order, so a reader can hear why.
        .when_some(note, |x, note| {
            x.aria_description(note)
                .a11y_synthetic_children(document::disable)
                .cursor_default()
                .text_color(c(colors.text_muted))
        })
        .w_full()
        .min_h(s(10))
        .px_3()
        .gap_3()
        .bg(c(colors.surface_2))
        .child(
            col()
                .flex_1()
                .min_w_0()
                .items_start()
                .child(name)
                .when_some(note, |x, note| {
                    x.child(
                        div()
                            .text_size(fs(FontSize::Tiny))
                            .text_color(c(colors.text_muted))
                            .child(note),
                    )
                }),
        )
        // The word, not only a color or position, says which it is.
        .child(tiny(if on { "On" } else { "Off" }).font_weight(weight(Weight::Semibold)))
}

impl SettingsView {
    fn text_size(&self, colors: Colors, size: u16) -> Div {
        const IDS: [&str; TEXT_SIZES.len()] = [
            "80%", "90%", "100%", "110%", "125%", "150%", "175%", "200%", "250%",
        ];
        let sizes = TEXT_SIZES.into_iter().zip(IDS).map(|(percent, name)| {
            let chosen = percent == size;
            control(colors, name, format!("Text size {name}"))
                .stable(self.host.control_id(&format!("settings.text.{percent}")))
                .role(Role::RadioButton)
                .aria_toggled(chosen.into())
                .min_w(s(12))
                .h(s(8))
                .px_2()
                .bg(c(colors.surface_2))
                .hover(|x| x.bg(c(colors.surface_3)))
                .when(chosen, |x| {
                    x.bg(c(colors.surface_3))
                        .border_color(c(colors.control))
                        .font_weight(weight(Weight::Semibold))
                })
                .child(name)
                .on_click(move |_, _, cx| {
                    Settings::change(cx, |settings| settings.text_size = percent)
                })
        });
        row().flex_wrap().gap_2().children(sizes)
    }

    fn motion(&self, colors: Colors, settings: &Settings) -> Control {
        let system = settings.system.reduce_motion;
        switch(
            &self.host,
            colors,
            "motion",
            "Reduce motion",
            system.then_some("Your system asks for reduced motion, so it is always on."),
            system || settings.reduce_motion,
        )
        .when(!system, |x| {
            x.on_click(|_, _, cx| {
                Settings::change(cx, |settings| {
                    settings.reduce_motion = !settings.reduce_motion
                })
            })
        })
    }

    fn closing(&self, colors: Colors, settings: &Settings) -> Option<Control> {
        if cfg!(target_os = "macos") {
            return None;
        }
        let tray = settings.system.tray;
        Some(
            switch(
                &self.host,
                colors,
                "closing",
                "Quit Aulora when its window closes",
                (!tray).then_some("This desktop has no system tray to keep Aulora in."),
                settings.quits_on_close(),
            )
            .when(tray, |x| {
                x.on_click(|_, _, cx| {
                    Settings::change(cx, |settings| {
                        settings.quit_on_close = !settings.quit_on_close
                    })
                })
            }),
        )
    }

    /// The way to what others made. The app brings that page, and a sample has none.
    fn licences(&self, colors: Colors, cx: &Context<Self>) -> Option<Div> {
        let route = Route::home("licences").ok()?;
        features::resolve(&route)?;
        let id = self.host.control_id("settings.licences");
        let button = kit::button(colors, id, "Licences", kit::Kind::Other, true).on_click(
            cx.listener(move |this, _, w, cx| this.host.open(&route, Place::Here, w, cx)),
        );
        Some(
            col()
                .gap_3()
                .items_start()
                .child(section(&self.host, "About"))
                .child(button),
        )
    }

    fn shortcuts(&self, colors: Colors, settings: &Settings) -> Control {
        let rows = COMMANDS.iter().enumerate().filter_map(|(i, command)| {
            let keys = settings.keymap.label(command.id);
            if keys.is_empty() {
                return None;
            }
            Some(
                row()
                    .id(("shortcut", i))
                    .stable(
                        self.host
                            .control_id(&format!("settings.key.{}", command.id)),
                    )
                    .role(Role::ListItem)
                    .aria_label(format!("{}, {keys}", command.label))
                    .min_h(s(8))
                    .gap_3()
                    .border_b_1()
                    .border_color(c(colors.border))
                    .child(div().flex_1().min_w_0().child(command.label))
                    .child(tiny(keys).text_color(c(colors.text_muted))),
            )
        });
        col()
            .id("shortcuts")
            .stable(self.host.control_id("settings.shortcuts"))
            .role(Role::List)
            .aria_label("Keyboard shortcuts")
            .children(rows)
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.host.colors(cx);
        let settings = Settings::get(cx);
        col()
            .id("settings")
            .stable(self.host.control_id("settings"))
            .track_focus(&self.focus)
            .role(Role::Group)
            .aria_label("Settings")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p_6()
            .items_center()
            .bg(c(colors.chat))
            .child(
                col()
                    .w_full()
                    .max_w(s(160))
                    .flex_none()
                    .gap_3()
                    .child(section(&self.host, "Text size"))
                    .child(self.text_size(colors, settings.text_size))
                    .child(section(&self.host, "Motion"))
                    .child(self.motion(colors, settings))
                    .children(self.closing(colors, settings).map(|closing| {
                        col()
                            .gap_3()
                            .child(section(&self.host, "Window"))
                            .child(closing)
                    }))
                    .children(self.licences(colors, cx))
                    .child(section(&self.host, "Keyboard shortcuts"))
                    .child(self.shortcuts(colors, settings)),
            )
    }
}
