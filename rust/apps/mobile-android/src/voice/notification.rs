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

pub fn intent<'local, T: Reference>(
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

/// For a button outside of the app: a press tells the service this.
pub fn tells_service<'local>(
    env: &mut Env<'local>,
    context: &Context,
    action: &str,
) -> Result<PendingIntent<'local>> {
    let does = service_intent(env, context, Some(action))?;
    // Android tells them apart by their actions.
    PendingIntent::get_service(env, context, 0, &does, FLAG_IMMUTABLE)
}

/// What a notification says and does. Each kind has a channel, which people can turn off by
/// itself in Android's settings.
pub struct Content<'a, 'local> {
    /// Its ID, and what the settings call it.
    pub channel: (&'a str, &'a str),
    pub title: &'a str,
    pub text: &'a str,
    /// Where a tap leads.
    pub open: Intent<'local>,
    /// The buttons, and what each tells the service.
    pub buttons: &'a [(&'a str, &'a str)],
}

pub fn build<'local>(
    env: &mut Env<'local>,
    context: &Context,
    content: &Content,
) -> Result<Notification<'local>> {
    let (channel_id, channel_name) = content.channel;
    let channel_id = env.new_string(channel_id)?;
    let channel_name = env.new_string(channel_name)?;
    // Does nothing if the channel is there.
    let channel = NotificationChannel::new(env, &channel_id, &channel_name, IMPORTANCE_LOW)?;
    manager(env, context)?.create_notification_channel(env, &channel)?;

    let icon = drawable(env, context, "ic_audio")?;
    let open = PendingIntent::get_activity(env, context, 0, &content.open, FLAG_IMMUTABLE)?;
    let title = env.new_string(content.title)?;
    let text = env.new_string(content.text)?;
    let mut builder = NotificationBuilder::new(env, context, &channel_id)?
        .set_small_icon(env, icon)?
        .set_content_title(env, &title)?
        .set_content_text(env, &text)?
        .set_content_intent(env, &open)?
        .set_ongoing(env, true)?;
    let image = Icon::create_with_resource(env, context, icon)?;
    for (label, action) in content.buttons {
        let does = tells_service(env, context, action)?;
        let label = env.new_string(label)?;
        let button = NotificationActionBuilder::new(env, &image, &label, &does)?.build(env)?;
        builder = builder.add_action(env, &button)?;
    }
    if since(31) {
        // Older versions never wait.
        builder = builder.set_foreground_service_behavior(env, FOREGROUND_SERVICE_IMMEDIATE)?;
    }
    builder.build(env)
}

/// The one of the trial.
pub fn of_trial<'local>(
    env: &mut Env<'local>,
    context: &Context,
    phase: Phase,
) -> Result<Notification<'local>> {
    let open = env.new_string(OPEN)?;
    let open = intent::<SpikeActivity>(env, context)?.set_action(env, &open)?;
    let content = Content {
        channel: (CHANNEL, "Audio"),
        title: "Audio is on",
        text: match phase {
            Phase::Interrupted => "Paused while another app uses the audio",
            _ => "The microphone is in use",
        },
        open,
        buttons: &[("Stop", END)],
    };
    build(env, context, &content)
}

pub fn update(env: &mut Env, context: &Context, phase: Phase) -> Result<()> {
    let notification = of_trial(env, context, phase)?;
    show(env, context, ID, &notification)
}

/// Puts it in place of the one with the same number.
pub fn show(env: &mut Env, context: &Context, id: jint, notification: &Notification) -> Result<()> {
    manager(env, context)?.notify(env, id, notification)
}

/// Android's number for a picture of the app.
pub fn drawable(env: &mut Env, context: &Context, name: &str) -> Result<jint> {
    let name = env.new_string(name)?;
    let kind = env.new_string("drawable")?;
    let package = context.get_package_name(env)?;
    context
        .get_resources(env)?
        .get_identifier(env, &name, &kind, &package)
}
