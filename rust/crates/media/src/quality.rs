//! Link quality, and the ladder that gives up video to protect voice (V14).

use std::collections::HashMap;

/// How often the engine measures the link.
pub const SAMPLE_MS: u64 = 3_000;
/// Poor samples in a row before the camera steps down: about nine seconds.
const POOR_SAMPLES_PER_STEP: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Quality {
    Good,
    Fair,
    Poor,
}

/// 1.x's thresholds.
pub fn quality(loss: f64, round_trip_ms: f64) -> Quality {
    if loss > 0.08 || round_trip_ms > 400.0 {
        Quality::Poor
    } else if loss > 0.03 || round_trip_ms > 200.0 {
        Quality::Fair
    } else {
        Quality::Good
    }
}

/// Running totals of one stream, and the round trip if it was measured.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StreamStats {
    /// Tells streams apart between samples.
    pub id: String,
    pub packets_received: u64,
    pub packets_lost: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkSample {
    /// What arrives here.
    pub incoming: Vec<StreamStats>,
    /// The share of our own packets that the server reports missing.
    pub outgoing_loss: Option<f64>,
    pub round_trip_ms: Option<f64>,
    pub bytes_sent: u64,
    pub bytes_received: u64,
    /// Our own pictures, one entry for each size that is sent.
    pub video: Vec<EncodedLayer>,
    /// When this was measured, in milliseconds since 1970.
    pub at_ms: u64,
}

/// One size of a picture that we send.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EncodedLayer {
    pub width: u32,
    pub height: u32,
    /// What the encoder made, without headers, padding and repeats.
    pub bytes: u64,
}

/// Turns totals into loss since the last sample. Loss since the start would keep
/// a call reduced long after a burst had passed.
#[derive(Default)]
pub struct LinkMeter {
    last: HashMap<String, (u64, u64)>,
}

impl LinkMeter {
    /// `None` until something has been measured.
    pub fn measure(&mut self, sample: &LinkSample) -> Option<Quality> {
        let mut worst_loss = sample.outgoing_loss;
        let mut seen = HashMap::new();
        for stream in &sample.incoming {
            let total = (stream.packets_received, stream.packets_lost);
            let last = self.last.get(&stream.id).copied().unwrap_or_default();
            // A stream that started over has smaller totals.
            let received = total.0.saturating_sub(last.0);
            let lost = total.1.saturating_sub(last.1);
            if received + lost > 0 {
                let loss = lost as f64 / (received + lost) as f64;
                worst_loss = Some(worst_loss.unwrap_or(0.0).max(loss));
            }
            seen.insert(stream.id.clone(), total);
        }
        self.last = seen;
        if worst_loss.is_none() && sample.round_trip_ms.is_none() {
            return None;
        }
        Some(quality(
            worst_loss.unwrap_or(0.0),
            sample.round_trip_ms.unwrap_or(0.0),
        ))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Full,
    /// Half the bitrate and frame rate.
    Reduced,
    /// The camera is off.
    AudioOnly,
}

/// Three poor samples in a row lower the camera, three more turn it off. It
/// never steps back up by itself, because that would swing back and forth.
#[derive(Default)]
pub struct Governor {
    stage: Stage,
    poor: u32,
    overruled: bool,
}

impl Governor {
    pub fn stage(&self) -> Stage {
        self.stage
    }

    /// The new stage, when this sample changed it. Samples count only while
    /// there is a camera to give up.
    pub fn sample(&mut self, quality: Option<Quality>, camera_on: bool) -> Option<Stage> {
        if self.overruled || !camera_on {
            self.poor = 0;
            return None;
        }
        match quality {
            None => return None,
            Some(Quality::Poor) => self.poor += 1,
            Some(_) => self.poor = 0,
        }
        if self.poor < POOR_SAMPLES_PER_STEP {
            return None;
        }
        self.poor = 0;
        self.stage = match self.stage {
            Stage::Full => Stage::Reduced,
            _ => Stage::AudioOnly,
        };
        Some(self.stage)
    }

    /// "Undo": back to full, and no more steps in this call. Returns the stage
    /// that was undone.
    pub fn undo(&mut self) -> Stage {
        self.overruled = true;
        std::mem::take(&mut self.stage)
    }

    /// The person turned the camera on again by hand.
    pub fn camera_restarted(&mut self) {
        if self.stage == Stage::AudioOnly {
            self.stage = Stage::Reduced;
        }
        self.poor = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(received: u64, lost: u64) -> LinkSample {
        LinkSample {
            incoming: vec![StreamStats {
                id: "a".into(),
                packets_received: received,
                packets_lost: lost,
            }],
            ..LinkSample::default()
        }
    }

    #[test]
    fn a_past_burst_stops_counting() {
        let mut meter = LinkMeter::default();
        assert_eq!(meter.measure(&LinkSample::default()), None);
        assert_eq!(meter.measure(&sample(80, 20)), Some(Quality::Poor));
        assert_eq!(meter.measure(&sample(1_080, 20)), Some(Quality::Good));
        // A restarted stream must not underflow.
        assert_eq!(meter.measure(&sample(10, 0)), None);
    }

    #[test]
    fn our_own_upload_and_the_round_trip_count_too() {
        let mut meter = LinkMeter::default();
        let mut link = sample(100, 0);
        link.outgoing_loss = Some(0.2);
        assert_eq!(meter.measure(&link), Some(Quality::Poor));
        link.outgoing_loss = None;
        link.round_trip_ms = Some(250.0);
        assert_eq!(meter.measure(&link), Some(Quality::Fair));
    }

    #[test]
    fn video_steps_down_only_after_sustained_trouble() {
        let mut governor = Governor::default();
        let poor = Some(Quality::Poor);
        assert_eq!(governor.sample(poor, true), None);
        assert_eq!(governor.sample(poor, true), None);
        assert_eq!(governor.sample(Some(Quality::Fair), true), None);
        let steps: Vec<_> = (0..6).filter_map(|_| governor.sample(poor, true)).collect();
        assert_eq!(steps, [Stage::Reduced, Stage::AudioOnly]);
        assert_eq!(governor.sample(Some(Quality::Good), true), None);
        assert_eq!(governor.stage(), Stage::AudioOnly, "never up by itself");
    }

    #[test]
    fn undo_restores_and_holds_for_the_call() {
        let mut governor = Governor::default();
        for _ in 0..6 {
            governor.sample(Some(Quality::Poor), true);
        }
        assert_eq!(governor.undo(), Stage::AudioOnly);
        for _ in 0..9 {
            assert_eq!(governor.sample(Some(Quality::Poor), true), None);
        }
        assert_eq!(governor.stage(), Stage::Full);
    }

    #[test]
    fn a_voice_call_has_nothing_to_give_up() {
        let mut governor = Governor::default();
        for _ in 0..9 {
            assert_eq!(governor.sample(Some(Quality::Poor), false), None);
        }
        assert_eq!(governor.stage(), Stage::Full);
    }
}
