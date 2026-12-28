//! Finds what the desktop uses although GPUI has it only for tests. Our checks build everything
//! together with its tests, and then such a function is there. The finished app doesn't compile.
//!
//! It compares names and nothing else, so it takes seconds. A name that one of our own functions
//! has too is left out, because nobody can tell them apart like this. Only a build without tests
//! proves that there is nothing.
use std::{
    collections::BTreeSet,
    fs, iter,
    path::{Path, PathBuf},
};
use toml::Value;

/// None of these holds in a finished app.
const NEVER: [&str; 6] = [
    "test",
    "debug_assertions",
    "gpui_leak_detection",
    "feature=test-support",
    "feature=bench-support",
    "feature=fixtures",
];
/// Rust's own types have these too.
const COMMON: [&str; 2] = ["and", "or"];

/// `gpui` is the folder of the package. Returns what to say.
pub fn check(root: &Path, gpui: &Path) -> String {
    let (mut always, mut only) = (BTreeSet::new(), BTreeSet::new());
    for file in tree(&gpui.join("src")) {
        always.extend(functions(&file.kept));
        only.extend(file.gone.iter().flat_map(|item| functions(item)));
    }
    let mut folders = vec![root.join("apps/desktop")];
    for entry in fs::read_dir(root.join("crates")).unwrap() {
        folders.push(entry.unwrap().path());
    }
    folders.retain(|folder| draws(folder));
    let ours = folders.iter().flat_map(|folder| tree(&folder.join("src")));
    let ours: Vec<_> = ours.collect();
    let own: BTreeSet<_> = ours.iter().flat_map(|file| functions(&file.kept)).collect();
    only.retain(|name| !always.contains(name) && !own.contains(name) && !COMMON.contains(&&**name));
    // GPUI can say it in another way one day, and then this would find nothing any more.
    assert!(
        only.len() > 100,
        "GPUI has only {} test functions",
        only.len()
    );
    let mut found = vec![];
    for file in &ours {
        let uses = calls(&file.kept).filter(|name| only.contains(*name));
        let path = file.path.strip_prefix(root).unwrap().display();
        found.extend(uses.map(|name| format!("{path}: {name}")));
    }
    assert!(
        found.is_empty(),
        "GPUI has these only for tests, so the finished app doesn't compile:\n{}",
        found.join("\n")
    );
    format!(
        "{} files use none of the {} functions that GPUI has only for tests.",
        ours.len(),
        only.len()
    )
}

/// Whether this package depends on GPUI.
fn draws(folder: &Path) -> bool {
    let Ok(text) = fs::read_to_string(folder.join("Cargo.toml")) else {
        return false;
    };
    let file: Value = toml::from_str(&text).unwrap();
    let needs = file.get("dependencies");
    needs.is_some_and(|needs| needs.get("gpui").is_some())
}

struct File {
    path: PathBuf,
    /// What is in a finished app.
    kept: String,
    /// The items that aren't.
    gone: Vec<String>,
}

/// All sources in a folder, without the files of modules that only tests have.
fn tree(folder: &Path) -> Vec<File> {
    let (mut files, mut folders) = (vec![], vec![folder.to_owned()]);
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|it| it == "rs") {
                let (kept, gone) = split(&clean(&fs::read_to_string(&path).unwrap()));
                files.push(File { path, kept, gone });
            }
        }
    }
    let modules = files.iter().flat_map(|file| {
        let names = file.gone.iter().filter_map(|item| module(item));
        names.map(move |name| below(&file.path).join(name))
    });
    let modules: Vec<_> = modules.collect();
    files.retain(|file| {
        let is_in = |module: &PathBuf| {
            file.path == module.with_extension("rs") || file.path.starts_with(module)
        };
        !modules.iter().any(is_in)
    });
    files.sort_by(|a, b| a.path.cmp(&b.path));
    files
}

/// Where the modules of this file are.
fn below(file: &Path) -> PathBuf {
    let stem = file.file_stem().unwrap();
    if ["lib", "main", "mod"].iter().any(|name| stem == *name) {
        file.parent().unwrap().to_owned()
    } else {
        file.with_extension("")
    }
}

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Where `what` begins, or else the end.
fn find(text: &[char], from: usize, what: &str) -> usize {
    let what: Vec<char> = what.chars().collect();
    let rest = text.get(from..).unwrap_or_default();
    let at = rest.windows(what.len()).position(|part| part == what);
    at.map_or(text.len(), |at| from + at)
}

