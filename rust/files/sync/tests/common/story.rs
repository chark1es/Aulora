//! What step 4 made of a story, as its cases ask for it.

use super::{Kind, Side, World, pdf, runner};
use aulora_drive_sync::Capture;
use aulora_files::{Choice, Resolve};

impl World {
    /// Another user's revision, by its content.
    pub fn revision_of(&self, text: &str) -> String {
        let ids = self.fake.revisions_of(&self.drive_file);
        let holds = |id: &String| self.fake.bytes_of(&self.drive_file, id) == pdf(text);
        ids.into_iter().find(holds).expect("a revision with it")
    }

    pub async fn capture_of(&self, revision: &str) -> Capture {
        let status = self.status().await;
        let found = status
            .captures
            .iter()
            .find(|c| c.drive_revision == revision);
        found
            .unwrap_or_else(|| panic!("{revision} was not captured: {status:?}"))
            .clone()
    }

    /// Each gap that names the revision, as `G7 why`.
    pub async fn gaps_of(&self, revision: &str) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT reason || ' ' || detail FROM drive_gaps
             WHERE link_id=$1 AND revision_id=$2 ORDER BY reason, detail",
        )
        .bind(&self.link)
        .bind(revision)
        .fetch_all(&self.base.pool)
        .await
        .unwrap()
    }

    pub async fn parents_of(&self, aulora: i64) -> Vec<i64> {
        let files = &self.base.files;
        let found = files.revision(&self.mira, &self.file, aulora).await;
        found.unwrap().parents
    }

    /// The branch in the log that a capture is on.
    pub async fn branch_of(&self, revision: &str) -> String {
        sqlx::query_scalar("SELECT branch FROM drive_captures WHERE link_id=$1 AND revision_id=$2")
            .bind(&self.link)
            .bind(revision)
            .fetch_one(&self.base.pool)
            .await
            .unwrap()
    }

    /// What the journal says of a pin: its state, and why it is nobody's.
    pub async fn pin_of(&self, revision: &str) -> Option<(String, Option<String>)> {
        sqlx::query_as(
            "SELECT state,reason FROM drive_pins WHERE drive_file_id=$1 AND revision_id=$2",
        )
        .bind(&self.drive_file)
        .bind(revision)
        .fetch_optional(&self.base.pool)
        .await
        .unwrap()
    }

    /// A person resolves the newest open conflict. Gives the resolution.
    pub async fn resolve(&self, choice: Choice) -> i64 {
        runner::tell(|| format!("  a conflict is resolved: {choice:?}"));
        let merged = matches!(choice, Choice::Merged).then(|| pdf("synthetic-merged"));
        let files = &self.base.files;
        let open = files.conflicts(&self.mira, &self.file).await.unwrap();
        let conflict = open.last().expect("an open conflict");
        let command = Resolve {
            file: self.file.clone(),
            save: format!("resolve-{}", conflict.id),
            epoch: self.mira.epoch,
            conflict: conflict.id,
            head: files.head(&self.mira, &self.file).await.unwrap().id,
            tip: conflict.tip,
            choice,
        };
        let done = files.resolve(&self.mira, command, merged.as_deref()).await;
        done.unwrap().revision
    }

    /// The conflicted copy as a world of its own: its link, its file.
    pub async fn copy(&self) -> World {
        let copy = self.status().await.copy.expect("a copy");
        self.beside(copy.link.expect("a linked copy"), copy.drive_file)
    }

    /// From now on this list has no last page, and each one takes ten seconds.
    pub fn endless(&self, list: Kind) {
        self.fake.state().endless = Some(list);
        let clock = self.clock.clone();
        self.fake.set_hook(move |_, kind, side| {
            if (kind, side) == (list, Side::Before) {
                clock.advance(10_000);
            }
        });
    }

    pub fn ends_again(&self) {
        self.fake.state().endless = None;
        self.fake.clear_hook();
    }

    /// The gap of this kind that a person has to decide about.
    pub async fn gap(&self, starts: &str) -> i64 {
        let status = self.status().await;
        let found = status
            .gaps
            .iter()
            .find(|g| !g.reviewed && format!("{} {}", g.reason, g.detail).starts_with(starts));
        found
            .unwrap_or_else(|| panic!("no {starts}: {status:?}"))
            .id
    }

    /// The revision's exact bytes are in the log, beside the head, after
    /// `parent`, with these gaps and no other.
    pub async fn recovered(&self, revision: &str, parent: i64, gaps: &[&str]) -> Capture {
        let capture = self.capture_of(revision).await;
        assert_eq!(self.parents_of(capture.revision).await, [parent]);
        let bytes = self.bytes(capture.revision).await;
        assert_eq!(bytes, self.fake.bytes_of(&self.drive_file, revision));
        assert_eq!(self.gaps_of(revision).await, gaps, "of {revision}");
        let head = self.base.files.head(&self.mira, &self.file).await.unwrap();
        assert_ne!(head.id, capture.revision, "never on the way to the head");
        capture
    }
}
