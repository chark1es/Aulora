//! Asks the browser for push messages. A push only wakes the client and never
//! says what happened. Sending the subscription to the server belongs to the
//! notifications package, which also brings its wire type.
use js_sys::Reflect;
use leptos::prelude::window;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    Notification, NotificationPermission, PushManager, PushSubscription,
    PushSubscriptionOptionsInit, ServiceWorkerRegistration,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subscription {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// This browser has no push, or only for an installed page, as on iOS.
    Unsupported,
    /// Only the browser's settings can change this now.
    Blocked,
    Failed,
}

pub fn supported() -> bool {
    let has = |name: &str| Reflect::has(&window(), &name.into()).unwrap_or(false);
    has("PushManager") && has("Notification")
}

async fn manager() -> Result<PushManager, Refused> {
    let ready = window()
        .navigator()
        .service_worker()
        .ready()
        .map_err(|_| Refused::Unsupported)?;
    let registration: ServiceWorkerRegistration = JsFuture::from(ready)
        .await
        .map_err(|_| Refused::Failed)?
        .unchecked_into();
    registration
        .push_manager()
        .map_err(|_| Refused::Unsupported)
}

fn read(subscription: &PushSubscription) -> Option<Subscription> {
    let json = subscription.to_json().ok()?;
    let keys = json.get_keys()?;
    Some(Subscription {
        endpoint: json.get_endpoint()?,
        p256dh: keys.get_p256dh()?,
        auth: keys.get_auth()?,
    })
}

/// `key` is the server's public VAPID key in base64url. Call this from a
/// click: browsers ignore a request that nobody made.
pub async fn subscribe(key: &str) -> Result<Subscription, Refused> {
    if !supported() {
        return Err(Refused::Unsupported);
    }
    let asked = Notification::request_permission().map_err(|_| Refused::Failed)?;
    let _ = JsFuture::from(asked).await;
    if Notification::permission() != NotificationPermission::Granted {
        return Err(Refused::Blocked);
    }
    let manager = manager().await?;
    let options = PushSubscriptionOptionsInit::new();
    options.set_user_visible_only(true);
    options.set_application_server_key_opt_str(Some(key));
    let subscribed = manager
        .subscribe_with_options(&options)
        .map_err(|_| Refused::Failed)?;
    let subscription: PushSubscription = JsFuture::from(subscribed)
        .await
        .map_err(|_| Refused::Failed)?
        .unchecked_into();
    read(&subscription).ok_or(Refused::Failed)
}

/// Ends the browser's subscription. Tell the server first.
pub async fn unsubscribe() -> Result<(), Refused> {
    let found = manager()
        .await?
        .get_subscription()
        .map_err(|_| Refused::Failed)?;
    let found = JsFuture::from(found).await.map_err(|_| Refused::Failed)?;
    if let Ok(subscription) = found.dyn_into::<PushSubscription>() {
        let ended = subscription.unsubscribe().map_err(|_| Refused::Failed)?;
        JsFuture::from(ended).await.map_err(|_| Refused::Failed)?;
    }
    Ok(())
}
