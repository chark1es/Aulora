//! Short sounds, made here from a few tones, so that there is no file to load. They are those
//! of the desktop app.
use aulora_client_notices::Cue;
use leptos::prelude::*;
use std::{cell::RefCell, time::Duration};
use wasm_bindgen::JsValue;
use web_sys::AudioContext;

const RING_AGAIN: Duration = Duration::from_secs(4);

thread_local! {
    /// The page has one. A browser lets it play after the first click or key.
    static CONTEXT: RefCell<Option<AudioContext>> = const { RefCell::new(None) };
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

/// Pitch in hertz and length in seconds. Without a pitch it is a pause.
fn tones(cue: Cue) -> &'static [(f32, f64)] {
    match cue {
        Cue::Message => &[(660., 0.12)],
        Cue::Mention => &[(660., 0.1), (880., 0.18)],
        Cue::Ring => &[
            (587., 0.18),
            (740., 0.18),
            (880., 0.32),
            (0., 0.12),
            (740., 0.18),
            (880., 0.4),
        ],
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
    if volume == 0 {
        return;
    }
    CONTEXT.with_borrow_mut(|own| {
        if own.is_none() {
            *own = AudioContext::new().ok();
        }
        let Some(context) = own else { return };
        let _ = context.resume();
        let loud = f32::from(volume.min(100)) / 100. * 0.3;
        let mut at = context.current_time();
        for (pitch, length) in tones(cue) {
            if *pitch > 0. {
                let _ = tone(context, *pitch, at, *length, loud);
            }
            at += length;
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
