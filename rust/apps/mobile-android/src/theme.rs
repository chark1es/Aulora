//! Android draws the launch window, system bars and cursor from resource files, before
//! and beside Rust. Their colors have to be the same.

use aulora_tokens as tokens;

#[test]
fn the_theme_files_match_the_tokens() {
    for (theme, palette) in [
        (include_str!("../res/values/theme.xml"), &tokens::LIGHT),
        (include_str!("../res/values-night/theme.xml"), &tokens::DARK),
    ] {
        for (name, token) in [
            ("bg", palette.bg),
            ("accent", palette.accent),
            ("accent_soft", palette.accent_soft),
        ] {
            let color = format!("<color name=\"{name}\">#{:06x}</color>", token.0);
            assert!(theme.contains(&color), "{color}");
        }
    }
}
