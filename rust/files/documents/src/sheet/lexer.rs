//! A formula as tokens. Anything not recognised ends the reading, and the
//! caller then treats the formula as one it doesn't understand.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Space,
    Text,
    /// A sheet name in quotes.
    Quoted,
    /// `[...]`, of a table or an external workbook.
    Bracket,
    Error,
    Number,
    Word,
    Punct,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Token<'a> {
    pub kind: Kind,
    pub text: &'a str,
    pub at: usize,
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '$' | '\\' | '?')
}

/// The length of a quoted run in which the quote is written twice.
fn quoted(rest: &str, quote: char) -> Option<usize> {
    let mut chars = rest.char_indices().skip(1).peekable();
    while let Some((at, c)) = chars.next() {
        if c != quote {
            continue;
        }
        if chars.next_if(|next| next.1 == quote).is_none() {
            return Some(at + 1);
        }
    }
    None
}

/// The length of a bracketed run, which may nest; `'` escapes in it.
fn bracket(rest: &str) -> Option<usize> {
    let (mut depth, mut escaped) = (0usize, false);
    for (at, c) in rest.char_indices() {
        if std::mem::take(&mut escaped) {
            continue;
        }
        match c {
            '\'' => escaped = true,
            '[' => depth += 1,
            ']' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some(at + 1);
        }
    }
    None
}

fn number(rest: &str) -> usize {
    let digits = |s: &str| s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let mut length = digits(rest);
    if rest[length..].starts_with('.') {
        length += 1 + digits(&rest[length + 1..]);
    }
    let exponent = rest[length..].strip_prefix(['E', 'e']);
    if let Some(after) = exponent {
        let sign = usize::from(after.starts_with(['+', '-']));
        let found = digits(&after[sign..]);
        if found > 0 {
            length += 1 + sign + found;
        }
    }
    length
}

fn next(rest: &str) -> Option<(Kind, usize)> {
    const ERRORS: [&str; 10] = [
        "#NULL!",
        "#DIV/0!",
        "#VALUE!",
        "#REF!",
        "#NAME?",
        "#NUM!",
        "#N/A",
        "#SPILL!",
        "#CALC!",
        "#GETTING_DATA",
    ];
    let first = rest.chars().next()?;
    Some(match first {
        '"' => (Kind::Text, quoted(rest, '"')?),
        '\'' => (Kind::Quoted, quoted(rest, '\'')?),
        '[' => (Kind::Bracket, bracket(rest)?),
        '#' => match ERRORS.iter().find(|e| rest.starts_with(**e)) {
            Some(found) => (Kind::Error, found.len()),
            None => (Kind::Punct, 1),
        },
        c if c.is_ascii_whitespace() => {
            let end = rest.find(|c: char| !c.is_ascii_whitespace());
            (Kind::Space, end.unwrap_or(rest.len()))
        }
        c if c.is_ascii_digit()
            || (c == '.' && rest[1..].starts_with(|d: char| d.is_ascii_digit())) =>
        {
            (Kind::Number, number(rest))
        }
        c if word(c) => {
            let end = rest.find(|c: char| !word(c));
            (Kind::Word, end.unwrap_or(rest.len()))
        }
        '<' if rest[1..].starts_with(['>', '=']) => (Kind::Punct, 2),
        '>' if rest[1..].starts_with('=') => (Kind::Punct, 2),
        c if "+-*/^&=<>%(){},;:!@".contains(c) => (Kind::Punct, 1),
        _ => return None,
    })
}

pub(crate) fn lex(formula: &str) -> Option<Vec<Token<'_>>> {
    let (mut found, mut at) = (Vec::new(), 0);
    while at < formula.len() {
        let (kind, length) = next(&formula[at..])?;
        let text = &formula[at..at + length];
        found.push(Token { kind, text, at });
        at += length;
    }
    Some(found)
}
