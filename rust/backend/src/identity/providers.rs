//! What is particular to each sign-in provider.
use super::{
    accounts::Identity,
    oidc::{Claims, Metadata, Problem, json},
    settings::ProviderConfig,
};
use crate::{Request, State, mail, outbound::https_url};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;
use url::{Url, form_urlencoded};

/// One way there and back.
pub(super) struct Trip<'a> {
    pub redirect: &'a str,
    pub state: &'a str,
    pub nonce: &'a str,
    /// The PKCE verifier. Only its digest leaves with the browser.
    pub verifier: &'a str,
}

/// What the browser brought back.
pub(super) struct Return<'a> {
    pub code: &'a str,
    /// RFC 9207, against providers that pass one's code to another.
    pub issuer: Option<&'a str>,
    pub name: Option<&'a str>,
}

const GITHUB_AUTHORIZE: &str = "https://github.com/login/oauth/authorize";
const GITHUB_TOKEN: &str = "https://github.com/login/oauth/access_token";
const GITHUB_API: &str = "https://api.github.com";

fn form(pairs: &[(&str, &str)]) -> String {
    form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish()
}

/// The provider's page to send the browser to.
pub(super) async fn authorize(
    state: &State,
    config: &ProviderConfig,
    trip: &Trip<'_>,
    challenge: &str,
) -> Result<Url, Problem> {
    let page = match config.discovery {
        Some(_) => {
            let metadata = state.providers().metadata(state, config).await?;
            metadata.authorization_endpoint.clone()
        }
        None => GITHUB_AUTHORIZE.into(),
    };
    let mut page = https_url(&page).ok_or(Problem::Unavailable)?;
    {
        let mut query = page.query_pairs_mut();
        query
            .append_pair("response_type", "code")
            .append_pair("client_id", &config.client_id)
            .append_pair("redirect_uri", trip.redirect)
            .append_pair("scope", &config.scopes)
            .append_pair("state", trip.state)
            .append_pair("code_challenge", challenge)
            .append_pair("code_challenge_method", "S256");
        if config.discovery.is_some() {
            query.append_pair("nonce", trip.nonce);
        }
        if config.id == "apple" {
            // Apple insists on it when it shares a name or address.
            query.append_pair("response_mode", "form_post");
        }
    }
    Ok(page)
}

/// Exchanges the code and finds out who came back.
pub(super) async fn identify(
    state: &State,
    config: &ProviderConfig,
    trip: &Trip<'_>,
    back: &Return<'_>,
) -> Result<Identity, Problem> {
    if config.discovery.is_none() {
        return github(state, config, trip, back).await;
    }
    let cache = state.providers();
    let metadata = cache.metadata(state, config).await?;
    let promised = metadata.authorization_response_iss_parameter_supported;
    let mixed_up = match back.issuer {
        Some(issuer) => !metadata.issuer.contains('{') && issuer != metadata.issuer,
        None => promised,
    };
    if mixed_up {
        return Err(Problem::Untrusted);
    }
    let tokens = json(state, token_request(config, &metadata, trip, back.code)).await?;
    let token = tokens["id_token"].as_str().ok_or(Problem::Unavailable)?;
    let mut claims = cache
        .id_token(state, config, &metadata, token, trip.nonce)
        .await?;
    let incomplete = !claims.contains_key("email")
        || config
            .group_claim
            .as_ref()
            .is_some_and(|claim| !claims.contains_key(claim));
    if incomplete && let Some(url) = &metadata.userinfo_endpoint {
        let access = tokens["access_token"].as_str().unwrap_or_default();
        let request = Request::get(url).header("authorization", format!("Bearer {access}"));
        add_user_info(&mut claims, json(state, request).await?)?;
    }
    Ok(from_claims(config, &claims, back.name))
}

fn token_request(
    config: &ProviderConfig,
    metadata: &Metadata,
    trip: &Trip<'_>,
    code: &str,
) -> Request {
    let mut pairs = vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", trip.redirect),
        ("code_verifier", trip.verifier),
        ("client_id", config.client_id.as_str()),
    ];
    // 1.x always sent the secret in the form, so that stays the first choice.
    let methods = &metadata.token_endpoint_auth_methods_supported;
    let supports = |name: &str| methods.iter().any(|method| method == name);
    let basic = supports("client_secret_basic") && !supports("client_secret_post");
    if !basic {
        pairs.push(("client_secret", config.client_secret.as_str()));
    }
    let request = Request::post(
        &metadata.token_endpoint,
        "application/x-www-form-urlencoded",
        form(&pairs),
    );
    if !basic {
        return request;
    }
    let part = |text: &str| form_urlencoded::byte_serialize(text.as_bytes()).collect::<String>();
    let pair = format!(
        "{}:{}",
        part(&config.client_id),
        part(&config.client_secret)
    );
    request.header("authorization", format!("Basic {}", STANDARD.encode(pair)))
}

