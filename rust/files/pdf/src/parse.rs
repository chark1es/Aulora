//! Reads one value. Recursion is bounded by `Limits::depth`.

use crate::Refusal;
use crate::lex::{Lexer, is_white};
use crate::limits::{Limits, TOO_MUCH};
use crate::value::{Array, Dict, Item, ObjectId, Value};
use std::collections::HashSet;

pub(crate) const DAMAGED: Refusal = Refusal("the file is damaged");

pub(crate) struct Parser<'a> {
    pub lexer: Lexer<'a>,
    depth: usize,
    values: usize,
}

impl<'a> Parser<'a> {
    pub(crate) fn new(lexer: Lexer<'a>, limits: &Limits) -> Self {
        Self {
            lexer,
            depth: limits.depth,
            values: limits.values,
        }
    }

    /// The next value, with where it stands.
    pub(crate) fn item(&mut self) -> Result<Item, Refusal> {
        self.lexer.skip();
        let start = self.lexer.at;
        self.values = self.values.checked_sub(1).ok_or(TOO_MUCH)?;
        let value = match self.lexer.peek().ok_or(DAMAGED)? {
            b'/' => Value::Name(self.name()?),
            b'(' => Value::Text(self.literal()?),
            b'<' if self.lexer.rest().starts_with(b"<<") => Value::Dict(self.dict()?),
            b'<' => Value::Text(self.hex()?),
            b'[' => Value::Array(self.array()?),
            _ => self.word()?,
        };
        Ok(Item {
            value,
            span: start..self.lexer.at,
        })
    }

    fn name(&mut self) -> Result<Vec<u8>, Refusal> {
        self.lexer.at += 1;
        let raw = self.lexer.regular();
        let mut name = Vec::with_capacity(raw.len());
        let mut at = 0;
        while at < raw.len() {
            let escaped = raw.get(at + 1..at + 3).and_then(pair);
            match (raw[at], escaped) {
                (b'#', Some(byte)) => {
                    name.push(byte);
                    at += 3;
                }
                (byte, _) => {
                    name.push(byte);
                    at += 1;
                }
            }
        }
        Ok(name)
    }

    fn literal(&mut self) -> Result<Vec<u8>, Refusal> {
        self.lexer.at += 1;
        let (mut text, mut open) = (Vec::new(), 1usize);
        loop {
            let byte = self.lexer.peek().ok_or(DAMAGED)?;
            self.lexer.at += 1;
            match byte {
                b'(' => open += 1,
                b')' => open -= 1,
                b'\\' => {
                    self.escape(&mut text)?;
                    continue;
                }
                _ => {}
            }
            if open == 0 {
                return Ok(text);
            }
            text.push(byte);
        }
    }

    fn escape(&mut self, text: &mut Vec<u8>) -> Result<(), Refusal> {
        let byte = self.lexer.peek().ok_or(DAMAGED)?;
        self.lexer.at += 1;
        match byte {
            b'n' => text.push(b'\n'),
            b'r' => text.push(b'\r'),
            b't' => text.push(b'\t'),
            b'b' => text.push(8),
            b'f' => text.push(12),
            b'0'..=b'7' => {
                let mut code = u32::from(byte - b'0');
                for _ in 0..2 {
                    let Some(digit @ b'0'..=b'7') = self.lexer.peek() else {
                        break;
                    };
                    code = code * 8 + u32::from(digit - b'0');
                    self.lexer.at += 1;
                }
                text.push(code as u8);
            }
            b'\r' if self.lexer.peek() == Some(b'\n') => self.lexer.at += 1,
            b'\r' | b'\n' => {}
            other => text.push(other),
        }
        Ok(())
    }

    fn hex(&mut self) -> Result<Vec<u8>, Refusal> {
        self.lexer.at += 1;
        let mut digits = Vec::new();
        loop {
            let byte = self.lexer.peek().ok_or(DAMAGED)?;
            self.lexer.at += 1;
            match byte {
                b'>' => break,
                _ if is_white(byte) => {}
                _ => digits.push(digit(byte).ok_or(DAMAGED)?),
            }
        }
        let pairs = digits.chunks(2);
        Ok(pairs
            .map(|p| p[0] * 16 + p.get(1).copied().unwrap_or(0))
            .collect())
    }

