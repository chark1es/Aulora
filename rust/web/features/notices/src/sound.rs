//! Short sounds, made here from a few tones, so that there is no file to load. They are those
//! of the desktop app.
use crate::start::CallSound;
use aulora_client_notices::Cue;
use leptos::{prelude::*, task::spawn_local};
use std::{
    cell::{Cell, RefCell},
    time::Duration,
};
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::JsFuture;
use web_sys::AudioContext;

const RING_AGAIN: Duration = Duration::from_secs(4);
/// In milliseconds, as those below.
const MOMENT: f64 = 500.;
/// A sound that can only begin after this is no news any more.
const LATE: f64 = 1_000.;

thread_local! {
    /// The page has one. A browser lets it play after the first click or key.
    static CONTEXT: RefCell<Option<AudioContext>> = const { RefCell::new(None) };
    /// When each sound of a call was last played.
    static LAST: Cell<[f64; 3]> = const { Cell::new([0.; 3]) };
    static RINGING: RefCell<Rings> = const {
        RefCell::new(Rings {
            calls: vec![],
            loud: None,
            again: None,
        })
    };
}

struct Rings {
    /// The notices of the calls that ring now.
    calls: Vec<String>,
    /// In percent. Nothing if they have to be silent.
    loud: Option<u8>,
    /// Plays the sound again and again.
    again: Option<IntervalHandle>,
}

impl Rings {
    fn stop(&mut self) {
        if let Some(again) = self.again.take() {
            again.clear();
        }
    }
}

/// Pitch in hertz, when it begins and how long it lasts, both in seconds.
type Notes = &'static [(f32, f64, f64)];

fn notes(cue: Cue) -> Notes {
    match cue {
        Cue::Message => &[(660., 0., 0.12)],
        Cue::Mention => &[(660., 0., 0.1), (880., 0.1, 0.18)],
        Cue::Ring => &[
            (587., 0., 0.18),
            (740., 0.18, 0.18),
            (880., 0.36, 0.32),
            (740., 0.8, 0.18),
            (880., 0.98, 0.4),
        ],
    }
}

/// The figures of `crates/media/src/audio/ring.rs`, which the desktop and the phones have.
fn in_call(sound: CallSound) -> Notes {
    match sound {
        CallSound::Joined => &[(783.99, 0., 0.24)],
        CallSound::Left => &[(659.25, 0., 0.3), (440., 0.12, 0.26)],
        CallSound::Connected => &[(659.25, 0., 0.3), (987.77, 0.12, 0.26)],
    }
}

fn tone(
    context: &AudioContext,
    pitch: f32,
    begin: f64,
    length: f64,
    loud: f32,
) -> Result<(), JsValue> {
    let (tone, volume) = (context.create_oscillator()?, context.create_gain()?);
    tone.frequency().set_value(pitch);
    // It swells quickly and fades out to nothing, so nothing clicks.
    let gain = volume.gain();
    gain.set_value_at_time(0., begin)?;
    gain.linear_ramp_to_value_at_time(loud, begin + 0.005)?;
    gain.linear_ramp_to_value_at_time(0., begin + length)?;
    tone.connect_with_audio_node(&volume)?;
    volume.connect_with_audio_node(&context.destination())?;
    tone.start_with_when(begin)?;
    tone.stop_with_when(begin + length)
}

/// `volume` is in percent. A browser that plays nothing before a click stays silent.
pub(crate) fn play(cue: Cue, volume: u8) {
    start(notes(cue), volume);
}

/// The same in a call. Two of a kind within a moment are one.
pub(crate) fn call(sound: CallSound, volume: u8) {
    let now = js_sys::Date::now();
    let again = LAST.with(|last| {
        let mut all = last.get();
        let at = &mut all[sound as usize];
        let again = (0. ..MOMENT).contains(&(now - *at));
        if !again {
            *at = now;
        }
        last.set(all);
        again
    });
    if !again {
        start(in_call(sound), volume);
    }
}

fn start(notes: Notes, volume: u8) {
    if volume == 0 {
        return;
    }
    let context = CONTEXT.with_borrow_mut(|own| {
        if own.is_none() {
            *own = AudioContext::new().ok();
        }
        own.clone()
    });
    let Some(context) = context else { return };
    let Ok(ready) = context.resume() else { return };
    let asked = js_sys::Date::now();
    spawn_local(async move {
        // Before the first click it waits here. Then all that was missed would come at once.
        let ready = JsFuture::from(ready).await;
        if ready.is_err() || js_sys::Date::now() - asked > LATE {
            return;
        }
        let loud = f32::from(volume.min(100)) / 100. * 0.3;
        let now = context.current_time();
        for (pitch, begin, length) in notes {
            let _ = tone(&context, *pitch, now + begin, *length, loud);
        }
    });
}

/// Notes a call that rings until [`quiet`] is called with the same ID. [`loud`] plays it.
pub(crate) fn ring(id: &str) {
    RINGING.with_borrow_mut(|rings| {
        if !rings.calls.iter().any(|call| call == id) {
            rings.calls.push(id.to_owned());
        }
    });
}

/// How loud calls may ring now, in percent, or not at all. It counts at once, also for one that
/// rings already.
pub(crate) fn loud(volume: Option<u8>) {
    let begins = RINGING.with_borrow_mut(|rings| {
        rings.loud = volume;
        if volume.is_none() || rings.calls.is_empty() {
            rings.stop();
            return false;
        }
        if rings.again.is_none() {
            rings.again = set_interval_with_handle(play_ring, RING_AGAIN).ok();
            return true;
        }
        false
    });
    if begins {
        play_ring();
    }
}

fn play_ring() {
    if let Some(volume) = RINGING.with_borrow(|rings| rings.loud) {
        play(Cue::Ring, volume);
    }
}

/// The calls that ring now and whose ID ends like this.
pub(crate) fn ringing(end: &str) -> Vec<String> {
    RINGING.with_borrow(|rings| {
        let own = rings.calls.iter().filter(|call| call.ends_with(end));
        own.cloned().collect()
    })
}

pub(crate) fn quiet(id: &str) {
    RINGING.with_borrow_mut(|rings| {
        rings.calls.retain(|call| call != id);
        if rings.calls.is_empty() {
            rings.stop();
        }
    });
}
