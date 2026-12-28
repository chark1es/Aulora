//! Runs a page's content as far as text needs it: the transformations, the
//! text operators and the forms drawn. Colours, paths and pictures are passed
//! over. Nothing in a content stream can do more than draw.

use super::Collector;
use super::decode::{self, Room};
use super::font::{Font, dictionary};
use super::matrix::Matrix;
use crate::Refusal;
use crate::lex::{Lexer, is_regular, is_white};
use crate::limits::{Limits, TOO_MUCH};
use crate::objects::{Reader, Resolved};
use crate::parse::Parser;
use crate::value::{Dict, ObjectId, Value};
use std::collections::HashMap;
use std::rc::Rc;

/// Forms inside forms, and graphics states saved.
const DEEPEST: usize = 16;
const MOST_SAVED: usize = 1_000;
/// Operands one operator may have.
const MOST_HELD: usize = 10_000;

pub(crate) enum Token<'a> {
    Operand(Value),
    Word(&'a [u8]),
    /// Something that is neither, which was passed over.
    Damage,
}

/// Content and maps as operands and the words after them.
pub(crate) struct Tokens<'a, 'l> {
    lexer: Lexer<'a>,
    limits: &'l Limits,
}

impl<'a, 'l> Tokens<'a, 'l> {
    pub fn new(data: &'a [u8], limits: &'l Limits) -> Self {
        Self {
            lexer: Lexer::new(data, 0),
            limits,
        }
    }

    /// Passes over an inline picture's data, up to its `EI`.
    pub fn picture(&mut self) {
        let rest = self.lexer.rest();
        let ends = |w: &[u8]| is_white(w[0]) && w[1..3] == *b"EI" && !is_regular(w[3]);
        let end = rest.windows(4).position(ends).map(|at| at + 3);
        self.lexer.at += end.unwrap_or(rest.len());
    }
}

impl<'a> Iterator for Tokens<'a, '_> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        self.lexer.skip();
        let first = self.lexer.peek()?;
        let operand = first.is_ascii_digit() || b"+-./(<[".contains(&first);
        if !operand {
            let word = self.lexer.regular();
            if word.is_empty() {
                self.lexer.at += 1;
                return Some(Token::Damage);
            }
            return Some(Token::Word(word));
        }
        let mut parser = Parser::new(self.lexer, self.limits);
        let Ok(item) = parser.item() else {
            self.lexer.at += 1;
            return Some(Token::Damage);
        };
        self.lexer = parser.lexer;
        Some(Token::Operand(item.value))
    }
}

#[derive(Clone)]
struct State {
    ctm: Matrix,
    font: Option<Rc<Font>>,
    size: f64,
    /// Added after each glyph, and after each blank.
    spread: f64,
    word_spread: f64,
    /// 1 is as wide as the font is drawn.
    stretch: f64,
    leading: f64,
    rise: f64,
}

/// The names a content stream may use, and a number to tell them by.
#[derive(Clone)]
struct Resources {
    id: usize,
    dict: Rc<Dict>,
}

struct Form {
    data: Vec<u8>,
    matrix: Matrix,
    /// None to use those of whatever draws it.
    resources: Option<Resources>,
}

struct Machine<'r, 'a, 'c> {
    reader: &'r Reader<'a>,
    room: Room,
    out: &'c mut Collector,
    steps: usize,
    /// Fonts by the resources and name they are found under.
    fonts: HashMap<(usize, Vec<u8>), Option<Rc<Font>>>,
    /// The same by object, since many forms may share one.
    shared: HashMap<ObjectId, Rc<Font>>,
    forms: HashMap<ObjectId, Option<Rc<Form>>>,
    known: usize,
}

fn numbers<const N: usize>(held: &[Value]) -> Option<[f64; N]> {
    let last = held.len().checked_sub(N)?;
    let mut found = [0.0; N];
    for (to, value) in found.iter_mut().zip(&held[last..]) {
        *to = match value {
            Value::Int(number) => *number as f64,
            Value::Real(number) if number.is_finite() => *number,
            _ => return None,
        };
    }
    Some(found)
}

