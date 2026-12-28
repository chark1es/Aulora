//! Machines that aren't there: a microphone that hums, speakers that listen, a
//! camera and a screen that show a colour. The tests and the M0e harness run
//! calls with these.

use std::{
    f32::consts::TAU,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use crate::{
    audio::{
        AudioSink, FRAME,
        device::{
            AudioHost, Broken, Device, DeviceError, DeviceList, InputSink, OpenStream, OutputSource,
        },
    },
    camera::{CameraHost, CameraSink, OpenCamera},
    share::{
        Capture, Permission, ShareError, ShareEvent, ShareHost, ShareSink, ShareSource, SourceId,
        SourceKind, SystemAudio, SystemSound,
    },
    video::{I420Frame, Layer, Picture, ShareProfile},
};

const RATE: usize = 48_000;

/// Runs `step` at a steady pace until it is dropped.
struct Ticker(Arc<AtomicBool>);

impl Ticker {
    fn start(period: Duration, mut step: impl FnMut() + Send + 'static) -> Self {
        let running = Arc::new(AtomicBool::new(true));
        let flag = Arc::clone(&running);
        thread::spawn(move || {
            let mut next = Instant::now();
            while flag.load(Ordering::Relaxed) {
                step();
                next += period;
                match next.checked_duration_since(Instant::now()) {
                    Some(wait) => thread::sleep(wait),
                    // Far behind, as after a pause of the whole machine.
                    None if next.elapsed() > Duration::from_secs(1) => next = Instant::now(),
                    None => {}
                }
            }
        });
        Self(running)
    }
}

impl Drop for Ticker {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

/// How strong one frequency is in `samples`, from 0 to its amplitude.
pub fn tone_strength(samples: &[f32], hz: f32) -> f32 {
    let (mut re, mut im) = (0.0, 0.0);
    for (index, sample) in samples.iter().enumerate() {
        let phase = TAU * hz * index as f32 / RATE as f32;
        re += sample * phase.cos();
        im += sample * phase.sin();
    }
    2.0 * (re * re + im * im).sqrt() / samples.len().max(1) as f32
}

/// A microphone that hums at one pitch, and speakers that remember the last
/// second they played.
pub struct ToneAudio {
    hz: f32,
    heard: Arc<Mutex<Vec<f32>>>,
}

impl ToneAudio {
    pub fn new(hz: f32) -> Self {
        Self {
            hz,
            heard: Arc::default(),
        }
    }

    /// How strongly `hz` sounded in the last second.
    pub fn heard(&self, hz: f32) -> f32 {
        tone_strength(&lock(&self.heard), hz)
    }
}

impl AudioHost for ToneAudio {
    fn devices(&self) -> DeviceList {
        let device = |id: &str| Device {
            id: id.into(),
            name: format!("Synthetic {id}"),
        };
        DeviceList {
            inputs: vec![device("microphone")],
            outputs: vec![device("speakers")],
            default_input: Some("microphone".into()),
            default_output: Some("speakers".into()),
        }
    }

    fn open_input(&self, _: Option<&str>, mut sink: InputSink) -> Result<OpenStream, DeviceError> {
        let hz = self.hz;
        let mut at = 0_u64;
        let ticker = Ticker::start(Duration::from_millis(10), move || {
            let frame: [f32; FRAME] = std::array::from_fn(|index| {
                let time = (at + index as u64) % RATE as u64;
                0.3 * (TAU * hz * time as f32 / RATE as f32).sin()
            });
            at += FRAME as u64;
            sink.write(&frame, 1);
        });
        Ok(OpenStream {
            rate: RATE as u32,
            broken: Broken::default(),
            keep: Box::new(ticker),
        })
    }

    fn open_output(
        &self,
        _: Option<&str>,
        mut source: OutputSource,
    ) -> Result<OpenStream, DeviceError> {
        let heard = Arc::clone(&self.heard);
        let ticker = Ticker::start(Duration::from_millis(10), move || {
            let mut frame = [0.0; FRAME];
            source.fill(&mut frame, 1);
            let mut heard = lock(&heard);
            heard.extend(frame);
            let old = heard.len().saturating_sub(RATE);
            heard.drain(..old);
        });
        Ok(OpenStream {
            rate: RATE as u32,
            broken: Broken::default(),
            keep: Box::new(ticker),
        })
    }
}

/// A camera that shows one colour behind a bar that moves, so that the encoder
/// has work to do.
pub struct ColourCamera {
    pub rgb: [u8; 3],
    /// Setting it is pulling the plug.
    pub unplugged: Broken,
    frames: Arc<AtomicU64>,
}

impl ColourCamera {
    pub fn new(rgb: [u8; 3]) -> Self {
        Self {
            rgb,
            unplugged: Broken::default(),
            frames: Arc::default(),
        }
    }

    pub fn frames(&self) -> u64 {
        self.frames.load(Ordering::Relaxed)
    }
}

impl CameraHost for ColourCamera {
    fn devices(&self) -> Vec<Device> {
        vec![Device {
            id: "camera".into(),
            name: "Synthetic camera".into(),
        }]
    }

    fn open(
        &self,
        _: Option<&str>,
        size: Layer,
        mut sink: CameraSink,
    ) -> Result<OpenCamera, DeviceError> {
        let (width, height) = (size.width, size.height);
        let row: Vec<u8> = self.rgb.repeat(width as usize);
        let mut plain = I420Frame::default();
        plain.read_rgb(width, height, &row.repeat(height as usize), 3, [0, 1, 2]);
        let mut frame = plain.clone();
        let frames = Arc::clone(&self.frames);
        let period = Duration::from_secs(1) / size.frame_rate.max(1);
        let ticker = Ticker::start(period, move || {
            let count = frames.fetch_add(1, Ordering::Relaxed) as usize;
            frame.clone_from(&plain);
            // The bar stays in the upper quarter, away from what tests look at.
            let left = count * 8 % (width as usize * 7 / 8);
            for line in frame
                .y
                .chunks_exact_mut(width as usize)
                .take(height as usize / 4)
            {
                line[left..left + width as usize / 8].fill(235);
            }
            sink(&mut frame);
        });
        Ok(OpenCamera {
            broken: self.unplugged.clone(),
            keep: Box::new(ticker),
        })
    }
}

/// Numbers that look random and are the same every time.
struct Random(u64);

impl Random {
    fn bits(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// From -1 to 1, and more often near 0.
    fn centred(&mut self) -> f32 {
        let bits = self.bits();
        ((bits & 0xffff) as f32 + ((bits >> 16) & 0xffff) as f32) / 65_535.0 - 1.0
    }
}

/// A soft random pattern. Its blobs are `cell` pixels wide.
struct Blobs {
    cell: f32,
    across: usize,
    grid: Vec<f32>,
}

impl Blobs {
    fn new(random: &mut Random, width: usize, height: usize, cell: f32) -> Self {
        let across = (width as f32 / cell) as usize + 2;
        let down = (height as f32 / cell) as usize + 2;
        Self {
            cell,
            across,
            grid: (0..across * down).map(|_| random.centred()).collect(),
        }
    }

    fn at(&self, x: usize, y: usize) -> f32 {
        let (x, y) = (x as f32 / self.cell, y as f32 / self.cell);
        let (column, row) = (x as usize, y as usize);
        let ease = |t: f32| t * t * (3.0 - 2.0 * t);
        let (right, down) = (ease(x.fract()), ease(y.fract()));
        let corner = |row: usize, column: usize| self.grid[row * self.across + column];
        let blend = |row| corner(row, column) * (1.0 - right) + corner(row, column + 1) * right;
        blend(row) * (1.0 - down) + blend(row + 1) * down
    }
}

/// One plane of a picture, and how much of the person covers each pixel.
struct Plane {
    width: usize,
    room: Vec<f32>,
    person: Vec<f32>,
    cover: Vec<f32>,
}

impl Plane {
    /// The person moved by `(dx, dy)` in front of the room, with sensor noise.
    fn draw(&self, out: &mut [u8], (dx, dy): (f32, f32), noise: &[f32], random: &mut Random) {
        let height = self.room.len() / self.width;
        let (left, up) = (dx.floor(), dy.floor());
        let (right, down) = (dx - left, dy - up);
        for (y, row) in out.chunks_exact_mut(self.width).enumerate() {
            let above = (y as isize - up as isize).clamp(1, height as isize - 1) as usize;
            let mut grain = random.bits() as usize;
            for (x, pixel) in row.iter_mut().enumerate() {
                let before =
                    (x as isize - left as isize).clamp(1, self.width as isize - 1) as usize;
                let at = above * self.width + before;
                let moved = |plane: &[f32]| {
                    let top =
                        plane[at - self.width - 1] * right + plane[at - self.width] * (1.0 - right);
                    let low = plane[at - 1] * right + plane[at] * (1.0 - right);
                    top * down + low * (1.0 - down)
                };
                let cover = moved(&self.cover);
                let room = self.room[y * self.width + x];
                grain = (grain + 1) % noise.len();
                let value = room + (moved(&self.person) - room) * cover + noise[grain];
                *pixel = value.clamp(16.0, 235.0) as u8;
            }
        }
    }
}

/// How many pictures [`PersonCamera`] repeats: 1.6 seconds at 30 a second.
const LOOP: usize = 48;

/// A camera that shows what a webcam gives an encoder to do: a still room with
/// some detail, a figure in front that sways and waves, and sensor noise. It is
/// drawn from a seed, so there is nobody in it.
///
/// The pictures are drawn beforehand and take about 66 MB at 720p. Playing them
/// costs a copy.
pub struct PersonCamera {
    seed: u64,
    size: (u32, u32),
    frames: Arc<Vec<I420Frame>>,
}

impl PersonCamera {
    /// Another size than this has to be drawn when the camera opens.
    pub fn new(seed: u64, width: u32, height: u32) -> Self {
        Self {
            seed,
            size: (width, height),
            frames: Arc::new(draw_person(seed, width, height)),
        }
    }
}

impl CameraHost for PersonCamera {
    fn devices(&self) -> Vec<Device> {
        vec![Device {
            id: "camera".into(),
            name: "Synthetic person".into(),
        }]
    }

    fn open(
        &self,
        _: Option<&str>,
        size: Layer,
        mut sink: CameraSink,
    ) -> Result<OpenCamera, DeviceError> {
        let frames = if self.size == (size.width, size.height) {
            Arc::clone(&self.frames)
        } else {
            Arc::new(draw_person(self.seed, size.width, size.height))
        };
        let period = Duration::from_secs(1) / size.frame_rate.max(1);
        let mut frame = I420Frame::default();
        let mut next = 0;
        let ticker = Ticker::start(period, move || {
            frame.clone_from(&frames[next]);
            next = (next + 1) % frames.len();
            sink(&mut frame);
        });
        Ok(OpenCamera {
            broken: Broken::default(),
            keep: Box::new(ticker),
        })
    }
}

fn draw_person(seed: u64, width: u32, height: u32) -> Vec<I420Frame> {
    let random = &mut Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let (across, down) = (width as usize, height as usize);
    // Everything below is written for 1280 by 720.
    let scale = height as f32 / 720.0;
    let mut blobs = |cell: f32| Blobs::new(random, across, down, (cell * scale).max(1.5));
    let (wide, middle, fine) = (blobs(180.0), blobs(40.0), blobs(7.0));
    let (skin, hair, cloth) = (blobs(30.0), blobs(3.0), blobs(5.0));

    let mut luma = Plane {
        width: across,
        room: Vec::with_capacity(across * down),
        person: Vec::with_capacity(across * down),
        cover: Vec::with_capacity(across * down),
    };
    let (mut blue, mut red) = (vec![], vec![]);
    // Distance from the edge of an ellipse: 1 in its middle, 0 on the edge.
    let inside = |x: f32, y: f32, middle: (f32, f32), radius: (f32, f32)| {
        let (x, y) = ((x - middle.0) / radius.0, (y - middle.1) / radius.1);
        1.0 - (x * x + y * y).sqrt()
    };
    for y in 0..down {
        for x in 0..across {
            let from_middle = (x as f32 - across as f32 / 2.0) / scale;
            let line = y as f32 / scale;
            // A wall with a shelf, a picture frame and a window.
            let shelf = if (430.0..442.0).contains(&line) {
                -40.0
            } else {
                0.0
            };
            let frame = f32::from(from_middle.abs() > 330.0 && (90.0..300.0).contains(&line));
            luma.room.push(
                118.0
                    + 28.0 * wide.at(x, y)
                    + 14.0 * middle.at(x, y)
                    + 9.0 * fine.at(x, y)
                    + shelf
                    + frame * (30.0 + 25.0 * middle.at(x, y)),
            );
            let head = inside(from_middle, line, (0.0, 270.0), (105.0, 145.0));
            let face = inside(from_middle, line, (0.0, 300.0), (85.0, 110.0));
            let body = inside(from_middle, line, (0.0, 760.0), (330.0, 330.0));
            let (value, tint) = if face > 0.0 {
                let eyes = inside(from_middle.abs(), line, (34.0, 275.0), (16.0, 8.0)) > 0.0;
                let value = 160.0 + 18.0 * skin.at(x, y) + 6.0 * cloth.at(x, y);
                (if eyes { 60.0 } else { value }, (-14.0, 22.0))
            } else if head > 0.0 {
                (52.0 + 22.0 * hair.at(x, y), (-4.0, 6.0))
            } else {
                let stripe = if ((line / 14.0) as u32).is_multiple_of(2) {
                    16.0
                } else {
                    -16.0
                };
                (88.0 + stripe + 14.0 * cloth.at(x, y), (16.0, -8.0))
            };
            luma.person.push(value);
            // The edge is a few pixels wide, as through a lens.
            luma.cover.push((head.max(body) * 60.0).clamp(0.0, 1.0));
            if x.is_multiple_of(2) && y.is_multiple_of(2) {
                blue.push(128.0 + tint.0);
                red.push(128.0 + tint.1);
            }
        }
    }
    let half = across.div_ceil(2);
    let cover: Vec<f32> = luma
        .cover
        .chunks(across)
        .step_by(2)
        .flat_map(|row| row.iter().step_by(2).copied())
        .collect();
    let chroma = |person: Vec<f32>, room: f32| Plane {
        width: half,
        room: vec![room; person.len()],
        person,
        cover: cover.clone(),
    };
    let (blue, red) = (chroma(blue, 122.0), chroma(red, 133.0));

    // A prime length, so that the grain doesn't line up from row to row.
    let grain = |random: &mut Random, strength: f32| -> Vec<f32> {
        (0..65_521).map(|_| random.centred() * strength).collect()
    };
    let (coarse, faint) = (grain(random, 6.0), grain(random, 3.0));
    (0..LOOP)
        .map(|index| {
            let turn = TAU * index as f32 / LOOP as f32;
            let sway = (16.0 * scale * turn.sin(), 6.0 * scale * (2.0 * turn).sin());
            let mut frame = I420Frame::new(width, height);
            luma.draw(&mut frame.y, sway, &coarse, random);
            let sway = (sway.0 / 2.0, sway.1 / 2.0);
            blue.draw(&mut frame.u, sway, &faint, random);
            red.draw(&mut frame.v, sway, &faint, random);
            // A hand that waves beside the shoulder, and a mouth that talks.
            let middle = across as f32 / 2.0;
            let hand = (
                middle + scale * (250.0 + 70.0 * (2.0 * turn).sin()),
                scale * (430.0 + 30.0 * turn.cos()),
            );
            let open = 4.0 + 12.0 * (3.0 * turn).sin().abs();
            let mouth = (middle + scale * 16.0 * turn.sin(), scale * 355.0);
            for (spot, radius, value) in [
                (hand, (48.0 * scale, 62.0 * scale), 165.0),
                (mouth, (30.0 * scale, open * scale), 70.0),
            ] {
                let rows = (spot.1 - radius.1).max(0.0) as usize..(spot.1 + radius.1) as usize;
                let columns = (spot.0 - radius.0).max(0.0) as usize..(spot.0 + radius.0) as usize;
                for y in rows.start..rows.end.min(down) {
                    for x in columns.start..columns.end.min(across) {
                        if inside(x as f32, y as f32, spot, radius) > 0.0 {
                            let detail = 12.0 * cloth.at(x, y) + 6.0 * random.centred();
                            frame.y[y * across + x] = (value + detail) as u8;
                        }
                    }
                }
            }
            frame
        })
        .collect()
}

/// One screen of one colour, with sound at one pitch.
pub struct ColourScreen {
    pub bgr: [u8; 3],
    pub hz: f32,
    /// Setting it takes the sound output away.
    pub muted_system: Broken,
}

impl ShareHost for ColourScreen {
    fn permission(&self, _: bool) -> Permission {
        Permission::Granted
    }
    fn open_settings(&self) -> Result<(), ShareError> {
        Ok(())
    }
    fn sources(&self) -> Result<Vec<ShareSource>, ShareError> {
        Ok(vec![ShareSource {
            id: SourceId::Screen(1),
            kind: SourceKind::Screen,
            name: "Synthetic screen".into(),
            preview: None,
        }])
    }
    fn start(
        &self,
        source: SourceId,
        profile: ShareProfile,
        mut sink: ShareSink,
    ) -> Result<Capture, ShareError> {
        if source != SourceId::Screen(1) {
            return Err(ShareError::Gone);
        }
        let (width, height) = (1280.min(profile.width), 720.min(profile.height));
        let [blue, green, red] = self.bgr;
        let data = [blue, green, red, 0].repeat((width * height) as usize);
        let period = Duration::from_secs(1) / profile.frame_rate.max(1);
        Ok(Box::new(Ticker::start(period, move || {
            sink(ShareEvent::Picture(Picture::Bgra {
                width,
                height,
                stride: width as usize * 4,
                data: &data,
            }));
        })))
    }
    fn system_audio(&self) -> SystemAudio {
        SystemAudio::WithoutCall
    }
    fn start_audio(&self, sink: Arc<dyn AudioSink>) -> Result<SystemSound, ShareError> {
        let hz = self.hz;
        let mut at = 0_u64;
        let ticker = Ticker::start(Duration::from_millis(10), move || {
            let frame: [i16; FRAME * 2] = std::array::from_fn(|index| {
                let time = (at + index as u64 / 2) % RATE as u64;
                (8_000.0 * (TAU * hz * time as f32 / RATE as f32).sin()) as i16
            });
            at += FRAME as u64;
            sink.push(&frame);
        });
        Ok(SystemSound {
            kind: SystemAudio::WithoutCall,
            broken: self.muted_system.clone(),
            keep: Box::new(ticker),
        })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_is_found_at_its_own_pitch_only() {
        let hum: Vec<f32> = (0..RATE)
            .map(|index| 0.5 * (TAU * 440.0 * index as f32 / RATE as f32).sin())
            .collect();
        assert!((tone_strength(&hum, 440.0) - 0.5).abs() < 0.01);
        assert!(tone_strength(&hum, 660.0) < 0.01);
        assert_eq!(tone_strength(&[], 440.0), 0.0);
    }

    /// The mean difference between two pictures inside a box.
    fn change(a: &I420Frame, b: &I420Frame, x: usize, y: usize) -> f32 {
        let total: u32 = (y..y + 20)
            .flat_map(|y| (x..x + 20).map(move |x| y * a.width as usize + x))
            .map(|at| u32::from(a.y[at].abs_diff(b.y[at])))
            .sum();
        total as f32 / 400.0
    }

    #[test]
    fn the_person_moves_in_a_noisy_room_the_same_way_every_time() {
        let frames = draw_person(7, 320, 180);
        assert_eq!(frames.len(), LOOP);
        assert!(frames == draw_person(7, 320, 180), "the seed decides");
        assert!(frames != draw_person(8, 320, 180));
        // The corner has only noise. The shoulders move past their edge.
        let still = change(&frames[0], &frames[12], 5, 150);
        assert!((1.0..5.0).contains(&still), "{still}");
        let moving = (60..240)
            .step_by(20)
            .map(|x| change(&frames[12], &frames[36], x, 60))
            .fold(0.0, f32::max);
        assert!(moving > still * 2.0, "{moving} against {still}");
        // It ends where it began, so that the loop has no jump.
        let jump = change(&frames[LOOP - 1], &frames[0], 150, 60);
        assert!(jump < moving, "{jump} against {moving}");
    }
}
