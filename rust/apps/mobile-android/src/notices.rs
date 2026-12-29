//! Notices of the system, and the pushes that bring them. `aulora-screens` decides which there
//! are and what they say. This shows them, and finds out where a touch on one leads.

#[cfg(unix)]
use std::mem::MaybeUninit;
use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex, PoisonError,
        mpsc::{Receiver, Sender},
    },
    thread,
    time::Duration,
};

use aulora_api::Id;
use aulora_client_notices::{Cue, Kind, Notice, Outcome, Place};
use aulora_screens::{
    alerts::{Alert, Allowed, KeptFile, ReminderFile, Reminders, is_left_over},
    unified::{Push, Said},
};
use jni::{
    Env,
    errors::Result,
    objects::{JObjectArray, JString},
    refs::{Global, Reference},
    sys::jint,
};

use crate::{
    android::*,
    app::{self, App},
    net::{self, replace},
    reminders, unified,
};

/// What Google said in a thread of its own, or another app, for the main one.
pub enum Heard {
    Push {
        push: Push,
        /// Says that everything about it is done.
        done: Sender<()>,
    },
    /// Where Google finds this phone.
    Address(Option<String>),
    /// What the app says that does this in place of Google.
    Distributor(Said),
    /// Someone doesn't want to answer a call. The other end hears when the server knows.
    Declined(String, Option<Place>, Sender<()>),
}

/// Someone touched a notice.
pub enum Touch {
    Notice(String, Option<Place>),
    /// The button of a call.
    Answer(String, Option<Place>),
    /// One that Android showed by itself, because the relay is an older one.
    Push(String, Option<Id>),
}

struct Waiting {
    heard: VecDeque<Heard>,
    /// To start the app with, if nobody has opened it.
    context: Option<Global<Context<'static>>>,
}

static WAITING: Mutex<Waiting> = Mutex::new(Waiting {
    heard: VecDeque::new(),
    context: None,
});

pub const PERMISSION: &str = "android.permission.POST_NOTIFICATIONS";
const NOTIFICATION_SERVICE: &str = "notification";
/// The one of 1.x, so that whatever someone changed there still counts. An older relay names it
/// too.
const MESSAGES: &str = "default";
/// Of calls that ring, and of nothing else.
const RINGS: &str = "incoming-call";
/// Previews showed the call that goes on in this one too, which made it quiet for good.
const OLD_CALLS: &str = "calls";
const MENTIONS: &str = "mentions";
/// Begins the action of an intent that a notice opens. Two intents with another action are two
/// for Android.
pub const OPEN: &str = "dev.spwnd.aulora.NOTICE ";
const EXTRA_ID: &str = "notice";
const EXTRA_PLACE: &str = "place";
/// Only with the button that answers a call.
const EXTRA_ANSWER: &str = "answer";
/// What only this app knows, so that no other app and no web page can touch a notice.
const EXTRA_SECRET: &str = "secret";
const SECRET_FILE: &str = "notices.secret";
const EXTRA_SERVER: &str = "serverId";
const EXTRA_WAKE: &str = "messageId";
/// Android gives a broadcast ten seconds.
const BROADCAST: Duration = Duration::from_secs(9);
/// The one notice for everything that the server couldn't be asked about.
const UNKNOWN: &str = "something";
/// The orange of the icon.
const COLOR: jint = 0xFFF5_A45B_u32.cast_signed();

// Values of public constants in the Android SDK.
const IMPORTANCE_DEFAULT: jint = 3;
const IMPORTANCE_HIGH: jint = 4;
pub const FLAG_IMMUTABLE: jint = 0x0400_0000;
const FLAG_UPDATE_CURRENT: jint = 0x0800_0000;
pub const FLAGS: jint = FLAG_IMMUTABLE | FLAG_UPDATE_CURRENT;
/// The sound goes on until the notice is gone, or someone has looked at it.
const FLAG_INSISTENT: jint = 0x4;
const GROUP_ALERT_SUMMARY: jint = 1;
const TYPE_RINGTONE: jint = 1;
const USAGE_NOTIFICATION_RINGTONE: jint = 6;
const SHOW_TIME_AND_DAY: jint = 0x1 | 0x2 | 0x10;

