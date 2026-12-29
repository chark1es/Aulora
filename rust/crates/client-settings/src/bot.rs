//! What to check of a bot before the server does, and what to show before somebody runs it.

use aulora_api::{
    MAX_LARGE_FRAME,
    access::Permission,
    bots::{File, MAX_FILE_BYTES, Source},
};

const MAX_PATH: usize = 128;

pub const BAD_PATH: &str = "A path is relative, has up to 128 letters, digits, dots, dashes and \
    underscores, and doesn’t start with a dot or lead through node_modules.";
pub const BAD_VARIABLE: &str = "A variable’s name has capital letters, digits and underscores, \
    and doesn’t start with a digit or with AULORA_.";
pub const TOO_LARGE: &str = "A file can have at most 256 KiB.";

/// Whether a file can have this path.
pub fn is_path(path: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"._/-".contains(&b);
    let bad = |part: &str| matches!(part, "" | "." | ".." | "node_modules");
    path.len() <= MAX_PATH
        && !path.starts_with('.')
        && path.bytes().all(plain)
        && !path.split('/').any(bad)
}

pub fn is_variable(name: &str) -> bool {
    let first = |b: u8| b.is_ascii_uppercase() || b == b'_';
    name.bytes().next().is_some_and(first)
        && name.bytes().all(|b| first(b) || b.is_ascii_digit())
        && !name.starts_with("AULORA_")
        && name.len() <= MAX_PATH
}

pub fn fits(content: &str) -> bool {
    content.len() <= MAX_FILE_BYTES
}

/// The files in as few requests as they fit into. Each request makes a revision.
pub fn requests(files: Vec<File>) -> Vec<Vec<File>> {
    // Left for the rest of the frame, such as the paths to delete.
    const ROOM: usize = MAX_LARGE_FRAME - 64 * 1024;
    // As JSON writes them. The rest of the control characters take six bytes.
    let written = |b: u8| {
        if b"\"\\\n\r\t".contains(&b) {
            2
        } else if b.is_ascii_control() {
            6
        } else {
            1
        }
    };
    let mut all: Vec<Vec<File>> = vec![];
    let mut room = 0;
    for file in files {
        let bytes: usize = file.content.bytes().map(written).sum();
        let bytes = bytes + file.path.len() + 32;
        if bytes > room {
            all.push(vec![]);
            room = ROOM;
        }
        room = room.saturating_sub(bytes);
        if let Some(last) = all.last_mut() {
            last.push(file);
        }
    }
    all
}

/// What to think about before a bot gets this right.
pub fn caution(permission: Permission) -> Option<&'static str> {
    Some(match permission {
        Permission::ManageMessages => "It can delete or edit anyone’s messages.",
        Permission::Kick => "It can remove people from the workspace.",
        Permission::Ban => "It can ban people and keep them out.",
        Permission::Timeout => "It can silence people for a while.",
        Permission::MentionEveryone => "It can call everyone and every role.",
        _ => return None,
    })
}

/// A file that isn't the same in two revisions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileChange<'a> {
    pub path: &'a str,
    /// Nothing for a new file.
    pub before: Option<&'a str>,
    /// Nothing for one that is gone.
    pub after: Option<&'a str>,
}

/// What somebody approves with a deployment: every file that isn't as in the revision that runs
/// now. Without one, that is all of them.
pub fn changes<'a>(runs: Option<&'a Source>, next: &'a Source) -> Vec<FileChange<'a>> {
    let old = runs.map_or(&[][..], |source| source.files.as_slice());
    let find = |files: &'a [aulora_api::bots::File], path: &str| {
        let file = files.iter().find(|file| file.path == path);
        file.map(|file| file.content.as_str())
    };
    let mut paths: Vec<&str> = next
        .files
        .iter()
        .chain(old)
        .map(|file| &*file.path)
        .collect();
    paths.sort_unstable();
    paths.dedup();
    let all = paths.into_iter().map(|path| FileChange {
        path,
        before: find(old, path),
        after: find(&next.files, path),
    });
    all.filter(|one| one.before != one.after).collect()
}

/// Letters that nobody sees, or that change the order in which others are read. Code can do
/// something else with them than it seems to.
fn hides(letter: char, before: Option<char>) -> bool {
    match letter {
        '\t' | '\n' => false,
        // It only gives a sign its colors. Anywhere else it can carry something.
        '\u{fe0f}' => !before.is_some_and(|sign| sign >= '\u{2000}' && !hides(sign, None)),
        '\u{ad}'
        | '\u{34f}'
        | '\u{61c}'
        | '\u{115f}'
        | '\u{1160}'
        | '\u{17b4}'
        | '\u{17b5}'
        | '\u{180b}'..='\u{180f}'
        | '\u{200b}'..='\u{200f}'
        | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}'
        | '\u{2800}'
        | '\u{3164}'
        | '\u{fe00}'..='\u{fe0e}'
        | '\u{feff}'
        | '\u{ffa0}'
        | '\u{fff0}'..='\u{fffb}'
        | '\u{1bca0}'..='\u{1bca3}'
        | '\u{1d173}'..='\u{1d17a}'
        | '\u{e0000}'..='\u{e0fff}' => true,
        other => other.is_control(),
    }
}

