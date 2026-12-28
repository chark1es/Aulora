//! The network of Google's Selfie Segmenter for wide pictures: a small MobileNetV3 that
//! looks at ever smaller copies, and a way back up that puts the edges in from each. The
//! comments have the size in pixels, and the depth.
use crate::{
    HEIGHT, WIDTH,
    layers::{Around, LANES, Lane, Map, Mix, edge, inside, share},
    weights::Reader,
};

/// The colours of the 3 by 3 pixels around each other pixel.
const SEEN: usize = 3 * 3 * 3;

fn lanes(values: usize) -> usize {
    values / LANES
}

fn mix(reader: &mut Reader, inputs: usize, outputs: usize) -> Mix {
    Mix::read(reader, inputs, lanes(outputs))
}

/// How much each of the values counts in this picture, by their means.
struct Attention(Mix, Mix);

impl Attention {
    fn read(reader: &mut Reader, depth: usize, narrow: usize) -> Self {
        Self(mix(reader, depth, narrow), mix(reader, narrow, depth))
    }

    fn by(&self, means: &Map) -> Vec<Lane> {
        let narrow = self.0.of(means).positive();
        self.1.of(&narrow).shares().values
    }
}

/// What it does with each value after a step.
type Curve = fn(Map) -> Map;

/// Spreads the values out, looks around in each, and brings them together again.
struct Block {
    curve: Curve,
    spread: Mix,
    around: Around,
    attention: Option<Attention>,
    gather: Mix,
}

/// `depth` is what comes in, what it is spread to, and what goes out.
struct Shape {
    depth: [usize; 3],
    side: usize,
    step: usize,
    /// How narrow the attention is. 0 is for none.
    narrow: usize,
    curve: Curve,
}

impl Block {
    fn read(reader: &mut Reader, shape: &Shape) -> Self {
        let [from, spread, to] = shape.depth;
        let narrow = shape.narrow;
        Self {
            curve: shape.curve,
            spread: mix(reader, from, spread),
            around: Around::read(reader, lanes(spread), shape.side, shape.step),
            attention: (narrow > 0).then(|| Attention::read(reader, spread, narrow)),
            gather: mix(reader, spread, to),
        }
    }

    fn of(&self, map: &Map) -> Map {
        let spread = (self.curve)(self.spread.of(map));
        let mut seen = (self.curve)(self.around.of(&spread));
        if let Some(attention) = &self.attention {
            let weights = attention.by(&seen.mean());
            seen = seen.times(&weights);
        }
        self.gather.of(&seen)
    }
}

/// One step back up: what the smaller map knows, with the edges of the larger one.
struct Rise {
    enter: Mix,
    attention: Attention,
    settle: Mix,
    around: Around,
}

impl Rise {
    fn read(reader: &mut Reader, from: usize, depth: usize) -> Self {
        Self {
            enter: mix(reader, from, depth),
            attention: Attention::read(reader, depth, depth),
            settle: mix(reader, depth, depth),
            around: Around::read(reader, lanes(depth), 3, 1),
        }
    }

    fn of(&self, small: &Map, edges: Map) -> Map {
        let known = self.enter.of(&small.doubled());
        // Both together say what counts, and only the edges are weighed by it.
        let weights = self.attention.by(&edges.mean().plus(&known.mean()));
        let edges = edges.times(&weights).plus(&known);
        let settled = self.settle.of(&edges).positive();
        let seen = self.around.of(&settled).positive();
        seen.plus(&settled)
    }
}

pub struct Net {
    begin: Mix,
    first: Block,
    second: Block,
    third: Block,
    fourth: Block,
    deep: Vec<Block>,
    head: Mix,
    context: Mix,
    rises: [Rise; 3],
    end: Mix,
}

