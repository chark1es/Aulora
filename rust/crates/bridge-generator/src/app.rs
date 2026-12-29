//! The app's activities, its audio service, its network, and what wakes it.

use super::{google::*, *};

const INTENT: Type = Type("android.content.Intent", "Intent");
const DECODER: Type = Type("android.graphics.ImageDecoder", "ImageDecoder");
const IMAGE_INFO: Type = Type("android.graphics.ImageDecoder$ImageInfo", "ImageInfo");
const IMAGE_SOURCE: Type = Type("android.graphics.ImageDecoder$Source", "");
const NETWORK: Type = Type("android.net.Network", "");
const DEVICE: Type = Type("android.media.AudioDeviceInfo", "");
const CONFIGURATION: Type = Type("android.content.res.Configuration", "");
const HOLDER: Type = Type("android.view.SurfaceHolder", "SurfaceHolder");
const DEVICES: Type = Type("android.media.AudioDeviceInfo[]", "");
const PLAYER: Type = Type("android.media.MediaPlayer", "");

pub const APP: Bridge = Bridge {
    package: "dev.spwnd.aulora",
    stubs: STUBS,
    libraries: LIBRARIES,
};

const STUBS: &[Stub] = &[
    Stub {
        class: "SpikeActivity",
        parent: Type("android.app.Activity", "Activity"),
        interface: false,
        system: true,
        methods: &[
            step("onCreate", &[pass(BUNDLE, "state")]),
            // Its notification leads back to it.
            step("onNewIntent", &[pass(INTENT, "intent")]),
            event("onBackPressed", &[]),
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
    // Android says which output it really uses.
    Stub {
        class: "OutputListener",
        parent: Type(
            "android.media.AudioManager$OnCommunicationDeviceChangedListener",
            "OnCommunicationDeviceChangedListener",
        ),
        methods: &[event(
            "onCommunicationDeviceChanged",
            &[skip(DEVICE, "device")],
        )],
        module: "service",
        ..LISTENER
    },
    // The app itself. The other activity is the trial of M7.
    Stub {
        class: "MainActivity",
        parent: Type("android.app.Activity", "Activity"),
        interface: false,
        system: true,
        methods: &[
            step("onCreate", &[pass(BUNDLE, "state")]),
            // The way back from the browser, while the app is open.
            step("onNewIntent", &[pass(INTENT, "intent")]),
            event("onBackPressed", &[]),
            step("onStart", &[]),
            step("onResume", &[]),
            // Someone goes to another app.
            step("onUserLeaveHint", &[]),
            // Before Android takes the picture for its list of open apps.
            step("onPause", &[]),
            step("onStop", &[]),
            step("onDestroy", &[]),
            // The small window over other apps came or went.
            Method {
                visibility: "public",
                ..step(
                    "onPictureInPictureModeChanged",
                    &[pass(BOOLEAN, "small"), skip(CONFIGURATION, "configuration")],
                )
            },
            // What someone picked in another app.
            step(
                "onActivityResult",
                &[
                    pass(INT, "code"),
                    pass(INT, "result"),
                    pass(INTENT, "intent"),
                ],
            ),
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
            // Nobody gets a touch that was for something else.
            guard("dispatchTouchEvent", &[pass(TOUCH, "touch")]),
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
        module: "main",
        ..LISTENER
    },
    // The network thread posts this to the main thread when something happened.
    Stub {
        class: "NetNotice",
        parent: Type("java.lang.Runnable", "Runnable"),
        methods: &[event("run", &[])],
        module: "net",
        ..LISTENER
    },
    Stub {
        class: "NetworkListener",
        parent: Type(
            "android.net.ConnectivityManager$NetworkCallback",
            "NetworkCallback",
        ),
        interface: false,
        methods: &[
            event("onAvailable", &[skip(NETWORK, "network")]),
            event("onLost", &[skip(NETWORK, "network")]),
        ],
        module: "net",
        ..LISTENER
    },
    // The audio thread posts this to the main thread when it has ended.
    Stub {
        class: "EngineNotice",
        parent: Type("java.lang.Runnable", "Runnable"),
        methods: &[event("run", &[])],
        module: "service",
        ..LISTENER
    },
    // A picture of a message is read in the size that it is shown in.
    Stub {
        class: "PictureListener",
        parent: Type(
            "android.graphics.ImageDecoder$OnHeaderDecodedListener",
            "OnHeaderDecodedListener",
        ),
        methods: &[event(
            "onHeaderDecoded",
            &[
                pass(DECODER, "decoder"),
                pass(IMAGE_INFO, "info"),
                skip(IMAGE_SOURCE, "source"),
            ],
        )],
        module: "pictures",
        ..LISTENER
    },
    // A window into which the pictures of others in a call are drawn. Instead of a session it has
    // the number of the tile, and instead of a screen that of its view.
    Stub {
        class: "WindowListener",
        parent: Type(
            "android.view.SurfaceHolder$Callback",
            "SurfaceHolderCallback",
        ),
        methods: &[
            event("surfaceCreated", &[pass(HOLDER, "holder")]),
            event("surfaceDestroyed", &[skip(HOLDER, "holder")]),
        ],
        fixed: "    @Override public void surfaceChanged(android.view.SurfaceHolder holder, int format, int width, int height) {}\n",
        module: "windows",
        ..LISTENER
    },
    // Android's player asks for a film or a sound, whose parts can still be on their way. In
    // threads of its own. Instead of a session it has the number of the file.
    Stub {
        class: "FileSource",
        parent: Type("android.media.MediaDataSource", "MediaDataSource"),
        interface: false,
        methods: &[
            question(LONG, "getSize", &[]),
            question(
                INT,
                "readAt",
                &[
                    pass(LONG, "position"),
                    pass(Type("byte[]", "jbyte[]"), "buffer"),
                    pass(INT, "offset"),
                    pass(INT, "size"),
                ],
            ),
            event("close", &[]),
        ],
        module: "play",
        ..LISTENER
    },
    // The captions of a film. The same number.
    Stub {
        class: "CaptionListener",
        parent: Type(
            "android.media.MediaPlayer$OnTimedTextListener",
            "OnTimedTextListener",
        ),
        methods: &[event(
            "onTimedText",
            &[
                skip(PLAYER, "player"),
                pass(Type("android.media.TimedText", "TimedText"), "text"),
            ],
        )],
        module: "play",
        ..LISTENER
    },
    // Android has ended a recording of the screen. Instead of a session it has the number of that.
    Stub {
        class: "ScreenListener",
        parent: Type(
            "android.media.projection.MediaProjection$Callback",
            "MediaProjectionCallback",
        ),
        interface: false,
        methods: &[event("onStop", &[])],
        module: "windows",
        ..LISTENER
    },
    // Google wakes the app with this. It runs beside the main thread.
    Stub {
        class: "PushService",
        parent: MESSAGING_SERVICE,
        interface: false,
        system: true,
        methods: &[
            event("onMessageReceived", &[pass(MESSAGE, "message")]),
            event(
                "onNewToken",
                &[pass(Type("java.lang.String", "JString"), "token")],
            ),
        ],
        module: "push",
        ..LISTENER
    },
    // Where Google finds this phone.
    Stub {
        class: "TokenListener",
        parent: ON_COMPLETE,
        methods: &[event("onComplete", &[pass(TASK, "task")])],
        module: "push",
        ..LISTENER
    },
    // The button of a notice that opens no window.
    Stub {
        class: "NoticeReceiver",
        parent: Type("android.content.BroadcastReceiver", "BroadcastReceiver"),
        interface: false,
        system: true,
        methods: &[event(
            "onReceive",
            &[
                pass(Type("android.content.Context", "Context"), "context"),
                pass(INTENT, "intent"),
            ],
        )],
        module: "push",
        ..LISTENER
    },
    // What another app says that wakes this one in place of Google.
    Stub {
        class: "UnifiedReceiver",
        parent: Type("android.content.BroadcastReceiver", "BroadcastReceiver"),
        interface: false,
        system: true,
        methods: &[event(
            "onReceive",
            &[
                pass(Type("android.content.Context", "Context"), "context"),
                pass(INTENT, "intent"),
            ],
        )],
        module: "unified",
        ..LISTENER
    },
    // That app holds on to it for a moment, so that Android lets this one work.
    Stub {
        class: "WakeService",
        parent: Type("android.app.Service", "Service"),
        interface: false,
        fixed: "    @Override public android.os.IBinder onBind(android.content.Intent intent) { return new android.os.Binder(); }\n",
        ..LISTENER
    },
];
