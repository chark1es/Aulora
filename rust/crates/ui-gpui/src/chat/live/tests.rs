mod continuity;
mod read_state;
mod reading;
use super::delivery::Delivery;
use super::*;
use core::prelude::v1::test;

/// A painted message body and the content mask it painted in.
type Painted = (Bounds<Pixels>, Bounds<Pixels>);

thread_local! {
    /// Each watched or measured message body by sequence, as of its last paint.
    pub(super) static BODIES: std::cell::RefCell<HashMap<i64, Painted>> = Default::default();
}

struct Rig {
    cx: VisualTestContext,
    shell: Entity<Shell>,
    script: aulora_sync::Script,
}

impl Rig {
    fn new() -> Self {
        let (cx, shell) = crate::tests::shell();
        Self::as_author("mira", cx, shell)
    }
    fn as_author(author: &str, mut cx: VisualTestContext, shell: Entity<Shell>) -> Self {
        BODIES.with_borrow_mut(HashMap::clear);
        let (client, script) = Live::scripted(author);
        shell.update(&mut cx, |s, cx| {
            s.live = Some(Connection::start(client, cx));
            s.clear_live(cx);
        });
        let mut rig = Self { cx, shell, script };
        rig.focus_window(true);
        rig
    }
    /// Reading requires OS window focus, which test windows lack by default.
    fn focus_window(&mut self, active: bool) {
        if active {
            self.cx.update(|w, _| w.activate_window());
            self.cx.run_until_parked();
        } else {
            self.cx.deactivate_window();
        }
        assert_eq!(self.cx.update(|w, _| w.is_window_active()), active);
    }
    fn push(&mut self, update: Update) {
        self.script.push(update);
        self.shell.update(&mut self.cx, |s, cx| s.poll_live(cx));
    }
    fn paint(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|w, cx| w.draw(cx).clear(cx));
        self.shell.update(&mut self.cx, |s, cx| s.poll_live(cx));
    }
    fn send(&mut self, body: &str) {
        self.shell.update(&mut self.cx, |s, cx| {
            s.input
                .update(cx, |f, cx| f.restore(body.to_owned().into(), cx));
            s.send_design(DESIGN, cx);
            s.poll_live(cx);
        });
    }
    fn read<R>(&mut self, f: impl FnOnce(&Shell) -> R) -> R {
        self.shell.read_with(&self.cx, |s, _| f(s))
    }
    fn sent(&mut self) -> Option<(String, String)> {
        self.script.sent()
    }
    fn draft(&mut self) -> SharedString {
        let shell = self.shell.clone();
        self.cx
            .read(|cx| shell.read(cx).editor(DESIGN).read(cx).content.clone())
    }
    fn state(&mut self, index: usize) -> (Delivery, SharedString) {
        self.read(|s| {
            let state = s.live.as_ref().unwrap().delivery(index);
            (state, s.views.timelines[&DESIGN].rows[index].label.clone())
        })
    }
    fn confirm(&mut self, seq: i64, id: String, body: &str) {
        self.push(Update::Insert(aulora_sync::Row {
            seq,
            author: "mira".into(),
            id,
            body: body.into(),
        }));
    }
}

#[test]
fn optimistic_row_reconciles_with_its_confirmed_copy() {
    let mut rig = Rig::new();
    rig.send("Trail map ready");
    let (id, body) = rig.sent().unwrap();
    assert_eq!(body, "Trail map ready");
    assert!(rig.draft().is_empty());
    let waiting = rig.state(0);
    assert_eq!(waiting.0, Delivery::Waiting);
    assert_eq!(&*waiting.1, "Mira Solen, waiting to send. Trail map ready");
    rig.push(Update::Online(true));
    assert_eq!(rig.state(0).0, Delivery::Sending);
    rig.confirm(1, id.clone(), "Trail map ready");
    assert_eq!(
        rig.state(0),
        (Delivery::Sent, "Mira Solen. Trail map ready".into())
    );
    rig.confirm(1, id, "Trail map ready");
    assert_eq!(rig.read(|s| s.messages.len()), 1);
}

