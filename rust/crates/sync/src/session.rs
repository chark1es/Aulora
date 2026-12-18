use super::*;
use std::collections::HashMap;
use tokio::time::{Instant as Clock, sleep_until, timeout_at};

struct Pending {
    checking: bool,
    deadline: Clock,
}

struct Session {
    deadline: Clock,
    pending: HashMap<String, Pending>,
    ready: bool,
    pinged: bool,
}

impl Session {
    fn limit(&self) -> Clock {
        self.pending
            .values()
            .fold(self.deadline, |limit, op| limit.min(op.deadline))
    }

    fn sent(&mut self, command: &Command) {
        let (Command::Check(cmd) | Command::Send(cmd)) = command else {
            return;
        };
        // Retransmission on this socket cannot buy another response window.
        self.pending
            .entry(cmd.id.clone())
            .or_insert_with(|| Pending {
                checking: matches!(command, Command::Check(_)),
                deadline: Clock::now() + READ_LIMIT,
            });
    }

    fn progress(&mut self) {
        self.deadline = Clock::now() + READ_LIMIT;
        self.pinged = false;
    }

    fn accept(&mut self, reply: &Reply, cursor: Option<i64>) -> bool {
        let progress = match reply {
            Reply::Event(row) => row.seq > cursor.unwrap_or_default(),
            Reply::Snapshot { head, .. } => Some(*head) > cursor,
            Reply::Ready { .. } => !self.ready,
            Reply::Ack { id, .. }
            | Reply::Conflict { id }
            | Reply::Expired { id }
            | Reply::Absent { id } => {
                let Some(op) = self.pending.get(id) else {
                    return false;
                };
                if (op.checking && matches!(reply, Reply::Expired { .. }))
                    || (!op.checking && matches!(reply, Reply::Absent { .. }))
                {
                    return false;
                }
                self.pending.remove(id);
                true
            }
            _ => false,
        };
        if progress {
            self.progress();
        }
        true
    }
}

impl Worker {
    pub(super) async fn process<S: AsyncRead + AsyncWrite + Unpin>(
        &mut self,
        mut ws: WebSocketStream<S>,
        epoch: i64,
    ) -> Result<()> {
        let mut tick = tokio::time::interval(Duration::from_millis(20));
        let mut session = Session {
            deadline: Clock::now() + READ_LIMIT,
            pending: HashMap::new(),
            ready: false,
            pinged: false,
        };
        let mut failures = 0;
        let mut retry = Duration::from_millis(100);
        loop {
            let limit = session.limit();
            ensure!(Clock::now() < limit, "session timed out");
            tokio::select! {
                _ = sleep_until(limit) => bail!("session timed out"),
                _ = sleep_until(session.deadline - READ_LIMIT / 2), if session.ready && !session.pinged => {
                    let ping = ws.send(Message::Ping(Default::default()));
                    timeout_at(limit.min(Clock::now() + Duration::from_secs(3)), ping).await??;
                    session.pinged = true;
                }
                msg = read(&mut ws) => {
                    ensure!(Clock::now() < limit, "session timed out");
                    if !self.incoming(&mut session, msg?).await? {
                        return Ok(());
                    }
                }
                _ = tick.tick(), if session.ready => {
                    let Some(commands) = timeout_at(limit, self.prepare(epoch, &mut failures)).await?? else {
                        tick.reset_after(retry);
                        retry = (retry * 2).min(Duration::from_secs(5));
                        continue;
                    };
                    retry = Duration::from_millis(100);
                    timeout_at(limit, self.send_batch(&mut ws, commands, &mut session)).await??;
                }
                _ = self.tx.closed() => return Ok(()),
            }
        }
    }

    async fn send_batch(
        &self,
        ws: &mut WebSocketStream<impl AsyncRead + AsyncWrite + Unpin>,
        commands: Vec<Command>,
        session: &mut Session,
    ) -> Result<()> {
        for command in commands {
            ensure!(Clock::now() < session.limit(), "session timed out");
            write(ws, &command).await?;
            let now = Instant::now();
            session.sent(&command);
            self.journal(move |j| j.sent(&command, now)).await;
        }
        Ok(())
    }

    async fn incoming(&mut self, session: &mut Session, msg: Option<Reply>) -> Result<bool> {
        let Some(msg) = msg else {
            if session.ready && session.pending.is_empty() {
                session.progress();
            }
            return Ok(true);
        };
        match msg {
            Reply::Denied => {
                self.deny().await;
                return Ok(false);
            }
            Reply::SignInRequired => {
                self.tx.send(Update::SignInRequired).await?;
                return Ok(false);
            }
            _ if session.accept(&msg, self.cursor) => {
                // Use the new limit, including any other outstanding operation.
                timeout_at(session.limit(), self.handle(msg, session)).await??;
            }
            _ => (),
        }
        Ok(true)
    }

    async fn handle(&mut self, msg: Reply, session: &mut Session) -> Result<()> {
        match msg {
            Reply::Ready { cursor } => self.ready(session, cursor).await,
            Reply::Snapshot { head, rows } => {
                ensure!(rows.len() <= 100 && head >= 0);
                self.tx.send(Update::Reset(rows)).await?;
                self.cursor = Some(head);
                Ok(())
            }
            Reply::Event(row) => self.event(row).await,
            Reply::Ack { id, seq } => self.resolve(id, None, Some(seq)).await,
            Reply::Conflict { id } => self.resolve(id, Some(State::Failed), None).await,
            Reply::Expired { id } => self.resolve(id, Some(State::Checking), None).await,
            Reply::Absent { id } => self.resolve(id, Some(State::Queued), None).await,
            _ => bail!("invalid response"),
        }
    }

    async fn ready(&self, session: &mut Session, cursor: i64) -> Result<()> {
        ensure!(!session.ready && self.cursor == Some(cursor));
        self.journal(journal::Journal::authorize).await?;
        session.ready = true;
        if self.measure {
            eprintln!("ready,{cursor}")
        }
        self.tx.send(Update::Online(true)).await?;
        Ok(())
    }
}
