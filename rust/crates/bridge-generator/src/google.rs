//! The members of Firebase Cloud Messaging that Rust calls. It ships inside the APK like
//! AndroidX, and only wakes the app.

use super::*;

pub const MESSAGE: Type = Type(
    "com.google.firebase.messaging.RemoteMessage",
    "RemoteMessage",
);
pub const MESSAGING_SERVICE: Type = Type(
    "com.google.firebase.messaging.FirebaseMessagingService",
    "FirebaseMessagingService",
);
pub const TASK: Type = Type("com.google.android.gms.tasks.Task", "Task");
pub const ON_COMPLETE: Type = Type(
    "com.google.android.gms.tasks.OnCompleteListener",
    "OnCompleteListener",
);
const MESSAGING: Type = Type(
    "com.google.firebase.messaging.FirebaseMessaging",
    "FirebaseMessaging",
);
const SERVICE: Type = Type("android.app.Service", "Service");
const MAP: Type = Type("java.util.Map", "Map");
const OBJECT: Type = Type("java.lang.Object", "JObject");

pub const LIBRARIES: &[Library] = &[
    Library {
        ty: MESSAGING,
        methods: &[
            question(TASK, "getToken", &[]),
            question(TASK, "deleteToken", &[]),
        ],
        statics: &[question(MESSAGING, "getInstance", &[])],
        ..NAMED
    },
    Library {
        ty: MESSAGE,
        methods: &[question(MAP, "getData", &[])],
        ..NAMED
    },
    Library {
        ty: TASK,
        methods: &[
            question(
                TASK,
                "addOnCompleteListener",
                &[pass(ON_COMPLETE, "listener")],
            ),
            question(BOOLEAN, "isSuccessful", &[]),
            question(OBJECT, "getResult", &[]),
        ],
        ..NAMED
    },
    Library {
        ty: MESSAGING_SERVICE,
        is: &[SERVICE],
        ..NAMED
    },
    Library {
        ty: ON_COMPLETE,
        ..NAMED
    },
];
