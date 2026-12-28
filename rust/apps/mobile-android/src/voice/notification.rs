//! The notification that Android requires while the service is in the foreground.

use jni::{Env, errors::Result, refs::Reference, sys::jint};

use super::{END, OPEN};
use crate::{android::*, model::voice::Phase};

pub const ID: jint = 1;

const CHANNEL: &str = "audio";
const IMPORTANCE_LOW: jint = 2;
const NOTIFICATION_SERVICE: &str = "notification";
const FLAG_IMMUTABLE: jint = 0x0400_0000;
/// Without this, Android waits ten seconds before it shows the notification.
const FOREGROUND_SERVICE_IMMEDIATE: jint = 1;

fn manager<'local>(
    env: &mut Env<'local>,
    context: &Context,
) -> Result<NotificationManager<'local>> {
    let name = env.new_string(NOTIFICATION_SERVICE)?;
    let service = context.get_system_service(env, &name)?;
    env.cast_local::<NotificationManager>(service)
}

/// Whether the person lets the app show notifications.
pub fn allowed(env: &mut Env, context: &Context) -> Result<bool> {
    manager(env, context)?.are_notifications_enabled(env)
}

fn intent<'local, T: Reference>(
    env: &mut Env<'local>,
    context: &Context,
) -> Result<Intent<'local>> {
    let class = env.new_string(T::class_name().to_string())?;
    Intent::new(env)?.set_class_name(env, context, &class)
}

pub fn service_intent<'local>(
    env: &mut Env<'local>,
    context: &Context,
    action: Option<&str>,
) -> Result<Intent<'local>> {
    let intent = intent::<VoiceService>(env, context)?;
    match action {
        Some(action) => {
            let action = env.new_string(action)?;
            intent.set_action(env, &action)
        }
        None => Ok(intent),
    }
}

pub fn build<'local>(
    env: &mut Env<'local>,
    context: &Context,
    phase: Phase,
) -> Result<Notification<'local>> {
    let channel_id = env.new_string(CHANNEL)?;
    let channel_name = env.new_string("Audio")?;
    // Does nothing if the channel is there.
    let channel = NotificationChannel::new(env, &channel_id, &channel_name, IMPORTANCE_LOW)?;
    manager(env, context)?.create_notification_channel(env, &channel)?;

    let icon = icon(env, context)?;
    let open = env.new_string(OPEN)?;
    let open = intent::<SpikeActivity>(env, context)?.set_action(env, &open)?;
    let open = PendingIntent::get_activity(env, context, 0, &open, FLAG_IMMUTABLE)?;
    let end = service_intent(env, context, Some(END))?;
    let end = PendingIntent::get_service(env, context, 0, &end, FLAG_IMMUTABLE)?;
    let label = env.new_string("Stop")?;
    let image = Icon::create_with_resource(env, context, icon)?;
    let stop = NotificationActionBuilder::new(env, &image, &label, &end)?.build(env)?;
    let title = env.new_string("Audio is on")?;
    let text = env.new_string(match phase {
        Phase::Interrupted => "Paused while another app uses the audio",
        _ => "The microphone is in use",
    })?;
    let mut builder = NotificationBuilder::new(env, context, &channel_id)?
        .set_small_icon(env, icon)?
        .set_content_title(env, &title)?
        .set_content_text(env, &text)?
        .set_content_intent(env, &open)?
        .set_ongoing(env, true)?
        .add_action(env, &stop)?;
    if since(31) {
        // Older versions never wait.
        builder = builder.set_foreground_service_behavior(env, FOREGROUND_SERVICE_IMMEDIATE)?;
    }
    builder.build(env)
}

pub fn update(env: &mut Env, context: &Context, phase: Phase) -> Result<()> {
    let notification = build(env, context, phase)?;
    manager(env, context)?.notify(env, ID, &notification)
}

fn icon(env: &mut Env, context: &Context) -> Result<jint> {
    let name = env.new_string("ic_audio")?;
    let kind = env.new_string("drawable")?;
    let package = context.get_package_name(env)?;
    context
        .get_resources(env)?
        .get_identifier(env, &name, &kind, &package)
}