/// From any thread. The main one takes it soon, and starts the app for it if it has to.
pub fn hear(env: &mut Env, context: &Context, heard: Heard) -> Result<()> {
    let context = context.get_application_context(env)?;
    let context = env.new_global_ref(&context)?;
    {
        let mut waiting = WAITING.lock().unwrap_or_else(PoisonError::into_inner);
        waiting.heard.push_back(heard);
        waiting.context = Some(context);
    }
    let looper = Looper::get_main_looper(env)?;
    let handler = Handler::new(env, &looper)?;
    let notice = NetNotice::new(env, 0, 0)?;
    handler.post(env, &notice)?;
    Ok(())
}

/// Android may end the process as soon as a receiver returns, unless it is asked to wait. This
/// asks for that until somebody says that everything is done, and gives up before Android does.
pub fn hold(env: &mut Env, receiver: &BroadcastReceiver, waits: Receiver<()>) -> Result<()> {
    let pending = receiver.go_async(env)?;
    let pending = env.new_global_ref(&pending)?;
    // The main thread asks the server, so another one has to wait.
    thread::spawn(move || {
        let _ = waits.recv_timeout(BROADCAST);
        let _ = net::with_env(|env| pending.finish(env));
    });
    Ok(())
}

/// What to start the app with, if something waits for it.
pub fn waiting<'local>(env: &mut Env<'local>) -> Result<Option<Context<'local>>> {
    let waiting = WAITING.lock().unwrap_or_else(PoisonError::into_inner);
    let context = waiting.context.as_ref();
    let context = context.filter(|_| !waiting.heard.is_empty());
    context
        .map(|context| env.new_local_ref(context))
        .transpose()
}

pub fn take() -> VecDeque<Heard> {
    let mut waiting = WAITING.lock().unwrap_or_else(PoisonError::into_inner);
    std::mem::take(&mut waiting.heard)
}

/// On the main thread, after [`find`].
pub fn found(env: &mut Env, token: Option<String>) -> Result<()> {
    match app::running() {
        Some(app) => app.found(env, token),
        None => Ok(()),
    }
}

/// What the app keeps for itself. Both are plain files, and neither has anything that somebody
/// wrote.
pub struct Files(Option<PathBuf>);

impl Files {
    pub fn new(folder: Option<&Path>) -> Self {
        Self(folder.map(Path::to_owned))
    }

    fn at(&self, name: &str) -> Option<PathBuf> {
        Some(self.0.as_ref()?.join(name))
    }

    pub fn kept(&self) -> Option<String> {
        KeptFile::new(self.at("notices.json")?).read()
    }

    /// Whether the text is in the file. See [`aulora_screens::Client::kept_notices`].
    pub fn keep(&self, text: &str) -> bool {
        let file = self.at("notices.json");
        file.is_some_and(|file| KeptFile::new(file).write(text))
    }

    /// The reminders that Android may have from an earlier run.
    pub fn reminders(&self) -> Reminders {
        let folder = self.0.as_deref();
        folder.map_or_else(Reminders::default, |folder| {
            ReminderFile::new(folder).read()
        })
    }

    /// Whether the list is in its file. See [`aulora_screens::Client::listed`].
    pub fn list(&self, text: &str) -> bool {
        let folder = self.0.as_deref();
        folder.is_some_and(|folder| ReminderFile::new(folder).write(text))
    }

    /// Android asks only once, and doesn't say whether it has.
    fn has_asked(&self) -> bool {
        self.at("notices.asked").is_some_and(|file| file.exists())
    }

    /// Say it with every question, also with that of a call.
    pub fn asked(&self) {
        if let Some(file) = self.at("notices.asked") {
            let _ = fs::write(file, "");
        }
    }
}

fn manager<'local>(
    env: &mut Env<'local>,
    context: &Context,
) -> Result<NotificationManager<'local>> {
    let name = env.new_string(NOTIFICATION_SERVICE)?;
    let service = context.get_system_service(env, &name)?;
    env.cast_local::<NotificationManager>(service)
}

