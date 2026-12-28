//! The sounds of a call: one that rings, and three short ones in it. They are computed, so
//! there is no file and nobody else's work in them.

use std::{
    f32::consts::TAU,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use super::device::{AudioHost, Broken, output_buffer, pick};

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
    let notes = NOTES.iter().map(|(begin, hz)| bell(time - begin, *hz, 1.0));
    LEVEL * notes.sum::<f32>()
}

/// A note that was struck `age` seconds ago, at most 1. It fades `faster` than in the
/// ringtone.
fn bell(age: f32, hz: f32, faster: f32) -> f32 {
    if age < 0.0 {
        return 0.0;
    }
    // There in 5 ms, and the higher parts fade first.
    let attack = (age / 0.005).min(1.0);
    let part = |times: f32, level: f32, fade: f32| {
        level * (-age * fade * faster).exp() * (TAU * hz * times * age).sin()
    };
    attack * (part(1.0, 0.7, 4.0) + part(2.0, 0.2, 7.0) + part(3.0, 0.1, 11.0))
}

/// Something that is heard once during a call, with the figures of 1.x.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cue {
    /// Someone else came in: one note.
    Joined,
    /// Someone else left: it falls.
    Left,
    /// The person's own call is connected: it rises.
    Connected,
}

/// How loud a note of a [`Cue`] is at most.
const CUE_LEVEL: f32 = 0.3;
/// The end of a [`Cue`] fades out in this many seconds, so that it doesn't click.
const CUE_END: f32 = 0.04;

impl Cue {
    /// The notes as in [`NOTES`], and how long it lasts.
    fn score(self) -> (&'static [(f32, f32)], f32) {
        match self {
            Self::Joined => (&[(0.0, 783.99)], 0.24),
            Self::Left => (&[(0.0, 659.25), (0.12, 440.0)], 0.38),
            Self::Connected => (&[(0.0, 659.25), (0.12, 987.77)], 0.38),
        }
    }

    /// How many samples it has.
    #[must_use]
    pub fn samples(self, rate: u32) -> u64 {
        (self.score().1 * rate as f32) as u64
    }

    /// One sample, `at` samples after its beginning, and `None` once it is over. At full
    /// volume, so multiply it with the person's own.
    #[must_use]
    pub fn sample(self, at: u64, rate: u32) -> Option<f32> {
        if at >= self.samples(rate) {
            return None;
        }
        let (notes, length) = self.score();
        let time = at as f32 / rate.max(1) as f32;
        let end = ((length - time) / CUE_END).clamp(0.0, 1.0);
        let notes = notes.iter().map(|(begin, hz)| bell(time - begin, *hz, 2.5));
        Some(CUE_LEVEL * end * notes.sum::<f32>())
    }
}

/// Rings until it is dropped.
pub struct Ringing {
    over: Arc<AtomicBool>,
    silent: Broken,
}

impl Ringing {
    /// Plays on `device`, or on the system's own without one or if it is gone. `volume` is
    /// from 0 to 1. A computer without any sound stays quiet. It returns at once.
    #[must_use]
    pub fn start(host: Arc<dyn AudioHost>, device: Option<String>, volume: f32) -> Self {
        let over = Arc::new(AtomicBool::new(false));
        let silent = Broken::default();
        let (own, fails) = (Arc::clone(&over), silent.clone());
        let started = thread::Builder::new()
            .name("ringing".into())
            .spawn(move || {
                play(&*host, device.as_deref(), volume.clamp(0.0, 1.0), &own);
                // Nobody has ended it, so it couldn't go on.
                if !own.load(Ordering::Acquire) {
                    fails.set();
                }
            });
        if let Err(error) = started {
            log::warn!("can't ring: {error}");
            silent.set();
        }
        Self { over, silent }
    }

    /// Nobody hears it: there is no sound output, or it has gone. It takes a moment to know.
    #[must_use]
    pub fn is_silent(&self) -> bool {
        self.silent.get()
    }
}

impl Drop for Ringing {
    fn drop(&mut self) {
        self.over.store(true, Ordering::Release);
    }
}

fn play(host: &dyn AudioHost, device: Option<&str>, volume: f32, over: &AtomicBool) {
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
            let sample = volume * ringtone(at, stream.rate);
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
    fn each_short_sound_has_an_end_and_its_own_figure() {
        use crate::synthetic::tone_strength;
        for (cue, first, last) in [
            (Cue::Joined, 783.99, 783.99),
            (Cue::Left, 659.25, 440.0),
            (Cue::Connected, 659.25, 987.77),
        ] {
            let all: Vec<f32> = (0..).map_while(|at| cue.sample(at, RATE)).collect();
            assert_eq!(all.len() as u64, cue.samples(RATE), "{cue:?}");
            assert!(all.len() < RATE as usize / 2, "{cue:?} is short");
            let most = all.iter().fold(0.0_f32, |most, one| most.max(one.abs()));
            assert!((0.1..0.6).contains(&most), "{cue:?}: {most}");
            // It begins and ends without a click.
            assert!(all[0].abs() < 1e-3 && all[all.len() - 1].abs() < 1e-3);
            let steps = all.windows(2).map(|two| (two[1] - two[0]).abs());
            assert!(steps.fold(0.0, f32::max) < 0.08, "{cue:?}");
            let part = RATE as usize / 10;
            let (begin, end) = (&all[..part], &all[all.len() - part..]);
            for other in [440.0, 659.25, 783.99, 987.77] {
                if other != first {
                    assert!(tone_strength(begin, first) > tone_strength(begin, other));
                }
                if other != last {
                    assert!(tone_strength(end, last) > tone_strength(end, other));
                }
            }
            assert_eq!(cue.sample(cue.samples(8_000), 8_000), None);
        }
    }

    #[test]
    fn it_says_when_nobody_can_hear_it() {
        use crate::audio::device::{DeviceError, DeviceList, InputSink, OpenStream, OutputSource};
        struct NoSound;
        impl AudioHost for NoSound {
            fn devices(&self) -> DeviceList {
                DeviceList::default()
            }
            fn open_input(&self, _: Option<&str>, _: InputSink) -> Result<OpenStream, DeviceError> {
                Err(DeviceError::Missing)
            }
            fn open_output(
                &self,
                _: Option<&str>,
                _: OutputSource,
            ) -> Result<OpenStream, DeviceError> {
                Err(DeviceError::Missing)
            }
        }
        let ringing = Ringing::start(Arc::new(NoSound), None, 1.0);
        let end = Instant::now() + Duration::from_secs(10);
        while !ringing.is_silent() {
            assert!(Instant::now() < end, "it never said so");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn it_rings_until_it_is_dropped() {
        let audio = Arc::new(ToneAudio::new(440.0));
        let ringing = Ringing::start(audio.clone(), Some("gone".into()), 1.0);
        let end = Instant::now() + Duration::from_secs(10);
        while audio.heard(523.25) < 0.005 {
            assert!(Instant::now() < end, "nothing rang");
            thread::sleep(Duration::from_millis(20));
        }
        assert!(!ringing.is_silent());
        drop(ringing);
        thread::sleep(AHEAD);
        // Nothing is played any more, so what was heard last stays the same.
        let before = audio.heard(523.25);
        thread::sleep(Duration::from_millis(300));
        assert_eq!(audio.heard(523.25), before);
    }
}
