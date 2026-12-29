//! The activity, its window, storage and intents.

use super::*;

bind! { Context => "android.content.Context",
    methods {
        fn check_self_permission(permission: JString) -> jint,
        fn get_application_context() -> Context,
        fn get_assets() -> AssetManager,
        fn get_cache_dir() -> File,
        fn get_content_resolver() -> ContentResolver,
        fn get_main_executor() -> Executor,
        fn get_no_backup_files_dir() -> File,
        fn get_package_manager() -> PackageManager,
        fn get_package_name() -> JString,
        fn get_resources() -> Resources,
        fn get_system_service(name: JString) -> JObject,
        fn send_broadcast(intent: Intent),
        #[jni(requires = since(34))]
        fn send_broadcast_with {
            sig = (intent: Intent, permission: JString, options: Bundle),
            name = "sendBroadcast",
        },
        fn start_activity(intent: Intent),
        fn start_foreground_service(intent: Intent) -> ComponentName,
        fn start_service(intent: Intent) -> ComponentName,
    },
}

// What other apps there are, as far as the manifest says that this one has to know.
bind! { PackageManager => "android.content.pm.PackageManager",
    methods {
        fn get_application_info(package: JString, flags: jint) -> ApplicationInfo,
        fn query_broadcast_receivers(intent: Intent, flags: jint) -> JList,
    },
}
bind! { ApplicationInfo => "android.content.pm.ApplicationInfo",
    fields { enabled: jboolean },
}
bind! { ResolveInfo => "android.content.pm.ResolveInfo",
    methods { fn load_label(packages: PackageManager) -> JCharSequence },
    fields { activity_info: ActivityInfo },
}
bind! { ActivityInfo => "android.content.pm.ActivityInfo",
    fields { package_name: JString },
}

bind! { Executor => "java.util.concurrent.Executor", }

bind! { ComponentName => "android.content.ComponentName", }

bind! { Parcelable => "android.os.Parcelable", }

bind! { Intent => "android.content.Intent",
    is_instance_of = { Parcelable },
    constructors { fn new() },
    methods {
        fn add_category(category: JString) -> Intent,
        fn add_flags(flags: jint) -> Intent,
        static fn create_chooser(target: Intent, title: JCharSequence) -> Intent,
        fn get_action() -> JString,
        fn get_clip_data() -> ClipData,
        fn get_data() -> Uri,
        fn get_byte_array_extra(name: JString) -> jbyte[],
        fn get_char_sequence_extra(name: JString) -> JCharSequence,
        fn get_data_string() -> JString,
        fn get_flags() -> jint,
        fn get_int_extra(name: JString, missing: jint) -> jint,
        fn put_flag {
            sig = (name: JString, value: jboolean) -> Intent,
            name = "putExtra",
        },
        fn put_item {
            sig = (name: JString, value: Parcelable) -> Intent,
            name = "putExtra",
        },
        fn put_text {
            sig = (name: JString, value: JString) -> Intent,
            name = "putExtra",
        },
        fn put_items {
            sig = (name: JString, value: Parcelable[]) -> Intent,
            name = "putExtra",
        },
        fn set_action(action: JString) -> Intent,
        fn set_clip_data(clip: ClipData),
        fn set_class_name(package: Context, class: JString) -> Intent,
        fn set_data(address: Uri) -> Intent,
        fn set_data_and_type(address: Uri, mime: JString) -> Intent,
        fn set_package(package: JString) -> Intent,
        fn set_type(mime: JString) -> Intent,
    },
}

bind! { Uri => "android.net.Uri",
    is_instance_of = { Parcelable },
    methods {
        fn get_authority() -> JString,
        fn get_scheme() -> JString,
        static fn parse(text: JString) -> Uri,
    },
}

bind! { ContentResolver => "android.content.ContentResolver",
    methods {
        fn delete(at: Uri, which: JString, values: JString[]) -> jint,
        fn get_type(at: Uri) -> JString,
        fn insert(into: Uri, values: ContentValues) -> Uri,
        fn open_file_descriptor(at: Uri, mode: JString) -> ParcelFileDescriptor,
        fn query(
            at: Uri,
            columns: JString[],
            which: JString,
            values: JString[],
            order: JString,
        ) -> Cursor,
        fn update(at: Uri, to: ContentValues, which: JString, values: JString[]) -> jint,
    },
}

bind! { ContentValues => "android.content.ContentValues",
    constructors { fn new() },
    methods { fn put(name: JString, value: JString) },
}

bind! { Cursor => "android.database.Cursor",
    methods {
        fn close(),
        fn get_column_index(name: JString) -> jint,
        fn get_long(column: jint) -> jlong,
        fn get_string(column: jint) -> JString,
        fn is_null_at { sig = (column: jint) -> jboolean, name = "isNull" },
        fn move_to_first() -> jboolean,
    },
}

bind! { ParcelFileDescriptor => "android.os.ParcelFileDescriptor",
    methods { fn detach_fd() -> jint },
}

bind! { ClipData => "android.content.ClipData",
    methods {
        fn get_description() -> ClipDescription,
        fn get_item_at(place: jint) -> ClipDataItem,
        fn get_item_count() -> jint,
        static fn new_raw_uri(label: JCharSequence, address: Uri) -> ClipData,
        static fn new_plain_text(label: JCharSequence, text: JCharSequence) -> ClipData,
    },
}