impl Net {
    pub fn read() -> Self {
        let mut reader = Reader::new();
        let r = &mut reader;
        let shape = |depth, side, step, narrow, curve| Shape {
            depth,
            side,
            step,
            narrow,
            curve,
        };
        let deep = |depth, narrow| shape([32, depth, 32], 5, 1, narrow, Map::swish);
        let net = Self {
            begin: mix(r, SEEN, 16),
            first: Block::read(r, &shape([16, 16, 16], 3, 2, 8, Map::positive)),
            second: Block::read(r, &shape([16, 72, 24], 3, 2, 0, Map::positive)),
            third: Block::read(r, &shape([24, 88, 24], 3, 1, 0, Map::positive)),
            fourth: Block::read(r, &shape([24, 96, 32], 5, 2, 24, Map::swish)),
            deep: [(128, 32), (128, 32), (96, 24), (96, 24)]
                .into_iter()
                .map(|(depth, narrow)| Block::read(r, &deep(depth, narrow)))
                .collect(),
            head: mix(r, 32, 128),
            context: mix(r, 32, 128),
            rises: [(128, 24), (24, 16), (16, 16)].map(|(from, to)| Rise::read(r, from, to)),
            end: mix(r, 16, LANES),
        };
        debug_assert!(reader.is_done());
        net
    }

    /// How sure it is of each pixel, from 0 to 1, in the order of the picture. `rgb` has
    /// [`SIZE`](crate::SIZE) pixels.
    pub fn run(&self, rgb: &[u8]) -> Vec<f32> {
        let begun = Map {
            width: WIDTH / 2,
            height: HEIGHT / 2,
            depth: lanes(16),
            values: self.begin.run(&seen(rgb)),
        };
        // 128 x 72, 16
        let whole = begun.swish();
        // 64 x 36, 16
        let half = self.first.of(&whole);
        // 32 x 18, 24
        let quarter = self.second.of(&half);
        let quarter = self.third.of(&quarter).plus(&quarter);
        // 16 x 9, 32
        let mut map = self.fourth.of(&quarter);
        for block in &self.deep {
            map = block.of(&map).plus(&map);
        }
        // 16 x 9, 128
        let context = self.context.of(&map.mean()).shares();
        let mut map = self.head.of(&map).positive().times(&context.values);
        for (rise, edges) in self.rises.iter().zip([quarter, half, whole]) {
            map = rise.of(&map, edges);
        }
        // Each of these pixels becomes four.
        let fours = self.end.of(&map);
        let mut sure = vec![0.0; WIDTH * HEIGHT];
        let rows = fours.values.chunks_exact(fours.width);
        // Two rows of the mask from each of these.
        let pairs = sure.as_chunks_mut::<{ WIDTH * 2 }>().0;
        for (rows, out) in rows.zip(pairs) {
            let (upper, lower) = out.split_at_mut(WIDTH);
            for (at, four) in rows.iter().enumerate() {
                let four = four.map(share);
                upper[at * 2..][..2].copy_from_slice(&four[..2]);
                lower[at * 2..][..2].copy_from_slice(&four[2..4]);
            }
        }
        sure
    }
}

/// What the first step sees: for every other pixel in every other row the nine around it.
/// There is black beyond the edge.
fn seen(rgb: &[u8]) -> Vec<f32> {
    let (width, height) = (WIDTH / 2, HEIGHT / 2);
    let (left, top) = (edge(WIDTH, width, 3, 2), edge(HEIGHT, height, 3, 2));
    let mut seen = Vec::with_capacity(width * height * SEEN);
    for y in 0..height {
        for x in 0..width {
            for (row, column) in (0..9).map(|at| (at / 3, at % 3)) {
                let row = inside(y * 2 + row, top, HEIGHT);
                let column = inside(x * 2 + column, left, WIDTH);
                let pixel = row.zip(column).map_or([0; 3], |(row, column)| {
                    let at = (row * WIDTH + column) * 3;
                    [rgb[at], rgb[at + 1], rgb[at + 2]]
                });
                seen.extend(pixel.map(|value| f32::from(value) / 255.0));
            }
        }
    }
    seen
}
