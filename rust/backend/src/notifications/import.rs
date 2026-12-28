//! Preferences and devices from 1.x.
use super::{
    devices::{context, digest},
    preferences::FOREVER,
    push::Kind,
};
use crate::{
    Result,
    import::{Import, Ms, Old, Reference, Target},
};
use serde::Deserialize;

const FEATURE: &str = "people";
/// The year 2100. Muting a channel in 1.x set the end a hundred years ahead, and
/// nobody chose a time like that.
const FAR: i64 = 4_102_444_800_000;

/// Level, end of the mute, and whether broadcasts are left out.
type Choices = (Option<String>, Option<i64>, Option<bool>);

pub(super) struct Preferences;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PreferenceRow {
    user_id: String,
    scope: String,
    channel_id: Option<String>,
    level: String,
    mute_until: Option<Ms>,
    suppress_mass_mentions: Option<bool>,
}

impl PreferenceRow {
    fn choices(&self) -> Choices {
        let until = self.mute_until.map(|at| at.0);
        let forever = until.is_some_and(|at| at >= FAR);
        // Muting replaced the level, and nobody knows any more by what. Without
        // one, the channel follows the workspace once it isn't muted.
        let lost = forever && self.level == "nothing";
        (
            (!lost).then(|| self.level.clone()),
            if forever { Some(FOREVER) } else { until },
            self.suppress_mass_mentions,
        )
    }
}

impl Import for Preferences {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "notificationPrefs";
    const REFERENCES: &'static [Reference] = &[
        Reference::needs_person("userId"),
        Reference::needs("channelId", "access", "channels"),
    ];
    type Row = PreferenceRow;

    async fn store(to: &mut Target, rows: Vec<Old<PreferenceRow>>) -> Result<()> {
        for Old { id, row, .. } in rows {
            if (row.scope == "channel") != row.channel_id.is_some() {
                to.leave(&id, "it doesn't say which channel it is for");
                continue;
            }
            let (level, muted_until, no_broadcasts) = row.choices();
            let done = sqlx::query(
                "INSERT INTO notification_preferences (id, user_id, channel_id, level,
                    muted_until, no_broadcasts) VALUES ($1, $2, $3, $4, $5, $6)
                 ON CONFLICT (user_id, channel_id) DO NOTHING",
            )
            .bind(&id)
            .bind(&row.user_id)
            .bind(&row.channel_id)
            .bind(level)
            .bind(muted_until)
            .bind(no_broadcasts)
            .execute(to.db())
            .await?;
            if done.rows_affected() == 0 {
                to.leave(&id, "the same person has settings for this place already");
            }
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<PreferenceRow>>) -> Result<()> {
        type Stored = (
            String,
            Option<String>,
            Option<String>,
            Option<i64>,
            Option<bool>,
        );
        for Old { id, row, .. } in rows {
            let stored: Option<Stored> = sqlx::query_as(
                "SELECT user_id, channel_id, level, muted_until, no_broadcasts
                 FROM notification_preferences WHERE id = $1",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            let (level, muted_until, no_broadcasts) = row.choices();
            let expected = (
                row.user_id,
                row.channel_id,
                level,
                muted_until,
                no_broadcasts,
            );
            if stored != Some(expected) {
                to.differs(&id, "the notification settings aren't the same");
            }
        }
        Ok(())
    }
}

/// A device keeps its address and isn't woken before it has signed in again.
pub(super) struct Devices;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DeviceRow {
    user_id: String,
    platform: String,
    push_token: Option<String>,
    last_seen: Ms,
}

/// What a browser's `PushSubscription` became in 1.x.
#[derive(Deserialize)]
struct Subscription {
    endpoint: String,
}

