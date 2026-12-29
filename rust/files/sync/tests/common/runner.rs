//! Seeds on several threads.

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Mutex, atomic::AtomicBool, atomic::AtomicU64, atomic::Ordering::SeqCst},
};

pub fn setting(name: &str) -> Option<u64> {
    std::env::var(name).ok().map(|v| v.parse().expect(name))
}

/// Say what happens, if this is the replay of one seed.
pub fn tell(what: impl FnOnce() -> String) {
    if std::env::var_os("SIM_SEED").is_some() {
        eprintln!("{}", what());
    }
}

/// Run `history` on the seeds from `first`, with whatever `prepare` makes for
/// each thread. Returns the failures. With `looking_for`, only a failure that
/// says so counts, and the first one ends the run. `most` caps the threads: a
/// history that cannot get a connection waits, and looks stuck.
pub fn seeds<T, P, H>(
    first: u64,
    count: u64,
    looking_for: Option<&str>,
    most: u64,
    prepare: impl Fn() -> P + Sync,
    history: impl Fn(T, u64) -> H + Sync,
) -> Vec<(u64, String)>
where
    T: Clone,
    P: Future<Output = T>,
    H: Future<Output = Result<(), String>>,
{
    let next = AtomicU64::new(first);
    let stop = AtomicBool::new(false);
    let failures = Mutex::new(Vec::new());
    // A history mostly waits for Postgres, so threads may outnumber cores.
    let cores = std::thread::available_parallelism().map_or(4, |n| most.min(n.get() as u64));
    let threads = setting("SIM_THREADS").unwrap_or(cores);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                let made = runtime.block_on(prepare());
                loop {
                    let seed = next.fetch_add(1, SeqCst);
                    if seed >= first + count || stop.load(SeqCst) {
                        break;
                    }
                    let ran = catch_unwind(AssertUnwindSafe(|| {
                        runtime.block_on(history(made.clone(), seed))
                    }));
                    let failed = match ran {
                        Ok(Ok(())) => None,
                        Ok(Err(broken)) => Some(broken),
                        Err(panic) => Some(describe(&*panic)),
                    };
                    let wanted = looking_for.unwrap_or_default();
                    if let Some(why) = failed.filter(|why| why.contains(wanted)) {
                        failures.lock().unwrap().push((seed, why));
                        stop.fetch_or(looking_for.is_some(), SeqCst);
                    }
                }
            });
        }
    });
    failures.into_inner().unwrap()
}

fn describe(panic: &(dyn std::any::Any + Send)) -> String {
    let text = panic.downcast_ref::<&str>().map(|s| (*s).to_owned());
    text.or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panicked".into())
}
