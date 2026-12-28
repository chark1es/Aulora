//! The app's own Java classes.

use super::{androidx::*, *};

const CONTEXT: Type = Type("android.content.Context", "Context");
const INTENT: Type = Type("android.content.Intent", "Intent");
const BACK: Type = Type(
    "android.window.OnBackInvokedCallback",
    "OnBackInvokedCallback",
);
const BACK_EVENT: Type = Type("android.window.BackEvent", "BackEvent");
const ROW: Type = Type("dev.spwnd.aulora.rustspike.RowHolder", "RowHolder");
const INSETS: Type = Type("android.view.WindowInsets", "WindowInsets");
const DEVICES: Type = Type("android.media.AudioDeviceInfo[]", "");

pub const APP: Bridge = Bridge {
    package: "dev.spwnd.aulora.rustspike",
    library: "aulora_mobile_android",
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
    Stub {
        class: "RowHolder",
        parent: HOLDER,
        interface: false,
        takes: &[pass(VIEW, "row")],
        module: "list",
        ..LISTENER
    },
    Stub {
        class: "RowAdapter",
        parent: ADAPTER,
        generics: "<RowHolder>",
        interface: false,
        methods: &[
            question(INT, "getItemCount", &[]),
            question(LONG, "getItemId", &[pass(INT, "position")]),
            question(
                ROW,
                "onCreateViewHolder",
                &[pass(GROUP, "parent"), skip(INT, "kind")],
            ),
            event(
                "onBindViewHolder",
                &[pass(ROW, "holder"), pass(INT, "position")],
            ),
            event("onViewRecycled", &[skip(ROW, "holder")]),
            event("onViewDetachedFromWindow", &[pass(ROW, "holder")]),
        ],
        module: "list",
        ..LISTENER
    },
    Stub {
        class: "ScrollListener",
        parent: ON_SCROLL,
        interface: false,
        methods: &[
            event(
                "onScrollStateChanged",
                &[skip(RECYCLER, "list"), pass(INT, "state")],
            ),
            event(
                "onScrolled",
                &[
                    skip(RECYCLER, "list"),
                    skip(INT, "across"),
                    skip(INT, "down"),
                ],
            ),
        ],
        module: "list",
        ..LISTENER
    },
    Stub {
        class: "ButtonListener",
        parent: Type("android.view.View$OnClickListener", "OnClickListener"),
        methods: &[event("onClick", &[pass(VIEW, "button")])],
        module: "controls",
        ..LISTENER
    },
    Stub {
        class: "CopyListener",
        parent: Type(
            "android.view.View$OnLongClickListener",
            "OnLongClickListener",
        ),
        methods: &[question(BOOLEAN, "onLongClick", &[pass(VIEW, "message")])],
        module: "controls",
        ..LISTENER
    },
    Stub {
        class: "SearchListener",
        parent: Type("android.text.TextWatcher", "TextWatcher"),
        methods: &[event(
            "onTextChanged",
            &[
                pass(TEXT, "text"),
                skip(INT, "start"),
                skip(INT, "before"),
                skip(INT, "count"),
            ],
        )],
        fixed: "    @Override public void beforeTextChanged(CharSequence text, int start, int count, int after) {}\n    \
                @Override public void afterTextChanged(android.text.Editable text) {}\n",
        module: "controls",
        ..LISTENER
    },
    Stub {
        class: "LayoutListener",
        parent: Type(
            "android.view.ViewTreeObserver$OnGlobalLayoutListener",
            "OnGlobalLayoutListener",
        ),
        methods: &[event("onGlobalLayout", &[])],
        module: "controls",
        ..LISTENER
    },
    // Keeps the screen clear of the system bars and the keyboard.
    Stub {
        class: "InsetsListener",
        parent: Type(
            "android.view.View$OnApplyWindowInsetsListener",
            "OnApplyWindowInsetsListener",
        ),
        methods: &[question(
            INSETS,
            "onApplyWindowInsets",
            &[skip(VIEW, "view"), pass(INSETS, "insets")],
        )],
        module: "controls",
        ..LISTENER
    },
    // Work that can't run inside the callback that wants it.
    Stub {
        class: "Later",
        parent: Type("java.lang.Runnable", "Runnable"),
        methods: &[event("run", &[])],
        module: "controls",
        ..LISTENER
    },
    Stub {
        class: "BackListener",
        parent: BACK,
        methods: &[event("onBackInvoked", &[])],
        module: "back",
        ..LISTENER
    },
    // Android 14 and later also report the gesture while it is under way.
    Stub {
        class: "BackGestureListener",
        parent: Type(
            "android.window.OnBackAnimationCallback",
            "OnBackAnimationCallback",
        ),
        also: &[BACK],
        methods: &[
            event("onBackStarted", &[skip(BACK_EVENT, "event")]),
            event("onBackProgressed", &[pass(BACK_EVENT, "event")]),
            event("onBackCancelled", &[]),
            event("onBackInvoked", &[]),
        ],
        module: "back",
        ..LISTENER
    },
    // A text field for messages and searches, never for passwords or addresses.
    // Android would otherwise send the whole screen to the autofill service whenever
    // one gets the focus. Since Android 14 that can happen even to a field that is
    // marked as unimportant for autofill, but not to one without a type.
    Stub {
        class: "ProseField",
        parent: Type("android.widget.EditText", "EditText"),
        interface: false,
        takes: &[pass(CONTEXT, "context")],
        fixed: "    @Override public int getAutofillType() { return AUTOFILL_TYPE_NONE; }\n",
        ..LISTENER
    },
    // Tells accessibility services what a row is and what its actions do.
    Stub {
        class: "Labels",
        parent: Type(
            "android.view.View$AccessibilityDelegate",
            "AccessibilityDelegate",
        ),
        interface: false,
        takes: &[skip(TEXT, "click"), skip(TEXT, "hold")],
        fixed: "    @Override public void onInitializeAccessibilityNodeInfo(android.view.View view, android.view.accessibility.AccessibilityNodeInfo info) {\n        \
                super.onInitializeAccessibilityNodeInfo(view, info);\n        \
                info.setClassName(\"android.widget.Button\");\n        \
                info.addAction(new android.view.accessibility.AccessibilityNodeInfo.AccessibilityAction(\n            \
                android.view.accessibility.AccessibilityNodeInfo.ACTION_CLICK, click));\n        \
                if (hold != null) info.addAction(new android.view.accessibility.AccessibilityNodeInfo.AccessibilityAction(\n            \
                android.view.accessibility.AccessibilityNodeInfo.ACTION_LONG_CLICK, hold));\n    \
                }\n",
        module: "controls",
        ..LISTENER
    },
];
