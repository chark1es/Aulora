//! The body in one of ten shapes, and eyes that always fit into it.

use std::f64::consts::PI;

use crate::traits::Traits;

/// With up to two digits behind the point, as JavaScript writes it.
pub fn number(text: &mut String, value: f64) {
    let hundredths = (value * 100.0 + 0.5).floor() as i64;
    if hundredths < 0 {
        text.push('-');
    }
    let hundredths = hundredths.unsigned_abs();
    text.push_str(&(hundredths / 100).to_string());
    let rest = hundredths % 100;
    if rest > 0 {
        text.push('.');
        text.push(char::from(b'0' + (rest / 10) as u8));
        if !rest.is_multiple_of(10) {
            text.push(char::from(b'0' + (rest % 10) as u8));
        }
    }
}

/// The text of a path.
#[derive(Default)]
struct Path(String);

impl Path {
    /// A command with its points.
    fn to(&mut self, command: char, points: &[(f64, f64)]) {
        self.0.push(command);
        for (at, (x, y)) in points.iter().enumerate() {
            if at > 0 {
                self.0.push(' ');
            }
            number(&mut self.0, *x);
            self.0.push(' ');
            number(&mut self.0, *y);
        }
    }

    /// A command with one number.
    fn along(&mut self, command: char, value: f64) {
        self.0.push(command);
        number(&mut self.0, value);
    }

    fn end(mut self) -> String {
        self.0.push('Z');
        self.0
    }
}

pub struct Circle {
    pub x: f64,
    pub y: f64,
    pub r: f64,
}

/// Everything there is to draw. All of the body has one colour, so its parts become one.
pub struct Figure {
    pub circles: Vec<Circle>,
    pub body: Vec<String>,
    pub eyes: [String; 2],
}

#[derive(Clone, Copy)]
struct Oval {
    x: f64,
    y: f64,
    rx: f64,
    ry: f64,
}

impl Oval {
    /// The same in the middle of it, so many times as large.
    fn times(self, by: f64) -> Self {
        Self {
            rx: self.rx * by,
            ry: self.ry * by,
            ..self
        }
    }

    /// From an ellipse with `n` = 2 to nearly a rectangle with 6. `turn` is in degrees.
    fn squared(self, n: f64, turn: f64) -> String {
        let bend = ((8.0 * 2_f64.powf(-1.0 / n) - 4.0) / 3.0).min(1.0);
        let (a, b) = (self.rx, self.ry);
        let (ak, bk) = (a * bend, b * bend);
        let (sin, cos) = (turn * PI / 180.0).sin_cos();
        let at = |(x, y): (f64, f64)| (self.x + x * cos - y * sin, self.y + x * sin + y * cos);
        let mut path = Path::default();
        path.to('M', &[at((a, 0.0))]);
        for curve in [
            [(a, bk), (ak, b), (0.0, b)],
            [(-ak, b), (-a, bk), (-a, 0.0)],
            [(-a, -bk), (-ak, -b), (0.0, -b)],
            [(ak, -b), (a, -bk), (a, 0.0)],
        ] {
            path.to('C', &curve.map(at));
        }
        path.end()
    }

    /// A smooth line through points around it, each so many times as far away.
    fn pebble(self, distances: &[f64]) -> String {
        let count = distances.len();
        let points: Vec<(f64, f64)> = distances
            .iter()
            .enumerate()
            .map(|(at, distance)| {
                let angle = 2.0 * PI * at as f64 / count as f64;
                (
                    self.x + self.rx * distance * angle.cos(),
                    self.y + self.ry * distance * angle.sin(),
                )
            })
            .collect();
        let point = |at: usize| points[at % count];
        let mut path = Path::default();
        path.to('M', &[point(0)]);
        for at in 0..count {
            let (before, from) = (point(at + count - 1), point(at));
            let (to, after) = (point(at + 1), point(at + 2));
            let curve = [
                (
                    from.0 + (to.0 - before.0) / 6.0,
                    from.1 + (to.1 - before.1) / 6.0,
                ),
                (
                    to.0 - (after.0 - from.0) / 6.0,
                    to.1 - (after.1 - from.1) / 6.0,
                ),
                to,
            ];
            path.to('C', &curve);
        }
        path.end()
    }

