//! The sounds of calls: a ringtone while a call rings, and short ones when somebody comes or
//! goes. They are computed, so there is no file. Each plays in a thread of its own, and a phone
//! that can't play it stays quiet.
//!
//! Android decides how loud they are. The ringtone counts as one, so that it is silent when the
//! phone is, or when nobody may disturb. The phone vibrates once when it begins.

use std::{
    cell::RefCell,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread,
    time::{Duration, Instant},
};

use aulora_media::audio::ringtone;
use aulora_screens::calling::Cue;
use jni::{
    Env,
    errors::{Error, Result},
    objects::JShortArray,
    refs::Global,
    sys::{jint, jlong, jshort},
};

use crate::{
    android::*,
    net::with_env,
    voice::{self, tidy},
};

const RATE: u32 = 48_000;
/// 10 ms.
const BLOCK: usize = 480;
/// Longer than any short sound. A speaker that is stuck would never get to its end.
const PATIENCE: Duration = Duration::from_secs(5);

// Values of public constants in the Android SDK.
const USAGE_VOICE_COMMUNICATION_SIGNALLING: jint = 3;
const USAGE_NOTIFICATION_RINGTONE: jint = 6;
const CONTENT_TYPE_SONIFICATION: jint = 4;
const CHANNEL_OUT_MONO: jint = 4;
const ENCODING_PCM_16BIT: jint = 2;
const WRITE_NON_BLOCKING: jint = 1;
const VIBRATOR_SERVICE: &str = "vibrator";
const DEFAULT_AMPLITUDE: jint = -1;

thread_local! {
    static RINGS: RefCell<Option<Rings>> = const { RefCell::new(None) };
}

/// What Android holds while a call rings.
#[derive(Default)]
struct Rings {
    /// Nothing if Android couldn't be asked for the sound.
    focus: Option<Focus>,
    is_over: Arc<AtomicBool>,
}

struct Focus {
    manager: Global<AudioManager<'static>>,
    request: Global<AudioFocusRequest<'static>>,
}

/// Rings for as long as `wanted` says so. Call it after everything that happened.
pub fn ring(env: &mut Env, context: Option<&Context>, wanted: bool) -> Result<()> {
    let rings = RINGS.with_borrow(Option::is_some);
    match (context, wanted) {
        (Some(context), true) if !rings => {
            // First, so that nothing of this comes twice for one call, whatever fails.
            RINGS.set(Some(Rings::default()));
            // For whoever has the sound off.
            if vibrate(env, context).is_err() {
                env.exception_clear();
            }
            if start(env, context).is_err() {
                // The card is there all the same.
                env.exception_clear();
            }
        }
        (_, true) => {}
        (_, false) => stop(env),
    }
    Ok(())
}

/// As a ringtone does it, so that Android leaves it out if the person's settings say so.
fn vibrate(env: &mut Env, context: &Context) -> Result<()> {
    const MILLISECONDS: jlong = 400;
    let name = env.new_string(VIBRATOR_SERVICE)?;
    let vibrator = context.get_system_service(env, &name)?;
    let vibrator = env.cast_local::<Vibrator>(vibrator)?;
    let effect = VibrationEffect::create_one_shot(env, MILLISECONDS, DEFAULT_AMPLITUDE)?;
    let attributes = attributes(env, USAGE_NOTIFICATION_RINGTONE)?;
    vibrator.vibrate(env, &effect, &attributes)
}

fn start(env: &mut Env, context: &Context) -> Result<()> {
    let name = env.new_string(voice::AUDIO_SERVICE)?;
    let manager = context.get_system_service(env, &name)?;
    let manager = env.cast_local::<AudioManager>(manager)?;
    let attributes = attributes(env, USAGE_NOTIFICATION_RINGTONE)?;
    let request = AudioFocusRequestBuilder::new(env, voice::AUDIOFOCUS_GAIN_TRANSIENT)?
        .set_audio_attributes(env, &attributes)?
        .build(env)?;
    let focus = Focus {
        manager: env.new_global_ref(&manager)?,
        request: env.new_global_ref(&request)?,
    };
    let answer = manager.request_audio_focus(env, &request)?;
    let is_over = RINGS.with_borrow_mut(|rings| {
        let rings = rings.get_or_insert_default();
        rings.focus = Some(focus);
        rings.is_over.clone()
    });
    // Whoever is on the phone doesn't get a ringtone into their ear.
    if answer == voice::AUDIOFOCUS_REQUEST_GRANTED {
        let sample = |at| Some(ringtone(at, RATE));
        play(USAGE_NOTIFICATION_RINGTONE, is_over, sample);
    }
    Ok(())
}

