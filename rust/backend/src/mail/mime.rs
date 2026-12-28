//! A mail as SMTP carries it: plain ASCII headers, and both bodies in Base64.
use super::{Letter, letter::line};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::time::{Duration, UNIX_EPOCH};

/// Who a mail comes from, such as `Aulora <aulora@example.com>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Sender {
    pub name: String,
    pub address: String,
}

impl Sender {
    pub(super) fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (name, address) = match text.strip_suffix('>') {
            Some(rest) => rest.rsplit_once('<')?,
            None => ("", text),
        };
        if text.chars().any(char::is_control) || address.chars().any(char::is_whitespace) {
            return None;
        }
        // The case of the local part is the operator's choice.
        address.parse::<lettre::Address>().ok()?;
        Some(Self {
            name: line(name).trim_matches('"').to_owned(),
            address: address.into(),
        })
    }

    pub(super) fn header(&self) -> String {
        if self.name.is_empty() {
            return format!("<{}>", self.address);
        }
        let name = if self.name.is_ascii() {
            let escaped = self.name.replace('\\', "\\\\").replace('"', "\\\"");
            format!("\"{escaped}\"")
        } else {
            words(&self.name)
        };
        format!("{name} <{}>", self.address)
    }
}

/// RFC 2047. One word has at most 75 characters and never splits a letter.
fn words(text: &str) -> String {
    const BYTES: usize = 45;
    let mut chunks = vec![String::new()];
    for c in text.chars() {
        let last = chunks.last_mut().expect("it starts with one");
        if last.len() + c.len_utf8() > BYTES {
            chunks.push(c.into());
        } else {
            last.push(c);
        }
    }
    let words: Vec<String> = chunks
        .iter()
        .map(|chunk| format!("=?utf-8?B?{}?=", STANDARD.encode(chunk)))
        .collect();
    words.join("\r\n ")
}

fn unstructured(text: &str) -> String {
    let text = line(text);
    if text.is_ascii() && !text.contains("=?") {
        text
    } else {
        words(&text)
    }
}

fn part(boundary: &str, kind: &str, body: &str) -> String {
    let encoded = STANDARD.encode(body.replace("\r\n", "\n").replace('\n', "\r\n"));
    let lines: Vec<&str> = encoded
        .as_bytes()
        .chunks(76)
        .map(|chunk| std::str::from_utf8(chunk).expect("Base64 is ASCII"))
        .collect();
    format!(
        "--{boundary}\r\nContent-Type: text/{kind}; charset=utf-8\r\n\
         Content-Transfer-Encoding: base64\r\n\r\n{}\r\n",
        lines.join("\r\n")
    )
}

/// The whole message. `id` is ours and `host` comes from the server's address.
pub(super) fn message(letter: &Letter, sender: &Sender, id: &str, host: &str, now: i64) -> String {
    let at = UNIX_EPOCH + Duration::from_millis(now.unsigned_abs());
    let date = httpdate::fmt_http_date(at).replace("GMT", "+0000");
    let boundary = format!("aulora-{id}");
    [
        format!("From: {}\r\n", sender.header()),
        format!("To: <{}>\r\n", letter.to),
        format!("Subject: {}\r\n", unstructured(&letter.subject)),
        format!("Date: {date}\r\n"),
        format!("Message-ID: <{id}@{host}>\r\n"),
        "MIME-Version: 1.0\r\nAuto-Submitted: auto-generated\r\n".into(),
        format!("Content-Type: multipart/alternative; boundary=\"{boundary}\"\r\n\r\n"),
        part(&boundary, "plain", &letter.text),
        part(&boundary, "html", &letter.html()),
        format!("--{boundary}--\r\n"),
    ]
    .concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sender(text: &str) -> Option<(String, String)> {
        Sender::parse(text).map(|sender| (sender.name, sender.address))
    }

    #[test]
    fn senders_are_read_and_checked() {
        let plain = |name: &str| Some((name.to_owned(), "a@b.example".to_owned()));
        assert_eq!(sender("Aulora <a@b.example>"), plain("Aulora"));
        assert_eq!(sender("\"Au, Lora\" <a@b.example>"), plain("Au, Lora"));
        assert_eq!(sender(" a@b.example "), plain(""));
        for bad in [
            "",
            "Aulora",
            "Aulora <>",
            "Aulora <a@b.example",
            "a@b.example>",
            "A <a@b.example>\r\nBcc: <c@d.example>",
            "A <a @b.example>",
        ] {
            assert_eq!(sender(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn headers_hold_only_what_they_should() {
        let mut letter = Letter::new("mira@example.com", "Hi", "Hello\n\nMira");
        // Even if a stored letter was changed behind our back.
        letter.subject = "Hi\r\nBcc: <evil@example.com>".into();
        let sender = Sender {
            name: "A \"B\" \\C".into(),
            address: "a@b.example".into(),
        };
        let message = message(&letter, &sender, "id", "team.example", 1_800_000_000_000);
        let (head, body) = message.split_once("\r\n\r\n").unwrap();
        let names: Vec<_> = head
            .split("\r\n")
            .map(|line| line.split_once(':').unwrap().0)
            .collect();
        assert_eq!(
            names,
            [
                "From",
                "To",
                "Subject",
                "Date",
                "Message-ID",
                "MIME-Version",
                "Auto-Submitted",
                "Content-Type"
            ]
        );
        assert!(head.contains(r#"From: "A \"B\" \\C" <a@b.example>"#));
        assert!(head.contains("Date: Fri, 15 Jan 2027 08:00:00 +0000"));
        assert!(body.contains(&STANDARD.encode("Hello\r\n\r\nMira")));
        assert!(
            message
                .lines()
                .all(|line| line.len() <= 78 && line.is_ascii())
        );
        assert!(message.ends_with("--aulora-id--\r\n"));
    }

    #[test]
    fn other_scripts_are_encoded_in_short_words() {
        let text = "Grüße aus München, und zwar ziemlich viele, 你好你好你好你好你好你好";
        let encoded = unstructured(text);
        let mut decoded = Vec::new();
        for word in encoded.split("\r\n ") {
            assert!(word.len() <= 75);
            let word = word.strip_prefix("=?utf-8?B?").unwrap();
            let bytes = STANDARD.decode(word.strip_suffix("?=").unwrap()).unwrap();
            // Each word is readable by itself.
            assert!(std::str::from_utf8(&bytes).is_ok());
            decoded.extend(bytes);
        }
        assert_eq!(String::from_utf8(decoded).unwrap(), text);
        // Text that looks encoded must not be decoded into something else.
        assert!(unstructured("=?utf-8?B?SGk=?=").starts_with("=?utf-8?B?PT91"));
    }
}
