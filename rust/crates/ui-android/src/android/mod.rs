//! Typed bindings for the platform classes that screens use. The jni crate checks
//! every signature here against Android when it first loads the class. Bindings for
//! AndroidX and for the generated classes come from the bridge generator, because the
//! shrinker has to keep the same names.
//!
//! An app that needs more classes binds them itself, with a macro like this one.
//!
//! What came to Android after the oldest version that the app runs on is marked with
//! `#[jni(requires = since(..))]`. Using it on an older one is an error, so whoever does
//! asks [`since`] first and has another way. `check-api.py` compares every mark and every
//! signature with the SDK's own table.

use std::sync::OnceLock;

use crate::callbacks;

macro_rules! bind {
    ($(#[$mark:meta])* $rust:ident => $java:literal, $($rest:tt)*) => {
        jni::bind_java_type! {
            $(#[$mark])*
            pub $rust => $java,
            type_map = {
                AccessibilityDelegate => "android.view.View$AccessibilityDelegate",
                ActivityInfo => "android.content.pm.ActivityInfo",
                ApplicationInfo => "android.content.pm.ApplicationInfo",
                AssetManager => "android.content.res.AssetManager",
                ClipData => "android.content.ClipData",
                ClipDataItem => "android.content.ClipData$Item",
                ClipDescription => "android.content.ClipDescription",
                ColorStateList => "android.content.res.ColorStateList",
                ComponentName => "android.content.ComponentName",
                Configuration => "android.content.res.Configuration",
                ContentResolver => "android.content.ContentResolver",
                ContentValues => "android.content.ContentValues",
                Bundle => "android.os.Bundle",
                Context => "android.content.Context",
                Cursor => "android.database.Cursor",
                Display => "android.view.Display",
                DisplayMetrics => "android.util.DisplayMetrics",
                Editable => "android.text.Editable",
                Drawable => "android.graphics.drawable.Drawable",
                Executor => "java.util.concurrent.Executor",
                File => "java.io.File",
                Handler => "android.os.Handler",
                Insets => "android.graphics.Insets",
                InputFilter => "android.text.InputFilter",
                Intent => "android.content.Intent",
                LayoutParams => "android.view.ViewGroup$LayoutParams",
                Looper => "android.os.Looper",
                Icon => "android.graphics.drawable.Icon",
                MotionEvent => "android.view.MotionEvent",
                OnApplyWindowInsetsListener => "android.view.View$OnApplyWindowInsetsListener",
                OnBackInvokedCallback => "android.window.OnBackInvokedCallback",
                OnBackInvokedDispatcher => "android.window.OnBackInvokedDispatcher",
                OnClickListener => "android.view.View$OnClickListener",
                OnGlobalLayoutListener => "android.view.ViewTreeObserver$OnGlobalLayoutListener",
                OnLongClickListener => "android.view.View$OnLongClickListener",
                Paint => "android.graphics.Paint",
                ParcelFileDescriptor => "android.os.ParcelFileDescriptor",
                Parcelable => "android.os.Parcelable",
                JavaList => "java.util.List",
                PackageManager => "android.content.pm.PackageManager",
                PersistableBundle => "android.os.PersistableBundle",
                Rect => "android.graphics.Rect",
                Point => "android.graphics.Point",
                PictureInPictureParams => "android.app.PictureInPictureParams",
                PictureInPictureParamsBuilder => "android.app.PictureInPictureParams$Builder",
                Rational => "android.util.Rational",
                Resources => "android.content.res.Resources",
                Runnable => "java.lang.Runnable",
                Spannable => "android.text.Spannable",
                TextPaint => "android.text.TextPaint",
                TextView => "android.widget.TextView",
                Toast => "android.widget.Toast",
                TextWatcher => "android.text.TextWatcher",
                TruncateAt => "android.text.TextUtils$TruncateAt",
                Typeface => "android.graphics.Typeface",
                Uri => "android.net.Uri",
                View => "android.view.View",
                ViewGroup => "android.view.ViewGroup",
                ViewTreeObserver => "android.view.ViewTreeObserver",
                Window => "android.view.Window",
                WindowInsets => "android.view.WindowInsets",
                WindowInsetsController => "android.view.WindowInsetsController",
                WindowManager => "android.view.WindowManager",
                WindowMetrics => "android.view.WindowMetrics",
            },
            $($rest)*
        }
    };
}

/// Whether this Android is at least that new, by its API level.
pub fn since(api: u32) -> bool {
    static LEVEL: OnceLock<u32> = OnceLock::new();
    *LEVEL.get_or_init(level) >= api
}

/// Asked without JNI, because bindings ask while they are being set up.
#[cfg(target_os = "android")]
fn level() -> u32 {
    use std::ffi::{CStr, c_char, c_int};

    /// `PROP_VALUE_MAX`, which includes the zero at the end.
    const LONGEST: usize = 92;
    unsafe extern "C" {
        fn __system_property_get(name: *const c_char, value: *mut c_char) -> c_int;
    }
    let mut value = [0; LONGEST];
    // SAFETY: the name ends with a zero, and the buffer is as long as Android's libc
    // says that a value can be.
    unsafe { __system_property_get(c"ro.build.version.sdk".as_ptr(), value.as_mut_ptr()) };
    // Its characters have a sign on x86, and none on ARM.
    let bytes = value.map(|unit| u8::from_ne_bytes(unit.to_ne_bytes()));
    let text = CStr::from_bytes_until_nul(&bytes).ok();
    let level = text.and_then(|text| text.to_str().ok()?.parse().ok());
    // Every Android says it. Without an answer, only the oldest ways are safe.
    level.unwrap_or(0)
}

/// Host tests never call Android.
#[cfg(not(target_os = "android"))]
fn level() -> u32 {
    0
}

mod app;
mod drawing;
mod views;

pub use app::*;
pub use drawing::*;
pub use views::*;

include!(concat!(env!("OUT_DIR"), "/bridge.rs"));
