//! Addresses with `aulora:` that open the app. Any app and any page can open one, so it only
//! fills in a field. The person sees what it says, and goes on by themselves.
use aulora_api::access::normalize_code;
use aulora_api_client::Origin;

/// Longer than any that means something.
const LONGEST: usize = 2_000;
/// The longest code has 48 characters.
const LONGEST_CODE: usize = 100;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Link {
    /// `aulora://connect?server=…`, with the address as this app writes it.
    Connect(Origin),
    /// `aulora://invite/<code>`. It doesn't say which server it is for.
    Invite(String),
}

/// Nothing for whatever means nothing here.
pub(crate) fn parse(address: &str) -> Option<Link> {
    let (scheme, rest) = address.trim().split_once("://")?;
    if !scheme.eq_ignore_ascii_case("aulora") || address.len() > LONGEST {
        return None;
    }
    let rest = rest.split('#').next()?;
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let path = path.trim_matches('/');
    if path.eq_ignore_ascii_case("connect") {
        let mut pairs = query.split('&').filter_map(|pair| pair.split_once('='));
        let (_, server) = pairs.find(|(name, _)| *name == "server")?;
        return Origin::parse(&decode(server)?).ok().map(Link::Connect);
    }
    let (first, code) = path.split_once('/')?;
    if !first.eq_ignore_ascii_case("invite") {
        return None;
    }
    let code = normalize_code(&decode(code)?);
    let is_code = (1..=LONGEST_CODE).contains(&code.len())
        && code.bytes().all(|byte| byte.is_ascii_alphanumeric());
    is_code.then_some(Link::Invite(code))
}

/// Without `%` and two digits. Nothing if it can't be that.
fn decode(text: &str) -> Option<String> {
    let mut bytes = vec![];
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let mut digit = || char::from(rest.next()?).to_digit(16);
        let (high, low) = (digit()?, digit()?);
        bytes.push(u8::try_from(high * 16 + low).ok()?);
    }
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_says_a_server_or_an_invite_and_nothing_else() {
        let connect = |address: &str| match parse(address) {
            Some(Link::Connect(origin)) => origin.as_str().to_owned(),
            other => panic!("{address}: {other:?}"),
        };
        let server = "https://chat.example.org";
        assert_eq!(connect("aulora://connect?server=chat.example.org"), server);
        let whole = "AULORA://connect/?from=mail&server=https%3A%2F%2Fchat.example.org#x";
        assert_eq!(connect(whole), server);
        for (address, code) in [
            ("aulora://invite/abcd-efgh", "ABCDEFGH"),
            ("aulora://invite/ABCD%2DEFGH/?x=1", "ABCDEFGH"),
        ] {
            assert_eq!(parse(address), Some(Link::Invite(code.into())), "{address}");
        }
        for nothing in [
            "",
            "aulora://",
            "aulora://invite",
            "aulora://invite/",
            "aulora://invite/%zz",
            "aulora://invite/a b<script>",
            "aulora://connect",
            "aulora://connect?server=",
            "aulora://connect?server=javascript%3Aalert(1)",
            "aulora://auth/callback?code=x&tx=y",
            "https://chat.example.org/invite/abcd",
            "mailto:mira@example.org",
        ] {
            assert_eq!(parse(nothing), None, "{nothing}");
        }
        assert_eq!(parse(&format!("aulora://invite/{}", "a".repeat(101))), None);
    }
}
