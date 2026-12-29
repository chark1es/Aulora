//! Pictures of messages: reading them in the size that they are shown in, and the view.

use super::*;

bind! { ByteBuffer => "java.nio.ByteBuffer",
    methods { static fn wrap(bytes: jbyte[]) -> ByteBuffer },
}
bind! { ImageSource => "android.graphics.ImageDecoder$Source", }
bind! { ImageInfo => "android.graphics.ImageDecoder$ImageInfo",
    methods {
        fn get_mime_type() -> JString,
        fn get_size() -> PixelSize,
    },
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
        static fn create_bitmap(width: jint, height: jint, config: BitmapConfig) -> Bitmap,
        fn compress(format: CompressFormat, quality: jint, into: OutputStream) -> jboolean,
        fn get_allocation_byte_count() -> jint,
    },
}
bind! { BitmapConfig => "android.graphics.Bitmap$Config",
    fields {
        static argb { sig = BitmapConfig, name = "ARGB_8888", get = argb },
    },
}
bind! { Canvas => "android.graphics.Canvas",
    constructors { fn new(bitmap: Bitmap) },
    methods {
        fn draw_circle(x: jfloat, y: jfloat, radius: jfloat, paint: Paint),
        fn draw_path(path: Curve, paint: Paint),
        fn scale(x: jfloat, y: jfloat),
    },
}
bind! { Curve => "android.graphics.Path",
    constructors { fn new() },
    methods {
        fn close(),
        #[allow(clippy::too_many_arguments, reason = "Android decides how many there are")]
        fn cubic_to(a: jfloat, b: jfloat, c: jfloat, d: jfloat, x: jfloat, y: jfloat),
        fn line_to(x: jfloat, y: jfloat),
        fn move_to(x: jfloat, y: jfloat),
        fn quad_to(a: jfloat, b: jfloat, x: jfloat, y: jfloat),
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

bind! { Surface => "android.view.Surface", }
bind! { SurfaceHolder => "android.view.SurfaceHolder",
    methods {
        fn add_callback(callback: SurfaceHolderCallback),
        fn get_surface() -> Surface,
    },
}
bind! { SurfaceHolderCallback => "android.view.SurfaceHolder$Callback", }
bind! { SurfaceView => "android.view.SurfaceView",
    is_instance_of = { View },
    constructors { fn new(context: Context) },
    methods { fn get_holder() -> SurfaceHolder },
}
