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
        fn set_allocator(kind: jint),
        fn set_target_size(width: jint, height: jint),
    },
}
bind! { Bitmap => "android.graphics.Bitmap",
    methods {
        fn compress(format: CompressFormat, quality: jint, into: OutputStream) -> jboolean,
        fn get_allocation_byte_count() -> jint,
    },
}
bind! { CompressFormat => "android.graphics.Bitmap$CompressFormat",
    fields {
        static jpeg { sig = CompressFormat, name = "JPEG", get = jpeg },
        static webp { sig = CompressFormat, name = "WEBP", get = webp },
    },
}
bind! { OutputStream => "java.io.OutputStream", }
bind! { ByteArrayOutputStream => "java.io.ByteArrayOutputStream",
    is_instance_of = { OutputStream },
    constructors { fn new() },
    methods { fn to_byte_array() -> jbyte[] },
}
bind! { ImageView => "android.widget.ImageView",
    is_instance_of = { View },
    constructors { fn new(context: Context) },
    methods {
        fn set_adjust_view_bounds(adjust: jboolean),
        fn set_image_bitmap(picture: Bitmap),
        fn set_scale_type(how: ScaleType),
    },
}
bind! { ScaleType => "android.widget.ImageView$ScaleType",
    fields { static center_crop { name = "CENTER_CROP", sig = ScaleType, get = center_crop } },
}
