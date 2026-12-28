//! Asks the browser for push messages. A push only wakes the client and never
//! says what happened. `features/notices` decides when, and tells the server.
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

/// What this browser can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// Nobody was asked yet, or the answer was yes.
    Open,
    /// Only the browser's settings can change this now.
    Blocked,
    /// An iPhone or iPad has push only for pages on the home screen.
    Install,
    None,
}

pub fn supported() -> bool {
    let has = |name: &str| Reflect::has(&window(), &name.into()).unwrap_or(false);
    let workers = Reflect::has(&window().navigator(), &"serviceWorker".into()).unwrap_or(false);
    has("PushManager") && has("Notification") && workers
}

pub fn way() -> Way {
    if supported() {
        return if Notification::permission() == NotificationPermission::Denied {
            Way::Blocked
        } else {
            Way::Open
        };
    }
    // Only Safari on these devices has this word, and it says whether the page was opened
    // from the home screen.
    let installed = Reflect::get(&window().navigator(), &"standalone".into());
    match installed.ok().and_then(|installed| installed.as_bool()) {
        Some(false) => Way::Install,
        _ => Way::None,
    }
}

pub fn allowed() -> bool {
    supported() && Notification::permission() == NotificationPermission::Granted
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
    if !allowed() {
        return Err(Refused::Blocked);
    }
    renew(key).await
}

/// The same without a question, for someone who was asked before. A browser gives the
/// subscription that it has, or a new one if that is gone.
pub async fn renew(key: &str) -> Result<Subscription, Refused> {
    let manager = manager().await?;
    if let Some(found) = subscribed(&manager, key).await {
        return Ok(found);
    }
    // One that belongs to another key of the server is in the way.
    unsubscribe().await?;
    subscribed(&manager, key).await.ok_or(Refused::Failed)
}

async fn subscribed(manager: &PushManager, key: &str) -> Option<Subscription> {
    let options = PushSubscriptionOptionsInit::new();
    options.set_user_visible_only(true);
    options.set_application_server_key_opt_str(Some(key));
    let subscribed = manager.subscribe_with_options(&options).ok()?;
    let subscription = JsFuture::from(subscribed).await.ok()?;
    read(&subscription.unchecked_into::<PushSubscription>())
}

async fn existing() -> Result<Option<PushSubscription>, Refused> {
    let found = manager()
        .await?
        .get_subscription()
        .map_err(|_| Refused::Failed)?;
    let found = JsFuture::from(found).await.map_err(|_| Refused::Failed)?;
    Ok(found.dyn_into::<PushSubscription>().ok())
}

/// Whether the browser still has a subscription for this page.
pub async fn is_subscribed() -> bool {
    matches!(existing().await, Ok(Some(_)))
}

/// Ends the browser's subscription. Tell the server first.
pub async fn unsubscribe() -> Result<(), Refused> {
    if let Some(subscription) = existing().await? {
        let ended = subscription.unsubscribe().map_err(|_| Refused::Failed)?;
        JsFuture::from(ended).await.map_err(|_| Refused::Failed)?;
    }
    Ok(())
}