#[test]
fn the_reader_diagnosis_adds_nothing_to_a_live_conversation() {
    let mut rig = Rig::new();
    rig.send("Trail map ready");
    // The keys belong to the composer, so they mean nothing elsewhere.
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        s.reader = true;
        w.focus(&s.input.focus_handle(cx), cx);
    });
    rig.cx.run_until_parked();
    let composer = rig.read(|s| s.input.clone());
    let focused = |w: &mut Window, cx: &mut App| composer.focus_handle(cx).is_focused(w);
    assert!(rig.cx.update(focused));
    rig.cx.simulate_keystrokes("f8 f9");
    rig.paint();
    assert_eq!(rig.read(|s| s.messages.len()), 1);
}

#[test]
fn failed_send_offers_a_retry_under_a_new_operation() {
    let mut rig = Rig::new();
    rig.push(Update::Online(true));
    rig.send("Lake loop tiles");
    let (first, _) = rig.sent().unwrap();
    rig.push(Update::Status(first.clone(), State::Failed));
    assert_eq!(rig.state(0).0, Delivery::Failed);
    assert!(rig.read(|s| s.feedback.announcement.starts_with("Message not sent")));
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        s.retry(&first, DESIGN, w, cx);
        s.poll_live(cx)
    });
    let (second, body) = rig.sent().unwrap();
    assert_ne!(first, second);
    assert_eq!(body, "Lake loop tiles");
    assert_eq!(rig.state(0).0, Delivery::Sending);
    rig.confirm(4, second, "Lake loop tiles");
    assert_eq!(rig.state(0).0, Delivery::Sent);
}

#[test]
fn snapshot_keeps_unsent_messages_after_confirmed_rows() {
    let mut rig = Rig::new();
    rig.send("Queued note");
    let (id, _) = rig.sent().unwrap();
    rig.push(Update::Reset(vec![aulora_sync::Row {
        seq: 7,
        author: "theo".into(),
        id: "theo-7".into(),
        body: "Earlier".into(),
    }]));
    assert_eq!(
        rig.read(|s| s.live.as_ref().unwrap().entries[1].id.clone()),
        id
    );
    assert_eq!(rig.state(1).0, Delivery::Waiting);
}

#[test]
fn connection_changes_are_shown_and_announced() {
    let mut rig = Rig::new();
    let status = |s: &Shell| s.live.as_ref().unwrap().link;
    assert_eq!(rig.read(status), Link::Connecting);
    rig.push(Update::Online(true));
    rig.push(Update::Online(false));
    assert_eq!(rig.read(status), Link::Offline);
    assert!(rig.read(|s| s.feedback.announcement.starts_with("Connection lost")));
    rig.push(Update::Online(true));
    assert_eq!(rig.read(|s| s.feedback.announcement), "Back online");
}

#[test]
fn denied_access_clears_the_stream_and_blocks_sending() {
    let mut rig = Rig::new();
    rig.push(Update::Online(true));
    rig.send("Before");
    rig.sent().unwrap();
    rig.push(Update::Denied);
    assert!(rig.read(|s| s.messages.is_empty() && s.live_denied()));
    rig.push(Update::Online(true));
    assert!(rig.read(|s| s.live_denied()));
    rig.send("After");
    assert!(rig.sent().is_none());
    assert_eq!(
        rig.read(|s| s.feedback.announcement),
        "You don’t have access to this channel"
    );
}

fn row(seq: i64, author: &str, body: &str) -> aulora_sync::Row {
    aulora_sync::Row {
        seq,
        author: author.into(),
        id: format!("{author}-{seq}"),
        body: body.into(),
    }
}

