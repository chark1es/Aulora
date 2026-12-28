//! Ember Loam for the browser: the shared tokens as CSS variables, then the
//! components' rules. The rules name variables only, never colors.
use aulora_tokens::{Color, Palette, Scheme, Translucent};
use std::fmt::Write;

pub mod icons;
pub use icons::Icon;

/// The files that the rules load from `fonts/`, without `.ttf`.
pub const FONTS: [&str; 5] = [
    "dmsans-400",
    "dmsans-500",
    "dmsans-600",
    "dmsans-700",
    "spacegrotesk-600",
];

const RULES: &str = include_str!("ember-loam.css");

fn solid(color: Color) -> String {
    format!("#{:06x}", color.0)
}
fn clear(color: Translucent) -> String {
    format!("#{:08x}", color.0)
}

fn variables(p: &Palette) -> Vec<(&'static str, String)> {
    vec![
        ("bg", solid(p.bg)),
        ("surface-1", solid(p.surface_1)),
        ("surface-2", solid(p.surface_2)),
        ("surface-3", solid(p.surface_3)),
        ("border", solid(p.border)),
        ("text", solid(p.text)),
        ("text-muted", solid(p.text_muted)),
        ("accent", solid(p.accent)),
        ("accent-text", solid(p.accent_text)),
        ("accent-soft", solid(p.accent_soft)),
        ("on-accent", solid(p.on_accent)),
        ("secondary", solid(p.secondary)),
        ("secondary-text", solid(p.secondary_text)),
        ("success", solid(p.success)),
        ("danger", solid(p.danger)),
        ("away", solid(p.away)),
        ("rail", solid(p.rail)),
        ("rail-text", solid(p.rail_text)),
        ("chat", solid(p.chat)),
        ("call", solid(p.call)),
        ("control", solid(p.control)),
        ("focus", solid(p.focus)),
        ("pane-focus", solid(p.pane_focus)),
        ("thread", solid(p.thread)),
        ("backdrop", solid(p.backdrop)),
        ("paper", solid(p.paper)),
        ("paper-focus", solid(p.paper_focus)),
        ("ink", solid(p.ink)),
        ("ink-muted", solid(p.ink_muted)),
        ("rule", solid(p.rule)),
        ("shade", solid(p.shade)),
        ("highlight", solid(p.highlight)),
        ("selection", solid(p.selection)),
        ("editor", solid(p.editor)),
        ("thread-ink", solid(p.thread_ink)),
        ("shadow", clear(p.shadow)),
        ("scrim", clear(p.scrim)),
        ("field-selection", clear(p.field_selection)),
    ]
}

fn block(out: &mut String, selector: &str, scheme: Scheme) {
    let name = match scheme {
        Scheme::Dark => "dark",
        Scheme::Light => "light",
    };
    writeln!(out, "{selector} {{\n  color-scheme: {name};").unwrap();
    for (name, value) in variables(scheme.palette()) {
        writeln!(out, "  --{name}: {value};").unwrap();
    }
    out.push_str("}\n");
}

