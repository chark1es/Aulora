//! A person or a workspace as a small picture: an uploaded one or a generated one, and a dot
//! that says whether they are there. It is drawn for light or for dark, so draw it again when
//! that changes.
use std::ptr::NonNull;

use aulora_api::people::Status;
use aulora_screens::avatars::{Circle, Drawing, Part, Step};
use aulora_screens::view::Face;
use aulora_tokens::Scheme;
use aulora_ui_uikit::theme::{color, fixed};
use block2::RcBlock;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_core_graphics::CGBlendMode;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_ui_kit::{
    UIBezierPath, UIColor, UIGraphicsImageRenderer, UIGraphicsImageRendererContext, UIImage,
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

/// One color of a generated picture. Its places are hundredths of the side.
fn part(part: &Part, side: f64) {
    let scale = side / 100.;
    let point = |[x, y]: [f64; 2]| NSPoint::new(x * scale, y * scale);
    let [red, green, blue] = part.color.map(|channel| f64::from(channel) / 255.);
    UIColor::colorWithRed_green_blue_alpha(red, green, blue, 1.).setFill();
    for Circle { x, y, r } in &part.circles {
        let round = square(point([x - r, y - r]), 2. * r * scale);
        UIBezierPath::bezierPathWithOvalInRect(round).fill();
    }
    for steps in &part.paths {
        let path = UIBezierPath::bezierPath();
        for step in steps {
            match *step {
                Step::Move(to) => path.moveToPoint(point(to)),
                Step::Line(to) => path.addLineToPoint(point(to)),
                Step::Quad([bend, to]) => {
                    path.addQuadCurveToPoint_controlPoint(point(to), point(bend));
                }
                Step::Cubic([first, second, to]) => {
                    path.addCurveToPoint_controlPoint1_controlPoint2(
                        point(to),
                        point(first),
                        point(second),
                    );
                }
                Step::Close => path.closePath(),
            }
        }
        path.fill();
    }
}

/// Each has a shape of its own, for whoever can't tell the colors apart.
fn dot(status: Status, side: f64) {
    let wide = side * DOT;
    let corner = side - wide;
    let round = |from: f64, share: f64| {
        let at = corner + wide * from;
        UIBezierPath::bezierPathWithOvalInRect(square(NSPoint::new(at, at), wide * share))
    };
    let cut = |path: &UIBezierPath| path.fillWithBlendMode_alpha(CGBlendMode::Clear, 1.);
    // A gap between it and the picture, whatever is behind both.
    cut(&round(-0.15, 1.3));
    let colors = Scheme::Light.palette();
    let color = match status {
        Status::Online => colors.success,
        Status::Idle => colors.away,
        Status::Dnd => colors.danger,
        Status::Offline => colors.control,
    };
    fixed(color).setFill();
    round(0., 1.).fill();
    match status {
        Status::Online => {}
        // A moon.
        Status::Idle => cut(&round(-0.25, 0.85)),
        // A bar.
        Status::Dnd => {
            let at = NSPoint::new(corner + wide * 0.2, corner + wide * 0.41);
            let bar = NSRect::new(at, NSSize::new(wide * 0.6, wide * 0.18));
            cut(&UIBezierPath::bezierPathWithRect(bar));
        }
        // A ring.
        Status::Offline => cut(&round(0.25, 0.5)),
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
            color(|p| p.surface_3).setFill();
            edge.fill();
            let Drawing { body, eyes } = own.drawing();
            part(&body, side);
            part(&eyes, side);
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
