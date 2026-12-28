//! Removes what could identify a person, a server or a secret. It errs on the
//! side of removing too much, since a report can end up in a public issue.

/// Replaces anything that looks private with a word for what was there.
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut secret = false;
    let pieces: Vec<_> = text.split_inclusive(char::is_whitespace).collect();
    let mut next = 0;
    while next < pieces.len() {
        let mut piece = pieces[next];
        next += 1;
        let mut word = piece.trim_end_matches(char::is_whitespace);
        if word.is_empty() {
            out.push_str(piece);
            continue;
        }
        // Already replaced, as in an entry that is now part of a report.
        if DONE.iter().any(|done| word.contains(done)) {
            out.push_str(piece);
            secret = false;
            continue;
        }
        // With quotes nothing has to be guessed, whatever is between them.
        if let Some((before, words, after)) = quoted_path(&pieces[next - 1..]) {
            let last = pieces[next + words - 2];
            next += words - 1;
            out.push_str(before);
            out.push_str("[path]");
            out.push_str(after);
            out.push_str(&last[last.trim_end_matches(char::is_whitespace).len()..]);
            secret = false;
            continue;
        }
        // Keep the punctuation around a word, so the line still reads.
        let (before, inner, mut after) = parts(word);
        out.push_str(before);
        if is_path(inner) && after.is_empty() {
            // `C:\Users\Jane Doe\a.txt` has a space inside.
            let more = rest_of_path(piece, &pieces[next..]);
            if more > 0 {
                piece = pieces[next + more - 1];
                word = piece.trim_end_matches(char::is_whitespace);
                after = parts(word).2;
                next += more;
            }
        }
        let space = &piece[word.len()..];
        if secret && !inner.is_empty() {
            out.push_str("[secret]");
            // `Bearer` comes before the secret itself.
            secret = is_scheme(inner);
        } else {
            out.push_str(&replacement(inner));
            secret = introduces_secret(inner);
        }
        out.push_str(after);
        out.push_str(space);
    }
    out
}

/// The punctuation before a word, the word and the punctuation after it.
fn parts(word: &str) -> (&str, &str, &str) {
    let inner = word.trim_matches(|c: char| "()[]{}<>\"'`,;".contains(c));
    let start = word.find(inner).unwrap_or(0);
    (&word[..start], inner, &word[start + inner.len()..])
}

/// A path in quotes that begins in the first word, such as `'/home/eli/a b'` or
/// `path="/home/eli/a b"`: what is before the path, how many words it takes, and
/// the end from the closing quote on. Both quotes are in one line.
fn quoted_path<'a>(words: &[&'a str]) -> Option<(&'a str, usize, &'a str)> {
    let first = words.first()?;
    let mut quotes = first.match_indices(['"', '\'', '`']);
    let begins = |(at, quote): (usize, &'a str)| {
        let from = at + quote.len();
        is_path(first[from..].trim_end()).then_some((from, quote))
    };
    let (from, quote) = quotes.find_map(begins)?;
    for (i, piece) in words.iter().enumerate() {
        let word = piece.trim_end_matches(char::is_whitespace);
        let start = if i == 0 { from } else { 0 };
        let end = word[start..].rfind(quote).map(|at| &word[start + at..]);
        // An apostrophe inside a name isn't the end.
        if let Some(rest) = end.filter(|rest| !rest.contains(char::is_alphanumeric)) {
            return Some((&first[..from], i + 1, rest));
        }
        if piece.ends_with('\n') {
            return None;
        }
    }
    None
}

/// How many of the words after a path still belong to it: those up to the last
/// one with a separator, in the same phrase. A few words of an error may go too.
fn rest_of_path(path: &str, words: &[&str]) -> usize {
    /// More than the names of people and folders usually have.
    const MOST: usize = 5;
    let (mut before, mut rest) = (path, 0);
    for (i, piece) in words.iter().enumerate() {
        let (_, inner, after) = parts(piece.trim_end_matches(char::is_whitespace));
        // Another line, or a path or link of its own.
        let other = !before.ends_with(' ') || is_path(inner) || inner.contains("://");
        if other || inner.is_empty() || i >= rest + MOST {
            break;
        }
        if inner.contains(['\\', '/']) {
            rest = i + 1;
        }
        if !after.is_empty() || inner.ends_with(':') {
            break;
        }
        before = piece;
    }
    rest
}

const DONE: [&str; 6] = [
    "[secret]",
    "[link]",
    "[address]",
    "[host]",
    "[path]",
    "[id]",
];

const SECRETS: [&str; 10] = [
    "password",
    "passwd",
    "secret",
    "token",
    "authorization",
    "cookie",
    "apikey",
    "api_key",
    "api-key",
    "bearer",
];

fn is_scheme(word: &str) -> bool {
    ["bearer", "basic"].contains(&word.to_ascii_lowercase().as_str())
}

/// `Authorization:` or `token=`: the value is the next word.
fn introduces_secret(word: &str) -> bool {
    let name = word.trim_end_matches([':', '=']);
    let ends = name.len() < word.len() || is_scheme(name);
    ends && names_secret(name)
}

fn names_secret(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    SECRETS.iter().any(|secret| name.ends_with(secret))
}

