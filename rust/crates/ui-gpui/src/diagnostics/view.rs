//! The Diagnostics screen: the log, with Copy, Export and Clear. It shows the
//! same text that a report contains, so nothing leaves unseen.
use super::*;
use crate::features::{Feature, Host, Manifest, Screen};
use aulora_workspace::Route;
use std::rc::Rc;

pub struct DiagnosticsFeature;

impl Feature for DiagnosticsFeature {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "diagnostics",
            name: "Diagnostics",
            glyph: "wave",
        }
    }
    fn title(&self, route: &Route) -> Option<SharedString> {
        route.is_home().then(|| "Diagnostics".into())
    }
    fn open(&self, _: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        Rc::new(DiagnosticsScreen(cx.new(|cx| {
            // Entries can come from any thread, so look for new ones instead
            // of being told. Nothing redraws while there are none.
            cx.spawn(async move |this: WeakEntity<DiagnosticsView>, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let seen = this.update(cx, |this, cx| {
                        if this.version != log(|log| log.version) {
                            cx.notify();
                        }
                    });
                    if seen.is_err() {
                        break;
                    }
                }
            })
            .detach();
            DiagnosticsView {
                host,
                focus: cx.focus_handle().tab_stop(true),
                scroll: ScrollHandle::new(),
                version: 0,
            }
        })))
    }
}

struct DiagnosticsScreen(Entity<DiagnosticsView>);
impl Screen for DiagnosticsScreen {
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).focus.clone()
    }
}

struct DiagnosticsView {
    host: Host,
    focus: FocusHandle,
    scroll: ScrollHandle,
    version: u64,
}

fn tool(host: &Host, colors: Colors, id: &'static str, name: &'static str) -> Control {
    control(colors, id, name)
        .stable(host.control_id(&format!("diagnostics.{id}")))
        .h(s(8))
        .px_3()
        .bg(c(colors.surface_2))
        .hover(|x| x.bg(c(colors.surface_3)))
        .child(name)
}

impl DiagnosticsView {
    fn copy(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let report = self.host.report(w, cx);
        cx.write_to_clipboard(ClipboardItem::new_string(report));
        self.host.announce("Diagnostics copied", cx);
    }

    fn export(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        // Take it now, so the file has what is on screen.
        let report = self.host.report(w, cx);
        let chosen = cx.prompt_for_new_path(&std::env::temp_dir(), Some("aulora-diagnostics.txt"));
        let host = self.host.clone();
        cx.spawn(async move |_, cx| {
            let message = match chosen.await {
                Ok(Ok(Some(path))) => {
                    let write = cx
                        .background_executor()
                        .spawn(async move { std::fs::write(path, report) });
                    match write.await {
                        Ok(()) => "Diagnostics exported",
                        Err(error) => {
                            record(Level::Error, "diagnostics", format!("export: {error}"));
                            "Could not write that file"
                        }
                    }
                }
                Ok(Ok(None)) => return,
                // Some Linux desktops have no file dialog.
                _ => "Could not open a file dialog. Use Copy instead.",
            };
            cx.update(|cx| host.announce(message, cx));
        })
        .detach();
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        log(Log::clear);
        self.host.announce("Diagnostics cleared", cx);
        cx.notify();
    }

    fn tools(&self, colors: Colors, cx: &Context<Self>) -> Div {
        row()
            .flex_none()
            .flex_wrap()
            .gap_2()
            .p_3()
            .border_b_1()
            .border_color(c(colors.border))
            .child(
                tool(&self.host, colors, "copy", "Copy report")
                    .on_click(cx.listener(|this, _, w, cx| this.copy(w, cx))),
            )
            .child(
                tool(&self.host, colors, "export", "Export report…")
                    .on_click(cx.listener(|this, _, w, cx| this.export(w, cx))),
            )
            .child(
                tool(&self.host, colors, "clear", "Clear log")
                    .on_click(cx.listener(|this, _, _, cx| this.clear(cx))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(s(60))
                    .text_size(fs(FontSize::Tiny))
                    .text_color(c(colors.text_muted))
                    .child(
                        "Kept in memory on this device. Aulora doesn’t log message text or \
                         names, and removes the addresses, links, file paths, IDs and keys \
                         it recognizes. Read the report before you share it.",
                    ),
            )
    }
}

impl Render for DiagnosticsView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.host.colors(cx);
        let state = self.host.state(w, cx);
        let (version, dropped, entries) = log(|log| {
            let entries: Vec<_> = log.entries.iter().cloned().collect();
            (log.version, log.dropped, entries)
        });
        self.version = version;
        let empty = entries.is_empty();
        col()
            .size_full()
            .bg(c(colors.chat))
            .child(self.tools(colors, cx))
            .child(
                col()
                    .id("diagnostics")
                    .stable(self.host.control_id("diagnostics"))
                    .track_focus(&self.focus)
                    .role(Role::Log)
                    .aria_label("Diagnostics log")
                    .focus_visible(|x| x.shadow(ring(colors)))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .p_4()
                    .gap_1()
                    .text_size(fs(FontSize::Tiny))
                    .children(state.lines().map(|line| {
                        div()
                            .text_color(c(colors.text_muted))
                            .child(line.to_owned())
                    }))
                    .when(dropped > 0, |x| {
                        x.child(format!("{dropped} older entries dropped"))
                    })
                    .when(empty, |x| {
                        x.child("Nothing has gone wrong since Aulora started.")
                    })
                    .children(entries.into_iter().enumerate().map(|(i, entry)| {
                        let line = entry.line();
                        div()
                            .id(("entry", i))
                            .stable(self.host.control_id(&format!("diagnostics.entry.{i}")))
                            .role(Role::ListItem)
                            .aria_label(line.clone())
                            .when(entry.level == Level::Error, |x| {
                                x.text_color(c(colors.danger))
                            })
                            .child(line)
                    })),
            )
    }
}

impl Host {
    fn state(&self, w: &Window, cx: &App) -> String {
        self.read(cx, |shell| shell.diagnostic_state(w, cx))
            .unwrap_or_default()
    }
    fn report(&self, w: &Window, cx: &App) -> String {
        self.read(cx, |shell| shell.diagnostic_report(w, cx))
            .unwrap_or_default()
    }
}