/// The entry `key` of a page, its own or passed down to it.
fn inherited(reader: &Reader, page: &Dict, key: &[u8]) -> Option<Dict> {
    let mut node = page.clone();
    for _ in 0..reader.limits.tree_depth {
        if node.has(key) {
            return dictionary(reader, node.get(key));
        }
        node = dictionary(reader, node.get(b"Parent"))?;
    }
    None
}

pub(crate) fn page(reader: &Reader, id: ObjectId, out: &mut Collector) -> Result<(), Refusal> {
    let Some(object) = reader.object(id)? else {
        return Ok(());
    };
    let Value::Dict(page) = &object.value else {
        return Ok(());
    };
    let mut machine = Machine {
        reader,
        room: Room::new(reader),
        out,
        steps: 0,
        fonts: HashMap::new(),
        shared: HashMap::new(),
        forms: HashMap::new(),
        known: 0,
    };
    let data = machine.contents(page.get(b"Contents"));
    let resources = inherited(reader, page, b"Resources");
    let resources = machine.resources(resources.as_ref().unwrap_or(&nothing()));
    let start = State {
        ctm: Matrix::NONE,
        font: None,
        size: 0.0,
        spread: 0.0,
        word_spread: 0.0,
        stretch: 1.0,
        leading: 0.0,
        rise: 0.0,
    };
    machine.run(&data, &resources, start, 0)
}

fn nothing() -> Dict {
    Dict {
        entries: Vec::new(),
        span: 0..0,
        duplicate: false,
        stray: false,
    }
}

