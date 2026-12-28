//! The sound of a call that rings. It is computed, so there is no file and nobody else's
//! work in it.

use std::{
    f32::consts::TAU,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use super::device::{AudioHost, output_buffer, pick};

/// When each note begins, in seconds, and how high it is. An upward figure, twice.
const NOTES: [(f32, f32); 6] = [
    (0.0, 523.25),
    (0.18, 659.25),
    (0.36, 783.99),
    (0.9, 523.25),
    (1.08, 659.25),
    (1.26, 783.99),
];
/// Then it begins again. Most of it is a pause.
const PERIOD: f32 = 3.6;
/// How loud a note is at most. Three of them still sound at the same time.
const LEVEL: f32 = 0.16;
/// How much is written ahead. Whoever answers doesn't hear it: the stream ends at once.
const AHEAD: Duration = Duration::from_millis(200);

/// One sample of the ringtone, `at` samples after its beginning.
pub fn ringtone(at: u64, rate: u32) -> f32 {
    let period = (PERIOD * rate as f32) as u64;
    let time = (at % period.max(1)) as f32 / rate.max(1) as f32;
    let notes = NOTES.iter().map(|(begin, hz)| {
        let age = time - begin;
        if age < 0.0 {
            return 0.0;
        }
        // Struck like a bell: there in 5 ms, and the higher parts fade first.
        let attack = (age / 0.005).min(1.0);
        let part = |times: f32, level: f32, fade: f32| {
            level * (-age * fade).exp() * (TAU * hz * times * age).sin()
        };
        attack * (part(1.0, 0.7, 4.0) + part(2.0, 0.2, 7.0) + part(3.0, 0.1, 11.0))
    });
    LEVEL * notes.sum::<f32>()
}

/// Rings until it is dropped.
pub struct Ringing(Arc<AtomicBool>);

impl Ringing {
    /// Plays on `device`, or on the system's own without one or if it is gone. A computer
    /// without any sound stays quiet. It returns at once.
    #[must_use]
    pub fn start(host: Arc<dyn AudioHost>, device: Option<String>) -> Self {
        let over = Arc::new(AtomicBool::new(false));
        let own = Arc::clone(&over);
        let started = thread::Builder::new()
            .name("ringing".into())
            .spawn(move || play(&*host, device.as_deref(), &own));
        if let Err(error) = started {
            log::warn!("can't ring: {error}");
        }
        Self(over)
    }
}

impl Drop for Ringing {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

fn play(host: &dyn AudioHost, device: Option<&str>, over: &AtomicBool) {
    let devices = host.devices();
    let default = devices.default_output.as_deref();
    let device = pick(device, &devices.outputs, default);
    // Two samples for each moment, at the highest rate that is usual.
    let room = AHEAD.as_millis() as usize * 48 * 2;
    let (mut feed, source) = output_buffer(room);
    let stream = match host.open_output(device, source) {
        Ok(stream) => stream,
        Err(error) => {
            log::warn!("can't ring: {error}");
            return;
        }
    };
    let mut at = 0;
    while !over.load(Ordering::Acquire) && !stream.broken.get() {
        while feed.slots() >= 2 {
            let sample = ringtone(at, stream.rate);
            // There is room for both.
            let _ = feed.push(sample);
            let _ = feed.push(sample);
            at += 1;
        }
        thread::sleep(AHEAD / 8);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::{audio::RATE, synthetic::ToneAudio};

    #[test]
    fn it_is_never_too_loud_begins_softly_and_leaves_a_pause() {
        let all: Vec<f32> = (0..u64::from(RATE) * 4)
            .map(|at| ringtone(at, RATE))
            .collect();
        let loudest = |some: &[f32]| some.iter().fold(0.0_f32, |most, one| most.max(one.abs()));
        let most = loudest(&all);
        assert!((0.05..0.4).contains(&most), "{most}");
        assert_eq!(all[0], 0.0);
        let steps = all.windows(2).map(|two| (two[1] - two[0]).abs());
        assert!(steps.fold(0.0, f32::max) < 0.05, "no click");
        let second = RATE as usize;
        assert!(loudest(&all[second * 3..second * 35 / 10]) < 0.002);
        // And then it begins again.
        assert!(loudest(&all[second * 36 / 10..]) > 0.05);
        // Another rate is the same sound.
        assert!((ringtone(4_410, 44_100) - ringtone(4_800, 48_000)).abs() < 1e-3);
    }

    #[test]
    fn it_rings_until_it_is_dropped() {
        let audio = Arc::new(ToneAudio::new(440.0));
        let ringing = Ringing::start(audio.clone(), Some("gone".into()));
        let end = Instant::now() + Duration::from_secs(10);
        while audio.heard(523.25) < 0.005 {
            assert!(Instant::now() < end, "nothing rang");
            thread::sleep(Duration::from_millis(20));
        }
        drop(ringing);
        thread::sleep(AHEAD);
        // Nothing is played any more, so what was heard last stays the same.
        let before = audio.heard(523.25);
        thread::sleep(Duration::from_millis(300));
        assert_eq!(audio.heard(523.25), before);
    }
}
