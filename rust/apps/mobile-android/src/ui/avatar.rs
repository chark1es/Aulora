//! The generated picture of a person or a workspace, painted once and then kept. Only for the
//! main thread, like everything that draws.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use aulora_screens::{
    avatars::{Drawing, Part, Step},
    view::Face,
};
use jni::{Env, errors::Result, refs::Global, sys::jint};

use crate::android::*;

/// So many are kept. A list shows a dozen at once.
const MOST: usize = 256;
/// A picture is described on so many units each way.
const UNITS: f32 = 100.;

type Painted = Rc<Global<Bitmap<'static>>>;
/// By what each is made from, whether that is a workspace, and the pixels of a side.
type Kept = HashMap<(String, bool, jint), Painted>;

thread_local! {
    static KEPT: RefCell<Kept> = RefCell::default();
}

/// Transparent, with `side` pixels each way.
pub fn of(env: &mut Env, face: &Face, side: jint) -> Result<Painted> {
    let key = (face.seed.clone(), face.is_square, side);
    if let Some(found) = KEPT.with_borrow(|kept| kept.get(&key).cloned()) {
        return Ok(found);
    }
    let painted = Rc::new(paint(env, &face.drawing(), side)?);
    // Dropping them calls Android, so nothing is borrowed then.
    let old = KEPT.with_borrow_mut(|kept| {
        let old = if kept.len() >= MOST {
            std::mem::take(kept)
        } else {
            Kept::new()
        };
        kept.insert(key, painted.clone());
        old
    });
    drop(old);
    Ok(painted)
}

fn paint(env: &mut Env, drawing: &Drawing, side: jint) -> Result<Global<Bitmap<'static>>> {
    let config = BitmapConfig::argb(env)?;
    let bitmap = Bitmap::create_bitmap(env, side, side, &config)?;
    let canvas = Canvas::new(env, &bitmap)?;
    let scale = side as f32 / UNITS;
    canvas.scale(env, scale, scale)?;
    for part in [&drawing.body, &drawing.eyes] {
        fill(env, &canvas, part)?;
    }
    env.new_global_ref(&bitmap)
}

fn fill(env: &mut Env, canvas: &Canvas, part: &Part) -> Result<()> {
    let paint = Paint::new(env)?;
    paint.set_anti_alias(env, true)?;
    let [red, green, blue] = part.color;
    paint.set_color(env, jint::from_be_bytes([0xff, red, green, blue]))?;
    for circle in &part.circles {
        let (x, y, r) = (circle.x as f32, circle.y as f32, circle.r as f32);
        canvas.draw_circle(env, x, y, r, &paint)?;
    }
    for steps in &part.paths {
        let curve = Curve::new(env)?;
        for step in steps {
            let at = |point: &[f64; 2]| (point[0] as f32, point[1] as f32);
            match step {
                Step::Move(to) => {
                    let (x, y) = at(to);
                    curve.move_to(env, x, y)?;
                }
                Step::Line(to) => {
                    let (x, y) = at(to);
                    curve.line_to(env, x, y)?;
                }
                Step::Quad([bend, to]) => {
                    let ((a, b), (x, y)) = (at(bend), at(to));
                    curve.quad_to(env, a, b, x, y)?;
                }
                Step::Cubic([first, second, to]) => {
                    let ((a, b), (c, d), (x, y)) = (at(first), at(second), at(to));
                    curve.cubic_to(env, a, b, c, d, x, y)?;
                }
                Step::Close => curve.close(env)?,
            }
        }
        canvas.draw_path(env, &curve, &paint)?;
    }
    Ok(())
}
