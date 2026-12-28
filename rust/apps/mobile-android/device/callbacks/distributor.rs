//! Stands in for an app such as ntfy, which wakes the app on phones without Google's services. It
//! only writes down what the app sends. The check answers.

use std::sync::Mutex;

use jni::{
    Env,
    errors::Result,
    objects::{JClass, JString},
    refs::Reference as _,
    sys::jlong,
};

use crate::android::{BroadcastReceiver, Context, Distributor, Intent, PendingIntent, since};

#[derive(Clone, Debug)]
pub struct Heard {
    pub action: String,
    pub token: String,
    /// Of what the app has received.
    pub id: String,
    /// The key of the server that may send.
    pub vapid: String,
    /// Who has sent it, as Android says.
    pub from: String,
}

pub static HEARD: Mutex<Vec<Heard>> = Mutex::new(Vec::new());

fn read(env: &mut Env, text: &JString) -> Result<String> {
    if text.is_null() {
        Ok(String::new())
    } else {
        text.try_to_string(env)
    }
}

/// From Android 14 on an app can show who it is. Before that, something that only it can make
/// shows it.
fn sender(env: &mut Env, receiver: &BroadcastReceiver, intent: &Intent) -> Result<String> {
    if since(34) {
        let package = receiver.get_sent_from_package(env)?;
        return read(env, &package);
    }
    let name = env.new_string("pi")?;
    let shows = intent.get_parcelable_extra(env, &name)?;
    if shows.is_null() {
        return Ok(String::new());
    }
    let shows = env.cast_local::<PendingIntent>(shows)?;
    let package = shows.get_creator_package(env)?;
    read(env, &package)
}

pub fn on_receive<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    _: jlong,
    receiver: Distributor<'local>,
    _: Context<'local>,
    intent: Intent<'local>,
) -> Result<()> {
    let action = intent.get_action(env)?;
    let mut extra = |name: &str| {
        let name = env.new_string(name)?;
        let found = intent.get_string_extra(env, &name)?;
        read(env, &found)
    };
    let (token, id, vapid) = (extra("token")?, extra("id")?, extra("vapid")?);
    let heard = Heard {
        action: read(env, &action)?,
        token,
        id,
        vapid,
        from: sender(env, receiver.as_ref(), &intent)?,
    };
    HEARD.lock().unwrap().push(heard);
    Ok(())
}
