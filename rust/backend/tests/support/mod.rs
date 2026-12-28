//! A server on a database of its own. Features use this for their tests too.
#![allow(dead_code)]
pub mod authority;
pub mod office;

use aulora_api::{Call, Client, Command, Id, Server};
use aulora_backend::{
    Caller, Clock, Env, HttpClient, Module, Outbound, Request, Sending, Settings, State,
    Unreachable, new_id, start, token_hash,
};
use futures_util::{SinkExt, StreamExt};
use sqlx::{AssertSqlSafe, PgPool};
use std::{
    io::Write as _,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering},
    },
    time::Duration,
};
use tokio::net::TcpStream;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

pub const ORIGIN: &str = "https://team.example";
pub const NOW: i64 = 1_800_000_000_000;
/// Public test material: 32 zero bytes.
pub const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

/// No test reaches the network, unless it brings an answer of its own.
struct Nobody;
impl HttpClient for Nobody {
    fn send(&self, _: Request) -> Sending<'_> {
        Box::pin(async { Err(Unreachable) })
    }
}

pub struct Fixture {
    pub state: State,
    pub address: String,
    clock: Arc<AtomicI64>,
    admin: PgPool,
    database: String,
}

/// Longer than any test takes that CI runs with the others.
const LONGEST: Duration = Duration::from_secs(5 * 60);

/// Ends the whole program if this test still runs after [`LONGEST`], and says which one it was.
/// Otherwise the job would run until its own limit, and its log would name nobody. It ends with
/// the test's runtime. Whatever sets up a database for a test calls it.
pub fn watch() {
    // Those that are `ignore`d take long, and are asked for by themselves.
    if std::env::args().any(|arg| arg.ends_with("ignored")) {
        return;
    }
    // The harness names the thread of a test after it.
    let name = std::thread::current().name().unwrap_or("a test").to_owned();
    tokio::spawn(async move {
        tokio::time::sleep(LONGEST).await;
        // The harness keeps back what `eprintln` prints, but not this.
        let minutes = LONGEST.as_secs() / 60;
        let _ = writeln!(
            std::io::stderr(),
            "\n{name} hangs: it runs for {minutes} minutes"
        );
        std::process::exit(101);
    });
}

/// `None` without a test database. CI's quick job always has one.
pub async fn server(modules: Vec<Module>) -> Option<Fixture> {
    server_with(modules, |_| {}).await
}

/// For features that read settings or call other servers.
pub async fn server_with(
    modules: Vec<Module>,
    change: impl FnOnce(&mut Settings),
) -> Option<Fixture> {
    let url = match std::env::var("AULORA_TEST_DATABASE_URL") {
        Ok(url) => url,
        Err(_) => {
            eprintln!("skipped: AULORA_TEST_DATABASE_URL isn't set");
            return None;
        }
    };
    watch();
    let admin = PgPool::connect(&url).await.unwrap();
    let database = format!("test_{:032x}", rand::random::<u128>());
    // Only the generated hexadecimal name goes into the statement.
    sqlx::query(AssertSqlSafe(format!("CREATE DATABASE {database}")))
        .execute(&admin)
        .await
        .unwrap();
    let options = url
        .parse::<sqlx::postgres::PgConnectOptions>()
        .unwrap()
        .database(&database);
    // Few, because many tests run at once. Only a measurement asks for more.
    let connections = std::env::var("AULORA_TEST_CONNECTIONS").ok();
    let connections = connections.map_or(12, |count| count.parse().unwrap());
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(connections)
        .connect_with(options)
        .await
        .unwrap();
    let clock = Arc::new(AtomicI64::new(NOW));
    let mut settings = Settings {
        clock: Clock::Manual(clock.clone()),
        env: Env::default().with("AULORA_ENCRYPTION_KEY", KEY),
        outbound: Outbound::new(Arc::new(Nobody)),
        ..Settings::new(ORIGIN)
    };
    change(&mut settings);
    let (router, state) = start(pool, settings, modules).await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let service = router.into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
    Some(Fixture {
        state,
        address,
        clock,
        admin,
        database,
    })
}

impl Fixture {
    pub fn now(&self) -> i64 {
        self.clock.load(Ordering::SeqCst)
    }
    pub fn advance(&self, ms: i64) {
        self.clock.fetch_add(ms, Ordering::SeqCst);
    }

    /// A new session for the user, who is created if missing. The token is the
    /// session's ID with a prefix.
    pub async fn sign_in(&self, user: &str) -> (Caller, String) {
        sqlx::query("INSERT INTO users (id, created_at) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(user)
            .bind(self.now())
            .execute(self.state.pool())
            .await
            .unwrap();
        let session = new_id(self.now());
        let token = format!("token-{session}");
        sqlx::query(
            "INSERT INTO sessions (id, user_id, token_hash, created_at, expires_at, proven_at,
                proven_by) VALUES ($1, $2, $3, $4, $5, $4, 'password')",
        )
        .bind(session.as_str())
        .bind(user)
        .bind(token_hash(&token))
        .bind(self.now())
        .bind(self.now() + 365 * 24 * 60 * 60 * 1000)
        .execute(self.state.pool())
        .await
        .unwrap();
        let mut db = self.state.pool().acquire().await.unwrap();
        let caller = Caller::authenticate(&mut db, &token, self.now())
            .await
            .unwrap();
        (caller, token)
    }

