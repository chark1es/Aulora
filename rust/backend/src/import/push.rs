//! Browser notifications. Each browser registered for one public key, and with
//! another one it stays silent and nobody is told.
use super::target::{Check, Target};
use crate::{Module, Result, State};
use aulora_crypto::{Context, scope};
use serde::Deserialize;

const PUBLIC: &str = "VAPID_PUBLIC_KEY";

pub(super) fn importers(module: Module) -> Module {
    module.import_check::<Keys>()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedRow {
    key: String,
    value_ciphertext: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceRow {
    platform: String,
    push_token: Option<String>,
}

struct Keys;

impl Check for Keys {
    const FEATURE: &'static str = "notifications";

    async fn run(_: &State, to: &mut Target) -> Result<String> {
        // Padding says nothing, and some generators add it.
        let plain = |key: &str| key.trim().trim_end_matches('=').to_owned();
        let ours = to.env().get(PUBLIC).map(plain);
        // In 1.x a value from the app won over the deployment's.
        let saved = to.table::<SavedRow>("envOverrides").await?;
        for saved in saved.iter().filter(|saved| saved.row.key == PUBLIC) {
            let context = Context::new(scope::ENV_OVERRIDE).record(PUBLIC);
            let opened = to.keys().open_string(&context, &saved.row.value_ciphertext);
            let theirs = opened.ok().map(|key| plain(&key));
            if theirs.is_some_and(|key| !key.is_empty() && ours.as_ref() != Some(&key)) {
                to.differs(
                    &saved.id,
                    "the old server had another VAPID_PUBLIC_KEY, saved in its settings. Browsers \
                     know the server by that key, so set it and its private key here",
                );
            }
        }
        let devices = to.table::<DeviceRow>("devices").await?;
        let browsers = devices
            .iter()
            .filter(|device| device.row.platform == "web" && device.row.push_token.is_some())
            .count();
        if browsers > 0 && ours.is_none() {
            to.differs(
                PUBLIC,
                format!(
                    "{browsers} browsers get notifications from the old server, and \
                     VAPID_PUBLIC_KEY isn't set here. Copy it and VAPID_PRIVATE_KEY from there"
                ),
            );
        }
        Ok(format!("the push key, which {browsers} browsers know"))
    }
}
