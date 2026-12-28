//! The page that says who made what is in the client, and under which licence. Nobody has
//! to be signed in for it, and it runs no script, so it also opens in a browser that is
//! too old for the client. The data comes from `deploy/release/release.py`.
use serde_json::Value;
use std::{fmt::Write, io};

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

struct Part {
    name: String,
    licence: String,
    texts: Vec<usize>,
}

fn part(value: &Value) -> Option<Part> {
    let text = |key: &str| value[key].as_str();
    let (name, version) = (text("name")?, text("version")?);
    let mut licence = text("license")?.to_owned();
    if let Some(note) = text("note") {
        licence = format!("{licence}, {note}");
    }
    let texts = value["texts"].as_array()?.iter();
    let texts = texts.map(|at| usize::try_from(at.as_u64()?).ok());
    Some(Part {
        name: format!("{name} {version}").trim_end().to_owned(),
        licence,
        texts: texts.collect::<Option<_>>()?,
    })
}

/// Fails if anything has no text, because then nobody can see what it asks for.
pub fn page(data: &str, style: &str) -> io::Result<String> {
    let bad = |what: String| io::Error::other(format!("the list of licences: {what}"));
    let data: Value = serde_json::from_str(data)?;
    let lists = data["parts"].as_array().zip(data["texts"].as_array());
    let (parts, texts) = lists.ok_or_else(|| bad("it has another form".into()))?;
    let parts = parts.iter().map(|one| {
        part(one)
            .filter(|part| !part.texts.is_empty() && part.texts.iter().all(|at| *at < texts.len()))
            .ok_or_else(|| bad(format!("{one} isn't complete")))
    });
    let parts = parts.collect::<io::Result<Vec<Part>>>()?;
    if parts.is_empty() {
        return Err(bad("it is empty".into()));
    }
    let mut list = String::new();
    for Part {
        name,
        licence,
        texts,
    } in &parts
    {
        let links: Vec<String> = texts
            .iter()
            .map(|at| format!("<a href=\"#text-{0}\">text {0}</a>", at + 1))
            .collect();
        let licence = if licence.is_empty() {
            String::new()
        } else {
            format!(" {}:", escaped(licence))
        };
        let (name, links) = (escaped(name), links.join(", "));
        let _ = writeln!(list, "<li><strong>{name}</strong>{licence} {links}</li>");
    }
    let mut whole = String::new();
    for (at, text) in texts.iter().enumerate() {
        let text = text.as_str().filter(|text| !text.trim().is_empty());
        let text = text.ok_or_else(|| bad(format!("text {at} is empty")))?;
        let of: Vec<&str> = parts
            .iter()
            .filter(|part| part.texts.contains(&at))
            .map(|part| part.name.as_str())
            .collect();
        let (of, text, number) = (escaped(&of.join(", ")), escaped(text), at + 1);
        let _ = writeln!(
            whole,
            "<section id=\"text-{number}\"><h3>Text {number}</h3><p class=\"hint\">For {of}</p>\n\
             <pre>\n{text}</pre></section>"
        );
    }
    Ok(format!(
        r#"<!doctype html>
<html lang="en" data-theme="dark">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <meta name="color-scheme" content="dark light" />
    <title>Licences · Aulora</title>
    <link rel="icon" href="/icon.svg" type="image/svg+xml" />
    <link rel="stylesheet" href="/assets/{style}" />
  </head>
  <body>
    <main class="page licences">
      <h1>Licences</h1>
      <p>Others made these parts of Aulora in the browser. Each came with the texts beside it.</p>
      <ul role="list">
{list}</ul>
      <h2>Texts</h2>
{whole}</main>
  </body>
</html>
"#
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATA: &str = r#"{
        "parts": [
            {"name": "ring", "version": "0.1.0", "license": "Apache-2.0 AND ISC", "texts": [0, 1]},
            {"name": "gloo", "version": "2", "license": "MIT", "texts": [0], "note": "as it is"},
            {"name": "A Font", "version": "", "license": "", "texts": [1]}
        ],
        "texts": ["Copyright <me@example.org> & \"others\"", "ISC"]
    }"#;

    #[test]
    fn every_part_leads_to_its_texts() {
        let page = page(DATA, "style.1.css").unwrap();
        for wanted in [
            "<strong>ring 0.1.0</strong> Apache-2.0 AND ISC: <a href=\"#text-1\">text 1</a>, \
             <a href=\"#text-2\">text 2</a>",
            "<strong>gloo 2</strong> MIT, as it is: <a href=\"#text-1\">",
            "<strong>A Font</strong> <a href=\"#text-2\">",
            "<section id=\"text-1\"><h3>Text 1</h3><p class=\"hint\">For ring 0.1.0, gloo 2</p>",
            "Copyright &lt;me@example.org&gt; &amp; &quot;others&quot;</pre>",
            "href=\"/assets/style.1.css\"",
        ] {
            assert!(page.contains(wanted), "{wanted}\n{page}");
        }
        assert!(!page.contains("<script") && !page.contains("style="));
    }

    #[test]
    fn a_part_without_a_text_stops_the_build() {
        for (from, to) in [
            ("\"texts\": [0, 1]", "\"texts\": []"),
            ("\"texts\": [0, 1]", "\"texts\": [0, 2]"),
            ("\"ISC\"]", "\" \"]"),
            ("\"version\": \"2\", ", ""),
            ("\"parts\"", "\"others\""),
        ] {
            let data = DATA.replace(from, to);
            assert_ne!(data, DATA);
            assert!(page(&data, "style.css").is_err(), "{to}");
        }
        assert!(page(r#"{"parts": [], "texts": []}"#, "style.css").is_err());
    }
}
