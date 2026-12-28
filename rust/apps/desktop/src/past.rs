//! What somebody wrote in the 1.x app and never sent. Without anybody signed in it can be
//! copied, and in a workspace also put into its conversation, where that person sends it.
use crate::{people::People, workspace::route_to};
use aulora_api::{Id, chat::Locate};
use aulora_conversation::Slot;
use aulora_feature::HostAccount as _;
use aulora_from_1x::Work;
use aulora_ui_gpui::{
    Shell,
    features::{Host, Place},
    kit::{self, Kind},
};
use gpui::{
    App, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable, Render, Role, SharedString,
    Stateful, Subscription, WeakEntity, Window, div, prelude::*,
};
use jiff::{Timestamp, tz::TimeZone};

pub const TITLE: &str = "Unsent messages from the earlier app";
const ABOUT: &str = "Aulora never sends any of this by itself. The earlier app may have sent \
    something after it wrote this list, so look in the conversation first.";
const NOTHING: &str = "There is nothing left here.";
const GONE: &str = "This conversation isn’t here. You can still copy the text.";
const COPIED: &str = "Copied.";
const UNOWNED: &str = "The earlier app didn’t note who wrote this";

/// Where the list stands.
pub enum On {
    Tab(Host),
    /// The page for signing in.
    Cover(WeakEntity<Shell>),
}

pub struct PastView {
    people: Entity<People>,
    on: On,
    said: Option<(&'static str, bool)>,
    focus: FocusHandle,
    _follows: Subscription,
}

/// When it was written, where the reader is.
fn moment(at: i64) -> Option<String> {
    let at = Timestamp::from_millisecond(at).ok()?;
    let at = at.to_zoned(TimeZone::system());
    Some(at.strftime("%-d %B %Y, %H:%M").to_string())
}

impl PastView {
    pub fn new(people: Entity<People>, on: On, cx: &mut Context<Self>) -> Self {
        Self {
            _follows: cx.observe(&people, |_, _, cx| cx.notify()),
            people,
            on,
            said: None,
            focus: cx.focus_handle().tab_stop(true),
        }
    }

    fn colors(&self, cx: &App) -> &'static aulora_tokens::Palette {
        match &self.on {
            On::Tab(host) => host.colors(cx),
            On::Cover(shell) => {
                let colors = shell.read_with(cx, |shell, _| shell.cover_colors());
                colors.unwrap_or(aulora_tokens::Scheme::Dark.palette())
            }
        }
    }

    fn id(&self, name: &str) -> SharedString {
        match &self.on {
            On::Tab(host) => host.control_id(&format!("past.{name}")),
            On::Cover(_) => format!("past.{name}").into(),
        }
    }

    /// The account of the tab.
    fn number(&self, cx: &App) -> Option<u64> {
        let On::Tab(host) = &self.on else { return None };
        let server = host.server(cx)?;
        Some(self.people.read(cx).account(&server)?.number)
    }

