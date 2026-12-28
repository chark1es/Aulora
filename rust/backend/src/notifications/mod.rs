//! Waking people's devices when something happens. See the README beside this
//! file for how other features send a notice.
mod devices;
mod for_you;
mod hooks;
mod hush;
mod import;
mod meetings;
mod preferences;
mod push;
mod room;
mod silence;
mod spread;
#[cfg(test)]
mod tests;
mod wakes;

pub(crate) use for_you::{Entry, add as wait_for};
pub(crate) use hush::read;
pub(crate) use preferences::left;
pub(crate) use room::Room;
pub(crate) use silence::{Doubts, ended};
#[allow(unused_imports)] // For the board and connected accounts.
pub(crate) use spread::{Audience, Notice, notify, told_since, withdraw};

use crate::{Cleanup, Ctx, Module, Result};
use aulora_api::{Id, notifications as api};
use axum::{Router, extract::DefaultBodyLimit, routing::post};

pub fn module() -> Module {
    Module::new()
        .migration(
            610,
            "notifications",
            include_str!("../../migrations/0610_notifications.sql"),
        )
        .migration(
            611,
            "notifications of services",
            include_str!("../../migrations/0611_notification_services.sql"),
        )
        .migration(
            612,
            "for you",
            include_str!("../../migrations/0612_for_you.sql"),
        )
        .migration(
            613,
            "silent push",
            include_str!("../../migrations/0613_silent_push.sql"),
        )
        .migration(
            614,
            "calls and files in for you",
            include_str!("../../migrations/0614_for_you_calls_and_files.sql"),
        )
        .migration(
            620,
            "silent addresses",
            include_str!("../../migrations/0620_silent_addresses.sql"),
        )
        .migration(
            621,
            "phones with two accounts",
            include_str!("../../migrations/0621_phones_with_two_accounts.sql"),
        )
        .sealed("devices", "address", devices::ADDRESS, "id")
        .job::<spread::Deliver>()
        .job::<spread::Ring>()
        .job::<spread::Sweep>()
        .job::<for_you::Trim>()
        .job::<hush::Look>()
        .job::<hush::Hush>()
        .stream::<for_you::List>()
        .cleanup::<Personal>()
        .watch_meetings::<meetings::Reminders>()
        .message_hook::<hooks::Messages>()
        .watch_calls::<hooks::Rings>()
        .import::<import::Preferences>()
        .import::<import::Devices>()
        .command::<api::SetLevel>()
        .command::<api::SetMute>()
        .command::<api::SetBroadcasts>()
        .command::<api::SetDnd>()
        .command::<api::SetReviews>()
        .command::<api::SetConnections>()
        .command::<api::SeeForYou>()
        .command::<api::RevokeDevice>()
        .command::<api::DeviceQuiet>()
        .query::<api::GetPreferences>()
        .query::<api::GetForYou>()
        .query::<api::Devices>()
        .query::<api::GetPushSettings>()
        .query::<api::GetWake>()
        .query::<api::SeenNotices>()
        .routes(
            Router::new()
                .route(api::REGISTER_DEVICE, post(devices::register))
                .layer(DefaultBodyLimit::max(16 * 1024)),
        )
}

struct Personal;
impl Cleanup for Personal {
    /// Signing out ends the wakes of that device in the same moment.
    async fn sessions(ctx: &mut Ctx, _: &Id, sessions: &[Id]) -> Result<()> {
        let sessions: Vec<&str> = sessions.iter().map(Id::as_str).collect();
        sqlx::query("DELETE FROM devices WHERE session_id = ANY($1)")
            .bind(sessions)
            .execute(ctx.db())
            .await?;
        Ok(())
    }

    async fn account(ctx: &mut Ctx, user: &Id) -> Result<()> {
        for sql in [
            "DELETE FROM devices WHERE user_id = $1",
            "DELETE FROM wakes WHERE user_id = $1",
            "DELETE FROM notification_preferences WHERE user_id = $1",
        ] {
            sqlx::query(sql)
                .bind(user.as_str())
                .execute(ctx.db())
                .await?;
        }
        for_you::end_account(ctx, user).await
    }

    async fn access(ctx: &mut Ctx, user: Option<&Id>) -> Result<()> {
        for_you::look_again(ctx, user).await
    }
}
