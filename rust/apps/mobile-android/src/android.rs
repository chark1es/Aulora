//! Typed bindings for the platform classes the spike uses. The jni crate checks
//! every signature here against Android when it first loads the class.

use crate::callbacks;

macro_rules! bind {
    ($rust:ident => $java:literal, $($rest:tt)*) => {
        jni::bind_java_type! {
            pub $rust => $java,
            type_map = {
                AccessibilityDelegate => "android.view.View$AccessibilityDelegate",
                Activity => "android.app.Activity",
                AssetManager => "android.content.res.AssetManager",
                ClipData => "android.content.ClipData",
                ColorStateList => "android.content.res.ColorStateList",
                Configuration => "android.content.res.Configuration",
                Context => "android.content.Context",
                DisplayMetrics => "android.util.DisplayMetrics",
                Drawable => "android.graphics.drawable.Drawable",
                File => "java.io.File",
                InputFilter => "android.text.InputFilter",
                LayoutParams => "android.view.ViewGroup$LayoutParams",
                ListAdapter => "android.widget.ListAdapter",
                OnBackInvokedCallback => "android.window.OnBackInvokedCallback",
                OnBackInvokedDispatcher => "android.window.OnBackInvokedDispatcher",
                OnClickListener => "android.view.View$OnClickListener",
                OnGlobalLayoutListener => "android.view.ViewTreeObserver$OnGlobalLayoutListener",
                OnLongClickListener => "android.view.View$OnLongClickListener",
                OnScrollListener => "android.widget.AbsListView$OnScrollListener",
                OnItemClickListener => "android.widget.AdapterView$OnItemClickListener",
                Resources => "android.content.res.Resources",
                TextView => "android.widget.TextView",
                TextWatcher => "android.text.TextWatcher",
                TruncateAt => "android.text.TextUtils$TruncateAt",
                Typeface => "android.graphics.Typeface",
                View => "android.view.View",
                ViewGroup => "android.view.ViewGroup",
                ViewTreeObserver => "android.view.ViewTreeObserver",
            },
            $($rest)*
        }
    };
}

bind! { Context => "android.content.Context",
    methods {
        fn get_assets() -> AssetManager,
        fn get_no_backup_files_dir() -> File,
        fn get_resources() -> Resources,
        fn get_system_service(name: JString) -> JObject,
    },
}
bind! { ClipData => "android.content.ClipData",
    methods {
        static fn new_plain_text(label: JCharSequence, text: JCharSequence) -> ClipData,
    },
}
bind! { ClipboardManager => "android.content.ClipboardManager",
    methods { fn set_primary_clip(clip: ClipData) },
}
bind! { Activity => "android.app.Activity",
    is_instance_of = { Context },
    methods {
        fn get_on_back_invoked_dispatcher() -> OnBackInvokedDispatcher,
        fn is_changing_configurations() -> jboolean,
        fn set_content_view(view: View),
    },
}
bind! { File => "java.io.File",
    methods { fn get_absolute_path() -> JString },
}
bind! { Bundle => "android.os.Bundle",
    methods {
        fn get_int(key: JString, missing: jint) -> jint,
        fn put_int(key: JString, value: jint),
        fn get_string_array(key: JString) -> JString[],
        fn put_string_array(key: JString, value: JString[]),
    },
}
bind! { AssetManager => "android.content.res.AssetManager", }
bind! { Resources => "android.content.res.Resources",
    methods {
        fn get_configuration() -> Configuration,
        fn get_display_metrics() -> DisplayMetrics,
    },
}
bind! { Configuration => "android.content.res.Configuration",
    fields { ui_mode: jint },
}
bind! { ColorStateList => "android.content.res.ColorStateList",
    methods { static fn value_of(color: jint) -> ColorStateList },
}
bind! { DisplayMetrics => "android.util.DisplayMetrics",
    fields { density: jfloat },
}
bind! { Typeface => "android.graphics.Typeface",
    methods { static fn create_from_asset(assets: AssetManager, path: JString) -> Typeface },
}

bind! { Drawable => "android.graphics.drawable.Drawable", }
bind! { ColorDrawable => "android.graphics.drawable.ColorDrawable",
    is_instance_of = { Drawable },
    constructors { fn new(color: jint) },
}
bind! { GradientDrawable => "android.graphics.drawable.GradientDrawable",
    is_instance_of = { Drawable },
    constructors { fn new() },
    methods {
        fn set_color(color: jint),
        fn set_corner_radius(radius: jfloat),
        fn set_stroke(width: jint, color: jint),
    },
}
bind! { InsetDrawable => "android.graphics.drawable.InsetDrawable",
    is_instance_of = { Drawable },
    constructors { fn new(drawable: Drawable, inset: jint) },
}
bind! { RippleDrawable => "android.graphics.drawable.RippleDrawable",
    is_instance_of = { Drawable },
    constructors { fn new(color: ColorStateList, content: Drawable, mask: Drawable) },
}
bind! { StateListDrawable => "android.graphics.drawable.StateListDrawable",
    is_instance_of = { Drawable },
    constructors { fn new() },
    methods { fn add_state(states: jint[], drawable: Drawable) },
}