#[test]
#[ignore = "Requires a wgpu adapter. Writes live-mode state captures to target/."]
fn screenshot_states() {
    let (mut cx, window) = headless();
    let (client, mut script) = Live::scripted("mira");
    window
        .update(&mut cx, |s, _, cx| {
            s.live = Some(Connection::start(client, cx));
            s.clear_live(cx);
        })
        .unwrap();
    let send = |cx: &mut HeadlessAppContext, body: &'static str| {
        window
            .update(cx, |s, _, cx| {
                s.poll_live(cx);
                s.input.update(cx, |f, cx| f.restore(body.into(), cx));
                s.send_design(DESIGN, cx);
                s.poll_live(cx);
            })
            .unwrap();
    };
    send(&mut cx, "Route notes are in the itinerary.");
    let (queued, body) = script.sent().unwrap();
    capture(&mut cx, window, "connecting", &mut |_| {});
    script.push(Update::Online(true));
    reading::screenshots(&mut cx, window, &mut script);
    script.push(Update::Reset(delivery_history()));
    let mut confirmed = row(31, "mira", &body);
    confirmed.id = queued;
    script.push(Update::Insert(confirmed));
    send(&mut cx, "Does the offline pack fit on older phones?");
    let (failed, _) = script.sent().unwrap();
    send(&mut cx, "I’ll bring a spare battery for the field trip.");
    script.push(Update::Status(failed, State::Failed));
    capture(&mut cx, window, "delivery", &mut |_| {});
    script.push(Update::StorageStalled(true));
    capture(&mut cx, window, "stalled", &mut |_| {});
    script.push(Update::Online(false));
    capture(&mut cx, window, "offline", &mut |s| s.feedback.toast = None);
    script.push(Update::Denied);
    capture(&mut cx, window, "denied", &mut |_| {});
}

#[test]
#[ignore = "Requires a wgpu adapter. Writes the landed jump capture to target/."]
fn screenshot_landed_jump() {
    let (mut cx, window) = headless();
    let (client, mut script) = Live::scripted("mira");
    window
        .update(&mut cx, |s, _, cx| {
            s.live = Some(Connection::start(client, cx));
            s.clear_live(cx);
        })
        .unwrap();
    script.push(Update::Online(true));
    reading::landed_jump(&mut cx, window, &mut script);
}

#[test]
#[ignore = "Requires a wgpu adapter. Writes the message menu capture to target/."]
fn screenshot_message_menu() {
    let (mut cx, window) = headless();
    let (client, mut script) = Live::scripted("mira");
    window
        .update(&mut cx, |s, _, cx| {
            s.live = Some(Connection::start(client, cx));
            s.clear_live(cx);
        })
        .unwrap();
    script.push(Update::Online(true));
    reading::message_menu(&mut cx, window, &mut script);
}

fn delivery_history() -> Vec<aulora_sync::Row> {
    vec![
        row(
            28,
            "theo",
            "Uploaded the lake loop tiles to the shared drive.",
        ),
        row(
            29,
            "mira",
            "Thanks. I’ll check them against the July route.",
        ),
        row(30, "theo", "Contours are cleaner at zoom 14 now."),
    ]
}

fn headless() -> (HeadlessAppContext, WindowHandle<Shell>) {
    use gpui_renderer_wgpu::{CosmicTextSystem, WgpuHeadlessRenderer};
    use std::sync::Arc;
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(CosmicTextSystem::new(t::BODY)),
        Arc::new(()),
        || Ok(Some(Box::new(WgpuHeadlessRenderer::new()?))),
    );
    cx.update(crate::init);
    let window = cx
        .open_window(size(px(1440.), px(900.)), Shell::open)
        .unwrap();
    cx.simulate_window_scale_factor_change(window.into(), 1.);
    (cx, window)
}

fn capture(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<Shell>,
    state: &str,
    tweak: &mut dyn FnMut(&mut Shell),
) {
    window
        .update(cx, |s, _, cx| {
            s.poll_live(cx);
            tweak(s);
            cx.notify()
        })
        .unwrap();
    for _ in 0..5 {
        cx.run_until_parked();
        cx.update_window(window.into(), |_, w, cx| {
            w.simulate_mouse_move(point(px(1400.), px(880.)), cx);
            w.draw(cx).clear(cx);
        })
        .unwrap();
    }
    cx.capture_screenshot(window.into())
        .unwrap()
        .save(format!("../../target/gpui-m0b-{state}.png"))
        .unwrap();
}

