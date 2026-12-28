//! The microphone chain, in 1.x's order: echo cancellation and automatic gain,
//! noise suppression, noise gate, input gain, level.

use super::{
    FRAME, Meter, SpeakingDetector,
    gate::Gate,
    isolation::IsolationProvider,
    suppress::{RnNoise, Suppressor},
    to_f32, to_i16,
};
use crate::settings::{Settings, Suppression};

/// The parts of the settings that need the processor rebuilt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Processing {
    pub echo_cancellation: bool,
    pub auto_gain: bool,
    pub noise_suppression: bool,
}

/// Echo cancellation, automatic gain and standard suppression. The real one is
/// libwebrtc's; tests and phones use [`Unprocessed`].
pub trait VoiceProcessor: Send {
    fn configure(&mut self, processing: Processing);
    /// One 10 ms mono frame from the microphone, changed in place.
    fn capture(&mut self, frame: &mut [i16]);
    /// One 10 ms stereo frame that is about to be played, so that its echo can
    /// be recognised.
    fn playback(&mut self, frame: &mut [i16]);
}

pub struct Unprocessed;

impl VoiceProcessor for Unprocessed {
    fn configure(&mut self, _: Processing) {}
    fn capture(&mut self, _: &mut [i16]) {}
    fn playback(&mut self, _: &mut [i16]) {}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Processed {
    pub level: f32,
    pub speaking: bool,
}

pub struct MicPipeline {
    processor: Box<dyn VoiceProcessor>,
    isolation: Box<dyn IsolationProvider>,
    suppressor: Option<Box<dyn Suppressor>>,
    asked: Option<Suppression>,
    running: Suppression,
    processing: Option<Processing>,
    gate: Gate,
    threshold: f32,
    gain: f32,
    meter: Meter,
    speaking: SpeakingDetector,
    scratch: [f32; FRAME],
}

impl MicPipeline {
    pub fn new(processor: Box<dyn VoiceProcessor>, isolation: Box<dyn IsolationProvider>) -> Self {
        Self {
            processor,
            isolation,
            suppressor: None,
            asked: None,
            running: Suppression::Off,
            processing: None,
            gate: Gate::default(),
            threshold: 0.0,
            gain: 1.0,
            meter: Meter::default(),
            speaking: SpeakingDetector::default(),
            scratch: [0.0; FRAME],
        }
    }

    /// Applies settings in place. A changed gain or threshold never restarts
    /// anything. Returns the suppression that really runs.
    pub fn apply(&mut self, settings: &Settings) -> Suppression {
        self.gain = settings.input_volume;
        self.threshold = settings.noise_gate_threshold;
        let asked = settings.suppression();
        if self.asked != Some(asked) {
            self.asked = Some(asked);
            self.suppressor = match asked {
                Suppression::Isolation => self.isolation.open(),
                _ => None,
            };
            self.running = match asked {
                Suppression::Isolation if self.suppressor.is_none() => Suppression::Enhanced,
                asked => asked,
            };
            if self.running == Suppression::Enhanced {
                self.suppressor = Some(Box::new(RnNoise::default()));
            }
        }
        let processing = Processing {
            echo_cancellation: settings.echo_cancellation,
            auto_gain: settings.auto_gain_control,
            // Cleaning a voice twice distorts it.
            noise_suppression: self.running == Suppression::Standard,
        };
        if self.processing != Some(processing) {
            self.processing = Some(processing);
            self.processor.configure(processing);
        }
        self.running
    }

    pub fn playback(&mut self, frame: &mut [i16]) {
        self.processor.playback(frame);
    }

