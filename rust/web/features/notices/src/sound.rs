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
    /// The calls that ring now, and what plays it again.
    static RINGING: RefCell<(Vec<String>, Option<IntervalHandle>)> =
        const { RefCell::new((vec![], None)) };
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

/// Rings until [`quiet`] is called with the same ID.
pub(crate) fn ring(id: &str, volume: u8) {
    RINGING.with_borrow_mut(|(calls, again)| {
        if calls.iter().any(|call| call == id) {
            return;
        }
        calls.push(id.to_owned());
        if again.is_none() {
            play(Cue::Ring, volume);
            *again = set_interval_with_handle(move || play(Cue::Ring, volume), RING_AGAIN).ok();
        }
    });
}

/// The calls that ring now and whose ID ends like this.
pub(crate) fn ringing(end: &str) -> Vec<String> {
    RINGING.with_borrow(|(calls, _)| {
        let own = calls.iter().filter(|call| call.ends_with(end));
        own.cloned().collect()
    })
}

pub(crate) fn quiet(id: &str) {
    RINGING.with_borrow_mut(|(calls, again)| {
        calls.retain(|call| call != id);
        if calls.is_empty()
            && let Some(again) = again.take()
        {
            again.clear();
        }
    });
}
