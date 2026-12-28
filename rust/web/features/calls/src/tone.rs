//! The sound of a call that rings: two soft notes, every three seconds. It is
//! made here, so there is no file to load. A browser that plays nothing before
//! a click stays silent, and the page still says who calls.
use leptos::prelude::*;
use std::time::Duration;
use wasm_bindgen::JsValue;
use web_sys::AudioContext;

const EVERY: Duration = Duration::from_secs(3);

pub struct Tone {
    context: Option<AudioContext>,
    timer: Option<IntervalHandle>,
}

fn note(context: &AudioContext, hertz: f32, after: f64) -> Result<(), JsValue> {
    let (begin, end) = (
        context.current_time() + after,
        context.current_time() + after + 0.4,
    );
    let (tone, volume) = (context.create_oscillator()?, context.create_gain()?);
    tone.frequency().set_value(hertz);
    // It swells and fades, because a sudden end clicks.
    let gain = volume.gain();
    gain.set_value_at_time(0.0, begin)?;
    gain.linear_ramp_to_value_at_time(0.15, begin + 0.05)?;
    gain.linear_ramp_to_value_at_time(0.0, end)?;
    tone.connect_with_audio_node(&volume)?;
    volume.connect_with_audio_node(&context.destination())?;
    tone.start_with_when(begin)?;
    tone.stop_with_when(end)
}

impl Tone {
    pub fn ring() -> Self {
        let context = AudioContext::new().ok();
        let play = {
            let context = context.clone();
            move || {
                if let Some(context) = &context {
                    let _ = note(context, 660.0, 0.0);
                    let _ = note(context, 880.0, 0.45);
                }
            }
        };
        play();
        let timer = set_interval_with_handle(play, EVERY).ok();
        Self { context, timer }
    }
}

impl Drop for Tone {
    fn drop(&mut self) {
        if let Some(timer) = &self.timer {
            timer.clear();
        }
        if let Some(context) = &self.context {
            let _ = context.close();
        }
    }
}
