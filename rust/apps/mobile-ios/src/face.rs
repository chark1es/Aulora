//! A person or a workspace as a small picture: an uploaded one, or letters on a color, and a
//! dot that says whether they are there.
use std::ptr::NonNull;

use aulora_api::people::Status;
use aulora_screens::view::Face;
use aulora_tokens::Scheme;
use aulora_ui_uikit::theme::{fixed, hex, lettering, string};
use block2::RcBlock;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_graphics::CGBlendMode;
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize};
use objc2_ui_kit::{
    NSFontAttributeName, NSForegroundColorAttributeName, NSStringDrawing, UIBezierPath, UIColor,
    UIGraphicsImageRenderer, UIGraphicsImageRendererContext, UIImage,
};

/// So much of its side are the corners of a workspace, and the dot.
const CORNERS: f64 = 0.3;
const DOT: f64 = 0.32;

/// What `draw` paints, in a picture with this many points on each side.
fn painted(side: f64, draw: impl Fn() + 'static) -> Retained<UIImage> {
    let size = NSSize::new(side, side);
    let paper = UIGraphicsImageRenderer::initWithSize(UIGraphicsImageRenderer::alloc(), size);
    let draw = RcBlock::new(move |_: NonNull<UIGraphicsImageRendererContext>| draw());
    // SAFETY: a valid block, which UIKit calls once, before this returns.
    unsafe { paper.imageWithActions(RcBlock::as_ptr(&draw)) }
}

fn square(at: NSPoint, side: f64) -> NSRect {
    NSRect::new(at, NSSize::new(side, side))
}

/// Where a picture goes that fills all of the place, and loses what is too much.
fn filling(picture: &UIImage, side: f64) -> NSRect {
    // SAFETY: a plain getter.
    let size = unsafe { picture.size() };
    let scale = (side / size.width.max(1.)).max(side / size.height.max(1.));
    let (wide, high) = (size.width * scale, size.height * scale);
    let at = NSPoint::new((side - wide) / 2., (side - high) / 2.);
    NSRect::new(at, NSSize::new(wide, high))
}

fn write(letters: &str, side: f64) {
    let (font, white) = (lettering(side * 0.4), UIColor::whiteColor());
    let (font, white): (&AnyObject, &AnyObject) = (&font, &white);
    // SAFETY: constants on every iOS, each with the kind of value that it expects.
    unsafe {
        let names = [NSFontAttributeName, NSForegroundColorAttributeName];
        let look = NSDictionary::from_slices(&names, &[font, white]);
        let words = string(letters);
        let size = words.sizeWithAttributes(Some(&look));
        let at = NSPoint::new((side - size.width) / 2., (side - size.height) / 2.);
        words.drawAtPoint_withAttributes(at, Some(&look));
    }
}

/// Each has a shape of its own, for whoever can't tell the colors apart.
fn dot(status: Status, side: f64) {
    let wide = side * DOT;
    let corner = side - wide;
    let part = |from: f64, share: f64| {
        let at = corner + wide * from;
        UIBezierPath::bezierPathWithOvalInRect(square(NSPoint::new(at, at), wide * share))
    };
    let cut = |path: &UIBezierPath| path.fillWithBlendMode_alpha(CGBlendMode::Clear, 1.);
    // A gap between it and the picture, whatever is behind both.
    cut(&part(-0.15, 1.3));
    let colors = Scheme::Light.palette();
    let color = match status {
        Status::Online => colors.success,
        Status::Idle => colors.away,
        Status::Dnd => colors.danger,
        Status::Offline => colors.control,
    };
    fixed(color).setFill();
    part(0., 1.).fill();
    match status {
        Status::Online => {}
        // A moon.
        Status::Idle => cut(&part(-0.25, 0.85)),
        // A bar.
        Status::Dnd => {
            let at = NSPoint::new(corner + wide * 0.2, corner + wide * 0.41);
            let bar = NSRect::new(at, NSSize::new(wide * 0.6, wide * 0.18));
            cut(&UIBezierPath::bezierPathWithRect(bar));
        }
        // A ring.
        Status::Offline => cut(&part(0.25, 0.5)),
    }
}

/// `picture` is the uploaded one, if it is there.
pub fn draw(face: &Face, picture: Option<Retained<UIImage>>, side: f64) -> Retained<UIImage> {
    let all = square(NSPoint::new(0., 0.), side);
    let own = face.clone();
    let body = painted(side, move || {
        let edge = if own.is_square {
            UIBezierPath::bezierPathWithRoundedRect_cornerRadius(all, side * CORNERS)
        } else {
            UIBezierPath::bezierPathWithOvalInRect(all)
        };
        edge.addClip();
        if let Some(picture) = &picture {
            picture.drawInRect(filling(picture, side));
        } else {
            let behind = hex(&own.color).unwrap_or_else(UIColor::grayColor);
            behind.setFill();
            edge.fill();
            write(&own.letters, side);
        }
    });
    match face.status {
        // The dot isn't cut off with the picture's corner.
        Some(status) => painted(side, move || {
            body.drawInRect(all);
            dot(status, side);
        }),
        None => body,
    }
}
