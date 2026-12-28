//! What can be wrong with a device, and what is said about it. The guest page and
//! the client say the same.
use crate::js;
use wasm_bindgen::JsValue;

/// Why nobody hears or sees this person, or this person hears nobody.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The browser or the reader said no.
    Refused,
    Missing,
    /// Another program has it.
    Busy,
    /// It was pulled out.
    Lost,
    Unknown,
    /// The browser waits for a click before it plays anything.
    Blocked,
    /// It doesn't play, and doesn't say why.
    Silent,
    /// The camera is on and sends no picture.
    Still,
    /// The computer doesn't let the browser record the screen.
    ShareRefused,
    ShareFailed,
    /// The call went on over a new connection, which has no share.
    ShareEnded,
}

impl Trouble {
    /// After an error of the browser about a device.
    #[must_use]
    pub fn of(error: &JsValue) -> Self {
        match js::text(error, "name").as_str() {
            "NotAllowedError" | "SecurityError" => Self::Refused,
            "NotFoundError" | "OverconstrainedError" => Self::Missing,
            "NotReadableError" | "AbortError" => Self::Busy,
            _ => Self::Unknown,
        }
    }

    /// What is wrong, and the name of the button that helps.
    #[must_use]
    pub fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Refused => (
                "Nobody hears you, because this browser doesn't let Aulora use the microphone. Allow it in this site's settings, beside the address, and try again.",
                "Try again",
            ),
            Self::Missing => (
                "Nobody hears you, because no microphone was found. Connect one and try again.",
                "Try again",
            ),
            Self::Busy => (
                "Nobody hears you, because the microphone can't be used. Another program may have it.",
                "Try again",
            ),
            Self::Lost => (
                "Nobody hears you, because the microphone was disconnected.",
                "Use another one",
            ),
            Self::Unknown => (
                "Nobody hears you, because the microphone didn't start.",
                "Try again",
            ),
            Self::Blocked => (
                "This browser doesn't play any sound before you allow it.",
                "Play the call",
            ),
            Self::Silent => (
                "You hear nothing, because this browser doesn't start the sound. Check that speakers or headphones are connected, and try again.",
                "Try again",
            ),
            // Only pictures have these.
            Self::Still | Self::ShareRefused | Self::ShareFailed | Self::ShareEnded => {
                self.picture_words()
            }
        }
    }

    /// The same for the camera and the shared screen.
    #[must_use]
    pub fn picture_words(self) -> (&'static str, &'static str) {
        match self {
            Self::Refused => (
                "Nobody sees you, because this browser doesn't let Aulora use the camera. Allow it in this site's settings, beside the address, and try again.",
                "Try again",
            ),
            Self::Missing => (
                "Nobody sees you, because no camera was found. Connect one and try again.",
                "Try again",
            ),
            Self::Busy => (
                "Nobody sees you, because the camera can't be used. Another program may have it.",
                "Try again",
            ),
            Self::Lost => (
                "Nobody sees you, because the camera was disconnected.",
                "Use another one",
            ),
            Self::Still => (
                "Your camera sends no picture. Choose another one or turn it off and on.",
                "Turn it off and on",
            ),
            Self::ShareRefused => (
                "Your screen isn't shared, because the computer doesn't let this browser record it. Allow it in the computer's settings and try again.",
                "Try again",
            ),
            Self::ShareFailed => (
                "Your screen isn't shared, because this browser couldn't start it.",
                "Try again",
            ),
            Self::ShareEnded => (
                "Your screen isn't shared any more, because the call had to connect again.",
                "Share again",
            ),
            Self::Unknown | Self::Blocked | Self::Silent => (
                "Nobody sees you, because the camera didn't start.",
                "Try again",
            ),
        }
    }
}
