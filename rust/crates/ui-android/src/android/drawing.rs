//! Resources, fonts and drawables.

use super::*;

bind! { AssetManager => "android.content.res.AssetManager", }
bind! { Resources => "android.content.res.Resources",
    methods {
        fn get_configuration() -> Configuration,
        fn get_display_metrics() -> DisplayMetrics,
        fn get_identifier(name: JString, kind: JString, package: JString) -> jint,
    },
}
bind! { Configuration => "android.content.res.Configuration",
    methods { fn get_layout_direction() -> jint },
    fields { font_scale: jfloat, orientation: jint, ui_mode: jint },
}
bind! { ColorStateList => "android.content.res.ColorStateList",
    methods { static fn value_of(color: jint) -> ColorStateList },
}
bind! { DisplayMetrics => "android.util.DisplayMetrics",
    fields { density: jfloat, height_pixels: jint, width_pixels: jint },
}
bind! { Typeface => "android.graphics.Typeface",
    methods { static fn create_from_asset(assets: AssetManager, path: JString) -> Typeface },
}
bind! { Paint => "android.graphics.Paint",
    constructors { fn new() },
    methods {
        fn has_glyph(text: JString) -> jboolean,
        fn measure_text(text: JString) -> jfloat,
        fn set_anti_alias(smooth: jboolean),
        fn set_color(color: jint),
        fn set_text_size(pixels: jfloat),
    },
}
bind! { TextPaint => "android.text.TextPaint",
    is_instance_of = { Paint },
    methods { fn measure_text(text: JString) -> jfloat },
}
bind! { ForegroundColorSpan => "android.text.style.ForegroundColorSpan",
    constructors { fn new(color: jint) },
}
bind! { BackgroundColorSpan => "android.text.style.BackgroundColorSpan",
    constructors { fn new(color: jint) },
}
bind! { StyleSpan => "android.text.style.StyleSpan",
    constructors { fn new(style: jint) },
}
bind! { TypefaceSpan => "android.text.style.TypefaceSpan",
    constructors {
        fn new(typeface: Typeface),
        fn of_family(family: JString),
    },
}
bind! { UrlSpan => "android.text.style.URLSpan",
    constructors { fn new(address: JString) },
}
bind! { SpannableString => "android.text.SpannableString",
    constructors { fn new(text: JCharSequence) },
    methods { fn set_span(what: JObject, from: jint, to: jint, flags: jint) },
}
bind! { Icon => "android.graphics.drawable.Icon",
    methods { static fn create_with_resource(context: Context, id: jint) -> Icon },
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
        fn set_size(width: jint, height: jint),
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