fn stop(env: &mut Env) {
    let Some(rings) = RINGS.take() else { return };
    rings.is_over.store(true, Relaxed);
    if let Some(focus) = rings.focus {
        tidy(env, |env| {
            focus
                .manager
                .abandon_audio_focus_request(env, &focus.request)
        });
    }
}

/// Somebody came or went. `volume` is from 0 to 100.
pub fn cue(cue: Cue, volume: u8) {
    let volume = f32::from(volume.min(100)) / 100.;
    let sample = move |at| cue.sample(at, RATE).map(|sample| sample * volume);
    // Android plays it where the call's own sound goes.
    play(USAGE_VOICE_COMMUNICATION_SIGNALLING, Arc::default(), sample);
}

/// Plays until there are no samples any more, or until `is_over`.
fn play(
    usage: jint,
    is_over: Arc<AtomicBool>,
    sample: impl Fn(u64) -> Option<f32> + Send + 'static,
) {
    // Without a thread or a speaker it stays quiet. Nobody has to be told.
    let _ = thread::Builder::new().name("sound".into()).spawn(move || {
        let _ = with_env(|env| {
            let track = output(env, usage)?;
            let played = pump(env, &track, &is_over, sample);
            tidy(env, |env| track.release(env));
            played
        });
    });
}

fn attributes<'local>(env: &mut Env<'local>, usage: jint) -> Result<AudioAttributes<'local>> {
    AudioAttributesBuilder::new(env)?
        .set_usage(env, usage)?
        .set_content_type(env, CONTENT_TYPE_SONIFICATION)?
        .build(env)
}

fn output<'local>(env: &mut Env<'local>, usage: jint) -> Result<AudioTrack<'local>> {
    let rate = RATE as jint;
    let format = AudioFormatBuilder::new(env)?
        .set_sample_rate(env, rate)?
        .set_encoding(env, ENCODING_PCM_16BIT)?
        .set_channel_mask(env, CHANNEL_OUT_MONO)?
        .build(env)?;
    let attributes = attributes(env, usage)?;
    let least = AudioTrack::get_min_buffer_size(env, rate, CHANNEL_OUT_MONO, ENCODING_PCM_16BIT)?;
    AudioTrackBuilder::new(env)?
        .set_audio_attributes(env, &attributes)?
        .set_audio_format(env, &format)?
        .set_buffer_size_in_bytes(env, least.max(BLOCK as jint * 4))?
        .build(env)
}

/// The samples from `at` on. Behind the last one there is silence, and then this says how many
/// there were.
fn block(at: u64, sample: &impl Fn(u64) -> Option<f32>) -> ([jshort; BLOCK], Option<u64>) {
    let mut out = [0; BLOCK];
    for (at, place) in (at..).zip(&mut out) {
        let Some(sample) = sample(at) else {
            return (out, Some(at));
        };
        *place = (sample.clamp(-1., 1.) * f32::from(jshort::MAX)) as jshort;
    }
    (out, None)
}

/// No call here waits for Android, so that a ringtone ends at once.
fn pump(
    env: &mut Env,
    track: &AudioTrack,
    is_over: &AtomicBool,
    sample: impl Fn(u64) -> Option<f32>,
) -> Result<()> {
    let samples = JShortArray::new(env, BLOCK)?;
    track.play(env)?;
    let mut at = 0;
    let mut end = None;
    while !is_over.load(Relaxed) {
        let (out, last) = block(at, &sample);
        samples.set_region(env, 0, &out)?;
        let taken = track.write(env, &samples, 0, BLOCK as jint, WRITE_NON_BLOCKING)?;
        let taken = u64::try_from(taken).map_err(|_| Error::NullPtr("audio stream"))?;
        at += taken;
        if end.is_none() {
            end = last.map(|last| (last, Instant::now()));
        }
        if let Some((last, since)) = end {
            // Android begins only with a full buffer, so silence follows until all is heard.
            let heard = track.get_playback_head_position(env)?.cast_unsigned();
            if u64::from(heard) >= last || since.elapsed() > PATIENCE {
                break;
            }
        }
        if taken == 0 {
            // The track is full, which sets the pace.
            thread::sleep(Duration::from_millis(5));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_follows_the_last_sample() {
        let short = |at| (at < 3).then_some(2.);
        let (out, last) = block(0, &short);
        assert_eq!(last, Some(3));
        // Too loud is as loud as it gets.
        assert_eq!(out[..4], [jshort::MAX, jshort::MAX, jshort::MAX, 0]);
        assert_eq!(
            block(BLOCK as u64, &short),
            ([0; BLOCK], Some(BLOCK as u64))
        );
        assert_eq!(block(0, &|_| Some(0.)).1, None);
    }
}