    /// Processes one 10 ms mono frame in place.
    pub fn capture(&mut self, frame: &mut [i16; FRAME]) -> Processed {
        self.processor.capture(frame);
        for (sample, input) in self.scratch.iter_mut().zip(frame.iter()) {
            *sample = to_f32(*input);
        }
        if let Some(suppressor) = &mut self.suppressor {
            suppressor.process(&mut self.scratch);
        }
        self.gate.process(&mut self.scratch, self.threshold);
        for (output, sample) in frame.iter_mut().zip(&mut self.scratch) {
            *sample *= self.gain;
            *output = to_i16(*sample);
        }
        let level = self.meter.update(self.scratch.iter().copied());
        Processed {
            level,
            speaking: self.speaking.update(level),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::audio::isolation::Disabled;

    #[derive(Clone, Default)]
    struct Recorder(Arc<Mutex<Vec<Processing>>>);
    impl VoiceProcessor for Recorder {
        fn configure(&mut self, processing: Processing) {
            self.0.lock().unwrap().push(processing);
        }
        fn capture(&mut self, _: &mut [i16]) {}
        fn playback(&mut self, _: &mut [i16]) {}
    }

    fn quiet() -> Settings {
        let mut settings = Settings {
            noise_gate_threshold: 0.0,
            ..Settings::default()
        };
        settings.set_suppression(Suppression::Off);
        settings
    }

    #[test]
    fn sliders_do_not_restart_the_processor() {
        let recorder = Recorder::default();
        let mut pipeline = MicPipeline::new(Box::new(recorder.clone()), Box::new(Disabled));
        let mut settings = quiet();
        pipeline.apply(&settings);
        settings.input_volume = 0.5;
        settings.noise_gate_threshold = 0.3;
        pipeline.apply(&settings);
        assert_eq!(recorder.0.lock().unwrap().len(), 1);
        settings.echo_cancellation = false;
        pipeline.apply(&settings);
        assert_eq!(recorder.0.lock().unwrap().len(), 2);
    }

    #[test]
    fn only_one_suppressor_runs_and_isolation_falls_back() {
        let recorder = Recorder::default();
        let mut pipeline = MicPipeline::new(Box::new(recorder.clone()), Box::new(Disabled));
        let mut settings = quiet();
        for (asked, runs, in_processor) in [
            (Suppression::Standard, Suppression::Standard, true),
            (Suppression::Enhanced, Suppression::Enhanced, false),
            (Suppression::Isolation, Suppression::Enhanced, false),
            (Suppression::Off, Suppression::Off, false),
        ] {
            settings.set_suppression(asked);
            assert_eq!(pipeline.apply(&settings), runs, "{asked:?}");
            let last = *recorder.0.lock().unwrap().last().unwrap();
            assert_eq!(last.noise_suppression, in_processor, "{asked:?}");
            assert_eq!(pipeline.suppressor.is_some(), runs == Suppression::Enhanced);
        }
    }

    #[test]
    fn a_new_suppressor_is_silent_and_nobody_seems_to_speak() {
        let mut pipeline = MicPipeline::new(Box::new(Unprocessed), Box::new(Disabled));
        let mut settings = quiet();
        // Turned on twice, as in a call.
        for asked in [
            Suppression::Enhanced,
            Suppression::Off,
            Suppression::Enhanced,
        ] {
            settings.set_suppression(asked);
            pipeline.apply(&settings);
            for _ in 0..50 {
                let mut frame = [0; FRAME];
                let processed = pipeline.capture(&mut frame);
                assert_eq!(frame, [0; FRAME]);
                assert!(processed.level < 0.001 && !processed.speaking);
            }
        }
    }

    #[test]
    fn gain_scales_and_clips_instead_of_wrapping() {
        let mut pipeline = MicPipeline::new(Box::new(Unprocessed), Box::new(Disabled));
        let mut settings = quiet();
        settings.input_volume = 2.0;
        pipeline.apply(&settings);
        let mut frame = [1_000; FRAME];
        frame[0] = -30_000;
        let processed = pipeline.capture(&mut frame);
        assert!((i32::from(frame[1]) - 2_000).abs() <= 1);
        assert_eq!(frame[0], -32_767);
        assert!(processed.level > 0.0);
    }
}