/// The page follows `data-theme` on its root: `dark`, `light` or `system`.
/// Dark is the default, as on the desktop.
pub fn stylesheet() -> String {
    let mut out = String::new();
    block(&mut out, ":root", Scheme::Dark);
    block(&mut out, ":root[data-theme=\"light\"]", Scheme::Light);
    out.push_str("@media (prefers-color-scheme: light) {\n");
    block(&mut out, ":root[data-theme=\"system\"]", Scheme::Light);
    out.push_str("}\n");
    out.push_str(RULES);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    #[test]
    fn every_variable_in_the_rules_exists() {
        let defined: BTreeSet<_> = variables(Scheme::Dark.palette())
            .into_iter()
            .map(|(name, _)| name.to_owned())
            // Set by a component on its own element.
            .chain(["depth", "gap", "height", "label", "viewport"].map(String::from))
            .collect();
        for used in RULES.split("var(--").skip(1) {
            let name = used.split([')', ',']).next().unwrap();
            assert!(defined.contains(name), "--{name} isn't defined");
        }
    }

    #[test]
    fn the_rules_load_the_listed_fonts() {
        assert_eq!(RULES.matches("url(").count(), FONTS.len());
        for font in FONTS {
            assert!(
                RULES.contains(&format!("url(\"fonts/{font}.ttf\")")),
                "{font}"
            );
        }
    }

    #[test]
    fn rules_name_no_colors() {
        for line in RULES.lines() {
            assert!(!line.contains('#') && !line.contains("rgb"), "{line}");
        }
    }

    /// The headings that belong to no feature.
    const EVERYONES: [&str; 2] = ["shared", "widths and settings"];

    fn without_comments(text: &str) -> String {
        let mut parts = text.split("/*");
        let mut out = parts.next().unwrap_or_default().to_owned();
        for part in parts {
            out.push_str(part.split_once("*/").map_or("", |(_, rest)| rest));
        }
        out
    }

    /// Each selector with its heading, also those inside of `@media`.
    fn selectors(rules: &str) -> Vec<(String, String)> {
        let mut found = vec![];
        for part in rules.split("/* == ").skip(1) {
            let (heading, body) = part.split_once(" == */").expect("a heading ends");
            let body = without_comments(body);
            let mut pieces: Vec<&str> = body.split('{').collect();
            // Nothing opens after the last one.
            pieces.pop();
            for piece in pieces {
                let before = piece.rsplit(['}', ';']).next().unwrap_or_default().trim();
                if !before.starts_with('@') {
                    let each = before.split(',').map(|one| one.trim().to_owned());
                    found.extend(each.map(|one| (heading.to_owned(), one)));
                }
            }
        }
        found
    }

    /// The class that a selector begins with. What it says about others inside of that
    /// one, such as a button, changes nothing elsewhere.
    fn class(selector: &str) -> Option<&str> {
        let name = selector.strip_prefix('.')?;
        let is_over = |c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_';
        name.split(is_over).next()
    }

    /// Classes that two features call theirs. Neither Git nor the compiler notices:
    /// both rules then apply to both.
    fn clashes(rules: &str) -> Vec<String> {
        let mut owners: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (heading, selector) in selectors(rules) {
            if let Some(class) = class(&selector).filter(|_| !EVERYONES.contains(&&*heading)) {
                owners.entry(class.to_owned()).or_default().insert(heading);
            }
        }
        let twice = owners.into_iter().filter(|(_, owners)| owners.len() > 1);
        twice
            .map(|(class, owners)| {
                let owners: Vec<String> = owners.into_iter().collect();
                format!(".{class} stands under {}", owners.join(" and "))
            })
            .collect()
    }

    #[test]
    fn no_two_features_have_a_class_of_the_same_name() {
        let first = RULES.split("/* == ").next().unwrap();
        assert!(!first.contains('{'), "a rule stands above every heading");
        assert!(selectors(RULES).len() > 100, "the sheet can't be read");
        let found = clashes(RULES);
        assert!(
            found.is_empty(),
            "Rename one, or move it under \"shared\" if both mean the same: {found:?}"
        );
    }

    #[test]
    fn a_class_of_two_features_is_found_and_a_shared_one_is_not() {
        let sheet = |calls: &str| {
            format!(
                "/* == shared == */\n.button {{ a: b; }}\n\
                 /* == boards == */\n.tile {{ a: b; }}\n.board .button {{ a: b; }}\n\
                 .button[disabled] {{ a: b; }}\n\
                 /* == calls == */\n/* .tile {{}} */\n{calls} {{ a: b; c: d; }}\n"
            )
        };
        for bad in [
            ".tile",
            ".bar, .tile:hover",
            ".tile.front > video",
            "@media (x) { .tile",
        ] {
            assert_eq!(
                clashes(&sheet(bad)),
                [".tile stands under boards and calls"],
                "{bad}"
            );
        }
        for good in [".tiles", ".seat .tile", ".bar .button", "@media (x) { li"] {
            assert_eq!(clashes(&sheet(good)), [""; 0], "{good}");
        }
    }

    #[test]
    fn both_themes_are_written() {
        let css = stylesheet();
        assert!(css.contains("--accent: #ff9b68;"));
        assert_eq!(css.matches("--accent: #b0400f;").count(), 2);
    }
}