    /// With so many sides, a corner at the top, and `round` corners.
    fn corners(self, sides: usize, round: f64, turn: f64) -> String {
        let start = turn * PI / 180.0 - PI / 2.0;
        let corner = |at: usize| {
            let angle = start + 2.0 * PI * (at % sides) as f64 / sides as f64;
            (
                self.x + self.rx * angle.cos(),
                self.y + self.ry * angle.sin(),
            )
        };
        // Where the rounding begins on the side from one corner to another.
        let cut = |from: usize, to: usize| {
            let (from, to) = (corner(from), corner(to));
            let by = round / 2.0;
            (from.0 + (to.0 - from.0) * by, from.1 + (to.1 - from.1) * by)
        };
        let mut path = Path::default();
        path.to('M', &[cut(0, sides - 1)]);
        for at in 0..sides {
            path.to('Q', &[corner(at), cut(at, at + 1)]);
            path.to('L', &[cut(at + 1, at)]);
        }
        path.end()
    }

    fn rectangle(self) -> String {
        let (left, right) = (self.x - self.rx, self.x + self.rx);
        let mut path = Path::default();
        path.to('M', &[(left, self.y - self.ry)]);
        path.along('H', right);
        path.along('V', self.y + self.ry);
        path.along('H', left);
        path.end()
    }

