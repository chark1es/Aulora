//! Pictures of messages: reading them in the size that they are shown in, and the view.

use super::*;

bind! { ByteBuffer => "java.nio.ByteBuffer",
    methods { static fn wrap(bytes: jbyte[]) -> ByteBuffer },
}
bind! { ImageSource => "android.graphics.ImageDecoder$Source", }
bind! { ImageInfo => "android.graphics.ImageDecoder$ImageInfo",
    methods { fn get_size() -> PixelSize },
}
bind! { PixelSize => "android.util.Size",
    methods {
        fn get_height() -> jint,
        fn get_width() -> jint,
    },
}
bind! { OnHeaderDecodedListener => "android.graphics.ImageDecoder$OnHeaderDecodedListener", }
bind! { ImageDecoder => "android.graphics.ImageDecoder",
    methods {
        static fn create_source(bytes: ByteBuffer) -> ImageSource,
        static fn decode_bitmap(
            source: ImageSource,
            listener: OnHeaderDecodedListener,
        ) -> Bitmap,
        fn set_target_size(width: jint, height: jint),
    },
}
bind! { Bitmap => "android.graphics.Bitmap",
    methods { fn get_allocation_byte_count() -> jint },
}
bind! { ImageView => "android.widget.ImageView",
    is_instance_of = { View },
    constructors { fn new(context: Context) },
    methods {
        fn set_adjust_view_bounds(adjust: jboolean),
        fn set_image_bitmap(picture: Bitmap),
    },
}
