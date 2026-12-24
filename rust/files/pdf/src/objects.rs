//! Objects by reference, from the file or from an object stream.

use crate::Refusal;
use crate::filter;
use crate::lex::Lexer;
use crate::limits::{Budget, Limits};
use crate::parse::{DAMAGED, Parser};
use crate::value::{Dict, ObjectId, Value};
use crate::xref::{BROKEN, Location, Xref};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// The raw bytes of a stream whose dictionary ends at `lexer`. The length
/// must lead to `endstream`: a reader would otherwise go looking for it.
pub(crate) fn stream_data(mut lexer: Lexer<'_>, length: u64) -> Result<&[u8], Refusal> {
    if !lexer.keyword(b"stream") {
        return Err(DAMAGED);
    }
    if lexer.peek() == Some(b'\r') {
        lexer.at += 1;
    }
    if lexer.peek() == Some(b'\n') {
        lexer.at += 1;
    }
    let length = usize::try_from(length).map_err(|_| DAMAGED)?;
    let data = lexer.rest().get(..length).ok_or(DAMAGED)?;
    lexer.at += length;
    if !lexer.keyword(b"endstream") {
        return Err(DAMAGED);
    }
    Ok(data)
}

/// An object's value and the bytes its spans are into.
pub(crate) struct Object {
    pub value: Value,
    source: Option<Rc<Vec<u8>>>,
    /// Where a stream's `stream` keyword would be looked for.
    end: usize,
    pub is_stream: bool,
}

struct ObjectStream {
    data: Rc<Vec<u8>>,
    /// The number and place in `data` of each object held.
    held: Vec<(u64, usize)>,
}

pub(crate) struct Reader<'a> {
    pub data: &'a [u8],
    pub xref: Xref,
    pub limits: Limits,
    pub budget: Budget,
    streams: RefCell<HashMap<u32, Rc<ObjectStream>>>,
}

impl<'a> Reader<'a> {
    pub(crate) fn open(data: &'a [u8], limits: Limits) -> Result<Self, Refusal> {
        let budget = Budget::new(data.len(), &limits);
        let xref = Xref::read(data, &limits, &budget)?;
        Ok(Self {
            data,
            xref,
            limits,
            budget,
            streams: RefCell::default(),
        })
    }

    /// The bytes an object's spans are into.
    pub(crate) fn source<'b>(&'b self, object: &'b Object) -> &'b [u8] {
        object.source.as_ref().map_or(self.data, |held| held)
    }

    /// The object a reference names, or `None` where there is none.
    pub(crate) fn object(&self, id: ObjectId) -> Result<Option<Object>, Refusal> {
        match self.xref.entries.get(&id.number) {
            Some(&Location::At { offset, generation }) if generation == id.generation => {
                self.plain(id, offset).map(Some)
            }
            Some(&Location::In { stream, index }) if id.generation == 0 => {
                self.packed(id.number, stream, index).map(Some)
            }
            _ => Ok(None),
        }
    }

    /// An object written in the file, whose header must name it.
    fn plain(&self, id: ObjectId, offset: usize) -> Result<Object, Refusal> {
        let mut lexer = Lexer::new(self.data, offset);
        let number = lexer.integer() == Some(u64::from(id.number));
        let generation = lexer.integer() == Some(u64::from(id.generation));
        if !(number && generation && lexer.keyword(b"obj")) {
            return Err(BROKEN);
        }
        let mut parser = Parser::new(lexer, &self.limits);
        parser.lexer.skip();
        let value = if parser.lexer.keyword(b"endobj") {
            Value::Null
        } else {
            parser.item()?.value
        };
        let mut after = parser.lexer;
        let is_stream = after.keyword(b"stream");
        self.budget
            .parse(parser.lexer.at - offset.min(parser.lexer.at))?;
        Ok(Object {
            value,
            source: None,
            end: parser.lexer.at,
            is_stream,
        })
    }

