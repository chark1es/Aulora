//! Sharing one's own screen, in a call with a made-up room and a recorder that counts who has it
//! running.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

use aulora_calls::fixtures;
use aulora_client_calls::stage::Kind;
use aulora_media::{
    audio::AudioSink,
    engine::Hosts,
    share::{
        Capture, Permission, ShareError, ShareEvent, ShareHost, ShareSink, ShareSource, SourceId,
        SystemAudio, SystemSound,
    },
    video::ShareProfile,
};

use super::{
    camera::{Opened, comes_in, goes_over, in_a_call},
    *,
};
use crate::calling::{Act, Sound};

/// Remembers what was recorded, and how many run now.
#[derive(Clone, Default)]
struct Recorder {
    runs: Arc<AtomicUsize>,
    all: Arc<Mutex<Vec<(SourceId, ShareSink)>>>,
    /// How long the system takes to begin.
    takes: Duration,
}

impl ShareHost for Recorder {
    fn permission(&self, _: bool) -> Permission {
        Permission::AskedEachTime
    }

    fn open_settings(&self) -> Result<(), ShareError> {
        Err(ShareError::Denied)
    }

    fn sources(&self) -> Result<Vec<ShareSource>, ShareError> {
        Ok(vec![])
    }

    fn start(
        &self,
        source: SourceId,
        _: ShareProfile,
        sink: ShareSink,
    ) -> Result<Capture, ShareError> {
        self.all.lock().unwrap().push((source, sink));
        thread::sleep(self.takes);
        self.runs.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(Opened(Arc::clone(&self.runs))))
    }

    fn system_audio(&self) -> SystemAudio {
        SystemAudio::Unsupported
    }

    fn start_audio(&self, _: Arc<dyn AudioSink>) -> Result<SystemSound, ShareError> {
        Err(ShareError::Denied)
    }
}

impl Recorder {
    fn is_running(&self) -> bool {
        self.runs.load(Ordering::SeqCst) > 0
    }

    fn was_never(&self) -> bool {
        self.all.lock().unwrap().is_empty()
    }
}

impl Phone {
    fn share_screen(&mut self, on: bool) {
        self.act(&Action::Call(self.account, Act::Share(on)));
    }

    fn answer_screen(&mut self, allowed: bool) -> bool {
        let mut counts = false;
        self.call(|client, now| {
            let (todo, own) = client.screen(allowed, now);
            counts = own;
            todo
        });
        counts
    }

    fn shares(&self) -> Option<bool> {
        self.client.call()?.screen
    }

    /// Whatever the engine still has to do, it has done it then.
    fn settles(&mut self) {
        for _ in 0..20 {
            thread::sleep(Duration::from_millis(5));
            self.call(Client::calls_work);
        }
    }
}

/// Mira and Theo are in a call, and Mira's app can share.
fn connected() -> (Phone, Recorder) {
    connected_with(Recorder::default())
}

fn connected_with(recorder: Recorder) -> (Phone, Recorder) {
    let own = recorder.clone();
    let phone = in_a_call(
        move |hosts| Hosts {
            share: Arc::new(own.clone()),
            ..hosts
        },
        |client| client.with_share(None),
    );
    (phone, recorder)
}

/// Mira and Theo, with these changes to what the server says.
fn call_with(version: i64, change: impl FnOnce(&mut Value)) -> Value {
    let mut call = fixtures::call(version, &[("theo", 1), ("mira", 4)]);
    change(&mut call);
    call
}

/// The same while Mira shares, and the server knows it.
fn sharing() -> (Phone, Recorder) {
    let (mut phone, recorder) = connected();
    phone.share_screen(true);
    assert_eq!(phone.client.hints(), [Hint::Screen]);
    assert!(!recorder.is_running(), "nobody has allowed it yet");
    assert!(phone.answer_screen(true));
    phone.until("the recording", |phone| {
        recorder.is_running() && phone.shares() == Some(true)
    });
    phone.changed(call_with(3, |call| {
        call["sharer"] = "mira".into();
        call["participants"][1]["share"] = "share-1".into();
    }));
    phone.settles();
    (phone, recorder)
}

