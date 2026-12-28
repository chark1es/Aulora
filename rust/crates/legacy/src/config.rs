//! The public configuration in the two shapes that 1.x clients read.
use axum::http::Uri;
use serde_json::{Value, json};

/// Every 1.x client is older than this and must update.
pub const MIN_CLIENT_VERSION: &str = "2.0.0";
/// The 1.x discovery contract, not the application release.
const API_VERSION: u32 = 1;

/// Values the workspace already shows to signed-out visitors. Never put a
/// credential in any of them.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// The running server's version.
    pub version: String,
    pub name: String,
    pub icon_seed: String,
    pub description: String,
    pub logo_url: Option<String>,
    pub site_url: String,
    /// The Convex origin that 1.x advertised. New installs have none and use the site.
    pub legacy_origin: Option<String>,
    pub invite_only: bool,
    pub signup: bool,
    pub local_auth: bool,
    pub min_password_length: u8,
    pub providers: Vec<Provider>,
    pub encryption: Option<Encryption>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Provider {
    OAuth {
        id: String,
        display_name: String,
    },
    Oidc {
        id: String,
        display_name: String,
        issuer: String,
        discovery_url: String,
        client_id: String,
        scopes: Vec<String>,
    },
}

/// Describes how content is encrypted. It never holds key material.
#[derive(Clone, Debug, PartialEq)]
pub struct Encryption {
    pub algorithm: String,
    pub key_version: String,
    pub provider: String,
}

/// The setting that 1.x clients could not use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Invalid(pub &'static str);

impl std::fmt::Display for Invalid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid legacy setting: {}", self.0)
    }
}

impl std::error::Error for Invalid {}

/// Checked settings, ready to send.
#[derive(Debug)]
pub struct PublicConfig {
    discovery: Value,
    query: Value,
}

impl PublicConfig {
    pub fn new(settings: Settings) -> Result<Self, Invalid> {
        let version = text(&settings.version).ok_or(Invalid("version"))?;
        let site = origin(&settings.site_url).ok_or(Invalid("site_url"))?;
        let convex = match &settings.legacy_origin {
            Some(url) => origin(url).ok_or(Invalid("legacy_origin"))?,
            None => site.clone(),
        };
        // The strict 1.x parser rejects the whole document over one empty string,
        // so use the 1.x defaults and leave out what cannot be described.
        let name = text(&settings.name).unwrap_or("Aulora");
        let icon_seed = text(&settings.icon_seed).unwrap_or("aulora:server:default");
        let encryption = settings.encryption.as_ref().and_then(Encryption::json);
        let providers: Vec<_> = settings
            .providers
            .iter()
            .filter_map(Provider::json)
            .collect();

        let mut discovery = json!({
            "name": name,
            "version": version,
            "apiVersion": API_VERSION,
            "convexUrl": convex,
            "siteUrl": site,
            "iconSeed": icon_seed,
            "auth": {
                "local": {"enabled": settings.local_auth, "signup": settings.signup},
                "providers": providers,
            },
        });
        if let Some(encryption) = &encryption {
            discovery["encryption"] = encryption.clone();
        }
        let query = json!({
            "name": name,
            "setupRequired": false,
            "iconSeed": icon_seed,
            "description": settings.description,
            "logoUrl": settings.logo_url,
            "inviteOnly": settings.invite_only,
            "signupEnabled": settings.signup,
            "version": version,
            "apiVersion": API_VERSION,
            "clientVersion": {
                "minClientVersion": MIN_CLIENT_VERSION,
                "recommendedClientVersion": null,
            },
            "convexUrl": convex,
            "siteUrl": site,
            "pushRelay": {"serverId": site},
            "auth": {
                "local": {
                    "enabled": settings.local_auth,
                    "signup": settings.signup,
                    "minPasswordLength": settings.min_password_length,
                },
                "providers": providers,
            },
            "encryption": encryption,
            // 1.x reads a missing `features` as an outdated server. Everything
            // below is off because nothing behind it can be reached from 1.x.
            // Call relays stay empty, since 1.x published their credentials here.
            "features": {
                "disableNewCallTransport": false,
                "disablePipVideo": false,
                "disableAutoDegrade": false,
            },
            "capabilities": {
                "mentionMarkers": false,
                "threadInboxPaging": false,
                "workspaceUnread": false,
            },
            "webPush": null,
            "voice": {
                "enabled": false,
                "videoEnabled": false,
                "screenShareEnabled": false,
                "maxParticipants": 10,
                "iceServers": [],
            },
            "uploads": {"maxBytes": 0},
            "addons": {
                "kanban": false,
                "notes": false,
                "transcription": false,
                "guestCalls": false,
                "scheduledCalls": false,
            },
        });
        Ok(Self { discovery, query })
    }

    /// `/.well-known/aulora.json`, with exactly the keys the 1.x parser allows.
    pub(crate) fn discovery(&self) -> &Value {
        &self.discovery
    }

    /// The result of `server:publicConfig`.
    pub(crate) fn query(&self) -> &Value {
        &self.query
    }
}

impl Provider {
    fn json(&self) -> Option<Value> {
        Some(match self {
            Self::OAuth { id, display_name } => json!({
                "id": text(id)?,
                "type": "oauth",
                "displayName": text(display_name)?,
            }),
            Self::Oidc {
                id,
                display_name,
                issuer,
                discovery_url,
                client_id,
                scopes,
            } => json!({
                "id": text(id)?,
                "type": "oidc",
                "displayName": text(display_name)?,
                "issuer": text(issuer)?,
                "discoveryUrl": text(discovery_url)?,
                "clientId": text(client_id)?,
                "scopes": scopes,
            }),
        })
    }
}

impl Encryption {
    fn json(&self) -> Option<Value> {
        Some(json!({
            "mode": "server",
            "algorithm": text(&self.algorithm)?,
            "keyVersion": text(&self.key_version)?,
            "provider": text(&self.provider)?,
        }))
    }
}

fn text(value: &str) -> Option<&str> {
    Some(value.trim()).filter(|value| !value.is_empty())
}

/// Clients append `/api/<version>/sync` to this, so it must be a bare origin.
fn origin(value: &str) -> Option<String> {
    let value = value.trim().trim_end_matches('/');
    let uri: Uri = value.parse().ok()?;
    let scheme = uri
        .scheme_str()
        .filter(|scheme| matches!(*scheme, "http" | "https"))?;
    let authority = uri
        .authority()
        .filter(|authority| !authority.host().is_empty() && !authority.as_str().contains('@'))?;
    (uri.path() == "/" && !value.contains(['?', '#'])).then(|| format!("{scheme}://{authority}"))
}
