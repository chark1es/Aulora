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
];
