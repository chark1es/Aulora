//! Looks for two mistakes that nobody notices with short English text: a side that has a
//! name, and text that has a size of its own. See "Rules for every view" in the README.

use std::{
    fs,
    path::{Path, PathBuf},
};

const FORBIDDEN: [(&str, &str); 10] = [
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
fn nothing_has_a_side_or_a_size_of_its_own() {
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