    fn packed(&self, number: u32, stream: u32, index: u32) -> Result<Object, Refusal> {
        let held = self.object_stream(stream)?;
        let entry = held.held.get(index as usize);
        let &(found, at) = entry.ok_or(BROKEN)?;
        if found != u64::from(number) {
            return Err(BROKEN);
        }
        let mut parser = Parser::new(Lexer::new(&held.data, at), &self.limits);
        let value = parser.item()?.value;
        self.budget.parse(parser.lexer.at - at)?;
        Ok(Object {
            value,
            source: Some(held.data.clone()),
            end: parser.lexer.at,
            is_stream: false,
        })
    }

    fn object_stream(&self, number: u32) -> Result<Rc<ObjectStream>, Refusal> {
        if let Some(held) = self.streams.borrow().get(&number) {
            return Ok(held.clone());
        }
        // A stream can't itself be held in one, so this can't go round.
        let Some(&Location::At { offset, generation }) = self.xref.entries.get(&number) else {
            return Err(BROKEN);
        };
        let id = ObjectId { number, generation };
        let object = self.plain(id, offset)?;
        let held = Rc::new(self.unpack(&object)?);
        self.streams.borrow_mut().insert(number, held.clone());
        Ok(held)
    }

    fn unpack(&self, object: &Object) -> Result<ObjectStream, Refusal> {
        let Value::Dict(dict) = &object.value else {
            return Err(BROKEN);
        };
        if !dict.sound() || dict.name(b"Type") != Some(b"ObjStm") {
            return Err(BROKEN);
        }
        let raw = stream_data(Lexer::new(self.data, object.end), self.length(dict)?)?;
        let data = filter::decode(dict, raw, &self.limits, &self.budget)?;
        let count = dict.count(b"N").ok_or(BROKEN)?;
        let first = dict.count(b"First").ok_or(BROKEN)?;
        let mut lexer = Lexer::new(&data, 0);
        let mut held = Vec::new();
        for _ in 0..count {
            let number = lexer.integer().ok_or(BROKEN)?;
            let at = lexer.integer().and_then(|at| at.checked_add(first));
            let at = at.and_then(|at| usize::try_from(at).ok());
            held.push((number, at.filter(|&at| at < data.len()).ok_or(BROKEN)?));
        }
        self.budget.parse(lexer.at)?;
        Ok(ObjectStream {
            data: Rc::new(data),
            held,
        })
    }

    /// A stream's `/Length`, which may be a reference to a number.
    fn length(&self, dict: &Dict) -> Result<u64, Refusal> {
        let found = match dict.get(b"Length") {
            Some(Value::Ref(id)) => {
                let location = self.xref.entries.get(&id.number);
                let Some(&Location::At { offset, .. }) = location else {
                    return Err(BROKEN);
                };
                match self.plain(*id, offset)?.value {
                    Value::Int(number) => u64::try_from(number).ok(),
                    _ => None,
                }
            }
            _ => dict.count(b"Length"),
        };
        found.ok_or(BROKEN)
    }

    /// What `value` stands for: itself, or the object it refers to. A reference
    /// to nothing is null.
    pub(crate) fn resolve<'v>(&self, value: &'v Value) -> Result<Resolved<'v>, Refusal> {
        let Value::Ref(id) = value else {
            return Ok(Resolved::Direct(value));
        };
        match self.object(*id)? {
            None => Ok(Resolved::Direct(&Value::Null)),
            Some(object) if matches!(object.value, Value::Ref(_)) => Err(DAMAGED),
            Some(object) => Ok(Resolved::Object(object)),
        }
    }
}

pub(crate) enum Resolved<'v> {
    Direct(&'v Value),
    Object(Object),
}

impl Resolved<'_> {
    pub(crate) fn value(&self) -> &Value {
        match self {
            Self::Direct(value) => value,
            Self::Object(object) => &object.value,
        }
    }
}