    fn enter(&mut self) -> Result<(), Refusal> {
        self.depth = self.depth.checked_sub(1).ok_or(TOO_MUCH)?;
        Ok(())
    }

    fn array(&mut self) -> Result<Array, Refusal> {
        self.enter()?;
        let start = self.lexer.at;
        self.lexer.at += 1;
        let mut items = Vec::new();
        loop {
            self.lexer.skip();
            if self.lexer.peek() == Some(b']') {
                self.lexer.at += 1;
                self.depth += 1;
                let span = start..self.lexer.at;
                return Ok(Array { items, span });
            }
            items.push(self.item()?);
        }
    }

    fn dict(&mut self) -> Result<Dict, Refusal> {
        self.enter()?;
        let start = self.lexer.at;
        self.lexer.at += 2;
        let mut entries: Vec<(Vec<u8>, Item)> = Vec::new();
        let mut stray = false;
        loop {
            self.lexer.skip();
            if self.lexer.rest().starts_with(b">>") {
                self.lexer.at += 2;
                break;
            }
            if self.lexer.peek() != Some(b'/') {
                self.pass_over()?;
                stray = true;
                continue;
            }
            let key = self.name()?;
            entries.push((key, self.item()?));
        }
        self.depth += 1;
        let mut seen = HashSet::with_capacity(entries.len());
        let duplicate = !entries.iter().all(|(key, _)| seen.insert(key.as_slice()));
        Ok(Dict {
            entries,
            span: start..self.lexer.at,
            duplicate,
            stray,
        })
    }

    /// One token that isn't a key. What would run past the object's end is
    /// not passed over.
    fn pass_over(&mut self) -> Result<(), Refusal> {
        match self.lexer.peek().ok_or(DAMAGED)? {
            b'(' | b'<' | b'[' => {
                self.item()?;
            }
            b')' | b']' | b'>' | b'{' | b'}' => self.lexer.at += 1,
            _ => {
                let token = self.lexer.regular();
                if matches!(token, b"endobj" | b"stream" | b"endstream") {
                    return Err(DAMAGED);
                }
                self.values = self.values.checked_sub(1).ok_or(TOO_MUCH)?;
            }
        }
        Ok(())
    }

    /// A number, a reference or one of the three words.
    fn word(&mut self) -> Result<Value, Refusal> {
        let token = self.lexer.regular();
        match token {
            b"true" => Ok(Value::Bool(true)),
            b"false" => Ok(Value::Bool(false)),
            b"null" => Ok(Value::Null),
            [b'0'..=b'9' | b'+' | b'-' | b'.', ..] => Ok(self.number(token)),
            _ => Err(DAMAGED),
        }
    }

    fn number(&mut self, token: &[u8]) -> Value {
        let text = std::str::from_utf8(token).unwrap_or("?");
        if let Ok(whole) = text.parse::<i64>() {
            return self.reference(whole).unwrap_or(Value::Int(whole));
        }
        let plain = !text.contains(['e', 'E', 'n', 'N']);
        let real = text.parse::<f64>().ok().filter(|_| plain);
        Value::Real(real.unwrap_or(f64::NAN))
    }

    /// `12 0 R`, if that is what `whole` starts.
    fn reference(&mut self, whole: i64) -> Option<Value> {
        let number = u32::try_from(whole).ok()?;
        let mut ahead = self.lexer;
        let generation = u16::try_from(ahead.integer()?).ok()?;
        if !ahead.keyword(b"R") {
            return None;
        }
        self.lexer = ahead;
        Some(Value::Ref(ObjectId { number, generation }))
    }
}

fn digit(byte: u8) -> Option<u8> {
    char::from(byte).to_digit(16).map(|d| d as u8)
}

fn pair(text: &[u8]) -> Option<u8> {
    Some(digit(text[0])? * 16 + digit(text[1])?)
}
