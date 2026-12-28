//! The notification area. `tray-icon` adds the icon again when Explorer
//! restarts, so once it is there it stays.
use super::*;
use async_channel::Sender;
use std::sync::Arc;
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{CheckMenuItem, Menu, MenuEvent, MenuItem},
};

pub struct Tray(TrayIcon);

const CHOICES: [(Choice, &str); 5] = [
    (Choice::Mute, "mute"),
    (Choice::Deafen, "deafen"),
    (Choice::LeaveCall, "leave"),
    (Choice::Show, "show"),
    (Choice::Quit, "quit"),
];

fn menu(call: CallState) -> tray_icon::menu::Result<Menu> {
    let menu = Menu::new();
    for item in items(call) {
        let id = CHOICES
            .iter()
            .find(|(choice, _)| *choice == item.choice)
            .map_or("", |(_, id)| id);
        match item.checked {
            Some(on) => menu.append(&CheckMenuItem::with_id(id, item.label, true, on, None))?,
            None => menu.append(&MenuItem::with_id(id, item.label, true, None))?,
        }
    }
    Ok(menu)
}

impl Tray {
    /// Call on the main thread, whose message loop the icon uses.
    pub fn start(call: CallState, events: Sender<Event>) -> Result<Self, String> {
        let icon = Icon::from_rgba(icon(32), 32, 32).map_err(|error| error.to_string())?;
        let menu = menu(call).map_err(|error| error.to_string())?;
        let tray = TrayIconBuilder::new()
            .with_tooltip("Aulora")
            .with_icon(icon)
            .with_menu(Box::new(menu))
            // A click shows the app. The menu is on the right button.
            .with_menu_on_left_click(false)
            .build()
            .map_err(|error| error.to_string())?;
        let chosen = events.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let id: &str = event.id().as_ref();
            if let Some((choice, _)) = CHOICES.iter().find(|(_, it)| *it == id) {
                send(&chosen, *choice);
            }
        })));
        let clicked = events.clone();
        TrayIconEvent::set_event_handler(Some(move |event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                send(&clicked, Choice::Show);
            }
        }));
        let _ = events.try_send(Event::TrayPresent(true));
        Ok(Self(tray))
    }

    pub fn update(&self, call: CallState) {
        if let Ok(menu) = menu(call) {
            self.0.set_menu(Some(Box::new(menu)));
        }
    }
}
