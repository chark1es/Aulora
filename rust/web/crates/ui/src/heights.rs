/// The heights of a list's rows: measured where a row has been shown and
/// estimated elsewhere. Every operation but `prepend` takes O(log n).
#[derive(Clone, Debug)]
pub struct Heights {
    rows: Vec<f64>,
    /// A Fenwick tree over `rows`.
    sums: Vec<f64>,
    estimate: f64,
}

impl Heights {
    pub fn new(len: usize, estimate: f64) -> Self {
        let mut heights = Self {
            rows: vec![estimate; len],
            sums: vec![],
            estimate,
        };
        heights.rebuild();
        heights
    }

    fn rebuild(&mut self) {
        self.sums = vec![0.; self.rows.len() + 1];
        for i in 1..self.sums.len() {
            self.sums[i] += self.rows[i - 1];
            let parent = i + i.isolate_lowest_one();
            if parent < self.sums.len() {
                self.sums[parent] += self.sums[i];
            }
        }
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Where the row starts. `top(len())` is the height of the whole list.
    pub fn top(&self, row: usize) -> f64 {
        let mut i = row.min(self.len());
        let mut sum = 0.;
        while i > 0 {
            sum += self.sums[i];
            i &= i - 1;
        }
        sum
    }

    pub fn total(&self) -> f64 {
        self.top(self.len())
    }

    pub fn get(&self, row: usize) -> Option<f64> {
        self.rows.get(row).copied()
    }

    pub fn set(&mut self, row: usize, height: f64) {
        let Some(old) = self.rows.get_mut(row) else {
            return;
        };
        let change = height - *old;
        *old = height;
        let mut i = row + 1;
        while i < self.sums.len() {
            self.sums[i] += change;
            i += i.isolate_lowest_one();
        }
    }

    /// The row that covers this offset, or the nearest one.
    pub fn at(&self, offset: f64) -> usize {
        let mut row = 0;
        let mut left = offset;
        let mut step = self.sums.len().next_power_of_two();
        while step > 0 {
            let next = row + step;
            if next < self.sums.len() && self.sums[next] <= left {
                left -= self.sums[next];
                row = next;
            }
            step /= 2;
        }
        row.min(self.len().saturating_sub(1))
    }

    pub fn append(&mut self, count: usize) {
        for _ in 0..count {
            let i = self.sums.len();
            self.rows.push(self.estimate);
            // The new node covers the rows below it that no other covers.
            let mut sum = self.estimate;
            let mut child = i - 1;
            let end = i & (i - 1);
            while child > end {
                sum += self.sums[child];
                child &= child - 1;
            }
            self.sums.push(sum);
        }
    }

    pub fn prepend(&mut self, count: usize) {
        self.rows
            .splice(0..0, std::iter::repeat_n(self.estimate, count));
        self.rebuild();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compares every answer with a plain sum over the same rows.
    fn agrees(heights: &Heights, rows: &[f64]) {
        assert_eq!(heights.len(), rows.len());
        let mut top = 0.;
        for (i, height) in rows.iter().enumerate() {
            assert!((heights.top(i) - top).abs() < 1e-6, "top of {i}");
            assert_eq!(heights.at(top), i, "start of {i}");
            assert_eq!(heights.at(top + height - 0.25), i, "end of {i}");
            top += height;
        }
        assert!((heights.total() - top).abs() < 1e-6);
    }

    #[test]
    fn matches_a_plain_sum_through_every_change() {
        for len in [1, 2, 7, 8, 9, 100] {
            let mut heights = Heights::new(len, 40.);
            let mut rows = vec![40.; len];
            agrees(&heights, &rows);
            for step in 0..200 {
                match step % 5 {
                    0 => {
                        heights.append(1);
                        rows.push(40.);
                    }
                    1 if step < 60 => {
                        heights.prepend(3);
                        rows.splice(0..0, [40.; 3]);
                    }
                    _ => {
                        let row = step * 31 % rows.len();
                        let height = 20. + (step * 17 % 90) as f64;
                        heights.set(row, height);
                        rows[row] = height;
                    }
                }
                agrees(&heights, &rows);
            }
        }
    }

    #[test]
    fn stays_inside_the_list() {
        let heights = Heights::new(3, 10.);
        assert_eq!((heights.at(-5.), heights.at(1e9)), (0, 2));
        assert_eq!(heights.top(99), 30.);
        assert_eq!((heights.get(2), heights.get(3)), (Some(10.), None));
        let empty = Heights::new(0, 10.);
        assert_eq!((empty.at(0.), empty.total()), (0, 0.));
    }
}
