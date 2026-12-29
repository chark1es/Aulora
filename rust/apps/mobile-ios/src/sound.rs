//! The phone's sound while someone is in a call: how it is set up, the question for the
//! microphone, what happens when something else needs it, and the choice between speaker,
//! headset and Bluetooth, which is iOS's own.
//!
//! libwebrtc opens and closes the device itself, and sets the session each time as its own
//! configuration says. So that has to say the same as this. There are no bindings for AVFAudio
//! and AVKit here, and libwebrtc's class is only found by its name.
use std::cell::RefCell;
use std::ptr::{NonNull, null_mut};
use std::sync::mpsc::{Receiver, Sender, channel};

use aulora_media::audio::{self, Cue};
use aulora_screens::calling::Sound;
use aulora_ui_uikit::turn;
use block2::RcBlock;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, Bool, NSObjectProtocol, ProtocolObject};
use objc2::{MainThreadMarker, class, msg_send};
use objc2_foundation::{NSData, NSError, NSNotification, NSNotificationCenter, NSNumber, NSString};
use objc2_ui_kit::UIView;

#[link(name = "AVFAudio", kind = "framework")]
unsafe extern "C" {
    static AVAudioSessionCategoryAmbient: &'static NSString;
    static AVAudioSessionCategoryPlayAndRecord: &'static NSString;
    static AVAudioSessionCategoryPlayback: &'static NSString;
    static AVAudioSessionModeDefault: &'static NSString;
    static AVAudioSessionModeVoiceChat: &'static NSString;
    static AVAudioSessionInterruptionNotification: &'static NSString;
    static AVAudioSessionInterruptionTypeKey: &'static NSString;
}

#[link(name = "AVKit", kind = "framework")]
unsafe extern "C" {}

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    safe fn AudioServicesPlaySystemSound(sound: u32);
}

/// kSystemSoundID_Vibrate.
const VIBRATION: u32 = 0xfff;
/// How many samples of the ringtone there are in a second. Its highest part is at 2,350 Hz.
const RATE: u32 = 16_000;
/// After how many tenths of a second the ringtone begins again.
const TENTHS: u32 = 36;

/// AVAudioSessionCategoryOptionAllowBluetoothHFP, AllowBluetoothA2DP and DefaultToSpeaker: a
/// headset if there is one, and otherwise the speaker, because a call often has several people.
const OPTIONS: usize = 0x4 | 0x20 | 0x8;
/// AVAudioApplicationRecordPermissionUndetermined, as a word of four letters.
const UNASKED: isize = isize::from_be_bytes(*b"\0\0\0\0undt");
/// AVAudioApplicationRecordPermissionGranted.
const GRANTED: isize = isize::from_be_bytes(*b"\0\0\0\0grnt");
/// AVAudioSessionInterruptionTypeBegan.
const BEGAN: usize = 1;

/// Says how a call uses the sound. Nothing is opened yet, and nobody is asked.
pub fn prepare() {
    // SAFETY: a class method, and a method with the types that it expects. If it fails, iOS
    // keeps what there was.
    unsafe {
        let session: Retained<AnyObject> = msg_send![class!(AVAudioSession), sharedInstance];
        let _: Bool = msg_send![
            &*session,
            setCategory: AVAudioSessionCategoryPlayAndRecord,
            mode: AVAudioSessionModeVoiceChat,
            options: OPTIONS,
            error: null_mut::<*mut NSError>(),
        ];
    }
    // Only a build with LiveKit has it.
    let Some(class) = AnyClass::get(c"RTCAudioSessionConfiguration") else {
        return;
    };
    // SAFETY: the class's own methods, with the types that they expect.
    unsafe {
        let setup: Retained<AnyObject> = msg_send![class, webRTCConfiguration];
        let () = msg_send![&*setup, setCategory: AVAudioSessionCategoryPlayAndRecord];
        let () = msg_send![&*setup, setMode: AVAudioSessionModeVoiceChat];
        let () = msg_send![&*setup, setCategoryOptions: OPTIONS];
        let () = msg_send![class, setWebRTCConfiguration: &*setup];
    }
}

