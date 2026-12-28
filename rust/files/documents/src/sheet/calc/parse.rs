//! A formula as a tree. None where it holds something not worked out here.

use crate::sheet::{
    formula::{self, Item},
    lexer::{Kind, Token, lex},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Equal,
    Unequal,
    Less,
    More,
    AtMost,
    AtLeast,
    Join,
    Add,
    Subtract,
    Multiply,
    Divide,
    Power,
}

#[derive(Debug)]
pub(crate) enum Node {
    Number(f64),
    Text(String),
    Bool(bool),
    Error(String),
    /// An area, a defined name or a table's column.
    Reference(Item),
    Negate(Box<Node>),
    Percent(Box<Node>),
    Binary(Op, Box<Node>, Box<Node>),
    /// The name in capitals; None is an argument left out.
    Call(String, Vec<Option<Node>>),
    /// An array constant, row by row.
    Rows(Vec<Vec<Node>>),
}

const DEEPEST: usize = 128;

struct Parser<'a> {
    tokens: &'a [Token<'a>],
    at: usize,
    depth: usize,
}

fn binary(text: &str) -> Option<(Op, u8)> {
    Some(match text {
        "=" => (Op::Equal, 1),
        "<>" => (Op::Unequal, 1),
        "<" => (Op::Less, 1),
        ">" => (Op::More, 1),
        "<=" => (Op::AtMost, 1),
        ">=" => (Op::AtLeast, 1),
        "&" => (Op::Join, 2),
        "+" => (Op::Add, 3),
        "-" => (Op::Subtract, 3),
        "*" => (Op::Multiply, 4),
        "/" => (Op::Divide, 4),
        "^" => (Op::Power, 5),
        _ => return None,
    })
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a Token<'a>> {
        self.tokens.get(self.at)
    }

    fn punct(&self, text: &str) -> bool {
        let token = self.peek();
        token.is_some_and(|t| t.kind == Kind::Punct && t.text == text)
    }

    fn take(&mut self, text: &str) -> bool {
        let found = self.punct(text);
        self.at += usize::from(found);
        found
    }

    /// Operators of one strength group from the left, `^` among them.
    fn expression(&mut self, least: u8) -> Option<Node> {
        self.depth += 1;
        if self.depth > DEEPEST {
            return None;
        }
        let mut left = self.signed()?;
        while let Some(token) = self.peek().filter(|t| t.kind == Kind::Punct) {
            let Some((op, strength)) = binary(token.text).filter(|b| b.1 >= least) else {
                break;
            };
            self.at += 1;
            let right = self.expression(strength + 1)?;
            left = Node::Binary(op, Box::new(left), Box::new(right));
        }
        self.depth -= 1;
        Some(left)
    }

    /// A sign binds before any operator: `-2^2` is 4.
    fn signed(&mut self) -> Option<Node> {
        // A plus does nothing at all: `+"a"` is still text.
        let mut minuses = 0usize;
        loop {
            if self.take("-") {
                minuses += 1;
            } else if !self.take("+") {
                break;
            }
        }
        let mut found = self.operand()?;
        while self.take("%") {
            found = Node::Percent(Box::new(found));
        }
        // `--A1` is a number where `A1` may be text, so two aren't none.
        let kept = if minuses.is_multiple_of(2) { 2 } else { 1 };
        for _ in 0..kept.min(minuses) {
            found = Node::Negate(Box::new(found));
        }
        Some(found)
    }

    fn operand(&mut self) -> Option<Node> {
        let token = self.peek()?;
        let next = self.tokens.get(self.at + 1);
        match token.kind {
            Kind::Punct if token.text == "(" => {
                self.at += 1;
                let inside = self.expression(1)?;
                self.take(")").then_some(inside)
            }
            Kind::Punct if token.text == "{" => self.rows(),
            Kind::Text => {
                self.at += 1;
                let inside = &token.text[1..token.text.len() - 1];
                Some(Node::Text(inside.replace("\"\"", "\"")))
            }
            Kind::Error => {
                self.at += 1;
                Some(Node::Error(token.text.to_owned()))
            }
            Kind::Word if next.is_some_and(|n| n.text == "(") => self.call(token.text),
            Kind::Word if token.text.eq_ignore_ascii_case("true") => {
                self.at += 1;
                Some(Node::Bool(true))
            }
            Kind::Word if token.text.eq_ignore_ascii_case("false") => {
                self.at += 1;
                Some(Node::Bool(false))
            }
            Kind::Number if !next.is_some_and(|n| n.text == ":") => {
                self.at += 1;
                token.text.parse().ok().map(Node::Number)
            }
            Kind::Word | Kind::Number | Kind::Quoted | Kind::Bracket => self.reference(),
            _ => None,
        }
    }

    /// As many tokens as make one reference, read by the code that works out
    /// what formulas depend on, so that both mean the same cells.
    fn reference(&mut self) -> Option<Node> {
        let joins = |t: &Token| {
            t.kind == Kind::Punct && matches!(t.text, ":" | "!") || t.kind == Kind::Bracket
        };
        let start = self.at;
        self.at += 1;
        while let Some(token) = self.peek().filter(|t| joins(t)) {
            self.at += 1;
            if token.kind == Kind::Punct {
                self.peek()?;
                self.at += 1;
            }
        }
        let mut found = formula::scan(&self.tokens[start..self.at])?;
        let only = found.pop().filter(|_| found.is_empty())?;
        (!matches!(only, Item::Call { .. })).then_some(Node::Reference(only))
    }

    fn call(&mut self, name: &str) -> Option<Node> {
        self.at += 2;
        let mut arguments = Vec::new();
        if self.take(")") {
            return Some(Node::Call(name.to_ascii_uppercase(), arguments));
        }
        loop {
            let empty = self.punct(",") || self.punct(")");
            arguments.push(if empty {
                None
            } else {
                Some(self.expression(1)?)
            });
            if self.take(")") {
                return Some(Node::Call(name.to_ascii_uppercase(), arguments));
            }
            if !self.take(",") {
                return None;
            }
        }
    }

    fn rows(&mut self) -> Option<Node> {
        self.at += 1;
        let mut rows = vec![Vec::new()];
        loop {
            let element = self.signed()?;
            rows.last_mut()?.push(element);
            if self.take("}") {
                let even = rows.windows(2).all(|w| w[0].len() == w[1].len());
                return even.then_some(Node::Rows(rows));
            }
            if self.take(";") {
                rows.push(Vec::new());
            } else if !self.take(",") {
                return None;
            }
        }
    }
}

