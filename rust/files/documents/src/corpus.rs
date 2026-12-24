//! Not tests of anything committed: the type check's verdict on files of your
//! own, and an edit of each it accepts, so that both can be tried against a
//! public corpus. See the README.

mod edits;

use crate::Format;

/// The declared type a file's extension stands for. Templates and macro types
/// are tried as their family, which refuses them.
fn declared(path: &str) -> Option<Format> {
    let extension = path.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match extension.as_str() {
        "docx" | "docm" | "dotx" | "dotm" => Format::Docx,
        "xlsx" | "xlsm" | "xltx" | "xltm" => Format::Xlsx,
        "pptx" | "pptm" | "potx" | "potm" | "ppsx" | "ppsm" => Format::Pptx,
        "pdf" => Format::Pdf,
        _ => return None,
    })
}

/// The paths given, one a line.
fn paths() -> String {
    let list = std::env::var("AULORA_FILES_CORPUS")
        .expect("AULORA_FILES_CORPUS: paths, one a line, or @ and a file of them");
    // One environment value holds at most 128 KiB, hence the second form.
    match list.strip_prefix('@') {
        Some(file) => std::fs::read_to_string(file).expect("the list of paths"),
        None => list,
    }
}

#[test]
#[ignore = "needs AULORA_FILES_CORPUS"]
fn print_verdicts() {
    let list = paths();
    let mut panicked = 0;
    for path in list.lines().filter(|line| !line.is_empty()) {
        let Some(format) = declared(path) else {
            println!("skipped: not a type we take\t{path}");
            continue;
        };
        let verdict = match std::fs::read(path) {
            Err(error) => format!("unreadable: {error}"),
            Ok(bytes) => match std::panic::catch_unwind(|| format.check(&bytes)) {
                Ok(Ok(main)) => format!("accepted: {main:?}"),
                Ok(Err(why)) => format!("refused: {why}"),
                Err(_) => {
                    panicked += 1;
                    "panicked".into()
                }
            },
        };
        println!("{verdict}\t{path}");
    }
    assert_eq!(panicked, 0, "the check must never panic");
}