    fn copy(&mut self, work: &Work, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(work.for_copying()));
        self.said = Some((COPIED, false));
        cx.notify();
    }

    fn put_away(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        self.people
            .update(cx, |people, cx| people.past_done(key, cx));
        self.said = None;
        // Its buttons are gone.
        w.focus(&self.focus, cx);
        cx.notify();
    }

    /// Looks for the conversation, and puts the text into its field.
    fn put(&mut self, work: Work, w: &mut Window, cx: &mut Context<Self>) {
        self.said = None;
        if let Some(channel) = work.channel.clone() {
            return self.put_into(&channel, work, w, cx);
        }
        let On::Tab(host) = &self.on else { return };
        // The draft of a reply only names the first message of its thread.
        let (Some(message), Some(access)) = (work.thread.clone(), host.account(cx)) else {
            self.said = Some((GONE, true));
            return cx.notify();
        };
        let found = access.ask(&Locate { message }, cx);
        cx.spawn_in(w, async move |this, cx| {
            let found = found.await;
            let _ = this.update_in(cx, |this, w, cx| match found {
                Ok(found) => this.put_into(&found.message.channel, work, w, cx),
                Err(_) => {
                    this.said = Some((GONE, true));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn put_into(&mut self, channel: &Id, work: Work, w: &mut Window, cx: &mut Context<Self>) {
        let (On::Tab(host), Some(number)) = (&self.on, self.number(cx)) else {
            return;
        };
        let account = self.people.read(cx).accounts().account(number);
        let is_here = account.is_some_and(|account| account.lists.channel(channel).is_some());
        let Some(route) = route_to(channel).filter(|_| is_here) else {
            self.said = Some((GONE, true));
            return cx.notify();
        };
        let host = host.clone();
        let slot = work.thread.clone().map_or(Slot::Channel, Slot::Thread);
        let thread = work.thread.clone();
        self.people.update(cx, |people, cx| {
            people.move_past(number, channel, slot, work, cx);
        });
        match thread {
            Some(root) => host.open_at(&route, root.as_str(), Place::Here, w, cx),
            None => host.open(&route, Place::Here, w, cx),
        }
    }

    fn item(&self, work: Work, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.colors(cx);
        let id = |name: &str| self.id(&format!("{name}.{}", work.key));
        let when = work.at.and_then(moment);
        let number = self.number(cx);
        // In a workspace it is known where that is.
        let owned = work.user.is_some();
        let place = work.channel.as_ref().filter(|_| owned).and_then(|channel| {
            let account = self.people.read(cx).accounts().account(number?)?;
            let channel = account.lists.channel(channel)?;
            Some(account.lists.title(channel))
        });
        let place = place.or_else(|| number.is_none().then(|| work.host().map(str::to_owned))?);
        let about = [
            (!owned).then(|| UNOWNED.to_owned()),
            Some(work.state.words().to_owned()),
            place,
            when,
            work.reason.clone(),
        ];
        let about = about.into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let text = work.for_copying();
        let short: String = text.chars().take(40).collect();
        let button = |name: &str, words: &'static str| {
            kit::button(colors, id(name), words, Kind::Other, true)
                .aria_label(format!("{words}: {short}"))
        };
        // It could be somebody else's, and then it would be sent in this person's name.
        let can_put = owned
            && number.is_some()
            && !work.text.trim().is_empty()
            && (work.channel.is_some() || work.thread.is_some());
        let (copied, put, key) = (work.clone(), work.clone(), work.key.clone());
        div()
            .id(id("item"))
            .role(Role::Group)
            .aria_label(format!("{about}. {text}"))
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .p_3()
            .rounded(kit::space(1))
            .bg(kit::color(colors.surface_2))
            .child(kit::muted(colors, about))
            .child(kit::text(text))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .when(can_put, |x| {
                        x.child(button("put", "Put into the conversation").on_click(
                            cx.listener(move |this, _, w, cx| this.put(put.clone(), w, cx)),
                        ))
                    })
                    .child(
                        button("copy", "Copy")
                            .on_click(cx.listener(move |this, _, _, cx| this.copy(&copied, cx))),
                    )
                    .child(
                        button("away", "Don’t show again").on_click(
                            cx.listener(move |this, _, w, cx| this.put_away(&key, w, cx)),
                        ),
                    ),
            )
    }
}

impl Focusable for PastView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PastView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.colors(cx);
        let number = self.number(cx);
        let people = self.people.read(cx);
        // Signed out in this tab, it would be everybody's.
        let all = match (&self.on, number) {
            (On::Tab(_), None) => vec![],
            _ => people.past_work(number),
        };
        let nothing = all.is_empty();
        let items: Vec<_> = all.into_iter().map(|work| self.item(work, cx)).collect();
        let said = self.said;
        kit::page(self.id("page"), TITLE)
            .track_focus(&self.focus)
            .child(
                kit::column()
                    .child(kit::title(self.id("title"), TITLE))
                    .child(kit::paragraph(self.id("about"), ABOUT))
                    .children(
                        said.map(|(words, bad)| kit::status(colors, self.id("said"), words, bad)),
                    )
                    .when(nothing, |x| {
                        x.child(kit::paragraph(self.id("nothing"), NOTHING))
                    })
                    .children(items),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        chat::tests::{Stage, id, message},
        desktop::tests::{start, windows},
        settings_tests::deletes,
    };
    use aulora_api::{
        Server,
        chat::{Located, Window as Messages},
    };
    use aulora_from_1x::{Part, Past, Places};
    use gpui::{TestAppContext, VisualTestContext};
    use serde_json::json;
    use std::path::PathBuf;

    /// What Mira has left in 1.x, in a folder for one test.
    struct Left(PathBuf);

    impl Left {
        fn new(test: &str) -> Self {
            let name = format!("aulora-past-{test}-{}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            let theirs = folder.join("theirs/migration/v1");
            std::fs::create_dir_all(&theirs).unwrap();
            let profiles = json!({"format": "aulora-profile-handoff", "version": 1,
                "activeAddress": null, "profiles": [
                    {"address": "https://tiles.example.com", "name": "Acme"}]});
            let item = |id: &str, state: &str, text: &str, thread: Option<&str>| {
                json!({"id": id, "state": state, "text": text,
                    "channelId": if state == "draft" && thread.is_some() { None } else {
                        Some("general") },
                    "threadRootId": thread, "createdAt": 1_700_000_000_000_i64,
                    "failureReason": null, "attachments": []})
            };
            let recovery = json!({"format": "aulora-recovery-snapshot", "version": 1,
                "accounts": [
                    {"server": "https://api.example.com", "userId": "mira", "items": [
                        item("q1", "uncertain", "Tiles at noon", None),
                        item("draft:thread:m1", "draft", "At the boat house", Some("m1"))]},
                    {"server": "https://api.example.org", "userId": "theo", "items": [
                        item("q1", "uncertain", "Not for Mira", None)]},
                    {"server": null, "userId": null, "items": [
                        item("draft:legacy", "draft", "No name on it", None)]}]});
            for (name, value) in [("profiles.json", profiles), ("recovery.json", recovery)] {
                std::fs::write(theirs.join(name), value.to_string()).unwrap();
            }
            Self(folder)
        }

        fn open(&self) -> Past {
            let places = Places {
                data: Some(self.0.join("theirs")),
                web: None,
                cache: None,
            };
            Past::open(&self.0.join("ours"), &places).unwrap()
        }
    }

    impl Drop for Left {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[gpui::test]
    fn unsent_messages_go_into_their_conversation_and_never_by_themselves(cx: &mut TestAppContext) {
        let left = Left::new("put");
        let mut stage = Stage::new(cx);
        stage.has(vec![message(1, "theo", "Where do we meet?")], 1, cx);
        stage.name_everyone(cx);
        assert!(!stage.page(cx).contains(TITLE));
        let past = left.open();
        stage
            .people
            .update(cx, |people, cx| people.found_past(past, cx));
        stage.tab_to(&format!("{TITLE} (3)"), cx);
        stage.press("enter", cx);
        cx.run_until_parked();
        let page = stage.page(cx);
        assert!(page.contains("It may have arrived") && page.contains("Tiles at noon"));
        assert!(!page.contains("Not for Mira"), "{page}");
        // That can only be copied.
        assert!(page.contains(UNOWNED) && page.contains("Copy: No name on it"));
        assert!(
            !page.contains("Put into the conversation: No name on it"),
            "{page}"
        );
        stage.tab_to("Copy: Tiles at noon", cx);
        stage.press("enter", cx);
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some("Tiles at noon"));
        assert!(stage.reads(COPIED, cx) || stage.page(cx).contains(COPIED));

        stage.tab_to("Put into the conversation: Tiles at noon", cx);
        stage.press("enter", cx);
        let draft = |stage: &Stage, slot: &Slot, cx: &mut TestAppContext| {
            let number = cx.update(|cx| stage.people.read(cx).accounts().all()[0].number);
            cx.update(|cx| {
                let people = stage.people.read(cx);
                let talk = people.conversation(number, &id("general"));
                talk.map(|talk| talk.draft(slot).to_owned())
            })
        };
        stage.wait("the draft", cx, |this, cx| {
            draft(this, &Slot::Channel, cx).as_deref() == Some("Tiles at noon")
        });
        assert!(stage.left("chat.send").is_empty(), "nobody pressed Send");

        // The draft of a reply only knows its thread.
        stage.go("chat/earlier/unsent", cx);
        cx.run_until_parked();
        assert!(
            !stage
                .page(cx)
                .contains("Put into the conversation: Tiles at noon")
        );
        stage.tab_to("Put into the conversation: At the boat house", cx);
        stage.press("enter", cx);
        let located = Located {
            message: message(1, "theo", "Where do we meet?"),
            root: None,
            window: Messages {
                messages: vec![message(1, "theo", "Where do we meet?")],
                older: false,
                newer: false,
            },
        };
        let located = serde_json::to_value(located).unwrap();
        stage.answer("chat.locate", &located, cx);
        let slot = Slot::Thread(id("m1"));
        stage.wait("the reply", cx, |this, cx| {
            draft(this, &slot, cx).as_deref() == Some("At the boat house")
        });
        assert!(stage.left("chat.send").is_empty());
        // Both are done with once the store has them, also after a restart. Theirs is still in
        // 1.x's own file.
        for _ in 0..40 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(250));
            cx.run_until_parked();
            if left.open().work_of(&id("mira")).count() == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(left.open().work_of(&id("mira")).count(), 0);
        assert_eq!(left.open().work().count(), 2);
    }

    #[gpui::test]
    fn what_was_handed_over_and_never_saved_is_offered_again(cx: &mut TestAppContext) {
        let left = Left::new("again");
        let voice = json!({"backgroundEffect": "blur"});
        let sounds = json!({"enabled": false, "volume": 1, "events": {}});
        let choices = json!({"format": "aulora-choices-handoff", "version": 1, "theme": null,
            "messageAlignment": null, "voice": voice, "sounds": sounds});
        let file = left.0.join("theirs/migration/v1/choices.json");
        std::fs::write(file, choices.to_string()).unwrap();
        let has = |people: &People| {
            let past = people.past().unwrap();
            let voice = past.voice().map(str::to_owned);
            (voice, past.sounds().cloned())
        };
        let all = (Some(voice.to_string()), Some(sounds));
        // The app ends before it has written its own file, and starts again.
        for _ in 0..2 {
            let people = cx.update(People::played);
            let past = left.open();
            people.update(cx, |people, cx| {
                people.found_past(past, cx);
                assert_eq!(has(people), all);
                assert_eq!(has(people), all, "as often as somebody asks");
            });
        }
        let people = cx.update(People::played);
        let past = left.open();
        people.update(cx, |people, cx| {
            people.found_past(past, cx);
            people.past_chosen(Part::Voice);
            assert_eq!(has(people), (None, all.1.clone()));
        });
        assert_eq!(left.open().voice(), None);
        assert_eq!(left.open().sounds(), all.1.as_ref());
    }

    #[gpui::test]
    fn the_app_looks_as_the_earlier_one_did_until_somebody_changes_that(cx: &mut TestAppContext) {
        let left = Left::new("theme");
        let choices = json!({"format": "aulora-choices-handoff", "version": 1, "theme": "light",
            "messageAlignment": null, "voice": null, "sounds": null});
        let file = left.0.join("theirs/migration/v1/choices.json");
        std::fs::write(file, choices.to_string()).unwrap();
        let stage = Stage::new(cx);
        let is_light = |cx: &mut TestAppContext| {
            let colors = stage.window.update(cx, |shell, _, _| shell.cover_colors());
            colors.unwrap().chat == aulora_tokens::Scheme::Light.palette().chat
        };
        assert!(!is_light(cx));
        let past = left.open();
        stage
            .people
            .update(cx, |people, cx| people.found_past(past, cx));
        cx.run_until_parked();
        assert!(is_light(cx));
        // At the next start it is over.
        assert_eq!(left.open().theme(), None);
    }

    /// The first page of an app where nobody is signed in, and what has to stay for it.
    fn first(past: Past, cx: &mut TestAppContext) -> (VisualTestContext, impl Sized + use<>) {
        let (desktop, events) = start(cx);
        cx.executor().allow_parking();
        let people = cx.update(|cx| People::start(None, cx)).unwrap();
        cx.update(|cx| desktop.connect(people.clone(), cx));
        let opener = desktop.clone();
        cx.update(|cx| crate::open(opener, None, &[], crate::DEFAULT_SIZE, None, cx));
        let window = windows(&desktop, cx)[0];
        // The key store has a thread of its own.
        for _ in 0..500 {
            cx.run_until_parked();
            if cx.update(|cx| people.read(cx).accounts().is_ready()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        people.update(cx, |people, cx| {
            // No test looks for an app on the computer that it runs on.
            people.earlier_runs = || Some(false);
            people.found_past(past, cx);
        });
        cx.run_until_parked();
        let mut view = VisualTestContext::from_window(window.into(), cx);
        view.simulate_accessibility_activation();
        (view, (desktop, events, people))
    }

    fn page(view: &mut VisualTestContext) -> String {
        view.run_until_parked();
        view.update(|w, cx| {
            w.draw(cx).clear(cx);
            w.debug_a11y_tree_json().unwrap()
        })
    }

    #[gpui::test]
    fn without_anybody_signed_in_the_workspaces_are_named_and_texts_can_be_copied(
        cx: &mut TestAppContext,
    ) {
        let left = Left::new("sign-in");
        let (mut view, _stays) = first(left.open(), cx);
        let first = page(&mut view);
        assert!(first.contains("Acme (tiles.example.com)"), "{first}");
        assert!(first.contains(&format!("{TITLE} (4)")), "{first}");
        let press = |view: &mut VisualTestContext, name: &str| {
            for _ in 0..30 {
                let tree: serde_json::Value = serde_json::from_str(&page(view)).unwrap();
                let focus = tree["gpui_focus"].as_str().unwrap_or_default();
                if tree["nodes"][focus]["aria"]["label"] == name {
                    view.simulate_keystrokes("enter");
                    // A button answers when the key comes up again.
                    let keystroke = gpui::Keystroke::parse("enter").unwrap();
                    view.simulate_event(gpui::KeyUpEvent { keystroke });
                    return;
                }
                view.simulate_keystrokes("tab");
            }
            panic!("Tab never came to {name}");
        };
        press(&mut view, &format!("{TITLE} (4)"));
        let all = page(&mut view);
        assert!(all.contains("Not for Mira") && all.contains("api.example.org"));
        assert!(!all.contains("Put into the conversation"), "{all}");
        press(&mut view, "Copy: Not for Mira");
        let copied = view.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some("Not for Mira"));
        view.simulate_keystrokes("escape");
        assert!(page(&mut view).contains("Acme (tiles.example.com)"));
    }

    #[gpui::test]
    fn whoever_had_an_older_app_hears_what_is_still_there(cx: &mut TestAppContext) {
        let left = Left::new("older");
        std::fs::remove_dir_all(left.0.join("theirs/migration")).unwrap();
        let places = Places {
            data: Some(left.0.join("theirs")),
            web: Some(left.0.join("theirs")),
            cache: None,
        };
        let past = Past::open(&left.0.join("ours"), &places).unwrap();
        let (mut view, _stays) = first(past, cx);
        let page = page(&mut view);
        assert!(page.contains("left no list of your workspaces"), "{page}");
        assert!(page.contains("messages that you never sent"), "{page}");
        assert!(page.contains("still on this computer"), "{page}");
        // It leads to no other version.
        assert!(!page.contains("1.9.2"), "{page}");
    }

    #[gpui::test]
    fn a_workspace_that_cannot_be_opened_where_it_was_is_named(cx: &mut TestAppContext) {
        let left = Left::new("elsewhere");
        let profiles = json!({"format": "aulora-profile-handoff", "version": 1,
            "activeAddress": null, "profiles": [
                {"address": "https://tiles.example.com/one", "name": "Slate"},
                {"address": "https://tiles.example.com/two", "name": "Clay"}]});
        let file = left.0.join("theirs/migration/v1/profiles.json");
        std::fs::write(file, profiles.to_string()).unwrap();
        let (mut view, _stays) = first(left.open(), cx);
        let page = page(&mut view);
        for one in ["Slate was at https://tiles.example.com/one", "Clay was at"] {
            assert!(page.contains(one), "{page}");
        }
    }

    /// What 1.x has now: the texts of Mira and Theo, and the workspace of Mira.
    fn there(left: &Left) -> [bool; 3] {
        let folder = left.0.join("theirs/migration/v1");
        let read = |name: &str| std::fs::read_to_string(folder.join(name)).unwrap();
        let (work, workspaces) = (read("recovery.json"), read("profiles.json"));
        [
            work.contains("Tiles at noon") || work.contains("At the boat house"),
            work.contains("Not for Mira") && work.contains("No name on it"),
            workspaces.contains("chat.example.org"),
        ]
    }

    const ALL: [bool; 3] = [true; 3];
    const ONLY_THEOS: [bool; 3] = [false, true, false];

    /// Mira is signed in, and used 1.x in the same workspace.
    fn used_both(test: &str, cx: &mut TestAppContext) -> (Left, Stage) {
        let left = Left::new(test);
        let profiles = json!({"format": "aulora-profile-handoff", "version": 1,
            "activeAddress": "https://chat.example.org", "profiles": [
                {"address": "https://chat.example.org", "name": "Ridgeline"},
                {"address": "https://tiles.example.com", "name": "Acme"}]});
        let file = left.0.join("theirs/migration/v1/profiles.json");
        std::fs::write(file, profiles.to_string()).unwrap();
        let stage = Stage::new(cx);
        let past = left.open();
        stage
            .people
            .update(cx, |people, cx| people.found_past(past, cx));
        cx.run_until_parked();
        assert_eq!(there(&left), ALL);
        (left, stage)
    }

    fn done(op: Id) -> Server {
        let output = serde_json::Value::Null;
        Server::Done { op, output }
    }

    #[gpui::test]
    fn what_1x_has_of_a_deleted_account_goes_and_nothing_of_others(cx: &mut TestAppContext) {
        let (left, mut stage) = used_both("deleted", cx);
        let op = deletes(&mut stage, cx);
        // The server hasn't said anything yet.
        assert_eq!(there(&left), ALL);
        stage.hear(done(op), cx);
        cx.run_until_parked();
        assert_eq!(there(&left), ONLY_THEOS);
        let page = stage.page(cx);
        assert!(page.contains(" is deleted."), "{page}");
        // Nothing is left to say.
        assert!(!page.contains("The earlier Aulora app"), "{page}");
        let past = left.open();
        assert_eq!(past.work().count(), 2);
        assert!(past.leftovers().is_none());
    }

    #[gpui::test]
    fn it_goes_too_if_the_session_ends_during_the_deletion(cx: &mut TestAppContext) {
        let (left, mut stage) = used_both("perhaps", cx);
        deletes(&mut stage, cx);
        stage.hear(Server::SignInRequired { reason: None }, cx);
        cx.run_until_parked();
        assert_eq!(there(&left), ONLY_THEOS);
    }

    #[gpui::test]
    fn an_account_that_is_deleted_before_1x_was_read_isnt_forgotten(cx: &mut TestAppContext) {
        let left = Left::new("early");
        let mut stage = Stage::new(cx);
        let op = deletes(&mut stage, cx);
        stage.hear(done(op), cx);
        let past = left.open();
        stage
            .people
            .update(cx, |people, cx| people.found_past(past, cx));
        cx.run_until_parked();
        assert_eq!(there(&left), ONLY_THEOS);
    }

    #[gpui::test]
    fn signing_out_changes_nothing_of_1x(cx: &mut TestAppContext) {
        let (left, stage) = used_both("signs-out", cx);
        stage.people.update(cx, |people, cx| {
            let number = people.accounts().all()[0].number;
            people.sign_out(number, cx);
        });
        cx.run_until_parked();
        assert_eq!(there(&left), ALL);
        assert!(left.open().leftovers().is_none());
    }

    #[gpui::test]
    fn a_session_that_ends_changes_nothing_of_1x(cx: &mut TestAppContext) {
        let (left, stage) = used_both("ends", cx);
        let reason = Some(aulora_api::SessionOver::Ended);
        stage.hear(Server::SignInRequired { reason }, cx);
        cx.run_until_parked();
        assert!(cx.update(|cx| stage.people.read(cx).accounts().all().is_empty()));
        assert_eq!(there(&left), ALL);
        assert!(left.open().leftovers().is_none());
    }

    #[gpui::test]
    fn while_1x_runs_nothing_goes_and_somebody_hears_that(cx: &mut TestAppContext) {
        let (left, mut stage) = used_both("runs", cx);
        stage
            .people
            .update(cx, |people, _| people.earlier_runs = || Some(true));
        let op = deletes(&mut stage, cx);
        stage.hear(done(op), cx);
        cx.run_until_parked();
        assert_eq!(there(&left), ALL);
        let page = stage.page(cx);
        assert!(page.contains(" is deleted. The earlier Aulora app still has"));
        assert!(page.contains("tries to remove it again at its next start"));
        // Nobody finds it in this app any more, and it isn't forgotten.
        let past = left.open();
        assert_eq!(past.work().count(), 2);
        assert!(past.leftovers().is_some());
    }

    #[gpui::test]
    fn whoever_shared_the_store_of_1x_hears_where_it_stays(cx: &mut TestAppContext) {
        let (left, mut stage) = used_both("shared", cx);
        let web = left.0.join("dev.spwnd.aulora");
        std::fs::create_dir_all(&web).unwrap();
        std::fs::write(web.join("cookies"), "Slate").unwrap();
        let places = Places {
            data: Some(left.0.join("theirs")),
            web: Some(web.clone()),
            cache: None,
        };
        let past = Past::open(&left.0.join("ours"), &places).unwrap();
        stage
            .people
            .update(cx, |people, cx| people.found_past(past, cx));
        let op = deletes(&mut stage, cx);
        stage.hear(done(op), cx);
        cx.run_until_parked();
        // Its own files have nothing of Mira any more.
        assert_eq!(there(&left), ONLY_THEOS);
        assert!(web.join("cookies").exists());
        let page = stage.page(cx);
        assert!(page.contains("can’t be removed alone. It can be in "));
        assert!(page.contains("dev.spwnd.aulora: cookies"), "{page}");
        assert!(page.contains("What others kept with it"), "{page}");
    }

    #[gpui::test]
    fn if_nobody_knows_whether_1x_runs_somebody_hears_where_it_is(cx: &mut TestAppContext) {
        let (left, mut stage) = used_both("unknown", cx);
        stage
            .people
            .update(cx, |people, _| people.earlier_runs = || None);
        let op = deletes(&mut stage, cx);
        stage.hear(done(op), cx);
        cx.run_until_parked();
        assert_eq!(there(&left), ALL);
        let page = stage.page(cx);
        assert!(page.contains("couldn’t find out whether"), "{page}");
        // The page is JSON, in which a path of Windows looks different.
        let folder = left.0.join("theirs").display().to_string();
        let folder = serde_json::to_string(&folder).unwrap();
        let place = format!("{}: migration", folder.trim_matches('"'));
        assert!(page.contains(&place), "{page}");
        assert!(left.open().leftovers().is_some());
    }

    #[gpui::test]
    fn the_next_start_removes_what_was_still_there(cx: &mut TestAppContext) {
        let left = Left::new("next");
        let own = "https://chat.example.org";
        left.open().leave(&id("mira"), own).unwrap();
        assert!(there(&left)[0]);
        let (mut view, _stays) = first(left.open(), cx);
        assert_eq!(there(&left), ONLY_THEOS);
        assert!(!page(&mut view).contains("The earlier Aulora app still has"));
        assert!(left.open().leftovers().is_none());
    }

    /// Nobody knows how a deletion went if the session ended meanwhile.
    #[gpui::test]
    fn nothing_goes_of_somebody_who_is_signed_in_again(cx: &mut TestAppContext) {
        let left = Left::new("again");
        left.open()
            .leave(&id("mira"), "https://chat.example.org")
            .unwrap();
        let stage = Stage::new(cx);
        let past = left.open();
        stage
            .people
            .update(cx, |people, cx| people.found_past(past, cx));
        cx.run_until_parked();
        assert!(there(&left)[0]);
        assert!(left.open().leftovers().is_none());
    }
}
