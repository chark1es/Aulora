//! What the search has to know about letters. A browser has these tables
//! itself, so its client can leave ours out.
use crate::backend::NativeSend;

pub trait Unicode: NativeSend {
    /// The text in normalization form KC.
    fn nfkc(&self, text: &str) -> String;
    /// Whether this is a mark (`\p{M}`), such as an accent or a vowel sign.
    fn is_mark(&self, letter: char) -> bool;
    /// Changes whenever an answer of the other two can differ. The store then
    /// builds its search index again.
    fn version(&self) -> String;
}

/// The tables of the `unicode-normalization` crate.
#[cfg(feature = "unicode-tables")]
pub struct UnicodeTables;

#[cfg(feature = "unicode-tables")]
impl Unicode for UnicodeTables {
    fn nfkc(&self, text: &str) -> String {
        unicode_normalization::UnicodeNormalization::nfkc(text).collect()
    }
    fn is_mark(&self, letter: char) -> bool {
        unicode_normalization::char::is_combining_mark(letter)
    }
    fn version(&self) -> String {
        format!("tables {:?}", unicode_normalization::UNICODE_VERSION)
    }
}
