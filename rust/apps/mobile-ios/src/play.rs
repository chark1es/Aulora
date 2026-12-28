//! A film or a sound of a message, with iOS's own player: its controls have the position, the
//! volume and the speed, and its full screen. The client of `aulora-screens` decides when
//! something plays. This one only pauses when it has to.
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use aulora_screens::playing::Track;
use aulora_ui_uikit::turn;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, class, msg_send};
use objc2_av_foundation::{
    AVAssetReferenceRestrictions, AVAudioTimePitchAlgorithmTimeDomain, AVPlayer, AVPlayerItem,
    AVPlayerItemStatus, AVURLAsset, AVURLAssetReferenceRestrictionsKey,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use objc2_ui_kit::UIViewController;

use crate::{app, sound};

/// How often somebody looks whether it may go on, in milliseconds. iOS's own controls don't
/// ask before they play.
const OFTEN: u64 = 400;
/// The shapes that a film is shown in, as height by width. Another one has bars.
const FLATTEST: f64 = 0.4;
const TALLEST: f64 = 1.25;

thread_local! {
    /// There is one at most.
    static NOW: RefCell<Weak<Player>> = const { RefCell::new(Weak::new()) };
    /// Its number. Looks for an earlier one end by themselves.
    static NUMBER: Cell<u64> = const { Cell::new(0) };
}

pub struct Player {
    player: Retained<AVPlayer>,
    item: Retained<AVPlayerItem>,
    screen: Retained<UIViewController>,
    /// Its height by its width. Nothing for a sound.
    shape: Option<f64>,
}

impl Player {
    /// Nothing if iOS has none. It doesn't play yet.
    pub fn open(track: &Track, mtm: MainThreadMarker) -> Option<Rc<Self>> {
        let path = NSString::from_str(track.path.to_str()?);
        let url = NSURL::fileURLWithPath(&path);
        let nothing_elsewhere = NSNumber::new_usize(AVAssetReferenceRestrictions::ForbidAll.0);
        let nothing_elsewhere: Retained<AnyObject> = nothing_elsewhere.into();
        // SAFETY: the key and the type of its value are those of the documentation, everything
        // is made and kept on the main thread, and AVPlayerViewController is a
        // UIViewController with these properties.
        let (player, item, screen) = unsafe {
            let key = AVURLAssetReferenceRestrictionsKey;
            let options = NSDictionary::from_retained_objects(&[key], &[nothing_elsewhere]);
            let asset = AVURLAsset::URLAssetWithURL_options(&url, Some(&options));
            let item = AVPlayerItem::playerItemWithAsset(&asset, mtm);
            if let Some(keeps_pitch) = AVAudioTimePitchAlgorithmTimeDomain {
                item.setAudioTimePitchAlgorithm(keeps_pitch);
            }
            let player = AVPlayer::playerWithPlayerItem(Some(&item), mtm);
            // Only here, and not on a television in the same network.
            player.setAllowsExternalPlayback(false);
            let screen: Retained<AnyObject> = msg_send![class!(AVPlayerViewController), new];
            let () = msg_send![&*screen, setPlayer: &*player];
            // It would go on behind other apps, where nobody asks the client.
            let () = msg_send![&*screen, setAllowsPictureInPicturePlayback: false];
            (player, item, screen.downcast::<UIViewController>().ok()?)
        };
        let shape = track.kind.is_film.then(|| {
            let (wide, high) = track.kind.upright().unwrap_or((16, 9));
            (f64::from(high) / f64::from(wide.max(1))).clamp(FLATTEST, TALLEST)
        });
        let this = Rc::new(Self {
            player,
            item,
            screen,
            shape,
        });
        NOW.set(Rc::downgrade(&this));
        NUMBER.set(NUMBER.get() + 1);
        turn::pause(OFTEN, NUMBER.get(), look);
        Some(this)
    }

    pub fn screen(&self) -> &UIViewController {
        &self.screen
    }

    pub fn shape(&self) -> Option<f64> {
        self.shape
    }

    pub fn begin(&self) {
        if app::may_play() {
            sound::for_playing();
            // SAFETY: the main thread's own player.
            unsafe { self.player.play() };
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // SAFETY: as above. iOS can keep it for longer than its screen, and it has to be quiet.
        unsafe { self.player.pause() };
        if app::call().is_none_or(|call| !call.is_on()) {
            sound::prepare();
        }
    }
}

/// Pauses it if it may not go on, and says so if it can't.
fn look(number: u64) {
    let now = NOW.with_borrow(Weak::upgrade);
    let Some(now) = now.filter(|_| number == NUMBER.get()) else {
        return;
    };
    // SAFETY: plain questions and orders to the main thread's own player.
    let has_failed = unsafe { now.item.status() } == AVPlayerItemStatus::Failed;
    if has_failed {
        // Its screen goes with that.
        app::cannot_play();
        return;
    }
    if !app::may_play() {
        // SAFETY: as above.
        unsafe { now.player.pause() };
    }
    turn::pause(OFTEN, number, look);
}

/// Something has changed, such as that a call begins. That can't wait for the next look.
pub fn follow() {
    if let Some(now) = NOW.with_borrow(Weak::upgrade).filter(|_| !app::may_play()) {
        // SAFETY: as above.
        unsafe { now.player.pause() };
    }
}
