//! Android's own player for films and sounds, and what it draws into.

use super::*;

bind! { MediaPlayer => "android.media.MediaPlayer",
    constructors { fn new() },
    methods {
        fn get_current_position() -> jint,
        fn get_duration() -> jint,
        fn is_playing() -> jboolean,
        fn pause(),
        fn prepare(),
        fn release(),
        fn seek_to(to: jlong, how: jint),
        fn set_audio_attributes(attributes: AudioAttributes),
        fn set_data_source(path: JString),
        fn set_display(holder: SurfaceHolder),
        fn set_playback_params(params: PlaybackParams),
        fn start(),
    },
}
bind! { PlaybackParams => "android.media.PlaybackParams",
    constructors { fn new() },
    methods { fn set_speed(speed: jfloat) -> PlaybackParams },
}
bind! { Surface => "android.view.Surface",
    methods { fn is_valid() -> jboolean },
}
bind! { SurfaceHolder => "android.view.SurfaceHolder",
    methods { fn get_surface() -> Surface },
}
bind! { SurfaceView => "android.view.SurfaceView",
    is_instance_of = { View },
    constructors { fn new(context: Context) },
    methods { fn get_holder() -> SurfaceHolder },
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
