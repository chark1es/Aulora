//! Mixes everyone's voices for the speakers.

use std::{
    collections::{HashMap, VecDeque},
    hash::Hash,
    sync::Mutex,
};

use super::{FRAME, Meter, SpeakingDetector, to_f32};

const STEREO_FRAME: usize = FRAME * 2;
/// Waits for this much before it starts, to ride out uneven delivery.
const PRIME: usize = STEREO_FRAME * 2;
/// Never holds more than this. What is older is dropped, so that a stalled
/// speaker doesn't turn into lasting delay.
const LIMIT: usize = STEREO_FRAME * 20;

#[derive(Default)]
struct Line {
    queue: VecDeque<i16>,
    primed: bool,
    volume: Option<f32>,
    meter: Meter,
    speaking: SpeakingDetector,
    is_speaking: bool,
}

struct Inner<K> {
    lines: HashMap<K, Line>,
    volumes: HashMap<K, f32>,
    deafened: bool,
    volume: f32,
}

/// One line per remote stream, keyed by `K`.
pub struct Mixer<K>(Mutex<Inner<K>>);

impl<K> Default for Mixer<K> {
    fn default() -> Self {
        Self(Mutex::new(Inner {
            lines: HashMap::new(),
            volumes: HashMap::new(),
            deafened: false,
            volume: 1.0,
        }))
    }
}

impl<K: Clone + Eq + Hash> Mixer<K> {
    fn inner(&self) -> std::sync::MutexGuard<'_, Inner<K>> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// Adds interleaved 48 kHz stereo.
    pub fn push(&self, key: &K, samples: &[i16]) {
        let mut inner = self.inner();
        let volume = inner.volumes.get(key).copied();
        let line = inner.lines.entry(key.clone()).or_default();
        line.volume = volume;
        let level = line.meter.update(samples.iter().map(|s| to_f32(*s)));
        line.is_speaking = line.speaking.update(level);
        line.queue.extend(samples);
        let excess = line.queue.len().saturating_sub(LIMIT);
        line.queue.drain(..excess + excess % 2);
    }

    /// Writes the next 10 ms of the mix. Returns whether it holds any sound.
    pub fn pull(&self, out: &mut [i16; STEREO_FRAME]) -> bool {
        let mut mix = [0.0_f32; STEREO_FRAME];
        let mut heard = false;
        let mut inner = self.inner();
        for line in inner.lines.values_mut() {
            if line.queue.len() < if line.primed { STEREO_FRAME } else { PRIME } {
                line.primed = false;
                continue;
            }
            line.primed = true;
            heard = true;
            let volume = line.volume.unwrap_or(1.0);
            for (sum, sample) in mix.iter_mut().zip(line.queue.drain(..STEREO_FRAME)) {
                *sum += to_f32(sample) * volume;
            }
        }
        let volume = if inner.deafened { 0.0 } else { inner.volume };
        for (out, sum) in out.iter_mut().zip(mix) {
            // Loud moments of several voices bend instead of clipping hard.
            *out = (soft_limit(sum * volume) * 32_767.0) as i16;
        }
        heard && volume > 0.0
    }

    pub fn remove(&self, key: &K) {
        self.inner().lines.remove(key);
    }

    pub fn clear(&self) {
        self.inner().lines.clear();
    }

    pub fn set_deafened(&self, deafened: bool) {
        self.inner().deafened = deafened;
    }

    /// 0 to 2, for everyone.
    pub fn set_volume(&self, volume: f32) {
        self.inner().volume = volume;
    }

    /// 0 to 2, for one stream. Kept if the stream comes back.
    pub fn set_line_volume(&self, key: K, volume: f32) {
        let mut inner = self.inner();
        if let Some(line) = inner.lines.get_mut(&key) {
            line.volume = Some(volume);
        }
        inner.volumes.insert(key, volume);
    }

    pub fn level(&self, key: &K) -> f32 {
        self.inner()
            .lines
            .get(key)
            .map_or(0.0, |line| line.meter.level())
    }

    pub fn speaking(&self) -> Vec<K> {
        self.inner()
            .lines
            .iter()
            .filter(|(_, line)| line.is_speaking)
            .map(|(key, _)| key.clone())
            .collect()
    }
}

/// Straight up to 0.8, then bends towards 1.
fn soft_limit(x: f32) -> f32 {
    const KNEE: f32 = 0.8;
    let over = x.abs() - KNEE;
    if over <= 0.0 {
        x
    } else {
        x.signum() * (KNEE + (1.0 - KNEE) * (over / (1.0 - KNEE)).tanh())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOUD: [i16; STEREO_FRAME] = [8_192; STEREO_FRAME];

    fn pull(mixer: &Mixer<u8>) -> (bool, i16) {
        let mut out = [1; STEREO_FRAME];
        (mixer.pull(&mut out), out[0])
    }

    #[test]
    fn voices_add_up_once_enough_has_arrived() {
        let mixer = Mixer::default();
        mixer.push(&1, &LOUD);
        assert_eq!(pull(&mixer), (false, 0));
        mixer.push(&1, &LOUD);
        mixer.push(&2, &LOUD);
        mixer.push(&2, &LOUD);
        let (heard, sample) = pull(&mixer);
        assert!(heard && (i32::from(sample) - 16_383).abs() < 3, "{sample}");
    }

    #[test]
    fn a_stalled_speaker_does_not_add_lasting_delay() {
        let mixer = Mixer::default();
        for _ in 0..100 {
            mixer.push(&1, &LOUD);
        }
        let pulled = (0..100).filter(|_| pull(&mixer).0).count();
        assert_eq!(pulled, LIMIT / STEREO_FRAME);
    }

    #[test]
    fn deafen_and_volume_apply_without_stopping_the_streams() {
        let mixer = Mixer::default();
        mixer.set_deafened(true);
        for _ in 0..4 {
            mixer.push(&1, &LOUD);
        }
        assert_eq!(pull(&mixer), (false, 0));
        mixer.set_deafened(false);
        mixer.set_line_volume(1, 0.5);
        let (_, sample) = pull(&mixer);
        assert!((i32::from(sample) - 4_096).abs() < 3, "{sample}");
        mixer.remove(&1);
        assert_eq!(pull(&mixer), (false, 0));
        // The chosen volume outlives a reconnect.
        mixer.push(&1, &LOUD);
        mixer.push(&1, &LOUD);
        assert!((i32::from(pull(&mixer).1) - 4_096).abs() < 3);
    }

    #[test]
    fn many_loud_voices_never_wrap_around() {
        let mixer = Mixer::default();
        for key in 0..8 {
            mixer.push(&key, &[30_000; STEREO_FRAME]);
            mixer.push(&key, &[30_000; STEREO_FRAME]);
        }
        assert!(pull(&mixer).1 > 32_000);
        assert_eq!(mixer.speaking().len(), 8);
        assert!(mixer.level(&0) > 0.9);
    }
}
