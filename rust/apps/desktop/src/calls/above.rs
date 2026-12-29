//! A small window with the call that stays above all others. Closing it never ends the call.
//! It is for macOS and Windows: Linux gives apps no dependable way to stay on top.
use super::{Calling, name, pictures::Pictures};
use crate::people::{People, id_of};
use aulora_media::{
    engine::{CallView, Command, ParticipantView, TileKey},
    pip::{Area, Geometry, MIN_SIZE, SETTLE_MS, Screen, open_at},
    transport::Source,
};
use aulora_ui_gpui::{
    features::Host,
    kit::{self, Kind},
};
use gpui::{
    AnyElement, App, AppContext, Bounds, Context, Entity, EntityId, FocusHandle, KeyDownEvent,
    MouseButton, ObjectFit, Role, SharedString, Subscription, Task, Window, WindowBounds,
    WindowKind, WindowOptions, canvas, div, img, point, prelude::*, px, size,
};
use std::{collections::HashSet, path::PathBuf, time::Duration};

pub fn is_offered() -> bool {
    cfg!(any(target_os = "macos", target_os = "windows", test))
}

/// Someone wants the page of the call, on the server with this ID.
pub struct BackToCall(pub SharedString);

pub struct Above {
    people: Entity<People>,
    calling: Entity<Calling>,
    pictures: Entity<Pictures>,
    /// For the colors of the window that it came from.
    host: Host,
    focus: FocusHandle,
    folder: Option<PathBuf>,
    /// Who spoke last. They stay until someone else does.
    speaker: Option<String>,
    /// Remembers the place once the window has come to rest.
    rests: Option<Task<()>>,
    tab: EntityId,
    /// Whose picture it asked for last.
    #[cfg(test)]
    pub(super) asked: Option<TileKey>,
    _follows: Vec<Subscription>,
}

/// Screens in the system's own units, the main one first.
fn screens(cx: &App) -> Vec<Screen> {
    let main = cx.primary_display().map(|display| display.id());
    let mut all = cx.displays();
    all.sort_by_key(|display| Some(display.id()) != main);
    let area = |bounds: Bounds<gpui::Pixels>| Area {
        x: bounds.origin.x.as_f32() as i32,
        y: bounds.origin.y.as_f32() as i32,
        width: bounds.size.width.as_f32() as u32,
        height: bounds.size.height.as_f32() as u32,
    };
    let screens = all.iter().map(|display| Screen {
        work_area: area(display.visible_bounds()),
        scale: 1.,
    });
    screens.collect()
}

/// Opens it, or closes the one that is there.
pub fn toggle(calling: &Entity<Calling>, host: &Host, cx: &mut App) {
    if let Some(open) = calling.update(cx, |calling, _| calling.above.take()) {
        let _ = open.update(cx, |_, w, _| w.remove_window());
        return;
    }
    let folder = calling.read(cx).people.read(cx).folder();
    let folder = folder.map(ToOwned::to_owned);
    let saved = folder.as_deref().and_then(Geometry::read);
    let Some(place) = open_at(saved, &screens(cx)) else {
        return;
    };
    let bounds = Bounds::new(
        point(px(place.x as f32), px(place.y as f32)),
        size(px(place.width as f32), px(place.height as f32)),
    );
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(MIN_SIZE.0 as f32), px(MIN_SIZE.1 as f32))),
        titlebar: None,
        kind: WindowKind::PopUp,
        // Whoever opens it goes on with something else.
        focus: false,
        app_owns_titlebar_drag: true,
        ..WindowOptions::default()
    };
    let (own, host) = (calling.clone(), host.clone());
    let opened = cx.open_window(options, move |window, cx| {
        window.set_window_title("Aulora call");
        cx.new(|cx| Above::new(own, host, folder, window, cx))
    });
    let calling = calling.downgrade();
    cx.spawn(async move |cx| {
        if let Ok(window) = opened.await {
            let _ = calling.update(cx, |calling, cx| {
                calling.above = Some(window);
                // The call can be over by now.
                calling.follow_window(cx);
                cx.notify();
            });
        }
    })
    .detach();
}

