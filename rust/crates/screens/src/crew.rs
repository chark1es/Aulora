//! A few threads for work of which there can be very much at once, such as copying all the files
//! that somebody picked for Drive. Each piece can hold a file of another app open.

use std::{
    collections::VecDeque,
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
};

#[derive(Default)]
struct Queue {
    waits: VecDeque<Box<dyn FnOnce() + Send>>,
    threads: usize,
}

pub(crate) struct Crew {
    queue: Arc<Mutex<Queue>>,
    name: &'static str,
    most: usize,
}

fn lock(queue: &Mutex<Queue>) -> MutexGuard<'_, Queue> {
    queue.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Until there is nothing more to do.
fn serve(queue: &Mutex<Queue>) {
    loop {
        let mut own = lock(queue);
        let Some(work) = own.waits.pop_front() else {
            own.threads -= 1;
            return;
        };
        drop(own);
        // If one breaks off, the others are still done.
        let _ = catch_unwind(AssertUnwindSafe(work));
    }
}

impl Crew {
    /// It has at most so many threads, and none while there is nothing to do.
    pub fn new(name: &'static str, most: usize) -> Self {
        Self {
            queue: Arc::default(),
            name,
            most,
        }
    }

    /// Does this after everything that came before it has at least begun.
    ///
    /// # Errors
    ///
    /// If there is no thread for it. Then it is never done.
    pub fn give(&self, work: impl FnOnce() + Send + 'static) -> io::Result<()> {
        let mut own = lock(&self.queue);
        own.waits.push_back(Box::new(work));
        if own.threads == self.most {
            return Ok(());
        }
        let queue = self.queue.clone();
        let started = thread::Builder::new()
            .name(self.name.into())
            .spawn(move || serve(&queue));
        match started {
            Ok(_) => own.threads += 1,
            // One of those that are there comes to it.
            Err(_) if own.threads > 0 => {}
            Err(error) => {
                own.waits.pop_back();
                return Err(error);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::mpsc::channel, time::Duration};

    use super::*;

    const SOON: Duration = Duration::from_secs(20);

    #[test]
    fn work_that_breaks_off_costs_no_thread() {
        let crew = Crew::new("test", 1);
        let (sender, done) = channel();
        for at in 0..3 {
            let sender = sender.clone();
            crew.give(move || {
                sender.send(at).unwrap();
                assert!(at != 0, "this one is meant to break off");
            })
            .unwrap();
        }
        let order: Vec<i32> = (0..3).map(|_| done.recv_timeout(SOON).unwrap()).collect();
        assert_eq!(order, [0, 1, 2]);
    }
}
