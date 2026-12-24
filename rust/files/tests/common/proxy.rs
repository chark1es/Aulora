//! A TCP proxy in front of Postgres that can cut a connection at `COMMIT`.

use super::{Env, Faults, options, policy};
use aulora_files::{Files, Probe};
use sqlx::postgres::{PgPoolOptions, PgSslMode};
use std::{
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Semaphore,
};

#[derive(Clone, Copy, Debug)]
pub enum Cut {
    /// The server commits; the client never hears.
    Delivered,
    /// The server never gets the COMMIT and sees the connection close.
    Dropped,
    /// The client loses the connection while the server still holds the
    /// transaction open, until `release`.
    Held,
}

struct Shared {
    server: SocketAddr,
    armed: Mutex<Option<Cut>>,
    released: Semaphore,
    /// New connections are accepted and then never answered.
    stalled: AtomicBool,
}

#[derive(Clone)]
pub struct Proxy {
    pub address: SocketAddr,
    shared: Arc<Shared>,
}

impl Proxy {
    pub async fn start(server: SocketAddr) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let shared = Arc::new(Shared {
            server,
            armed: Mutex::new(None),
            released: Semaphore::new(0),
            stalled: AtomicBool::new(false),
        });
        let accepting = shared.clone();
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                tokio::spawn(relay(client, accepting.clone()));
            }
        });
        Self { address, shared }
    }

    /// Cut whichever connection sends the next COMMIT.
    pub fn arm(&self, cut: Cut) {
        *self.shared.armed.lock().unwrap() = Some(cut);
    }

    pub fn fired(&self) -> bool {
        self.shared.armed.lock().unwrap().is_none()
    }

    pub fn stall(&self) {
        self.shared.stalled.store(true, SeqCst);
    }

    pub fn release(&self) {
        self.shared.released.add_permits(1);
    }
}

/// A `Files` whose database connections run through a new proxy.
pub async fn through(env: &Env, connections: u32) -> (Proxy, Files<Faults>) {
    let direct = options(&env.database);
    let server = format!("{}:{}", direct.get_host(), direct.get_port());
    let server = tokio::net::lookup_host(server).await.unwrap().next();
    let proxy = Proxy::start(server.unwrap()).await;
    let through = direct
        .host("127.0.0.1")
        .port(proxy.address.port())
        .ssl_mode(PgSslMode::Disable);
    let pool = PgPoolOptions::new()
        .max_connections(connections)
        .connect_with(through)
        .await
        .unwrap();
    let (store, keys, clock) = (env.store.clone(), env.keys.clone(), env.clock.clone());
    let files = Files::open(pool, store, keys, clock, policy())
        .await
        .unwrap();
    (proxy, files)
}

/// Cut the connection that sends the publishing COMMIT, then do `after`.
pub fn cutting(proxy: &Proxy, cut: Cut, after: impl Fn(&Proxy) + Send + Sync + 'static) -> Probe {
    let proxy = proxy.clone();
    Arc::new(move |point| {
        if point == "before_commit" {
            proxy.arm(cut);
            after(&proxy);
        }
        Box::pin(async {})
    })
}

async fn relay(mut client: TcpStream, shared: Arc<Shared>) {
    if shared.stalled.load(SeqCst) {
        std::future::pending::<()>().await;
    }
    let Ok(mut server) = TcpStream::connect(shared.server).await else {
        return;
    };
    let (mut up, mut down) = (vec![0; 1 << 16], vec![0; 1 << 16]);
    loop {
        tokio::select! {
            read = client.read(&mut up) => {
                let Ok(length @ 1..) = read else { return };
                if up[..length].windows(7).any(|w| w == b"COMMIT\0") {
                    let cut = shared.armed.lock().unwrap().take();
                    if let Some(cut) = cut {
                        return sever(cut, client, server, &up[..length], &shared).await;
                    }
                }
                if server.write_all(&up[..length]).await.is_err() {
                    return;
                }
            }
            read = server.read(&mut down) => {
                let Ok(length @ 1..) = read else { return };
                if client.write_all(&down[..length]).await.is_err() {
                    return;
                }
            }
        }
    }
}

async fn sever(cut: Cut, client: TcpStream, mut server: TcpStream, commit: &[u8], shared: &Shared) {
    match cut {
        Cut::Delivered => {
            // The reply proves the commit happened before the client is cut.
            if server.write_all(commit).await.is_ok() {
                let _ = server.read(&mut [0; 1024]).await;
            }
            drop(client);
        }
        Cut::Dropped => {}
        Cut::Held => {
            drop(client);
            if let Ok(permit) = shared.released.acquire().await {
                permit.forget();
            }
        }
    }
}
