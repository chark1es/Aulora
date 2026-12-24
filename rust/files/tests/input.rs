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
    let command = declared(actor, FREE, format);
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
        (G, Format::Docx, DOCX),
        (COPY, Format::Xlsx, XLSX),
        (TAKEN, Format::Pptx, PPTX),
    ] {
        let package = office(kind, main, "synthetic");
        let command = declared(&mira, file, format);
        let done = env.files.create(&mira, command, &package).await.unwrap();
        assert_eq!(bytes(&env.files, &mira, file, done.revision).await, package);
    }
    create(&env.files, &mira, F).await;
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
    invalid(&env, &mira, Format::Xlsx, &docx, mismatch).await;
    let relabelled = office(DOCX.0, XLSX.1, "synthetic");
    invalid(&env, &mira, Format::Xlsx, &relabelled, mismatch).await;
    let macro_types = "<Types><Override PartName=\"/word/document.xml\" ContentType=\
        \"application/vnd.ms-word.document.macroEnabled.main+xml\"/></Types>";
    let macros = zip(&[
        ("[Content_Types].xml", macro_types.as_bytes()),
        ("_rels/.rels", rels(DOCX.1).as_bytes()),
        (DOCX.1, b"x"),
    ]);
    invalid(&env, &mira, Format::Docx, &macros, mismatch).await;
    let untyped = zip(&[(DOCX.1, b"x")]);
    let why = "content types are missing";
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
        assert_is!(refused, Err(Error::Invalid(_)));
    }
    let mut unnamed = new_file(&mira, F);
    unnamed.name = " ".into();
    let refused = env.files.create(&mira, unnamed, &pdf("x")).await;
    assert_is!(refused, Err(Error::Invalid("file name")));
    env.drop_database().await;
}

/// A small, honest Word package.
fn docx() -> Vec<u8> {
    office(DOCX.0, DOCX.1, "synthetic")
}

fn find(bytes: &[u8], signature: &[u8], nth: usize) -> usize {
    let found = bytes
        .windows(4)
        .enumerate()
        .filter(|(_, w)| *w == signature);
    found.map(|(at, _)| at).nth(nth).expect("signature")
}

fn put32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

/// The package with ZIP64 end records declaring `entries`.
fn zip64(plain: &[u8], entries: u64) -> Vec<u8> {
    let end = plain.len() - 22;
    let word = |at: usize| u32::from_le_bytes(plain[at..at + 4].try_into().unwrap());
    let (size, offset) = (word(end + 12), word(end + 16));
    let mut record = b"PK\x06\x06".to_vec();
    record.extend(44u64.to_le_bytes());
    record.extend([45, 0, 45, 0]);
    record.extend([0; 8]);
    for value in [entries, entries, u64::from(size), u64::from(offset)] {
        record.extend(value.to_le_bytes());
    }
    let mut locator = b"PK\x06\x07".to_vec();
    locator.extend([0; 4]);
    locator.extend((end as u64).to_le_bytes());
    locator.extend(1u32.to_le_bytes());
    let mut short = plain[end..].to_vec();
    short[8..12].copy_from_slice(&[0xff; 4]);
    [&plain[..end], &record, &locator, &short].concat()
}

#[tokio::test]
async fn end_records_are_judged_before_the_directory() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    // Counts and sizes that the directory never gets the chance to contradict.
    let mut many = docx();
    let end = many.len() - 22;
    many[end + 8..end + 12].copy_from_slice(&[0x60, 0xea, 0x60, 0xea]);
    invalid(&env, &mira, Format::Docx, &many, "too many entries").await;
    let mut wide = docx();
    let end = wide.len() - 22;
    put32(&mut wide, end + 12, 8 * 1024 * 1024);
    let why = "directory is too large";
    invalid(&env, &mira, Format::Docx, &wide, why).await;
    let many = zip64(&docx(), 1 << 40);
    invalid(&env, &mira, Format::Docx, &many, "too many entries").await;
    // An honest ZIP64 package is read.
    let mut command = declared(&mira, FREE, Format::Docx);
    command.save = "zip64".into();
    let honest = zip64(&docx(), 3);
    env.files.create(&mira, command, &honest).await.unwrap();
    env.drop_database().await;
}

#[tokio::test]
async fn entries_two_readers_could_take_differently_are_refused() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let types = b"<Types/>".as_slice();
    let base = [("[Content_Types].xml", types), (DOCX.1, b"x")];
    let extra = |name: &'static str| zip(&[base[0], base[1], (name, b"y")]);

    let duplicate = extra("WORD/document.xml");
    let why = "duplicate entry name";
    invalid(&env, &mira, Format::Docx, &duplicate, why).await;

    // Encryption is flag bit 0 of the directory record.
    let mut encrypted = docx();
    let at = find(&encrypted, b"PK\x01\x02", 1);
    encrypted[at + 8] |= 1;
    invalid(&env, &mira, Format::Docx, &encrypted, "encrypted entry").await;

    // The first entry's data reaches into the second's.
    let mut overlapping = docx();
    let first = find(&overlapping, b"PK\x01\x02", 0);
    let packed = u32::from_le_bytes(overlapping[first + 20..first + 24].try_into().unwrap());
    put32(&mut overlapping, first + 20, packed + 40);
    // In both headers, so that they agree and only the overlap is wrong.
    put32(&mut overlapping, 18, packed + 40);
    let why = "overlapping entries";
    invalid(&env, &mira, Format::Docx, &overlapping, why).await;

    let mut renamed = docx();
    let local = find(&renamed, b"PK\x03\x04", 0);
    renamed[local + 30] = b'{';
    let why = "entry names disagree";
    invalid(&env, &mira, Format::Docx, &renamed, why).await;

    let mut prefixed = b"MZ".to_vec();
    prefixed.extend(docx());
    invalid(&env, &mira, Format::Docx, &prefixed, "damaged package").await;
    env.drop_database().await;
}

#[tokio::test]
async fn only_the_main_parts_own_override_counts() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let wanted = format!(
        "application/vnd.openxmlformats-officedocument.{}.main+xml",
        DOCX.0
    );
    let own = format!(
        "<Override PartName=\"/{}\" ContentType=\"{wanted}\"/>",
        DOCX.1
    );
    let plain = format!(
        "<Override PartName=\"/{}\" ContentType=\"text/plain\"/>",
        DOCX.1
    );
    let other = format!("<Override PartName=\"/word/other.xml\" ContentType=\"{wanted}\"/>");
    let mismatch = "content does not match the declared type";
    for (body, why) in [
        (format!("<!-- {own} -->{plain}"), mismatch),
        (format!("{other}{plain}"), mismatch),
        (
            format!("<Default Extension=\"rels\" ContentType=\"{wanted}\"/>"),
            mismatch,
        ),
        (format!("<Extension>{own}</Extension>"), mismatch),
        (format!("{own}{plain}"), "the main part is declared twice"),
    ] {
        let types = format!("<Types>{body}</Types>");
        let relationships = rels(DOCX.1);
        let entries = [
            ("[Content_Types].xml", types.as_bytes()),
            ("_rels/.rels", relationships.as_bytes()),
            (DOCX.1, b"x"),
        ];
        invalid(&env, &mira, Format::Docx, &zip(&entries), why).await;
    }
    env.drop_database().await;
}
