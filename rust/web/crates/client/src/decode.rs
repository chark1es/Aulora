use serde::de::DeserializeOwned;
use serde_json::Value;

/// Reads JSON, always through [`Value`]. The compiler writes each type's
/// decoder again for each kind of input. A message already arrives as a value,
/// inside a frame, so with this one decoder is enough and not three.
pub fn decode<T: DeserializeOwned>(body: &[u8]) -> Option<T> {
    let value: Value = serde_json::from_slice(body).ok()?;
    T::deserialize(&value).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::{Code, Failure};

    #[test]
    fn reads_what_the_direct_decoder_reads() {
        let failure = Failure {
            code: Code::Unavailable,
            message: "Überlastet \u{1f3d4}".into(),
            retry_after_ms: Some(1500),
        };
        let body = serde_json::to_vec(&failure).unwrap();
        let direct: Failure = serde_json::from_slice(&body).unwrap();
        let read: Failure = decode(&body).unwrap();
        assert_eq!(
            serde_json::to_value(&read).unwrap(),
            serde_json::to_value(&direct).unwrap()
        );
        assert_eq!(
            decode::<i64>(b"9007199254740993"),
            Some(9_007_199_254_740_993)
        );
        assert_eq!(decode::<()>(b"null"), Some(()));
    }

    #[test]
    fn refuses_what_is_not_whole_or_of_another_type() {
        assert_eq!(decode::<Vec<i64>>(b"[1, 2"), None);
        assert_eq!(decode::<Vec<i64>>(b"[1] 2"), None);
        assert_eq!(decode::<Vec<i64>>(b"[\"1\"]"), None);
        assert_eq!(decode::<String>(&[b'"', 0xff, b'"']), None);
    }
}
