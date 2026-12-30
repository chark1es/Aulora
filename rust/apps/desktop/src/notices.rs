//! What only this system can do for notices: show them, play their sounds, and put a number on
//! the app's icon. `aulora-for-you` decides. Nothing of a message ever goes to the log.

#[cfg(target_os = "linux")]
mod linux;
mod sound;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(test)]
pub(crate) use sound::PLAYED;

use crate::{APP_ID, Event, desktop::Desktop, disk, people::People};
use async_channel::Sender;
use aulora_client_notices::{Badge, Cue, Notice, Settings, Sounds, View};
use aulora_for_you::{Model, Opened, System, Way, views, way};
use aulora_from_1x::{Part, Past};
use aulora_preferences::NoticesFile;
use aulora_ui_gpui::{
    Shell,
    diagnostics::{Level, record},
    features::open_external,
};
#[cfg(target_os = "linux")]
use gpui::Task;
use gpui::{App, Entity, SystemNotification};
#[cfg(target_os = "linux")]
use std::time::Duration;
use std::{
    rc::{Rc, Weak},
    sync::Arc,
};

struct Local {
    desktop: Weak<Desktop>,
    file: Option<Arc<NoticesFile>>,
    player: sound::Player,
    /// GPUI can't take a notice away on Linux, and doesn't guard its text.
    #[cfg(target_os = "linux")]
    shade: Option<linux::Shade>,
}

/// Whether this run may use the reader's settings, the bus and the speakers. Tests leave those
/// of whoever runs them alone.
fn is_real(desktop: &Desktop) -> bool {
    !cfg!(test) && !desktop.is_diagnostic()
}

/// Call it once people can sign in, and before the first window opens.
pub fn start(desktop: &Rc<Desktop>, events: Sender<Event>, cx: &mut App) -> Entity<Model> {
    cx.set_app_identity(APP_ID, "Aulora");
    let real = is_real(desktop);
    let file = NoticesFile::for_this_run().filter(|_| real);
    let clicked = events.clone();
    cx.on_system_notification_response(move |response, _| {
        // Fails only once the app is ending.
        let _ = clicked.try_send(Event::Notice(response.tag.to_string()));
    });
    let system = Local {
        desktop: Rc::downgrade(desktop),
        player: sound::Player::new(real),
        file: file.map(Arc::new),
        #[cfg(target_os = "linux")]
        shade: real.then(|| linux::Shade::start(events)).flatten(),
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
            Way::Web(page) => {
                open_external(&page, cx);
            }
        }
    })
    .detach();
    model
}

/// Takes over the sounds that somebody chose in 1.x, as soon as its files are read.
pub fn follow_past(
    desktop: &Desktop,
    people: &Entity<People>,
    model: &Entity<Model>,
    cx: &mut App,
) {
    if let Some(file) = NoticesFile::for_this_run().filter(|_| is_real(desktop)) {
        take_when_read(file, people, model, cx);
    }
}

fn take_when_read(file: NoticesFile, people: &Entity<People>, model: &Entity<Model>, cx: &mut App) {
    let (mut file, model) = (Some(file), model.downgrade());
    cx.observe(people, move |people, cx| {
        if people.read(cx).past().is_none() {
            return;
        }
        // Once for each start. Without this a full disk would be tried all the time.
        if let (Some(file), Some(model)) = (file.take(), model.upgrade()) {
            take_sounds(&file, &people, &model, cx);
        }
    })
    .detach();
}

/// What somebody has chosen in 2.0 always counts more. 1.x's choice is over only once it is
/// saved here. Otherwise the next start finds it again.
fn take_sounds(file: &NoticesFile, people: &Entity<People>, model: &Entity<Model>, cx: &mut App) {
    let sounds = people.read(cx).past().and_then(Past::sounds);
    let Some(sounds) = sounds.and_then(Sounds::of_1x) else {
        return;
    };
    match file.load() {
        Ok(None) => {
            let settings = Settings {
                sounds,
                ..model.read(cx).settings().clone()
            };
            let text = serde_json::to_string(&settings).unwrap_or_default();
            let saved = file.save(&text);
            // It counts for this run in any case.
            model.update(cx, |model, cx| model.set(|all| *all = settings, cx));
            if let Err(error) = saved {
                return record(Level::Error, "notices", format!("from 1.x: {error}"));
            }
        }
        Ok(Some(_)) => {}
        // Somebody may have chosen something. Nobody knows, so everything stays as it is.
        Err(error) => return record(Level::Warning, "notices", format!("load: {error}")),
    }
    people.update(cx, |people, _| people.past_chosen(Part::Sounds));
}

impl Local {
    /// What someone chose before, or what is usual if that can't be read.
    fn saved(&self) -> Settings {
        let saved = self.file.as_ref().map(|file| file.load()).transpose();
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

    #[cfg(target_os = "linux")]
    fn hidden(&self, cx: &mut App) -> Option<Task<()>> {
        /// A service that doesn't answer keeps nobody from quitting.
        const LONGEST: Duration = Duration::from_secs(2);
        let (ends, ended) = async_channel::bounded(1);
        if !self.shade.as_ref()?.rest(ends.clone()) {
            return None;
        }
        let limit = cx.background_executor().timer(LONGEST);
        Some(cx.spawn(async move |cx| {
            let late = cx.background_executor().spawn(async move {
                limit.await;
                let _ = ends.try_send(());
            });
            let _ = ended.recv().await;
            drop(late);
        }))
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

    fn keep(&self, settings: &Settings, cx: &mut App) {
        let Some(file) = self.file.clone() else {
            return;
        };
        let text = serde_json::to_string(settings).unwrap_or_default();
        disk::write("notices", cx, move || {
            if let Err(error) = file.save(&text) {
                record(Level::Error, "notices", format!("save: {error}"));
            }
        });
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
mod tests;