pub fn allowed(env: &mut Env, context: &Context, files: &Files) -> Result<Allowed> {
    Ok(if manager(env, context)?.are_notifications_enabled(env)? {
        Allowed::Yes
    } else if since(33) && !files.has_asked() {
        Allowed::NotAsked
    } else {
        // Before Android 13 nobody is asked, and only the settings turn it on again.
        Allowed::No
    })
}

/// How many milliseconds the phone's clocks are ahead of UTC at a moment. Android's C library
/// knows the same zones as its Java, follows someone who travels, and needs no `Env`.
#[cfg(unix)]
#[allow(
    clippy::useless_conversion,
    clippy::unnecessary_fallible_conversions,
    reason = "both have 32 bits on some phones"
)]
pub fn offset(at: i64) -> i64 {
    // After 2038 those phones know no more than what counts at its beginning.
    let seconds = libc::time_t::try_from(at.div_euclid(1000)).unwrap_or(libc::time_t::MAX);
    let mut there = MaybeUninit::<libc::tm>::zeroed();
    // SAFETY: both places are valid until it returns, and it keeps neither.
    let found = unsafe { libc::localtime_r(&seconds, there.as_mut_ptr()) };
    if found.is_null() {
        return 0;
    }
    // SAFETY: it has just been filled in, and began as zeros, which are valid for all of it.
    let there = unsafe { there.assume_init() };
    i64::from(there.tm_gmtoff) * 1000
}

/// The tests of this crate are compiled on Windows too, whose C library says it in another way.
#[cfg(not(unix))]
pub fn offset(_at: i64) -> i64 {
    0
}

/// How many minutes the local time is ahead of UTC.
pub fn zone(unix: i64) -> i32 {
    i32::try_from(offset(unix) / 60_000).unwrap_or_default()
}

/// What the zone is called, such as `Europe/Berlin`.
pub fn zone_name(env: &mut Env) -> Result<String> {
    TimeZone::get_default(env)?.get_id(env)?.try_to_string(env)
}

/// The region that somebody has chosen, such as `de-DE`, for how they write numbers.
pub fn region(env: &mut Env) -> Result<String> {
    Locale::get_default(env)?
        .to_language_tag(env)?
        .try_to_string(env)
}

/// What every intent of our own notices carries. It is made once for each installation, and stays
/// out of backups. Nothing if the phone can't keep it: then a notice only opens the app.
///
/// Android shows the content of a [`PendingIntent`] to nobody, neither the app that sends it nor
/// one that may read all notices.
fn secret(env: &mut Env, context: &Context) -> Option<String> {
    let file = app::private_folder(env, context)?.join(SECRET_FILE);
    let is_whole = |text: &String| text.len() == 64;
    if let Some(kept) = fs::read_to_string(&file).ok().filter(is_whole) {
        return Some(kept);
    }
    let new = app::random::<32>()?;
    let new = new.map(|byte| format!("{byte:02x}")).concat();
    replace(&file, new.as_bytes()).ok()?;
    Some(new)
}

/// Whether this intent is one of ours. A web page can open the app with any other.
fn is_ours(env: &mut Env, context: &Context, intent: &Intent) -> Result<bool> {
    let said = extra(env, intent, EXTRA_SECRET)?;
    Ok(said.is_some() && said == secret(env, context))
}

/// Where a touch leads, if this intent is from a notice of ours. Any app can send one that looks
/// like it, and nothing of that counts.
///
/// The text that Google showed by itself can't have the secret. It only ever leads to what the
/// person's own server says about the push, and never into a call.
pub fn touched(env: &mut Env, context: &Context, intent: &Intent) -> Result<Option<Touch>> {
    // Android gives the same intent again to someone who comes back from the list of apps.
    const FROM_HISTORY: jint = 0x10_0000;
    if intent.get_flags(env)? & FROM_HISTORY != 0 {
        return Ok(None);
    }
    if is_ours(env, context, intent)?
        && let Some((id, place)) = named(env, intent)?
    {
        let answers = extra(env, intent, EXTRA_ANSWER)?.is_some();
        return Ok(Some(if answers {
            Touch::Answer(id, place)
        } else {
            Touch::Notice(id, place)
        }));
    }
    let server = extra(env, intent, EXTRA_SERVER)?;
    let wake = extra(env, intent, EXTRA_WAKE)?;
    Ok(server.map(|server| Touch::Push(server, wake.and_then(Id::new))))
}

