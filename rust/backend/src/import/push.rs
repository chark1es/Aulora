//! Browser notifications. Each browser registered for one public key, and with
//! another one it stays silent and nobody is told.
//!
//! The export doesn't say which key that was. 1.x read it from its environment alone:
//! `VAPID_PUBLIC_KEY` was never among the variables that an owner could change, so a row
//! for it in `envOverrides` had no effect. `auloractl import --old-env` compares the keys.
use super::target::{Check, Target};
use crate::{Module, Result, State};
use serde::Deserialize;

const PUBLIC: &str = "VAPID_PUBLIC_KEY";

pub(super) fn importers(module: Module) -> Module {
    module.import_check::<Keys>()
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
        let devices = to.table::<DeviceRow>("devices").await?;
        let browsers = devices
            .iter()
            .filter(|device| device.row.platform == "web" && device.row.push_token.is_some())
            .count();
        if browsers > 0 && to.env().get(PUBLIC).is_none() {
            to.differs(
                PUBLIC,
                format!(
                    "{browsers} browsers get notifications from the old server, and \
                     VAPID_PUBLIC_KEY isn't set here. Copy it and VAPID_PRIVATE_KEY from there"
                ),
            );
        }
        Ok(format!(
            "That there is a push key for the {browsers} browsers that get notifications. Whether \
             it is the old one, only `auloractl import --old-env` can tell"
        ))
    }
}
