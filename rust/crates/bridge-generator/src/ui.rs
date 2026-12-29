//! What `aulora-ui-android` needs to build screens: a list, listeners and fields.

use super::{androidx::*, *};

const CONTEXT: Type = Type("android.content.Context", "Context");
const BACK: Type = Type(
    "android.window.OnBackInvokedCallback",
    "OnBackInvokedCallback",
);
const BACK_EVENT: Type = Type("android.window.BackEvent", "BackEvent");
const ROW: Type = Type("dev.spwnd.aulora.ui.RowHolder", "RowHolder");
const INSETS: Type = Type("android.view.WindowInsets", "WindowInsets");
const CLIP: Type = Type("android.content.ClipData", "ClipData");
const OBJECT: Type = Type("java.lang.Object", "JObject");

pub const UI: Bridge = Bridge {
    package: "dev.spwnd.aulora.ui",
    stubs: STUBS,
    libraries: LIBRARIES,
};

const STUBS: &[Stub] = &[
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
    // Sees every touch before the rows do. Once it says yes, the rows get nothing more of it, and
    // the rest comes here.
    Stub {
        class: "SwipeListener",
        parent: ON_TOUCH,
        methods: &[
            question(
                BOOLEAN,
                "onInterceptTouchEvent",
                &[skip(RECYCLER, "list"), pass(TOUCH, "touch")],
            ),
            event(
                "onTouchEvent",
                &[skip(RECYCLER, "list"), pass(TOUCH, "touch")],
            ),
        ],
        fixed: "    @Override public void onRequestDisallowInterceptTouchEvent(boolean disallow) {}\n",
        module: "list",
        ..LISTENER
    },
    // A page with fields. It sees every touch before what is on it does, and says when it has
    // scrolled. The wheel of a mouse comes as another kind of event.
    Stub {
        class: "PageScroll",
        parent: Type("android.widget.ScrollView", "ScrollView"),
        interface: false,
        takes: &[pass(CONTEXT, "context")],
        methods: &[
            watch(BOOLEAN, "dispatchTouchEvent", &[pass(TOUCH, "touch")]),
            watch(BOOLEAN, "onGenericMotionEvent", &[pass(TOUCH, "touch")]),
            step(
                "onScrollChanged",
                &[
                    skip(INT, "left"),
                    pass(INT, "top"),
                    skip(INT, "oldLeft"),
                    pass(INT, "oldTop"),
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
    // The field for a message, which has no autofill either. It also takes files: a picture of
    // the keyboard, and what somebody pastes or drops. Rust says no to what is words, and then
    // Android does with it as always. Whoever lends a file does so for as long as the object is
    // there that came with it.
    Stub {
        class: "MessageField",
        parent: Type("android.widget.EditText", "EditText"),
        interface: false,
        takes: &[pass(CONTEXT, "context")],
        methods: &[ask(
            BOOLEAN,
            "handed",
            &[pass(CLIP, "clip"), pass(OBJECT, "leave")],
        )],
        fixed: "    @Override public int getAutofillType() { return AUTOFILL_TYPE_NONE; }\n    \
                @Override public android.view.inputmethod.InputConnection onCreateInputConnection(android.view.inputmethod.EditorInfo info) {\n        \
                android.view.inputmethod.InputConnection typing = super.onCreateInputConnection(info);\n        \
                if (typing == null) return null;\n        \
                info.contentMimeTypes = new String[] {\"image/*\"};\n        \
                return new android.view.inputmethod.InputConnectionWrapper(typing, false) {\n            \
                @Override public boolean commitContent(android.view.inputmethod.InputContentInfo picture, int flags, android.os.Bundle more) {\n                \
                try {\n                    \
                if ((flags & INPUT_CONTENT_GRANT_READ_URI_PERMISSION) != 0) picture.requestPermission();\n                \
                } catch (RuntimeException refused) {\n                    \
                return false;\n                \
                }\n                \
                return hand(android.content.ClipData.newRawUri(\"\", picture.getContentUri()), picture);\n            \
                }\n        \
                };\n    \
                }\n    \
                @Override public boolean onTextContextMenuItem(int item) {\n        \
                if (item == android.R.id.paste || item == android.R.id.pasteAsPlainText) {\n            \
                android.content.ClipboardManager board = getContext().getSystemService(android.content.ClipboardManager.class);\n            \
                if (board != null && hand(board.getPrimaryClip(), null)) return true;\n        \
                }\n        \
                return super.onTextContextMenuItem(item);\n    \
                }\n    \
                @Override public boolean onDragEvent(android.view.DragEvent event) {\n        \
                if (event.getAction() == android.view.DragEvent.ACTION_DROP) {\n            \
                Object leave = null;\n            \
                if (getContext() instanceof android.app.Activity) leave = ((android.app.Activity) getContext()).requestDragAndDropPermissions(event);\n            \
                if (hand(event.getClipData(), leave)) return true;\n        \
                }\n        \
                return super.onDragEvent(event);\n    \
                }\n    \
                boolean hand(android.content.ClipData clip, Object leave) {\n        \
                return clip != null && nativeHanded(session, screen, clip, leave);\n    \
                }\n",
        module: "controls",
        ..LISTENER
    },
    // Android's own way to follow a link has the text take every touch, and then nothing of
    // the row around it can be tapped. This takes only those on a link, which opens in the
    // browser. A screen reader finds the links in the list of what to do with a message. A touch
    // with a mark from `callbacks::list` is for the row, because that has just moved.
    Stub {
        class: "MessageText",
        parent: Type("android.widget.TextView", "TextView"),
        interface: false,
        takes: &[pass(CONTEXT, "context")],
        fixed: "    @Override public boolean onTouchEvent(android.view.MotionEvent event) {\n        \
                if ((event.getEdgeFlags() & 0x40000000) != 0) return false;\n        \
                int action = event.getActionMasked();\n        \
                android.text.Layout layout = getLayout();\n        \
                if (!(getText() instanceof android.text.Spanned) || layout == null) return false;\n        \
                if (action != android.view.MotionEvent.ACTION_DOWN && action != android.view.MotionEvent.ACTION_UP) return false;\n        \
                float x = event.getX() - getTotalPaddingLeft() + getScrollX();\n        \
                float y = event.getY() - getTotalPaddingTop() + getScrollY();\n        \
                int line = layout.getLineForVertical((int) y);\n        \
                if (x < layout.getLineLeft(line) || x > layout.getLineRight(line)) return false;\n        \
                int at = layout.getOffsetForHorizontal(line, x);\n        \
                android.text.style.URLSpan[] links = ((android.text.Spanned) getText()).getSpans(at, at, android.text.style.URLSpan.class);\n        \
                if (links.length == 0) return false;\n        \
                if (action == android.view.MotionEvent.ACTION_UP) links[0].onClick(this);\n        \
                return true;\n    \
                }\n",
        ..LISTENER
    },
    // Tells accessibility services what a row is and what its actions do. `checked` is -1 for
    // what can't be checked.
    Stub {
        class: "Labels",
        parent: Type(
            "android.view.View$AccessibilityDelegate",
            "AccessibilityDelegate",
        ),
        interface: false,
        takes: &[
            skip(TEXT, "kind"),
            skip(INT, "checked"),
            skip(TEXT, "click"),
            skip(TEXT, "hold"),
        ],
        fixed: "    @Override public void onInitializeAccessibilityNodeInfo(android.view.View view, android.view.accessibility.AccessibilityNodeInfo info) {\n        \
                super.onInitializeAccessibilityNodeInfo(view, info);\n        \
                info.setClassName(kind);\n        \
                info.setCheckable(checked >= 0);\n        \
                info.setChecked(checked > 0);\n        \
                if (click != null) info.addAction(new android.view.accessibility.AccessibilityNodeInfo.AccessibilityAction(\n            \
                android.view.accessibility.AccessibilityNodeInfo.ACTION_CLICK, click));\n        \
                if (hold != null) info.addAction(new android.view.accessibility.AccessibilityNodeInfo.AccessibilityAction(\n            \
                android.view.accessibility.AccessibilityNodeInfo.ACTION_LONG_CLICK, hold));\n    \
                }\n",
        module: "controls",
        ..LISTENER
    },
];
