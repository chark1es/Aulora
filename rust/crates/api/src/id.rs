use serde::{Deserialize, Serialize};
use std::fmt;

/// An opaque identifier. Imported records keep the ID that they had in 1.x,
/// because their encryption is bound to it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Id(String);

impl Id {
    pub const MAX: usize = 64;

    pub fn new(value: impl Into<String>) -> Option<Self> {
        let value = value.into();
        let valid = (1..=Self::MAX).contains(&value.len())
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        valid.then_some(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Id {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value).ok_or("invalid identifier")
    }
}

impl From<Id> for String {
    fn from(id: Id) -> Self {
        id.0
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::Id;

    #[test]
    fn refuses_anything_that_could_split_a_stream_name_or_a_path() {
        for bad in ["", "a:b", "a/b", "a b", "é", "a\0", &"x".repeat(65)] {
            assert!(Id::new(bad).is_none(), "{bad:?}");
            assert!(serde_json::from_value::<Id>(bad.into()).is_err());
        }
        assert_eq!(Id::new("jd7_a-9").unwrap().as_str(), "jd7_a-9");
    }
}
