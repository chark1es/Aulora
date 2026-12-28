//! What a font makes of a string: codes, how wide each is and which characters
//! it stands for. The font program itself is not read.

use super::decode::{self, Room};
use super::encoding::{self, Base};
use super::interpret::{Token, Tokens};
use super::widths;
use crate::objects::Reader;
use crate::value::{Dict, Value};
use std::collections::HashMap;

/// Codes one font's map may name. There are 65,536 codes of two bytes.
const MOST_MAPPED: usize = 200_000;

pub(crate) struct Font {
    /// Codes take two bytes, not one.
    wide: bool,
    /// Whether the codes themselves are UTF-16.
    utf16: bool,
    widths: HashMap<u32, f64>,
    other: f64,
    /// From `/ToUnicode`, which goes before all else.
    mapped: HashMap<u32, String>,
    base: Option<Base>,
    /// Codes the encoding's differences name; None for a name that says
    /// nothing.
    named: HashMap<u8, Option<String>>,
    /// The name of a standard font whose widths the file leaves out.
    standard: Option<String>,
    /// Below and above the line, in ems.
    pub heights: (f64, f64),
    /// Whether all that was needed could be read.
    pub complete: bool,
}

/// A code as shown.
pub(crate) struct Shown {
    pub text: Option<String>,
    /// In ems.
    pub width: f64,
    /// A blank that word spacing widens: the single byte 32.
    pub blank: bool,
}

fn numeric(reader: &Reader, value: Option<&Value>) -> Option<f64> {
    let resolved = reader.resolve(value?).ok()?;
    match *resolved.value() {
        Value::Int(number) => Some(number as f64),
        Value::Real(number) if number.is_finite() => Some(number),
        _ => None,
    }
}

pub(crate) fn dictionary(reader: &Reader, value: Option<&Value>) -> Option<Dict> {
    match reader.resolve(value?).ok()?.value() {
        Value::Dict(dict) => Some(dict.clone()),
        _ => None,
    }
}

fn values(reader: &Reader, value: Option<&Value>) -> Option<Vec<Value>> {
    match reader.resolve(value?).ok()?.value() {
        Value::Array(array) => Some(array.items.iter().map(|i| i.value.clone()).collect()),
        _ => None,
    }
}

/// The font's name without the tag a subset has in front of it.
fn plain_name(font: &Dict) -> String {
    let name = String::from_utf8_lossy(font.name(b"BaseFont").unwrap_or_default()).into_owned();
    match name.split_once('+') {
        Some((tag, rest)) if tag.len() == 6 => rest.to_owned(),
        _ => name,
    }
}

fn heights(reader: &Reader, descriptor: Option<&Dict>) -> (f64, f64) {
    let stated = |key: &[u8]| numeric(reader, descriptor?.get(key)).map(|n| n / 1000.0);
    // Writers leave these out, or state them in other units.
    let above = stated(b"Ascent").filter(|a| (0.3..=1.5).contains(a));
    let below = stated(b"Descent").map(|d| -d.abs());
    let below = below.filter(|d| (-0.6..=0.0).contains(d));
    (below.unwrap_or(-0.21), above.unwrap_or(0.8))
}

/// A code or the text it stands for, both written as big-endian bytes.
fn number(bytes: &[u8]) -> Option<u32> {
    let small = (1..=4).contains(&bytes.len());
    small.then(|| bytes.iter().fold(0, |n, &b| n << 8 | u32::from(b)))
}

fn utf16(bytes: &[u8]) -> Option<String> {
    let units = bytes.as_chunks::<2>().0.iter();
    let units: Vec<u16> = units.map(|&pair| u16::from_be_bytes(pair)).collect();
    let text = String::from_utf16(&units).ok()?;
    (!text.is_empty() && !text.contains('\0')).then_some(text)
}

/// The text after `text`, `by` places on, as a range of codes maps to them.
fn after(text: &str, by: u32) -> Option<String> {
    let last = text.chars().next_back()?;
    let moved = char::from_u32((last as u32).checked_add(by)?)?;
    let kept = &text[..text.len() - last.len_utf8()];
    Some(format!("{kept}{moved}"))
}

