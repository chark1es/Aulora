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

/// A package whose main part is `part`, typed, with these relationships.
fn related(relationships: &str, part: &str) -> Vec<u8> {
    package(&named(part, WORD), relationships, part)
}

/// Relationships holding one relationship with these attributes.
fn one(attributes: &str) -> String {
    format!("<Relationships><Relationship Id=\"rId1\" {attributes}/></Relationships>")
}

#[tokio::test]
async fn the_main_part_is_the_one_the_relationships_name() {
    let second = "word/document2.xml";
    let strict = "http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument";
    let strict = rels(MAIN).replace(OFFICE_DOCUMENT, strict);
    let from_root = rels("/word/document.xml");
    let other_case = rels("Word/Document.xml");
    judge(vec![
        ("another name", related(&rels(second), second), None),
        ("from the root", related(&from_root, MAIN), None),
        ("strict", related(&strict, MAIN), None),
        ("another case", related(&other_case, MAIN), None),
    ])
    .await;
}

#[tokio::test]
async fn a_doubtful_main_relationship_is_refused() {
    let office = format!("Type=\"{OFFICE_DOCUMENT}\" Target=\"{MAIN}\"");
    let two = one(&office).replace(
        "</Relationships>",
        &format!("<Relationship Id=\"rId2\" {office}/></Relationships>"),
    );
    let external = one(&format!("{office} TargetMode=\"External\""));
    let other = one(&format!(
        "Type=\"urn:other/officeDocument\" Target=\"{MAIN}\""
    ));
    let unnamed = Some("no main document relationship");
    let twice = Some("two main document relationships");
    let outside = Some("main document is external");
    judge(vec![
        ("two", related(&two, MAIN), twice),
        ("external", related(&external, MAIN), outside),
        ("unrecognised type", related(&other, MAIN), unnamed),
    ])
    .await;
}

#[tokio::test]
async fn a_main_target_outside_the_package_or_missing_is_refused() {
    let bad = Some("main document target is invalid");
    let to = |target: &str| related(&rels(target), MAIN);
    let huge = " ".repeat(2 * 1024 * 1024);
    let unrelated = zip(&[("[Content_Types].xml", b"<Types/>"), (MAIN, b"x")]);
    judge(vec![
        ("escape", to("../word/document.xml"), bad),
        ("escape inside", to("word/../../x.xml"), bad),
        ("empty segment", to("word//document.xml"), bad),
        (
            "missing",
            to("word/document2.xml"),
            Some("main part is missing"),
        ),
        (
            "no relationships part",
            unrelated,
            Some("package relationships are missing"),
        ),
        (
            "relationships too large",
            related(&huge, MAIN),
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
