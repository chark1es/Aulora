//! How 1.x wrote its values. Convex stores every plain number as a float, so
//! `5` arrives as `5.0`, and 64-bit masks as integers.
use serde::{Deserialize, Deserializer, de::Error};
use serde_json::Value;

/// Milliseconds since 1970. Convex adds fractions to creation times.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Ms(pub i64);

/// A number that has to be whole, such as a position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Whole(pub i32);

/// The 64 bits of a permission mask. Never read as a float.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mask(pub i64);

fn float(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .filter(|n| n.abs() <= 9_007_199_254_740_992.0)
}

pub(super) fn milliseconds(value: &Value) -> Option<i64> {
    float(value).map(|n| n.floor() as i64)
}

impl<'de> Deserialize<'de> for Ms {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        milliseconds(&value)
            .map(Self)
            .ok_or_else(|| D::Error::custom("not a time"))
    }
}

impl<'de> Deserialize<'de> for Whole {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        float(&value)
            .filter(|n| n.fract() == 0.0 && n.abs() <= f64::from(i32::MAX))
            .map(|n| Self(n as i32))
            .ok_or_else(|| D::Error::custom("not a whole number"))
    }
}

impl<'de> Deserialize<'de> for Mask {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mask = match Value::deserialize(deserializer)? {
            Value::Number(n) => n.as_i64().or_else(|| n.as_u64().map(|bits| bits as i64)),
            // How Convex writes them in its other JSON format.
            Value::String(text) => text.parse().ok(),
            _ => None,
        };
        mask.map(Self)
            .ok_or_else(|| D::Error::custom("not a permission mask"))
    }
}

/// A SHA-256, which 1.x wrote in hexadecimal digits.
pub(crate) fn from_hex(text: &str) -> Option<Vec<u8>> {
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    let pairs = (0..32).map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16));
    pairs.collect::<Result<_, _>>().ok()
}

/// Removes the one character that Postgres can't store.
pub(super) fn clean(value: &mut Value) {
    match value {
        Value::String(text) => {
            if text.contains('\0') {
                text.retain(|c| c != '\0');
            }
        }
        Value::Array(items) => items.iter_mut().for_each(clean),
        Value::Object(map) => map.values_mut().for_each(clean),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_str, json};

    #[test]
    fn numbers_arrive_as_floats_and_masks_do_not() {
        assert_eq!(
            from_str::<Ms>("1797422400001.75").unwrap(),
            Ms(1_797_422_400_001)
        );
        assert_eq!(from_str::<Ms>("5").unwrap(), Ms(5));
        assert_eq!(from_str::<Whole>("3.0").unwrap(), Whole(3));
        for bad in ["3.5", "1e300", "\"3\"", "null"] {
            assert!(from_str::<Whole>(bad).is_err(), "{bad}");
        }
        // One more than a float can hold.
        assert_eq!(
            from_str::<Mask>("9007199254740993").unwrap(),
            Mask(9_007_199_254_740_993)
        );
        assert_eq!(from_str::<Mask>("\"4194304\"").unwrap(), Mask(4_194_304));
        assert_eq!(from_str::<Mask>("18446744073709551615").unwrap(), Mask(-1));
        for bad in ["4096.5", "true", "\"x\""] {
            assert!(from_str::<Mask>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_the_null_character_goes() {
        let mut value = json!({"a": ["x\0y"], "b": 1});
        clean(&mut value);
        assert_eq!(value, json!({"a": ["xy"], "b": 1}));
    }
}
