//! Microphone processing, playback mixing and the thread that runs them.
//!
//! Everything inside works on 10 ms frames at 48 kHz: mono for the microphone,
//! interleaved stereo for playback.

pub mod device;
mod gate;
pub mod isolation;
mod level;
mod mixer;
mod pipeline;
mod resample;
mod ring;
pub mod suppress;
mod voice;

pub use level::{Meter, SpeakingDetector};
pub use mixer::Mixer;
pub use pipeline::{MicPipeline, Processed, Processing, Unprocessed, VoiceProcessor};
pub use resample::Resampler;
pub use ring::{Cue, Ringing, ringtone};
pub use voice::{Playback, Voice, VoiceEvent, VoiceOptions};

pub const RATE: u32 = 48_000;
/// Samples per channel in one frame.
pub const FRAME: usize = 480;

/// Takes 10 ms frames for the call. Called from an audio thread, so it must
/// return at once.
pub trait AudioSink: Send + Sync {
    fn push(&self, frame: &[i16]);
}

fn to_i16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * 32_767.0) as i16
}

fn to_f32(sample: i16) -> f32 {
    f32::from(sample) / 32_768.0
}
