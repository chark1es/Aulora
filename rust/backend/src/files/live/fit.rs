//! Where the places of an edit are in a document that others have changed since, and what
//! became of an edit once it is in. As in the server's own editors, nothing is ever put
//! somewhere similar.
use super::super::{
    edit::Refusal,
    engines::{align, nearly},
};
use super::{doc::Tab, plan::Plan};
use aulora_api::{
    documents::WordEdit,
    files::{Place, Review},
};

const PARAGRAPH: &str = "somebody changed or removed that paragraph";
const TABLE: &str = "somebody changed that table";
pub(super) const LOST: &str = "somebody changed what would be removed";

fn moved<T>(why: &'static str) -> Result<T, Refusal> {
    Err(Refusal::Moved(why.into()))
}

fn placed(map: &[Option<usize>], at: usize, why: &'static str) -> Result<usize, Refusal> {
    match map.get(at) {
        Some(Some(found)) => Ok(*found),
        _ => moved(why),
    }
}

fn texts(tab: &Tab) -> Vec<String> {
    tab.texts().into_iter().map(|(text, _)| text).collect()
}

/// The same edit with the places that it has in `theirs`.
fn place(own: &Tab, theirs: &Tab, edit: &WordEdit) -> Result<WordEdit, Refusal> {
    let mut edit = edit.clone();
    match &mut edit {
        WordEdit::InsertRow { table, .. }
        | WordEdit::RemoveRow { table, .. }
        | WordEdit::InsertColumn { table, .. }
        | WordEdit::RemoveColumn { table, .. } => {
            let map = align(&own.tables(), &theirs.tables());
            *table = placed(&map, *table, TABLE)?;
        }
        WordEdit::JoinParagraphs { paragraph, .. } => {
            let map = align(&texts(own), &texts(theirs));
            let next = placed(&map, *paragraph + 1, PARAGRAPH)?;
            *paragraph = placed(&map, *paragraph, PARAGRAPH)?;
            if next != *paragraph + 1 {
                return moved(PARAGRAPH);
            }
        }
        WordEdit::Type { paragraph, .. }
        | WordEdit::FormatText { paragraph, .. }
        | WordEdit::Link { paragraph, .. }
        | WordEdit::FormatParagraph { paragraph, .. }
        | WordEdit::SplitParagraph { paragraph, .. }
        | WordEdit::RemoveParagraph { paragraph, .. }
        | WordEdit::InsertTable { paragraph, .. } => {
            let map = align(&texts(own), &texts(theirs));
            *paragraph = placed(&map, *paragraph, PARAGRAPH)?;
        }
    }
    Ok(edit)
}

/// All steps for the document as it is now. Each is made to both, because the next one
/// counts from there. What was right in the old one and isn't in the new one has moved.
pub(super) fn refit(own: &Tab, theirs: &Tab, steps: &[WordEdit]) -> Result<Vec<WordEdit>, Refusal> {
    let (mut own, mut theirs) = (own.clone(), theirs.clone());
    let mut made = Vec::with_capacity(steps.len());
    for step in steps {
        let there = place(&own, &theirs, step)?;
        let same = own.loses(step) == theirs.loses(&there);
        // Wrong already where it was seen: that is for the plan to say.
        Plan::new(&mut own)?.step(step)?;
        if !same {
            return moved(LOST);
        }
        let done = Plan::new(&mut theirs).and_then(|mut plan| plan.step(&there));
        done.map_err(|why| match why {
            Refusal::No(why) => Refusal::Moved(why),
            why => why,
        })?;
        made.push(there);
    }
    Ok(made)
}

/// Compares what the edit should have made with what the document holds now. Says whether
/// anything is different, and lists each paragraph of the edit that reads differently.
pub(super) fn review(expected: &Tab, now: &Tab) -> (bool, Vec<Review>) {
    let (wanted, found) = (expected.texts(), texts(now));
    let plain: Vec<String> = wanted.iter().map(|(text, _)| text.clone()).collect();
    if plain == found {
        return (false, Vec::new());
    }
    let exact = align(&plain, &found);
    let near = nearly(&exact, found.len());
    let odd = wanted.into_iter().enumerate();
    let odd = odd.filter(|(at, (_, touched))| *touched && exact[*at].is_none());
    let review = odd.map(|(at, (yours, _))| Review {
        yours,
        at: near[at].map(|index| Place::Paragraph { index }),
        now: near[at].map(|at| found[at].clone()),
    });
    (true, review.collect())
}
