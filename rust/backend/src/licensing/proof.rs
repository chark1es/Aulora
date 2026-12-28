//! The licensing server's signed answer: an RS256 token about one key, one
//! installation and one question. The checks are those of 1.x.
use super::{BILLED, Verdict};
use aulora_api::licensing::LicenseState;
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use ring::signature::{RSA_PKCS1_2048_8192_SHA256, UnparsedPublicKey};
use serde_json::{Map, Value};

const AUDIENCE: &str = "aulora-license-validation";
/// An answer counts for an hour. The rest is for clocks that disagree.
const LONGEST_MS: i64 = 3_605_000;
const SKEW_MS: i64 = 5_000;

/// `rsaEncryption` without parameters, as every public key file has it.
const RSA: [u8; 15] = [
    0x30, 0x0d, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01, 0x05, 0x00,
];

/// What the question was. The answer must repeat it.
pub(super) struct Question<'a> {
    pub issuer: &'a str,
    pub key_hash: &'a str,
    pub instance: &'a str,
    pub nonce: &'a str,
}

/// One DER element with this tag, and what follows it.
fn element(tag: u8, der: &[u8]) -> Option<(&[u8], &[u8])> {
    let (found, rest) = der.split_first()?;
    let (first, rest) = rest.split_first()?;
    if *found != tag {
        return None;
    }
    let short = usize::from(*first);
    let (length, rest) = if short < 0x80 {
        (short, rest)
    } else {
        let (bytes, rest) = rest.split_at_checked(short - 0x80)?;
        if !(1..=3).contains(&bytes.len()) {
            return None;
        }
        let length = bytes.iter().fold(0, |sum, b| sum * 256 + usize::from(*b));
        (length, rest)
    };
    rest.split_at_checked(length)
}

/// The RSA key in a PEM file, in the form that `ring` takes. Line breaks may
/// be written as `\n`, because a variable has only one line.
pub(super) fn public_key(pem: &str) -> Option<Vec<u8>> {
    let pem = pem.replace("\\n", "\n");
    let (_, body) = pem.split_once("-----BEGIN PUBLIC KEY-----")?;
    let (body, _) = body.split_once("-----END PUBLIC KEY-----")?;
    let body: String = body.split_whitespace().collect();
    let der = STANDARD.decode(body).ok()?;
    let (info, after) = element(0x30, &der)?;
    let (bits, inner) = element(0x03, info.strip_prefix(&RSA)?)?;
    match bits.split_first()? {
        (0, key) if after.is_empty() && inner.is_empty() => Some(key.to_vec()),
        _ => None,
    }
}

fn decode(part: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(part).ok()
}

fn object(part: &str) -> Option<Map<String, Value>> {
    serde_json::from_slice(&decode(part)?).ok()
}