/// Which notice this intent is from, and where that leads. Ask [`touched`] about one that others
/// can send too.
pub fn named(env: &mut Env, intent: &Intent) -> Result<Option<(String, Option<Place>)>> {
    let Some(id) = extra(env, intent, EXTRA_ID)? else {
        return Ok(None);
    };
    let place = extra(env, intent, EXTRA_PLACE)?;
    Ok(Some((
        id,
        place.and_then(|text| serde_json::from_str(&text).ok()),
    )))
}

pub fn extra(env: &mut Env, intent: &Intent, name: &str) -> Result<Option<String>> {
    let name = env.new_string(name)?;
    let found = intent.get_char_sequence_extra(env, &name)?;
    if found.is_null() {
        return Ok(None);
    }
    Ok(Some(aulora_ui_android::widgets::to_string(env, &found)?))
}

/// Everything that the client wants of the system.
pub fn carry_out(env: &mut Env, app: &App, alert: Alert) -> Result<()> {
    let context = app.context();
    match alert {
        Alert::Hide(id) => hide(env, context, &id),
        Alert::HideAll(begins) => hide_those(env, context, |id| id.starts_with(&begins)),
        Alert::HideOthers(begins) => {
            // Android keeps alarms that nobody can list. They ask before they show anything.
            app.reminders().sweep(env);
            hide_those(env, context, |id| is_left_over(id, &begins))
        }
        Alert::Show(notice) => show(env, context, &notice),
        Alert::Later(at, notice) => reminders::give(env, context, app.reminders(), at, &notice),
        Alert::TakeBack(id) => reminders::take_back(env, context, app.reminders(), &id),
        Alert::Done(wake, outcome) => {
            let said = if outcome == Outcome::Unreachable {
                show_unknown(env, context)
            } else {
                Ok(())
            };
            app.woke(wake.as_ref());
            said
        }
        Alert::AskPermission => ask(env, app),
        Alert::OpenSettings => open_settings(env, context),
        Alert::FindAddress => find(env),
        Alert::DropAddress => {
            FirebaseMessaging::get_instance(env)?.delete_token(env)?;
            Ok(())
        }
        Alert::Register(at) => unified::register(env, context, &at),
        Alert::Unregister(at) => unified::unregister(env, context, &at),
        // The app does the first two itself. Android puts a dot on the icon by itself, and has no
        // number for it. The others are only for iPhones.
        Alert::Keep(_)
        | Alert::List(_)
        | Alert::Look
        | Alert::Badge(_)
        | Alert::Ledger { .. }
        | Alert::TookIn { .. } => Ok(()),
    }
}

fn ask(env: &mut Env, app: &App) -> Result<()> {
    let Some(host) = app.activity() else {
        return Ok(());
    };
    if !since(33) {
        return open_settings(env, app.context());
    }
    let permission = env.new_string(PERMISSION)?;
    let all = JObjectArray::<JString>::new(env, 1, &permission)?;
    host.activity.request_permissions(env, &all, 1)?;
    app.notice_files().asked();
    Ok(())
}

fn open_settings(env: &mut Env, context: &Context) -> Result<()> {
    // The app's context has no window of its own to open it in.
    const FLAG_ACTIVITY_NEW_TASK: jint = 0x1000_0000;
    let action = env.new_string("android.settings.APP_NOTIFICATION_SETTINGS")?;
    let name = env.new_string("android.provider.extra.APP_PACKAGE")?;
    let package = context.get_package_name(env)?;
    let intent = Intent::new(env)?
        .set_action(env, &action)?
        .put_text(env, &name, &package)?
        .add_flags(env, FLAG_ACTIVITY_NEW_TASK)?;
    context.start_activity(env, &intent)
}

/// Asks Google where it finds this phone. Without a Firebase project in the package, or without
/// Google's services on the phone, it can't say.
fn find(env: &mut Env) -> Result<()> {
    let asked = FirebaseMessaging::get_instance(env)
        .and_then(|messaging| messaging.get_token(env))
        .and_then(|task| {
            let listener = TokenListener::new(env, 0, 0)?;
            task.add_on_complete_listener(env, &listener)
        });
    if asked.is_err() {
        env.exception_clear();
        // Later, because the client is being asked right now.
        let mut waiting = WAITING.lock().unwrap_or_else(PoisonError::into_inner);
        waiting.heard.push_back(Heard::Address(None));
    }
    Ok(())
}

