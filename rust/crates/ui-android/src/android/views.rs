//! Views and their listeners.

use super::*;

bind! { View => "android.view.View",
    constructors { fn new(context: Context) },
    methods {
        fn announce_for_accessibility(text: JCharSequence),
        fn cancel_pending_input_events(),
        fn can_scroll_vertically(direction: jint) -> jboolean,
        fn find_focus() -> View,
        fn find_view_by_id(id: jint) -> View,
        fn get_context() -> Context,
        fn get_height() -> jint,
        fn get_id() -> jint,
        fn get_location_in_window(place: jint[]),
        fn get_left() -> jint,
        fn get_measured_width() -> jint,
        fn get_top() -> jint,
        fn get_view_tree_observer() -> ViewTreeObserver,
        fn get_width() -> jint,
        fn has_focus() -> jboolean,
        fn is_focused() -> jboolean,
        fn measure(width: jint, height: jint),
        fn perform_haptic_feedback(kind: jint) -> jboolean,
        fn post(work: Runnable) -> jboolean,
        fn post_delayed(work: Runnable, milliseconds: jlong) -> jboolean,
        fn remove_callbacks(work: Runnable) -> jboolean,
        fn request_apply_insets(),
        fn request_focus() -> jboolean,
        fn scroll_by(across: jint, down: jint),
        fn set_accessibility_delegate(delegate: AccessibilityDelegate),
        fn set_accessibility_heading(heading: jboolean),
        fn set_accessibility_live_region(mode: jint),
        fn set_accessibility_pane_title(title: JCharSequence),
        fn set_autofill_hints(hints: JString[]),
        fn set_background(background: Drawable),
        fn set_alpha(opacity: jfloat),
        fn set_background_color(color: jint),
        fn set_clickable(clickable: jboolean),
        fn set_clip_to_outline(clip: jboolean),
        fn set_elevation(height: jfloat),
        fn set_translation_x(across: jfloat),
        fn set_translation_y(down: jfloat),
        fn set_content_description(description: JCharSequence),
        fn set_enabled(enabled: jboolean),
        fn get_filter_touches_when_obscured() -> jboolean,
        fn is_shown() -> jboolean,
        fn set_filter_touches_when_obscured(filters: jboolean),
        fn set_focusable(focusable: jboolean),
        fn set_foreground(foreground: Drawable),
        fn set_horizontal_scroll_bar_enabled(enabled: jboolean),
        fn set_id(id: jint),
        fn set_important_for_accessibility(mode: jint),
        fn set_focusable_in_touch_mode(focusable: jboolean),
        fn set_layout_params(layout: LayoutParams),
        fn set_long_clickable(clickable: jboolean),
        fn set_minimum_height(height: jint),
        fn set_minimum_width(width: jint),
        fn set_on_apply_window_insets_listener(listener: OnApplyWindowInsetsListener),
        fn set_on_click_listener(listener: OnClickListener),
        fn set_on_long_click_listener(listener: OnLongClickListener),
        fn set_padding(left: jint, top: jint, right: jint, bottom: jint),
        fn set_padding_relative(start: jint, top: jint, end: jint, bottom: jint),
        fn set_scale_x(scale: jfloat),
        fn set_scale_y(scale: jfloat),
        fn set_selected(selected: jboolean),
        #[jni(requires = since(30))]
        fn set_state_description(state: JCharSequence),
        fn get_system_ui_visibility() -> jint,
        fn set_system_ui_visibility(flags: jint),
        fn set_visibility(visibility: jint),
    },
}
bind! { MotionEvent => "android.view.MotionEvent",
    methods {
        fn get_action_index() -> jint,
        fn get_action_masked() -> jint,
        fn get_event_time() -> jlong,
        fn get_flags() -> jint,
        fn get_pointer_id(index: jint) -> jint,
        fn get_x() -> jfloat,
        fn get_y() -> jfloat,
        fn set_action(action: jint),
        fn set_edge_flags(flags: jint),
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
        fn get_child_count() -> jint,
        fn remove_all_views(),
        fn remove_view(child: View),
        fn set_descendant_focusability(mode: jint),
    },
}
bind! { LayoutParams => "android.view.ViewGroup$LayoutParams",
    constructors { fn new(width: jint, height: jint) },
}
bind! { LinearLayoutParams => "android.widget.LinearLayout$LayoutParams",
    is_instance_of = { LayoutParams },
    constructors { fn new(width: jint, height: jint, weight: jfloat) },
    methods { fn set_margin_end(space: jint) },
}
bind! { FrameLayout => "android.widget.FrameLayout",
    is_instance_of = { ViewGroup, View },
    constructors { fn new(context: Context) },
}
bind! { FrameLayoutParams => "android.widget.FrameLayout$LayoutParams",
    is_instance_of = { LayoutParams },
    constructors { fn new(width: jint, height: jint, gravity: jint) },
    methods {
        fn set_margin_start(space: jint),
        fn set_margins(left: jint, top: jint, right: jint, bottom: jint),
    },
}
bind! { LinearLayout => "android.widget.LinearLayout",
    is_instance_of = { ViewGroup, View },
    constructors { fn new(context: Context) },
    methods {
        fn set_baseline_aligned(aligned: jboolean),
        fn set_gravity(gravity: jint),
        fn set_orientation(orientation: jint),
    },
}
bind! { HorizontalScrollView => "android.widget.HorizontalScrollView",
    is_instance_of = { ViewGroup, View },
    constructors { fn new(context: Context) },
    methods { fn smooth_scroll_to(x: jint, y: jint) },
}
bind! { DatePicker => "android.widget.DatePicker",
    is_instance_of = { ViewGroup, View },
    constructors { fn new(context: Context) },
    methods {
        fn get_day_of_month() -> jint,
        fn get_month() -> jint,
        fn get_year() -> jint,
        fn update_date(year: jint, month: jint, day: jint),
    },
}
bind! { ScrollView => "android.widget.ScrollView",
    is_instance_of = { ViewGroup, View },
    constructors { fn new(context: Context) },
}

