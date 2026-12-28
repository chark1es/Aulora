//! Any bytes open or are refused, and a file that opens can be read, marked and
//! flattened without a panic. What is written always passes its own check.
#![no_main]

use aulora_pdf::{Comment, Date, Document, Flatten, Limits, Mark, Point, Seen};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        stream: 1 << 20,
        inflated: 4 << 20,
        steps: 200_000,
        ..Limits::default()
    };
    let Ok(document) = Document::open(data, limits) else {
        return;
    };
    for page in 0..document.pages().len().min(4) {
        let _ = document.text(page);
        let _ = document.annotations(page);
    }
    let failed = "the edited file failed its check";
    if let Err(why) = document.flatten(Flatten { comments: true }) {
        assert_ne!(why.0, failed);
    }
    let Some(page) = document.pages().first() else {
        return;
    };
    let mark = Mark::Comment(Comment {
        page: 0,
        at: Point {
            x: page.crop.left,
            y: page.crop.bottom,
        },
        text: "a".into(),
        color: [1.0; 3],
        author: "b".into(),
        date: Date {
            year: 2026,
            month: 1,
            day: 1,
            hour: 0,
            minute: 0,
            second: 0,
        },
        name: "fuzz".into(),
    });
    let seen = Seen {
        page_count: document.pages().len(),
        pages: document.pages().to_vec(),
    };
    if let Err(why) = document.annotate(&seen, &[mark]) {
        assert_ne!(why.0, failed);
    }
});
