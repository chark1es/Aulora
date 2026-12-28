use crate::{Bot, Event, Result};
use std::time::Duration;
use tokio::task::JoinSet;

/// Handlers that run at the same time. With more, new events wait.
const MOST: usize = 64;
/// How long handlers may still work after the program was asked to stop.
const LAST: Duration = Duration::from_secs(10);

impl Bot {
    /// Calls `handler` for each event until the program is asked to stop with
    /// Ctrl+C or SIGTERM. Handlers start in the order of the events and don't
    /// wait for each other. Their errors are printed, and so is each time that
    /// the server can't be reached.
    ///
    /// It ends by itself only if the API token is wrong. Write a loop around
    /// [`listen`](Self::listen) if you need something else.
    pub async fn run<F, Fut>(&self, handler: F) -> Result<()>
    where
        F: Fn(Event) -> Fut,
        Fut: Future<Output = Result<()>> + Send + 'static,
    {
        let mut events = self.listen();
        let mut running = JoinSet::new();
        let stop = stopped();
        tokio::pin!(stop);
        let result = loop {
            while running.try_join_next().is_some() {}
            if running.len() >= MOST {
                tokio::select! {
                    () = &mut stop => break Ok(()),
                    _ = running.join_next() => continue,
                }
            }
            let event = tokio::select! {
                () = &mut stop => break Ok(()),
                event = events.next() => event,
            };
            match event {
                Ok(event) => {
                    let work = handler(event);
                    running.spawn(async move {
                        if let Err(e) = work.await {
                            eprintln!("aulora-bot: a handler failed: {e}");
                        }
                    });
                }
                Err(e) if e.is_final() => break Err(e),
                Err(e) => eprintln!("aulora-bot: {e}"),
            }
        };
        let rest = async { while running.join_next().await.is_some() {} };
        // Whatever is still at work then is dropped with the set.
        let _ = tokio::time::timeout(LAST, rest).await;
        result
    }
}

/// Waits until the program is asked to stop.
async fn stopped() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            return;
        }
    }
    if tokio::signal::ctrl_c().await.is_err() {
        // Nobody can ask, so it runs until it is killed.
        std::future::pending::<()>().await;
    }
}
