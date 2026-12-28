//! Parsed objects. Each part keeps where it was, so that an object can be
//! rewritten with everything but the change copied as it was.

use std::ops::Range;

/// An object's number and generation.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct ObjectId {
    pub number: u32,
    pub generation: u16,
}

#[derive(Clone, Debug)]
pub(crate) enum Value {
    Null,
    Bool(bool),
    Int(i64),
    /// NaN for a token that looks like a number and isn't one.
    Real(f64),
    Name(Vec<u8>),
    Text(Vec<u8>),
    Array(Array),
    Dict(Dict),
    Ref(ObjectId),
}

#[derive(Clone, Debug)]
pub(crate) struct Item {
    pub value: Value,
    pub span: Range<usize>,
}

#[derive(Clone, Debug)]
pub(crate) struct Array {
    pub items: Vec<Item>,
    /// From `[` to after `]`.
    pub span: Range<usize>,
}

#[derive(Clone, Debug)]
pub(crate) struct Dict {
    pub entries: Vec<(Vec<u8>, Item)>,
    /// From `<<` to after `>>`.
    pub span: Range<usize>,
    /// Whether a key stands twice. Readers differ on which counts.
    pub duplicate: bool,
    /// Whether something stood where a key belongs and was passed over, as
    /// readers do.
    pub stray: bool,
}

impl Value {
    /// Whether something was passed over here or anywhere inside. PDFium can
    /// lose its place at it, and so miss what follows.
    pub(crate) fn strays(&self) -> bool {
        match self {
            Self::Array(array) => array.items.iter().any(|item| item.value.strays()),
            Self::Dict(dict) => dict.stray || dict.entries.iter().any(|(_, i)| i.value.strays()),
            // Looks like a number and isn't one.
            Self::Real(number) => number.is_nan(),
            _ => false,
        }
    }
}

impl Dict {
    pub(crate) fn item(&self, key: &[u8]) -> Option<&Item> {
        let found = self.entries.iter().find(|(k, _)| k == key);
        found.map(|(_, item)| item)
    }

    pub(crate) fn get(&self, key: &[u8]) -> Option<&Value> {
        self.item(key).map(|item| &item.value)
    }

    /// Whether this one key stands twice.
    pub(crate) fn repeated(&self, key: &[u8]) -> bool {
        self.entries.iter().filter(|(k, _)| k == key).count() > 1
    }

    /// Whether every entry is what it seems, as one that is read for its
    /// content or written anew must be.
    pub(crate) fn sound(&self) -> bool {
        !self.duplicate && !self.stray
    }

    pub(crate) fn has(&self, key: &[u8]) -> bool {
        self.item(key).is_some()
    }

    pub(crate) fn name(&self, key: &[u8]) -> Option<&[u8]> {
        match self.get(key)? {
            Value::Name(name) => Some(name),
            _ => None,
        }
    }

    /// A direct whole number that isn't negative.
    pub(crate) fn count(&self, key: &[u8]) -> Option<u64> {
        match self.get(key)? {
            Value::Int(number) => u64::try_from(*number).ok(),
            _ => None,
        }
    }
}
