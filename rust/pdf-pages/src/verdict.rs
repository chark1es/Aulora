//! What a long run over damaged files says in the end. Its first line is all that somebody has
//! to read who only wants to know whether it went well.

/// Real files that have to be damaged too. Their addresses can stop working, and those that are
/// made here know nothing of what other programs write.
pub const REAL: usize = 40;
/// So many files a second at least. A shared computer with four processors does about 80.
const EACH_SECOND: u64 = 10;

/// What came of a run.
#[derive(Clone, Copy, Debug, Default)]
pub struct Run {
    pub seconds: u64,
    /// Files that other programs made, before the damage.
    pub real: usize,
    pub all: u64,
    pub drawn: u64,
    /// Files that did more than end their own process.
    pub wrong: u64,
    /// The process stopped working before the time was over.
    pub broken: bool,
}

/// Why the run doesn't count as passed. Nothing if it does.
pub fn faults(run: &Run) -> Vec<String> {
    let mut all = Vec::new();
    if run.wrong > 0 {
        all.push(format!(
            "{} files did more than end their own process. They are in the artifact.",
            run.wrong
        ));
    }
    if run.broken {
        all.push("The process stopped working before the time was over.".into());
    }
    if run.real < REAL {
        all.push(format!(
            "Only {} real files could be fetched, and {REAL} are needed. Start it again, or look at real.sha256.",
            run.real
        ));
    }
    if run.all < run.seconds * EACH_SECOND {
        all.push(format!(
            "Only {} files in {} seconds, which is too few to say anything.",
            run.all, run.seconds
        ));
    }
    // If hardly any file can be opened, the damage never gets to what draws it.
    if run.drawn < run.all / 4 {
        all.push(format!(
            "Only {} of {} files were drawn, so most never got far enough.",
            run.drawn, run.all
        ));
    }
    all
}
