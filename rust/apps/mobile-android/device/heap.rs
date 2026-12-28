//! Counts a process's JNI global references by class, from a heap dump. Android's
//! dumps are HPROF 1.0.3: records that each start with a kind and a length, and
//! heap segments whose entries have to be read one by one to find the next.

use std::collections::{BTreeMap, HashMap};

struct Reader<'a> {
    left: &'a [u8],
    id_size: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, left) = self.left.split_at_checked(count)?;
        self.left = left;
        Some(taken)
    }

    fn number(&mut self, bytes: usize) -> Option<u64> {
        let bytes = self.take(bytes)?;
        Some(bytes.iter().fold(0, |sum, &b| (sum << 8) | u64::from(b)))
    }

    fn size(&mut self, bytes: usize) -> Option<usize> {
        usize::try_from(self.number(bytes)?).ok()
    }

    fn id(&mut self) -> Option<u64> {
        self.number(self.id_size)
    }

    /// How many bytes a value of a basic type takes.
    fn width(&self, kind: u64) -> Option<usize> {
        match kind {
            2 => Some(self.id_size),
            4 | 8 => Some(1),
            5 | 9 => Some(2),
            6 | 10 => Some(4),
            7 | 11 => Some(8),
            _ => None,
        }
    }

    fn skip_values(&mut self, count: usize, name: usize) -> Option<()> {
        for _ in 0..count {
            self.take(name)?;
            let kind = self.number(1)?;
            let width = self.width(kind)?;
            self.take(width)?;
        }
        Some(())
    }
}

#[derive(Default)]
struct Heap {
    strings: HashMap<u64, String>,
    /// The string that names each class.
    names: HashMap<u64, u64>,
    /// The class of each object.
    classes: HashMap<u64, u64>,
    globals: Vec<u64>,
}

impl Heap {
    /// Reads one entry of a heap segment.
    fn entry(&mut self, reader: &mut Reader) -> Option<()> {
        let id = reader.id_size;
        match reader.number(1)? {
            // A global reference: the object, then the reference itself.
            0x01 => {
                let object = reader.id()?;
                reader.id()?;
                self.globals.push(object);
            }
            // Other roots.
            0xff | 0x05 | 0x07 | 0x89..=0x8d | 0x90 => {
                reader.take(id)?;
            }
            0x04 | 0x06 => {
                reader.take(id + 4)?;
            }
            0x02 | 0x03 | 0x08 | 0x8e => {
                reader.take(id + 8)?;
            }
            // Which of ART's heaps the next entries are in.
            0xfe => {
                reader.take(4 + id)?;
            }
            // A class: itself, its parent and loaders, then its fields.
            0x20 => {
                reader.take(id + 4 + 6 * id + 4)?;
                let constants = reader.size(2)?;
                reader.skip_values(constants, 2)?;
                let statics = reader.size(2)?;
                reader.skip_values(statics, id)?;
                let fields = reader.size(2)?;
                reader.take(fields * (id + 1))?;
            }
            0x21 => {
                let object = reader.id()?;
                reader.take(4)?;
                let class = reader.id()?;
                let length = reader.size(4)?;
                reader.take(length)?;
                self.classes.insert(object, class);
            }
            0x22 => {
                let object = reader.id()?;
                reader.take(4)?;
                let length = reader.size(4)?;
                let class = reader.id()?;
                reader.take(length.checked_mul(id)?)?;
                self.classes.insert(object, class);
            }
            // An array of numbers. The second kind leaves them out.
            kind @ (0x23 | 0xc3) => {
                reader.take(id + 4)?;
                let length = reader.size(4)?;
                let element = reader.number(1)?;
                let width = reader.width(element)?;
                if kind == 0x23 {
                    reader.take(length.checked_mul(width)?)?;
                }
            }
            _ => return None,
        }
        Some(())
    }

    fn name(&self, class: u64) -> Option<&str> {
        self.strings
            .get(self.names.get(&class)?)
            .map(String::as_str)
    }

    fn describe(&self, object: u64) -> String {
        // A reference to a class itself, which is how Rust keeps the ones it uses.
        if let Some(name) = self.name(object) {
            return format!("class {name}");
        }
        let class = self.classes.get(&object);
        let name = class.and_then(|&class| self.name(class));
        name.unwrap_or("something else").to_owned()
    }
}

