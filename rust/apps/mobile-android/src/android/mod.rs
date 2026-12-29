//! Bindings that only the app needs: its service, notifications, audio, and what a
//! connection to a server takes. The rest
//! come from `aulora-ui-android`.

use crate::callbacks;
pub use aulora_ui_android::android::*;

macro_rules! bind {
    ($(#[$mark:meta])* $rust:ident => $java:literal, $($rest:tt)*) => {
        jni::bind_java_type! {
            $(#[$mark])*
            pub $rust => $java,
            type_map = {
                AlgorithmParameterSpec => "java.security.spec.AlgorithmParameterSpec",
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
                Bitmap => "android.graphics.Bitmap",
                BitmapConfig => "android.graphics.Bitmap$Config",
                BroadcastOptions => "android.app.BroadcastOptions",
                Bundle => "android.os.Bundle",
                ByteBuffer => "java.nio.ByteBuffer",
                Canvas => "android.graphics.Canvas",
                Certificate => "java.security.cert.Certificate",
                CertificateFactory => "java.security.cert.CertificateFactory",
                Cipher => "javax.crypto.Cipher",
                CompressFormat => "android.graphics.Bitmap$CompressFormat",
                Context => "android.content.Context",
                Curve => "android.graphics.Path",
                Executor => "java.util.concurrent.Executor",
                Handler => "android.os.Handler",
                ImageInfo => "android.graphics.ImageDecoder$ImageInfo",
                ImageSource => "android.graphics.ImageDecoder$Source",
                InputStream => "java.io.InputStream",
                Intent => "android.content.Intent",
                Key => "java.security.Key",
                KeyGenParameterSpec => "android.security.keystore.KeyGenParameterSpec",
                KeyGenParameterSpecBuilder => "android.security.keystore.KeyGenParameterSpec$Builder",
                KeyGenerator => "javax.crypto.KeyGenerator",
                KeyStore => "java.security.KeyStore",
                LoadStoreParameter => "java.security.KeyStore$LoadStoreParameter",
                CaptionStyle => "android.view.accessibility.CaptioningManager$CaptionStyle",
                Locale => "java.util.Locale",
                MediaDataSource => "android.media.MediaDataSource",
                MediaPlayer => "android.media.MediaPlayer",
                OnTimedTextListener => "android.media.MediaPlayer$OnTimedTextListener",
                TrackInfo => "android.media.MediaPlayer$TrackInfo",
                MediaProjection => "android.media.projection.MediaProjection",
                MediaProjectionCallback => "android.media.projection.MediaProjection$Callback",
                NetworkCallback => "android.net.ConnectivityManager$NetworkCallback",
                Notification => "android.app.Notification",
                NotificationAction => "android.app.Notification$Action",
                NotificationBuilder => "android.app.Notification$Builder",
                NotificationChannel => "android.app.NotificationChannel",
                NotificationStyle => "android.app.Notification$Style",
                Icon => "android.graphics.drawable.Icon",
                OnAudioFocusChangeListener => "android.media.AudioManager$OnAudioFocusChangeListener",
                OnCommunicationDeviceChangedListener => "android.media.AudioManager$OnCommunicationDeviceChangedListener",
                OnHeaderDecodedListener => "android.graphics.ImageDecoder$OnHeaderDecodedListener",
                OutputStream => "java.io.OutputStream",
                Paint => "android.graphics.Paint",
                Parcelable => "android.os.Parcelable",
                PendingIntent => "android.app.PendingIntent",
                PendingResult => "android.content.BroadcastReceiver$PendingResult",
                PlaybackParams => "android.media.PlaybackParams",
                PixelSize => "android.util.Size",
                ScaleType => "android.widget.ImageView$ScaleType",
                SecretKey => "javax.crypto.SecretKey",
                SeekBar => "android.widget.SeekBar",
                Surface => "android.view.Surface",
                StatusBarNotification => "android.service.notification.StatusBarNotification",
                SurfaceHolder => "android.view.SurfaceHolder",
                SurfaceHolderCallback => "android.view.SurfaceHolder$Callback",
                SurfaceView => "android.view.SurfaceView",
                TrustManager => "javax.net.ssl.TrustManager",
                TrustManagerFactory => "javax.net.ssl.TrustManagerFactory",
                Uri => "android.net.Uri",
                VibrationEffect => "android.os.VibrationEffect",
                View => "android.view.View",
                VirtualDisplay => "android.hardware.display.VirtualDisplay",
                VirtualDisplayCallback => "android.hardware.display.VirtualDisplay$Callback",
                X509Certificate => "java.security.cert.X509Certificate",
                X509TrustManager => "javax.net.ssl.X509TrustManager",
            },
            $($rest)*
        }
    };
}

mod audio;
mod media;
mod pictures;
mod server;
mod service;

pub use audio::*;
pub use media::*;
pub use pictures::*;
pub use server::*;
pub use service::*;

include!(concat!(env!("OUT_DIR"), "/app.rs"));
