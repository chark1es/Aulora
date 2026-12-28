//! Serves the adapter to the real 1.x clients in `client/`: `serve <port> <name>`.
//! Prints its origin, then renames the workspace for every line on stdin.
#[path = "../tests/support/mod.rs"]
mod support;

use aulora_legacy::{Limits, router};
use tokio::{net::TcpListener, sync::watch};

#[tokio::main]
async fn main() {
    // Only the port and a synthetic name are read, on loopback.
    // nosemgrep: rust.lang.security.args.args
    let mut args = std::env::args().skip(1);
    let port = args.next().and_then(|port| port.parse().ok()).unwrap_or(0);
    let name = args.next().unwrap_or_else(|| "Synthetic".into());
    let (sender, config) = watch::channel(support::config(&name));
    let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    println!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for name in std::io::stdin().lines().map_while(Result::ok) {
            sender.send_replace(support::config(&name));
        }
    });
    axum::serve(listener, router(&config, Limits::default()))
        .await
        .unwrap();
}
