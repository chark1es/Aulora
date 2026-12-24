//! Whether a formula is one Excel will accept in a file. A wrong one would have
//! it offer to repair the workbook, so anything doubtful is refused.

use super::{
    functions,
    lexer::{Kind, Token},
};
use crate::Refusal;

const BAD: Refusal = Refusal("the formula isn't valid");
const UNSUPPORTED: Refusal = Refusal("the formula uses something this editor can't write");
const DEEPEST: usize = 64;

#[derive(Clone, Copy, PartialEq)]
enum Open {
    Call,
    Group,
    Array,
}

struct Check {
    open: Vec<Open>,
    /// An operand is due, as opposed to an operator.
    wanting: bool,
    /// Just after `(` or `,`, where a call's argument may be left out.
    bare: bool,
}

impl Check {
    fn punct(&mut self, text: &str, after_name: bool) -> Result<(), Refusal> {
        let inside = self.open.last().copied();
        let bare = std::mem::replace(&mut self.bare, matches!(text, "(" | ","));
        match text {
            "(" if self.wanting || after_name => {
                let kind = if after_name { Open::Call } else { Open::Group };
                self.open.push(kind);
                self.wanting = true;
            }
            "{" if self.wanting && inside != Some(Open::Array) => self.open.push(Open::Array),
            ")" if (inside == Some(Open::Call) && (bare || !self.wanting))
                || (inside == Some(Open::Group) && !self.wanting) =>
            {
                self.open.pop();
                self.wanting = false;
            }
            "}" if inside == Some(Open::Array) && !self.wanting => {
                self.open.pop();
            }
            "," if inside.is_some() => self.wanting = true,
            ";" if inside == Some(Open::Array) && !self.wanting => self.wanting = true,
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

    fn operand(&mut self, token: &Token) -> Result<(), Refusal> {
        self.bare = false;
        let constant = token.kind != Kind::Word
            || ["TRUE", "FALSE"]
                .iter()
                .any(|b| token.text.eq_ignore_ascii_case(b));
        if self.open.last() == Some(&Open::Array) && !constant {
            return Err(BAD);
        }
        if !std::mem::replace(&mut self.wanting, false) {
            return Err(BAD);
        }
        Ok(())
    }
}

fn call(name: &str) -> Result<(), Refusal> {
    let why = "the formula uses a function this editor can't write safely";
    functions::writable(name).then_some(()).ok_or(Refusal(why))
}

/// `tokens` are the formula's, blanks left out.
pub(crate) fn check(tokens: &[Token]) -> Result<(), Refusal> {
    let mut check = Check {
        open: Vec::new(),
        wanting: true,
        bare: false,
    };
    let punct = |at: usize, text: &str| tokens.get(at).is_some_and(|t| t.text == text);
    let (mut at, mut named) = (0, false);
    while let Some(token) = tokens.get(at) {
        let after_name = std::mem::take(&mut named);
        match token.kind {
            Kind::Punct => check.punct(token.text, after_name)?,
            Kind::Word if punct(at + 1, "(") => {
                call(token.text)?;
                check.operand(token)?;
                check.wanting = true;
                named = true;
            }
            Kind::Word | Kind::Quoted if punct(at + 1, "!") => {
                if !check.wanting {
                    return Err(BAD);
                }
                at += 1;
            }
            Kind::Word | Kind::Number | Kind::Text | Kind::Error => check.operand(token)?,
            _ => return Err(UNSUPPORTED),
        }
        at += 1;
    }
    if check.wanting || !check.open.is_empty() {
        return Err(BAD);
    }
    Ok(())
}