impl Machine<'_, '_, '_> {
    fn step(&mut self, by: usize) -> Result<(), Refusal> {
        self.steps += by;
        if self.steps > self.reader.limits.steps {
            return Err(TOO_MUCH);
        }
        Ok(())
    }

    fn doubt(&mut self) {
        self.out.found.complete = false;
    }

    fn resources(&mut self, dict: &Dict) -> Resources {
        self.known += 1;
        Resources {
            id: self.known,
            dict: Rc::new(dict.clone()),
        }
    }

    /// A page's content, its streams put together with a blank between them.
    fn contents(&mut self, value: Option<&Value>) -> Vec<u8> {
        let Some(value) = value else {
            return Vec::new();
        };
        let mut found = Vec::new();
        let parts: Vec<Value> = match self.reader.resolve(value) {
            Ok(resolved) => match resolved.value() {
                Value::Array(array) => array.items.iter().map(|i| i.value.clone()).collect(),
                _ => vec![value.clone()],
            },
            Err(_) => Vec::new(),
        };
        for part in &parts {
            let data = match self.reader.resolve(part) {
                Ok(Resolved::Object(object)) => decode::stream(self.reader, &object, &self.room),
                _ => None,
            };
            match data {
                Some(data) => found.extend(data),
                None => self.doubt(),
            }
            found.push(b'\n');
        }
        found
    }

    fn entry(&self, resources: &Resources, kind: &[u8], name: &[u8]) -> Option<Value> {
        let kinds = dictionary(self.reader, resources.dict.get(kind))?;
        kinds.get(name).cloned()
    }

    fn font(&mut self, resources: &Resources, name: &[u8]) -> Option<Rc<Font>> {
        let key = (resources.id, name.to_vec());
        if let Some(known) = self.fonts.get(&key) {
            return known.clone();
        }
        let value = self.entry(resources, b"Font", name);
        let id = match value {
            Some(Value::Ref(id)) => Some(id),
            _ => None,
        };
        let shared = id.and_then(|id| self.shared.get(&id).cloned());
        let found = shared.or_else(|| {
            let dict = dictionary(self.reader, value.as_ref())?;
            Some(Rc::new(Font::read(self.reader, &dict, &self.room)))
        });
        if let Some((id, font)) = id.zip(found.clone()) {
            self.shared.insert(id, font);
        }
        self.fonts.insert(key, found.clone());
        found
    }

    fn form(&mut self, id: ObjectId) -> Option<Rc<Form>> {
        if let Some(known) = self.forms.get(&id) {
            return known.clone();
        }
        let read = self.read_form(id);
        if read.is_none() {
            self.doubt();
        }
        let read = read.flatten().map(Rc::new);
        self.forms.insert(id, read.clone());
        read
    }

    /// `Some(None)` for a picture, which holds no text to read.
    fn read_form(&mut self, id: ObjectId) -> Option<Option<Form>> {
        let object = self.reader.object(id).ok()??;
        let Value::Dict(dict) = &object.value else {
            return None;
        };
        if dict.name(b"Subtype") != Some(b"Form") {
            return Some(None);
        }
        let data = decode::stream(self.reader, &object, &self.room)?;
        let matrix = match dict.get(b"Matrix") {
            Some(value) => match self.reader.resolve(value).ok()?.value() {
                Value::Array(array) => {
                    let each: Vec<Value> = array.items.iter().map(|i| i.value.clone()).collect();
                    Matrix(numbers::<6>(&each)?)
                }
                _ => Matrix::NONE,
            },
            None => Matrix::NONE,
        };
        let own = dictionary(self.reader, dict.get(b"Resources"));
        Some(Some(Form {
            data,
            matrix,
            resources: own.map(|own| self.resources(&own)),
        }))
    }

    fn show(&mut self, state: &State, text: &mut Matrix, string: &[u8]) -> Result<(), Refusal> {
        let Some(font) = state.font.clone() else {
            self.doubt();
            return Ok(());
        };
        if !font.complete {
            self.doubt();
        }
        for shown in font.shown(string) {
            self.step(1)?;
            let em = Matrix([
                state.size * state.stretch,
                0.0,
                0.0,
                state.size,
                0.0,
                state.rise,
            ]);
            let space = em.then(text).then(&state.ctm);
            let read = shown.text.as_deref();
            self.out.add(read, shown.width, font.heights, &space)?;
            let blank = if shown.blank { state.word_spread } else { 0.0 };
            let along = (shown.width * state.size + state.spread + blank) * state.stretch;
            *text = Matrix::moved(along, 0.0).then(text);
        }
        Ok(())
    }

    fn run(
        &mut self,
        data: &[u8],
        resources: &Resources,
        mut state: State,
        depth: usize,
    ) -> Result<(), Refusal> {
        let reader = self.reader;
        let mut saved: Vec<State> = Vec::new();
        let mut held: Vec<Value> = Vec::new();
        // The text's own place, and where its line started.
        let (mut text, mut line) = (Matrix::NONE, Matrix::NONE);
        let mut tokens = Tokens::new(data, &reader.limits);
        while let Some(token) = tokens.next() {
            self.step(1)?;
            let word = match token {
                Token::Operand(value) => {
                    if held.len() == MOST_HELD {
                        return Err(TOO_MUCH);
                    }
                    held.push(value);
                    continue;
                }
                Token::Damage => {
                    self.doubt();
                    continue;
                }
                Token::Word(word) => word,
            };
            let one = numbers::<1>(&held).map(|[n]| n);
            match word {
                b"q" if saved.len() < MOST_SAVED => saved.push(state.clone()),
                b"q" => return Err(TOO_MUCH),
                b"Q" => state = saved.pop().unwrap_or(state),
                b"cm" => {
                    if let Some(moved) = numbers::<6>(&held) {
                        state.ctm = Matrix(moved).then(&state.ctm);
                    }
                }
                b"ID" => tokens.picture(),
                b"BT" => (text, line) = (Matrix::NONE, Matrix::NONE),
                b"Tc" => state.spread = one.unwrap_or(0.0),
                b"Tw" => state.word_spread = one.unwrap_or(0.0),
                b"Tz" => state.stretch = one.unwrap_or(100.0) / 100.0,
                b"TL" => state.leading = one.unwrap_or(0.0),
                b"Ts" => state.rise = one.unwrap_or(0.0),
                b"Tf" => {
                    state.size = one.unwrap_or(0.0);
                    state.font = match held.first() {
                        Some(Value::Name(name)) => self.font(resources, name),
                        _ => None,
                    };
                }
                b"Td" | b"TD" => {
                    let [x, y] = numbers::<2>(&held).unwrap_or_default();
                    if word == b"TD" {
                        state.leading = -y;
                    }
                    line = Matrix::moved(x, y).then(&line);
                    text = line;
                }
                b"Tm" => {
                    if let Some(set) = numbers::<6>(&held) {
                        (text, line) = (Matrix(set), Matrix(set));
                    }
                }
                b"T*" | b"'" | b"\"" => {
                    line = Matrix::moved(0.0, -state.leading).then(&line);
                    text = line;
                    if let (b"\"", [Value::Int(_) | Value::Real(_), ..]) = (word, held.as_slice())
                        && let Some([wide, spread]) = held.get(..2).and_then(numbers::<2>)
                    {
                        (state.word_spread, state.spread) = (wide, spread);
                    }
                    if let (true, Some(Value::Text(string))) = (word != b"T*", held.last()) {
                        self.show(&state, &mut text, string)?;
                    }
                }
                b"Tj" => {
                    if let Some(Value::Text(string)) = held.last() {
                        self.show(&state, &mut text, string)?;
                    }
                }
                b"TJ" => {
                    if let Some(Value::Array(array)) = held.last() {
                        for item in &array.items {
                            self.step(1)?;
                            let back = match &item.value {
                                Value::Text(string) => {
                                    self.show(&state, &mut text, string)?;
                                    continue;
                                }
                                Value::Int(number) => *number as f64,
                                Value::Real(number) if number.is_finite() => *number,
                                _ => continue,
                            };
                            let along = -back / 1000.0 * state.size * state.stretch;
                            text = Matrix::moved(along, 0.0).then(&text);
                        }
                    }
                }
                b"gs" => self.graphics(resources, &held, &mut state),
                b"Do" => self.draw(resources, &held, &state, depth)?,
                _ => {}
            }
            held.clear();
        }
        Ok(())
    }

    /// A graphics state can set the font too.
    fn graphics(&mut self, resources: &Resources, held: &[Value], state: &mut State) {
        let Some(Value::Name(name)) = held.last() else {
            return;
        };
        let set = self.entry(resources, b"ExtGState", name);
        let set = dictionary(self.reader, set.as_ref());
        let Some(Value::Array(font)) = set.as_ref().and_then(|s| s.get(b"Font")) else {
            return;
        };
        let size = font.items.last().map(|i| i.value.clone());
        let size = numbers::<1>(size.as_slice()).map(|[n]| n);
        let dict = dictionary(self.reader, font.items.first().map(|i| &i.value));
        if let (Some(size), Some(dict)) = (size, dict) {
            state.size = size;
            state.font = Some(Rc::new(Font::read(self.reader, &dict, &self.room)));
        }
    }

    fn draw(
        &mut self,
        resources: &Resources,
        held: &[Value],
        state: &State,
        depth: usize,
    ) -> Result<(), Refusal> {
        let Some(Value::Name(name)) = held.last() else {
            return Ok(());
        };
        let Some(Value::Ref(id)) = self.entry(resources, b"XObject", name) else {
            self.doubt();
            return Ok(());
        };
        let Some(form) = self.form(id) else {
            return Ok(());
        };
        if depth == DEEPEST {
            // As good as a loop.
            self.doubt();
            return Ok(());
        }
        self.step(100)?;
        let inside = State {
            ctm: form.matrix.then(&state.ctm),
            ..state.clone()
        };
        let own = form.resources.as_ref().unwrap_or(resources);
        self.run(&form.data, own, inside, depth + 1)
    }
}