/// Text of a bot as somebody has to read it who lets it run: each letter that hides something
/// stands there as a mark, such as `[U+202E]`. Also says whether there was one. Lines that end
/// as those of Windows do are no surprise.
#[must_use]
pub fn plain(text: &str) -> (String, bool) {
    let mut out = String::with_capacity(text.len());
    let (mut found, mut before) = (false, None);
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        let ends = letter == '\r' && matches!(letters.peek(), None | Some('\n'));
        if ends {
            continue;
        }
        if hides(letter, before) {
            found = true;
            out.push_str(&format!("[U+{:04X}]", u32::from(letter)));
        } else {
            out.push(letter);
        }
        before = Some(letter);
    }
    (out, found)
}

/// What is different about the variables, in words. Nobody can read their values.
pub fn variables(runs: Option<&Source>, next: &Source) -> Vec<String> {
    let changed = next.env.iter().filter(|one| one.changed);
    let changed = changed.map(|one| format!("{} is new or has another value", one.name));
    let old = runs.map_or(&[][..], |source| source.env.as_slice());
    let gone = old
        .iter()
        .filter(|one| next.env.iter().all(|other| other.name != one.name));
    let gone = gone.map(|one| format!("{} is gone", one.name));
    changed.chain(gone).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn letters_that_hide_something_are_marked() {
        let marked = |text: &str| plain(text).0;
        assert_eq!(
            marked("a \u{202e}} \u{2066}if (is) \u{2069}{"),
            "a [U+202E]} [U+2066]if (is) [U+2069]{"
        );
        assert_eq!(marked("na\u{200b}me\u{feff}"), "na[U+200B]me[U+FEFF]");
        assert_eq!(marked("// \u{2028}run()"), "// [U+2028]run()");
        assert_eq!(marked("a\rb\u{7}"), "a[U+000D]b[U+0007]");
        assert_eq!(marked("x\u{e0041}"), "x[U+E0041]");
        // A sign with its colors is one, and what hangs on a letter isn't.
        assert_eq!(
            plain("\u{2764}\u{fe0f}"),
            ("\u{2764}\u{fe0f}".into(), false)
        );
        assert_eq!(marked("a\u{fe0f}\u{fe0f}"), "a[U+FE0F][U+FE0F]");
        for text in ["let a = 1;\n\tb\r\n", "Grüße, שלום, 日本語 🎉", ""] {
            assert!(!plain(text).1, "{text}");
        }
        assert_eq!(marked("a\r\nb"), "a\nb");
    }

    fn source(files: &[(&str, &str)]) -> Source {
        let files: Vec<_> = files
            .iter()
            .map(|(path, content)| json!({"path": path, "content": content}))
            .collect();
        let revision =
            json!({"revision": 1, "language": "python", "by": "u", "mcp": true, "at": 0});
        serde_json::from_value(json!({"revision": revision, "files": files, "env": []})).unwrap()
    }

    #[test]
    fn whoever_approves_sees_every_file_that_differs() {
        let runs = source(&[("a.py", "1"), ("b.py", "2"), ("c.py", "3")]);
        let next = source(&[("a.py", "1"), ("b.py", "two"), ("d.py", "4")]);
        let change = |path, before, after| FileChange {
            path,
            before,
            after,
        };
        assert_eq!(
            changes(Some(&runs), &next),
            [
                change("b.py", Some("2"), Some("two")),
                change("c.py", Some("3"), None),
                change("d.py", None, Some("4")),
            ]
        );
        assert_eq!(changes(None, &next).len(), 3);
        assert!(changes(Some(&next), &next).is_empty());
    }

    #[test]
    fn whoever_approves_reads_which_variables_differ() {
        let with = |env: serde_json::Value| {
            let mut source = source(&[]);
            source.env = serde_json::from_value(env).unwrap();
            source
        };
        let runs = with(json!([
            {"name": "KEPT", "changed": false},
            {"name": "OLD", "changed": false},
        ]));
        let next = with(json!([
            {"name": "KEPT", "changed": false},
            {"name": "NEW", "changed": true},
        ]));
        let words = ["NEW is new or has another value", "OLD is gone"];
        assert_eq!(variables(Some(&runs), &next), words);
        assert_eq!(variables(None, &next), words[..1]);
        assert!(variables(Some(&runs), &runs).is_empty());
    }

    #[test]
    fn many_large_files_go_in_requests_that_fit() {
        let file = |path: &str, content: &str| File {
            path: path.into(),
            content: content.into(),
        };
        let small = requests(vec![file("a", "1"), file("b", "2")]);
        assert_eq!(small.len(), 1);
        assert!(requests(vec![]).is_empty());
        // Each line break takes two bytes on the way.
        let large = "\n".repeat(MAX_FILE_BYTES);
        let all = requests((0..4).map(|n| file(&n.to_string(), &large)).collect());
        assert_eq!(all.iter().map(Vec::len).sum::<usize>(), 4);
        for one in all {
            let text = serde_json::to_string(&one).unwrap();
            assert!(text.len() < MAX_LARGE_FRAME, "{}", text.len());
        }
    }

    #[test]
    fn names_are_checked_as_the_server_does() {
        for good in ["main.ts", "lib/a-b_c.1.py", "requirements.txt", "a..b"] {
            assert!(is_path(good), "{good}");
        }
        for bad in [
            "",
            "/a",
            ".env",
            "a/../b",
            "a//b",
            "node_modules/x",
            "a b",
            "ä",
        ] {
            assert!(!is_path(bad), "{bad}");
        }
        assert!(is_variable("API_KEY") && is_variable("_X1"));
        for bad in ["", "1A", "api", "AULORA_URL", "A-B"] {
            assert!(!is_variable(bad), "{bad}");
        }
    }
}