/// Reads a `/ToUnicode` map: single codes and ranges.
fn map(data: &[u8], reader: &Reader) -> HashMap<u32, String> {
    let mut found = HashMap::new();
    let mut held: Vec<Value> = Vec::new();
    for token in Tokens::new(data, &reader.limits) {
        let word = match token {
            Token::Operand(value) => {
                held.push(value);
                // A block holds a hundred entries at most.
                if held.len() > 100_000 {
                    return found;
                }
                continue;
            }
            Token::Word(word) => word,
            Token::Damage => continue,
        };
        match word {
            b"endbfchar" => {
                for pair in held.as_chunks::<2>().0 {
                    if let [Value::Text(code), Value::Text(text)] = pair
                        && let (Some(code), Some(text)) = (number(code), utf16(text))
                    {
                        found.insert(code, text);
                    }
                }
            }
            b"endbfrange" => {
                for entry in held.as_chunks::<3>().0 {
                    range(entry, &mut found);
                }
            }
            _ => {}
        }
        held.clear();
        if found.len() > MOST_MAPPED {
            return found;
        }
    }
    found
}

fn range([first, last, to]: &[Value; 3], found: &mut HashMap<u32, String>) {
    let (Value::Text(first), Value::Text(last)) = (first, last) else {
        return;
    };
    let (Some(first), Some(last)) = (number(first), number(last)) else {
        return;
    };
    let codes = (first..=last).take(65_536);
    match to {
        Value::Text(start) => {
            let Some(start) = utf16(start) else { return };
            for (by, code) in (0..).zip(codes) {
                if let Some(text) = after(&start, by) {
                    found.insert(code, text);
                }
            }
        }
        Value::Array(each) => {
            for (code, item) in codes.zip(&each.items) {
                if let Value::Text(text) = &item.value
                    && let Some(text) = utf16(text)
                {
                    found.insert(code, text);
                }
            }
        }
        _ => {}
    }
}

impl Font {
    pub fn read(reader: &Reader, font: &Dict, room: &Room) -> Self {
        let mut made = match font.name(b"Subtype") {
            Some(b"Type0") => Self::composite(reader, font),
            _ => Self::simple(reader, font),
        };
        if let Some(value @ Value::Ref(_)) = font.get(b"ToUnicode") {
            let object = reader.resolve(value);
            let data = match &object {
                Ok(crate::objects::Resolved::Object(o)) => decode::stream(reader, o, room),
                _ => None,
            };
            made.complete &= data.is_some();
            made.mapped = map(&data.unwrap_or_default(), reader);
        }
        made
    }

    fn empty(wide: bool) -> Self {
        Self {
            wide,
            utf16: false,
            widths: HashMap::new(),
            other: 0.0,
            mapped: HashMap::new(),
            base: None,
            named: HashMap::new(),
            standard: None,
            heights: (-0.21, 0.8),
            complete: true,
        }
    }

    fn simple(reader: &Reader, font: &Dict) -> Self {
        let mut made = Self::empty(false);
        let descriptor = dictionary(reader, font.get(b"FontDescriptor"));
        made.heights = heights(reader, descriptor.as_ref());
        made.encoding(reader, font, descriptor.as_ref());
        // A Type 3 font has units of its own.
        let drawn = font.name(b"Subtype") == Some(b"Type3");
        let unit = match values(reader, font.get(b"FontMatrix")).filter(|_| drawn) {
            Some(matrix) => numeric(reader, matrix.first()).unwrap_or(0.001),
            None => 0.001,
        };
        let listed = values(reader, font.get(b"Widths"));
        let first = numeric(reader, font.get(b"FirstChar")).unwrap_or(0.0);
        if let Some(listed) = listed {
            for (code, width) in (first as u32..256).zip(&listed) {
                if let Some(width) = numeric(reader, Some(width)) {
                    made.widths.insert(code, width * unit);
                }
            }
            let missing = descriptor.as_ref().and_then(|d| d.get(b"MissingWidth"));
            made.other = numeric(reader, missing).unwrap_or(0.0) * unit;
        } else {
            made.standard = Some(plain_name(font));
        }
        made
    }

