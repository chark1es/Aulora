//! Reads the types of this crate from a [`Value`], in little code. A page has to be downloaded,
//! and the compiler writes a reader for each type and each kind of input. That of `serde_json`
//! also takes a list for a struct, and says what was wrong in words with the names of all
//! fields. Nothing sends such lists, and nobody reads those words: whoever can't read something
//! only needs to know that.
use serde::de::{
    DeserializeOwned, DeserializeSeed, Deserializer, EnumAccess, Error, Expected, MapAccess,
    SeqAccess, Unexpected, VariantAccess, Visitor,
};
use serde_json::{Value, map};
use std::{fmt, slice};

/// The same as `T::deserialize(value).ok()`. Only a struct that comes as a list isn't read, and
/// neither is a map by numbers.
pub fn read<T: DeserializeOwned>(value: &Value) -> Option<T> {
    T::deserialize(Plain(value)).ok()
}

/// The same from JSON. All of it goes through [`Value`], so its own reader is there only once.
pub fn decode<T: DeserializeOwned>(json: &[u8]) -> Option<T> {
    let value: Value = serde_json::from_slice(json).ok()?;
    read(&value)
}

/// It can't be read. Why is in none of these, so the compiler leaves the reasons out.
#[derive(Debug)]
struct Unread;

impl fmt::Display for Unread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("it can't be read")
    }
}

impl std::error::Error for Unread {}

impl Error for Unread {
    fn custom<T: fmt::Display>(_: T) -> Self {
        Self
    }
    fn invalid_type(_: Unexpected<'_>, _: &dyn Expected) -> Self {
        Self
    }
    fn invalid_value(_: Unexpected<'_>, _: &dyn Expected) -> Self {
        Self
    }
    fn invalid_length(_: usize, _: &dyn Expected) -> Self {
        Self
    }
    fn unknown_variant(_: &str, _: &'static [&'static str]) -> Self {
        Self
    }
    fn unknown_field(_: &str, _: &'static [&'static str]) -> Self {
        Self
    }
    fn missing_field(_: &'static str) -> Self {
        Self
    }
    fn duplicate_field(_: &'static str) -> Self {
        Self
    }
}

type Found<T> = Result<T, Unread>;

#[derive(Clone, Copy)]
struct Plain<'a>(&'a Value);

impl<'a> Plain<'a> {
    fn number<V: Visitor<'a>>(self, visitor: V) -> Found<V::Value> {
        let Value::Number(own) = self.0 else {
            return Err(Unread);
        };
        if let Some(whole) = own.as_u64() {
            visitor.visit_u64(whole)
        } else if let Some(whole) = own.as_i64() {
            visitor.visit_i64(whole)
        } else {
            visitor.visit_f64(own.as_f64().ok_or(Unread)?)
        }
    }

    fn text<V: Visitor<'a>>(self, visitor: V) -> Found<V::Value> {
        visitor.visit_borrowed_str(self.0.as_str().ok_or(Unread)?)
    }

    fn nothing<V: Visitor<'a>>(self, visitor: V) -> Found<V::Value> {
        self.0.as_null().ok_or(Unread)?;
        visitor.visit_unit()
    }

    fn list<V: Visitor<'a>>(self, visitor: V) -> Found<V::Value> {
        let mut items = Items(self.0.as_array().ok_or(Unread)?.iter());
        let found = visitor.visit_seq(&mut items)?;
        // A pair that comes with three is no pair.
        match items.0.next() {
            Some(_) => Err(Unread),
            None => Ok(found),
        }
    }

    fn object<V: Visitor<'a>>(self, visitor: V) -> Found<V::Value> {
        visitor.visit_map(Fields {
            rest: self.0.as_object().ok_or(Unread)?.iter(),
            value: None,
        })
    }
}

/// Who wants one form of a value, and what reads that.
macro_rules! forms {
    ($($way:ident for $($method:ident $(($($more:ty),*))?),*;)*) => {$($(
        fn $method<V: Visitor<'de>>(self, $($(_: $more,)*)? visitor: V) -> Found<V::Value> {
            self.$way(visitor)
        }
    )*)*};
}

