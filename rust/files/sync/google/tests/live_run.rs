//! The run for checkpoint C, against the stand-in for Google: that it passes when Aulora does what
//! it has to, that it fails when Aulora doesn't, and that it touches no file but its own.

#[path = "../../tests/common/mod.rs"]
mod common;
mod google;
mod live;

use aulora_drive_sync::{Drive, DriveError};
use aulora_google_drive::Tokens;
use google::Google;
use live::{
    Line, Place, Run,
    hands::{A, B, Refresh, call},
    watched::Fault,
};
use std::sync::Arc;

const DRIVE: &str = "drive-1";

fn tokens(google: &Google, refresh: &str) -> Refresh {
    let (id, secret) = ("synthetic-client".into(), "synthetic-word".into());
    let endpoint = format!("{}/token", google.origin);
    Refresh::new(&endpoint, id, secret, refresh.into(), refresh.into())
}

async fn started(shared: bool) -> (Google, Run) {
    let google = Google::start().await;
    google.state().page = 1000;
    let place = Place {
        origin: google.origin.clone(),
        tokens: Arc::new(tokens(&google, "synthetic-refresh")),
        address: "theo@example.test".into(),
        shared: shared.then(|| DRIVE.to_owned()),
        chunk: 256 * 1024,
        fast: true,
    };
    let run = Run::new(place).await.unwrap();
    (google, run)
}

fn passed(google: &Google, line: &Line) {
    assert!(line.is_passed(), "{line:?}");
    let violations = google.state().violations.clone();
    assert!(violations.is_empty(), "{violations:?}");
}

async fn everything(shared: bool) {
    let (google, run) = started(shared).await;
    passed(&google, &run.ten_races(3).await);
    passed(&google, &run.eight_failures().await);
    // In two parts and in three.
    let sizes = [300 * 1024, 700 * 1024];
    for line in run.windows(&sizes, 1).await {
        passed(&google, &line);
    }
    // None of what it made is on another drive, and all of it goes into the trash.
    {
        let (state, drive) = (google.state(), shared.then_some(DRIVE));
        let mut files = state.files.values();
        assert!(files.all(|file| file.drive.as_deref() == drive));
    }
    let (made, left) = run.hands.clean().await;
    assert!(made > 10 && left == 0, "{made} {left}");
    assert!(google.state().files.values().all(|file| file.trashed));
    assert_eq!(run.drive.plan().strangers, 0);
}

#[tokio::test]
async fn all_but_the_many_in_my_drive() {
    everything(false).await;
}

#[tokio::test]
async fn all_but_the_many_on_a_shared_drive() {
    everything(true).await;
}

#[tokio::test]
async fn many_files_end_as_the_list_says() {
    for shared in [false, true] {
        let (google, run) = started(shared).await;
        let line = run.many(9, &|_| {}).await;
        passed(&google, &line);
        assert!(line.notes[0].starts_with("9 requests"), "{line:?}");
    }
}

/// What Aulora loses is not counted for it, and the line says what is missing.
#[tokio::test]
async fn a_version_that_aulora_lost_is_no_success() {
    let (_google, run) = started(false).await;
    run.drive.set(Some(Fault::NoDownload));
    let line = run.ten_races(1).await;
    assert!(!line.is_passed());
    assert!(line.notes[0].contains("B's version is missing"), "{line:?}");
    // Google has it all the same, and that is said apart from it.
    assert!(line.notes[1].contains("1 of 1"), "{line:?}");
}

#[tokio::test]
async fn a_file_that_the_run_has_not_made_is_never_touched() {
    let (google, run) = started(false).await;
    google.create("somebody-s", None, b"synthetic");
    let (watched, hands) = (&run.drive, &run.hands);
    let mine = call(A, None);
    let refused = watched.head(&mine, "somebody-s", false).await;
    assert_eq!(refused, Err(DriveError::Refused(400)));
    let begun = watched.start_upload(&mine, "somebody-s", false, 1).await;
    assert_eq!(begun, Err(DriveError::Refused(400)));
    let pinned = watched.pin_revision(&mine, "somebody-s", "r1").await;
    assert_eq!(pinned, Err(DriveError::Refused(400)));
    assert!(hands.write("somebody-s", b"x").await.is_err());
    assert!(hands.pin("somebody-s", "r1").await.is_err());
    assert!(hands.bytes("somebody-s").await.is_err());
    assert_eq!(run.hands.clean().await, (0, 0));
    assert_eq!(watched.plan().strangers, 3);
    assert!(
        google.seen("somebody-s").is_empty(),
        "Google never heard of it"
    );
}

#[tokio::test]
async fn a_token_is_fetched_once_and_never_shown() {
    let google = Google::start().await;
    let good = tokens(&google, "synthetic-refresh");
    for grant in [A, B, A] {
        assert_eq!(good.access(grant, None).await.unwrap().0, "token-1");
    }
    assert_eq!(google.seen("/token").len(), 2, "one for each account");
    let ended = tokens(&google, "ended").access(A, None).await;
    assert_eq!(ended.unwrap_err().to_string(), "the grant gives no access");
}