pub fn hide(env: &mut Env, context: &Context, id: &str) -> Result<()> {
    let tag = env.new_string(id)?;
    manager(env, context)?.cancel(env, &tag, 0)
}

fn hide_those(env: &mut Env, context: &Context, is_gone: impl Fn(&str) -> bool) -> Result<()> {
    let manager = manager(env, context)?;
    let there = manager.get_active_notifications(env)?;
    for at in 0..there.len(env)? {
        let tag = there.get_element(env, at)?.get_tag(env)?;
        // Such as the one of a call that goes on.
        if tag.is_null() {
            continue;
        }
        if is_gone(&tag.try_to_string(env)?) {
            manager.cancel(env, &tag, 0)?;
        }
    }
    Ok(())
}

/// The person looks at the app, so nothing has to say that there is something.
pub fn hide_unknown(env: &mut Env, context: &Context) -> Result<()> {
    hide(env, context, UNKNOWN)
}

/// Android makes a channel once, and from then on it belongs to the person.
fn channel<'local>(
    env: &mut Env<'local>,
    manager: &NotificationManager,
    kind: Kind,
) -> Result<JString<'local>> {
    let (id, name, importance) = match kind {
        Kind::Ring => (RINGS, "Incoming calls", IMPORTANCE_HIGH),
        Kind::Message => (MESSAGES, "Messages", IMPORTANCE_DEFAULT),
        _ => (MENTIONS, "For you", IMPORTANCE_HIGH),
    };
    let id = env.new_string(id)?;
    let name = env.new_string(name)?;
    let channel = NotificationChannel::new(env, &id, &name, importance)?;
    if kind == Kind::Ring {
        let sound = RingtoneManager::get_default_uri(env, TYPE_RINGTONE)?;
        let use_of_it = AudioAttributesBuilder::new(env)?
            .set_usage(env, USAGE_NOTIFICATION_RINGTONE)?
            .build(env)?;
        channel.set_sound(env, &sound, &use_of_it)?;
        let old = env.new_string(OLD_CALLS)?;
        if manager.delete_notification_channel(env, &old).is_err() {
            // It stays in Android's settings, and nothing uses it.
            env.exception_clear();
        }
    }
    manager.create_notification_channel(env, &channel)?;
    Ok(id)
}

fn icon(env: &mut Env, context: &Context) -> Result<jint> {
    let name = env.new_string("ic_notice")?;
    let kind = env.new_string("drawable")?;
    let package = context.get_package_name(env)?;
    context
        .get_resources(env)?
        .get_identifier(env, &name, &kind, &package)
}

/// Opens the app, with something about what was touched.
fn opens<'local>(
    env: &mut Env<'local>,
    context: &Context,
    id: &str,
    extras: &[(&str, &str)],
) -> Result<PendingIntent<'local>> {
    let intent = leads::<MainActivity>(env, context, id, extras)?;
    PendingIntent::get_activity(env, context, 0, &intent, FLAGS)
}

/// An intent for one of our own classes. Two with another `id` are two for Android.
pub fn leads<'local, T: Reference>(
    env: &mut Env<'local>,
    context: &Context,
    id: &str,
    extras: &[(&str, &str)],
) -> Result<Intent<'local>> {
    let class = env.new_string(T::class_name().to_string())?;
    let action = env.new_string(format!("{OPEN}{id}"))?;
    let mut intent = Intent::new(env)?
        .set_class_name(env, context, &class)?
        .set_action(env, &action)?;
    for (name, value) in extras {
        let (name, value) = (env.new_string(name)?, env.new_string(value)?);
        intent = intent.put_text(env, &name, &value)?;
    }
    if let Some(secret) = secret(env, context) {
        let (name, value) = (env.new_string(EXTRA_SECRET)?, env.new_string(secret)?);
        intent = intent.put_text(env, &name, &value)?;
    }
    Ok(intent)
}

