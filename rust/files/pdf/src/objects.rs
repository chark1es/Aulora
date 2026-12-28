//! Objects by reference, from the file or from an object stream.

use crate::Refusal;
use crate::filter;
use crate::lex::Lexer;
use crate::limits::{Budget, Limits};
use crate::parse::{DAMAGED, Parser};
use crate::scan;
use crate::value::{Dict, ObjectId, Value};
use crate::xref::{BROKEN, Location, Xref};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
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
    /// Whether nothing stands between the value and `endobj` or a stream. One
    /// held in an object stream has neither.
    pub closed: bool,
}

struct ObjectStream {
    data: Rc<Vec<u8>>,
    /// By index, the number of each object the cross-reference places here and
    /// where in `data` it starts. The rest of the header is not kept.
    held: HashMap<u32, (u32, usize)>,
}

/// A reference that PDFium and the specification may take differently.
pub(crate) const STALE: Refusal = Refusal("the file's references could be read two ways");

pub(crate) struct Reader<'a> {
    pub data: &'a [u8],
    pub xref: Xref,
    pub limits: Limits,
    pub budget: Budget,
    streams: RefCell<HashMap<u32, Rc<ObjectStream>>>,
    /// In a file with a loose table, the numbers only a scan would find.
    scanned: HashSet<u32>,
}

impl<'a> Reader<'a> {
    pub(crate) fn open(data: &'a [u8], limits: Limits) -> Result<Self, Refusal> {
        let budget = Budget::new(data.len(), &limits);
        let xref = Xref::read(data, &limits, &budget)?;
        let scanned = match xref.loose {
            true => scan::check(data, &xref, &limits, &budget)?,
            false => HashSet::new(),
        };
        Ok(Self {
            data,
            xref,
            limits,
            budget,
            streams: RefCell::default(),
            scanned,
        })
    }

    /// The bytes an object's spans are into.
    pub(crate) fn source<'b>(&'b self, object: &'b Object) -> &'b [u8] {
        object.source.as_ref().map_or(self.data, |held| held)
    }

    /// The object the cross-reference lists at a number.
    pub(crate) fn listed(&self, number: u32) -> Result<Option<(ObjectId, Object)>, Refusal> {
        let (generation, object) = match self.xref.entries.get(&number) {
            Some(&Location::At { offset, generation }) => {
                let id = ObjectId { number, generation };
                (generation, self.plain(id, offset)?)
            }
            Some(&Location::In { stream, index }) => (0, self.packed(number, stream, index)?),
            _ => return Ok(None),
        };
        Ok(Some((ObjectId { number, generation }, object)))
    }

    /// The object a reference names, or `None` where there is none. Refused
    /// where PDFium, which takes a number whatever the generation and
    /// remembers older sections, might find another.
    pub(crate) fn object(&self, id: ObjectId) -> Result<Option<Object>, Refusal> {
        let history = &self.xref.history;
        match self.listed(id.number)? {
            Some((found, object)) => {
                let mut older = history.outlives(found.number, found.generation);
                // Nor would it see into a stream it takes to be replaced.
                if let Some(&Location::In { stream, .. }) = self.xref.entries.get(&id.number) {
                    older |= history.outlives(stream, 0);
                }
                if found.generation != id.generation || older {
                    return Err(STALE);
                }
                Ok(Some(object))
            }
            None if history.was_used(id.number) || self.scanned.contains(&id.number) => Err(STALE),
            None => Ok(None),
        }
    }

    /// Whether the object is written as the word `null`. A missing or empty
    /// one is not, nor is one this reader is unsure of: readers could differ.
    pub(crate) fn written_null(&self, id: ObjectId) -> bool {
        let Ok(Some(object)) = self.object(id) else {
            return false;
        };
        if !matches!(object.value, Value::Null) {
            return false;
        }
        match self.xref.entries.get(&id.number) {
            Some(&Location::At { offset, .. }) => {
                let mut lexer = Lexer::new(self.data, offset);
                let header = lexer.integer().is_some() && lexer.integer().is_some();
                header
                    && lexer.keyword(b"obj")
                    && lexer.keyword(b"null")
                    && lexer.keyword(b"endobj")
            }
            Some(&Location::In { stream, index }) => {
                let Ok(held) = self.object_stream(stream) else {
                    return false;
                };
                let at = held.held.get(&index);
                at.is_some_and(|&(_, at)| Lexer::new(&held.data, at).keyword(b"null"))
            }
            _ => false,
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
        let closed = is_stream || after.keyword(b"endobj") || matches!(value, Value::Null);
        self.budget
            .parse(parser.lexer.at - offset.min(parser.lexer.at))?;
        Ok(Object {
            value,
            source: None,
            end: parser.lexer.at,
            is_stream,
            closed,
        })
    }

    fn packed(&self, number: u32, stream: u32, index: u32) -> Result<Object, Refusal> {
        let held = self.object_stream(stream)?;
        let &(found, at) = held.held.get(&index).ok_or(BROKEN)?;
        if found != number {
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
            closed: true,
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
        let held = Rc::new(self.unpack(number, &object)?);
        self.streams.borrow_mut().insert(number, held.clone());
        Ok(held)
    }

    fn unpack(&self, stream: u32, object: &Object) -> Result<ObjectStream, Refusal> {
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
        self.budget.header(count)?;
        let mut lexer = Lexer::new(&data, 0);
        let mut held = HashMap::new();
        for index in 0..count {
            let number = lexer.integer().ok_or(BROKEN)?;
            let at = lexer.integer().and_then(|at| at.checked_add(first));
            let at = at.and_then(|at| usize::try_from(at).ok());
            let at = at.filter(|&at| at < data.len()).ok_or(BROKEN)?;
            let index = u32::try_from(index).map_err(|_| BROKEN)?;
            let here = Location::In { stream, index };
            if let Ok(number) = u32::try_from(number)
                && self.xref.entries.get(&number) == Some(&here)
            {
                held.insert(index, (number, at));
            }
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

    /// A stream's bytes as they are stored.
    pub(crate) fn raw(&self, object: &Object) -> Result<&'a [u8], Refusal> {
        let Value::Dict(dict) = &object.value else {
            return Err(DAMAGED);
        };
        // Only an object written in the file can be a stream.
        if !object.is_stream || object.source.is_some() {
            return Err(DAMAGED);
        }
        stream_data(Lexer::new(self.data, object.end), self.length(dict)?)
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
