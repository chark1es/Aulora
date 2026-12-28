//! Android's own player for films and sounds, and the captions as someone has set them for the whole
//! phone.

use super::*;

bind! { MediaDataSource => "android.media.MediaDataSource", }
bind! { MediaPlayer => "android.media.MediaPlayer",
    constructors { fn new() },
    methods {
        fn get_current_position() -> jint,
        fn get_duration() -> jint,
        fn get_track_info() -> TrackInfo[],
        fn is_playing() -> jboolean,
        fn pause(),
        fn prepare(),
        fn release(),
        fn seek_to(to: jlong, how: jint),
        fn select_track(at: jint),
        fn set_audio_attributes(attributes: AudioAttributes),
        fn set_data_source(source: MediaDataSource),
        fn set_display(holder: SurfaceHolder),
        fn set_on_timed_text_listener(listener: OnTimedTextListener),
        fn set_playback_params(params: PlaybackParams),
        fn set_screen_on_while_playing(on: jboolean),
        fn start(),
    },
}
bind! { TrackInfo => "android.media.MediaPlayer$TrackInfo",
    methods {
        fn get_language() -> JString,
        fn get_track_type() -> jint,
    },
}
bind! { OnTimedTextListener => "android.media.MediaPlayer$OnTimedTextListener", }
bind! { TimedText => "android.media.TimedText",
    methods { fn get_text() -> JString },
}
bind! { PlaybackParams => "android.media.PlaybackParams",
    constructors { fn new() },
    methods { fn set_speed(speed: jfloat) -> PlaybackParams },
}
bind! { CaptioningManager => "android.view.accessibility.CaptioningManager",
    methods {
        fn get_font_scale() -> jfloat,
        fn get_locale() -> Locale,
        fn get_user_style() -> CaptionStyle,
        fn is_enabled() -> jboolean,
    },
}
bind! { CaptionStyle => "android.view.accessibility.CaptioningManager$CaptionStyle",
    fields {
        ink { sig = jint, name = "foregroundColor", get = ink },
        back { sig = jint, name = "backgroundColor", get = back },
    },
}
bind! { Locale => "java.util.Locale",
    methods { fn get_language_of_three { sig = () -> JString, name = "getISO3Language" } },
}
bind! { AccessibilityManager => "android.view.accessibility.AccessibilityManager",
    methods { fn is_touch_exploration_enabled() -> jboolean },
}
bind! { SeekBar => "android.widget.SeekBar",
    is_instance_of = { View },
    constructors { fn new(context: Context) },
    methods {
        fn get_progress() -> jint,
        fn is_pressed() -> jboolean,
        fn set_max(most: jint),
        fn set_progress(progress: jint),
    },
}
