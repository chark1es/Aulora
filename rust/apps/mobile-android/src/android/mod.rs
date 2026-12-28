//! Bindings that only the app needs: its service, notifications and audio. The rest
//! come from `aulora-ui-android`.

use crate::callbacks;
pub use aulora_ui_android::android::*;

macro_rules! bind {
    ($rust:ident => $java:literal, $($rest:tt)*) => {
        jni::bind_java_type! {
            pub $rust => $java,
            type_map = {
                AudioAttributes => "android.media.AudioAttributes",
                AudioDeviceCallback => "android.media.AudioDeviceCallback",
                AudioDeviceInfo => "android.media.AudioDeviceInfo",
                AudioFocusRequest => "android.media.AudioFocusRequest",
                AudioFocusRequestBuilder => "android.media.AudioFocusRequest$Builder",
                AudioAttributesBuilder => "android.media.AudioAttributes$Builder",
                AudioFormat => "android.media.AudioFormat",
                AudioFormatBuilder => "android.media.AudioFormat$Builder",
                AudioTrack => "android.media.AudioTrack",
                AudioTrackBuilder => "android.media.AudioTrack$Builder",
                Context => "android.content.Context",
                Handler => "android.os.Handler",
                Intent => "android.content.Intent",
                Notification => "android.app.Notification",
                NotificationAction => "android.app.Notification$Action",
                NotificationBuilder => "android.app.Notification$Builder",
                NotificationChannel => "android.app.NotificationChannel",
                Icon => "android.graphics.drawable.Icon",
                OnAudioFocusChangeListener => "android.media.AudioManager$OnAudioFocusChangeListener",
                PendingIntent => "android.app.PendingIntent",
            },
            $($rest)*
        }
    };
}

mod audio;
mod service;

pub use audio::*;
pub use service::*;

include!(concat!(env!("OUT_DIR"), "/app.rs"));
