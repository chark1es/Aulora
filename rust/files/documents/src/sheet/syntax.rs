//! Whether a formula is one Excel will accept in a file. A wrong one would have
//! it offer to repair the workbook, so anything doubtful is refused.

use super::{
    LARGEST,
    functions::{self, Arity},
    lexer::{Kind, Token},
};
use crate::Refusal;

const BAD: Refusal = Refusal("the formula isn't valid");
const UNSUPPORTED: Refusal = Refusal("the formula uses something this editor can't write");
const COUNT: Refusal = Refusal("the formula gives a function the wrong number of arguments");
const DEEPEST: usize = 64;
/// Excel's longest text constant.
const LONGEST_TEXT: usize = 255;

enum Open {
    Call { arity: Arity, commas: usize },
    Group,
}

struct Check<'a> {
    open: Vec<Open>,
    /// An operand is due, as opposed to an operator.
    wanting: bool,
    /// The punctuation just read; empty after an operand.
    last: &'a str,
}

impl<'a> Check<'a> {
    /// `)`: a call may end with its last argument, or all of them, left out.
    fn close(&mut self, last: &str) -> Result<(), Refusal> {
        let empty = self.wanting && matches!(last, "(" | ",");
        match self.open.pop() {
            Some(Open::Call { arity, commas }) if empty || !self.wanting => {
                let none = empty && last == "(";
                let count = if none { 0 } else { commas + 1 };
                arity.takes(count).then_some(()).ok_or(COUNT)?;
            }
            Some(Open::Group) if !self.wanting => {}
            _ => return Err(BAD),
        }
        self.wanting = false;
        Ok(())
    }

    fn punct(&mut self, text: &'a str) -> Result<(), Refusal> {
        let last = std::mem::replace(&mut self.last, text);
        match text {
            "(" if self.wanting => self.open.push(Open::Group),
            ")" => self.close(last)?,
            "," => match self.open.last_mut() {
                // After an argument, or where one is left out.
                Some(Open::Call { commas, .. }) if !self.wanting || matches!(last, "(" | ",") => {
                    *commas += 1;
                    self.wanting = true;
                }
                // A union of references, which counts as one argument.
                Some(Open::Group) => return Err(UNSUPPORTED),
                _ => return Err(BAD),
            },
            "+" | "-" if self.wanting => {}
            "+" | "-" | "*" | "/" | "^" | "&" | "=" | "<>" | "<" | ">" | "<=" | ">=" | ":"
                if !self.wanting =>
            {
                self.wanting = true;
            }
            "%" if !self.wanting => {}
            "#" | "@" => return Err(UNSUPPORTED),
            _ => return Err(BAD),
        }
        if self.open.len() > DEEPEST {
            return Err(BAD);
        }
        Ok(())
    }

    /// A function's name and the `(` after it.
    fn call(&mut self, name: &str) -> Result<(), Refusal> {
        let why = "the formula uses a function this editor can't write safely";
        let arity = functions::writable(name).ok_or(Refusal(why))?;
        if !self.wanting || self.open.len() >= DEEPEST {
            return Err(BAD);
        }
        self.open.push(Open::Call { arity, commas: 0 });
        self.last = "(";
        Ok(())
    }

    fn operand(&mut self) -> Result<(), Refusal> {
        self.last = "";
        if !std::mem::replace(&mut self.wanting, false) {
            return Err(BAD);
        }
        Ok(())
    }
}

/// Whether Excel can hold a number or text written into a formula.
fn holds(token: &Token) -> bool {
    match token.kind {
        Kind::Number => token.text.parse::<f64>().is_ok_and(|n| n <= LARGEST),
        Kind::Text => {
            let inside = &token.text[1..token.text.len() - 1];
            inside.replace("\"\"", "\"").encode_utf16().count() <= LONGEST_TEXT
        }
        _ => true,
    }
}

fn boolean(token: &Token) -> bool {
    ["TRUE", "FALSE"]
        .iter()
        .any(|b| token.text.eq_ignore_ascii_case(b))
}

/// The token after the array element at `at`: a number, which may be signed,
/// text, a boolean or an error.
fn element(tokens: &[Token], at: usize) -> Result<usize, Refusal> {
    let signed = tokens.get(at).is_some_and(|t| matches!(t.text, "+" | "-"));
    let at = at + usize::from(signed);
    let token = tokens.get(at).ok_or(BAD)?;
    let fits = match token.kind {
        Kind::Number => holds(token),
        Kind::Text | Kind::Error => !signed && holds(token),
        Kind::Word => !signed && boolean(token),
        _ => false,
    };
    fits.then_some(at + 1).ok_or(BAD)
}

/// The `}` of the array constant opening at `at`, whose rows must all be as
/// long as each other.
fn array(tokens: &[Token], at: usize) -> Result<usize, Refusal> {
    let (mut at, mut width, mut across) = (at + 1, None, 0);
    loop {
        at = element(tokens, at)?;
        across += 1;
        let next = tokens.get(at).map_or("", |t| t.text);
        let even = width.is_none_or(|w| w == across);
        match next {
            "," => {}
            ";" if even => (width, across) = (Some(across), 0),
            "}" if even => return Ok(at),
            _ => return Err(BAD),
        }
        at += 1;
    }
}

/// `tokens` are the formula's, blanks left out.
pub(crate) fn check(tokens: &[Token]) -> Result<(), Refusal> {
    let mut check = Check {
        open: Vec::new(),
        wanting: true,
        last: "",
    };
    let punct = |at: usize, text: &str| tokens.get(at).is_some_and(|t| t.text == text);
    let mut at = 0;
    while let Some(token) = tokens.get(at) {
        match token.kind {
            Kind::Punct if token.text == "{" => {
                check.operand()?;
                at = array(tokens, at)?;
            }
            Kind::Punct => check.punct(token.text)?,
            Kind::Word if punct(at + 1, "(") => {
                check.call(token.text)?;
                at += 1;
            }
            Kind::Word | Kind::Quoted if punct(at + 1, "!") => {
                if !check.wanting {
                    return Err(BAD);
                }
                at += 1;
            }
            Kind::Word | Kind::Number | Kind::Text | Kind::Error if holds(token) => {
                check.operand()?;
            }
            Kind::Word | Kind::Number | Kind::Text | Kind::Error => return Err(BAD),
            _ => return Err(UNSUPPORTED),
        }
        at += 1;
    }
    if check.wanting || !check.open.is_empty() {
        return Err(BAD);
    }
    Ok(())
}
