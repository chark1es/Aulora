//! Which addresses a client opens. An opener of a system takes far more than web pages: a file, a
//! program on another computer, or a scheme that some installed program listens to. So whatever comes
//! from a server or from another person passes one of these before anything opens it.
use crate::Origin;
use url::Url;

/// What a client says if its server names something else than a page.
pub const NOT_A_PAGE: &str =
    "Aulora didn’t open this, because the address isn’t that of a web page.";

/// `Url` drops line breaks and turns `\` into `/`, and Windows puts the text into a command.
fn is_odd(c: char) -> bool {
    c.is_control() || c.is_whitespace() || matches!(c, '\\' | '"')
}

/// Whether it is written like the address of a web page, and every opener reads the same in it.
/// Whether there can be such a page is a question for whatever takes addresses apart: here that is
/// [`is_page`], and the browser client asks its browser.
pub fn is_written_as_page(address: &str) -> bool {
    let Some((scheme, rest)) = address.split_once("://") else {
        return false;
    };
    let is_web = ["https", "http"]
        .iter()
        .any(|web| scheme.eq_ignore_ascii_case(web));
    is_web && rest.starts_with(|c: char| c != '/') && !address.contains(is_odd)
}

fn page(address: &str) -> Option<Url> {
    if !is_written_as_page(address) {
        return None;
    }
    Url::parse(address).ok().filter(|url| url.host().is_some())
}

/// Whether it is a web page.
pub fn is_page(address: &str) -> bool {
    page(address).is_some()
}

/// Whether it is something that a link may lead to: a web page or, as in a document, a mail to
/// somebody. The last gate in front of the opener of a phone.
pub fn is_link(address: &str) -> bool {
    let mail = address
        .split_once(':')
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("mailto"));
    is_page(address) || mail.is_some_and(|(_, to)| !to.is_empty() && !address.contains(is_odd))
}

/// The address, if it is a web page.
pub fn page_of(address: String) -> Option<String> {
    is_page(&address).then_some(address)
}

/// Whether a server may send a person there to connect an account: over `https`, or to itself.
pub fn may_lead(origin: &Origin, address: &str) -> bool {
    page(address).is_some_and(|url| {
        url.scheme() == "https" || url.origin().ascii_serialization() == origin.as_str()
    })
}

/// Whether it leads into an app that makes codes for signing in, and nowhere else.
pub fn is_authenticator(address: &str) -> bool {
    let scheme = address.split_once("://").map(|(scheme, _)| scheme);
    scheme.is_some_and(|scheme| scheme.eq_ignore_ascii_case("otpauth")) && !address.contains(is_odd)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What starts a program, leads into another app, or is read in two ways.
    const BAD: [&str; 22] = [
        "",
        "example.com",
        "file:///etc/passwd",
        "file://host/share/a.exe",
        r"\\host\share\a.exe",
        "//host/share/a.exe",
        r"C:\Windows\System32\calc.exe",
        "javascript:alert(1)",
        "data:text/html,x",
        "tel:+491234",
        "mailto:a@example.com",
        "shortcuts://run-shortcut?name=x",
        "ms-msdt:/id",
        "aulora://open/x",
        "https:",
        "https:/example.com",
        "https:example.com",
        "https:///example.com",
        r"https:\\host\share",
        "https://example.com/\" --flag",
        " https://example.com",
        "java\nscript://example.com",
    ];

    #[test]
    fn only_web_pages_are_opened() {
        for good in [
            "https://github.com/ridgeline/maps/pull/7#issuecomment-1",
            "HTTPS://example.com",
            "http://example.com/a?b=c%20d",
            "http://[::1]:8080/x",
            "https://bücher.example/ä",
        ] {
            assert!(is_page(good), "{good}");
            assert!(is_written_as_page(good), "{good}");
            assert_eq!(page_of(good.into()).as_deref(), Some(good));
        }
        for bad in BAD {
            assert!(!is_page(bad), "{bad:?}");
            assert!(!is_written_as_page(bad), "{bad:?}");
            assert_eq!(page_of(bad.into()), None);
            assert_eq!(is_link(bad), bad.starts_with("mailto:"), "{bad:?}");
        }
        // Written like one, and still none.
        for bad in ["https://?a", "https://example.com:99999", "https://[::1"] {
            assert!(is_written_as_page(bad) && !is_page(bad), "{bad}");
        }
        assert!(!is_link("mailto:") && !is_link("mailto:a@example.com\" --flag"));
    }

    #[test]
    fn a_server_leads_to_encrypted_pages_or_to_itself() {
        let local = Origin::parse("http://localhost:3000").unwrap();
        assert!(may_lead(
            &local,
            "http://localhost:3000/v2/connections/go?k=1"
        ));
        assert!(may_lead(
            &local,
            "https://github.com/login/oauth/authorize?x=1"
        ));
        for bad in [
            "http://localhost:3001/v2/connections/go",
            "http://github.com/login",
            "http://localhost:3000@example.com/",
        ] {
            assert!(!may_lead(&local, bad), "{bad}");
        }
        for bad in BAD {
            assert!(!may_lead(&local, bad), "{bad:?}");
        }
    }

    #[test]
    fn an_authenticator_is_no_way_to_another_app() {
        assert!(is_authenticator(
            "otpauth://totp/Aulora:mira?secret=ABCD&issuer=Aulora"
        ));
        for bad in BAD {
            assert!(!is_authenticator(bad), "{bad:?}");
        }
        assert!(
            !is_authenticator("otpauth://totp/a b") && !is_authenticator("https://otpauth://x")
        );
    }
}
