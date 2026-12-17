//! Bounded synthetic client. The same worker drives the desktop and M0b workload.
mod evidence;
mod journal;
mod network;
use anyhow::{Result, bail, ensure};
use aulora_protocol::{Command, Reply, Send};
pub use aulora_protocol::{MAX_BODY, Row};
use futures_util::{SinkExt, StreamExt};
use network::{Endpoint, Socket};
use std::{
    collections::BTreeMap,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use tokio::{
    sync::mpsc,
    time::{sleep, timeout},
};
use tokio_tungstenite::tungstenite::Message;

pub fn now() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

pub enum Update {
    Reset(Vec<Row>),
    Insert(Row),
    /// The server refused this operation ID, or it could not be saved.
    Failed(String),
    Denied,
    /// True once a session is ready; false while the worker reconnects.
    Online(bool),
}

pub struct Live {
    commands: mpsc::Sender<(String, String)>,
    updates: mpsc::Receiver<Update>,
    pub measure: bool,
    pub author: String,
}

impl Live {
    pub fn open() -> Option<Self> {
        let url = std::env::var("M0B_ORIGIN").ok()?;
        let endpoint = Arc::new(Endpoint::load(&url).expect("invalid synthetic endpoint"));
        let journal =
            journal::Journal::open(url, &endpoint.author).expect("synthetic state directory");
        let outbox = journal.load().expect("invalid outbox");
        let author = endpoint.author.clone();
        let measure = std::env::var_os("M0B_MEASURE").is_some();
        let (commands, rx) = mpsc::channel(32);
        let (tx, updates) = mpsc::channel(128);
        let driver = commands.clone();
        Worker {
            endpoint,
            rx,
            tx,
            cursor: None,
            outbox,
            journal,
            measure,
        }
        .start(driver);
        Some(Self {
            commands,
            updates,
            measure,
            author,
        })
    }
    /// Queues a send and returns its operation ID, or None if it was refused.
    pub fn submit(&self, body: String) -> Option<String> {
        if body.trim().is_empty() || body.chars().count() > MAX_BODY || body.contains('\0') {
            return None;
        }
        let id = format!("{:032x}", rand::random::<u128>());
        self.commands.try_send((id.clone(), body)).ok()?;
        Some(id)
    }
    pub fn next_update(&mut self) -> Option<Update> {
        self.updates.try_recv().ok()
    }
    /// A client with no worker. Tests drive its updates and read its sends.
    pub fn scripted(author: &str) -> (Self, Script) {
        let (commands, sent) = mpsc::channel(32);
        let (updates_tx, updates) = mpsc::channel(128);
        let live = Self {
            commands,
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

struct Pending {
    cmd: Send,
    due: Instant,
}
struct Worker {
    endpoint: Arc<Endpoint>,
    rx: mpsc::Receiver<(String, String)>,
    tx: mpsc::Sender<Update>,
    cursor: Option<i64>,
    outbox: BTreeMap<String, Pending>,
    journal: journal::Journal,
    measure: bool,
}

async fn write(ws: &mut Socket, cmd: Command) -> Result<()> {
    let text = serde_json::to_string(&cmd)?;
    timeout(Duration::from_secs(3), ws.send(Message::Text(text.into()))).await??;
    Ok(())
}

async fn read(ws: &mut Socket) -> Result<Reply> {
    let Some(Ok(Message::Text(text))) = ws.next().await else {
        bail!("disconnected")
    };
    Ok(serde_json::from_str(&text)?)
}

impl Worker {
    fn start(mut self, driver: mpsc::Sender<(String, String)>) {
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                if self.measure {
                    let probe = self.endpoint.clone();
                    tokio::spawn(
                        async move { evidence::probes(&probe).await.expect("probe failed") },
                    );
                    if self.endpoint.author == "mira" {
                        tokio::spawn(async move {
                            evidence::drive(driver).await.expect("driver failed")
                        });
                    }
                }
                self.run().await;
            });
        });
    }

    async fn run(&mut self) {
        while !self.tx.is_closed() {
            if self.session().await.is_ok() {
                break;
            }
            if self.measure {
                eprintln!("disconnect")
            }
            let _ = self.tx.send(Update::Online(false)).await;
            sleep(Duration::from_millis(rand::random_range(250..750))).await;
        }
    }

    async fn session(&mut self) -> Result<()> {
        let mut ws = timeout(Duration::from_secs(8), self.endpoint.connect()).await??;

        let Reply::Welcome { epoch, author } = read(&mut ws).await? else {
            bail!("expected welcome")
        };
        ensure!(author == self.endpoint.author && epoch > 0);
        write(
            &mut ws,
            Command::Subscribe {
                cursor: self.cursor,
            },
        )
        .await?;
        self.process(ws, epoch).await
    }

    async fn process(&mut self, mut ws: Socket, epoch: i64) -> Result<()> {
        let mut tick = tokio::time::interval(Duration::from_millis(20));
        let mut ready = false;
        loop {
            tokio::select! {
                msg=read(&mut ws)=>match msg? {
                    Reply::Ready{cursor}=>{
                        ensure!(self.cursor==Some(cursor));
                        ready=true;
                        if self.measure{eprintln!("ready,{cursor}")}
                        self.tx.send(Update::Online(true)).await?;
                    }
                    Reply::Denied=>{
                        self.tx.send(Update::Denied).await?;
                        return Ok(())
                    }
                    msg=>self.receive(msg).await?,
                },
                Some((id,body))=self.rx.recv(), if ready && self.outbox.len()<32=>{
                    self.enqueue(Send{id,body,epoch}).await?;
                }
                _=tick.tick(), if ready=>self.flush(&mut ws).await?,
                _=self.tx.closed()=>return Ok(()),
            }
        }
    }

    async fn enqueue(&mut self, cmd: Send) -> Result<()> {
        ensure!(cmd.valid() && !self.outbox.contains_key(&cmd.id));
        let row = self.pending_row(&cmd);
        self.outbox.insert(
            cmd.id.clone(),
            Pending {
                cmd,
                due: Instant::now(),
            },
        );
        if self.journal.save(&self.outbox).is_err() {
            self.outbox.remove(&row.id);
            self.tx.send(Update::Failed(row.id)).await?;
            return Ok(());
        }
        self.tx.send(Update::Insert(row)).await?;
        Ok(())
    }

    fn pending_row(&self, cmd: &Send) -> Row {
        Row {
            seq: 0,
            author: self.endpoint.author.clone(),
            id: cmd.id.clone(),
            body: cmd.body.clone(),
        }
    }

    async fn flush(&mut self, ws: &mut Socket) -> Result<()> {
        for pending in self.outbox.values_mut().filter(|p| p.due <= Instant::now()) {
            write(ws, Command::Send(pending.cmd.clone())).await?;
            pending.due = Instant::now() + Duration::from_millis(rand::random_range(600..800));
        }
        Ok(())
    }

    async fn receive(&mut self, msg: Reply) -> Result<()> {
        match msg {
            Reply::Snapshot { head, rows } => {
                ensure!(rows.len() <= 100 && head >= 0);
                self.tx.send(Update::Reset(rows)).await?;
                // Keep saved operations visible as pending until acknowledged.
                for pending in self.outbox.values() {
                    let row = self.pending_row(&pending.cmd);
                    self.tx.send(Update::Insert(row)).await?;
                }
                self.cursor = Some(head);
            }
            Reply::Event(row) => {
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
            }
            Reply::Ack { id, seq } => {
                if self.measure {
                    eprintln!("ack,{id},{seq}")
                }
                self.outbox.remove(&id);
                self.journal.save(&self.outbox)?;
            }
            Reply::Conflict { id } | Reply::Expired { id } => {
                self.outbox.remove(&id);
                self.journal.save(&self.outbox)?;
                self.tx.send(Update::Failed(id)).await?;
            }
            _ => bail!("invalid response"),
        }
        Ok(())
    }
}