/// Adds what the ID token left out. It must be about the same person, and an
/// address always comes with its own proof.
fn add_user_info(claims: &mut Claims, info: Value) -> Result<(), Problem> {
    let Value::Object(info) = info else {
        return Err(Problem::Unavailable);
    };
    if info.get("sub") != claims.get("sub") {
        return Err(Problem::Untrusted);
    }
    if !claims.contains_key("email") {
        claims.remove("email_verified");
    }
    let had_email = claims.contains_key("email");
    for (name, value) in info {
        if had_email && name == "email_verified" {
            continue;
        }
        claims.entry(name).or_insert(value);
    }
    Ok(())
}

/// Apple writes some booleans as text.
fn yes(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(yes)) => *yes,
        Some(Value::String(text)) => text == "true",
        _ => false,
    }
}

fn from_claims(config: &ProviderConfig, claims: &Claims, name: Option<&str>) -> Identity {
    let text = |key: &str| claims.get(key).and_then(Value::as_str);
    let email = text("email").and_then(|raw| mail::address(raw).ok());
    let mut email_verified = yes(claims.get("email_verified"));
    if config.id == "microsoft" {
        // Any tenant can write any address into its own accounts, so the plain
        // claim proves nothing. These say that the domain's owner confirmed it.
        let listed = ["verified_primary_email", "verified_secondary_email"]
            .iter()
            .filter_map(|key| claims.get(*key)?.as_array())
            .flatten()
            .filter_map(|raw| mail::address(raw.as_str()?).ok())
            .any(|address| Some(address) == email);
        let owner = claims.get("xms_edov");
        email_verified = email_verified
            || listed
            || yes(owner)
            || owner.is_some_and(|value| value == "1" || value == 1);
    }
    let groups = config
        .group_claim
        .as_ref()
        .and_then(|claim| claims.get(claim))
        .map(group_names)
        .unwrap_or_default();
    Identity {
        provider: config.id.into(),
        issuer: config.issuer.clone(),
        subject: text("sub").unwrap_or_default().into(),
        email_verified: email.is_some() && (email_verified || config.trust_email),
        email,
        name: text("name").or(name).map(str::to_owned),
        groups,
    }
}

/// A list of names, or one text with spaces or commas between them.
fn group_names(value: &Value) -> Vec<String> {
    let names: Vec<&str> = match value {
        Value::Array(names) => names.iter().filter_map(Value::as_str).collect(),
        Value::String(names) => names.split([',', ' ']).collect(),
        _ => vec![],
    };
    names
        .into_iter()
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .collect()
}

