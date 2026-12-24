//! M0d PDF smoke case: one highlight on a file in the log, saved over the
//! revision it was made from. Set `AULORA_PDF_OUT` to keep the committed
//! download for the checks in `pdf/oracle/`.

mod common;
#[path = "../pdf/tests/fixtures/mod.rs"]
mod fixtures;

use aulora_files::{Create, Format};
use aulora_pdf::{Date, Document, Highlight, Limits, Quad, Rect, Seen};
use common::*;
use fixtures::document::Sheet;
use fixtures::{Form, cases};
use sha2::{Digest, Sha256};

fn asked(sheet: &Sheet) -> Highlight {
    let [left, bottom, right, top] = sheet.line();
    Highlight {
        page: 1,
        quads: vec![Quad::upright(Rect {
            left,
            bottom,
            right,
            top,
        })],
        color: [1.0, 0.85, 0.2],
        opacity: 0.8,
        author: "Mira".into(),
        note: Some("check the total".into()),
        date: Date {
            year: 2026,
            month: 12,
            day: 23,
            hour: 10,
            minute: 0,
            second: 0,
        },
        name: "smoke-1".into(),
    }
}

fn keep(original: &[u8], committed: &[u8], document: &Document, asked: &Highlight) {
    let Some(root) = std::env::var_os("AULORA_PDF_OUT") else {
        return;
    };
    cases::write(
        root.as_ref(),
        "smoke",
        original,
        committed,
        document.pages(),
        std::slice::from_ref(asked),
    );
}

#[tokio::test]
async fn one_highlight_makes_one_new_head_and_leaves_the_source() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let sheets = [Sheet::default(), Sheet::default()];
    let original = fixtures::document::file(&sheets).build(Form::Stream);
    let digest = Sha256::digest(&original);
    let file = F;
    let command = Create {
        name: "Ridgeline-Plan.pdf".into(),
        format: Format::Pdf,
        ..new_file(&mira, file)
    };
    let created = env.files.create(&mira, command, &original).await.unwrap();

    let opened = bytes(&env.files, &mira, file, created.revision).await;
    let document = Document::open(&opened, Limits::default()).unwrap();
    let seen = Seen {
        page_count: document.pages().len(),
        pages: document.pages().to_vec(),
    };
    let highlight = asked(&sheets[1]);
    let done = document
        .highlight(&seen, std::slice::from_ref(&highlight))
        .unwrap();
    let command = over(&mira, file, "highlight", created.revision);
    let saved = env.files.save(&mira, command, &done.bytes).await.unwrap();

    assert!(!saved.is_sibling() && saved.conflict.is_none());
    assert_eq!(
        env.files.head(&mira, file).await.unwrap().id,
        saved.revision
    );
    assert_eq!(env.files.history(&mira, file, 0).await.unwrap().len(), 2);
    assert!(env.files.conflicts(&mira, file).await.unwrap().is_empty());
    let committed = bytes(&env.files, &mira, file, saved.revision).await;
    assert_eq!(committed, done.bytes);
    assert!(committed.starts_with(&original));
    let source = bytes(&env.files, &mira, file, created.revision).await;
    assert_eq!(Sha256::digest(&source), digest, "the source is as it was");
    let after = Document::open(&committed, Limits::default()).unwrap();
    assert_eq!(after.pages(), document.pages());
    keep(&original, &committed, &document, &highlight);
    env.consistent().await;
    env.drop_database().await;
}
