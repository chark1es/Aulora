//! Captures: older remote revisions that a background job recovers beside the
//! head, on one branch for each push (D16 step 5).

mod common;

use aulora_files::{Actor, Attach, Capture, Choice, Command, Error, Holder, Receipt, Step};
use common::*;
use sqlx::PgConnection;

/// The caller has no rows of its own here.
struct Nothing;

impl Attach for Nothing {
    fn lock<'a>(&'a self, _: &'a mut PgConnection) -> Step<'a> {
        Box::pin(async { Ok(()) })
    }

    fn record<'a>(&'a self, _: &'a mut PgConnection, _: &'a Receipt) -> Step<'a> {
        Box::pin(async { Ok(()) })
    }
}

fn capture(branch: &str, remote: &str, base: i64, after: Option<i64>) -> Capture {
    Capture {
        file: F.into(),
        save: format!("capture:{remote}"),
        link: "l".into(),
        drive_file: "d".into(),
        remote_revision: remote.into(),
        branch: branch.into(),
        base,
        after,
    }
}

async fn take(env: &Env, what: Capture) -> Result<Receipt, Error> {
    let bytes = pdf(&format!("synthetic-{}", what.remote_revision));
    let holder = Holder::new("mira");
    env.files.capture(&holder, what, &bytes, &Nothing).await
}

/// A file with P and U on it, as a push leaves it.
async fn pushed(env: &Env, actor: &Actor) -> (i64, i64) {
    let p = create(&env.files, actor, F).await;
    let over_p = over(actor, F, "u", p);
    let u = env.files.save(actor, over_p, &pdf("synthetic-U")).await;
    (p, u.unwrap().revision)
}

/// Each open branch as `(name, base, tip)`.
async fn branches(env: &Env, actor: &Actor) -> Vec<(Option<String>, i64, i64)> {
    let open = env.files.conflicts(actor, F).await.unwrap();
    open.into_iter()
        .map(|c| (c.branch, c.base, c.tip))
        .collect()
}

#[tokio::test]
async fn a_capture_hangs_off_its_base_and_leaves_the_head() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let (p, u) = pushed(&env, &mira).await;
    let done = take(&env, capture("op1", "b", p, None)).await.unwrap();
    assert_eq!(done.head, u);
    assert!(done.is_sibling());
    assert_eq!(env.files.head(&mira, F).await.unwrap().id, u);
    let kept = env.files.revision(&mira, F, done.revision).await.unwrap();
    assert_eq!(kept.parents, [p]);
    let held = bytes(&env.files, &mira, F, done.revision).await;
    assert_eq!(held, pdf("synthetic-b"));
    let open = branches(&env, &mira).await;
    assert_eq!(open, [(Some("op1".into()), p, done.revision)]);
    env.consistent().await;
}

#[tokio::test]
async fn a_capture_is_taken_once_wherever_it_would_hang_later() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let (p, u) = pushed(&env, &mira).await;
    let first = take(&env, capture("op1", "b", p, None)).await.unwrap();
    let again = take(&env, capture("op2", "b", u, None)).await.unwrap();
    assert_eq!(first, again);
    assert_eq!(branches(&env, &mira).await.len(), 1);
}

#[tokio::test]
async fn only_what_is_proven_to_follow_extends_a_branch() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let (p, _) = pushed(&env, &mira).await;
    let b1 = take(&env, capture("op1", "b1", p, None)).await.unwrap();
    let after = Some(b1.revision);
    let b2 = take(&env, capture("op1", "b2", p, after)).await.unwrap();
    let x = take(&env, capture("op1", "x", p, None)).await.unwrap();
    let kept = env.files.revision(&mira, F, b2.revision).await.unwrap();
    assert_eq!(kept.parents, [b1.revision]);
    let name = Some("op1".to_owned());
    let open = branches(&env, &mira).await;
    assert_eq!(
        open,
        [(name.clone(), p, b2.revision), (name, p, x.revision)]
    );
}

