//! Short sounds, made here from a few tones, so that the app needs no files and no decoder.
//! Each system plays them with what it has.

use aulora_client_notices::Cue;
#[cfg(all(target_os = "linux", not(test)))]
use aulora_ui_gpui::diagnostics::{Level, record};

const RATE: u32 = 44_100;

/// Pitch in hertz and length in seconds. Without a pitch it is a pause.
fn tones(cue: Cue) -> &'static [(f32, f32)] {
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

/// A WAV file with one channel and 16 bits. `volume` is in percent.
fn wave(cue: Cue, volume: u8) -> Vec<u8> {
    let loudest = f32::from(volume.min(100)) / 100. * 0.6 * f32::from(i16::MAX);
    let mut samples: Vec<i16> = vec![];
    for (pitch, length) in tones(cue) {
        let count = (length * RATE as f32) as u32;
        for at in 0..count {
            let time = at as f32 / RATE as f32;
            // It swells quickly and fades out to nothing, so nothing clicks.
            let swell = (time / 0.005).min(1.);
            let fade = 1. - at as f32 / count as f32;
            let tone = (time * pitch * std::f32::consts::TAU).sin();
            samples.push((tone * swell * fade * fade * loudest) as i16);
        }
    }
    let size = samples.len() as u32 * 2;
    let mut file = Vec::with_capacity(44 + size as usize);
    file.extend(b"RIFF");
    file.extend((36 + size).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16_u32.to_le_bytes());
    // PCM, and one channel.
    file.extend(1_u16.to_le_bytes());
    file.extend(1_u16.to_le_bytes());
    file.extend(RATE.to_le_bytes());
    file.extend((RATE * 2).to_le_bytes());
    file.extend(2_u16.to_le_bytes());
    file.extend(16_u16.to_le_bytes());
    file.extend(b"data");
    file.extend(size.to_le_bytes());
    file.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
    file
}

#[cfg(test)]
thread_local! {
    /// What a test would have heard, with the volume.
    pub(crate) static PLAYED: std::cell::RefCell<Vec<(Cue, u8)>> =
        const { std::cell::RefCell::new(vec![]) };
}

/// Belongs to the interface's thread.
pub struct Player {
    real: bool,
    /// The one that plays. It stops if it goes.
    #[cfg(target_os = "macos")]
    playing: std::cell::RefCell<Option<objc2::rc::Retained<objc2_app_kit::NSSound>>>,
}

impl Player {
    /// Without `real` it stays silent.
    pub fn new(real: bool) -> Self {
        Self {
            real,
            #[cfg(target_os = "macos")]
            playing: std::cell::RefCell::default(),
        }
    }

    /// Returns at once. A new sound can cut an older one off.
    pub fn play(&self, cue: Cue, volume: u8) {
        #[cfg(test)]
        PLAYED.with_borrow_mut(|all| all.push((cue, volume)));
        if self.real && volume > 0 {
            self.sound(cue, volume);
        }
    }

    #[cfg(target_os = "macos")]
    fn sound(&self, cue: Cue, volume: u8) {
        use objc2::AnyThread;
        use objc2_app_kit::NSSound;
        use objc2_foundation::NSData;
        let data = NSData::with_bytes(&wave(cue, volume));
        let sound = NSSound::initWithData(NSSound::alloc(), &data);
        if let Some(sound) = &sound {
            sound.play();
        }
        self.playing.replace(sound);
    }

    #[cfg(target_os = "windows")]
    fn sound(&self, cue: Cue, volume: u8) {
        use std::sync::{Mutex, PoisonError};
        use windows::{
            Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT},
            core::PCWSTR,
        };
        /// Windows reads it while it plays.
        static PLAYING: Mutex<Vec<u8>> = Mutex::new(vec![]);
        let next = wave(cue, volume);
        let mut playing = PLAYING.lock().unwrap_or_else(PoisonError::into_inner);
        // SAFETY: the first call ends the older sound, so nobody reads its memory any more
        // when it is replaced. The new one stays where it is until the next call.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            let _ = PlaySoundW(PCWSTR::null(), None, SND_ASYNC);
            *playing = next;
            let sound = PCWSTR(playing.as_ptr().cast());
            let _ = PlaySoundW(sound, None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
        }
    }

    /// Linux has no call for this that is always there, but one of these programs. The file
    /// goes where only this person can write.
    #[cfg(target_os = "linux")]
    fn sound(&self, cue: Cue, volume: u8) {
        let play = move || {
            #[cfg(not(test))]
            if !with_a_program(cue, volume) {
                record(Level::Warning, "notices", "no program here plays sounds");
            }
            #[cfg(test)]
            let _ = (cue, volume);
        };
        let _ = std::thread::Builder::new().name("sound".into()).spawn(play);
    }
}

#[cfg(all(target_os = "linux", not(test)))]
fn with_a_program(cue: Cue, volume: u8) -> bool {
    use std::process::{Command, Stdio};
    let Some(folder) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return false;
    };
    let name = format!("aulora-{cue:?}-{volume}.wav").to_lowercase();
    let file = std::path::Path::new(&folder).join(name);
    if !file.exists() && std::fs::write(&file, wave(cue, volume)).is_err() {
        return false;
    }
    ["pw-play", "paplay", "aplay"].iter().any(|program| {
        let played = Command::new(program)
            .arg(&file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        played.is_ok_and(|status| status.success())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loudest(file: &[u8]) -> i16 {
        let samples = file[44..].as_chunks::<2>().0.iter();
        let samples = samples.map(|pair| i16::from_le_bytes(*pair));
        samples.map(i16::saturating_abs).max().unwrap()
    }

    #[test]
    fn a_sound_is_a_whole_file_that_ends_quietly() {
        for cue in [Cue::Message, Cue::Mention, Cue::Ring] {
            let file = wave(cue, 100);
            let number = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap());
            assert_eq!(&file[..4], b"RIFF");
            assert_eq!(number(4) as usize, file.len() - 8);
            assert_eq!(number(40) as usize, file.len() - 44);
            let end = &file[file.len() - 2..];
            assert!(i16::from_le_bytes([end[0], end[1]]).abs() < 50);
            assert!(loudest(&file) > 10_000);
        }
    }

    #[test]
    fn the_volume_is_in_the_sound() {
        let loud = loudest(&wave(Cue::Message, 100));
        let quiet = loudest(&wave(Cue::Message, 25));
        assert!((loud / 4 - quiet).abs() < 20, "{loud} {quiet}");
        assert_eq!(loudest(&wave(Cue::Message, 0)), 0);
        Player::new(false).play(Cue::Ring, 100);
    }
}