/// How many global references there are to objects of each class. Nothing if the
/// dump is cut off, or isn't one.
pub fn global_references(dump: &[u8]) -> Option<BTreeMap<String, u64>> {
    let start = dump.iter().position(|&byte| byte == 0)? + 1;
    if !dump.starts_with(b"JAVA PROFILE ") {
        return None;
    }
    let mut reader = Reader {
        left: &dump[start..],
        id_size: 4,
    };
    reader.id_size = reader.size(4)?;
    // When it was made.
    reader.take(8)?;
    let mut heap = Heap::default();
    let mut segments = 0;
    while !reader.left.is_empty() {
        let kind = reader.number(1)?;
        reader.take(4)?;
        let length = reader.size(4)?;
        let mut record = Reader {
            left: reader.take(length)?,
            id_size: reader.id_size,
        };
        match kind {
            0x01 => {
                let id = record.id()?;
                let text = String::from_utf8_lossy(record.left).into_owned();
                heap.strings.insert(id, text);
            }
            0x02 => {
                record.take(4)?;
                let class = record.id()?;
                record.take(4)?;
                let name = record.id()?;
                heap.names.insert(class, name);
            }
            0x0c | 0x1c => {
                segments += 1;
                while !record.left.is_empty() {
                    heap.entry(&mut record)?;
                }
            }
            _ => {}
        }
    }
    let mut counts = BTreeMap::new();
    for &object in &heap.globals {
        *counts.entry(heap.describe(object)).or_default() += 1;
    }
    (segments > 0).then_some(counts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(kind: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![kind, 0, 0, 0, 0];
        out.extend((body.len() as u32).to_be_bytes());
        out.extend(body);
        out
    }

    fn words(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_be_bytes()).collect()
    }

    fn dump(entries: &[Vec<u8>]) -> Vec<u8> {
        let mut out = b"JAVA PROFILE 1.0.3\0".to_vec();
        out.extend(words(&[4, 0, 0]));
        for (id, name) in [(1, "android.view.View"), (2, "int[][]")] {
            let mut text = words(&[id]);
            text.extend(name.as_bytes());
            out.extend(record(0x01, &text));
            out.extend(record(0x02, &words(&[id, id * 100, 0, id])));
        }
        out.extend(record(0x1c, &entries.concat()));
        out.extend(record(0x2c, &[]));
        out
    }

    fn entry(kind: u8, rest: &[u8]) -> Vec<u8> {
        [&[kind], rest].concat()
    }

    #[test]
    fn references_are_counted_by_the_class_of_what_they_hold() {
        // A class with one constant, one static and two fields.
        let mut class = words(&[100, 0, 0, 0, 0, 0, 0, 0, 8]);
        class.extend([0, 1, 0, 9, 4, 1]);
        class.extend([0, 1, 0, 0, 0, 1, 10, 0, 0, 0, 5]);
        class.extend([0, 2, 0, 0, 0, 1, 2, 0, 0, 0, 1, 11]);
        let mut numbers = words(&[52, 0, 3]);
        numbers.extend([5, 0, 1, 0, 2, 0, 3]);
        let mut unseen = words(&[53, 0, 1_000]);
        unseen.push(11);
        let dump = dump(&[
            entry(0xfe, &words(&[1, 1])),
            entry(0x01, &words(&[50, 9])),
            entry(0x01, &words(&[50, 10])),
            entry(0x01, &words(&[51, 11])),
            entry(0x01, &words(&[100, 12])),
            entry(0x01, &words(&[52, 13])),
            entry(0x05, &words(&[100])),
            entry(0x08, &words(&[50, 1, 2])),
            entry(0x20, &class),
            entry(0x21, &[words(&[50, 0, 100, 4]), vec![1, 2, 3, 4]].concat()),
            entry(0x22, &words(&[51, 0, 2, 200, 52, 53])),
            entry(0x23, &numbers),
            entry(0xc3, &unseen),
        ]);
        let expected = [
            ("android.view.View", 2),
            ("class android.view.View", 1),
            ("int[][]", 1),
            ("something else", 1),
        ];
        let expected = expected.map(|(name, count)| (name.to_owned(), count));
        assert_eq!(global_references(&dump), Some(expected.into()));
        // The first record alone is still whole, and the next cut is not.
        for length in [dump.len() - 1, dump.len() - 20, 40, 10, 0] {
            assert_eq!(global_references(&dump[..length]), None, "{length}");
        }
    }

    #[test]
    fn something_that_is_not_a_dump_is_refused() {
        assert_eq!(global_references(b"no such process\0"), None);
        assert_eq!(global_references(&dump(&[entry(0x77, &[])])), None);
    }
}
