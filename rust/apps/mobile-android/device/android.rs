//! Bindings for the classes that only the tests use.

use std::sync::OnceLock;

use crate::callbacks;

/// Android's API level, from [`BuildVersion`]. The first thing that `Phone` does is to set
/// it, because bindings ask for it while they are being set up.
pub static LEVEL: OnceLock<u32> = OnceLock::new();

/// Whether this Android is at least that new.
pub fn since(api: u32) -> bool {
    LEVEL.get().is_some_and(|level| *level >= api)
}

macro_rules! bind {
    ($rust:ident => $java:literal, $($rest:tt)*) => {
        jni::bind_java_type! {
            pub $rust => $java,
            type_map = {
                AccessibilityAction => "android.view.accessibility.AccessibilityNodeInfo$AccessibilityAction",
                AccessibilityNodeInfo => "android.view.accessibility.AccessibilityNodeInfo",
                AccessibilityServiceInfo => "android.accessibilityservice.AccessibilityServiceInfo",
                AudioAttributes => "android.media.AudioAttributes",
                AudioFocusRequest => "android.media.AudioFocusRequest",
                AudioFocusRequestBuilder => "android.media.AudioFocusRequest$Builder",
                Bitmap => "android.graphics.Bitmap",
                Bundle => "android.os.Bundle",
                ComponentName => "android.content.ComponentName",
                CollectionInfo => "android.view.accessibility.AccessibilityNodeInfo$CollectionInfo",
                CollectionItemInfo => "android.view.accessibility.AccessibilityNodeInfo$CollectionItemInfo",
                ClipDescription => "android.content.ClipDescription",
                Context => "android.content.Context",
                DisplayMetrics => "android.util.DisplayMetrics",
                EditorInfo => "android.view.inputmethod.EditorInfo",
                InputConnection => "android.view.inputmethod.InputConnection",
                InputContentInfo => "android.view.inputmethod.InputContentInfo",
                InputEvent => "android.view.InputEvent",
                Intent => "android.content.Intent",
                LayoutParams => "android.view.ViewGroup$LayoutParams",
                MotionEvent => "android.view.MotionEvent",
                PackageManager => "android.content.pm.PackageManager",
                ParcelFileDescriptor => "android.os.ParcelFileDescriptor",
                Parcelable => "android.os.Parcelable",
                PointerCoords => "android.view.MotionEvent$PointerCoords",
                PointerProperties => "android.view.MotionEvent$PointerProperties",
                Rect => "android.graphics.Rect",
                Region => "android.graphics.Region",
                Resources => "android.content.res.Resources",
                UiAutomation => "android.app.UiAutomation",
                Uri => "android.net.Uri",
                View => "android.view.View",
                ViewGroup => "android.view.ViewGroup",
            },
            $($rest)*
        }
    };
}

