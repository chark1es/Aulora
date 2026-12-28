//! Synthetic settings shared by the tests and the server that real clients run against.
use aulora_legacy::{Encryption, Provider, PublicConfig, Settings};
use std::sync::Arc;

pub fn settings(name: &str) -> Settings {
    Settings {
        version: "2.0.0".into(),
        name: name.into(),
        icon_seed: "aulora:server:synthetic".into(),
        description: "Synthetic workspace".into(),
        logo_url: None,
        // 1.x replaces a loopback address with the one it connected to.
        site_url: "http://localhost".into(),
        legacy_origin: None,
        invite_only: true,
        signup: false,
        local_auth: true,
        min_password_length: 12,
        providers: vec![
            Provider::OAuth {
                id: "github".into(),
                display_name: "GitHub".into(),
            },
            Provider::Oidc {
                id: "synthetic".into(),
                display_name: "Synthetic ID".into(),
                issuer: "https://id.example.test".into(),
                discovery_url: "https://id.example.test/.well-known/openid-configuration".into(),
                client_id: "synthetic-client".into(),
                scopes: vec!["openid".into(), "email".into()],
            },
        ],
        encryption: Some(Encryption {
            algorithm: "AES-256-GCM".into(),
            key_version: "1".into(),
            provider: "local".into(),
        }),
    }
}

pub fn config(name: &str) -> Arc<PublicConfig> {
    Arc::new(PublicConfig::new(settings(name)).unwrap())
}
