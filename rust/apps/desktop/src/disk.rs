//! The small files of the app itself, such as its settings and where its windows are. A disk can be
//! slow, asleep or on a network, and nobody should notice that while they type. So these are written
//! away from the interface, one after the other. What people write is in the stores of the accounts,
//! which have threads of their own.
use gpui::{App, Global};
use std::{
    collections::VecDeque,
    mem,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Line {
    /// Each with the file that it writes, if a later one can take its place.
    jobs: VecDeque<(Option<&'static str>, Job)>,
    runs: bool,
}

#[derive(Clone, Default)]
struct Disk(Arc<Mutex<Line>>);
impl Global for Disk {}

impl Disk {
    fn line(&self) -> MutexGuard<'_, Line> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn next(&self) -> Option<Job> {
        let mut line = self.line();
        let next = line.jobs.pop_front();
        line.runs = next.is_some();
        next.map(|(_, job)| job)
    }
}

/// Writes the whole of `file` soon. If an earlier text of it still waits, that is never written.
pub fn write(file: &'static str, cx: &mut App, job: impl FnOnce() + Send + 'static) {
    give(Some(file), Box::new(job), cx);
}

/// Does this after everything that was given before.
pub fn after(cx: &mut App, job: impl FnOnce() + Send + 'static) {
    give(None, Box::new(job), cx);
}

/// Ends once everything that was given before is on the disk.
pub fn written(cx: &mut App) -> impl Future<Output = ()> + Send + use<> {
    let (ends, ended) = async_channel::bounded::<()>(1);
    after(cx, move || drop(ends));
    async move {
        let _ = ended.recv().await;
    }
}

/// Whether nothing waits to be written.
pub fn is_quiet(cx: &App) -> bool {
    cx.try_global::<Disk>().is_none_or(|disk| !disk.line().runs)
}

fn give(file: Option<&'static str>, job: Job, cx: &mut App) {
    let disk = cx.default_global::<Disk>().clone();
    let mut line = disk.line();
    let mut waiting = line.jobs.iter_mut();
    // In the place of the earlier one, so that whoever waits for that gets this.
    if let Some((_, waits)) = waiting.find(|(name, _)| file.is_some() && *name == file) {
        *waits = job;
        return;
    }
    line.jobs.push_back((file, job));
    let runs = mem::replace(&mut line.runs, true);
    drop(line);
    if !runs {
        let work = async move {
            while let Some(job) = disk.next() {
                job();
            }
        };
        cx.background_executor().spawn(work).detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn only_the_latest_of_each_file_is_written_and_nobody_waits(cx: &mut TestAppContext) {
        let wrote = Arc::new(Mutex::new(vec![]));
        let write_all = |texts: &[&'static str], cx: &mut App| {
            for text in texts.iter().copied() {
                let wrote = wrote.clone();
                write(&text[..1], cx, move || wrote.lock().unwrap().push(text));
            }
        };
        let done = Arc::new(Mutex::new(None));
        cx.update(|cx| {
            write_all(&["a1", "b1", "a2"], cx);
            let (all, wrote, done) = (written(cx), wrote.clone(), done.clone());
            // It takes the place of `b1`, and so it is there in time.
            write_all(&["b2", "c1"], cx);
            assert!(wrote.lock().unwrap().is_empty());
            cx.background_executor()
                .spawn(async move {
                    all.await;
                    *done.lock().unwrap() = Some(wrote.lock().unwrap().len());
                })
                .detach();
        });
        cx.run_until_parked();
        assert_eq!(*wrote.lock().unwrap(), ["a2", "b2", "c1"]);
        assert!(done.lock().unwrap().is_some_and(|there| there >= 2));
        cx.update(|cx| write_all(&["a3"], cx));
        cx.run_until_parked();
        assert_eq!(wrote.lock().unwrap().last(), Some(&"a3"));
        cx.update(|cx| {
            assert!(is_quiet(cx));
            write_all(&["a4"], cx);
            assert!(!is_quiet(cx));
        });
    }
}