fn replacement(word: &str) -> String {
    if word.is_empty() {
        return String::new();
    }
    if word.contains("://") {
        return "[link]".into();
    }
    // `key=value` and `key:value`, whose value alone may be private.
    if let Some((name, value)) = word.split_once(['=', ':'])
        && !value.is_empty()
        && !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        && !is_address(word)
        && !(name.len() == 1 && value.starts_with(['\\', '/']))
    {
        let mark = &word[name.len()..name.len() + 1];
        let value = if names_secret(name) {
            "[secret]".into()
        } else {
            replacement(value)
        };
        return format!("{name}{mark}{value}");
    }
    let whole = word;
    let word = whole.trim_end_matches(['.', ':', '!', '?']);
    let kind = if word.contains('@') {
        "[address]"
    } else if is_address(word) {
        "[host]"
    } else if is_path(word) {
        "[path]"
    } else if is_opaque(word) {
        "[id]"
    } else {
        return whole.to_owned();
    };
    format!("{kind}{}", &whole[word.len()..])
}

/// A drive, home or absolute path. A lone slash and `n/a` are words.
fn is_path(word: &str) -> bool {
    let drive = word.as_bytes().get(1) == Some(&b':')
        && word.starts_with(|c: char| c.is_ascii_alphabetic())
        && word[2..].starts_with(['\\', '/']);
    drive
        || word.starts_with("~/")
        || word.starts_with("\\\\")
        || (word.len() > 1 && word.starts_with('/'))
}

/// An IP address or a host name, with or without a port.
fn is_address(word: &str) -> bool {
    let bare = word.trim_matches(['[', ']']);
    if bare.parse::<std::net::IpAddr>().is_ok() || word.parse::<std::net::SocketAddr>().is_ok() {
        return true;
    }
    let host = word.split_once(':').map_or(word, |(host, _)| host);
    let labels: Vec<_> = host.split('.').collect();
    host == "localhost"
        || labels.len() > 1
            && labels.iter().all(|label| {
                !label.is_empty()
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
            && labels
                .last()
                .is_some_and(|end| end.len() > 1 && end.bytes().all(|b| b.is_ascii_alphabetic()))
            // `reconcile.rs` in a panic is worth keeping.
            && labels.last() != Some(&"rs")
}

/// A UUID, a hash or a random token: long, with digits and nothing readable.
fn is_opaque(word: &str) -> bool {
    let plain = word
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-_+/=.~".contains(&b));
    let digits = word.bytes().filter(u8::is_ascii_digit).count();
    let mixed = word.bytes().any(|b| b.is_ascii_uppercase())
        && word.bytes().any(|b| b.is_ascii_lowercase());
    plain && ((word.len() >= 16 && digits >= 2) || (word.len() >= 24 && mixed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_private_is_replaced_and_the_line_still_reads() {
        for (from, to) in [
            (
                "GET https://chat.example.com/a?token=x failed (502)",
                "GET [link] failed (502)",
            ),
            (
                "connect to 10.0.0.4:5432 or db.internal.example refused",
                "connect to [host] or [host] refused",
            ),
            (
                "no route to [::1] at localhost:80",
                "no route to [[host]] at [host]",
            ),
            (
                "cannot open /home/eli/.config/aulora, or C:\\Users\\Eli\\a.txt",
                "cannot open [path], or [path]",
            ),
            (
                "mail to <eli.rowan@example.com> bounced.",
                "mail to <[address]> bounced.",
            ),
            (
                "Authorization: Bearer eyJhbGciOi.J9.x next",
                "Authorization: [secret] [secret] next",
            ),
            (
                "password=hunter2 user_token:abc",
                "password=[secret] user_token:[secret]",
            ),
            ("the token: abc is old", "the token: [secret] is old"),
            (
                "row 0198f0c2-7c1e-7a55-b5a4-6d4e2f0a9b11 is missing",
                "row [id] is missing",
            ),
            ("key a51H8xYzAbCdEfGh9 gone", "key [id] gone"),
            ("host=chat.example.com", "host=[host]"),
            (
                "open C:\\Users\\Jane Doe\\x.log: denied",
                "open [path] denied",
            ),
            (
                "'/Users/Jane van Dyk/My Files/x.log' is gone",
                "'[path]' is gone",
            ),
            // The last words of a name have no separator to tell them by.
            ("'/home/eli/Case Jane Doe' is gone", "'[path]' is gone"),
            (
                "open \"/home/eli/Case Jane van der Doe’s last will.txt\": denied",
                "open \"[path]\": denied",
            ),
            ("no '/home/eli/a': gone", "no '[path]': gone"),
            ("in '/home/eli/Doe, Jane Ann' now", "in '[path]' now"),
            (
                "open path=\"/home/eli/Case Jane Doe\", mode=\"r\"",
                "open path=\"[path]\", mode=\"r\"",
            ),
            (
                "in '/home/eli/a' or '/home/eli/O'Neil b', not \"here\"",
                "in '[path]' or '[path]', not \"here\"",
            ),
            ("'/home/eli/a b\nis the user's", "'[path] b\nis the user's"),
            (
                "copy /home/eli/a to /home/eli/b, then n/a",
                "copy [path] to [path], then n/a",
            ),
            ("in /tmp/a\nsrc/lib.rs:7", "in [path]\nsrc/lib.rs:7"),
        ] {
            assert_eq!(redact(from), to);
        }
    }

    #[test]
    fn ordinary_errors_stay_as_they_are() {
        for text in [
            "Could not save the theme: Permission denied (os error 13)",
            "panicked at src/chat/live/reconcile.rs:42:7: index out of bounds",
            "storage stalled for 10s, 3 waiting n/a and/or -",
            "Window 1440×900, scale 2, text 125%",
            "+00:01:07 warning sync: offline",
            "  two  spaces\nand a line",
            "",
        ] {
            assert_eq!(redact(text), text);
        }
    }

    #[test]
    fn redacting_twice_changes_nothing_more() {
        let once = redact("token=abc at https://a.example/ from eli@example.com /tmp/x 10.0.0.1");
        assert_eq!(redact(&once), once);
    }
}