pub(crate) fn parse(formula: &str) -> Option<Node> {
    let all = lex(formula)?;
    // Between two operands a blank means the cells both name.
    let ends = |t: &Token| t.kind != Kind::Punct || matches!(t.text, ")" | "}" | "%" | "#");
    let starts = |t: &Token| t.kind != Kind::Punct || matches!(t.text, "(" | "{" | "@");
    let crossing = |w: &[Token]| w[1].kind == Kind::Space && ends(&w[0]) && starts(&w[2]);
    if all.windows(3).any(crossing) {
        return None;
    }
    let tokens: Vec<Token> = all.into_iter().filter(|t| t.kind != Kind::Space).collect();
    let mut parser = Parser {
        tokens: &tokens,
        at: 0,
        depth: 0,
    };
    let found = parser.expression(1)?;
    (parser.at == tokens.len()).then_some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(node: &Node) -> String {
        match node {
            Node::Number(n) => n.to_string(),
            Node::Text(t) => format!("'{t}'"),
            Node::Bool(b) => b.to_string(),
            Node::Error(e) => e.clone(),
            Node::Reference(_) => "ref".into(),
            Node::Negate(n) => format!("-{}", shape(n)),
            Node::Percent(n) => format!("{}%", shape(n)),
            Node::Binary(op, a, b) => format!("({} {op:?} {})", shape(a), shape(b)),
            Node::Call(name, arguments) => {
                let each = arguments.iter();
                let each = each.map(|a| a.as_ref().map_or(String::new(), shape));
                format!("{name}[{}]", each.collect::<Vec<_>>().join(","))
            }
            Node::Rows(rows) => format!("{} rows", rows.len()),
        }
    }

    #[test]
    fn operators_bind_as_excel_has_them() {
        for (formula, wanted) in [
            ("1+2*3", "(1 Add (2 Multiply 3))"),
            ("2^3^2", "((2 Power 3) Power 2)"),
            ("-2^2", "(-2 Power 2)"),
            ("1-2-3", "((1 Subtract 2) Subtract 3)"),
            ("A1&\"x\"=B1+1", "((ref Join 'x') Equal (ref Add 1))"),
            ("50%*Data!$B2", "(50% Multiply ref)"),
            ("sum(A1:B2,,'a b'!C:C)", "SUM[ref,,ref]"),
            ("--1", "--1"),
            ("----1", "--1"),
            ("-+-+-1", "-1"),
            ("++\"a\"", "'a'"),
            ("{1,-2;3,4}", "2 rows"),
            ("PI()", "PI[]"),
            ("$1:$3", "ref"),
        ] {
            let found = parse(formula).unwrap_or_else(|| panic!("{formula}"));
            assert_eq!(shape(&found), wanted, "{formula}");
        }
    }

    #[test]
    fn what_is_not_understood_is_not_parsed() {
        for formula in [
            "", "1+", "A1 B1", "(1", "{1,2;3}", "A1#", "@A1", "[1]S!A1", "SUM(1",
        ] {
            assert!(parse(formula).is_none(), "{formula}");
        }
        assert!(parse(&"(".repeat(5000)).is_none());
    }
}