impl Above {
    fn new(
        calling: Entity<Calling>,
        host: Host,
        folder: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (people, pictures) = {
            let calling = calling.read(cx);
            (calling.people.clone(), calling.pictures.clone())
        };
        let follows = vec![
            cx.observe(&calling, |_, _, cx| cx.notify()),
            cx.observe(&pictures, |_, _, cx| cx.notify()),
            cx.observe_window_bounds(window, |this: &mut Self, w, cx| this.moved(w, cx)),
            cx.on_release(|this: &mut Self, cx| {
                let tab = this.tab;
                this.pictures
                    .update(cx, |all, cx| all.keep(tab, &HashSet::new(), cx));
                this.calling.update(cx, |calling, cx| {
                    calling.above = None;
                    cx.notify();
                });
            }),
        ];
        Self {
            people,
            calling,
            pictures,
            host,
            focus: cx.focus_handle().tab_stop(true),
            folder,
            speaker: None,
            rests: None,
            tab: cx.entity_id(),
            #[cfg(test)]
            asked: None,
            _follows: follows,
        }
    }

    fn moved(&mut self, w: &Window, cx: &Context<Self>) {
        let Some(folder) = self.folder.clone() else {
            return;
        };
        let bounds = w.window_bounds().get_bounds();
        let place = Geometry {
            x: bounds.origin.x.as_f32() as i32,
            y: bounds.origin.y.as_f32() as i32,
            width: f64::from(bounds.size.width.as_f32()),
            height: f64::from(bounds.size.height.as_f32()),
        };
        self.rests = Some(cx.background_executor().spawn({
            let rest = cx
                .background_executor()
                .timer(Duration::from_millis(SETTLE_MS));
            async move {
                rest.await;
                // It opens in the corner next time.
                let _ = place.write(&folder);
            }
        }));
    }

    /// Whose picture it is: the shared screen, or else whoever spoke last.
    fn shown<'a>(&mut self, view: &'a CallView) -> Option<(&'a ParticipantView, Source)> {
        let others = || view.participants.iter().filter(|one| !one.is_self);
        if let Some(sharer) = others().find(|one| one.row.media.sharing) {
            return Some((sharer, Source::Share));
        }
        if let Some(speaker) = others().find(|one| one.speaking) {
            self.speaker = Some(speaker.row.identity.0.clone());
        }
        let last = others().find(|one| Some(&one.row.identity.0) == self.speaker.as_ref());
        let person = last
            .or_else(|| others().next())
            .or_else(|| view.participants.first())?;
        Some((person, Source::Camera))
    }

    fn picture(&self, tile: &TileKey, fit: ObjectFit, cx: &Context<Self>) -> Option<AnyElement> {
        let picture = self.pictures.read(cx).get(tile)?;
        let picture = img(picture).absolute().size_full().object_fit(fit);
        Some(picture.into_any_element())
    }
}