#[tokio::test]
async fn no_push_extends_the_branch_of_another() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let (p, u) = pushed(&env, &mira).await;
    let b1 = take(&env, capture("op1", "b1", p, None)).await.unwrap();
    let after = Some(b1.revision);
    // Not under another name, nor off another base, nor off what is no capture.
    let refused = "a capture follows one of its own branch";
    for wrong in [
        capture("op2", "b2", p, after),
        capture("op1", "b2", u, after),
        capture("op1", "b2", p, Some(u)),
    ] {
        let taken = take(&env, wrong).await;
        assert!(
            matches!(taken, Err(Error::Invalid(why)) if why == refused),
            "{taken:?}"
        );
    }
    let b3 = take(&env, capture("op2", "b3", u, None)).await.unwrap();
    let open = branches(&env, &mira).await;
    assert_eq!(
        open,
        [
            (Some("op1".into()), p, b1.revision),
            (Some("op2".into()), u, b3.revision)
        ]
    );
}

#[tokio::test]
async fn a_capture_after_a_resolved_one_opens_the_branch_again() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let (p, u) = pushed(&env, &mira).await;
    let b1 = take(&env, capture("op1", "b1", p, None)).await.unwrap();
    let at = At {
        conflict: b1.conflict.unwrap(),
        head: u,
        tip: b1.revision,
    };
    let keep = resolution(&mira, F, "r", at, Choice::Head);
    let merged = env.files.resolve(&mira, keep, None).await.unwrap();
    let after = Some(b1.revision);
    let b2 = take(&env, capture("op1", "b2", p, after)).await.unwrap();
    assert_eq!(env.files.head(&mira, F).await.unwrap().id, merged.revision);
    let open = branches(&env, &mira).await;
    assert_eq!(open, [(Some("op1".into()), p, b2.revision)]);
}

#[tokio::test]
async fn an_unresolved_branch_keeps_its_base_and_all_its_captures() {
    let env = Env::with(policy()).await;
    let mira = env.actor("mira").await;
    let (p, u) = pushed(&env, &mira).await;
    let b1 = take(&env, capture("op1", "b1", p, None)).await.unwrap();
    let after = Some(b1.revision);
    let b2 = take(&env, capture("op1", "b2", p, after)).await.unwrap();
    let later = over(&mira, F, "later", u);
    env.files.save(&mira, later, &pdf("later")).await.unwrap();
    env.clock.advance(400 * 24 * 60 * 60_000);
    let gone = env.files.expire().await.unwrap().revisions;
    assert!(!gone.contains(&p), "{gone:?}");
    assert!(!gone.contains(&b1.revision) && !gone.contains(&b2.revision));
}

#[tokio::test]
async fn a_capture_needs_a_live_editor_and_no_session_publishes_one() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let (p, _) = pushed(&env, &mira).await;
    let what = capture("op1", "b", p, None);
    let outsider = Holder::new("outsider");
    let bytes = pdf("synthetic-b");
    let refused = env.files.capture(&outsider, what.clone(), &bytes, &Nothing);
    assert_is!(refused.await, Err(Error::Denied));
    let command = Command::Capture(what);
    let staged = env.files.stage(&mira, &command, &bytes).await.unwrap();
    env.files.upload(&mira, &staged, &bytes).await.unwrap();
    let published = env.files.publish(&mira, &command, Some(&staged)).await;
    assert_is!(published, Err(Error::Expired));
}

#[tokio::test]
async fn a_capture_must_name_a_job_and_a_known_base() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let (p, _) = pushed(&env, &mira).await;
    let named = Capture {
        save: "sync:0".into(),
        ..capture("op1", "b", p, None)
    };
    assert_is!(take(&env, named).await, Err(Error::Invalid(_)));
    let nowhere = capture("op1", "b", p + 1000, None);
    assert_is!(take(&env, nowhere).await, Err(Error::Invalid(_)));
}
