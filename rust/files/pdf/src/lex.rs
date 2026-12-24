//! PDF's tokens: white space, comments, delimiters and regular characters.

pub(crate) fn is_white(byte: u8) -> bool {
    matches!(byte, 0 | 9 | 10 | 12 | 13 | 32)
}

fn is_delimiter(byte: u8) -> bool {
    b"()<>[]{}/%".contains(&byte)
}

pub(crate) fn is_regular(byte: u8) -> bool {
    !is_white(byte) && !is_delimiter(byte)
}

#[derive(Clone, Copy)]
pub(crate) struct Lexer<'a> {
    pub data: &'a [u8],
    pub at: usize,
}

impl<'a> Lexer<'a> {
    pub(crate) fn new(data: &'a [u8], at: usize) -> Self {
        Self {
            data,
            at: at.min(data.len()),
        }
    }

    pub(crate) fn peek(&self) -> Option<u8> {
        self.data.get(self.at).copied()
    }

    pub(crate) fn rest(&self) -> &'a [u8] {
        &self.data[self.at..]
    }

    /// Passes over white space and comments.
    pub(crate) fn skip(&mut self) {
        while let Some(byte) = self.peek() {
            if byte == b'%' {
                while !matches!(self.peek(), None | Some(b'\r' | b'\n')) {
                    self.at += 1;
                }
            } else if is_white(byte) {
                self.at += 1;
            } else {
                return;
            }
        }
    }

    /// The run of regular characters here, which may be empty.
    pub(crate) fn regular(&mut self) -> &'a [u8] {
        let start = self.at;
        while self.peek().is_some_and(is_regular) {
            self.at += 1;
        }
        &self.data[start..self.at]
    }

    /// Takes `word` if it is the next whole token.
    pub(crate) fn keyword(&mut self, word: &[u8]) -> bool {
        let mut ahead = *self;
        ahead.skip();
        let found = ahead.regular() == word;
        if found {
            *self = ahead;
        }
        found
    }

    /// Takes the next token if it is an unsigned whole number.
    pub(crate) fn integer(&mut self) -> Option<u64> {
        let mut ahead = *self;
        ahead.skip();
        let token = ahead.regular();
        if token.is_empty() || !token.iter().all(u8::is_ascii_digit) {
            return None;
        }
        let number = std::str::from_utf8(token).ok()?.parse().ok()?;
        *self = ahead;
        Some(number)
    }
}
