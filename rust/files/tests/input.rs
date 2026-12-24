//! Size limits and the type check, through the public API.

mod common;

use aulora_files::{Actor, Create, Error, Format};
use common::*;

const DOCX: (&str, &str) = ("wordprocessingml.document", "word/document.xml");
const XLSX: (&str, &str) = ("spreadsheetml.sheet", "xl/workbook.xml");
const PPTX: (&str, &str) = ("presentationml.presentation", "ppt/presentation.xml");

fn declared(actor: &Actor, file: &str, format: Format) -> Create {
    Create {
        format,
        ..new_file(actor, file)
    }
}

async fn invalid(env: &Env, actor: &Actor, format: Format, bytes: &[u8], why: &str) {
    let command = declared(actor, "bad", format);
    match env.files.create(actor, command, bytes).await {
        Err(Error::Invalid(reason)) => assert_eq!(reason, why),
        other => panic!("{why}: {other:?}"),
    }
}

#[tokio::test]
async fn each_declared_type_is_accepted() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    for (file, format, (kind, main)) in [
        ("d", Format::Docx, DOCX),
        ("x", Format::Xlsx, XLSX),
        ("p", Format::Pptx, PPTX),
    ] {
        let package = office(kind, main, "synthetic");
        let command = declared(&mira, file, format);
        let done = env.files.create(&mira, command, &package).await.unwrap();
        assert_eq!(bytes(&env.files, &mira, file, done.revision).await, package);
    }
    create(&env.files, &mira, "f").await;
    env.drop_database().await;
}

#[tokio::test]
async fn content_that_does_not_match_is_refused() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let docx = office(DOCX.0, DOCX.1, "synthetic");
    let mismatch = "content does not match the declared type";
    invalid(&env, &mira, Format::Pdf, &docx, "not a PDF").await;
    invalid(&env, &mira, Format::Pdf, b"%PDF-1.7 cut off", "not a PDF").await;
    invalid(&env, &mira, Format::Docx, &pdf("x"), "not a ZIP package").await;
    invalid(&env, &mira, Format::Xlsx, &docx, "main part is missing").await;
    let relabelled = office(DOCX.0, XLSX.1, "synthetic");
    invalid(&env, &mira, Format::Xlsx, &relabelled, mismatch).await;
    let macros = zip(&[
        (
            "[Content_Types].xml",
            b"application/vnd.ms-word.document.macroEnabled.main+xml",
        ),
        (DOCX.1, b"x"),
    ]);
    invalid(&env, &mira, Format::Docx, &macros, mismatch).await;
    let untyped = zip(&[(DOCX.1, b"x")]);
    let why = "content types are missing or unreadable";
    invalid(&env, &mira, Format::Docx, &untyped, why).await;
    assert!(env.stored().await.is_empty());
    env.drop_database().await;
}

#[tokio::test]
async fn decompression_and_entry_counts_are_bounded() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let huge = vec![b' '; 2 * 1024 * 1024];
    let bloated = zip(&[("[Content_Types].xml", &huge), (DOCX.1, b"x")]);
    let why = "content types are too large";
    invalid(&env, &mira, Format::Docx, &bloated, why).await;
    let names: Vec<String> = (0..10_001).map(|n| n.to_string()).collect();
    let mut entries: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b""[..])).collect();
    entries.push((DOCX.1, b"x"));
    let crowded = zip(&entries);
    invalid(&env, &mira, Format::Docx, &crowded, "too many entries").await;
    env.drop_database().await;
}

#[tokio::test]
async fn sizes_names_and_ids_are_limited() {
    let env = Env::with(policy().max_bytes(64)).await;
    let mira = env.actor("mira").await;
    let large = pdf(&"x".repeat(64));
    invalid(&env, &mira, Format::Pdf, &large, "file is too large").await;
    let long = "x".repeat(65);
    for id in ["", "../up", "with space", long.as_str()] {
        let refused = env
            .files
            .create(&mira, new_file(&mira, id), &pdf("x"))
            .await;
        assert!(matches!(refused, Err(Error::Invalid(_))), "{id:?}");
    }
    let mut unnamed = new_file(&mira, "n");
    unnamed.name = " ".into();
    let refused = env.files.create(&mira, unnamed, &pdf("x")).await;
    assert!(matches!(refused, Err(Error::Invalid("file name"))));
    env.drop_database().await;
}
