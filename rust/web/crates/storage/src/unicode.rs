//! The browser's own tables of letters, instead of a second copy in the client.
use aulora_storage::Unicode;
use js_sys::{JsString, RegExp};

/// The last fingerprint, and the browser that it belongs to.
const KEPT: &str = "aulora.unicode";

pub struct BrowserUnicode {
    mark: RegExp,
}

impl Default for BrowserUnicode {
    fn default() -> Self {
        Self {
            mark: RegExp::new(r"^\p{M}$", "u"),
        }
    }
}

fn nfkc(text: &str) -> String {
    JsString::from(text).normalize("NFKC").into()
}

/// FNV-1a. Nobody gains anything from a collision here.
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// What the browser says about every letter. This takes some ten
/// milliseconds, so it runs once for each version of a browser.
fn fingerprint() -> String {
    // Without the areas for private use, which nobody defines.
    let letters: String = ('\u{a0}'..='\u{d7ff}')
        .chain('\u{f900}'..='\u{323af}')
        .chain('\u{e0000}'..='\u{e01ef}')
        .collect();
    let others = RegExp::new(r"\P{M}+", "gu");
    let marks = JsString::from(letters.as_str()).replace_by_pattern(&others, "");
    let (composed, marks) = (hash(&nfkc(&letters)), hash(&String::from(marks)));
    format!("{composed:016x}{marks:016x}")
}

impl Unicode for BrowserUnicode {
    fn nfkc(&self, text: &str) -> String {
        nfkc(text)
    }

    fn is_mark(&self, letter: char) -> bool {
        self.mark.test(letter.encode_utf8(&mut [0; 4]))
    }

    fn version(&self) -> String {
        let Some(window) = web_sys::window() else {
            return fingerprint();
        };
        let browser = window.navigator().user_agent().unwrap_or_default();
        let storage = window.local_storage().ok().flatten();
        let kept = storage
            .as_ref()
            .and_then(|storage| storage.get_item(KEPT).ok()?)
            .and_then(|kept| {
                let (found, of) = kept.split_once(' ')?;
                (of == browser).then(|| found.to_owned())
            });
        kept.unwrap_or_else(|| {
            let found = fingerprint();
            if let Some(storage) = storage {
                let _ = storage.set_item(KEPT, &format!("{found} {browser}"));
            }
            found
        })
    }
}