    pub async fn connect(&self, token: &str) -> Socket {
        Self::connect_to(&self.address, token).await
    }

    /// For a second server on the same database.
    pub async fn connect_to(address: &str, token: &str) -> Socket {
        let mut request = format!("ws://{address}/v2/sync")
            .into_client_request()
            .unwrap();
        let bearer = format!("Bearer {token}").parse().unwrap();
        request.headers_mut().insert("authorization", bearer);
        let (ws, _) = connect_async(request).await.unwrap();
        let mut socket = Socket { ws, epoch: 0 };
        let Some(Server::Welcome { epoch, .. }) = socket.next().await else {
            panic!("no welcome");
        };
        socket.epoch = epoch;
        socket
    }

    /// Which of these words can be read in which column of these tables, as
    /// `word in table.column`. It says nothing else of what is stored. Take words of
    /// at least 16 letters: a short one turns up by chance in a long sealed text.
    pub async fn readable(&self, tables: &[&str], words: &[&str]) -> Vec<String> {
        assert!(words.iter().all(|word| word.len() >= 16), "too short");
        let mut found = Vec::new();
        for table in tables {
            // Bytes come out as hexadecimal digits, so they are looked for as well.
            // The names of the tables are the test's own.
            let sql = format!(
                "SELECT DISTINCT w || ' in {table}.' || c.key
                 FROM {table} t, jsonb_each_text(to_jsonb(t)) c, unnest($1::text[]) w
                 WHERE strpos(lower(c.value), lower(w)) > 0
                    OR strpos(c.value, encode(convert_to(w, 'UTF8'), 'hex')) > 0"
            );
            let hits: Vec<String> = sqlx::query_scalar(AssertSqlSafe(sql))
                .bind(words)
                .fetch_all(self.state.pool())
                .await
                .unwrap();
            found.extend(hits);
        }
        found
    }

    /// Fails if the test has sealed something in a column that its feature hasn't
    /// named with [`Module::sealed`]. A new key would never reach it.
    pub async fn close(self) {
        let unnamed = aulora_backend::unnamed_seals(&self.state).await;
        assert_eq!(unnamed.unwrap(), Vec::<String>::new(), "name these places");
        assert!(
            close(self.state.pool()).await,
            "something in this test still has a connection of the pool, perhaps a variable"
        );
        sqlx::query(AssertSqlSafe(format!(
            "DROP DATABASE {} WITH (FORCE)",
            self.database
        )))
        .execute(&self.admin)
        .await
        .unwrap();
    }
}

/// Longer than a slow machine needs for its last statements.
pub async fn close(pool: &PgPool) -> bool {
    aulora_backend::stopping::close_within(pool, Duration::from_secs(20)).await
}

pub fn call<C: Command>(op: &str, epoch: i64, command: &C) -> Call {
    Call::new(Id::new(op).unwrap(), epoch, command).unwrap()
}

pub struct Socket {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    pub epoch: i64,
}

impl Socket {
    pub async fn send(&mut self, frame: &Client) {
        self.send_text(serde_json::to_string(frame).unwrap()).await;
    }

    /// All at once, so that they arrive together.
    pub async fn send_all(&mut self, frames: &[Client]) {
        for frame in frames {
            let text = serde_json::to_string(frame).unwrap();
            self.ws.feed(Message::Text(text.into())).await.unwrap();
        }
        self.ws.flush().await.unwrap();
    }

    /// Something that no client would send.
    pub async fn send_text(&mut self, text: String) {
        self.ws.send(Message::Text(text.into())).await.unwrap();
    }

    /// The next frame, or `None` once the server has closed the socket.
    pub async fn next(&mut self) -> Option<Server> {
        loop {
            let next = tokio::time::timeout(Duration::from_secs(20), self.ws.next());
            match next.await.expect("the server stayed silent") {
                Some(Ok(Message::Text(text))) => {
                    return Some(serde_json::from_str(&text).unwrap());
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                _ => return None,
            }
        }
    }

    /// Whether nothing arrives for this long.
    pub async fn quiet(&mut self, time: Duration) -> bool {
        let until = tokio::time::Instant::now() + time;
        loop {
            match tokio::time::timeout_at(until, self.ws.next()).await {
                Err(_) => return true,
                Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => {}
                Ok(_) => return false,
            }
        }
    }

    pub async fn subscribe(&mut self, stream: &str, cursor: Option<i64>) {
        let stream = stream.into();
        self.send(&Client::Subscribe { stream, cursor }).await;
    }
}
