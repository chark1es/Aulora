//! Looks for mistakes that the compiler doesn't see: a side that has a name, text that has a
//! size of its own, and messages that end the app. See "Rules for every view" in the README.

use std::{
    fs,
    path::{Path, PathBuf},
};

const FORBIDDEN: [(&str, &str); 19] = [
    ("leftAnchor", "leadingAnchor"),
    ("rightAnchor", "trailingAnchor"),
    ("NSLayoutAttribute::Left", "Leading"),
    ("NSLayoutAttribute::Right", "Trailing"),
    ("NSTextAlignment::Left", "Natural"),
    ("NSTextAlignment::Right", "Natural"),
    (
        "setSemanticContentAttribute",
        "the order that the system chose",
    ),
    ("systemFontOfSize", "preferredFontForTextStyle"),
    ("SystemFontOfSize", "preferredFontForTextStyle"),
    ("fontWithName_size", "a scaled font of the theme"),
    // A text field only passes these on, and `objc2` ends the app over that.
    (".setKeyboardType(", "input::set_keyboard"),
    (".setTextContentType(", "input::set_content"),
    (".setSecureTextEntry(", "input::set_secret"),
    (".setAutocorrectionType(", "input::set_correction"),
    (".setAutocapitalizationType(", "input::set_capitals"),
    (".setReturnKeyType(", "input::set_return_key"),
    (".setSpellCheckingType(", "a new function in input"),
    // Deprecated since iOS 26, and what replaces them isn't on older ones.
    (".selectedRange(", "input::caret"),
    (".setSelectedRange(", "input::set_caret"),
];

fn sources(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

#[test]
fn nothing_uses_what_the_readme_forbids() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for folder in [
        "src",
        "../../apps/mobile-ios/src",
        "../../apps/mobile-ios/demo",
    ] {
        let before = files.len();
        sources(&here.join(folder), &mut files);
        assert!(files.len() > before, "{folder} is empty");
    }
    let mut wrong = Vec::new();
    for file in files {
        let text = fs::read_to_string(&file).unwrap();
        for (number, line) in text.lines().enumerate() {
            for (word, instead) in FORBIDDEN {
                // The theme makes the scaled fonts that everything else uses.
                let is_theme = word == "fontWithName_size" && file.ends_with("theme.rs");
                if line.contains(word) && !is_theme {
                    let place = format!("{}:{}", file.display(), number + 1);
                    wrong.push(format!("{place}: use {instead}, not {word}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
