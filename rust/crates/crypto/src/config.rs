//! Reads key configuration from the variables that 1.x used.
use crate::{
    AwsCredentials, AwsKms, Error, GcpKms, HttpClient, HttpProxy, KeyProvider, Local, ProviderKind,
    Remote, RootKey, Secret, VaultTransit, encoding, key::VersionKey,
};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc, time::SystemTime};
use url::Url;
use zeroize::Zeroizing;

/// Keys of retired versions: a JSON object from version to the variables that
/// differ from the current ones. An empty value unsets a variable.
const RETIRED: &str = "AULORA_RETIRED_KEYS";

/// A configuration mistake. Names the version and variable, never the value.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    #[error("key version {version:?} needs {name}")]
    Missing { version: String, name: &'static str },
    #[error("key version {version:?} has an invalid {name}")]
    Invalid { version: String, name: &'static str },
    #[error("AULORA_RETIRED_KEYS must be a JSON object of objects with text values")]
    Retired,
}

#[derive(Clone)]
struct Source {
    kek_id: String,
    provider: Arc<dyn KeyProvider>,
}

/// The configured key source of each version.
#[derive(Clone)]
pub struct Providers {
    current: String,
    sources: BTreeMap<String, Source>,
}

impl Providers {
    pub fn new(
        version: impl Into<String>,
        kek_id: impl Into<String>,
        provider: Arc<dyn KeyProvider>,
    ) -> Self {
        let current = version.into();
        Self {
            sources: BTreeMap::new(),
            current: current.clone(),
        }
        .with_version(current, kek_id, provider)
    }

    /// Adds the key source of a historical version.
    #[must_use]
    pub fn with_version(
        mut self,
        version: impl Into<String>,
        kek_id: impl Into<String>,
        provider: Arc<dyn KeyProvider>,
    ) -> Self {
        let kek_id = kek_id.into();
        self.sources
            .insert(version.into(), Source { kek_id, provider });
        self
    }

    /// Reads the 1.x variables, plus `AULORA_RETIRED_KEYS` and the AWS
    /// credentials that 1.x never supported. `env` looks up one variable.
    pub fn from_env(
        env: &dyn Fn(&str) -> Option<String>,
        remote: &Remote,
    ) -> Result<Self, ConfigError> {
        let current = read(env, "AULORA_ENCRYPTION_KEY_VERSION").unwrap_or_else(|| "1".into());
        let (kek_id, provider) = source(&Env {
            version: &current,
            get: env,
            remote,
        })?;
        let mut providers = Self::new(current, kek_id, provider);
        let Some(retired) = read(env, RETIRED) else {
            return Ok(providers);
        };
        let retired: BTreeMap<String, Value> =
            serde_json::from_str(&retired).map_err(|_| ConfigError::Retired)?;
        for (version, changes) in retired {
            let changes: BTreeMap<String, String> =
                serde_json::from_value(changes).map_err(|_| ConfigError::Retired)?;
            if version == providers.current {
                return Err(ConfigError::Retired);
            }
            let (kek_id, provider) = source(&Env {
                version: &version,
                get: &|name| changes.get(name).cloned().or_else(|| env(name)),
                remote,
            })?;
            providers = providers.with_version(version, kek_id, provider);
        }
        Ok(providers)
    }

    /// The version that the deployment is configured to seal with. It takes
    /// effect once [`crate::rotate`] has activated it.
    pub fn current_version(&self) -> &str {
        &self.current
    }

    pub(crate) fn describe(&self, version: &str) -> Option<(ProviderKind, &str)> {
        let source = self.source(version)?;
        Some((source.provider.kind(), &source.kek_id))
    }

    /// 1.x derived every version of a local key from the same root, so an
    /// unlisted version uses the current local key. A remote key was unwrapped
    /// for one version only, so an unlisted one is reported as missing.
    fn source(&self, version: &str) -> Option<&Source> {
        self.sources.get(version).or_else(|| {
            self.sources
                .get(&self.current)
                .filter(|source| source.provider.kind() == ProviderKind::Local)
        })
    }

    pub(crate) async fn unwrap(&self, version: &str) -> Result<VersionKey, Error> {
        let source = self
            .source(version)
            .ok_or_else(|| Error::NotConfigured(version.to_owned()))?;
        let root = source
            .provider
            .unwrap_root()
            .await
            .map_err(|cause| Error::KeyUnavailable {
                version: version.to_owned(),
                cause,
            })?;
        Ok(VersionKey::new(version.to_owned(), root))
    }
}

fn read(env: &dyn Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    env(name)
        .map(|value| encoding::trim(&value).to_owned())
        .filter(|value| !value.is_empty())
}

struct Env<'a> {
    version: &'a str,
    get: &'a dyn Fn(&str) -> Option<String>,
    remote: &'a Remote,
}

impl Env<'_> {
    fn read(&self, name: &str) -> Option<String> {
        read(self.get, name)
    }

    fn need(&self, name: &'static str) -> Result<String, ConfigError> {
        self.read(name).ok_or_else(|| ConfigError::Missing {
            version: self.version.to_owned(),
            name,
        })
    }

    fn invalid(&self, name: &'static str) -> ConfigError {
        ConfigError::Invalid {
            version: self.version.to_owned(),
            name,
        }
    }

    fn url(&self, name: &'static str, text: &str, https: bool) -> Result<Url, ConfigError> {
        Url::parse(text)
            .ok()
            .filter(|url| url.scheme() == "https" || (!https && url.scheme() == "http"))
            .ok_or_else(|| self.invalid(name))
    }
}

