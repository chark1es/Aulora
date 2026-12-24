//! A table whose entries aren't 20 bytes each may be one PDFium can't use. It
//! then reads through the file from the start, a later object replacing an
//! earlier. Such a file is edited only if it is nothing but whole objects,
//! tables and trailers, and reading through it finds what the table says.

use crate::Refusal;
use crate::lex::Lexer;
use crate::limits::{Budget, Limits, TOO_MUCH};
use crate::parse::Parser;
use crate::value::{Dict, ObjectId, Value};
use crate::xref::{BROKEN, Location, Xref};
use std::collections::{HashMap, HashSet};

struct Walk<'a> {
    lexer: Lexer<'a>,
    limits: &'a Limits,
    /// Where each number is last written.
    found: HashMap<u32, usize>,
    root: ObjectId,
}

impl Walk<'_> {
    fn value(&mut self) -> Result<Value, Refusal> {
        let mut parser = Parser::new(self.lexer, self.limits);
        let item = parser.item().map_err(|_| BROKEN)?;
        self.lexer = parser.lexer;
        Ok(item.value)
    }

    /// Every trailer, a stream's among them, must lead to the same catalog.
    fn rooted(&self, trailer: &Dict) -> Result<(), Refusal> {
        match trailer.get(b"Root") {
            None => Ok(()),
            Some(&Value::Ref(found)) if found == self.root => Ok(()),
            Some(_) => Err(BROKEN),
        }
    }

    /// `number generation obj … endobj`, the number already taken.
    fn object(&mut self, number: u64, at: usize) -> Result<(), Refusal> {
        let header = (self.lexer.integer(), self.lexer.keyword(b"obj"));
        let (Some(_), true) = header else {
            return Err(BROKEN);
        };
        let number = u32::try_from(number).map_err(|_| BROKEN)?;
        self.found.insert(number, at);
        if self.found.len() > self.limits.objects {
            return Err(TOO_MUCH);
        }
        if self.lexer.keyword(b"endobj") {
            return Ok(());
        }
        let value = self.value()?;
        if self.lexer.keyword(b"stream") {
            if let Value::Dict(dict) = &value
                && dict.name(b"Type") == Some(b"XRef")
            {
                self.rooted(dict)?;
            }
            let rest = self.lexer.rest();
            let end = rest.windows(9).position(|w| w == b"endstream");
            self.lexer.at += end.ok_or(BROKEN)? + 9;
        }
        let closed = self.lexer.keyword(b"endobj");
        closed.then_some(()).ok_or(BROKEN)
    }

    /// A table's subsections, up to `trailer` and its dictionary.
    fn table(&mut self) -> Result<(), Refusal> {
        while !self.lexer.keyword(b"trailer") {
            let number = self.lexer.integer().is_some();
            if !(number || self.lexer.keyword(b"n") || self.lexer.keyword(b"f")) {
                return Err(BROKEN);
            }
        }
        match self.value()? {
            Value::Dict(trailer) => self.rooted(&trailer),
            _ => Err(BROKEN),
        }
    }

    fn all(&mut self) -> Result<(), Refusal> {
        loop {
            self.lexer.skip();
            if self.lexer.peek().is_none() {
                return Ok(());
            }
            let at = self.lexer.at;
            if self.lexer.keyword(b"xref") {
                self.table()?;
            } else if self.lexer.keyword(b"startxref") {
                self.lexer.integer().ok_or(BROKEN)?;
            } else {
                let number = self.lexer.integer().ok_or(BROKEN)?;
                self.object(number, at)?;
            }
        }
    }
}

/// Returns the numbers that only reading through the file would find.
pub(crate) fn check(
    data: &[u8],
    xref: &Xref,
    limits: &Limits,
    budget: &Budget,
) -> Result<HashSet<u32>, Refusal> {
    budget.parse(data.len())?;
    let mut walk = Walk {
        lexer: Lexer::new(data, 0),
        limits,
        found: HashMap::new(),
        root: xref.root,
    };
    walk.all()?;
    let mut found = walk.found;
    for (number, location) in &xref.entries {
        let here = match *location {
            Location::Free => continue,
            Location::At { offset, .. } => {
                let mut lexer = Lexer::new(data, offset);
                lexer.skip();
                Some(lexer.at)
            }
            Location::In { .. } => None,
        };
        if found.remove(number) != here {
            return Err(BROKEN);
        }
    }
    Ok(found.into_keys().collect())
}