bind! { InputFilter => "android.text.InputFilter", }
bind! { LengthFilter => "android.text.InputFilter$LengthFilter",
    is_instance_of = { InputFilter },
    constructors { fn new(max: jint) },
}
bind! { TruncateAt => "android.text.TextUtils$TruncateAt",
    fields {
        static end { name = "END", sig = TruncateAt, get = end },
        static middle { name = "MIDDLE", sig = TruncateAt, get = middle },
    },
}
bind! { TextWatcher => "android.text.TextWatcher", }
bind! { Toast => "android.widget.Toast",
    methods {
        static fn make_text(context: Context, text: JCharSequence, length: jint) -> Toast,
        fn show(),
    },
}
bind! { TextView => "android.widget.TextView",
    is_instance_of = { View },
    constructors { fn new(context: Context) },
    methods {
        fn add_text_changed_listener(watcher: TextWatcher),
        fn get_line_count() -> jint,
        fn get_line_height() -> jint,
        fn get_paint() -> TextPaint,
        fn get_selection_end() -> jint,
        fn get_selection_start() -> jint,
        fn get_text() -> JCharSequence,
        fn on_text_context_menu_item(id: jint) -> jboolean,
        fn set_all_caps(caps: jboolean),
        fn set_ellipsize(place: TruncateAt),
        fn set_filters(filters: InputFilter[]),
        fn set_gravity(gravity: jint),
        fn set_hint(hint: JCharSequence),
        fn set_hint_text_color(color: jint),
        fn set_link_text_color(color: jint),
        fn set_ime_options(options: jint),
        fn set_input_type(kind: jint),
        fn set_max_lines(lines: jint),
        fn set_min_width(width: jint),
        fn set_single_line(single: jboolean),
        fn set_text(text: JCharSequence),
        fn set_text_color(color: jint),
        fn set_text_is_selectable(selectable: jboolean),
        fn set_text_size(sp: jfloat),
        fn set_typeface(typeface: Typeface),
    },
}
bind! { Button => "android.widget.Button",
    is_instance_of = { TextView, View },
    constructors { fn new(context: Context) },
}
bind! { Switch => "android.widget.Switch",
    is_instance_of = { TextView, View },
    constructors { fn new(context: Context) },
    methods {
        fn set_checked(checked: jboolean),
        fn set_thumb_tint_list(color: ColorStateList),
        fn set_track_tint_list(color: ColorStateList),
    },
}
bind! { EditText => "android.widget.EditText",
    is_instance_of = { TextView, View },
    constructors { fn new(context: Context) },
    methods {
        fn select { sig = (start: jint, end: jint), name = "setSelection" },
        fn set_selection(index: jint),
    },
}

bind! { Spannable => "android.text.Spannable", }
bind! { Editable => "android.text.Editable",
    methods { fn replace(start: jint, end: jint, with: JCharSequence) -> Editable },
}
bind! { BaseInputConnection => "android.view.inputmethod.BaseInputConnection",
    methods { static fn get_composing_span_start(text: Spannable) -> jint },
}
bind! { InputMethodManager => "android.view.inputmethod.InputMethodManager",
    methods { fn show_soft_input(view: View, flags: jint) -> jboolean },
}

bind! { AccessibilityDelegate => "android.view.View$AccessibilityDelegate", }
bind! { OnApplyWindowInsetsListener => "android.view.View$OnApplyWindowInsetsListener", }
bind! { WindowInsets => "android.view.WindowInsets",
    methods {
        fn consume_system_window_insets() -> WindowInsets,
        #[jni(requires = since(30))]
        fn get_insets(kinds: jint) -> Insets,
        fn get_stable_inset_bottom() -> jint,
        fn get_system_window_inset_bottom() -> jint,
        fn get_system_window_inset_left() -> jint,
        fn get_system_window_inset_right() -> jint,
        fn get_system_window_inset_top() -> jint,
    },
    fields {
        #[jni(requires = since(30))]
        static consumed { sig = WindowInsets, name = "CONSUMED", get = consumed },
    },
}
bind! { Insets => "android.graphics.Insets",
    fields { left: jint, top: jint, right: jint, bottom: jint },
}
bind! { OnClickListener => "android.view.View$OnClickListener", }
bind! { OnLongClickListener => "android.view.View$OnLongClickListener", }
bind! { OnGlobalLayoutListener => "android.view.ViewTreeObserver$OnGlobalLayoutListener", }
bind! { ViewTreeObserver => "android.view.ViewTreeObserver",
    methods {
        fn add_on_global_layout_listener(listener: OnGlobalLayoutListener),
        fn remove_on_global_layout_listener(listener: OnGlobalLayoutListener),
    },
}
