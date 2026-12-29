use super::About;
use crate::{Error, Result};
use lettre::Address;
use serde::{Deserialize, Serialize};

const MAX_SUBJECT: usize = 200;

/// One mail. The HTML part is made from the text, so the two can't disagree
/// and no feature writes markup around someone else's words.
#[derive(Serialize, Deserialize)]
pub(crate) struct Letter {
    pub to: String,
    pub subject: String,
    pub text: String,
    /// When its code or link stops working. After that it would only confuse people.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_at: Option<i64>,
    /// What ends then, like "The code", if the letter has to say how long it still works.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ending: Option<String>,
    /// The job keeps it beside the letter.
    #[serde(skip)]
    pub about: Option<About>,
}

/// It is less than that by the time someone reads it, so nothing is rounded up.
fn left(what: &str, ms: i64) -> String {
    match ms / 60_000 {
        ..1 => format!("{what} works for less than a minute."),
        1 => format!("{what} works for 1 more minute."),
        minutes => format!("{what} works for {minutes} more minutes."),
    }
}

/// An address in the one form that Aulora stores and compares.
pub(crate) fn address(raw: &str) -> Result<String> {
    let address = raw.trim().to_lowercase();
    let valid = address.len() <= 254
        && !address.chars().any(|c| c.is_control() || c.is_whitespace())
        && address.parse::<Address>().is_ok();
    if valid {
        Ok(address)
    } else {
        Err(Error::invalid("Enter a valid email address."))
    }
}

/// One line. A line break in a header would start another header.
pub(crate) fn line(text: &str) -> String {
    let line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Letter {
    /// `to` must come from [`address`]. A blank line in `text` starts a new
    /// paragraph, and a paragraph that is only a link becomes a button.
    pub(crate) fn new(to: &str, subject: &str, text: &str) -> Self {
        Self {
            to: to.into(),
            subject: line(subject).chars().take(MAX_SUBJECT).collect(),
            text: text.into(),
            ends_at: None,
            ending: None,
            about: None,
        }
    }

    /// Isn't sent from this moment on.
    pub(crate) fn until(mut self, at: impl Into<Option<i64>>) -> Self {
        self.ends_at = at.into();
        self
    }

    /// Like [`Self::until`]. The letter also says how long `what` still works at the moment when
    /// it goes out, which can be long after it was written.
    pub(crate) fn ending(mut self, what: &str, at: i64) -> Self {
        self.ending = Some(what.into());
        self.until(at)
    }

    /// Isn't sent if this is over by then.
    pub(crate) fn about(mut self, about: About) -> Self {
        self.about = Some(about);
        self
    }

    /// The letter as it goes out now.
    pub(super) fn at_time(mut self, now: i64) -> Self {
        if let (Some(what), Some(at)) = (self.ending.take(), self.ends_at) {
            self.text.push_str("\n\n");
            self.text.push_str(&left(&what, at - now));
        }
        self
    }

    pub(super) fn html(&self) -> String {
        let mut body = String::new();
        for paragraph in self.text.split("\n\n").map(str::trim) {
            let safe = escape(paragraph);
            if paragraph.starts_with("https://") && !paragraph.contains(char::is_whitespace) {
                body.push_str(&format!(
                    "<p style=\"margin:20px 0\"><a href=\"{safe}\" style=\"background:#b4451f;\
                     color:#fff;text-decoration:none;padding:10px 18px;border-radius:8px;\
                     display:inline-block\">Open Aulora</a></p>\
                     <p style=\"margin:0 0 14px;font-size:12px;word-break:break-all\">{safe}</p>"
                ));
            } else {
                let lines = safe.replace('\n', "<br>");
                body.push_str(&format!(
                    "<p style=\"margin:0 0 14px;line-height:1.5\">{lines}</p>"
                ));
            }
        }
        format!(
            "<!doctype html><html><body><div style=\"font-family:sans-serif;max-width:480px;\
             margin:0 auto;padding:24px;color:#1b1b1f\">{body}</div></body></html>"
        )
    }
}

fn escape(text: &str) -> String {
    let mut safe = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => safe.push_str("&amp;"),
            '<' => safe.push_str("&lt;"),
            '>' => safe.push_str("&gt;"),
            '"' => safe.push_str("&quot;"),
            '\'' => safe.push_str("&#39;"),
            c => safe.push(c),
        }
    }
    safe
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_have_one_form() {
        assert_eq!(address(" Mira@Example.COM ").unwrap(), "mira@example.com");
        for bad in [
            "",
            "mira",
            "@example.com",
            "mira@",
            "a@b.example\r\nBcc: c@d.example",
            "a b@example.com",
            "a@b.example, c@d.example",
            "Mira <mira@example.com>",
        ] {
            assert!(address(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_subject_stays_one_line() {
        let letter = Letter::new("a@b.example", "Hi\r\nBcc: c@d.example\u{0}!", "x");
        assert_eq!(letter.subject, "Hi Bcc: c@d.example !");
        let long = Letter::new("a@b.example", &"é".repeat(500), "x");
        assert_eq!(long.subject.chars().count(), MAX_SUBJECT);
    }

    #[test]
    fn a_letter_says_how_long_its_code_still_works() {
        const MINUTE: i64 = 60_000;
        let at = |now: i64| {
            let letter = Letter::new("a@b.example", "x", "12345678");
            letter.ending("The code", 30 * MINUTE).at_time(now).text
        };
        assert_eq!(at(0), "12345678\n\nThe code works for 30 more minutes.");
        assert!(at(1).ends_with("works for 29 more minutes."));
        assert!(at(28 * MINUTE + 1).ends_with("works for 1 more minute."));
        assert!(at(29 * MINUTE + 1).ends_with("works for less than a minute."));
        let plain = Letter::new("a@b.example", "x", "Hi").until(30 * MINUTE);
        assert_eq!(plain.at_time(0).text, "Hi");
    }

    #[test]
    fn text_from_people_is_never_markup() {
        let text =
            "<b>Mira</b> & \"co\"\n\nhttps://a.example/x?a=1&b=2\n\nhttps://a.example is fine";
        let html = Letter::new("a@b.example", "x", text).html();
        assert!(html.contains("&lt;b&gt;Mira&lt;/b&gt; &amp; &quot;co&quot;"));
        assert!(html.contains("href=\"https://a.example/x?a=1&amp;b=2\""));
        assert_eq!(html.matches("<a ").count(), 1);
    }
}
