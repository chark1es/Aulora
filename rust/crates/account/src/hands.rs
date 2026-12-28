//! Carries out what [`Accounts`](crate::Accounts) decides, for a computer: one thread for the
//! network and its pauses, and one for the key store, which can wait for a person.

use std::{
    collections::BTreeMap,
    io,
    rc::Rc,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use aulora_api::{Code, Failure};
use aulora_api_client::{Gate, Origin, Reply, Secret, check};
use aulora_storage::SecretVault;
use rustls::crypto::CryptoProvider;
use tokio::{
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    task::{AbortHandle, LocalSet, spawn_local},
    time::sleep,
};

use crate::{
    Ask, Do, Event, Timer,
    net::{End, Server, Trust},
    vault::Vault,
};

/// Hands the app what happened, from any thread.
pub(crate) type Tell = Arc<dyn Fn(Event) + Send + Sync>;

enum Order {
    Do(Do),
    /// Ends a session, and says whether it is over.
    Revoke(Revoke, mpsc::Sender<bool>),
}

/// The request that ends an account's own session.
pub(crate) struct Revoke {
    pub ticket: u64,
    pub origin: Origin,
    pub token: Option<Secret>,
    pub ask: Ask,
}

/// The app's end. The threads end once every clone is gone.
#[derive(Clone)]
pub(crate) struct Hands {
    network: UnboundedSender<Order>,
    vault: mpsc::Sender<Do>,
}

impl Hands {
    /// `agent` names the app, its version and the system. `version` is what a server's
    /// minimum is compared with.
    pub fn start<V: SecretVault + 'static, T: Trust + 'static>(
        agent: String,
        version: &'static str,
        trust: fn(&CryptoProvider) -> T,
        vault: Vault<V>,
        tell: Tell,
    ) -> io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let (network, orders) = unbounded_channel();
        let desk = tell.clone();
        thread::Builder::new()
            .name("network".into())
            .spawn(move || {
                let worker = Worker {
                    tell: desk,
                    connect: move |origin| Server::new(origin, &agent, trust),
                    version,
                    servers: BTreeMap::new(),
                    sockets: BTreeMap::new(),
                    timers: BTreeMap::new(),
                };
                LocalSet::new().block_on(&runtime, worker.serve(orders));
            })?;
        let (keep, orders) = mpsc::channel();
        thread::Builder::new()
            .name("sign-ins".into())
            .spawn(move || serve_vault(vault, orders, &tell))?;
        Ok(Self {
            network,
            vault: keep,
        })
    }

    /// Leaves out [`Do::Browse`], which is the app's.
    pub fn carry_out(&self, order: Do) {
        // Both threads live as long as this does.
        match order {
            Do::Recall | Do::Keep { .. } => drop(self.vault.send(order)),
            Do::Browse(_) => {}
            order => drop(self.network.send(Order::Do(order))),
        }
    }

    /// Waits until the server has answered, or didn't in time. False if the session may
    /// still be there. The answer goes to the app too.
    pub fn revoke(&self, revoke: Revoke) -> bool {
        let (done, answer) = mpsc::channel();
        let sent = self.network.send(Order::Revoke(revoke, done));
        sent.is_ok() && answer.recv().unwrap_or(false)
    }
}

fn serve_vault<V: SecretVault>(mut vault: Vault<V>, orders: mpsc::Receiver<Do>, tell: &Tell) {
    for order in orders {
        match order {
            Do::Recall => tell(Event::Recalled(vault.read())),
            Do::Keep { ticket, saved } => {
                let kept = vault.write(&saved);
                tell(Event::Saved { ticket, kept });
            }
            _ => {}
        }
    }
}

/// An event that has to come whatever happens, or an account would wait for ever. This is
/// what the app hears if the work for it breaks off.
struct Owed {
    tell: Tell,
    event: Option<Event>,
}

impl Owed {
    fn new(tell: &Tell, event: Event) -> Self {
        Self {
            tell: tell.clone(),
            event: Some(event),
        }
    }

    /// This happened instead.
    fn pay(mut self, event: Event) {
        self.event = Some(event);
    }

    fn cancel(mut self) {
        self.event = None;
    }
}

impl Drop for Owed {
    fn drop(&mut self) {
        if let Some(event) = self.event.take() {
            (self.tell)(event);
        }
    }
}

struct Worker<C> {
    tell: Tell,
    connect: C,
    version: &'static str,
    /// By origin. Each has connections that later requests use again.
    servers: BTreeMap<String, Rc<Server>>,
    /// Where to put the frames for a live connection. Dropping it closes that.
    sockets: BTreeMap<u64, UnboundedSender<String>>,
    timers: BTreeMap<Timer, AbortHandle>,
}

impl<C: Fn(Origin) -> Option<Server>> Worker<C> {
    async fn serve(mut self, mut orders: UnboundedReceiver<Order>) {
        while let Some(order) = orders.recv().await {
            match order {
                Order::Do(order) => self.carry_out(order),
                Order::Revoke(revoke, done) => self.revoke(revoke, done),
            }
        }
    }

