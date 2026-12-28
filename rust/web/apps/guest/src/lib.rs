//! The account-free guest page, a separate program from the signed-in client.
//!
//! It shares the origin, so it keeps itself apart: no member cookie on its
//! requests, no local storage, no service worker, and nothing of the client's
//! views or data code linked in. Its lobby and calls arrive with the guest
//! package, which replaces [`Lobby`]'s text.
#![cfg_attr(not(target_family = "wasm"), allow(dead_code))]

/// The invitation from the link's fragment. Browsers never send a fragment,
/// so it stays out of server logs.
fn invitation(fragment: &str) -> Option<&str> {
    let token = fragment.strip_prefix('#')?;
    let valid = (16..=512).contains(&token.len())
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    valid.then_some(token)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lobby {
    BadLink,
    Unreachable,
    OldServer,
    NotYet,
}

impl Lobby {
    fn text(self) -> &'static str {
        match self {
            Self::BadLink => "This link is incomplete. Ask the host to send it again.",
            Self::Unreachable => "The server can't be reached. Reload to try again.",
            Self::OldServer => "This server runs Aulora 1.x. Ask its operator to upgrade to 2.0.",
            Self::NotYet => "Guest calls aren't available on this server yet.",
        }
    }
}

#[cfg(target_family = "wasm")]
mod page {
    use super::{Lobby, invitation};
    use aulora_web_client::{Gate, Http, check};
    use wasm_bindgen::{JsValue, prelude::*};

    #[wasm_bindgen(start)]
    pub fn start() {
        aulora_web_client::notice_crashes();
        wasm_bindgen_futures::spawn_local(async {
            let window = web_sys::window().expect("a page");
            let place = window.location();
            let token = place
                .hash()
                .ok()
                .and_then(|hash| invitation(&hash).map(str::to_owned));
            // Out of the address bar, the history and any screenshot.
            if let (Ok(history), Ok(path)) = (window.history(), place.pathname()) {
                let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(&path));
            }
            let lobby = if token.is_none() {
                Lobby::BadLink
            } else {
                match check(&Http::anonymous(), env!("CARGO_PKG_VERSION")).await {
                    Gate::OldServer => Lobby::OldServer,
                    Gate::Offline | Gate::Unknown => Lobby::Unreachable,
                    Gate::Open(_) | Gate::OldClient { .. } => Lobby::NotYet,
                }
            };
            show(&window, lobby);
        });
    }

    fn show(window: &web_sys::Window, lobby: Lobby) {
        let Some(document) = window.document() else {
            return;
        };
        let add = |parent: &web_sys::Element, tag: &str, text: &str| {
            let element = document.create_element(tag).ok()?;
            element.set_text_content(Some(text));
            parent.append_child(&element).ok()?;
            Some(element)
        };
        if let Some(body) = document.body()
            && let Some(main) = add(&body, "main", "")
        {
            main.set_class_name("starting");
            add(&main, "h1", "Join a call");
            if let Some(status) = add(&main, "p", lobby.text()) {
                let _ = status.set_attribute("role", "status");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_whole_link_has_an_invitation() {
        assert_eq!(
            invitation("#abcdefgh-1234_ijk.l"),
            Some("abcdefgh-1234_ijk.l")
        );
        let long = format!("#{}", "a".repeat(513));
        for bad in [
            "",
            "#",
            "#short",
            "abcdefghijklmnopq",
            "#abcdefgh<script>1234",
            &long,
        ] {
            assert_eq!(invitation(bad), None, "{bad}");
        }
    }

    #[test]
    fn every_lobby_state_has_its_own_words() {
        let all = [
            Lobby::BadLink,
            Lobby::Unreachable,
            Lobby::OldServer,
            Lobby::NotYet,
        ];
        for (i, a) in all.iter().enumerate() {
            assert!(all[i + 1..].iter().all(|b| a.text() != b.text()));
        }
    }
}
