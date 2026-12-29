//! The foreground service and its notification.

use super::*;

bind! { Service => "android.app.Service",
    is_instance_of = { Context },
    methods {
        fn start_foreground(id: jint, notification: Notification, kind: jint),
        fn stop_foreground(behavior: jint),
        fn stop_self(),
    },
}

bind! { Notification => "android.app.Notification",
    fields { flags: jint },
}

bind! { NotificationAction => "android.app.Notification$Action", }

bind! { NotificationActionBuilder => "android.app.Notification$Action$Builder",
    constructors { fn new(icon: Icon, title: JCharSequence, intent: PendingIntent) },
    methods { fn build() -> NotificationAction },
}

bind! { NotificationBuilder => "android.app.Notification$Builder",
    constructors { fn new(context: Context, channel: JString) },
    methods {
        fn add_action(action: NotificationAction) -> NotificationBuilder,
        fn build() -> Notification,
        fn set_auto_cancel(goes: jboolean) -> NotificationBuilder,
        fn set_category(category: JString) -> NotificationBuilder,
        fn set_color(color: jint) -> NotificationBuilder,
        fn set_content_intent(intent: PendingIntent) -> NotificationBuilder,
        fn set_content_text(text: JCharSequence) -> NotificationBuilder,
        fn set_content_title(title: JCharSequence) -> NotificationBuilder,
        #[jni(requires = since(31))]
        fn set_foreground_service_behavior(behavior: jint) -> NotificationBuilder,
        fn set_group(group: JString) -> NotificationBuilder,
        fn set_group_alert_behavior(behavior: jint) -> NotificationBuilder,
        fn set_ongoing(ongoing: jboolean) -> NotificationBuilder,
        fn set_small_icon(icon: jint) -> NotificationBuilder,
        fn set_style(style: NotificationStyle) -> NotificationBuilder,
        fn set_timeout_after(milliseconds: jlong) -> NotificationBuilder,
    },
}

bind! { NotificationChannel => "android.app.NotificationChannel",
    constructors { fn new(id: JString, name: JCharSequence, importance: jint) },
    methods { fn set_sound(sound: Uri, attributes: AudioAttributes) },
}

// What gets an intent without a window.
bind! { BroadcastReceiver => "android.content.BroadcastReceiver",
    methods { fn go_async() -> PendingResult },
}
bind! { PendingResult => "android.content.BroadcastReceiver$PendingResult",
    methods { fn finish() },
}
bind! { #[jni(requires = since(34))] BroadcastOptions => "android.app.BroadcastOptions",
    methods {
        static fn make_basic() -> BroadcastOptions,
        fn set_share_identity_enabled(shares: jboolean) -> BroadcastOptions,
        fn to_bundle() -> Bundle,
    },
}

bind! { NotificationStyle => "android.app.Notification$Style", }

bind! { BigTextStyle => "android.app.Notification$BigTextStyle",
    is_instance_of = { NotificationStyle },
    constructors { fn new() },
    methods { fn big_text(text: JCharSequence) -> BigTextStyle },
}

bind! { Log => "android.util.Log",
    methods { static fn w(tag: JString, words: JString) -> jint },
}

bind! { RingtoneManager => "android.media.RingtoneManager",
    methods { static fn get_default_uri(kind: jint) -> Uri },
}

bind! { TimeZone => "java.util.TimeZone",
    methods {
        static fn get_default() -> TimeZone,
        fn get_id { sig = () -> JString, name = "getID" },
    },
}

bind! { Locale => "java.util.Locale",
    methods {
        static fn get_default() -> Locale,
        fn get_language_of_three { sig = () -> JString, name = "getISO3Language" },
        fn to_language_tag() -> JString,
    },
}

bind! { Map => "java.util.Map",
    methods { fn get(key: JObject) -> JObject },
}

bind! { NotificationManager => "android.app.NotificationManager",
    methods {
        fn are_notifications_enabled() -> jboolean,
        fn create_notification_channel(channel: NotificationChannel),
        fn delete_notification_channel(id: JString),
        fn cancel(tag: JString, id: jint),
        fn get_active_notifications() -> StatusBarNotification[],
        fn notify(id: jint, notification: Notification),
        fn notify_tagged {
            sig = (tag: JString, id: jint, notification: Notification),
            name = "notify",
        },
    },
}

bind! { StatusBarNotification => "android.service.notification.StatusBarNotification",
    methods { fn get_tag() -> JString },
}

bind! { AlarmManager => "android.app.AlarmManager",
    methods {
        fn cancel(intent: PendingIntent),
        fn set_exact_and_allow_while_idle(kind: jint, at: jlong, intent: PendingIntent),
        fn set_window(kind: jint, start: jlong, length: jlong, intent: PendingIntent),
    },
}

bind! { PendingIntent => "android.app.PendingIntent",
    is_instance_of = { Parcelable },
    methods {
        static fn get_activity(context: Context, code: jint, intent: Intent, flags: jint) -> PendingIntent,
        static fn get_broadcast(context: Context, code: jint, intent: Intent, flags: jint) -> PendingIntent,
        static fn get_service(context: Context, code: jint, intent: Intent, flags: jint) -> PendingIntent,
    },
}

bind! { RemoteAction => "android.app.RemoteAction",
    constructors {
        fn new(icon: Icon, title: JCharSequence, words: JCharSequence, intent: PendingIntent),
    },
}

bind! { MediaProjectionManager => "android.media.projection.MediaProjectionManager",
    methods {
        fn create_screen_capture_intent() -> Intent,
        fn get_media_projection(result: jint, intent: Intent) -> MediaProjection,
    },
}
bind! { MediaProjection => "android.media.projection.MediaProjection",
    methods {
        #[allow(clippy::too_many_arguments, reason = "Android decides how many there are")]
        fn create_virtual_display(
            name: JString,
            width: jint,
            height: jint,
            density: jint,
            flags: jint,
            surface: Surface,
            callback: VirtualDisplayCallback,
            handler: Handler,
        ) -> VirtualDisplay,
        fn register_callback(callback: MediaProjectionCallback, handler: Handler),
        fn stop(),
    },
}
bind! { MediaProjectionCallback => "android.media.projection.MediaProjection$Callback", }
bind! { VirtualDisplay => "android.hardware.display.VirtualDisplay",
    methods {
        fn release(),
        fn resize(width: jint, height: jint, density: jint),
        fn set_surface(surface: Surface),
    },
}
bind! { VirtualDisplayCallback => "android.hardware.display.VirtualDisplay$Callback", }