impl<'de> Deserializer<'de> for Plain<'de> {
    type Error = Unread;

    /// For whoever takes several forms, such as a [`Value`] and an enum with a `type`.
    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Found<V::Value> {
        match self.0 {
            Value::Null => visitor.visit_unit(),
            Value::Bool(yes) => visitor.visit_bool(*yes),
            Value::Number(_) => self.number(visitor),
            Value::String(text) => visitor.visit_borrowed_str(text),
            Value::Array(_) => self.list(visitor),
            Value::Object(_) => self.object(visitor),
        }
    }

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Found<V::Value> {
        visitor.visit_bool(self.0.as_bool().ok_or(Unread)?)
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Found<V::Value> {
        match self.0 {
            Value::Null => visitor.visit_none(),
            _ => visitor.visit_some(self),
        }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Found<V::Value> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: &'static [&'static str],
        visitor: V,
    ) -> Found<V::Value> {
        let (name, content) = match self.0 {
            Value::String(name) => (name, None),
            Value::Object(all) if all.len() == 1 => {
                let (name, content) = all.iter().next().ok_or(Unread)?;
                (name, Some(content))
            }
            _ => return Err(Unread),
        };
        visitor.visit_enum(Variant { name, content })
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Found<V::Value> {
        visitor.visit_unit()
    }

    forms! {
        number for
            deserialize_i8, deserialize_i16, deserialize_i32, deserialize_i64, deserialize_i128,
            deserialize_u8, deserialize_u16, deserialize_u32, deserialize_u64, deserialize_u128,
            deserialize_f32, deserialize_f64;
        text for
            deserialize_char, deserialize_str, deserialize_string, deserialize_identifier,
            deserialize_bytes, deserialize_byte_buf;
        nothing for deserialize_unit, deserialize_unit_struct(&'static str);
        list for
            deserialize_seq, deserialize_tuple(usize),
            deserialize_tuple_struct(&'static str, usize);
        object for deserialize_map, deserialize_struct(&'static str, &'static [&'static str]);
    }
}

struct Items<'a>(slice::Iter<'a, Value>);

impl<'de> SeqAccess<'de> for Items<'de> {
    type Error = Unread;

    fn next_element_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Found<Option<T::Value>> {
        let next = self.0.next();
        next.map(|value| seed.deserialize(Plain(value))).transpose()
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.0.len())
    }
}

struct Fields<'a> {
    rest: map::Iter<'a>,
    value: Option<&'a Value>,
}

impl<'de> MapAccess<'de> for Fields<'de> {
    type Error = Unread;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Found<Option<K::Value>> {
        let Some((name, value)) = self.rest.next() else {
            return Ok(None);
        };
        self.value = Some(value);
        seed.deserialize(Name(name)).map(Some)
    }

    fn next_value_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Found<T::Value> {
        seed.deserialize(Plain(self.value.take().ok_or(Unread)?))
    }
}

/// Of a field, a variant, or what a map goes by.
struct Name<'a>(&'a str);

impl<'de> Deserializer<'de> for Name<'de> {
    type Error = Unread;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Found<V::Value> {
        visitor.visit_borrowed_str(self.0)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Found<V::Value> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: &'static [&'static str],
        visitor: V,
    ) -> Found<V::Value> {
        visitor.visit_enum(Variant {
            name: self.0,
            content: None,
        })
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option
        unit unit_struct seq tuple tuple_struct map struct identifier ignored_any
    }
}

struct Variant<'a> {
    name: &'a str,
    content: Option<&'a Value>,
}

impl<'de> EnumAccess<'de> for Variant<'de> {
    type Error = Unread;
    type Variant = Self;

    fn variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Found<(T::Value, Self)> {
        Ok((seed.deserialize(Name(self.name))?, self))
    }
}