impl DeviceRow {
    /// `None` for a device that 1.x never woke either.
    fn address(&self) -> Option<(Kind, String)> {
        let token = self.push_token.as_deref()?.trim();
        if let Ok(subscription) = serde_json::from_str::<Subscription>(token) {
            return Some((Kind::Web, subscription.endpoint));
        }
        let kind = match self.platform.as_str() {
            "ios" => Kind::Ios,
            "android" => Kind::Android,
            "unifiedpush" => Kind::UnifiedPush,
            _ => return None,
        };
        (!token.is_empty()).then(|| (kind, token.to_owned()))
    }
}

async fn holder(to: &mut Target, hash: &[u8]) -> Result<Option<(String, i64)>> {
    Ok(
        sqlx::query_as("SELECT id, seen_at FROM devices WHERE address_hash = $1")
            .bind(hash)
            .fetch_optional(to.db())
            .await?,
    )
}

impl Import for Devices {
    const FEATURE: &'static str = FEATURE;
    const TABLE: &'static str = "devices";
    const REFERENCES: &'static [Reference] = &[Reference::needs_person("userId")];
    type Row = DeviceRow;

    async fn store(to: &mut Target, rows: Vec<Old<DeviceRow>>) -> Result<()> {
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let seen_at = row.last_seen.0;
            let mut address = row.address();
            let held = match &address {
                Some((kind, text)) => holder(to, &digest(*kind, text)).await?,
                None => None,
            };
            if let Some((other, at)) = held {
                // Two people used one browser. The address belongs to the last.
                if (at, other.as_str()) > (seen_at, id.as_str()) {
                    address = None;
                } else {
                    sqlx::query(
                        "UPDATE devices SET kind = NULL, address = NULL, address_hash = NULL
                         WHERE id = $1",
                    )
                    .bind(other)
                    .execute(to.db())
                    .await?;
                }
            }
            let sealed = match &address {
                Some((_, text)) => {
                    let sealed = to.keys().seal_string(&context(&id), text);
                    Some(sealed.map_err(anyhow::Error::from)?)
                }
                None => None,
            };
            sqlx::query(
                "INSERT INTO devices (id, user_id, platform, kind, address, address_hash,
                    created_at, seen_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind(&id)
            .bind(&row.user_id)
            .bind(&row.platform)
            .bind(address.as_ref().map(|(kind, _)| kind.name()))
            .bind(sealed)
            .bind(address.as_ref().map(|(kind, text)| digest(*kind, text)))
            .bind(created_at)
            .bind(seen_at)
            .execute(to.db())
            .await?;
        }
        Ok(())
    }

    async fn compare(to: &mut Target, rows: Vec<Old<DeviceRow>>) -> Result<()> {
        type Stored = (String, String, Option<String>, Option<String>, i64, i64);
        for Old {
            id,
            created_at,
            row,
        } in rows
        {
            let stored: Option<Stored> = sqlx::query_as(
                "SELECT user_id, platform, kind, address, created_at, seen_at FROM devices
                 WHERE id = $1 AND session_id IS NULL",
            )
            .bind(&id)
            .fetch_optional(to.db())
            .await?;
            let Some((user, platform, kind, sealed, created, seen)) = stored else {
                to.differs(&id, "the device is missing");
                continue;
            };
            let reachable =
                match (row.address(), kind.zip(sealed)) {
                    (None, None) => true,
                    (Some((old, text)), Some((new, sealed))) => {
                        let opened = to.keys().open_string(&context(&id), &sealed);
                        old.name() == new && opened.is_ok_and(|opened| opened == text)
                    }
                    // Then a device that was seen later must have it.
                    (Some((old, text)), None) => holder(to, &digest(old, &text))
                        .await?
                        .is_some_and(|(other, at)| {
                            (at, other.as_str()) > (row.last_seen.0, id.as_str())
                        }),
                    (None, Some(_)) => false,
                };
            let same = user == row.user_id
                && platform == row.platform
                && created == created_at
                && seen == row.last_seen.0;
            if !same || !reachable {
                to.differs(&id, "the device isn't the same");
            }
        }
        Ok(())
    }
}