bind! { BuildVersion => "android.os.Build$VERSION",
    fields { static level { sig = jint, name = "SDK_INT", get = level } },
}
bind! { Context => "android.content.Context",
    methods {
        fn get_package_manager() -> PackageManager,
        fn get_resources() -> Resources,
        fn get_system_service(name: JString) -> JObject,
        fn send_broadcast(intent: Intent),
    },
}
bind! { PackageManager => "android.content.pm.PackageManager",
    methods {
        fn set_component_enabled_setting(part: ComponentName, state: jint, flags: jint),
    },
}
bind! { ComponentName => "android.content.ComponentName",
    constructors { fn new(package: JString, class: JString) },
}
bind! { Parcelable => "android.os.Parcelable", }
bind! { PendingIntent => "android.app.PendingIntent",
    is_instance_of = { Parcelable },
    methods { fn get_creator_package() -> JString },
}
bind! { Intent => "android.content.Intent",
    is_instance_of = { Parcelable },
    constructors { fn new() },
    methods {
        fn get_action() -> JString,
        fn get_parcelable_extra(name: JString) -> Parcelable,
        fn get_string_extra(name: JString) -> JString,
        fn put_bytes {
            sig = (name: JString, value: jbyte[]) -> Intent,
            name = "putExtra",
        },
        fn put_text {
            sig = (name: JString, value: JString) -> Intent,
            name = "putExtra",
        },
        fn set_action(action: JString) -> Intent,
        fn set_package(package: JString) -> Intent,
    },
}
bind! { BroadcastReceiver => "android.content.BroadcastReceiver",
    methods {
        #[jni(requires = since(34))]
        fn get_sent_from_package() -> JString,
    },
}
bind! { Activity => "android.app.Activity",
    is_instance_of = { Context },
}
bind! { Resources => "android.content.res.Resources",
    methods { fn get_display_metrics() -> DisplayMetrics },
}
bind! { DisplayMetrics => "android.util.DisplayMetrics",
    fields { density: jfloat, width_pixels: jint, height_pixels: jint },
}
bind! { Bundle => "android.os.Bundle",
    constructors { fn new() },
    methods {
        fn get_string(key: JString) -> JString,
        fn put_char_sequence(key: JString, value: JCharSequence),
        fn put_int(key: JString, value: jint),
        fn put_string(key: JString, value: JString),
    },
}
bind! { Instrumentation => "android.app.Instrumentation",
    methods {
        fn finish(code: jint, results: Bundle),
        fn get_context() -> Context,
        fn get_ui_automation() -> UiAutomation,
        fn send_status(code: jint, results: Bundle),
        fn start(),
    },
}
bind! { UiAutomation => "android.app.UiAutomation",
    methods {
        fn execute_shell_command(command: JString) -> ParcelFileDescriptor,
        fn get_service_info() -> AccessibilityServiceInfo,
        fn get_windows() -> JList,
        fn inject_input_event(event: InputEvent, waits: jboolean) -> jboolean,
        fn set_rotation(rotation: jint) -> jboolean,
        fn set_service_info(info: AccessibilityServiceInfo),
        fn take_screenshot() -> Bitmap,
    },
}
bind! { InputEvent => "android.view.InputEvent", }
bind! { MotionEvent => "android.view.MotionEvent",
    is_instance_of = { InputEvent },
    methods {
        #[allow(clippy::too_many_arguments, reason = "Android decides how many there are")]
        static fn obtain(
            down_time: jlong,
            event_time: jlong,
            action: jint,
            count: jint,
            fingers: PointerProperties[],
            places: PointerCoords[],
            meta: jint,
            buttons: jint,
            precision_x: jfloat,
            precision_y: jfloat,
            device: jint,
            edges: jint,
            source: jint,
            flags: jint,
        ) -> MotionEvent,
    },
}
bind! { PointerProperties => "android.view.MotionEvent$PointerProperties",
    constructors { fn new() },
    fields { id: jint, tool_type: jint },
}
bind! { PointerCoords => "android.view.MotionEvent$PointerCoords",
    constructors { fn new() },
    fields { x: jfloat, y: jfloat, pressure: jfloat, size: jfloat },
}
bind! { SystemClock => "android.os.SystemClock",
    methods { static fn uptime_millis() -> jlong },
}
bind! { AccessibilityServiceInfo => "android.accessibilityservice.AccessibilityServiceInfo",
    fields { flags: jint },
}
bind! { AccessibilityWindowInfo => "android.view.accessibility.AccessibilityWindowInfo",
    methods {
        fn get_bounds_in_screen(bounds: Rect),
        fn get_root() -> AccessibilityNodeInfo,
        fn get_type() -> jint,
    },
}
bind! { AccessibilityNodeInfo => "android.view.accessibility.AccessibilityNodeInfo",
    methods {
        fn get_action_list() -> JList,
        fn get_bounds_in_screen(bounds: Rect),
        fn get_child(index: jint) -> AccessibilityNodeInfo,
        fn get_child_count() -> jint,
        fn get_class_name() -> JCharSequence,
        fn get_collection_info() -> CollectionInfo,
        fn get_collection_item_info() -> CollectionItemInfo,
        fn get_content_description() -> JCharSequence,
        fn get_hint_text() -> JCharSequence,
        fn get_package_name() -> JCharSequence,
        #[jni(requires = since(30))]
        fn get_state_description() -> JCharSequence,
        fn get_text() -> JCharSequence,
        fn get_view_id_resource_name() -> JString,
        fn is_clickable() -> jboolean,
        fn is_editable() -> jboolean,
        fn is_enabled() -> jboolean,
        fn is_focusable() -> jboolean,
        fn is_focused() -> jboolean,
        fn is_heading() -> jboolean,
        fn is_long_clickable() -> jboolean,
        fn is_showing_hint_text() -> jboolean,
        fn is_visible_to_user() -> jboolean,
        fn perform_action(action: jint, arguments: Bundle) -> jboolean,
        fn refresh() -> jboolean,
    },
}
bind! { AccessibilityAction => "android.view.accessibility.AccessibilityNodeInfo$AccessibilityAction",
    methods {
        fn get_id() -> jint,
        fn get_label() -> JCharSequence,
    },
}
bind! { CollectionInfo => "android.view.accessibility.AccessibilityNodeInfo$CollectionInfo",
    methods { fn get_row_count() -> jint },
}
bind! { CollectionItemInfo => "android.view.accessibility.AccessibilityNodeInfo$CollectionItemInfo",
    methods { fn get_row_index() -> jint },
}
bind! { Rect => "android.graphics.Rect",
    constructors { fn new() },
    fields { left: jint, top: jint, right: jint, bottom: jint },
}
bind! { Bitmap => "android.graphics.Bitmap",
    methods {
        fn get_height() -> jint,
        fn get_pixel(x: jint, y: jint) -> jint,
        fn get_width() -> jint,
    },
}
bind! { ParcelFileDescriptor => "android.os.ParcelFileDescriptor",
    methods { fn detach_fd() -> jint },
}

