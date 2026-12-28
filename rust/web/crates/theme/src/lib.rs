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
    use std::collections::BTreeSet;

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

    #[test]
    fn both_themes_are_written() {
        let css = stylesheet();
        assert!(css.contains("--accent: #ff9b68;"));
        assert_eq!(css.matches("--accent: #b0400f;").count(), 2);
    }
}
