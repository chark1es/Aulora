//! How the check finds a package's main part and its type, as OPC defines them,
//! and what may follow the end of the archive. All packages are synthetic.

mod common;

use aulora_files::{Actor, Error, Format};
use common::*;

const WORD: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const MAIN: &str = "word/document.xml";
const MISMATCH: &str = "content does not match the declared type";

fn package(types: &str, relationships: &str, main: &str) -> Vec<u8> {
    let types = format!("<Types>{types}</Types>");
    zip(&[
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", relationships.as_bytes()),
        (main, b"<synthetic/>"),
    ])
}

fn default(extension: &str, kind: &str) -> String {
    format!("<Default Extension=\"{extension}\" ContentType=\"{kind}\"/>")
}

fn named(part: &str, kind: &str) -> String {
    format!("<Override PartName=\"/{part}\" ContentType=\"{kind}\"/>")
}

/// Offer the bytes as a new Word file. `None` means it was taken.
async fn verdict(env: &Env, actor: &Actor, bytes: &[u8]) -> Option<&'static str> {
    let mut command = new_file(actor, &format!("{:032x}", rand::random::<u128>()));
    command.format = Format::Docx;
    match env.files.create(actor, command, bytes).await {
        Ok(_) => None,
        Err(Error::Invalid(why)) => Some(why),
        Err(other) => panic!("{other}"),
    }
}

async fn judge(cases: Vec<(&str, Vec<u8>, Option<&str>)>) {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let mut wrong = Vec::new();
    for (name, bytes, expected) in cases {
        let got = verdict(&env, &mira, &bytes).await;
        if got != expected {
            wrong.push(format!("{name}: expected {expected:?}, got {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    env.drop_database().await;
}

#[tokio::test]
async fn a_default_types_the_main_part_unless_an_override_does() {
    let typed = |types: String| package(&types, &rels(MAIN), MAIN);
    let twice = "the main part is declared twice";
    judge(vec![
        ("default", typed(default("xml", WORD)), None),
        ("extension case", typed(default("XML", WORD)), None),
        (
            "override wins",
            typed(default("xml", "application/xml") + &named(MAIN, WORD)),
            None,
        ),
        (
            "override wins, wrongly",
            typed(default("xml", WORD) + &named(MAIN, "text/plain")),
            Some(MISMATCH),
        ),
        (
            "other extension",
            typed(default("rels", WORD)),
            Some(MISMATCH),
        ),
        (
            "two defaults",
            typed(default("xml", WORD) + &default("Xml", WORD)),
            Some(twice),
        ),
        (
            "two defaults under an override",
            typed(default("xml", WORD) + &default("xml", WORD) + &named(MAIN, WORD)),
            Some(twice),
        ),
    ])
    .await;
}

#[tokio::test]
async fn the_main_part_is_the_one_the_relationships_name() {
    let second = "word/document2.xml";
    let strict = "http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument";
    let typed = |relationships: &str, part: &str| package(&named(part, WORD), relationships, part);
    let plain = rels(MAIN);
    let one =
        |rest: &str| format!("<Relationships><Relationship Id=\"rId1\" {rest}/></Relationships>");
    let two = plain.replace(
        "</Relationships>",
        &format!("<Relationship Id=\"rId2\" Type=\"{OFFICE_DOCUMENT}\" Target=\"{MAIN}\"/></Relationships>"),
    );
    let external = one(&format!(
        "Type=\"{OFFICE_DOCUMENT}\" Target=\"{MAIN}\" TargetMode=\"External\""
    ));
    let none = one(&format!(
        "Type=\"urn:other/officeDocument\" Target=\"{MAIN}\""
    ));
    let bad = "main document target is invalid";
    let unnamed = "no main document relationship";
    judge(vec![
        ("another name", typed(&rels(second), second), None),
        (
            "from the root",
            typed(&rels("/word/document.xml"), MAIN),
            None,
        ),
        (
            "strict",
            typed(&plain.replace(OFFICE_DOCUMENT, strict), MAIN),
            None,
        ),
        (
            "another case",
            typed(&rels("Word/Document.xml"), MAIN),
            None,
        ),
        (
            "two",
            typed(&two, MAIN),
            Some("two main document relationships"),
        ),
        (
            "external",
            typed(&external, MAIN),
            Some("main document is external"),
        ),
        ("unrecognised type", typed(&none, MAIN), Some(unnamed)),
        (
            "escape",
            typed(&rels("../word/document.xml"), MAIN),
            Some(bad),
        ),
        (
            "escape inside",
            typed(&rels("word/../../x.xml"), MAIN),
            Some(bad),
        ),
        (
            "empty segment",
            typed(&rels("word//document.xml"), MAIN),
            Some(bad),
        ),
        (
            "missing",
            typed(&rels(second), MAIN),
            Some("main part is missing"),
        ),
        (
            "no relationships part",
            zip(&[("[Content_Types].xml", b"<Types/>"), (MAIN, b"x")]),
            Some("package relationships are missing"),
        ),
        (
            "relationships too large",
            typed(&" ".repeat(2 * 1024 * 1024), MAIN),
            Some("package relationships are too large"),
        ),
    ])
    .await;
}

#[tokio::test]
async fn only_blank_bytes_may_follow_the_archive() {
    let docx = office("wordprocessingml.document", MAIN, "synthetic");
    let after = |tail: &[u8]| [&docx[..], tail].concat();
    let not_zip = Some("not a ZIP package");
    judge(vec![
        ("newline", after(b"\n"), None),
        ("blank and NUL", after(b"\r\n \t\0\0"), None),
        ("4 KiB", after(&[0; 4096]), None),
        ("over 4 KiB", after(&[0; 4097]), not_zip),
        ("a letter", after(b"\nx"), not_zip),
        ("a second archive", after(&docx), Some("damaged package")),
    ])
    .await;
}

/// What is stored is what was sent, trailing newline and all.
#[tokio::test]
async fn trailing_bytes_are_stored_as_uploaded() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    let sent = [&office("wordprocessingml.document", MAIN, "x")[..], b"\n"].concat();
    let mut command = new_file(&mira, F);
    command.format = Format::Docx;
    let done = env.files.create(&mira, command, &sent).await.unwrap();
    assert_eq!(bytes(&env.files, &mira, F, done.revision).await, sent);
    env.drop_database().await;
}