/// Checks the signature and every claim. `None` says only that the answer is
/// worth nothing.
pub(super) fn verify(
    token: &str,
    key: &[u8],
    question: &Question<'_>,
    now: i64,
) -> Option<Verdict> {
    let (message, signature) = token.rsplit_once('.')?;
    let (header, payload) = message.split_once('.')?;
    let header = object(header)?;
    // `crit` names an extension that must be understood, and isn't.
    if header.contains_key("crit") || header.get("alg")?.as_str()? != "RS256" {
        return None;
    }
    UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, key)
        .verify(message.as_bytes(), &decode(signature)?)
        .ok()?;
    let claims = object(payload)?;
    let text = |name: &str| claims.get(name).and_then(Value::as_str);
    let number = |name: &str| claims.get(name).and_then(Value::as_f64);

    let ours = match claims.get("aud")? {
        Value::Array(list) => list.iter().any(|name| name.as_str() == Some(AUDIENCE)),
        name => name.as_str() == Some(AUDIENCE),
    };
    let same = text("iss")? == question.issuer
        && text("sub")? == question.key_hash
        && text("instanceId")? == question.instance
        && text("nonce")? == question.nonce;
    let (expires, issued) = (number("exp")? * 1000.0, number("iat")? * 1000.0);
    let started = claims
        .get("nbf")
        .is_none_or(|at| at.as_f64().is_some_and(|at| at * 1000.0 <= now as f64));
    let timely = expires > now as f64
        && expires <= (now + LONGEST_MS) as f64
        && issued <= (now + SKEW_MS) as f64
        && started;
    if !(ours && same && timely) {
        return None;
    }
    let billed = match claims.get("billingModel") {
        None => false,
        Some(model) if model.as_str() == Some(BILLED) => true,
        Some(_) => return None,
    };
    let license_id = if billed {
        Some(text("licenseId").filter(|id| !id.is_empty())?.to_owned())
    } else {
        None
    };
    let reason = text("reason")?;
    let mut verdict = Verdict {
        state: LicenseState::Invalid,
        license_id,
        billing_model: billed.then(|| BILLED.to_owned()),
        tier: None,
        licensee: None,
        issued_at: None,
        expires_at: None,
        checked_at: now,
        valid_until: expires as i64,
        note: format!("License validation failed: {reason}. Contact the license administrator."),
        tags: Vec::new(),
        seats: 0,
    };
    if !claims.get("valid")?.as_bool()? {
        if reason == "expired" {
            verdict.state = LicenseState::Expired;
        }
        return Some(verdict);
    }
    let least = if billed { 0.0 } else { 1.0 };
    let seats = number("seats").filter(|seats| seats.fract() == 0.0 && *seats >= least)?;
    let (issued_at, expires_at) = (number("issuedAt")? as i64, number("expiresAt")? as i64);
    if reason != "active" || text("tier")? != "commercial" || expires_at <= now {
        return None;
    }
    let licensee = text("licensee")?;
    let tags = claims.get("tags")?.as_array()?;
    let tags: Option<Vec<String>> = tags
        .iter()
        .map(|tag| tag.as_str().map(str::to_owned))
        .collect();
    Some(Verdict {
        state: LicenseState::Active,
        tier: Some("commercial".into()),
        licensee: Some(licensee.into()),
        issued_at: Some(issued_at),
        expires_at: Some(expires_at),
        valid_until: verdict.valid_until.min(expires_at),
        note: format!(
            "Commercial subscription for {licensee}. Validated by the Aulora licensing server."
        ),
        tags: tags?,
        seats: seats as i64,
        ..verdict
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::support::authority;
    use serde_json::json;

    const NOW: i64 = 1_800_000_000_000;
    const ISSUER: &str = "https://licenses.example";

    fn question() -> Question<'static> {
        Question {
            issuer: ISSUER,
            key_hash: "hash",
            instance: "instance-1",
            nonce: "nonce-123",
        }
    }

    fn claims(changes: Value) -> Value {
        let mut claims = json!({
            "iss": ISSUER, "sub": "hash", "aud": AUDIENCE,
            "iat": NOW / 1000, "exp": NOW / 1000 + 3600,
            "instanceId": "instance-1", "nonce": "nonce-123",
            "valid": true, "reason": "active", "tier": "commercial", "licensee": "Acme",
            "issuedAt": NOW - 1000, "expiresAt": NOW + 86_400_000, "tags": ["nonprofit"],
            "seats": 10,
        });
        authority::change(&mut claims, &changes);
        claims
    }

    fn check(changes: Value) -> Option<Verdict> {
        let key = public_key(&authority::public_pem()).unwrap();
        verify(&authority::sign(&claims(changes)), &key, &question(), NOW)
    }

    #[test]
    fn the_built_in_key_can_be_read() {
        let key = public_key(super::super::PUBLIC_KEY).unwrap();
        // 3072 bits and the exponent 65537.
        assert!(key.len() > 384 && key.ends_with(&[2, 3, 1, 0, 1]));
        let one_line = super::super::PUBLIC_KEY.replace('\n', "\\n");
        assert_eq!(public_key(&one_line), Some(key));
        for bad in [
            "",
            "-----BEGIN PUBLIC KEY-----\nAAAA\n-----END PUBLIC KEY-----",
        ] {
            assert_eq!(public_key(bad), None);
        }
    }

    #[test]
    fn a_signed_subscription_is_accepted() {
        let verdict = check(json!({})).unwrap();
        assert_eq!(verdict.state, LicenseState::Active);
        assert_eq!(verdict.licensee.as_deref(), Some("Acme"));
        assert_eq!(
            (verdict.seats, verdict.tags),
            (10, vec!["nonprofit".into()])
        );
        assert_eq!(verdict.valid_until, NOW + 3_600_000);
        assert_eq!((verdict.license_id, verdict.billing_model), (None, None));
        // The paid term can end before the answer does.
        let soon = check(json!({"expiresAt": NOW + 5})).unwrap();
        assert_eq!(soon.valid_until, NOW + 5);
        let list = check(json!({"aud": ["other", AUDIENCE]}));
        assert!(list.is_some());
    }

    #[test]
    fn billing_by_activity_needs_a_license_id_and_allows_no_users() {
        let billed = json!({"seats": 0, "billingModel": BILLED, "licenseId": "license-1"});
        let verdict = check(billed).unwrap();
        assert_eq!(verdict.license_id.as_deref(), Some("license-1"));
        assert_eq!(verdict.billing_model.as_deref(), Some(BILLED));
        assert_eq!(verdict.seats, 0);
        for bad in [
            json!({"billingModel": "unknown"}),
            json!({"billingModel": BILLED}),
            json!({"billingModel": BILLED, "licenseId": ""}),
            json!({"seats": 0}),
        ] {
            assert_eq!(check(bad.clone()), None, "{bad}");
        }
    }

    #[test]
    fn an_answer_to_another_question_is_worth_nothing() {
        for bad in [
            json!({"sub": "other"}),
            json!({"instanceId": "other"}),
            json!({"nonce": "other"}),
            json!({"iss": "https://other.example"}),
            json!({"aud": "other"}),
            json!({"aud": null}),
        ] {
            assert_eq!(check(bad.clone()), None, "{bad}");
        }
    }

    #[test]
    fn times_and_claims_must_make_sense() {
        for bad in [
            json!({"exp": NOW / 1000}),
            json!({"exp": NOW / 1000 + 3606}),
            json!({"exp": null}),
            json!({"iat": NOW / 1000 + 6}),
            json!({"iat": null}),
            json!({"nbf": NOW / 1000 + 1}),
            json!({"nbf": "now"}),
            json!({"valid": null}),
            json!({"valid": "true"}),
            json!({"reason": null}),
            json!({"reason": "revoked"}),
            json!({"tier": "noncommercial"}),
            json!({"licensee": null}),
            json!({"seats": 1.5}),
            json!({"issuedAt": null}),
            // A license without an end.
            json!({"expiresAt": null}),
            json!({"expiresAt": NOW}),
            json!({"tags": null}),
            json!({"tags": [1]}),
        ] {
            assert_eq!(check(bad.clone()), None, "{bad}");
        }
    }

    #[test]
    fn a_signed_refusal_is_an_answer() {
        let refused = check(json!({"valid": false, "reason": "revoked"})).unwrap();
        assert_eq!(refused.state, LicenseState::Invalid);
        assert!(refused.note.contains("revoked"));
        assert_eq!((refused.tier, refused.seats), (None, 0));
        // The end of the paid term doesn't make the refusal itself out of date.
        let ended = json!({"valid": false, "reason": "expired", "expiresAt": NOW - 1});
        let ended = check(ended).unwrap();
        assert_eq!(ended.state, LicenseState::Expired);
        assert_eq!(ended.valid_until, NOW + 3_600_000);
    }

    #[test]
    fn a_forged_token_is_refused() {
        let key = public_key(&authority::public_pem()).unwrap();
        let token = authority::sign(&claims(json!({})));
        let check = |token: &str| verify(token, &key, &question(), NOW);
        assert!(check(&token).is_some());
        let (message, signature) = token.rsplit_once('.').unwrap();
        let other = authority::sign(&claims(json!({"licensee": "Other"})));
        let (_, foreign) = other.rsplit_once('.').unwrap();
        assert_eq!(check(&format!("{message}.{foreign}")), None);
        let (_, payload) = message.split_once('.').unwrap();
        for header in [
            r#"{"alg":"none"}"#,
            r#"{"alg":"HS256"}"#,
            r#"{"alg":"RS256","crit":["x"]}"#,
        ] {
            let header = URL_SAFE_NO_PAD.encode(header);
            assert_eq!(check(&format!("{header}.{payload}.{signature}")), None);
        }
        for bad in ["", "a.b", "a.b.c", &format!("{message}.")] {
            assert_eq!(check(bad), None, "{bad}");
        }
        let real = public_key(super::super::PUBLIC_KEY).unwrap();
        assert_eq!(verify(&token, &real, &question(), NOW), None);
    }
}
