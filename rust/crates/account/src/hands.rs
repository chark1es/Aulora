//! The network's [`thread`](crate::thread) for a computer, with another one for the key store.
//! That one can wait for a person, and no connection should end because of it.

use std::{
    io,
    sync::{Arc, mpsc},
    thread::Builder,
};

use aulora_storage::SecretVault;
use rustls::crypto::CryptoProvider;

use crate::{
    Do, Event, Saved, Unopened,
    net::Trust,
    thread::{self, Net},
    vault::Vault,
};

/// Another thread has something for the app.
pub(crate) enum Source {
    /// See [`Hands::events`].
    Network,
    KeyStore(Event),
}

pub(crate) enum Hands {
    Threads {
        network: Net,
        keys: mpsc::Sender<Do>,
    },
    /// Nothing is carried out. A test takes the orders and says what came of them.
    #[cfg(any(test, feature = "fixtures"))]
    Played(std::cell::RefCell<Vec<Do>>),
}

/// The network's thread has nothing to do with the sign-ins here.
struct Elsewhere;

impl thread::Vault for Elsewhere {
    fn read(&mut self) -> Result<Saved, Unopened> {
        Err(Unopened::Busy)
    }
    fn write(&mut self, _: &Saved) -> bool {
        false
    }
}

impl Hands {
    pub fn start<V: SecretVault + 'static, T: Trust + 'static>(
        version: &'static str,
        agent: String,
        trust: fn(&CryptoProvider) -> T,
        vault: Vault<V>,
        tell: Arc<dyn Fn(Source) + Send + Sync>,
    ) -> io::Result<Self> {
        let wake = tell.clone();
        let wake = move || {
            wake(Source::Network);
            true
        };
        let network = Net::start(version, agent, || Elsewhere, trust, wake)?;
        let (keys, orders) = mpsc::channel();
        Builder::new()
            .name("sign-ins".into())
            .spawn(move || serve(vault, orders, &*tell))?;
        Ok(Self::Threads { network, keys })
    }

    /// Leaves out [`Do::Browse`], which is the app's.
    pub fn carry_out(&self, order: Do) {
        match (self, order) {
            // The thread lives as long as this does.
            (Self::Threads { keys, .. }, order @ (Do::Recall | Do::Keep { .. })) => {
                drop(keys.send(order));
            }
            (Self::Threads { network, .. }, order) => network.order(order),
            #[cfg(any(test, feature = "fixtures"))]
            (Self::Played(orders), order) => orders.borrow_mut().push(order),
        }
    }

    /// What the network brought since the last call, but not more than `most`. Whether others
    /// may wait: then ask again.
    pub fn events(&self, most: usize) -> (Vec<Event>, bool) {
        match self {
            Self::Threads { network, .. } => network.some_events(most),
            #[cfg(any(test, feature = "fixtures"))]
            Self::Played(_) => (vec![], false),
        }
    }
}

fn serve<V: SecretVault>(mut vault: Vault<V>, orders: mpsc::Receiver<Do>, tell: &dyn Fn(Source)) {
    for order in orders {
        match order {
            Do::Recall => tell(Source::KeyStore(Event::Recalled(vault.read()))),
            Do::Keep { ticket, saved } => {
                let kept = vault.write(&saved);
                tell(Source::KeyStore(Event::Saved { ticket, kept }));
            }
            _ => {}
        }
    }
}