bind! { ClipDataItem => "android.content.ClipData$Item",
    methods {
        fn get_text() -> JCharSequence,
        fn get_uri() -> Uri,
    },
}

bind! { ClipDescription => "android.content.ClipDescription",
    methods { fn set_extras(extras: PersistableBundle) },
}

bind! { PersistableBundle => "android.os.PersistableBundle",
    constructors { fn new() },
    methods { fn put_boolean(key: JString, value: jboolean) },
}

bind! { ClipboardManager => "android.content.ClipboardManager",
    methods { fn set_primary_clip(clip: ClipData) },
}

bind! { Activity => "android.app.Activity",
    is_instance_of = { Context },
    methods {
        fn add_content_view(view: View, layout: LayoutParams),
        fn enter_picture_in_picture_mode(how: PictureInPictureParams) -> jboolean,
        fn find_view_by_id(id: jint) -> View,
        fn finish(),
        fn get_intent() -> Intent,
        #[jni(requires = since(33))]
        fn get_on_back_invoked_dispatcher() -> OnBackInvokedDispatcher,
        fn get_window() -> Window,
        fn get_window_manager() -> WindowManager,
        fn is_changing_configurations() -> jboolean,
        fn is_in_picture_in_picture_mode() -> jboolean,
        fn request_permissions(permissions: JString[], code: jint),
        fn set_picture_in_picture_params(how: PictureInPictureParams),
        #[jni(requires = since(33))]
        fn set_recents_screenshot_enabled(enabled: jboolean),
        fn set_requested_orientation(how: jint),
        fn move_task_to_back(also_if_not_first: jboolean) -> jboolean,
        fn set_content_view(view: View),
        fn start_activity_for_result(intent: Intent, code: jint),
    },
}

bind! { Window => "android.view.Window",
    methods {
        fn add_flags(flags: jint),
        fn clear_flags(flags: jint),
        fn get_decor_view() -> View,
        #[jni(requires = since(30))]
        fn get_insets_controller() -> WindowInsetsController,
        #[jni(requires = since(30))]
        fn set_decor_fits_system_windows(fits: jboolean),
        fn set_soft_input_mode(mode: jint),
    },
}

bind! { WindowManager => "android.view.WindowManager",
    methods {
        #[jni(requires = since(30))]
        fn get_current_window_metrics() -> WindowMetrics,
    },
}
bind! { #[jni(requires = since(30))] WindowInsetsController => "android.view.WindowInsetsController",
    methods {
        fn hide(kinds: jint),
        fn set_system_bars_behavior(how: jint),
        fn show(kinds: jint),
    },
}
bind! { PictureInPictureParams => "android.app.PictureInPictureParams", }
bind! { PictureInPictureParamsBuilder => "android.app.PictureInPictureParams$Builder",
    constructors { fn new() },
    methods {
        fn build() -> PictureInPictureParams,
        fn set_actions(actions: JavaList) -> PictureInPictureParamsBuilder,
        fn set_aspect_ratio(shape: Rational) -> PictureInPictureParamsBuilder,
        #[jni(requires = since(31))]
        fn set_auto_enter_enabled(enabled: jboolean) -> PictureInPictureParamsBuilder,
    },
}
bind! { Rational => "android.util.Rational",
    constructors { fn new(across: jint, down: jint) },
}
bind! { JavaList => "java.util.List", }
bind! { ArrayList => "java.util.ArrayList",
    is_instance_of = { JavaList },
    constructors { fn new() },
    methods { fn add(item: JObject) -> jboolean },
}
bind! { DisplayManager => "android.hardware.display.DisplayManager",
    methods { fn get_display(id: jint) -> Display },
}
bind! { Display => "android.view.Display",
    methods {
        fn get_real_size(size: Point),
        fn get_rotation() -> jint,
    },
}
bind! { Point => "android.graphics.Point",
    constructors { fn new() },
    fields { x: jint, y: jint },
}

bind! { #[jni(requires = since(30))] WindowMetrics => "android.view.WindowMetrics",
    methods { fn get_bounds() -> Rect },
}

bind! { Rect => "android.graphics.Rect",
    methods { fn height() -> jint },
}

bind! { #[jni(requires = since(33))] OnBackInvokedCallback => "android.window.OnBackInvokedCallback", }

bind! { #[jni(requires = since(34))] OnBackAnimationCallback => "android.window.OnBackAnimationCallback", }

bind! { #[jni(requires = since(34))] BackEvent => "android.window.BackEvent",
    methods { fn get_progress() -> jfloat },
}

bind! { #[jni(requires = since(33))] OnBackInvokedDispatcher => "android.window.OnBackInvokedDispatcher",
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

bind! { Runnable => "java.lang.Runnable", }

bind! { Looper => "android.os.Looper",
    methods { static fn get_main_looper() -> Looper },
}

bind! { Handler => "android.os.Handler",
    constructors { fn new(looper: Looper) },
    methods {
        fn post(work: Runnable) -> jboolean,
        fn post_delayed(work: Runnable, milliseconds: jlong) -> jboolean,
        fn remove_callbacks(work: Runnable),
    },
}
