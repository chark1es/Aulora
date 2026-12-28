//! What only this system can do for notices: show them, play their sounds, and put a number on
//! the app's icon. `aulora-for-you` decides. Nothing of a message ever goes to the log.

#[cfg(target_os = "linux")]
mod linux;
mod sound;
#[cfg(target_os = "windows")]
mod windows;

use crate::{APP_ID, Event, desktop::Desktop};
use async_channel::Sender;
use aulora_client_notices::{Badge, Cue, Notice, Settings, View};
use aulora_for_you::{Model, Opened, System, Way, views, way};
use aulora_preferences::NoticesFile;
use aulora_ui_gpui::{
    Shell,
    diagnostics::{Level, record},
};
use gpui::{App, Entity, SystemNotification};
use std::rc::{Rc, Weak};

struct Local {
    desktop: Weak<Desktop>,
    file: Option<NoticesFile>,
    player: sound::Player,
    /// GPUI can't take a notice away on Linux, and doesn't guard its text.
    #[cfg(target_os = "linux")]
    shade: Option<linux::Shade>,
}

/// Call it once people can sign in, and before the first window opens.
pub fn start(desktop: &Rc<Desktop>, events: Sender<Event>, cx: &mut App) -> Entity<Model> {
    cx.set_app_identity(APP_ID, "Aulora");
    // Tests leave the settings, the bus and the speakers of whoever runs them alone.
    let real = !cfg!(test) && !desktop.is_diagnostic();
    let file = NoticesFile::for_this_run().filter(|_| real);
    let clicked = events.clone();
    cx.on_system_notification_response(move |response, _| {
        // Fails only once the app is ending.
        let _ = clicked.try_send(Event::Notice(response.tag.to_string()));
    });
    let system = Local {
        desktop: Rc::downgrade(desktop),
        player: sound::Player::new(real),
        #[cfg(target_os = "linux")]
        shade: real.then(|| linux::Shade::start(events)).flatten(),
        file,
    };
    let settings = system.saved();
    let model = aulora_for_you::start(settings, system, cx);
    let desktop = Rc::downgrade(desktop);
    cx.subscribe(&model, move |_, opened: &Opened, cx| {
        let (Some(desktop), Some(way)) =
            (desktop.upgrade(), way(opened.account, &opened.place, cx))
        else {
            return;
        };
        match way {
            Way::Here(link) => desktop.follow(&link.to_string(), cx),
            Way::Web(page) => cx.open_url(&page),
        }
    })
    .detach();
    model
}

impl Local {
    /// What someone chose before, or what is usual if that can't be read.
    fn saved(&self) -> Settings {
        let saved = self.file.as_ref().map(NoticesFile::load).transpose();
        let saved = saved.unwrap_or_else(|error| {
            record(Level::Warning, "notices", format!("load: {error}"));
            None
        });
        let saved = saved.flatten();
        saved
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }
}

impl System for Local {
    fn show(&self, notice: &Notice, cx: &mut App) {
        let body = body(notice, jiff::tz::TimeZone::system());
        #[cfg(target_os = "linux")]
        if let Some(shade) = &self.shade {
            return shade.show(notice, body);
        }
        cx.show_system_notification(SystemNotification {
            tag: notice.id.clone().into(),
            title: notice.title.clone().into(),
            body: body.into(),
            actions: vec![],
        });
    }

    fn hide(&self, id: &str, cx: &mut App) {
        #[cfg(target_os = "linux")]
        if let Some(shade) = &self.shade {
            return shade.hide(id);
        }
        cx.dismiss_system_notification(id).detach();
    }

    fn play(&self, cue: Cue, volume: u8, _: &mut App) {
        self.player.play(cue, volume);
    }

    fn badge(&self, badge: Badge, cx: &mut App) {
        let Some(desktop) = self.desktop.upgrade() else {
            return;
        };
        if !desktop.set_badge(badge, cx) {
            return;
        }
        #[cfg(target_os = "linux")]
        if let Some(shade) = &self.shade {
            shade.count(badge.count);
        }
        #[cfg(target_os = "macos")]
        dock(badge);
        #[cfg(target_os = "windows")]
        for window in desktop.windows.handles() {
            let _ = window.update(cx, |_, window, _| windows::mark(window, badge));
        }
    }

    fn count(&self, account: u64, cx: &mut App) {
        let Some(desktop) = self.desktop.upgrade() else {
            return;
        };
        desktop.count(account, cx);
    }

    fn front(&self, cx: &mut App) -> Option<Vec<View>> {
        let desktop = self.desktop.upgrade()?;
        let mut seen = vec![];
        for window in desktop.windows.handles() {
            let window = window.downcast::<Shell>()?;
            // Fails while the window is being drawn or changed.
            let own = window.update(cx, |shell, window, cx| shell.in_front(window, cx));
            seen.extend(own.ok()?);
        }
        Some(views(&seen, cx))
    }

    fn keep(&self, settings: &Settings, _: &mut App) {
        let Some(file) = &self.file else { return };
        let text = serde_json::to_string(settings).unwrap_or_default();
        if let Err(error) = file.save(&text) {
            record(Level::Error, "notices", format!("save: {error}"));
        }
    }

    fn tell(&self, words: &str, cx: &mut App) {
        if let Some(desktop) = self.desktop.upgrade() {
            desktop.say(words, cx);
        }
    }
}

/// The body, with the time that it speaks of.
fn body(notice: &Notice, zone: jiff::tz::TimeZone) -> String {
    let when = notice.when.and_then(|at| {
        let time = jiff::Timestamp::from_millisecond(at).ok()?;
        let time = time.to_zoned(zone);
        Some(time.strftime("%A, %-d %B, %H:%M").to_string())
    });
    match when {
        Some(when) if notice.body.is_empty() => when,
        Some(when) => format!("{} {when}", notice.body),
        None => notice.body.clone(),
    }
}

/// The number on the icon in the Dock.
#[cfg(target_os = "macos")]
fn dock(badge: Badge) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;
    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    let label = aulora_client_chat::unread::label(badge.count);
    let label = (badge.count > 0).then(|| NSString::from_str(&label));
    let tile = NSApplication::sharedApplication(main).dockTile();
    tile.setBadgeLabel(label.as_deref());
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_client_notices::{Kind, Place};

    #[test]
    fn a_time_stands_after_the_body() {
        let mut notice = Notice {
            id: "n".into(),
            account: 1,
            kind: Kind::Meeting,
            place: Place::ForYou,
            title: "Trail plan is planned".into(),
            body: "You are invited.".into(),
            when: Some(1_800_000_000_000),
            group: "g".into(),
            cue: None,
            until: None,
        };
        let utc = || jiff::tz::TimeZone::UTC;
        let words = "You are invited. Friday, 15 January, 08:00";
        assert_eq!(body(&notice, utc()), words);
        notice.body.clear();
        assert_eq!(body(&notice, utc()), "Friday, 15 January, 08:00");
        notice.when = None;
        assert_eq!(body(&notice, utc()), "");
    }
}