impl<'de> VariantAccess<'de> for Variant<'de> {
    type Error = Unread;

    fn unit_variant(self) -> Found<()> {
        match self.content {
            None | Some(Value::Null) => Ok(()),
            Some(_) => Err(Unread),
        }
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Found<T::Value> {
        seed.deserialize(Plain(self.content.ok_or(Unread)?))
    }

    fn tuple_variant<V: Visitor<'de>>(self, length: usize, visitor: V) -> Found<V::Value> {
        Plain(self.content.ok_or(Unread)?).deserialize_tuple(length, visitor)
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Found<V::Value> {
        Plain(self.content.ok_or(Unread)?).deserialize_struct("", fields, visitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Failure, Server, access, chat, documents, notes, notifications};
    use serde::{Deserialize, Serialize};
    use serde_json::json;
    use std::collections::BTreeMap;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "type", rename_all = "camelCase")]
    enum Within {
        Alone,
        With { name: String, count: Option<u8> },
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "is", content = "of", rename_all = "camelCase")]
    enum Beside {
        Alone,
        One(i64),
        Two { left: f64, right: Vec<bool> },
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    enum Around {
        Alone,
        One(char),
        Pair(i32, u64),
        Two { left: Box<Around> },
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct All {
        within: Vec<Within>,
        beside: Vec<Beside>,
        around: Vec<Around>,
        by_name: BTreeMap<crate::Id, (i64, String)>,
        whole: Value,
        nothing: (),
        #[serde(default)]
        usual: u32,
        three: [f64; 3],
    }

    fn all() -> Value {
        let two = Around::Two {
            left: Box::new(Around::Pair(-3, u64::MAX)),
        };
        let all = All {
            within: vec![
                Within::Alone,
                Within::With {
                    name: "Überlastet \u{1f3d4}".into(),
                    count: None,
                },
            ],
            beside: vec![
                Beside::Alone,
                Beside::One(i64::MIN),
                Beside::Two {
                    left: 0.1 + 0.2,
                    right: vec![true, false],
                },
            ],
            around: vec![Around::Alone, Around::One('ü'), two],
            by_name: [(crate::Id::new("a").unwrap(), (4, "b".into()))].into(),
            whole: json!({"a": [1, -2, 0.5, null, {"b": "c"}]}),
            nothing: (),
            usual: 7,
            three: [1., -2., 1e300],
        };
        serde_json::to_value(all).unwrap()
    }

    /// Both readers say the same about it.
    fn agrees<T: DeserializeOwned + Serialize>(value: &Value) -> bool {
        let written = |found: Option<T>| found.map(|found| serde_json::to_value(found).unwrap());
        let own = written(read(value));
        assert_eq!(own, written(T::deserialize(value).ok()), "{value}");
        own.is_some()
    }

    /// Every value that comes of this one by changing one thing in it.
    fn spoiled(value: &Value) -> Vec<Value> {
        let mut all = vec![
            Value::Null,
            json!(true),
            json!(-1),
            json!(1.5),
            json!("x"),
            json!({}),
            json!({"x": 1}),
        ];
        match value {
            Value::Object(fields) => {
                for (name, own) in fields {
                    let mut less = fields.clone();
                    less.remove(name);
                    all.push(less.into());
                    for other in spoiled(own) {
                        let mut fields = fields.clone();
                        fields.insert(name.clone(), other);
                        all.push(fields.into());
                    }
                }
                let mut more = fields.clone();
                more.insert("unknown".into(), json!([1]));
                all.push(more.into());
            }
            Value::Array(items) => {
                for at in 0..items.len() {
                    let mut less = items.clone();
                    less.remove(at);
                    all.push(less.into());
                    for other in spoiled(&items[at]) {
                        let mut items = items.clone();
                        items[at] = other;
                        all.push(items.into());
                    }
                }
                let mut more = items.clone();
                more.push(json!(1));
                all.push(more.into());
            }
            _ => {}
        }
        all
    }

    #[test]
    fn it_reads_and_refuses_what_the_usual_reader_does() {
        let value = all();
        assert!(agrees::<All>(&value));
        let spoiled = spoiled(&value);
        let good = spoiled.iter().filter(|value| agrees::<All>(value)).count();
        assert!(good > 0 && good < spoiled.len(), "{good}");
    }

    #[test]
    fn it_reads_the_types_of_the_server() {
        let quote = json!({"id": "m0", "author": "theo", "excerpt": "Who brings a rope?"});
        let message = json!({"id": "m1", "channel": "c", "seq": 4, "author": "mira", "at": 1,
            "body": "I do", "thread": null, "replyTo": quote, "attachments": ["a1"],
            "mentions": {"users": ["theo"], "roles": [], "channels": [], "everyone": false,
                "here": false},
            "mentionsMe": true, "reactions": [], "replies": null, "editedAt": 2,
            "deletedAt": null, "pinnedAt": null, "system": null});
        for value in spoiled(&message).iter().chain([&message]) {
            agrees::<chat::Message>(value);
        }
        let folder = json!({"id": "f", "parent": null, "name": "Trips", "position": 0});
        let library = json!({"folders": [folder], "tags": [], "notes": [], "next": null});
        assert!(agrees::<notes::Library>(&library));
        for value in spoiled(&library) {
            agrees::<notes::Library>(&value);
        }
        let grid = json!({"kind": "grid", "holds": {"rows": [["a", "b"], []]}});
        let mute = json!({"type": "until", "at": 5});
        assert!(agrees::<documents::Content>(&grid) && agrees::<notifications::Mute>(&mute));
        for value in spoiled(&grid).iter().chain(&spoiled(&mute)) {
            agrees::<documents::Content>(value);
            agrees::<notifications::Mute>(value);
            agrees::<access::Addon>(value);
            agrees::<Failure>(value);
            agrees::<Server>(value);
        }
    }

    #[test]
    fn a_struct_that_comes_as_a_list_is_refused() {
        let pair = json!(["f", null, "Trips", 0, 0]);
        assert!(notes::Folder::deserialize(&pair).is_ok());
        assert_eq!(read::<notes::Folder>(&pair), None);
    }

    #[test]
    fn json_that_goes_on_or_ends_early_is_refused() {
        assert_eq!(decode::<Vec<i64>>(b"[1, 2]"), Some(vec![1, 2]));
        // A number that a float can't hold.
        assert_eq!(
            decode::<i64>(b"9007199254740993"),
            Some(9_007_199_254_740_993)
        );
        assert_eq!(decode::<()>(b"null"), Some(()));
        assert_eq!(decode::<String>(&[b'"', 0xff, b'"']), None);
        for bad in [&b"[1, 2"[..], b"[1] 2", b"[\"1\"]", b"", b"[1, 2]\xff"] {
            assert_eq!(decode::<Vec<i64>>(bad), None);
        }
    }
}