    fn server(&mut self, origin: &Origin) -> Option<Rc<Server>> {
        if let Some(server) = self.servers.get(origin.as_str()) {
            return Some(server.clone());
        }
        let server = Rc::new((self.connect)(origin.clone())?);
        let origin = origin.as_str().to_owned();
        self.servers.insert(origin, server.clone());
        Some(server)
    }

    fn revoke(&mut self, revoke: Revoke, done: mpsc::Sender<bool>) {
        let Revoke {
            ticket,
            origin,
            token,
            ask,
        } = revoke;
        let after = move |reply: Option<&Reply>| {
            let _ = done.send(reply.is_some_and(is_over));
        };
        self.send(ticket, &origin, token, ask, after);
    }

    fn send(
        &mut self,
        ticket: u64,
        origin: &Origin,
        token: Option<Secret>,
        ask: Ask,
        after: impl FnOnce(Option<&Reply>) + 'static,
    ) {
        let server = self.server(origin);
        let nobody = Event::Replied {
            ticket,
            reply: None,
            refused: None,
        };
        let owed = Owed::new(&self.tell, nobody);
        spawn_local(async move {
            let (reply, refused) = match server {
                Some(server) => {
                    let reply = server.ask(&ask, token.as_ref()).await;
                    let refused = server.refused().filter(|_| reply.is_none());
                    (reply, refused)
                }
                None => (None, None),
            };
            after(reply.as_ref());
            owed.pay(Event::Replied {
                ticket,
                reply,
                refused,
            });
        });
    }

    fn carry_out(&mut self, order: Do) {
        match order {
            Do::Check { ticket, origin } => {
                let (server, version) = (self.server(&origin), self.version);
                let offline = Event::Checked {
                    ticket,
                    gate: Gate::Offline,
                    refused: None,
                };
                let owed = Owed::new(&self.tell, offline);
                spawn_local(async move {
                    let Some(server) = server else { return };
                    let gate = check(&*server, version).await;
                    owed.pay(Event::Checked {
                        ticket,
                        gate,
                        refused: server.refused(),
                    });
                });
            }
            Do::Send {
                ticket,
                origin,
                token,
                ask,
            } => self.send(ticket, &origin, token, ask, |_| {}),
            Do::Open {
                socket,
                origin,
                token,
            } => self.open(socket, &origin, token),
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
                let tell = self.tell.clone();
                let woken = spawn_local(async move {
                    sleep(Duration::from_millis(after)).await;
                    tell(Event::Woke(timer));
                });
                if let Some(earlier) = self.timers.insert(timer, woken.abort_handle()) {
                    earlier.abort();
                }
            }
            // `Hands` keeps these.
            Do::Recall | Do::Keep { .. } | Do::Browse(_) => {}
        }
        self.sockets.retain(|_, frames| !frames.is_closed());
    }

    fn open(&mut self, socket: u64, origin: &Origin, token: Secret) {
        let (frames, waiting) = unbounded_channel();
        self.sockets.insert(socket, frames);
        let (server, tell) = (self.server(origin), self.tell.clone());
        let closed = Event::Closed {
            socket,
            refused: None,
        };
        let owed = Owed::new(&self.tell, closed);
        spawn_local(async move {
            let Some(server) = server else { return };
            let received = |frame| tell(Event::Received { socket, frame });
            match server.live(&token, waiting, received).await {
                End::Asked => owed.cancel(),
                End::Closed(refused) => owed.pay(Event::Closed { socket, refused }),
                End::Unauthorized => owed.pay(Event::Unauthorized { socket }),
            }
        });
    }
}

/// Whether this answer to signing out means that the session is gone, also if it was before.
fn is_over(reply: &Reply) -> bool {
    let unknown = |failure: Failure| failure.code == Code::SignInRequired;
    reply.status == 200 || serde_json::from_str(&reply.body).is_ok_and(unknown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_that_breaks_off_still_has_an_outcome() {
        let (sender, told) = mpsc::channel();
        let tell: Tell = Arc::new(move |event| sender.send(event).unwrap());
        let closed = |socket| Event::Closed {
            socket,
            refused: None,
        };
        drop(Owed::new(&tell, closed(1)));
        assert!(matches!(
            told.try_recv(),
            Ok(Event::Closed { socket: 1, .. })
        ));
        Owed::new(&tell, closed(2)).pay(Event::Unauthorized { socket: 2 });
        let paid = told.try_recv();
        assert!(matches!(paid, Ok(Event::Unauthorized { socket: 2 })));
        Owed::new(&tell, closed(3)).cancel();
        assert!(told.try_recv().is_err());
    }

    #[test]
    fn a_session_that_the_server_no_longer_knows_is_over() {
        let reply = |status, body: &str| Reply {
            status,
            body: body.to_owned(),
        };
        assert!(is_over(&reply(200, "null")));
        let failure = Failure {
            code: Code::SignInRequired,
            message: String::new(),
            retry_after_ms: None,
        };
        let failure = serde_json::to_string(&failure).unwrap();
        assert!(is_over(&reply(401, &failure)));
        assert!(!is_over(&reply(502, "<html>")));
    }
}
