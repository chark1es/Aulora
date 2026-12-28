//! What a seed decides. Each trait has a name and a number between 0 and 1, which depends on no
//! other trait.

pub struct Traits(u32);

fn feed(hash: u32, bytes: &[u8]) -> u32 {
    bytes.iter().fold(hash, |hash, byte| {
        let hash = hash ^ u32::from(*byte);
        hash.wrapping_mul(3_432_918_353).rotate_left(13)
    })
}

/// The last step of murmur3.
fn finish(hash: u32) -> u32 {
    let hash = (hash ^ (hash >> 16)).wrapping_mul(2_246_822_507);
    let hash = (hash ^ (hash >> 13)).wrapping_mul(3_266_489_909);
    hash ^ (hash >> 16)
}

/// Seeds that people take for the same one are the same.
#[cfg(feature = "unicode")]
fn normal(seed: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let seed: String = seed.nfc().collect();
    seed.trim().to_lowercase()
}

#[cfg(not(feature = "unicode"))]
fn normal(seed: &str) -> String {
    seed.trim().to_ascii_lowercase()
}

impl Traits {
    pub fn of(seed: &str) -> Self {
        let seed = normal(seed);
        // 1.x counts as JavaScript does.
        let length = seed.encode_utf16().count() as u32;
        Self(feed(1_779_033_703 ^ length, seed.as_bytes()))
    }

    fn read(&self, name: &str, number: Option<usize>) -> f64 {
        let mut hash = feed(feed(self.0, &[0xff]), name.as_bytes());
        if let Some(number) = number {
            // There are never more than nine.
            hash = feed(hash, &[b'0' + number as u8]);
        }
        f64::from(finish(hash)) / 4_294_967_296.0
    }

    pub fn at(&self, name: &str) -> f64 {
        self.read(name, None)
    }

    pub fn between(&self, name: &str, min: f64, max: f64) -> f64 {
        min + self.at(name) * (max - min)
    }

    /// For the trait `<name><number>`.
    pub fn nth(&self, name: &str, number: usize, min: f64, max: f64) -> f64 {
        min + self.read(name, Some(number)) * (max - min)
    }

    /// A whole number, where `max` is possible too.
    pub fn count(&self, name: &str, min: usize, max: usize) -> usize {
        min + (self.at(name) * (max - min + 1) as f64).floor() as usize
    }

    /// Up to `most` more or less than nothing.
    pub fn around(&self, name: &str, most: f64) -> f64 {
        (self.at(name) * 2.0 - 1.0) * most
    }

    pub fn nth_around(&self, name: &str, number: usize, most: f64) -> f64 {
        (self.read(name, Some(number)) * 2.0 - 1.0) * most
    }
}