#[test]
fn ack_without_echo_and_uncertain_drafts_survive_tail_replacement() {
    let mut rig = Rig::new();
    rig.send("Outside the tail");
    let (id, _) = rig.sent().unwrap();
    rig.send("Expired");
    let (expired, _) = rig.sent().unwrap();
    rig.send("Rejected");
    let (failed, _) = rig.sent().unwrap();
    rig.push(Update::Status(expired.clone(), State::Checking));
    rig.push(Update::Status(failed, State::Failed));
    rig.push(Update::Reset(vec![]));
    rig.push(Update::Acknowledged(id, 1));
    assert_eq!(rig.state(0).0, Delivery::Sent);
    assert_eq!(rig.state(1).0, Delivery::Checking);
    assert_eq!(rig.state(2).0, Delivery::Failed);
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        s.retry(&expired, DESIGN, w, cx);
        s.poll_live(cx)
    });
    assert!(rig.sent().is_none());
    rig.push(Update::Status(expired.clone(), State::Queued));
    rig.shell.update_in(&mut rig.cx, |s, w, cx| {
        s.retry(&expired, DESIGN, w, cx);
        s.poll_live(cx)
    });
    assert!(rig.sent().is_none());
    assert!(matches!(
        rig.state(1).0,
        Delivery::Sending | Delivery::Waiting
    ));
}

#[test]
fn conflict_keeps_draft_beside_different_history_payload() {
    let mut rig = Rig::new();
    rig.send("Draft");
    let (id, _) = rig.sent().unwrap();
    rig.push(Update::Status(id.clone(), State::Failed));
    rig.push(Update::Reset(vec![aulora_sync::Row {
        seq: 42,
        author: "mira".into(),
        id,
        body: "Original".into(),
    }]));
    assert_eq!(rig.state(0).0, Delivery::Sent);
    assert_eq!(rig.state(1).0, Delivery::Failed);
    assert!(rig.state(1).1.ends_with("Draft"));
}

#[test]
fn denial_clears_design_drafts_and_preedit_across_tabs() {
    let mut rig = Rig::new();
    let other = Tab(95);
    rig.shell.update(&mut rig.cx, |s, cx| {
        s.prepare_editor(DESIGN, DESIGN, cx);
        s.prepare_editor(other, DESIGN, cx);
        s.editor(DESIGN)
            .update(cx, |f, cx| f.restore("private".into(), cx));
        s.views.drafts.insert((s.server, THEO), "keep".into());
    });
    rig.shell.update(&mut rig.cx, |s, cx| {
        assert_eq!(s.editor(other).read(cx).content, "private");
        s.editor(other)
            .update(cx, |f, _| f.marked_range = Some(0..1));
    });
    rig.push(Update::SignInRequired);
    assert_eq!(rig.draft(), "private");
    rig.push(Update::Denied);
    rig.shell.update(&mut rig.cx, |s, cx| {
        assert!(!s.views.drafts.contains_key(&(s.server, DESIGN)));
        assert_eq!(s.views.drafts[&(s.server, THEO)], "keep");
        for tab in [DESIGN, other] {
            let input = s.editor(tab).read(cx);
            assert!(input.content.is_empty() && input.marked_range.is_none());
        }
    });
}

#[test]
fn completion_precedes_insertion_and_preserves_new_edits() {
    let mut rig = Rig::new();
    rig.shell.update(&mut rig.cx, |s, cx| {
        s.input.update(cx, |f, cx| f.restore("first".into(), cx));
        s.send_design(DESIGN, cx);
        s.send_design(DESIGN, cx);
        assert!(s.messages.is_empty());
        assert_eq!(s.input.read(cx).content, "first");
        s.input.update(cx, |f, cx| f.restore("second".into(), cx));
        s.poll_live(cx);
        assert_eq!(s.messages.len(), 1);
        assert_eq!(s.messages[0].body, "first");
        assert_eq!(s.input.read(cx).content, "second");
    });
    assert!(rig.sent().is_some() && rig.sent().is_none());
}

