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
        #[jni(requires = since(31))]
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
