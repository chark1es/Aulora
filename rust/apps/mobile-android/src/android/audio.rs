//! Audio focus, routes, the raw input and output streams, and vibration.

use super::*;

bind! { AudioAttributes => "android.media.AudioAttributes", }
bind! { AudioAttributesBuilder => "android.media.AudioAttributes$Builder",
    constructors { fn new() },
    methods {
        fn build() -> AudioAttributes,
        fn set_content_type(kind: jint) -> AudioAttributesBuilder,
        fn set_usage(usage: jint) -> AudioAttributesBuilder,
    },
}
bind! { AudioFormat => "android.media.AudioFormat", }
bind! { AudioFormatBuilder => "android.media.AudioFormat$Builder",
    constructors { fn new() },
    methods {
        fn build() -> AudioFormat,
        fn set_channel_mask(channels: jint) -> AudioFormatBuilder,
        fn set_encoding(encoding: jint) -> AudioFormatBuilder,
        fn set_sample_rate(rate: jint) -> AudioFormatBuilder,
    },
}
bind! { AudioTrack => "android.media.AudioTrack",
    methods {
        static fn get_min_buffer_size(rate: jint, channels: jint, encoding: jint) -> jint,
        fn get_playback_head_position() -> jint,
        fn pause(),
        fn play(),
        fn release(),
        fn stop(),
        fn write(samples: jshort[], start: jint, count: jint, mode: jint) -> jint,
    },
}
bind! { AudioTrackBuilder => "android.media.AudioTrack$Builder",
    constructors { fn new() },
    methods {
        fn build() -> AudioTrack,
        fn set_audio_attributes(attributes: AudioAttributes) -> AudioTrackBuilder,
        fn set_audio_format(format: AudioFormat) -> AudioTrackBuilder,
        fn set_buffer_size_in_bytes(bytes: jint) -> AudioTrackBuilder,
    },
}
bind! { AudioRecord => "android.media.AudioRecord",
    constructors {
        fn new(source: jint, rate: jint, channels: jint, encoding: jint, bytes: jint),
    },
    methods {
        static fn get_min_buffer_size(rate: jint, channels: jint, encoding: jint) -> jint,
        fn get_state() -> jint,
        fn read(samples: jshort[], start: jint, count: jint, mode: jint) -> jint,
        fn release(),
        fn start_recording(),
        fn stop(),
    },
}

bind! { OnAudioFocusChangeListener => "android.media.AudioManager$OnAudioFocusChangeListener", }
bind! { AudioFocusRequest => "android.media.AudioFocusRequest", }
bind! { AudioFocusRequestBuilder => "android.media.AudioFocusRequest$Builder",
    constructors { fn new(gain: jint) },
    methods {
        fn build() -> AudioFocusRequest,
        fn set_accepts_delayed_focus_gain(accepts: jboolean) -> AudioFocusRequestBuilder,
        fn set_audio_attributes(attributes: AudioAttributes) -> AudioFocusRequestBuilder,
        fn set_on_audio_focus_change_listener(listener: OnAudioFocusChangeListener) -> AudioFocusRequestBuilder,
        fn set_will_pause_when_ducked(pause: jboolean) -> AudioFocusRequestBuilder,
    },
}
bind! { #[jni(requires = since(31))] OnCommunicationDeviceChangedListener => "android.media.AudioManager$OnCommunicationDeviceChangedListener", }
bind! { AudioDeviceCallback => "android.media.AudioDeviceCallback", }
bind! { AudioDeviceInfo => "android.media.AudioDeviceInfo",
    methods {
        fn get_id() -> jint,
        fn get_type() -> jint,
    },
}
bind! { AudioManager => "android.media.AudioManager",
    methods {
        fn abandon_audio_focus_request(request: AudioFocusRequest) -> jint,
        #[jni(requires = since(31))]
        fn add_on_communication_device_changed_listener(
            executor: Executor,
            listener: OnCommunicationDeviceChangedListener
        ),
        #[jni(requires = since(31))]
        fn clear_communication_device(),
        #[jni(requires = since(31))]
        fn get_available_communication_devices() -> JList,
        #[jni(requires = since(31))]
        fn get_communication_device() -> AudioDeviceInfo,
        fn get_devices(kinds: jint) -> AudioDeviceInfo[],
        fn is_bluetooth_sco_on() -> jboolean,
        fn is_speakerphone_on() -> jboolean,
        fn register_audio_device_callback(callback: AudioDeviceCallback, handler: Handler),
        #[jni(requires = since(31))]
        fn remove_on_communication_device_changed_listener(
            listener: OnCommunicationDeviceChangedListener
        ),
        fn request_audio_focus(request: AudioFocusRequest) -> jint,
        #[jni(requires = since(31))]
        fn set_communication_device(device: AudioDeviceInfo) -> jboolean,
        fn set_bluetooth_sco_on(on: jboolean),
        fn set_mode(mode: jint),
        fn set_speakerphone_on(on: jboolean),
        fn start_bluetooth_sco(),
        fn stop_bluetooth_sco(),
        fn unregister_audio_device_callback(callback: AudioDeviceCallback),
    },
}
bind! { VibrationEffect => "android.os.VibrationEffect",
    methods { static fn create_one_shot(milliseconds: jlong, strength: jint) -> VibrationEffect },
}
bind! { Vibrator => "android.os.Vibrator",
    methods { fn vibrate(effect: VibrationEffect, attributes: AudioAttributes) },
}
