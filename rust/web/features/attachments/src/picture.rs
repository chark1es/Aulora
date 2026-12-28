//! The size of a picture, and a small one for lists.
use aulora_api::attachments::MAX_THUMBNAIL;
use js_sys::Promise;
use leptos::prelude::{document, window};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{Blob, CanvasRenderingContext2d, File, HtmlCanvasElement, ImageBitmap};

/// The longer side of the small one.
const SIDE: f64 = 640.;
/// A picture that is small already needs no smaller one.
const LIGHT: f64 = 150_000.;

pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub small: Option<Blob>,
}

/// `None` for what this browser can't draw.
pub async fn read(file: &File) -> Option<Picture> {
    let kind = file.type_();
    // A drawing has no size of its own, and is never shown as a picture.
    if !kind.starts_with("image/") || kind.starts_with("image/svg") {
        return None;
    }
    let drawn = window().create_image_bitmap_with_blob(file).ok()?;
    let drawn: ImageBitmap = JsFuture::from(drawn).await.ok()?.dyn_into().ok()?;
    let (width, height) = (drawn.width(), drawn.height());
    let scale = (SIDE / f64::from(width.max(height)).max(1.)).min(1.);
    let small = if scale < 1. || file.size() > LIGHT {
        shrink(&drawn, scale).await
    } else {
        None
    };
    drawn.close();
    Some(Picture {
        width,
        height,
        small,
    })
}

async fn shrink(drawn: &ImageBitmap, scale: f64) -> Option<Blob> {
    let size = |side: u32| (f64::from(side) * scale).round().max(1.);
    let (width, height) = (size(drawn.width()), size(drawn.height()));
    let canvas: HtmlCanvasElement = document().create_element("canvas").ok()?.dyn_into().ok()?;
    canvas.set_width(width as u32);
    canvas.set_height(height as u32);
    let context: CanvasRenderingContext2d = canvas.get_context("2d").ok()??.dyn_into().ok()?;
    context
        .draw_image_with_image_bitmap_and_dw_and_dh(drawn, 0., 0., width, height)
        .ok()?;
    let made = Promise::new(&mut |done, _| {
        let _ = canvas.to_blob_with_type_and_encoder_options(&done, "image/webp", &0.8.into());
    });
    let small: Blob = JsFuture::from(made).await.ok()?.dyn_into().ok()?;
    (small.size() <= MAX_THUMBNAIL as f64).then_some(small)
}
