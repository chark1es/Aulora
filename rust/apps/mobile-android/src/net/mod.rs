//! One background thread for everything that can take a while: requests, live
//! connections, pauses, and the sealed file with the sign-ins. It carries out what
//! `client` decides, and hands what happened to the main thread.

mod trust;
mod vault;

use std::{
    collections::BTreeMap,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    process::abort,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::SeqCst},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::Duration,
};

use aulora_account::net::{End, Server};
use aulora_api_client::{Gate, Origin, check};
use jni::{
    Env, JavaVM,
    errors::{Error, Result},
    refs::{Global, LoaderContext, Reference},
};
use tokio::{
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    task::{AbortHandle, LocalSet, spawn_local},
    time::sleep,
};

pub use self::trust::report;
use self::{trust::AndroidTrust, vault::Vault};
use crate::{
    android::*,
    client::{Do, Event, Timer, VERSION},
};

const THREAD: &str = "network";

/// The main thread's end.
pub struct Net {
    orders: UnboundedSender<Do>,
    events: Receiver<Event>,
    posted: Arc<AtomicBool>,
}

impl Net {
    /// `folder` is private to the app and left out of backups. Without one, nothing is
    /// kept.
    pub fn start(env: &mut Env, folder: Option<&Path>) -> Result<Self> {
        load_bindings(env)?;
        let looper = Looper::get_main_looper(env)?;
        let handler = Handler::new(env, &looper)?;
        let notice = NetNotice::new(env, 0, 0)?;
        let (orders, received) = unbounded_channel();
        let (sender, events) = channel();
        let posted = Arc::<AtomicBool>::default();
        let desk = Desk {
            events: sender,
            posted: posted.clone(),
            handler: env.new_global_ref(&handler)?,
            notice: env.new_global_ref(&notice)?,
        };
        let file = folder.map(|folder| folder.join("accounts"));
        thread::Builder::new()
            .name(THREAD.into())
            .spawn(move || {
                // Without this thread nothing ever happens again, so a crash that Android
                // reports is better than an app that hangs.
                let ran = catch_unwind(AssertUnwindSafe(|| run(received, desk, file)));
                if !matches!(ran, Ok(true)) {
                    abort();
                }
            })
            .map_err(|_| Error::NullPtr("network thread"))?;
        Ok(Self {
            orders,
            events,
            posted,
        })
    }

    pub fn order(&self, order: Do) {
        // The thread lives as long as the process.
        let _ = self.orders.send(order);
    }

    /// What happened since the last call, for the notice that was posted about it.
    pub fn events(&self) -> Vec<Event> {
        // First, so that whatever comes from now on posts another one.
        self.posted.store(false, SeqCst);
        self.events.try_iter().collect()
    }
}

/// Looks up every class that the background thread uses, on the main thread and before
/// it starts. A thread that Rust made only finds Android's own classes, and a name that is
/// wrong shows at once and not in the middle of a connection.
fn load_bindings(env: &mut Env) -> Result<()> {
    macro_rules! load {
        ($($class:ident),* $(,)?) => {
            $(<$class as Reference>::lookup_class(env, &LoaderContext::default())?;)*
        };
    }
    load!(
        AlgorithmParameterSpec,
        ByteArrayInputStream,
        Certificate,
        CertificateFactory,
        Cipher,
        GcmParameterSpec,
        Handler,
        InputStream,
        Key,
        KeyGenParameterSpec,
        KeyGenParameterSpecBuilder,
        KeyGenerator,
        KeyStore,
        LoadStoreParameter,
        NetNotice,
        Runnable,
        SecretKey,
        TrustManager,
        TrustManagerFactory,
        X509Certificate,
        X509TrustManager,
        X509TrustManagerExtensions,
    );
    Ok(())
}

/// The background thread's end.
struct Desk {
    events: Sender<Event>,
    /// Whether the main thread already has a notice to look.
    posted: Arc<AtomicBool>,
    handler: Global<Handler<'static>>,
    notice: Global<NetNotice<'static>>,
}

impl Desk {
    fn tell(&self, event: Event) {
        if self.events.send(event).is_err() || self.posted.swap(true, SeqCst) {
            return;
        }
        let posted = with_env(|env| self.handler.post(env, &self.notice));
        if posted != Ok(true) {
            self.posted.store(false, SeqCst);
        }
    }
}

/// Calls Android from this thread. A Java exception ends here, as the names of its class
/// and of the classes of what caused it. There is none if something else went wrong.
fn with_env<T>(call: impl FnOnce(&mut Env) -> Result<T>) -> std::result::Result<T, Vec<String>> {
    let Ok(vm) = JavaVM::singleton() else {
        return Err(Vec::new());
    };
    let result = vm.attach_current_thread(|env| {
        let result = call(env);
        Ok::<_, Error>(match result {
            Ok(found) => Ok(found),
            Err(_) => {
                let names = thrown(env);
                env.exception_clear();
                Err(names.unwrap_or_default())
            }
        })
    });
    result.unwrap_or_else(|_| Err(Vec::new()))
}