type Configured = (String, Arc<dyn KeyProvider>);

fn source(env: &Env<'_>) -> Result<Configured, ConfigError> {
    // A dot would split the text envelope into too many parts.
    if env.version.is_empty() || env.version.contains('.') {
        return Err(env.invalid("AULORA_ENCRYPTION_KEY_VERSION"));
    }
    let kek_id = env
        .read("AULORA_EKM_KEY_ID")
        .unwrap_or_else(|| "aulora-kek".into());
    // 1.x treated an unknown provider as local and so changed keys silently.
    let kind = match env.read("AULORA_EKM_PROVIDER") {
        None => ProviderKind::Local,
        Some(name) => {
            ProviderKind::parse(&name).ok_or_else(|| env.invalid("AULORA_EKM_PROVIDER"))?
        }
    };
    let provider: Arc<dyn KeyProvider> = match kind {
        ProviderKind::Local => Arc::new(local(env)?),
        ProviderKind::Vault => Arc::new(vault(env, &kek_id)?),
        ProviderKind::Http => Arc::new(proxy(env, &kek_id)?),
        ProviderKind::GcpKms => Arc::new(gcp(env)?),
        ProviderKind::AwsKms => Arc::new(aws(env)?),
    };
    Ok((kek_id, provider))
}

fn local(env: &Env<'_>) -> Result<Local, ConfigError> {
    let root = if let Some(key) = env.read("AULORA_ENCRYPTION_KEY").map(Zeroizing::new) {
        // Never falls through to the instance secret when the key is bad.
        RootKey::from_encryption_key(&key).ok_or_else(|| env.invalid("AULORA_ENCRYPTION_KEY"))?
    } else {
        env.read("INSTANCE_SECRET")
            .map(Zeroizing::new)
            .and_then(|secret| RootKey::from_instance_secret(&secret))
            .ok_or_else(|| ConfigError::Missing {
                version: env.version.to_owned(),
                name: "AULORA_ENCRYPTION_KEY or INSTANCE_SECRET",
            })?
    };
    Ok(Local::new(root))
}

fn vault(env: &Env<'_>, kek_id: &str) -> Result<VaultTransit, ConfigError> {
    let address = env.need("VAULT_ADDR")?;
    let base = address.trim_end_matches('/');
    let mount = env
        .read("VAULT_TRANSIT_MOUNT")
        .unwrap_or_else(|| "transit".into());
    Ok(VaultTransit {
        remote: env.remote.clone(),
        url: env.url(
            "VAULT_ADDR",
            &format!("{base}/v1/{mount}/decrypt/{kek_id}"),
            false,
        )?,
        token: env.need("VAULT_TOKEN")?.into(),
        namespace: env.read("VAULT_NAMESPACE"),
        wrapped: env.need("AULORA_KEK_WRAPPED")?,
    })
}

fn proxy(env: &Env<'_>, kek_id: &str) -> Result<HttpProxy, ConfigError> {
    let address = env.need("EKM_PROXY_URL")?;
    let base = address.trim_end_matches('/');
    Ok(HttpProxy {
        remote: env.remote.clone(),
        url: env.url("EKM_PROXY_URL", &format!("{base}/v1/unwrap"), false)?,
        token: env.read("EKM_PROXY_TOKEN").map(Secret::from),
        kek_id: kek_id.to_owned(),
        wrapped: env.need("AULORA_KEK_WRAPPED")?,
    })
}

fn gcp(env: &Env<'_>) -> Result<GcpKms, ConfigError> {
    let name = env.need("GCP_KMS_KEY_NAME")?;
    let name = name.trim_end_matches('/');
    // 1.x posted to the name itself, so it only worked with a complete URL.
    let base = if name.contains("://") {
        ""
    } else {
        "https://cloudkms.googleapis.com/v1/"
    };
    Ok(GcpKms {
        remote: env.remote.clone(),
        url: env.url("GCP_KMS_KEY_NAME", &format!("{base}{name}:decrypt"), true)?,
        token: env.read("EKM_PROXY_TOKEN").map(Secret::from),
        wrapped: env.need("AULORA_KEK_WRAPPED")?,
    })
}

fn aws(env: &Env<'_>) -> Result<AwsKms, ConfigError> {
    let region = env.need("AWS_REGION")?;
    // The region becomes part of the host that receives the request.
    if !region
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(env.invalid("AWS_REGION"));
    }
    Ok(AwsKms {
        remote: env.remote.clone(),
        region,
        key_id: env.need("AWS_KMS_KEY_ID")?,
        credentials: AwsCredentials {
            access_key_id: env.need("AWS_ACCESS_KEY_ID")?,
            secret_access_key: env.need("AWS_SECRET_ACCESS_KEY")?.into(),
            session_token: env.read("AWS_SESSION_TOKEN").map(Secret::from),
        },
        wrapped: env.need("AULORA_KEK_WRAPPED")?,
        clock: SystemTime::now,
    })
}