async fn github(
    state: &State,
    config: &ProviderConfig,
    trip: &Trip<'_>,
    back: &Return<'_>,
) -> Result<Identity, Problem> {
    let body = form(&[
        ("client_id", config.client_id.as_str()),
        ("client_secret", config.client_secret.as_str()),
        ("code", back.code),
        ("redirect_uri", trip.redirect),
        ("code_verifier", trip.verifier),
    ]);
    let request = Request::post(GITHUB_TOKEN, "application/x-www-form-urlencoded", body);
    // GitHub reports a bad code with status 200 and no token.
    let tokens = json(state, request).await?;
    let token = tokens["access_token"].as_str().ok_or(Problem::Untrusted)?;
    let get = |path: &str| {
        let request = Request::get(format!("{GITHUB_API}{path}"))
            .header("authorization", format!("Bearer {token}"))
            .header("user-agent", "Aulora");
        json(state, request)
    };
    let user = get("/user").await?;
    let subject = user["id"].as_u64().ok_or(Problem::Unavailable)?;
    let emails = get("/user/emails").await?;
    let primary = emails
        .as_array()
        .ok_or(Problem::Unavailable)?
        .iter()
        .find(|email| email["primary"] == true);
    let email = primary
        .and_then(|email| email["email"].as_str())
        .and_then(|raw| mail::address(raw).ok());
    let name = user["name"].as_str().or(user["login"].as_str());
    Ok(Identity {
        provider: config.id.into(),
        issuer: config.issuer.clone(),
        subject: subject.to_string(),
        email_verified: email.is_some() && primary.is_some_and(|email| email["verified"] == true),
        email,
        name: name.map(str::to_owned),
        groups: vec![],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn config(id: &'static str) -> ProviderConfig {
        ProviderConfig {
            id,
            name: id.into(),
            issuer: "https://idp.example".into(),
            discovery: Some("https://idp.example/d".into()),
            client_id: "client".into(),
            client_secret: "secret".into(),
            scopes: "openid".into(),
            trust_email: false,
            group_claim: Some("groups".into()),
        }
    }

    fn identity(id: &'static str, claims: Value) -> Identity {
        from_claims(&config(id), claims.as_object().unwrap(), Some("Given"))
    }

    #[test]
    fn only_a_stated_proof_makes_an_address_verified() {
        let with = |id, extra: Value| {
            let mut claims = json!({"sub": "1", "email": "Mira@Example.com"});
            claims
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            identity(id, claims).email_verified
        };
        assert!(with("google", json!({"email_verified": true})));
        assert!(with("apple", json!({"email_verified": "true"})));
        for claims in [
            json!({}),
            json!({"email_verified": false}),
            json!({"email_verified": "false"}),
            json!({"email_verified": 1}),
        ] {
            assert!(!with("oidc", claims));
        }
        // Any Microsoft tenant can claim any address.
        assert!(!with(
            "microsoft",
            json!({"preferred_username": "mira@example.com"})
        ));
        assert!(with("microsoft", json!({"xms_edov": true})));
        assert!(with("microsoft", json!({"xms_edov": "1"})));
        assert!(!with("microsoft", json!({"xms_edov": "0"})));
        assert!(with(
            "microsoft",
            json!({"verified_primary_email": ["mira@example.com"]})
        ));
        assert!(!with(
            "microsoft",
            json!({"verified_primary_email": ["theo@example.com"]})
        ));
        assert!(!with("google", json!({"xms_edov": true})));
        // An address that isn't one proves nothing either.
        let broken = json!({"sub": "1", "email": "x\r\ny", "email_verified": true});
        let broken = identity("google", broken);
        assert_eq!((broken.email, broken.email_verified), (None, false));
    }

    #[test]
    fn names_and_groups_are_read() {
        let one = json!({"sub": "1", "groups": ["a", " b ", 3, ""], "name": "Mira"});
        let one = identity("oidc", one);
        assert_eq!(
            (one.groups, one.name),
            (vec!["a".into(), "b".into()], Some("Mira".into()))
        );
        let two = identity("oidc", json!({"sub": "1", "groups": "a, b c"}));
        assert_eq!(two.groups, ["a", "b", "c"]);
        assert_eq!(two.name.as_deref(), Some("Given"));
        assert!(identity("oidc", json!({"sub": "1"})).groups.is_empty());
    }

    #[test]
    fn user_info_must_be_about_the_same_person() {
        let claims = |value: Value| value.as_object().unwrap().clone();
        let mut token = claims(json!({"sub": "1", "email_verified": true}));
        let info = json!({"sub": "1", "email": "a@b.example", "groups": ["x"]});
        add_user_info(&mut token, info).unwrap();
        assert_eq!(token["email"], "a@b.example");
        // The proof belonged to no address, so it isn't kept for this one.
        assert!(!token.contains_key("email_verified"));
        let mut token = claims(json!({"sub": "1", "email": "a@b.example"}));
        let info = json!({"sub": "1", "email": "c@d.example", "email_verified": true});
        add_user_info(&mut token, info).unwrap();
        assert_eq!(token["email"], "a@b.example");
        assert!(!token.contains_key("email_verified"));
        for info in [json!({"sub": "2"}), json!({}), json!([])] {
            assert!(add_user_info(&mut token, info).is_err());
        }
    }

    #[test]
    fn the_secret_goes_where_the_provider_wants_it() {
        let trip = Trip {
            redirect: "https://team.example/cb",
            state: "s",
            nonce: "n",
            verifier: "v",
        };
        let request = |methods: &[&str]| {
            let metadata: Metadata = serde_json::from_value(json!({
                "issuer": "https://idp.example", "authorization_endpoint": "https://idp.example/a",
                "token_endpoint": "https://idp.example/t", "jwks_uri": "https://idp.example/k",
                "token_endpoint_auth_methods_supported": methods,
            }))
            .unwrap();
            let request = token_request(&config("oidc"), &metadata, &trip, "code");
            let body = String::from_utf8(request.body).unwrap();
            let header = request
                .headers
                .iter()
                .any(|(name, _)| *name == "authorization");
            (body.contains("client_secret=secret"), header)
        };
        assert_eq!(request(&[]), (true, false));
        let both = ["client_secret_basic", "client_secret_post"];
        assert_eq!(request(&both), (true, false));
        assert_eq!(request(&["client_secret_basic"]), (false, true));
    }
}