/// For a film or a sound that someone plays: it can be heard although the phone is silent, as in
/// every other app, which are quiet meanwhile. Not during a call. [`let_others`] and [`prepare`]
/// come after it.
pub fn for_playing() {
    // SAFETY: as in `prepare`.
    unsafe {
        let session: Retained<AnyObject> = msg_send![class!(AVAudioSession), sharedInstance];
        let _: Bool = msg_send![
            &*session,
            setCategory: AVAudioSessionCategoryPlayback,
            mode: AVAudioSessionModeDefault,
            options: 0_usize,
            error: null_mut::<*mut NSError>(),
        ];
    }
}

/// This app is quiet for now, so whatever another one played goes on.
pub fn let_others() {
    /// AVAudioSessionSetActiveOptionNotifyOthersOnDeactivation.
    const NOTIFY: usize = 1;
    // SAFETY: as in `prepare`. iOS refuses while something here still plays, which is fine.
    unsafe {
        let session: Retained<AnyObject> = msg_send![class!(AVAudioSession), sharedInstance];
        let _: Bool = msg_send![
            &*session,
            setActive: false,
            withOptions: NOTIFY,
            error: null_mut::<*mut NSError>(),
        ];
    }
}

/// The sound of a call that rings, until it is dropped. The switch on the side of the phone
/// silences it, and music goes on under it.
pub struct Bell(Option<Retained<AnyObject>>);

impl Bell {
    pub fn ring() -> Self {
        // iOS leaves it out where someone has turned vibrations off.
        AudioServicesPlaySystemSound(VIBRATION);
        // SAFETY: the classes' own methods, with the types that they expect.
        unsafe {
            let session: Retained<AnyObject> = msg_send![class!(AVAudioSession), sharedInstance];
            let _: Bool = msg_send![
                &*session,
                setCategory: AVAudioSessionCategoryAmbient,
                error: null_mut::<*mut NSError>(),
            ];
        }
        let count = u64::from(RATE * TENTHS / 10);
        // Again and again.
        Self(player(
            (0..count).map(|at| audio::ringtone(at, RATE)),
            1.,
            -1,
        ))
    }
}

impl Drop for Bell {
    fn drop(&mut self) {
        if let Some(player) = &self.0 {
            // SAFETY: a method without anything to it.
            let () = unsafe { msg_send![&**player, stop] };
        }
        // Whoever answers needs the microphone next. If nobody is in a call, the music that iOS
        // may have stopped for this goes on.
        if crate::app::call().is_none_or(|call| !call.is_on()) {
            let_others();
        }
        prepare();
    }
}

thread_local! {
    /// What plays the last short sound. It would end with its player.
    static CUE: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
}

/// Plays a short sound of a call, into what the call has set up. `volume` is up to 100.
pub fn play(cue: Cue, volume: u8) {
    let samples = (0..).map_while(|at| cue.sample(at, RATE));
    CUE.set(player(samples, f32::from(volume.min(100)) / 100., 0));
}

/// Plays these samples now, and `again` more times, or until it is stopped with -1. Without a
/// player from iOS, there is no sound.
fn player(
    samples: impl Iterator<Item = f32>,
    volume: f32,
    again: isize,
) -> Option<Retained<AnyObject>> {
    let data = NSData::with_bytes(&wav(samples));
    // SAFETY: the class's own methods, with the types that they expect, on the main thread.
    unsafe {
        let empty: Allocated<AnyObject> = msg_send![class!(AVAudioPlayer), alloc];
        let player: Option<Retained<AnyObject>> = msg_send![
            empty,
            initWithData: &*data,
            error: null_mut::<*mut NSError>(),
        ];
        let player = player?;
        let () = msg_send![&*player, setVolume: volume];
        let () = msg_send![&*player, setNumberOfLoops: again];
        let _: Bool = msg_send![&*player, play];
        Some(player)
    }
}

/// A WAV file with one channel of 16 bits.
fn wav(samples: impl Iterator<Item = f32>) -> Vec<u8> {
    let samples: Vec<u8> = samples
        .flat_map(|sample| ((sample * f32::from(i16::MAX)) as i16).to_le_bytes())
        .collect();
    let size = samples.len() as u32;
    let mut wav = Vec::with_capacity(44 + samples.len());
    wav.extend(b"RIFF");
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16_u32.to_le_bytes());
    // Plain numbers, in one channel.
    wav.extend(1_u16.to_le_bytes());
    wav.extend(1_u16.to_le_bytes());
    wav.extend(RATE.to_le_bytes());
    wav.extend((RATE * 2).to_le_bytes());
    wav.extend(2_u16.to_le_bytes());
    wav.extend(16_u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(size.to_le_bytes());
    wav.extend(samples);
    wav
}