fn thrown(env: &mut Env) -> Result<Vec<String>> {
    let mut names = Vec::new();
    let mut next = env.exception_occurred();
    env.exception_clear();
    while let Some(exception) = next.filter(|_| names.len() < 10) {
        let class = env.get_object_class(&exception)?;
        names.push(class.get_name(env)?.try_to_string(env)?);
        let cause = exception.get_cause(env)?;
        next = (!cause.is_null()).then_some(cause);
    }
    Ok(names)
}

/// False if it couldn't begin.
fn run(orders: UnboundedReceiver<Do>, desk: Desk, file: Option<PathBuf>) -> bool {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let Ok(runtime) = runtime else {
        return false;
    };
    let worker = Worker {
        desk: Rc::new(desk),
        vault: Vault::new(file),
        servers: BTreeMap::new(),
        sockets: BTreeMap::new(),
        timers: BTreeMap::new(),
    };
    LocalSet::new().block_on(&runtime, worker.serve(orders));
    true
}

struct Worker {
    desk: Rc<Desk>,
    vault: Vault,
    /// By origin. Each has connections that later requests use again.
    servers: BTreeMap<String, Rc<Server>>,
    /// Where to put the frames for a live connection. Dropping it closes that.
    sockets: BTreeMap<u64, UnboundedSender<String>>,
    timers: BTreeMap<Timer, AbortHandle>,
}

impl Worker {
    async fn serve(mut self, mut orders: UnboundedReceiver<Do>) {
        while let Some(order) = orders.recv().await {
            self.carry_out(order);
        }
    }

    fn server(&mut self, origin: &Origin) -> Option<Rc<Server>> {
        if let Some(server) = self.servers.get(origin.as_str()) {
            return Some(server.clone());
        }
        let agent = format!("Aulora/{VERSION} (Android)");
        let server = Rc::new(Server::new(origin.clone(), &agent, AndroidTrust::new)?);
        self.servers
            .insert(origin.as_str().to_owned(), server.clone());
        Some(server)
    }

    fn carry_out(&mut self, order: Do) {
        let desk = self.desk.clone();
        match order {
            // Neither takes longer than Android's key store does, and nothing else
            // should happen before it is done.
            Do::Recall => desk.tell(Event::Recalled(self.vault.read())),
            Do::Keep { ticket, saved } => {
                let kept = self.vault.write(&saved);
                desk.tell(Event::Saved { ticket, kept });
            }
            Do::Check { ticket, origin } => {
                let server = self.server(&origin);
                spawn_local(async move {
                    let (gate, refused) = match server {
                        Some(server) => {
                            let gate = check(&*server, VERSION).await;
                            (gate, server.refused())
                        }
                        None => (Gate::Offline, None),
                    };
                    desk.tell(Event::Checked {
                        ticket,
                        gate,
                        refused,
                    });
                });
            }
            Do::Send {
                ticket,
                origin,
                token,
                ask,
            } => {
                let server = self.server(&origin);
                spawn_local(async move {
                    let (reply, refused) = match server {
                        Some(server) => {
                            let reply = server.ask(&ask, token.as_ref()).await;
                            let refused = server.refused().filter(|_| reply.is_none());
                            (reply, refused)
                        }
                        None => (None, None),
                    };
                    desk.tell(Event::Replied {
                        ticket,
                        reply,
                        refused,
                    });
                });
            }
            Do::Open {
                socket,
                origin,
                token,
            } => {
                let (frames, waiting) = unbounded_channel();
                self.sockets.insert(socket, frames);
                let server = self.server(&origin);
                spawn_local(async move {
                    let end = match server {
                        Some(server) => {
                            let received = |frame| desk.tell(Event::Received { socket, frame });
                            server.live(&token, waiting, received).await
                        }
                        None => End::Closed(None),
                    };
                    match end {
                        End::Asked => {}
                        End::Closed(refused) => {
                            desk.tell(Event::Closed { socket, refused });
                        }
                        End::Unauthorized => desk.tell(Event::Unauthorized { socket }),
                    }
                });
            }
            Do::Frame { socket, text } => {
                if let Some(frames) = self.sockets.get(&socket) {
                    // It says by itself when it has ended.
                    let _ = frames.send(text);
                }
            }
            Do::Close { socket } => {
                self.sockets.remove(&socket);
            }
            Do::Wake { timer, after } => {
                let woken = spawn_local(async move {
                    sleep(Duration::from_millis(after)).await;
                    desk.tell(Event::Woke(timer));
                });
                if let Some(earlier) = self.timers.insert(timer, woken.abort_handle()) {
                    earlier.abort();
                }
            }
            // The main thread does this itself.
            Do::Browse(_) => {}
        }
        self.sockets.retain(|_, frames| !frames.is_closed());
    }
}