bind! { View => "android.view.View",
    constructors { fn new(context: Context) },
    methods {
        fn announce_for_accessibility(text: JCharSequence),
        fn get_context() -> Context,
        fn get_height() -> jint,
        fn get_id() -> jint,
        fn get_view_tree_observer() -> ViewTreeObserver,
        fn request_focus() -> jboolean,
        fn set_accessibility_delegate(delegate: AccessibilityDelegate),
        fn set_accessibility_heading(heading: jboolean),
        fn set_accessibility_pane_title(title: JCharSequence),
        fn set_background(background: Drawable),
        fn set_background_color(color: jint),
        fn set_content_description(description: JCharSequence),
        fn set_fits_system_windows(fits: jboolean),
        fn set_focusable(focusable: jboolean),
        fn set_foreground(foreground: Drawable),
        fn set_id(id: jint),
        fn set_important_for_accessibility(mode: jint),
        fn set_minimum_height(height: jint),
        fn set_minimum_width(width: jint),
        fn set_on_click_listener(listener: OnClickListener),
        fn set_on_long_click_listener(listener: OnLongClickListener),
        fn set_padding(left: jint, top: jint, right: jint, bottom: jint),
        fn set_visibility(visibility: jint),
    },
}
bind! { ViewConfiguration => "android.view.ViewConfiguration",
    methods {
        static fn get_double_tap_timeout() -> jint,
        static fn get_long_press_timeout() -> jint,
    },
}
bind! { ViewGroup => "android.view.ViewGroup",
    is_instance_of = { View },
    methods {
        fn add_view(child: View, layout: LayoutParams),
        fn get_child_at(index: jint) -> View,
    },
}
bind! { LayoutParams => "android.view.ViewGroup$LayoutParams", }
bind! { LinearLayoutParams => "android.widget.LinearLayout$LayoutParams",
    is_instance_of = { LayoutParams },
    constructors { fn new(width: jint, height: jint, weight: jfloat) },
}
bind! { LinearLayout => "android.widget.LinearLayout",
    is_instance_of = { ViewGroup, View },
    constructors { fn new(context: Context) },
    methods {
        fn set_gravity(gravity: jint),
        fn set_orientation(orientation: jint),
    },
}

bind! { InputFilter => "android.text.InputFilter", }
bind! { LengthFilter => "android.text.InputFilter$LengthFilter",
    is_instance_of = { InputFilter },
    constructors { fn new(max: jint) },
}
bind! { TruncateAt => "android.text.TextUtils$TruncateAt",
    fields { static end { name = "END", sig = TruncateAt, get = end } },
}
bind! { TextWatcher => "android.text.TextWatcher", }
bind! { TextView => "android.widget.TextView",
    is_instance_of = { View },
    constructors { fn new(context: Context) },
    methods {
        fn add_text_changed_listener(watcher: TextWatcher),
        fn get_text() -> JCharSequence,
        fn set_all_caps(caps: jboolean),
        fn set_ellipsize(place: TruncateAt),
        fn set_filters(filters: InputFilter[]),
        fn set_hint(hint: JCharSequence),
        fn set_hint_text_color(color: jint),
        fn set_ime_options(options: jint),
        fn set_input_type(kind: jint),
        fn set_max_lines(lines: jint),
        fn set_min_width(width: jint),
        fn set_single_line(single: jboolean),
        fn set_text(text: JCharSequence),
        fn set_text_color(color: jint),
        fn set_text_size(sp: jfloat),
        fn set_typeface(typeface: Typeface),
    },
}
bind! { Button => "android.widget.Button",
    is_instance_of = { TextView, View },
    constructors { fn new(context: Context) },
}
bind! { EditText => "android.widget.EditText",
    is_instance_of = { TextView, View },
    constructors { fn new(context: Context) },
    methods { fn set_selection(index: jint) },
}

bind! { InputMethodManager => "android.view.inputmethod.InputMethodManager",
    methods { fn show_soft_input(view: View, flags: jint) -> jboolean },
}

bind! { ListAdapter => "android.widget.ListAdapter", }
bind! { BaseAdapter => "android.widget.BaseAdapter",
    is_instance_of = { ListAdapter },
    methods { fn notify_data_set_changed() },
}
bind! { OnScrollListener => "android.widget.AbsListView$OnScrollListener", }
bind! { OnItemClickListener => "android.widget.AdapterView$OnItemClickListener", }
bind! { ListView => "android.widget.ListView",
    is_instance_of = { View },
    constructors { fn new(context: Context) },
    methods {
        fn get_position_for_view(view: View) -> jint,
        fn set_adapter(adapter: ListAdapter),
        fn set_divider(divider: Drawable),
        fn set_divider_height(height: jint),
        fn set_draw_selector_on_top(top: jboolean),
        fn set_empty_view(view: View),
        fn set_items_can_focus(focus: jboolean),
        fn set_on_item_click_listener(listener: OnItemClickListener),
        fn set_on_scroll_listener(listener: OnScrollListener),
        fn set_selection_from_top(position: jint, top: jint),
        fn set_selector(selector: Drawable),
        fn set_stack_from_bottom(stack: jboolean),
        fn set_transcript_mode(mode: jint),
        fn smooth_scroll_by(distance: jint, duration: jint),
    },
}

bind! { AccessibilityDelegate => "android.view.View$AccessibilityDelegate", }
bind! { OnClickListener => "android.view.View$OnClickListener", }
bind! { OnLongClickListener => "android.view.View$OnLongClickListener", }
bind! { OnGlobalLayoutListener => "android.view.ViewTreeObserver$OnGlobalLayoutListener", }
bind! { ViewTreeObserver => "android.view.ViewTreeObserver",
    methods {
        fn add_on_global_layout_listener(listener: OnGlobalLayoutListener),
        fn remove_on_global_layout_listener(listener: OnGlobalLayoutListener),
    },
}
bind! { OnBackInvokedCallback => "android.window.OnBackInvokedCallback", }
bind! { OnBackInvokedDispatcher => "android.window.OnBackInvokedDispatcher",
    methods {
        fn register_on_back_invoked_callback(priority: jint, callback: OnBackInvokedCallback),
        fn unregister_on_back_invoked_callback(callback: OnBackInvokedCallback),
    },
}

include!(concat!(env!("OUT_DIR"), "/bridge.rs"));
