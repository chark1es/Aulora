//! Typed bindings for the platform classes that the app uses. The jni crate
//! checks every signature here against Android when it first loads the class.
//! Bindings for AndroidX and for the generated classes come from the bridge
//! generator, because the shrinker has to keep the same names.

use crate::callbacks;

macro_rules! bind {
    ($rust:ident => $java:literal, $($rest:tt)*) => {
        jni::bind_java_type! {
            pub $rust => $java,
            type_map = {
                AccessibilityDelegate => "android.view.View$AccessibilityDelegate",
                AssetManager => "android.content.res.AssetManager",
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
                ClipData => "android.content.ClipData",
                ColorStateList => "android.content.res.ColorStateList",
                ComponentName => "android.content.ComponentName",
                Configuration => "android.content.res.Configuration",
                Context => "android.content.Context",
                DisplayMetrics => "android.util.DisplayMetrics",
                Drawable => "android.graphics.drawable.Drawable",
                File => "java.io.File",
                Handler => "android.os.Handler",
                Insets => "android.graphics.Insets",
                InputFilter => "android.text.InputFilter",
                Intent => "android.content.Intent",
                LayoutParams => "android.view.ViewGroup$LayoutParams",
                Looper => "android.os.Looper",
                Notification => "android.app.Notification",
                NotificationAction => "android.app.Notification$Action",
                NotificationBuilder => "android.app.Notification$Builder",
                NotificationChannel => "android.app.NotificationChannel",
                Icon => "android.graphics.drawable.Icon",
                OnAudioFocusChangeListener => "android.media.AudioManager$OnAudioFocusChangeListener",
                OnApplyWindowInsetsListener => "android.view.View$OnApplyWindowInsetsListener",
                OnBackInvokedCallback => "android.window.OnBackInvokedCallback",
                OnBackInvokedDispatcher => "android.window.OnBackInvokedDispatcher",
                OnClickListener => "android.view.View$OnClickListener",
                OnGlobalLayoutListener => "android.view.ViewTreeObserver$OnGlobalLayoutListener",
                OnLongClickListener => "android.view.View$OnLongClickListener",
                PendingIntent => "android.app.PendingIntent",
                Rect => "android.graphics.Rect",
                Resources => "android.content.res.Resources",
                Runnable => "java.lang.Runnable",
                TextView => "android.widget.TextView",
                TextWatcher => "android.text.TextWatcher",
                TruncateAt => "android.text.TextUtils$TruncateAt",
                Typeface => "android.graphics.Typeface",
                View => "android.view.View",
                ViewGroup => "android.view.ViewGroup",
                ViewTreeObserver => "android.view.ViewTreeObserver",
                Window => "android.view.Window",
                WindowInsets => "android.view.WindowInsets",
                WindowManager => "android.view.WindowManager",
                WindowMetrics => "android.view.WindowMetrics",
            },
            $($rest)*
        }
    };
}

mod app;
mod audio;
mod drawing;
mod views;

pub use app::*;
pub use audio::*;
pub use drawing::*;
pub use views::*;

include!(concat!(env!("OUT_DIR"), "/bridge.rs"));
