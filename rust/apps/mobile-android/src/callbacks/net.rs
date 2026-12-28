//! What the network thread and Android say about the network, on the main thread.

use jni::{
    Env,
    errors::Result,
    objects::JClass,
    sys::{jint, jlong},
};

use crate::{app, net, notices};

pub fn run<'local>(env: &mut Env<'local>, _: JClass<'local>, _: jlong, what: jint) -> Result<()> {
    if let Some(app) = app::running() {
        return if what == net::CALLS {
            app.calls_work(env)
        } else {
            app.news(env)
        };
    }
    // A push can come while nobody has opened the app.
    match notices::waiting(env)? {
        Some(context) => app::start(env, &context)?.news(env),
        None => Ok(()),
    }
}

pub fn on_available<'local>(
    env: &mut Env<'local>,
    _: JClass<'local>,
    _: jlong,
    _: jint,
) -> Result<()> {
    match app::running() {
        Some(app) => app.network(env, true),
        None => Ok(()),
    }
}

pub fn on_lost<'local>(env: &mut Env<'local>, _: JClass<'local>, _: jlong, _: jint) -> Result<()> {
    match app::running() {
        Some(app) => app.network(env, false),
        None => Ok(()),
    }
}
