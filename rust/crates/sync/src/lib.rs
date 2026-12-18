//! Bounded synthetic client. The same worker drives the desktop and M0b workload.
mod evidence;
mod journal;
mod network;
mod writer;
use anyhow::{Result, bail, ensure};
use aulora_protocol::{Command, Reply, Send};
pub use aulora_protocol::{MAX_BODY, Row};
use futures_util::{SinkExt, StreamExt};
use network::Endpoint;
#[cfg(test)]
use network::Socket;
use std::{
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::{
    sync::mpsc,
    time::{sleep, timeout},
};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

pub fn now() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

pub use journal::State;
type Outbox = Arc<Mutex<journal::Journal>>;

pub const PURGE_FAILED: &str = "Couldn't confirm local data was cleared";

pub enum Update {
    Saved(Row, Option<String>),
    SaveFailed,
    SaveUncertain,
    StorageStalled(bool),
    Reset(Vec<Row>),
    Insert(Row),
    Status(String, State),
    Acknowledged(String),
    SignInRequired,
    Denied,
    PurgeFailed,
    /// True once a session is ready; false while the worker reconnects.
    Online(bool),
}

enum Destination {
    Durable(std::sync::mpsc::SyncSender<writer::Request>),
    Denied,
    Script(mpsc::Sender<(String, String)>),
}

pub struct Live {
    destination: Destination,
    completions: mpsc::Sender<Update>,
    updates: mpsc::Receiver<Update>,
    pub measure: bool,
    pub author: String,
}

impl Live {
    pub fn open() -> Option<Self> {
        let url = std::env::var("M0B_ORIGIN").ok()?;
        let endpoint = Arc::new(Endpoint::load(&url).expect("invalid synthetic endpoint"));
        let dir = std::env::var_os("M0B_STATE").expect("private M0B_STATE required");
        let journal = journal::Journal::open(std::path::Path::new(&dir), url, &endpoint.author)
            .expect("synthetic state directory");
        let outbox = Arc::new(Mutex::new(journal));
        let author = endpoint.author.clone();
        let measure = std::env::var_os("M0B_MEASURE").is_some();
        let (tx, updates) = mpsc::channel(128);
        for update in outbox.lock().unwrap().restore(&author) {
            tx.try_send(update).unwrap();
        }
        Worker {
            tx: tx.clone(),
            cursor: None,
            outbox: outbox.clone(),
            measure,
        }
        .start(endpoint);
        Some(Self {
            destination: Destination::Durable(writer::start(outbox)),
            completions: tx,
            updates,
            measure,
            author,
        })
    }
    /// Starts persistence. Only Saved confirms durability, including after SaveUncertain.
    pub fn submit(&self, body: String) -> Option<String> {
        self.queue(body, None)
    }
    pub fn retry(&self, body: String, id: &str, state: State) -> Option<String> {
        self.queue(body, Some((id, state)))
    }
    fn queue(&self, body: String, replace: Option<(&str, State)>) -> Option<String> {
        if body.trim().is_empty() || body.chars().count() > MAX_BODY || body.contains('\0') {
            return None;
        }
        let id = match replace {
            Some((old, State::Absent)) => old.to_owned(),
            None | Some((_, State::Failed)) => format!("{:032x}", rand::random::<u128>()),
            _ => return None,
        };
        let row = Row {
            seq: 0,
            id: id.clone(),
            body,
            author: self.author.clone(),
        };
        let replace = replace.map(|r| r.0.to_owned());
        let completion = self.completions.clone().try_reserve_owned().ok()?;
        match &self.destination {
            Destination::Durable(writer) => writer
                .try_send(writer::Request {
                    row,
                    replace,
                    notice: self.completions.clone().try_reserve_owned().ok()?,
                    completion,
                })
                .ok()?,
            Destination::Script(commands) => {
                commands.try_send((id.clone(), row.body.clone())).ok()?;
                completion.send(Update::Saved(row, replace));
            }
            Destination::Denied => return None,
        }
        Some(id)
    }
    pub fn next_update(&mut self) -> Option<Update> {
        let update = self.updates.try_recv().ok()?;
        if matches!(update, Update::Denied | Update::PurgeFailed) {
            self.destination = Destination::Denied;
        }
        Some(update)
    }
    /// A client with no worker. Tests drive its updates and read its sends.
    pub fn scripted(author: &str) -> (Self, Script) {
        let (commands, sent) = mpsc::channel(32);
        let (updates_tx, updates) = mpsc::channel(128);
        let live = Self {
            destination: Destination::Script(commands),
            completions: updates_tx.clone(),
            updates,
            measure: false,
            author: author.into(),
        };
        let script = Script {
            updates: updates_tx,
            sent,
        };
        (live, script)
    }
}

/// The worker side of a scripted client.
pub struct Script {
    updates: mpsc::Sender<Update>,
    sent: mpsc::Receiver<(String, String)>,
}

impl Script {
    pub fn push(&self, update: Update) {
        self.updates
            .try_send(update)
            .expect("scripted update queue full");
    }
    /// The next submitted operation ID and body.
    pub fn sent(&mut self) -> Option<(String, String)> {
        self.sent.try_recv().ok()
    }
}

struct Worker {
    tx: mpsc::Sender<Update>,
    cursor: Option<i64>,
    outbox: Outbox,
    measure: bool,
}

async fn write(
    ws: &mut WebSocketStream<impl AsyncRead + AsyncWrite + Unpin>,
    cmd: &Command,
) -> Result<()> {
    let text = serde_json::to_string(cmd)?;
    timeout(Duration::from_secs(3), ws.send(Message::Text(text.into()))).await??;
    Ok(())
}

const READ_LIMIT: Duration = Duration::from_secs(8);

fn refresh_deadline(worker: &Worker, ready: bool, msg: &Option<Reply>) -> bool {
    if !ready {
        return matches!(
            msg,
            Some(Reply::Ready { .. } | Reply::Snapshot { .. } | Reply::Event(_))
        );
    }
    // An ingress may answer Ping itself while the upstream is stalled.
    match msg {
        None => !worker.outbox.lock().unwrap().awaiting_reply(),
        Some(Reply::Event(row)) => Some(row.seq) > worker.cursor,
        Some(Reply::Snapshot { head, .. }) => Some(*head) > worker.cursor,
        Some(Reply::Ready { .. }) => false,
        Some(_) => true,
    }
}

async fn read(
    ws: &mut WebSocketStream<impl AsyncRead + AsyncWrite + Unpin>,
) -> Result<Option<Reply>> {
    match ws.next().await {
        Some(Ok(Message::Text(text))) => Ok(Some(serde_json::from_str(&text)?)),
        Some(Ok(Message::Pong(_))) => Ok(None),
        _ => bail!("disconnected"),
    }
}

impl Worker {
    fn start(mut self, endpoint: Arc<Endpoint>) {
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                if self.measure {
                    let probe = endpoint.clone();
                    tokio::spawn(
                        async move { evidence::probes(&probe).await.expect("probe failed") },
                    );
                    if std::env::var_os("M0B_START").is_some() {
                        let outbox = self.outbox.clone();
                        let updates = self.tx.clone();
                        let author = endpoint.author.clone();
                        tokio::spawn(async move {
                            if let Err(error) = evidence::drive(outbox, updates, author).await {
                                eprintln!("driver-error,{error:#}");
                                std::process::exit(1);
                            }
                        });
                    }
                }
                self.run(&endpoint).await;
            });
        });
    }

    async fn run(&mut self, endpoint: &Endpoint) {
        while !self.tx.is_closed() {
            match self.session(endpoint).await {
                Ok(()) => break,
                Err(err) => match network::auth_failure(&err) {
                    Some(Update::Denied) => {
                        self.deny().await;
                        break;
                    }
                    Some(Update::SignInRequired) => {
                        let _ = self.tx.send(Update::SignInRequired).await;
                        break;
                    }
                    _ => (),
                },
            }
            if self.measure {
                eprintln!("disconnect")
            }
            let _ = self.tx.send(Update::Online(false)).await;
            sleep(Duration::from_millis(rand::random_range(250..750))).await;
        }
    }

    async fn deny(&mut self) {
        self.cursor = None;
        let update = if let Err(error) = self.outbox.lock().unwrap().deny() {
            eprintln!("ERROR: {error:#} after revocation.");
            Update::PurgeFailed
        } else {
            Update::Denied
        };
        let _ = self.tx.send(update).await;
    }

    async fn session(&mut self, endpoint: &Endpoint) -> Result<()> {
        let mut ws = timeout(Duration::from_secs(8), endpoint.connect()).await??;

        let Some(Reply::Welcome { epoch, author }) = timeout(READ_LIMIT, read(&mut ws)).await??
        else {
            bail!("expected welcome")
        };
        ensure!(author == endpoint.author && epoch > 0);
        write(
            &mut ws,
            &Command::Subscribe {
                cursor: self.cursor,
            },
        )
        .await?;
        self.process(ws, epoch).await
    }

    async fn process<S: AsyncRead + AsyncWrite + Unpin>(
        &mut self,
        mut ws: WebSocketStream<S>,
        epoch: i64,
    ) -> Result<()> {
        let mut tick = tokio::time::interval(Duration::from_millis(20));
        // The absolute deadline survives cancellation of read() by outbox ticks.
        let mut deadline = tokio::time::Instant::now() + READ_LIMIT;
        let (mut pinged, mut ready) = (false, false);
        let mut failures = 0;
        let mut retry = Duration::from_millis(100);
        loop {
            let limit = deadline;
            ensure!(tokio::time::Instant::now() < limit, "session timed out");
            let work = async {
                tokio::select! {
                    _=tokio::time::sleep_until(deadline - READ_LIMIT / 2), if ready && !pinged=>{
                        timeout(Duration::from_secs(3), ws.send(Message::Ping(Default::default()))).await??;
                        pinged = true;
                    }
                    msg=read(&mut ws)=>{
                        let msg = msg?;
                        if refresh_deadline(self, ready, &msg) {
                            deadline = tokio::time::Instant::now() + READ_LIMIT;
                            pinged = false;
                        }
                        if let Some(msg) = msg {
                            return self.handle(msg, &mut ready).await;
                        }
                    },
                    _=tick.tick(), if ready=>{
                        let Some(commands)=self.prepare(epoch,&mut failures).await? else {
                            tick.reset_after(retry);
                            retry = (retry * 2).min(Duration::from_secs(5));
                            return Ok(true);
                        };
                        retry = Duration::from_millis(100);
                        self.send_batch(&mut ws, commands).await?;
                    }
                    _=self.tx.closed()=>return Ok(false),
                }
                Ok(true)
            };
            if !tokio::time::timeout_at(limit, work).await?? {
                return Ok(());
            }
        }
    }

    async fn send_batch(
        &self,
        ws: &mut WebSocketStream<impl AsyncRead + AsyncWrite + Unpin>,
        commands: Vec<Command>,
    ) -> Result<()> {
        for command in commands {
            write(ws, &command).await?;
            self.outbox.lock().unwrap().sent(&command, Instant::now());
        }
        Ok(())
    }

    async fn handle(&mut self, msg: Reply, ready: &mut bool) -> Result<bool> {
        match msg {
            Reply::Ready { cursor } => {
                ensure!(!*ready && self.cursor == Some(cursor));
                self.outbox.lock().unwrap().authorize()?;
                *ready = true;
                if self.measure {
                    eprintln!("ready,{cursor}")
                }
                self.tx.send(Update::Online(true)).await?;
            }
            Reply::SignInRequired => {
                self.tx.send(Update::SignInRequired).await?;
                return Ok(false);
            }
            Reply::Denied => {
                self.deny().await;
                return Ok(false);
            }
            msg => self.receive(msg).await?,
        }
        Ok(true)
    }

    async fn prepare(&self, epoch: i64, failures: &mut u8) -> Result<Option<Vec<Command>>> {
        let result = self.outbox.lock().unwrap().due(epoch);
        // The writer retries uncertain saves. Keep polling at 20 ms without clearing a stall.
        if matches!(result, Ok(None)) {
            return Ok(Some(Vec::new()));
        }
        let stalled = *failures >= 2;
        *failures = if result.is_err() {
            failures.saturating_add(1)
        } else {
            0
        };
        if (*failures >= 2) != stalled {
            self.tx.send(Update::StorageStalled(!stalled)).await?;
        }
        Ok(match result {
            Ok(commands) => commands,
            Err(error) => {
                eprintln!("Could not prepare outbox: {error:#}");
                None
            }
        })
    }

    async fn status(&self, id: String, state: State) -> Result<()> {
        if self.outbox.lock().unwrap().resolve(&id, Some(state)) {
            self.tx.send(Update::Status(id, state)).await?;
        }
        Ok(())
    }

    async fn receive(&mut self, msg: Reply) -> Result<()> {
        match msg {
            Reply::Snapshot { head, rows } => {
                ensure!(rows.len() <= 100 && head >= 0);
                self.tx.send(Update::Reset(rows)).await?;
                self.cursor = Some(head);
            }
            Reply::Event(row) => {
                self.event(row).await?;
            }
            Reply::Ack { id, seq } => {
                self.ack(id, seq).await?;
            }
            Reply::Conflict { id } => self.status(id, State::Failed).await?,
            Reply::Expired { id } => self.status(id, State::Checking).await?,
            Reply::Absent { id } => self.status(id, State::Absent).await?,
            _ => bail!("invalid response"),
        }
        Ok(())
    }
    async fn event(&mut self, row: Row) -> Result<()> {
        let cursor = self.cursor.unwrap_or_default();
        if row.seq <= cursor {
            return Ok(());
        }
        if row.seq != cursor + 1 {
            self.cursor = None;
            bail!("gap")
        }
        let seq = row.seq;
        if self.measure {
            eprintln!("delivery,{},{seq},{}", row.id, now())
        }
        self.tx.send(Update::Insert(row)).await?;
        self.cursor = Some(seq);
        Ok(())
    }
    async fn ack(&self, id: String, seq: i64) -> Result<()> {
        if !self.outbox.lock().unwrap().resolve(&id, None) {
            return Ok(());
        }
        if self.measure {
            eprintln!("ack,{id},{seq}")
        }
        self.tx.send(Update::Acknowledged(id)).await?;
        Ok(())
    }
}
