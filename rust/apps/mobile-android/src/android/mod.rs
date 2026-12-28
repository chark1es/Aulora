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
                Certificate => "java.security.cert.Certificate",
                CertificateFactory => "java.security.cert.CertificateFactory",
                Cipher => "javax.crypto.Cipher",
                Context => "android.content.Context",
                Executor => "java.util.concurrent.Executor",
                Handler => "android.os.Handler",
                InputStream => "java.io.InputStream",
                Intent => "android.content.Intent",
                Key => "java.security.Key",
                KeyGenParameterSpec => "android.security.keystore.KeyGenParameterSpec",
                KeyGenParameterSpecBuilder => "android.security.keystore.KeyGenParameterSpec$Builder",
                KeyGenerator => "javax.crypto.KeyGenerator",
                KeyStore => "java.security.KeyStore",
                LoadStoreParameter => "java.security.KeyStore$LoadStoreParameter",
                NetworkCallback => "android.net.ConnectivityManager$NetworkCallback",
                Notification => "android.app.Notification",
                NotificationAction => "android.app.Notification$Action",
                NotificationBuilder => "android.app.Notification$Builder",
                NotificationChannel => "android.app.NotificationChannel",
                Icon => "android.graphics.drawable.Icon",
                OnAudioFocusChangeListener => "android.media.AudioManager$OnAudioFocusChangeListener",
                OnCommunicationDeviceChangedListener => "android.media.AudioManager$OnCommunicationDeviceChangedListener",
                PendingIntent => "android.app.PendingIntent",
                SecretKey => "javax.crypto.SecretKey",
                TrustManager => "javax.net.ssl.TrustManager",
                TrustManagerFactory => "javax.net.ssl.TrustManagerFactory",
                X509Certificate => "java.security.cert.X509Certificate",
                X509TrustManager => "javax.net.ssl.X509TrustManager",
            },
            $($rest)*
        }
    };
}

mod audio;
mod server;
mod service;

pub use audio::*;
pub use server::*;
pub use service::*;

include!(concat!(env!("OUT_DIR"), "/app.rs"));
