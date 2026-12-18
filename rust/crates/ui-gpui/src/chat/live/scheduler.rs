//! Linux M0b run-queue counters for the receiver and its diagnostic display.
use std::{env, fs, io, path::Path, path::PathBuf, thread, time::Duration};

pub(super) fn start() {
    thread::spawn(|| {
        if let Err(error) = sample() {
            eprintln!("capture-error,scheduler,{error}");
        }
    });
}

fn xvfb() -> io::Result<Option<PathBuf>> {
    if env::var_os("M0B_XVFB").is_none() {
        return Ok(None);
    }
    let display = env::var("DISPLAY").unwrap_or_default();
    let number = display
        .strip_prefix(':')
        .and_then(|name| name.split('.').next()?.parse::<u32>().ok())
        .ok_or(io::ErrorKind::InvalidInput)?;
    let pid = fs::read_to_string(format!("/tmp/.X{number}-lock"))?
        .trim()
        .parse::<u32>()
        .map_err(io::Error::other)?;
    let root = PathBuf::from(format!("/proc/{pid}"));
    if fs::read_to_string(root.join("comm"))?.trim() != "Xvfb" {
        return Err(io::Error::other("expected a dedicated Xvfb display"));
    }
    Ok(Some(root.join("task")))
}

fn start_time(task: &Path) -> io::Result<u64> {
    // Field 22. The parenthesized command may contain spaces and ')'.
    fs::read_to_string(task.join("stat"))?
        .rsplit_once(')')
        .and_then(|(_, rest)| rest.split_whitespace().nth(19))
        .and_then(|ticks| ticks.parse().ok())
        .ok_or_else(|| io::ErrorKind::InvalidData.into())
}

fn counter(task: &Path) -> io::Result<Option<String>> {
    let start = start_time(task)?;
    let stats = fs::read_to_string(task.join("schedstat"))?;
    if start != start_time(task)? {
        return Ok(None);
    }
    let wait = stats
        .split_whitespace()
        .nth(1)
        .ok_or(io::ErrorKind::InvalidData)?;
    Ok(Some(format!("{start}:{wait}")))
}

fn counters(tasks: &Path) -> io::Result<String> {
    let mut waits = Vec::new();
    for entry in fs::read_dir(tasks)? {
        let task = entry?;
        match counter(&task.path()) {
            Ok(Some(value)) => {
                waits.push(format!("{}:{value}", task.file_name().to_string_lossy()))
            }
            // A transient worker may exit or be replaced between reads.
            Ok(None) => continue,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        }
    }
    if waits.is_empty() {
        return Err(io::Error::other("no scheduler counters"));
    }
    Ok(waits.join(" "))
}

fn sample() -> io::Result<()> {
    let display = xvfb()?;
    let cpus = fs::read_to_string("/proc/stat")?
        .lines()
        .filter(|line| {
            line.strip_prefix("cpu")
                .is_some_and(|tail| tail.starts_with(|c: char| c.is_ascii_digit()))
        })
        .count();
    loop {
        let receiver = counters(Path::new("/proc/self/task"))?;
        let server = display.as_deref().map(counters).transpose()?;
        let time = aulora_sync::now();
        let load = fs::read_to_string("/proc/loadavg")?;
        let minute = load
            .split_whitespace()
            .next()
            .ok_or(io::ErrorKind::InvalidData)?;
        let screen = server.as_deref().unwrap_or("-");
        eprintln!("scheduler,{time},{receiver},{screen},{minute},{cpus}");
        thread::sleep(Duration::from_millis(500));
    }
}

#[test]
fn reads_every_task_wait_counter() -> io::Result<()> {
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let worker = barrier.clone();
    let handle = thread::spawn(move || worker.wait());
    let tasks = counters(Path::new("/proc/self/task"));
    barrier.wait();
    handle.join().expect("worker");
    let tasks = tasks?;
    assert!(tasks.split_whitespace().count() >= 2);
    for pair in tasks.split_whitespace() {
        let (tid, counter) = pair.split_once(':').expect("thread counter");
        let (start, wait) = counter.split_once(':').expect("start time");
        assert!(start.parse::<u64>().is_ok());
        assert!(tid.parse::<u32>().is_ok() && wait.parse::<u64>().is_ok());
    }
    Ok(())
}