/// How many `#` a raw string has that begins here.
fn raw(text: &[char], at: usize) -> Option<usize> {
    let named = |at: usize| at.checked_sub(1).is_some_and(|at| is_name(text[at]));
    let begins = !named(at) || matches!(text[at - 1], 'b' | 'c') && !named(at - 1);
    let rest = text[at..].strip_prefix(&['r'])?;
    let marks = rest.iter().take_while(|c| **c == '#').count();
    (begins && rest.get(marks) == Some(&'"')).then_some(marks)
}

/// The source without comments, and without any sign in its texts that could mislead.
fn clean(text: &str) -> String {
    let text: Vec<char> = text.chars().collect();
    let quiet = |text: &[char]| -> String {
        let quiet = text.iter().map(|c| if is_name(*c) { *c } else { '-' });
        iter::once(' ').chain(quiet).chain([' ']).collect()
    };
    let (mut out, mut at) = (String::new(), 0);
    while let Some(&c) = text.get(at) {
        let next = text.get(at + 1);
        if c == '/' && next == Some(&'/') {
            at = find(&text, at, "\n");
        } else if c == '/' && next == Some(&'*') {
            at = find(&text, at + 2, "*/") + 2;
            out.push(' ');
        } else if let Some(marks) = raw(&text, at) {
            let end: String = iter::once('"').chain(iter::repeat_n('#', marks)).collect();
            let from = at + marks + 2;
            let to = find(&text, from, &end);
            out.push_str(&quiet(&text[from..to]));
            at = to + end.len();
        } else if c == '"' {
            let mut to = at + 1;
            while text.get(to).is_some_and(|c| *c != '"') {
                to += if text[to] == '\\' { 2 } else { 1 };
            }
            let to = to.min(text.len());
            out.push_str(&quiet(&text[at + 1..to]));
            at = to + 1;
        } else if c == '\'' && next == Some(&'\\') {
            at = find(&text, at + 3, "'") + 1;
            out.push(' ');
        } else if c == '\'' && text.get(at + 2) == Some(&'\'') {
            at += 3;
            out.push(' ');
        } else {
            out.push(c);
            at += 1;
        }
    }
    out
}

/// What stands between the commas, without looking into brackets.
fn parts(list: &str) -> Vec<&str> {
    let (mut all, mut depth, mut from) = (vec![], 0, 0);
    for (at, c) in list.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                all.push(&list[from..at]);
                from = at + 1;
            }
            _ => {}
        }
    }
    all.push(&list[from..]);
    all.retain(|part| !part.is_empty());
    all
}

/// Whether a condition holds in no finished app, on no system.
fn never(condition: &str) -> bool {
    let condition: String = condition.split_whitespace().collect();
    let list = condition.strip_suffix(')');
    if let Some(all) = list.and_then(|list| list.strip_prefix("all(")) {
        return parts(all).into_iter().any(never);
    }
    if let Some(any) = list.and_then(|list| list.strip_prefix("any(")) {
        return !parts(any).is_empty() && parts(any).into_iter().all(never);
    }
    NEVER.contains(&&*condition)
}

/// The place of the bracket that closes the first one from here on.
fn closing(text: &str, from: usize, brackets: [char; 2]) -> usize {
    let mut depth = 0;
    for (at, c) in text[from..].char_indices() {
        if c == brackets[0] {
            depth += 1;
        } else if c == brackets[1] {
            depth -= 1;
            if depth == 0 {
                return from + at;
            }
        }
    }
    text.len() - 1
}

/// Where the item, field or line that begins here is over.
fn end_of(text: &str, from: usize) -> usize {
    let mut depth = 0;
    for (at, c) in text[from..].char_indices() {
        let at = from + at;
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => return at,
            ')' | ']' | '}' => {
                depth -= 1;
                let goes_on = text[at + 1..].trim_start().starts_with(['.', '?']);
                if depth == 0 && c == '}' && !goes_on {
                    return at + 1;
                }
            }
            ';' | ',' if depth == 0 => return at + 1,
            _ => {}
        }
    }
    text.len()
}

/// What is in a finished app, and the items that aren't. For a text from [`clean`].
fn split(text: &str) -> (String, Vec<String>) {
    const CFG: &str = "#[cfg(";
    let (mut kept, mut gone, mut from) = (String::new(), vec![], 0);
    while let Some(at) = text[from..].find(CFG).map(|at| from + at) {
        let open = at + CFG.len() - 1;
        let close = closing(text, open, ['(', ')']);
        if !never(&text[open + 1..close]) {
            kept.push_str(&text[from..close]);
            from = close;
            continue;
        }
        kept.push_str(&text[from..at]);
        // Other attributes belong to the same item.
        let mut begin = closing(text, at + 1, ['[', ']']) + 1;
        loop {
            let rest = text[begin..].trim_start();
            if !rest.starts_with("#[") {
                break;
            }
            begin = closing(text, text.len() - rest.len() + 1, ['[', ']']) + 1;
        }
        from = end_of(text, begin);
        gone.push(text[begin..from].to_owned());
        kept.push('\n');
    }
    kept.push_str(&text[from..]);
    (kept, gone)
}

