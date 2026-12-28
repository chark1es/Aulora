//! The app's activity and its audio service.

use super::*;

const INTENT: Type = Type("android.content.Intent", "Intent");
const DEVICES: Type = Type("android.media.AudioDeviceInfo[]", "");

pub const APP: Bridge = Bridge {
    package: "dev.spwnd.aulora.rustspike",
    stubs: STUBS,
    libraries: &[],
};

const STUBS: &[Stub] = &[
    Stub {
        class: "SpikeActivity",
        parent: Type("android.app.Activity", "Activity"),
        interface: false,
        system: true,
        methods: &[
            step("onCreate", &[pass(BUNDLE, "state")]),
            step("onPause", &[]),
            step("onStop", &[]),
            step("onSaveInstanceState", &[pass(BUNDLE, "state")]),
            step("onDestroy", &[]),
            Method {
                visibility: "public",
                ..step(
                    "onRequestPermissionsResult",
                    &[
                        pass(INT, "code"),
                        pass(Type("java.lang.String[]", "JString[]"), "permissions"),
                        pass(Type("int[]", "jint[]"), "results"),
                    ],
                )
            },
            // `adb shell dumpsys activity` calls this. The device tests read it.
            event(
                "dump",
                &[
                    skip(Type("java.lang.String", ""), "prefix"),
                    skip(Type("java.io.FileDescriptor", ""), "file"),
                    pass(Type("java.io.PrintWriter", "PrintWriter"), "writer"),
                    skip(Type("java.lang.String[]", ""), "arguments"),
                ],
            ),
        ],
        module: "activity",
        ..LISTENER
    },
    Stub {
        class: "VoiceService",
        parent: Type("android.app.Service", "Service"),
        interface: false,
        system: true,
        methods: &[
            question(
                INT,
                "onStartCommand",
                &[
                    pass(INTENT, "intent"),
                    skip(INT, "flags"),
                    skip(INT, "start"),
                ],
            ),
            Method {
                visibility: "public",
                ..step("onDestroy", &[])
            },
        ],
        fixed: "    @Override public android.os.IBinder onBind(android.content.Intent intent) { return null; }\n",
        module: "service",
        ..LISTENER
    },
    Stub {
        class: "AudioFocusListener",
        parent: Type(
            "android.media.AudioManager$OnAudioFocusChangeListener",
            "OnAudioFocusChangeListener",
        ),
        methods: &[event("onAudioFocusChange", &[pass(INT, "change")])],
        module: "service",
        ..LISTENER
    },
    Stub {
        class: "AudioRouteListener",
        parent: Type("android.media.AudioDeviceCallback", "AudioDeviceCallback"),
        interface: false,
        methods: &[
            event("onAudioDevicesAdded", &[skip(DEVICES, "added")]),
            event("onAudioDevicesRemoved", &[skip(DEVICES, "removed")]),
        ],
        module: "service",
        ..LISTENER
    },
    // The audio thread posts this to the main thread when it can't go on.
    Stub {
        class: "EngineNotice",
        parent: Type("java.lang.Runnable", "Runnable"),
        methods: &[event("run", &[])],
        module: "service",
        ..LISTENER
    },
];