pub fn show(env: &mut Env, context: &Context, notice: &Notice) -> Result<()> {
    let manager = manager(env, context)?;
    let channel = channel(env, &manager, notice.kind)?;
    let place = serde_json::to_string(&notice.place).unwrap_or_default();
    let extras = [(EXTRA_ID, notice.id.as_str()), (EXTRA_PLACE, &place)];
    let open = opens(env, context, &notice.id, &extras)?;
    let mut body = notice.body.clone();
    if let Some(at) = notice.when {
        let at = DateUtils::format_date_time(env, context, at, SHOW_TIME_AND_DAY)?;
        let at = at.try_to_string(env)?;
        body = if body.is_empty() {
            at
        } else {
            format!("{body} {at}")
        };
    }
    let (title, body) = (env.new_string(&notice.title)?, env.new_string(body)?);
    let icon = icon(env, context)?;
    let group = env.new_string(&notice.group)?;
    // A long message can be unfolded.
    let style = BigTextStyle::new(env)?.big_text(env, &body)?;
    let mut builder = NotificationBuilder::new(env, context, &channel)?
        .set_small_icon(env, icon)?
        .set_color(env, COLOR)?
        .set_content_title(env, &title)?
        .set_content_text(env, &body)?
        .set_style(env, &style)?
        .set_group(env, &group)?
        .set_content_intent(env, &open)?
        .set_auto_cancel(env, true)?;
    let category = env.new_string(match notice.cue {
        Some(Cue::Ring) => "call",
        _ => "msg",
    })?;
    builder = builder.set_category(env, &category)?;
    if notice.cue.is_none() {
        // Only the notice of a whole group may be heard, and there is none.
        builder = builder.set_group_alert_behavior(env, GROUP_ALERT_SUMMARY)?;
    }
    if let Some(until) = notice.until {
        let left = until - app::unix();
        builder = builder.set_timeout_after(env, left.max(1))?;
    }
    if notice.kind == Kind::Ring {
        for (name, button) in answers(env, context, notice, &place)? {
            let name = env.new_string(name)?;
            let image = Icon::create_with_resource(env, context, icon)?;
            let action = NotificationActionBuilder::new(env, &image, &name, &button)?.build(env)?;
            builder = builder.add_action(env, &action)?;
        }
    }
    let shown = builder.build(env)?;
    if notice.cue == Some(Cue::Ring) {
        let flags = shown.flags(env)?;
        shown.set_flags(env, flags | FLAG_INSISTENT)?;
    }
    let tag = env.new_string(&notice.id)?;
    manager.notify_tagged(env, &tag, 0, &shown)
}

/// The buttons of a call that rings.
fn answers<'local>(
    env: &mut Env<'local>,
    context: &Context,
    notice: &Notice,
    place: &str,
) -> Result<[(&'static str, PendingIntent<'local>); 2]> {
    let own = [(EXTRA_ID, notice.id.as_str()), (EXTRA_PLACE, place)];
    let declines = leads::<NoticeReceiver>(env, context, &notice.id, &own)?;
    let declines = PendingIntent::get_broadcast(env, context, 0, &declines, FLAGS)?;
    let answers = [own[0], own[1], (EXTRA_ANSWER, "yes")];
    let answers = opens(env, context, &format!("answer {}", notice.id), &answers)?;
    Ok([("Decline", declines), ("Answer", answers)])
}

/// Google wants something to be shown for each push that wakes the phone.
fn show_unknown(env: &mut Env, context: &Context) -> Result<()> {
    let manager = manager(env, context)?;
    let channel = channel(env, &manager, Kind::Message)?;
    let open = opens(env, context, UNKNOWN, &[])?;
    let icon = icon(env, context)?;
    let title = env.new_string("Aulora")?;
    let body = env.new_string("There is something new. Your server didn’t answer.")?;
    let shown = NotificationBuilder::new(env, context, &channel)?
        .set_small_icon(env, icon)?
        .set_color(env, COLOR)?
        .set_content_title(env, &title)?
        .set_content_text(env, &body)?
        .set_content_intent(env, &open)?
        .set_auto_cancel(env, true)?
        .build(env)?;
    let tag = env.new_string(UNKNOWN)?;
    manager.notify_tagged(env, &tag, 0, &shown)
}
