//! The device tests' Java classes. Their APK runs in its own process and drives
//! the app from outside, so the app that is tested is the one that ships.

use super::*;

pub const DEVICE: Bridge = Bridge {
    package: "dev.spwnd.aulora.device",
    stubs: STUBS,
    libraries: &[],
};

const INSETS: Type = Type(
    "android.inputmethodservice.InputMethodService$Insets",
    "KeyboardInsets",
);

const STUBS: &[Stub] = &[
    Stub {
        class: "DeviceTests",
        parent: Type("android.app.Instrumentation", "Instrumentation"),
        interface: false,
        system: true,
        methods: &[
            Method {
                inherits: true,
                ..event("onCreate", &[pass(BUNDLE, "arguments")])
            },
            Method {
                inherits: true,
                ..event("onStart", &[])
            },
        ],
        module: "tests",
        ..LISTENER
    },
    // Leaks on purpose, so that the check for leaks can show that it finds one.
    Stub {
        class: "LeakyActivity",
        parent: Type("android.app.Activity", "Activity"),
        interface: false,
        system: true,
        methods: &[step("onCreate", &[pass(BUNDLE, "state")])],
        module: "leaky",
        ..LISTENER
    },
    // A keyboard that types what the tests say, through Android's own input
    // connection to the app.
    Stub {
        class: "ScriptedKeyboard",
        parent: Type(
            "android.inputmethodservice.InputMethodService",
            "InputMethodService",
        ),
        interface: false,
        system: true,
        methods: &[
            question(VIEW, "onCreateInputView", &[]),
            Method {
                inherits: true,
                ..event("onComputeInsets", &[pass(INSETS, "insets")])
            },
            Method {
                inherits: true,
                ..event("onDestroy", &[])
            },
        ],
        fixed: "    @Override public boolean onEvaluateFullscreenMode() { return false; }\n",
        module: "keyboard",
        ..LISTENER
    },
    // Stands in for an app that wakes others on phones without Google's services.
    Stub {
        class: "Distributor",
        parent: Type("android.content.BroadcastReceiver", "BroadcastReceiver"),
        interface: false,
        system: true,
        methods: &[event(
            "onReceive",
            &[
                pass(Type("android.content.Context", "Context"), "context"),
                pass(Type("android.content.Intent", "Intent"), "intent"),
            ],
        )],
        module: "distributor",
        ..LISTENER
    },
    // The one picture that this keyboard has. Nobody may read it before the keyboard says so.
    Stub {
        class: "KeyboardPicture",
        parent: Type("android.content.ContentProvider", "ContentProvider"),
        interface: false,
        system: true,
        fixed: "    @Override public boolean onCreate() { return true; }\n    \
                @Override public String getType(android.net.Uri from) { return \"image/jpeg\"; }\n    \
                @Override public android.database.Cursor query(android.net.Uri from, String[] columns, String which, String[] values, String order) {\n        \
                android.database.MatrixCursor answer = new android.database.MatrixCursor(new String[] {\"_display_name\"});\n        \
                answer.addRow(new Object[] {from.getLastPathSegment()});\n        \
                return answer;\n    \
                }\n    \
                @Override public android.os.ParcelFileDescriptor openFile(android.net.Uri from, String mode) throws java.io.FileNotFoundException {\n        \
                java.io.File picture = new java.io.File(getContext().getCacheDir(), \"picture\");\n        \
                return android.os.ParcelFileDescriptor.open(picture, android.os.ParcelFileDescriptor.MODE_READ_ONLY);\n    \
                }\n    \
                @Override public android.net.Uri insert(android.net.Uri into, android.content.ContentValues values) { return null; }\n    \
                @Override public int delete(android.net.Uri at, String which, String[] values) { return 0; }\n    \
                @Override public int update(android.net.Uri at, android.content.ContentValues to, String which, String[] values) { return 0; }\n",
        ..LISTENER
    },
];