#[test]
fn the_recording_ends_on_every_way_out() {
    type Way = (&'static str, fn(&mut Phone, &Recorder));
    let ways: [Way; 10] = [
        ("they stop it", |phone, _| phone.share_screen(false)),
        ("they leave", |phone, _| {
            phone.act(&Action::Call(phone.account, Act::Leave));
        }),
        ("the call ends", |phone, _| phone.changed(Value::Null)),
        ("someone puts them out", |phone, _| {
            phone.changed(fixtures::call(4, &[("theo", 1)]));
        }),
        ("they join with another device", |phone, _| {
            phone.changed(fixtures::call(4, &[("theo", 1), ("mira", 5)]));
        }),
        ("they may not share any more", |phone, _| {
            phone.changed(call_with(4, |call| {
                call["participants"][1]["rights"]["share"] = false.into();
            }));
        }),
        ("somebody else shares", |phone, _| {
            phone.changed(call_with(4, |call| {
                call["sharer"] = "theo".into();
                call["participants"][1]["share"] = "share-1".into();
            }));
        }),
        ("the system ends it", |_, recorder| {
            let mut all = recorder.all.lock().unwrap();
            (all[0].1)(ShareEvent::Ended(ShareError::Gone));
        }),
        ("something else takes the sound", |phone, _| {
            phone.call(|client, now| client.call_sound(Sound::Ended, now));
        }),
        ("they sign out", |phone, _| {
            phone.act(&Action::SignOut(phone.account));
        }),
    ];
    for (why, goes) in ways {
        let (mut phone, recorder) = sharing();
        goes(&mut phone, &recorder);
        phone.until(why, |phone| {
            !recorder.is_running() && phone.shares() != Some(true)
        });
        // It doesn't come back by itself.
        phone.settles();
        assert!(!recorder.is_running(), "{why}");
        assert_eq!(recorder.all.lock().unwrap().len(), 1, "{why}");
    }
}

/// Showing other apps is what it is for. Whoever comes back sees at once that it goes on.
#[test]
fn it_goes_on_behind_other_apps_and_every_screen_says_so() {
    let (mut phone, recorder) = connected();
    phone.share_screen(true);
    // They have gone to the app that they want to show when the answer comes.
    phone.call(|client, now| client.shown(false, now));
    assert!(phone.answer_screen(true));
    phone.until("the recording", |_| recorder.is_running());
    phone.settles();
    assert!(recorder.is_running());
    phone.call(|client, now| client.shown(true, now));
    let call = phone.client.call().unwrap();
    assert_eq!(call.screen, Some(true));
    assert!(
        call.line().contains("Others see your screen."),
        "{}",
        call.line()
    );
    let last = call.buttons();
    let last: Vec<_> = last.iter().rev().take(2).map(|(_, words)| *words).collect();
    assert_eq!(last, ["Leave call", "Stop sharing"]);
    let source = recorder.all.lock().unwrap()[0].0;
    assert_eq!(source, SourceId::SystemPicker);
}

/// The app then gives back what the system has allowed. Otherwise the phone would go on saying
/// that it records the screen.
#[test]
fn an_answer_that_nobody_waits_for_records_nothing() {
    type Meanwhile = (&'static str, fn(&mut Phone));
    let cases: [Meanwhile; 6] = [
        ("nobody asked", |phone| {
            phone.share_screen(true);
            phone.share_screen(false);
        }),
        ("they left", |phone| {
            phone.share_screen(true);
            phone.act(&Action::Call(phone.account, Act::Leave));
        }),
        ("the call ended", |phone| {
            phone.share_screen(true);
            phone.changed(Value::Null);
            phone.until("the end of the call", |phone| {
                phone.client.call().is_none_or(|call| !call.is_on())
            });
        }),
        ("they may not any more", |phone| {
            phone.share_screen(true);
            phone.changed(call_with(3, |call| {
                call["participants"][1]["rights"]["share"] = false.into();
            }));
            phone.until("the end of the button", |phone| phone.shares().is_none());
        }),
        ("somebody else began", |phone| {
            phone.share_screen(true);
            phone.changed(call_with(3, |call| call["sharer"] = "theo".into()));
            phone.until("Theo's screen", |phone| {
                let call = phone.client.call().unwrap();
                call.stage
                    .iter()
                    .any(|shown| shown.tile.kind == Kind::Share)
            });
        }),
        ("it was answered before", |phone| {
            phone.share_screen(true);
            assert!(!phone.answer_screen(false));
        }),
    ];
    for (why, goes) in cases {
        let (mut phone, recorder) = connected();
        goes(&mut phone);
        assert!(!phone.answer_screen(true), "{why}");
        phone.settles();
        assert!(recorder.was_never(), "{why}");
    }
}

/// Nobody shares in either call, and she may in both.
#[test]
fn a_yes_for_one_call_shares_nothing_in_the_next() {
    let (mut phone, recorder) = connected();
    let join = goes_over(&mut phone);
    phone.client.hints();
    phone.share_screen(true);
    assert_eq!(phone.client.hints(), [Hint::Screen]);
    comes_in(&mut phone, &join);
    assert_eq!(phone.shares(), Some(false));
    // The app gives back what the system has allowed.
    assert!(!phone.answer_screen(true));
    phone.settles();
    assert!(recorder.was_never());
    assert_eq!(phone.shares(), Some(false));
    // A question of this call counts.
    phone.share_screen(true);
    assert!(phone.answer_screen(true));
    phone.until("the recording", |phone| {
        recorder.is_running() && phone.shares() == Some(true)
    });

    // Nor does one from before she asked for the other call.
    let (mut phone, recorder) = connected();
    phone.share_screen(true);
    goes_over(&mut phone);
    assert!(!phone.answer_screen(true));
    phone.settles();
    assert!(recorder.was_never());
}

/// The engine hears of the end in a thread of its own, so a yes can still count when the call is
/// over already, and the recording can begin while the end arrives. Nothing goes on after that.
#[test]
fn a_recording_that_begins_as_the_call_ends_is_stopped() {
    let ends = |phone: &mut Phone, recorder: &Recorder| {
        phone.until("the end of the call", |phone| {
            phone.client.call().is_none_or(|call| !call.is_on())
        });
        // Longer than any of them takes to begin.
        phone.settles();
        phone.until("the end of the recording", |_| !recorder.is_running());
        assert_ne!(phone.shares(), Some(true));
        phone.settles();
        assert!(!recorder.is_running());
    };
    let slow = || Recorder {
        takes: Duration::from_millis(50),
        ..Recorder::default()
    };
    // Which of the two the engine reads first is up to it.
    for _ in 0..10 {
        let (mut phone, recorder) = connected_with(slow());
        phone.share_screen(true);
        phone.changed(Value::Null);
        phone.answer_screen(true);
        ends(&mut phone, &recorder);
    }
    // The system is just beginning with it.
    let (mut phone, recorder) = connected_with(slow());
    phone.share_screen(true);
    assert!(phone.answer_screen(true));
    phone.until("the recording to begin", |_| !recorder.was_never());
    phone.changed(Value::Null);
    ends(&mut phone, &recorder);
}

/// On a desktop it's the same: whoever shares takes the place of whoever did.
#[test]
fn someone_can_share_in_place_of_another() {
    let (mut phone, recorder) = connected();
    phone.changed(call_with(3, |call| call["sharer"] = "theo".into()));
    phone.settles();
    phone.share_screen(true);
    assert!(phone.answer_screen(true));
    phone.until("the recording", |_| recorder.is_running());
}

#[test]
fn a_no_says_nothing_and_a_phone_that_can_not_says_why() {
    let (mut phone, recorder) = connected();
    phone.share_screen(true);
    let before = view(&mut phone.client).status;
    assert!(!phone.answer_screen(false));
    assert_eq!(view(&mut phone.client).status, before);
    assert!(recorder.was_never());

    const WHY: &str = "Sharing your screen needs a newer phone.";
    phone.client.with_share(Some(WHY));
    phone.client.hints();
    phone.share_screen(true);
    assert_eq!(status(&mut phone.client), WHY);
    assert!(!phone.client.hints().contains(&Hint::Screen));
    assert!(!phone.answer_screen(true));
}

#[test]
fn nobody_sees_their_own_screen_in_itself() {
    let (phone, _) = sharing();
    let call = phone.client.call().unwrap();
    let is_share = |kind: Kind| kind == Kind::Share;
    assert!(call.stage.iter().all(|shown| !is_share(shown.tile.kind)));
}
