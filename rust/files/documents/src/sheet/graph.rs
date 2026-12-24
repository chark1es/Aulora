//! Which formulas a change reaches. Each sheet's possible changes are indexed
//! by column and then row, in two nested segment trees, so that a reference of
//! any size subscribes to a few nodes and a change wakes each node once: the
//! work grows with the formulas and references, never with their product.

use super::address::Rect;
use std::collections::{HashMap, HashSet};

/// A sheet and a cell on it, by row and column.
pub(crate) type Point = (usize, u32, u32);

#[derive(Default)]
struct Plane {
    /// The columns that have points, ascending.
    columns: Vec<u32>,
    /// A segment tree over `columns`; each node's points by row then column.
    nodes: Vec<Vec<(u32, u32)>>,
}

impl Plane {
    fn new(mut points: Vec<(u32, u32)>) -> Self {
        points.sort_unstable_by_key(|&(row, col)| (col, row));
        points.dedup();
        let mut columns: Vec<u32> = points.iter().map(|p| p.1).collect();
        columns.dedup();
        let leaves = columns.len();
        let mut nodes = vec![Vec::new(); leaves * 2];
        for (row, col) in points {
            let at = columns.partition_point(|&c| c < col);
            nodes[leaves + at].push((row, col));
        }
        for k in (1..leaves).rev() {
            let mut joined = [&nodes[2 * k][..], &nodes[2 * k + 1][..]].concat();
            joined.sort_unstable();
            nodes[k] = joined;
        }
        Self { columns, nodes }
    }
}

/// The nodes of a bottom-up segment tree over `leaves` that cover `from..to`.
fn cover(leaves: usize, from: usize, to: usize, mut each: impl FnMut(usize)) {
    let (mut low, mut high) = (from + leaves, to + leaves);
    while low < high {
        if low & 1 == 1 {
            each(low);
            low += 1;
        }
        if high & 1 == 1 {
            high -= 1;
            each(high);
        }
        low >>= 1;
        high >>= 1;
    }
}

/// A formula, chart or cache: what changes when something it reads does.
#[derive(Default)]
pub(crate) struct Reader {
    pub outputs: Vec<Point>,
    pub dirty: bool,
}

type Node = (usize, usize, usize);

pub(crate) struct Graph {
    planes: Vec<Plane>,
    watching: HashMap<Node, Vec<usize>>,
    pub readers: Vec<Reader>,
}

impl Graph {
    /// `points` are all the cells whose value could change, sheet by sheet.
    pub fn new(points: Vec<Vec<(u32, u32)>>) -> Self {
        Self {
            planes: points.into_iter().map(Plane::new).collect(),
            watching: HashMap::new(),
            readers: Vec::new(),
        }
    }

    fn watch(&mut self, sheet: usize, area: Rect, reader: usize) {
        let Some(plane) = self.planes.get(sheet) else {
            return;
        };
        let from = plane.columns.partition_point(|&c| c < area.left);
        let to = plane.columns.partition_point(|&c| c <= area.right);
        let watching = &mut self.watching;
        cover(plane.columns.len(), from, to, |k| {
            let points = &plane.nodes[k];
            let first = points.partition_point(|p| p.0 < area.top);
            let last = points.partition_point(|p| p.0 <= area.bottom);
            cover(points.len(), first, last, |i| {
                watching.entry((sheet, k, i)).or_default().push(reader);
            });
        });
    }

    /// Add a reader of `refs`; one whose references aren't known is dirty.
    pub fn add(&mut self, outputs: Vec<Point>, refs: Option<Vec<(usize, Rect)>>) -> usize {
        let index = self.readers.len();
        let dirty = refs.is_none();
        for (sheet, area) in refs.into_iter().flatten() {
            self.watch(sheet, area, index);
        }
        self.readers.push(Reader { outputs, dirty });
        index
    }

    fn wake(&mut self, at: Point, seen: &mut HashSet<Node>, woken: &mut Vec<Point>) {
        let (sheet, row, col) = at;
        let plane = &self.planes[sheet];
        let Ok(column) = plane.columns.binary_search(&col) else {
            return;
        };
        let mut k = plane.columns.len() + column;
        while k >= 1 {
            let points = &plane.nodes[k];
            let Ok(found) = points.binary_search(&(row, col)) else {
                return;
            };
            let mut i = points.len() + found;
            // A node already woken had its ancestors woken too.
            while i >= 1 && seen.insert((sheet, k, i)) {
                for reader in self.watching.remove(&(sheet, k, i)).into_iter().flatten() {
                    let reader = &mut self.readers[reader];
                    if !std::mem::replace(&mut reader.dirty, true) {
                        woken.extend_from_slice(&reader.outputs);
                    }
                }
                i >>= 1;
            }
            k >>= 1;
        }
    }

    /// Mark every reader that the changed cells reach, however indirectly.
    pub fn run(&mut self, changed: &[Point]) {
        let mut waiting: Vec<Point> = changed.to_vec();
        for reader in self.readers.iter().filter(|r| r.dirty) {
            waiting.extend_from_slice(&reader.outputs);
        }
        let mut seen = HashSet::new();
        while let Some(point) = waiting.pop() {
            self.wake(point, &mut seen, &mut waiting);
        }
    }
}