#[test]
fn uncertain_save_keeps_draft_and_blocks_duplicate_until_saved() {
    let mut rig = Rig::new();
    rig.shell.update(&mut rig.cx, |s, cx| {
        let field = s.editor(DESIGN).clone();
        field.update(cx, |f, cx| f.restore("One copy".into(), cx));
        s.live.as_mut().unwrap().saving = Some(delivery::Saving::Draft(DESIGN, field));
    });
    rig.push(Update::Online(true));
    rig.push(Update::SaveUncertain);
    assert_eq!(rig.draft(), "One copy");
    assert!(rig.read(|s| s.messages.is_empty()));
    assert_eq!(
        rig.read(|s| s.feedback.announcement),
        delivery::RETRYING_SAVE
    );
    rig.shell
        .update(&mut rig.cx, |s, cx| s.send_design(DESIGN, cx));
    assert!(rig.sent().is_none());
    rig.push(Update::Saved(
        aulora_sync::Row {
            seq: 0,
            id: "same".into(),
            author: "mira".into(),
            body: "One copy".into(),
        },
        None,
    ));
    assert!(rig.draft().is_empty());
    assert_eq!(rig.state(0).0, Delivery::Sending);
    assert!(rig.read(|s| s.feedback.announcement.is_empty()));
    rig.confirm(1, "same".into(), "One copy");
    assert_eq!(rig.read(|s| s.messages.len()), 1);
}

#[test]
fn purge_failure_still_denies_access_and_warns_about_local_data() {
    let mut rig = Rig::new();
    rig.send("Before");
    rig.sent().unwrap();
    rig.push(Update::PurgeFailed);
    assert!(rig.read(|s| s.messages.is_empty() && s.live_denied()));
    assert_eq!(
        rig.read(|s| s.feedback.announcement),
        "Couldn't confirm local data was cleared"
    );
    rig.push(Update::Online(true));
    assert_eq!(
        rig.read(|s| s.live.as_ref().unwrap().link),
        Link::PurgeFailed
    );
    rig.send("After");
    assert!(rig.sent().is_none());
}

#[test]
fn stalled_queue_reports_storage_until_recovery() {
    let mut rig = Rig::new();
    rig.push(Update::Online(true));
    rig.send("Still here");
    rig.push(Update::StorageStalled(true));
    assert_eq!(rig.state(0).0, Delivery::Stalled);
    assert!(rig.state(0).1.contains("waiting for storage"));
    assert_eq!(
        rig.read(|s| s.feedback.announcement),
        delivery::STORAGE_STALLED
    );
    rig.push(Update::StorageStalled(false));
    assert_eq!(rig.state(0).0, Delivery::Sending);
    assert_eq!(
        rig.read(|s| s.feedback.announcement),
        delivery::STORAGE_RECOVERED
    );
}

#[test]
fn escalation_belongs_only_to_the_current_stall() {
    let mut rig = Rig::new();
    rig.push(Update::Online(true));
    rig.send("Queued");
    rig.push(Update::StorageStalled(true));
    let old = rig.read(|s| s.live.as_ref().unwrap().stall_epoch);
    rig.push(Update::StorageStalled(false));
    rig.push(Update::StorageStalled(true));
    rig.shell
        .update(&mut rig.cx, |s, cx| s.escalate_storage(old, cx));
    assert!(!rig.read(|s| s.live.as_ref().unwrap().blocked));
    rig.cx.run_until_parked();
    rig.cx.executor().advance_clock(Duration::from_secs(10));
    rig.cx.run_until_parked();
    assert_eq!(
        rig.read(|s| s.feedback.announcement),
        delivery::STORAGE_BLOCKED
    );
    let before = rig.read(|s| s.feedback.generation);
    rig.push(Update::Online(false));
    assert_eq!(rig.read(|s| s.feedback.generation), before + 1);
    assert!(rig.read(|s| s.feedback.announcement.starts_with("Connection lost")));
    assert_eq!(rig.state(0).0, Delivery::Waiting);
    assert!(!rig.read(|s| s.live.as_ref().unwrap().blocked));
    rig.push(Update::Online(true));
    assert_eq!(rig.state(0).0, Delivery::Sending);
}
