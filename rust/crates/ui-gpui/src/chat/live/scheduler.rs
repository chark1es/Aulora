//! Linux M0b measurements. Resolve the GPUI thread before spawning the sampler.
use std::{fs, io, path::Path, thread, time::Duration};

pub(super) fn start() {
    let task = fs::canonicalize("/proc/thread-self");
    thread::spawn(move || {
        if let Err(error) = task.and_then(|path| sample(&path.join("schedstat"))) {
            eprintln!("capture-error,scheduler,{error}");
        }
    });
}

fn sample(path: &Path) -> io::Result<()> {
    let cpus = fs::read_to_string("/proc/stat")?
        .lines()
        .filter(|line| {
            line.strip_prefix("cpu")
                .is_some_and(|tail| tail.starts_with(|c: char| c.is_ascii_digit()))
        })
        .count();
    loop {
        let stats = fs::read_to_string(path)?;
        let wait = stats
            .split_whitespace()
            .nth(1)
            .ok_or(io::ErrorKind::InvalidData)?;
        let time = aulora_sync::now();
        let load = fs::read_to_string("/proc/loadavg")?;
        let minute = load
            .split_whitespace()
            .next()
            .ok_or(io::ErrorKind::InvalidData)?;
        eprintln!("scheduler,{time},{wait},{minute},{cpus}");
        thread::sleep(Duration::from_secs(1));
    }
}
