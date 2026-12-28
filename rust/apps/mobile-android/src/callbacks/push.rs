//! What Google says: a push, and where it finds this phone. Pushes come in a thread of
//! Google's, also when nobody has opened the app.

use std::{sync::mpsc, time::Duration};

use aulora_screens::unified::Push;
use jni::{
    Env,
    errors::Result,
    objects::{JClass, JString},
    refs::Reference as _,
    sys::{jint, jlong},
};

use crate::{
    android::{Context, Intent, NoticeReceiver, PushService, RemoteMessage, Task},
    app,
    notices::{self, Heard},
    reminders,
};

/// Android may stop the app as soon as this returns, and after ten seconds it does so anyway.
const PATIENCE: Duration = Duration::from_secs(9);

pub fn on_message_received<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    _: jlong,
    service: PushService<'local>,
    message: RemoteMessage<'local>,
) -> Result<()> {
    let data = message.get_data(env)?;
    let mut get = |name: &str| -> Result<Option<String>> {
        let name = env.new_string(name)?;
        let found = data.get(env, &name)?;
        if found.is_null() {
            return Ok(None);
        }
        let found = env.cast_local::<JString>(found)?;
        Ok(Some(found.try_to_string(env)?))
    };
    let Some(server) = get("serverId")? else {
        return Ok(());
    };
    let push = Push {
        server,
        wake: get("messageId")?,
        kind: get("kind")?,
    };
    let context = env.cast_local::<Context>(service)?;
    let (done, waits) = mpsc::channel();
    notices::hear(env, &context, Heard::Push { push, done })?;
    // The main thread asks the server. If it is too slow, the notice comes at the next start.
    let _ = waits.recv_timeout(PATIENCE);
    Ok(())
}

pub fn on_new_token<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    _: jlong,
    service: PushService<'local>,
    token: JString<'local>,
) -> Result<()> {
    let token = token.try_to_string(env)?;
    let context = env.cast_local::<Context>(service)?;
    notices::hear(env, &context, Heard::Address(Some(token)))
}

/// Someone declined a call in its notice, or it is time for a reminder. This one is on the main
/// thread.
pub fn on_receive<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    _: jlong,
    receiver: NoticeReceiver<'local>,
    context: Context<'local>,
    intent: Intent<'local>,
) -> Result<()> {
    // A reminder has everything that there is to show, so nobody has to start the app. After a
    // restart of the phone it only sets them again.
    let folder = |env: &mut Env| app::private_folder(env, &context);
    if !reminders::hear(env, &context, &intent, folder)?
        && let Some((id, place)) = notices::named(env, &intent)?
    {
        // Without that, the process can go before the server has heard it, and the phone of
        // whoever calls goes on ringing.
        let (done, waits) = mpsc::channel();
        notices::hear(env, &context, Heard::Declined(id, place, done))?;
        notices::hold(env, receiver.as_ref(), waits)?;
    }
    Ok(())
}

/// Google has answered where it finds this phone, or it couldn't. This one is on the main
/// thread.
pub fn on_complete<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    _: jlong,
    _: jint,
    task: Task<'local>,
) -> Result<()> {
    let token = if task.is_successful(env)? {
        let token = task.get_result(env)?;
        if token.is_null() {
            None
        } else {
            Some(env.cast_local::<JString>(token)?.try_to_string(env)?)
        }
    } else {
        None
    };
    notices::found(env, token)
}