    /// The point of a drop on top of it, `tip` times as high as it is.
    fn tip(self, tip: f64) -> String {
        let side = self.rx * (1.0 - 1.0 / (tip * tip)).sqrt();
        let foot = self.y - self.ry / tip;
        let top = self.y - tip * self.ry;
        let (near, high) = (side * 0.14, foot + 0.86 * (top - foot));
        let mut path = Path::default();
        path.to('M', &[(self.x - side, foot)]);
        path.to('L', &[(self.x - near, high)]);
        path.to('Q', &[(self.x, top), (self.x + near, high)]);
        path.to('L', &[(self.x + side, foot)]);
        path.end()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Round,
    Pebble,
    Boxy,
    Capsule,
    Nub,
    Cloud,
    Drop,
    Hexagon,
    Sun,
    Triangle,
}

/// Up to which number a shape is taken, and how much of the picture its body has.
const SHAPES: [(f64, Shape, f64); 10] = [
    (0.22, Shape::Round, 1.0),
    (0.48, Shape::Pebble, 0.98),
    (0.6, Shape::Boxy, 0.86),
    (0.7, Shape::Capsule, 1.02),
    (0.79, Shape::Nub, 0.88),
    (0.86, Shape::Cloud, 0.78),
    (0.915, Shape::Drop, 0.78),
    (0.95, Shape::Hexagon, 1.05),
    (0.98, Shape::Sun, 0.7),
    (1.0, Shape::Triangle, 1.15),
];

impl Figure {
    pub fn of(traits: &Traits) -> Self {
        let wanted = traits.at("shape");
        let found = SHAPES.iter().find(|(edge, ..)| wanted < *edge);
        let (_, shape, part) = *found.unwrap_or(&SHAPES[9]);
        let radius = traits.between("body.r", 31.0, 38.0) * part;
        let mut body = Oval {
            x: 50.0 + traits.around("body.x", 1.5),
            y: 50.0 + traits.around("body.y", 1.5),
            rx: radius,
            ry: radius * traits.between("body.ratio", 0.92, 1.08),
        };
        let mut circles = vec![];
        let mut paths = vec![];
        // Where the eyes have to fit in.
        let face;
        match shape {
            Shape::Round | Shape::Nub | Shape::Sun => {
                face = body;
                match shape {
                    Shape::Nub => nubs(traits, body, &mut circles),
                    Shape::Sun => rays(traits, body, &mut circles),
                    _ => {}
                }
                paths.push(body.squared(traits.between("body.n", 1.9, 2.5), 0.0));
            }
            Shape::Boxy => {
                face = body;
                let turn = traits.between("body.rot", -20.0, 20.0);
                paths.push(body.squared(traits.between("body.n", 3.4, 6.0), turn));
            }
            Shape::Pebble | Shape::Cloud => {
                let points = 0..traits.count("body.pts", 6, 8);
                let distances = points.map(|at| 1.0 + traits.nth_around("body.r", at, 0.16));
                let distances: Vec<f64> = distances.collect();
                let nearest = distances.iter().copied().fold(f64::INFINITY, f64::min);
                face = body.times(nearest * 0.95);
                if shape == Shape::Cloud {
                    lobes(traits, body, &mut circles);
                }
                paths.push(body.pebble(&distances));
            }
            Shape::Capsule => {
                body.ry *= traits.between("capsule.squat", 0.55, 0.68);
                face = body.times(0.94);
                let half = body.rx - body.ry;
                for side in [-1.0, 1.0] {
                    circles.push(Circle {
                        x: body.x + side * half,
                        y: body.y,
                        r: body.ry,
                    });
                }
                paths.push(Oval { rx: half, ..body }.rectangle());
            }
            Shape::Drop => {
                body.y += 0.22 * body.ry;
                face = Oval {
                    y: body.y + body.ry * 0.05,
                    ..body.times(0.88)
                };
                paths.push(body.tip(traits.between("droplet.tip", 1.4, 1.65)));
                paths.push(body.squared(2.0, 0.0));
            }
            Shape::Hexagon => {
                face = body.times(0.84);
                let turn = traits.between("body.rot", -12.0, 12.0);
                paths.push(body.corners(6, traits.between("poly.round", 0.24, 0.5), turn));
            }
            Shape::Triangle => {
                face = Oval {
                    x: body.x,
                    y: body.y + body.ry * 0.1,
                    rx: body.rx * 0.54,
                    ry: body.ry * 0.36,
                };
                let turn = traits.between("body.rot", -5.0, 5.0);
                paths.push(body.corners(3, traits.between("poly.round", 0.24, 0.5), turn));
            }
        }
        Self {
            circles,
            body: paths,
            eyes: eyes(traits, body, face),
        }
    }
}

fn nubs(traits: &Traits, body: Oval, circles: &mut Vec<Circle>) {
    for at in 0..traits.count("nub.n", 1, 2) {
        let angle = traits.nth("nub.a", at, 0.0, 2.0 * PI);
        circles.push(Circle {
            x: body.x + angle.cos() * body.rx * 0.88,
            y: body.y + angle.sin() * body.rx * 0.88,
            r: body.rx * traits.nth("nub.r", at, 0.24, 0.4),
        });
    }
}

fn rays(traits: &Traits, body: Oval, circles: &mut Vec<Circle>) {
    let count = traits.count("sun.n", 6, 9);
    let far = body.rx * traits.between("sun.dist", 1.0, 1.08);
    let r = body.rx * traits.between("sun.r", 0.2, 0.26);
    let start = traits.between("sun.rot", 0.0, 2.0 * PI);
    for at in 0..count {
        let angle = start + 2.0 * PI * at as f64 / count as f64;
        circles.push(Circle {
            x: body.x + angle.cos() * far,
            y: body.y + angle.sin() * far,
            r,
        });
    }
}

/// On the upper half.
fn lobes(traits: &Traits, body: Oval, circles: &mut Vec<Circle>) {
    let count = traits.count("cloud.n", 4, 6);
    for at in 0..count {
        let angle = PI + PI * (at as f64 + 0.5) / count as f64;
        circles.push(Circle {
            x: body.x + angle.cos() * body.rx * 0.8,
            y: body.y + angle.sin() * body.rx * 0.5,
            r: body.rx * traits.nth("cloud.r", at, 0.44, 0.62),
        });
    }
}

fn eyes(traits: &Traits, body: Oval, face: Oval) -> [String; 2] {
    let wide = traits.between("eye.rx", 0.075, 0.105) * body.rx;
    let ratio = traits.between("eye.ratio", 1.9, 3.2);
    // The right one can be larger, smaller or longer.
    let scale = traits.between("eye.scale", 0.78, 1.24);
    let stretch = traits.between("eye.stretch", 0.85, 1.18);
    let space = traits.between("eye.gap", 0.1, 0.24) * body.rx;
    let widest = wide * scale.max(1.0);
    let tallest = wide * ratio * (scale * stretch).max(1.0);
    let gap = widest + body.rx * 0.03 + space;

    let look = traits.around("gaze.x", 0.09) * face.rx;
    let up = traits.between("gaze.y", -0.2, 0.08) * face.ry;
    let lower = traits.around("eye.dy", 0.04) * face.ry;
    let reach = widest.hypot(tallest);
    let across = (look.abs() + gap + reach) / face.rx;
    let along = (up.abs() + lower.abs() + reach) / face.ry;
    let need = across.hypot(along);
    // Smaller as a whole where they wouldn't fit.
    let fit = if need > 0.9 { 0.9 / need } else { 1.0 };

    let rx = wide * fit;
    let ry = rx * ratio;
    let gap = gap * fit;
    let room = (space / tallest).clamp(0.0, 1.0);
    let most = (room.asin() * 180.0 / PI).min(12.0);
    let lean = traits.between("eye.lean", -1.0, 1.0) * most;
    let other = (lean + traits.around("eye.lean2", 3.5)).clamp(-12.0, 12.0);

    let (x, y) = (face.x + look * fit, face.y + up * fit);
    let n = traits.between("eye.n", 3.5, 6.0);
    let left = Oval {
        x: x - gap,
        y,
        rx,
        ry,
    };
    let right = Oval {
        x: x + gap,
        y: y + lower * fit,
        rx: rx * scale,
        ry: ry * scale * stretch,
    };
    [left.squared(n, lean), right.squared(n, other)]
}
