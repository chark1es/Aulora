//! The notification area. `tray-icon` succeeds also when Windows didn't take
//! the icon, such as before Explorer is ready, and adds it once Explorer
//! starts again. So ask Windows whether the icon is there now.
use super::*;
use ::windows::{
    Win32::UI::WindowsAndMessaging::{FindWindowW, IsHungAppWindow},
    core::w,
};
use async_channel::Sender;
use std::{cell::RefCell, sync::Arc};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{CheckMenuItem, Menu, MenuEvent, MenuItem},
};

pub struct Tray(TrayIcon, RefCell<Sighting>, RefCell<String>);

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
        let clicked = events;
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
        Ok(Self(
            tray,
            RefCell::default(),
            RefCell::new("Aulora".into()),
        ))
    }

    /// Whether Windows has the icon, also when it is in the hidden part.
    /// Changing an icon fails unless it is registered. That waits for the
    /// taskbar, so don't ask one that has stopped answering.
    fn is_there(&self) -> Option<bool> {
        // SAFETY: both only look, and both accept a window that has gone.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let hung = unsafe {
            let Ok(taskbar) = FindWindowW(w!("Shell_TrayWnd"), None) else {
                return Some(false);
            };
            IsHungAppWindow(taskbar).as_bool()
        };
        (!hung).then(|| self.0.set_tooltip(Some(&*self.2.borrow())).is_ok())
    }

    /// Looks again. Returns whether the icon is there if that has changed.
    pub fn look(&self) -> Option<bool> {
        let there = self.is_there();
        self.1.borrow_mut().saw(there)
    }

    /// Whether the app may leave its icon alone now. After a no it counts as
    /// gone until it is seen again.
    pub fn check(&self) -> bool {
        let there = self.is_there();
        self.1.borrow_mut().check(there)
    }

    pub fn update(&self, call: CallState, badge: Badge) {
        let words = words(call, badge);
        if *self.2.borrow() != words {
            // Windows reads the tooltip out as the icon's name.
            let _ = self.0.set_tooltip(Some(&words));
            if let Ok(icon) = Icon::from_rgba(marked(32, badge), 32, 32) {
                let _ = self.0.set_icon(Some(icon));
            }
            self.2.replace(words);
        }
        if let Ok(menu) = menu(call) {
            self.0.set_menu(Some(Box::new(menu)));
        }
    }
}