bind! { View => "android.view.View",
    methods {
        fn set_background_color(color: jint),
        fn set_minimum_height(height: jint),
    },
}
bind! { ViewGroup => "android.view.ViewGroup",
    is_instance_of = { View },
    methods { fn add_view(child: View, layout: LayoutParams) },
}
bind! { LayoutParams => "android.view.ViewGroup$LayoutParams", }
bind! { LinearLayoutParams => "android.widget.LinearLayout$LayoutParams",
    is_instance_of = { LayoutParams },
    constructors { fn new(width: jint, height: jint) },
}
bind! { LinearLayout => "android.widget.LinearLayout",
    is_instance_of = { ViewGroup, View },
    constructors { fn new(context: Context) },
    methods { fn set_gravity(gravity: jint) },
}
bind! { TextView => "android.widget.TextView",
    is_instance_of = { View },
    constructors { fn new(context: Context) },
    methods {
        fn set_gravity(gravity: jint),
        fn set_text(text: JCharSequence),
        fn set_text_color(color: jint),
    },
}
bind! { Region => "android.graphics.Region",
    methods { fn set(left: jint, top: jint, right: jint, bottom: jint) -> jboolean },
}
bind! { KeyboardInsets => "android.inputmethodservice.InputMethodService$Insets",
    fields {
        content_top_insets: jint,
        touchable_insets: jint,
        touchable_region: Region,
        visible_top_insets: jint,
    },
}
bind! { EditorInfo => "android.view.inputmethod.EditorInfo",
    fields { content_mime_types: JString[], input_type: jint, package_name: JString },
}
bind! { ContentProvider => "android.content.ContentProvider", }
bind! { Uri => "android.net.Uri",
    methods { static fn parse(text: JString) -> Uri },
}
bind! { ClipDescription => "android.content.ClipDescription",
    constructors { fn new(label: JCharSequence, kinds: JString[]) },
}
bind! { InputContentInfo => "android.view.inputmethod.InputContentInfo",
    constructors { fn new(address: Uri, about: ClipDescription) },
}
bind! { InputMethodService => "android.inputmethodservice.InputMethodService",
    is_instance_of = { Context },
    methods {
        fn get_current_input_connection() -> InputConnection,
        fn get_current_input_editor_info() -> EditorInfo,
    },
}
bind! { InputConnection => "android.view.inputmethod.InputConnection",
    methods {
        fn commit_content(what: InputContentInfo, flags: jint, more: Bundle) -> jboolean,
        fn commit_text(text: JCharSequence, cursor: jint) -> jboolean,
        fn finish_composing_text() -> jboolean,
        fn get_text_before_cursor(units: jint, flags: jint) -> JCharSequence,
        fn set_composing_region(start: jint, end: jint) -> jboolean,
        fn set_composing_text(text: JCharSequence, cursor: jint) -> jboolean,
        fn set_selection(start: jint, end: jint) -> jboolean,
    },
}

bind! { AudioAttributes => "android.media.AudioAttributes", }
bind! { AudioFocusRequest => "android.media.AudioFocusRequest", }
bind! { AudioFocusRequestBuilder => "android.media.AudioFocusRequest$Builder",
    constructors { fn new(gain: jint) },
    methods { fn build() -> AudioFocusRequest },
}
bind! { AudioManager => "android.media.AudioManager",
    methods {
        fn abandon_audio_focus_request(request: AudioFocusRequest) -> jint,
        fn request_audio_focus(request: AudioFocusRequest) -> jint,
    },
}

include!(concat!(env!("OUT_DIR"), "/device.rs"));
