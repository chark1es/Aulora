//! Runs this test binary again as a second process, then stops it at every
//! durable step in turn.
use crate::common::*;
use aulora_storage::*;
use std::{
    env,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Stdio, exit},
    sync::{Arc, Mutex},
};

const STOPPED: i32 = 77;

fn child(mode: &str, root: &Path, step: u32) -> Child {
    Command::new(env::current_exe().unwrap())
        .args(["crash::child_process", "--exact", "--nocapture"])
        .env("AULORA_STORAGE_CHILD", mode)
        .env("AULORA_STORAGE_ROOT", root)
        .env("AULORA_STORAGE_STEP", step.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap()
}

/// Not a test on its own. The tests below start it in another process.
#[test]
fn child_process() -> Result<()> {
    let Ok(mode) = env::var("AULORA_STORAGE_CHILD") else {
        return Ok(());
    };
    let device = Device::at(Path::new(&env::var("AULORA_STORAGE_ROOT").unwrap()));
    if mode == "hold" {
        let _store = device.open()?;
        report("open");
        let _ = std::io::stdin().read_line(&mut String::new());
        return Ok(());
    }
    let step: u32 = env::var("AULORA_STORAGE_STEP").unwrap().parse().unwrap();
    let left = Arc::new(Mutex::new(step));
    // Ending the process here skips every destructor, as a crash does.
    let countdown = move || {
        let mut left = left.lock().unwrap();
        if *left == 0 {
            exit(STOPPED);
        }
        *left -= 1;
    };
    let mut backend = SqliteBackend::open(&device.root, &account("mira"))?;
    let hook = countdown.clone();
    backend.set_step_hook(Box::new(move |_| {
        hook();
        Ok(())
    }));
    let mut store = device.open_on(backend)?;
    report("open");
    if mode == "work" {
        work(store)
    } else {
        let result = store.sign_out(|| {
            report("blocked");
            countdown();
            Ok::<_, ()>(())
        });
        assert!(result.cleared.confirmed());
        report("signed-out");
        Ok(())
    }
}

fn report(done: &str) {
    // The harness prints its own text on the same line first.
    println!("\ndone {done}");
    std::io::stdout().flush().unwrap();
}

fn work(mut store: Store) -> Result<()> {
    store.snapshot("design", 1, &[message("m1", 1, "word")])?;
    report("snapshot");
    let _ = store.apply("design", &[event(2, message("m2", 2, "word"))])?;
    report("event");
    let _ = store.save_draft("design", "main", 0, "hello")?;
    report("draft");
    let submitted = Submission {
        draft: Some(("main", 1)),
        ..submission("a", "design")
    };
    assert_eq!(store.enqueue(&submitted)?, Saved::Durable);
    report("enqueue-a");
    store.enqueue(&submission("b", "other"))?;
    report("enqueue-b");
    assert_eq!(store.due(7)?.unwrap().len(), 2);
    report("bound");
    store.resolve("a", Reply::Acknowledged(3));
    report("acknowledged");
    store.resolve("b", Reply::Expired);
    report("expired");
    assert!(store.purge(&["design"]).confirmed);
    report("purged");
    Ok(())
}

/// The steps that the child reported, and whether it ran to the end.
fn run(mode: &str, root: &Path, step: u32) -> (Vec<String>, bool) {
    let output = child(mode, root, step).wait_with_output().unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    let done = text
        .lines()
        .filter_map(|line| line.strip_prefix("done "))
        .map(str::to_owned)
        .collect();
    match output.status.code() {
        Some(0) => (done, true),
        Some(STOPPED) => (done, false),
        other => panic!("child ended with {other:?}: {text}"),
    }
}

fn check(store: &mut Store, done: &[String]) -> Result<()> {
    let done = |name: &str| done.iter().any(|d| d == name);
    let cursor = store.cursor("design")?;
    let expected = match cursor {
        None => 0,
        Some(seq) => usize::try_from(seq).unwrap(),
    };
    if done("snapshot") && !done("expired") {
        assert!(cursor.is_some());
    }
    if done("event") && !done("expired") {
        assert_eq!(cursor, Some(2));
    }
    // The cursor, the records and the index always agree.
    assert_eq!(bodies(store, "design").len(), expected);
    assert_eq!(hits(store, "word", &["design"]).len(), expected);

    let operations = store.operations()?;
    let find = |id: &str| operations.iter().find(|o| o.id == id);
    let draft = store.draft("design", "main")?;
    if done("draft") && !done("expired") {
        // The draft becomes the operation in one step.
        let submitted = draft.revision == 2;
        assert_eq!(draft.text, if submitted { "" } else { "hello" });
        assert!(find("a").is_none() || submitted);
        assert!(!done("enqueue-a") || submitted);
        assert!(!submitted || find("a").is_some() || done("bound"));
    }
    if done("enqueue-b") {
        let b = find("b").expect("a saved operation survives");
        assert!(!done("bound") || b.epoch == 7);
        assert!(!done("expired") || b.state == OperationState::Checking);
    }
    assert!(!done("acknowledged") || find("a").is_none());
    if done("purged") {
        assert_eq!(cursor, None);
        assert_eq!(draft, Draft::default());
    }
    Ok(())
}

#[test]
fn a_crash_at_any_step_leaves_a_consistent_store() -> Result<()> {
    for step in 0.. {
        assert!(step < 100, "the child never finished");
        let device = Device::new();
        let (done, finished) = run("work", &device.root, step);
        let mut store = device.open()?;
        assert!(!store.denied());
        check(&mut store, &done)?;
        // It also keeps working.
        store.enqueue(&submission("after", "design"))?;
        if finished {
            assert!(step > 15, "only {step} steps");
            return Ok(());
        }
    }
    unreachable!()
}

#[test]
fn a_crash_during_sign_out_never_brings_the_data_back() -> Result<()> {
    for step in 0.. {
        assert!(step < 100, "the child never finished");
        let device = Device::new();
        let mut store = device.open()?;
        store.snapshot("design", 1, &[message("m1", 1, "private")])?;
        store.enqueue(&submission("mine", "design"))?;
        drop(store);
        let (done, finished) = run("sign-out", &device.root, step);
        let mut store = device.open()?;
        if store.denied() {
            assert!(store.cleared().is_some_and(|c| c.confirmed()));
            store.authorize()?;
        } else if !done.iter().any(|d| d == "blocked") {
            // It stopped before anything was stored about the sign-out.
            assert_eq!(operation_ids(&store), ["mine"]);
            continue;
        }
        assert!(operation_ids(&store).is_empty());
        assert!(bodies(&store, "design").is_empty());
        if finished {
            assert!(step >= 7, "only {step} steps");
            return Ok(());
        }
    }
    unreachable!()
}

#[test]
fn another_process_cannot_open_the_profile_until_the_first_ends() -> Result<()> {
    let device = Device::new();
    let mut holder = child("hold", &device.root, 0);
    let mut output = BufReader::new(holder.stdout.take().unwrap());
    let mut line = String::new();
    while line.trim() != "done open" {
        line.clear();
        assert!(output.read_line(&mut line).unwrap() > 0, "child failed");
    }
    // A refused attempt must not release the other process's lock.
    for _ in 0..2 {
        assert!(matches!(device.open(), Err(Error::InUse)));
    }
    holder.kill().unwrap();
    holder.wait().unwrap();
    device.open()?;
    Ok(())
}