/// The answers that came from another thread, and who hears them.
type Answers = (Receiver<bool>, fn(bool));

thread_local! {
    static ANSWERS: RefCell<Option<Answers>> = const { RefCell::new(None) };
}

fn answered() {
    let found = ANSWERS.with_borrow(|answers| {
        let (receiver, heard) = answers.as_ref()?;
        Some((receiver.try_iter().last()?, *heard))
    });
    if let Some((allowed, heard)) = found {
        heard(allowed);
    }
}

/// What iOS knows already. Nothing if nobody was asked yet.
fn known() -> Option<bool> {
    // SAFETY: a class method and a property of AVAudioApplication, which every iOS from 17 on
    // has.
    let answer: isize = unsafe {
        let app: Retained<AnyObject> = msg_send![class!(AVAudioApplication), sharedInstance];
        msg_send![&*app, recordPermission]
    };
    (answer != UNASKED).then_some(answer == GRANTED)
}

/// Asks for the microphone, if nobody was asked yet. `heard` runs on the main thread, perhaps
/// before this returns.
pub fn ask(heard: fn(bool)) {
    if let Some(allowed) = known() {
        return heard(allowed);
    }
    let (sender, receiver): (Sender<bool>, _) = channel();
    ANSWERS.set(Some((receiver, heard)));
    let reply = RcBlock::new(move |allowed: Bool| {
        // Nobody listens any more if another question came after this one.
        let _ = sender.send(allowed.as_bool());
        turn::wake(answered);
    });
    // SAFETY: a class method that copies the block, and calls it once on any thread. It holds
    // only what can go there.
    let () = unsafe {
        msg_send![class!(AVAudioApplication), requestRecordPermissionWithCompletionHandler: &*reply]
    };
}

fn began() {
    crate::app::sound(Sound::Interrupted);
}

fn returned() {
    crate::app::sound(Sound::Returned);
}

/// Tries to get the sound back for a call, after something else had it. iOS refuses during a phone
/// call. It doesn't always say when an interruption is over, so somebody has to try.
pub fn take_back() -> bool {
    // SAFETY: as in `prepare`.
    let has: Bool = unsafe {
        let session: Retained<AnyObject> = msg_send![class!(AVAudioSession), sharedInstance];
        msg_send![&*session, setActive: true, error: null_mut::<*mut NSError>()]
    };
    has.as_bool()
}

/// Hears when something else needs the sound, such as a phone call, for as long as it is kept.
pub struct Interruptions {
    _observer: Retained<ProtocolObject<dyn NSObjectProtocol>>,
}

impl Interruptions {
    pub fn watch() -> Self {
        // iOS says it on any thread. The block holds nothing.
        let heard = RcBlock::new(|notice: NonNull<NSNotification>| {
            // SAFETY: a valid notification for the whole call, and a constant on every iOS.
            let kind = unsafe {
                let about = notice.as_ref().userInfo();
                about.and_then(|about| about.objectForKey(AVAudioSessionInterruptionTypeKey))
            };
            let kind = kind.and_then(|kind| kind.downcast::<NSNumber>().ok());
            // What isn't said counts as the end: otherwise somebody would stay unheard.
            let has_begun = kind.is_some_and(|kind| kind.as_usize() == BEGAN);
            turn::wake(if has_begun { began } else { returned });
        });
        // SAFETY: a constant on every iOS, and a block that may run on any thread. The center
        // copies it.
        let observer = unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(AVAudioSessionInterruptionNotification),
                None,
                None,
                &heard,
            )
        };
        Self {
            _observer: observer,
        }
    }
}

/// iOS's own button that says where the sound goes, and lets someone change it.
pub fn output_button(_: MainThreadMarker) -> Option<Retained<UIView>> {
    // SAFETY: AVRoutePickerView is a UIView, and this is the main thread.
    let button: Retained<AnyObject> = unsafe { msg_send![class!(AVRoutePickerView), new] };
    button.downcast::<UIView>().ok()
}