/// The name that stands at the beginning.
fn name(text: &str) -> &str {
    let end = text.find(|c: char| !is_name(c));
    &text[..end.unwrap_or(text.len())]
}

/// The names of all functions that are made here.
fn functions(text: &str) -> impl Iterator<Item = String> {
    text.match_indices("fn ").filter_map(|(at, word)| {
        let own = !text[..at].ends_with(is_name);
        let name = name(text[at + word.len()..].trim_start());
        (own && !name.is_empty()).then(|| name.to_owned())
    })
}

/// The names of all functions that are called here on something, or by a path.
fn calls(text: &str) -> impl Iterator<Item = &str> {
    let signs = text.match_indices('.').chain(text.match_indices("::"));
    signs.filter_map(|(at, sign)| {
        let rest = text[at + sign.len()..].trim_start();
        let name = name(rest);
        let after = rest[name.len()..].trim_start();
        let typed = after.strip_prefix("::");
        let typed = typed.is_some_and(|after| after.trim_start().starts_with('<'));
        (!name.is_empty() && (typed || after.starts_with('('))).then_some(name)
    })
}

/// The name of the module, if this item is one in a file of its own.
fn module(item: &str) -> Option<&str> {
    let item = item.trim_start();
    let item = item.strip_prefix("pub").map_or(item, str::trim_start);
    let item = match item.strip_prefix('(') {
        Some(rest) => rest.split_once(')')?.1.trim_start(),
        None => item,
    };
    let name = name(item.strip_prefix("mod ")?);
    let after = item["mod ".len() + name.len()..].trim_start();
    after.starts_with(';').then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_condition_counts_only_if_no_finished_app_can_meet_it() {
        let never = |condition: &str| never(&clean(condition));
        for condition in [
            "test",
            r#"feature = "test-support""#,
            r#"any(test, feature = "test-support")"#,
            r#"all(target_os = "macos", any(test, feature = "test-support"))"#,
            "any(test, debug_assertions)",
        ] {
            assert!(never(condition), "{condition}");
        }
        for condition in [
            "unix",
            r#"feature = "calls""#,
            "not(test)",
            r#"all(target_os = "linux", not(test))"#,
            r#"any(target_os = "linux", test)"#,
            "any()",
        ] {
            assert!(!never(condition), "{condition}");
        }
    }

    #[test]
    fn what_only_tests_have_is_taken_out_with_all_that_belongs_to_it() {
        let text = r##"
            fn stays() { let a = '{'; let b = "} fn text() {"; b.used(); }
            #[cfg(test)]
            #[allow(dead_code)]
            pub fn goes(&self) -> [u8; 2] { if x { y() } else { [0; 2] } }
            // #[cfg(test)] and fn comment() {
            struct S {
                #[cfg(any(test, feature = "test-support"))]
                hidden: Vec<(u8, u8)>,
                shown: u8,
            }
            fn also<'a>(it: &'a str) {
                #[cfg(test)]
                it.lines().for_each(|line| { line.trim(); });
                let raw = r#"" .never("#;
                it.kept::<u8>();
            }
            #[cfg(test)]
            pub(crate) mod helpers;
            #[cfg(test)]
            mod tests { fn inner() {} }
        "##;
        let (kept, gone) = split(&clean(text));
        let made: Vec<_> = functions(&kept).collect();
        assert_eq!(made, ["stays", "also"]);
        let called: Vec<_> = calls(&kept).collect();
        assert_eq!(called, ["used", "kept"]);
        assert!(kept.contains("shown") && !kept.contains("hidden"));
        let hidden: Vec<_> = gone.iter().flat_map(|item| functions(item)).collect();
        assert_eq!(hidden, ["goes", "inner"]);
        let modules: Vec<_> = gone.iter().filter_map(|item| module(item)).collect();
        assert_eq!(modules, ["helpers"]);
    }

    #[test]
    fn modules_are_beside_the_file_or_in_its_folder() {
        assert_eq!(below(Path::new("src/lib.rs")), Path::new("src"));
        assert_eq!(below(Path::new("src/a/mod.rs")), Path::new("src/a"));
        assert_eq!(below(Path::new("src/a.rs")), Path::new("src/a"));
    }
}
