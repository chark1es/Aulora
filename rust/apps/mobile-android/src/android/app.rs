//! The activity, its services, storage and notifications.

use super::*;

bind! { Context => "android.content.Context",
    methods {
        fn get_assets() -> AssetManager,
        fn get_no_backup_files_dir() -> File,
        fn get_package_name() -> JString,
        fn get_resources() -> Resources,
        fn get_system_service(name: JString) -> JObject,
        fn start_foreground_service(intent: Intent) -> ComponentName,
        fn start_service(intent: Intent) -> ComponentName,
    },
}
bind! { ComponentName => "android.content.ComponentName", }
bind! { Intent => "android.content.Intent",
    constructors { fn new() },
    methods {
        fn get_action() -> JString,
        fn get_int_extra(name: JString, missing: jint) -> jint,
        fn set_action(action: JString) -> Intent,
        fn set_class_name(package: Context, class: JString) -> Intent,
    },
}
bind! { ClipData => "android.content.ClipData",
    methods {
        static fn new_plain_text(label: JCharSequence, text: JCharSequence) -> ClipData,
    },
}
bind! { ClipboardManager => "android.content.ClipboardManager",
    methods { fn set_primary_clip(clip: ClipData) },
}
bind! { Activity => "android.app.Activity",
    is_instance_of = { Context },
    methods {
        fn get_intent() -> Intent,
        fn get_on_back_invoked_dispatcher() -> OnBackInvokedDispatcher,
        fn get_window() -> Window,
        fn get_window_manager() -> WindowManager,
        fn is_changing_configurations() -> jboolean,
        fn request_permissions(permissions: JString[], code: jint),
        fn set_content_view(view: View),
    },
}
bind! { Window => "android.view.Window",
    methods { fn set_decor_fits_system_windows(fits: jboolean) },
}
bind! { WindowManager => "android.view.WindowManager",
    methods { fn get_current_window_metrics() -> WindowMetrics },
}
bind! { WindowMetrics => "android.view.WindowMetrics",
    methods { fn get_bounds() -> Rect },
}
bind! { Rect => "android.graphics.Rect",
    methods { fn height() -> jint },
}
bind! { Service => "android.app.Service",
    is_instance_of = { Context },
    methods {
        fn start_foreground(id: jint, notification: Notification, kind: jint),
        fn stop_foreground(behavior: jint),
        fn stop_self(),
    },
}
bind! { OnBackInvokedCallback => "android.window.OnBackInvokedCallback", }
bind! { OnBackAnimationCallback => "android.window.OnBackAnimationCallback", }
bind! { BackEvent => "android.window.BackEvent",
    methods { fn get_progress() -> jfloat },
}
bind! { OnBackInvokedDispatcher => "android.window.OnBackInvokedDispatcher",
    methods {
        fn register_on_back_invoked_callback(priority: jint, callback: OnBackInvokedCallback),
        fn unregister_on_back_invoked_callback(callback: OnBackInvokedCallback),
    },
}
bind! { File => "java.io.File",
    methods { fn get_absolute_path() -> JString },
}
bind! { PrintWriter => "java.io.PrintWriter",
    methods { fn println(line: JString) },
}
bind! { Bundle => "android.os.Bundle",
    methods {
        fn get_int(key: JString, missing: jint) -> jint,
        fn put_int(key: JString, value: jint),
        fn get_string_array(key: JString) -> JString[],
        fn put_string_array(key: JString, value: JString[]),
    },
}
bind! { BuildVersion => "android.os.Build$VERSION",
    fields { static sdk { sig = jint, name = "SDK_INT", get = sdk } },
}
bind! { Runnable => "java.lang.Runnable", }
bind! { Looper => "android.os.Looper",
    methods { static fn get_main_looper() -> Looper },
}
bind! { Handler => "android.os.Handler",
    constructors { fn new(looper: Looper) },
    methods { fn post(work: Runnable) -> jboolean },
}

bind! { Notification => "android.app.Notification", }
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
        fn set_category(category: JString) -> NotificationBuilder,
        fn set_content_intent(intent: PendingIntent) -> NotificationBuilder,
        fn set_content_text(text: JCharSequence) -> NotificationBuilder,
        fn set_content_title(title: JCharSequence) -> NotificationBuilder,
        fn set_foreground_service_behavior(behavior: jint) -> NotificationBuilder,
        fn set_ongoing(ongoing: jboolean) -> NotificationBuilder,
        fn set_small_icon(icon: jint) -> NotificationBuilder,
    },
}
bind! { NotificationChannel => "android.app.NotificationChannel",
    constructors { fn new(id: JString, name: JCharSequence, importance: jint) },
}
bind! { NotificationManager => "android.app.NotificationManager",
    methods {
        fn are_notifications_enabled() -> jboolean,
        fn create_notification_channel(channel: NotificationChannel),
        fn notify(id: jint, notification: Notification),
    },
}
bind! { PendingIntent => "android.app.PendingIntent",
    methods {
        static fn get_activity(context: Context, code: jint, intent: Intent, flags: jint) -> PendingIntent,
        static fn get_service(context: Context, code: jint, intent: Intent, flags: jint) -> PendingIntent,
    },
}