impl Render for Above {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        w.set_rem_size(kit::space(4));
        let colors = self.host.colors(cx);
        let now = self.calling.read(cx).now.clone();
        let shown = now.as_ref().and_then(|(number, view)| {
            let (person, source) = self.shown(view)?;
            let account = self.people.read(cx).accounts().account(*number)?;
            let who = name(account, &person.row);
            // The workspace can turn the pictures here off, if they have a fault.
            let workspace = account.lists.workspace();
            let has_picture = workspace.is_none_or(|about| about.pip_video_enabled)
                && (source == Source::Share || person.row.media.camera);
            let tile = has_picture.then(|| person.tile(source));
            Some((who, tile, source, person.speaking, id_of(account)))
        });
        let drawn: HashSet<TileKey> = shown
            .iter()
            .filter_map(|(_, tile, ..)| tile.clone())
            .collect();
        #[cfg(test)]
        {
            self.asked = drawn.iter().next().cloned();
        }
        let tab = self.tab;
        self.pictures
            .update(cx, |all, cx| all.keep(tab, &drawn, cx));
        let muted = now.as_ref().is_some_and(|(_, view)| view.media.muted);
        let (who, tile, source, speaks, server) =
            shown.unwrap_or_else(|| ("Call".into(), None, Source::Camera, false, None));
        let fit = if source == Source::Share {
            ObjectFit::Contain
        } else {
            ObjectFit::Cover
        };
        let picture = tile.as_ref().and_then(|tile| self.picture(tile, fit, cx));
        let face = picture.is_none().then(|| kit::face(colors, &who, 14));
        let measured = tile.map(|tile| {
            let pictures = self.pictures.clone();
            canvas(
                move |bounds, w, cx| {
                    let scale = w.scale_factor();
                    let pixels = |side: gpui::Pixels| (side.as_f32() * scale).max(0.) as u32;
                    let size = (pixels(bounds.size.width), pixels(bounds.size.height));
                    pictures.update(cx, |all, cx| all.want(tab, tile, size, cx));
                },
                |_, (), _, _| {},
            )
            .absolute()
            .size_full()
        });
        let title = if source == Source::Share {
            format!("{who}’s screen")
        } else {
            who
        };
        // Said by a screen reader in the window that is in front.
        let reduced = self.calling.read(cx).reduced().map(|words| {
            let undo = kit::button(colors, "above.undo", "Undo", Kind::Other, true).on_click(
                cx.listener(|this, _, _, cx| {
                    this.calling
                        .update(cx, |calling, cx| calling.tell(Command::UndoReduction, cx));
                }),
            );
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .px_2()
                .pt_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(kit::note(colors, "above.reduced", words)),
                )
                .child(undo)
        });
        let mute = if muted { "Unmute" } else { "Mute" };
        let mute = kit::button(colors, "above.mute", mute, Kind::Other, true).on_click(
            cx.listener(move |this, _, _, cx| {
                this.calling
                    .update(cx, |calling, cx| calling.tell(Command::Mute(!muted), cx));
            }),
        );
        let leave = kit::button(colors, "above.leave", "Leave call", Kind::Other, true).on_click(
            cx.listener(|this, _, _, cx| {
                this.calling
                    .update(cx, |calling, cx| calling.tell(Command::Leave, cx));
            }),
        );
        let back = server.map(|server| {
            kit::button(colors, "above.back", "Open", Kind::Other, true)
                .aria_label("Open the call in Aulora")
                .on_click(cx.listener(move |this, _, _, cx| {
                    let back = BackToCall(server.clone());
                    this.calling.update(cx, |_, cx| cx.emit(back));
                }))
        });
        let close = kit::button(colors, "above.close", "Close", Kind::Quiet, true)
            .aria_label("Close this window. The call goes on.")
            .on_click(|_, w, _| w.remove_window());
        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_2()
            .py_1();
        // The system draws no title bar here, so this moves the window.
        let grip = div()
            .flex_1()
            .min_w_0()
            .truncate()
            .child(kit::paragraph("above.title", title));
        #[cfg(target_os = "windows")]
        let grip = grip.window_control_area(gpui::WindowControlArea::Drag);
        // Mouse only: every system has keys of its own to move a window.
        let grip = grip.on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move());
        let edge = if speaks {
            colors.secondary
        } else {
            colors.border
        };
        div()
            .id("above")
            .role(Role::Group)
            .aria_label("Call")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key != "tab" {
                    return;
                }
                if e.keystroke.modifiers.shift {
                    w.focus_prev(cx);
                } else {
                    w.focus_next(cx);
                }
                cx.stop_propagation();
            }))
            .flex()
            .flex_col()
            .size_full()
            .bg(kit::color(colors.bg))
            .text_color(kit::color(colors.text))
            .text_size(kit::small())
            .font_family(aulora_tokens::BODY)
            .border_2()
            .border_color(kit::color(edge))
            .child(head.child(grip).child(close))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .bg(kit::color(colors.surface_2))
                    .children(face)
                    .children(picture)
                    .children(measured),
            )
            .children(reduced)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .gap_2()
                    .p_2()
                    .child(mute)
                    .children(back)
                    .child(leave),
            )
    }
}
