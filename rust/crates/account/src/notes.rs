//! Small notes on the disk that have to be there before something else happens, such as who has left.
//! A disk can be slow or not answer, and nothing that draws may wait for it. So they are written in
//! a thread of their own, all of them in their order, and whatever comes after one goes through here
//! as well.

use std::{io, sync::mpsc, thread::Builder};

type Job = Box<dyn FnOnce() + Send>;

/// All copies are the same line.
#[derive(Clone)]
pub struct Notes(Option<mpsc::Sender<Job>>);

impl Notes {
    /// # Errors
    ///
    /// There is no thread for it.
    pub fn start() -> io::Result<Self> {
        let (jobs, received) = mpsc::channel::<Job>();
        Builder::new().name("signed-out".into()).spawn(move || {
            for job in received {
                job();
            }
        })?;
        Ok(Self(Some(jobs)))
    }

    /// Does everything at once, for whoever has no interface that would have to wait.
    pub fn at_once() -> Self {
        Self(None)
    }

    /// After everything that was given before.
    pub fn run(&self, job: impl FnOnce() + Send + 'static) {
        match &self.0 {
            // The thread lives as long as this does.
            Some(jobs) => drop(jobs.send(Box::new(job))),
            None => job(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn nobody_waits_for_a_slow_disk_and_the_order_stays() {
        let notes = Notes::start().unwrap();
        let (sender, came) = mpsc::channel();
        let (go_on, waits) = mpsc::channel::<()>();
        let first = sender.clone();
        notes.run(move || {
            let _ = waits.recv();
            first.send(1).unwrap();
        });
        notes.clone().run(move || sender.send(2).unwrap());
        assert!(came.try_recv().is_err(), "the disk hasn't answered");
        drop(go_on);
        let next = || came.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!((next(), next()), (1, 2));
    }
}