    fn encoding(&mut self, reader: &Reader, font: &Dict, descriptor: Option<&Dict>) {
        let name = plain_name(font);
        let pictures = name.contains("Symbol") || name.contains("Dingbats");
        let flags = descriptor.and_then(|d| numeric(reader, d.get(b"Flags")));
        // Its own encoding is in the font program, which isn't read.
        let symbolic = pictures || flags.is_some_and(|f| f as i64 & 4 != 0);
        let own = match font.name(b"Subtype") {
            Some(b"TrueType") => Base::Windows,
            _ => Base::Standard,
        };
        self.base = (!symbolic).then_some(own);
        let Some(stated) = font.get(b"Encoding") else {
            return;
        };
        let Ok(resolved) = reader.resolve(stated) else {
            self.complete = false;
            return;
        };
        match resolved.value() {
            Value::Name(name) => self.base = Base::named(name).or(self.base),
            Value::Dict(dict) => {
                let base = dict.name(b"BaseEncoding").and_then(Base::named);
                self.base = base.or(self.base);
                let mut code = 0u32;
                for value in values(reader, dict.get(b"Differences")).unwrap_or_default() {
                    match value {
                        Value::Int(next) => code = u32::try_from(next).unwrap_or(256),
                        Value::Name(name) => {
                            if let Ok(code) = u8::try_from(code) {
                                self.named.insert(code, encoding::glyph(&name));
                            }
                            code = code.saturating_add(1);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn composite(reader: &Reader, font: &Dict) -> Self {
        let mut made = Self::empty(true);
        let encoding = font.name(b"Encoding").unwrap_or_default();
        made.utf16 = encoding.starts_with(b"Uni")
            && (encoding.ends_with(b"UCS2-H") || encoding.ends_with(b"UTF16-H"));
        // Codes of other maps may take another number of bytes.
        made.complete = made.utf16 || encoding == b"Identity-H";
        let inner = values(reader, font.get(b"DescendantFonts")).unwrap_or_default();
        let Some(inner) = dictionary(reader, inner.first()) else {
            made.complete = false;
            return made;
        };
        let descriptor = dictionary(reader, inner.get(b"FontDescriptor"));
        made.heights = heights(reader, descriptor.as_ref());
        made.other = numeric(reader, inner.get(b"DW")).unwrap_or(1000.0) / 1000.0;
        let listed = values(reader, inner.get(b"W")).unwrap_or_default();
        made.wide_widths(reader, &listed);
        made
    }

    /// `first [w1 w2 ...]` or `first last w`, over and over.
    fn wide_widths(&mut self, reader: &Reader, listed: &[Value]) {
        let whole = |value: Option<&Value>| match numeric(reader, value) {
            Some(n) if (0.0..65_536.0).contains(&n) => Some(n as u32),
            _ => None,
        };
        let mut at = 0;
        while let Some(first) = whole(listed.get(at)) {
            if let Some(each) = values(reader, listed.get(at + 1)) {
                for (code, width) in (first..65_536).zip(&each) {
                    if let Some(width) = numeric(reader, Some(width)) {
                        self.widths.insert(code, width / 1000.0);
                    }
                }
                at += 2;
                continue;
            }
            let last = whole(listed.get(at + 1));
            let width = numeric(reader, listed.get(at + 2));
            let (Some(last), Some(width)) = (last, width) else {
                break;
            };
            // Ranges that cover everything over and over are read once.
            if self.widths.len() < MOST_MAPPED && at < 200_000 {
                for code in first..=last {
                    self.widths.insert(code, width / 1000.0);
                }
            }
            at += 3;
        }
        self.complete &= at >= listed.len();
    }

    fn character(&self, code: u32) -> Option<String> {
        if let Some(found) = self.mapped.get(&code) {
            return Some(found.clone());
        }
        if self.wide {
            let found = char::from_u32(code).filter(|c| self.utf16 && !c.is_control());
            return found.map(|c| c.to_string());
        }
        let code = u8::try_from(code).ok()?;
        if let Some(named) = self.named.get(&code) {
            return named.clone();
        }
        self.base?.character(code).map(|c| c.to_string())
    }

    fn width(&self, code: u32, text: Option<&str>) -> f64 {
        if let Some(name) = &self.standard {
            let character = text.and_then(|t| t.chars().next()).unwrap_or('\0');
            return widths::standard(name, character) / 1000.0;
        }
        self.widths.get(&code).copied().unwrap_or(self.other)
    }

    /// Each code of a string.
    pub fn shown<'s>(&'s self, string: &'s [u8]) -> impl Iterator<Item = Shown> + 's {
        let size = if self.wide { 2 } else { 1 };
        string.chunks(size).map(move |bytes| {
            let code = number(bytes).unwrap_or_default();
            let text = self.character(code);
            Shown {
                width: self.width(code, text.as_deref()),
                text,
                blank: bytes == b" ",
            }
        })
    }
}
