//! UnifiedPush: an app that somebody has installed for it, such as ntfy, wakes this one in place of
//! Google's services. `aulora-screens` decides which one and when. This finds those apps, writes to
//! them and hears them, in the few broadcasts of the protocol for Android, version 3:
//! <https://unifiedpush.org/developers/spec/android/>.
//!
//! Any app can send us such a broadcast. Only the one with the token of our registration counts,
//! which no other app knows. Without it, nothing even starts.

use std::{sync::mpsc, thread, time::Duration};

use aulora_screens::unified::{self, Distributor, Registration, Said, Wakers};
use aulora_ui_android::widgets::to_string;
use jni::{Env, errors::Result, objects::JString, refs::Reference as _, sys::jint};

use crate::{
    android::*,
    app, net,
    notices::{self, Files, Heard, extra},
};

// What a distributor hears.
const REGISTER: &str = "org.unifiedpush.android.distributor.REGISTER";
const UNREGISTER: &str = "org.unifiedpush.android.distributor.UNREGISTER";
const RECEIVED: &str = "org.unifiedpush.android.distributor.MESSAGE_ACK";
// What it says.
const ADDRESS: &str = "org.unifiedpush.android.connector.NEW_ENDPOINT";
const FAILED: &str = "org.unifiedpush.android.connector.REGISTRATION_FAILED";
const GONE: &str = "org.unifiedpush.android.connector.UNREGISTERED";
const MESSAGE: &str = "org.unifiedpush.android.connector.MESSAGE";

const TOKEN: &str = "token";
const ID: &str = "id";

/// An app that isn't there. An intent for it only shows who made it.
const NOBODY: &str = "org.unifiedpush.dummy_app";
const GOOGLE: &str = "com.google.android.gms";

/// Android gives a broadcast ten seconds.
const PATIENCE: Duration = Duration::from_secs(9);

/// What can wake this phone.
pub fn wakers(env: &mut Env, context: &Context) -> Result<Wakers> {
    let packages = context.get_package_manager(env)?;
    let google = has_google(env, &packages).unwrap_or_else(|_| {
        env.exception_clear();
        false
    });
    let own = context.get_package_name(env)?.try_to_string(env)?;
    let action = env.new_string(REGISTER)?;
    let intent = Intent::new(env)?.set_action(env, &action)?;
    let found = packages.query_broadcast_receivers(env, &intent, 0)?;
    let mut distributors: Vec<Distributor> = Vec::new();
    for index in 0..found.size(env)? {
        let one = found.get(env, index)?;
        let one = env.cast_local::<ResolveInfo>(one)?;
        let app = one.activity_info(env)?.package_name(env)?;
        let app = app.try_to_string(env)?;
        if app == own || distributors.iter().any(|known| known.app == app) {
            continue;
        }
        let name = one.load_label(env, &packages)?;
        let name = to_string(env, &name)?;
        distributors.push(Distributor { app, name });
    }
    Ok(Wakers {
        google,
        distributors,
    })
}

/// Google's services have to be on the phone and switched on, and this package needs a Firebase
/// project for them. Either is an exception if it isn't there.
fn has_google(env: &mut Env, packages: &PackageManager) -> Result<bool> {
    let name = env.new_string(GOOGLE)?;
    let services = packages.get_application_info(env, &name, 0)?;
    if !services.enabled(env)? {
        return Ok(false);
    }
    FirebaseMessaging::get_instance(env)?;
    Ok(true)
}

pub fn register(env: &mut Env, context: &Context, at: &Registration) -> Result<()> {
    tell(env, context, REGISTER, at, None)
}

pub fn unregister(env: &mut Env, context: &Context, at: &Registration) -> Result<()> {
    tell(env, context, UNREGISTER, at, None)
}

/// Sends something to the distributor. It has to know from whom that is.
fn tell(
    env: &mut Env,
    context: &Context,
    action: &str,
    at: &Registration,
    id: Option<&str>,
) -> Result<()> {
    // Somebody may have installed it and never opened it.
    const INCLUDE_STOPPED_PACKAGES: jint = 0x20;
    let action = env.new_string(action)?;
    let app = env.new_string(&at.app)?;
    let mut intent = Intent::new(env)?
        .set_action(env, &action)?
        .set_package(env, &app)?
        .add_flags(env, INCLUDE_STOPPED_PACKAGES)?;
    let extras = [(TOKEN, Some(at.token.as_str())), (ID, id)];
    for (name, value) in extras {
        if let Some(value) = value {
            let (name, value) = (env.new_string(name)?, env.new_string(value)?);
            intent = intent.put_text(env, &name, &value)?;
        }
    }
    if since(34) {
        let options = BroadcastOptions::make_basic(env)?
            .set_share_identity_enabled(env, true)?
            .to_bundle(env)?;
        return context.send_broadcast_with(env, &intent, JString::null(), &options);
    }
    let nobody = env.new_string(NOBODY)?;
    let shows = Intent::new(env)?
        .set_action(env, &nobody)?
        .set_package(env, &nobody)?;
    let shows = PendingIntent::get_broadcast(env, context, 0, &shows, notices::FLAG_IMMUTABLE)?;
    let name = env.new_string("pi")?;
    let intent = intent.put_item(env, &name, &shows)?;
    context.send_broadcast(env, &intent)
}

/// On the main thread, and maybe right after the start of the process.
pub fn hear(
    env: &mut Env,
    receiver: &BroadcastReceiver,
    context: &Context,
    intent: &Intent,
) -> Result<()> {
    // The app doesn't start for whatever somebody sends.
    let files = Files::new(app::private_folder(env, context).as_deref());
    let Some(at) = files.kept().as_deref().and_then(unified::registration) else {
        return Ok(());
    };
    let Some(token) = extra(env, intent, TOKEN)?.filter(|token| *token == at.token) else {
        return Ok(());
    };
    if let Some(id) = extra(env, intent, ID)? {
        tell(env, context, RECEIVED, &at, Some(&id))?;
    }
    let action = intent.get_action(env)?;
    if action.is_null() {
        return Ok(());
    }
    let said = match action.try_to_string(env)?.as_str() {
        ADDRESS => {
            let address = extra(env, intent, "endpoint")?;
            address.map(|address| Said::Address { token, address })
        }
        FAILED => {
            let why = extra(env, intent, "reason")?.unwrap_or_default();
            Some(Said::Failed { token, why })
        }
        GONE => Some(Said::Gone { token }),
        MESSAGE => return wake(env, receiver, context, intent),
        _ => None,
    };
    match said {
        Some(said) => notices::hear(env, context, Heard::Distributor(said)),
        None => Ok(()),
    }
}

/// A push. The process can go as soon as Android hears that this is done, so that waits until the
/// server has answered.
fn wake(
    env: &mut Env,
    receiver: &BroadcastReceiver,
    context: &Context,
    intent: &Intent,
) -> Result<()> {
    let name = env.new_string("bytesMessage")?;
    let bytes = intent.get_byte_array_extra(env, &name)?;
    if bytes.is_null() {
        return Ok(());
    }
    let bytes = env.convert_byte_array(&bytes)?;
    let Some((server, wake)) = unified::read_push(&bytes) else {
        return Ok(());
    };
    let (done, waits) = mpsc::channel();
    notices::hear(env, context, Heard::Push { server, wake, done })?;
    let pending = receiver.go_async(env)?;
    let pending = env.new_global_ref(&pending)?;
    // The main thread asks the server, so another one has to wait.
    thread::spawn(move || {
        let _ = waits.recv_timeout(PATIENCE);
        let _ = net::with_env(|env| pending.finish(env));
    });
    Ok(())
}
