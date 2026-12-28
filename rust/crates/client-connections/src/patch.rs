//! The changes of a file, as GitHub sends them.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Where the next lines are, such as "@@ -1,4 +1,6 @@ fn main()".
    Place,
    Same,
    Added,
    Removed,
    /// Says something about the line before, such as that the file has no last line break.
    Note,
}

impl Kind {
    /// For a screen reader, because a color says nothing there.
    pub fn name(self) -> &'static str {
        match self {
            Self::Place => "Place",
            Self::Same => "Unchanged",
            Self::Added => "Added",
            Self::Removed => "Removed",
            Self::Note => "Note",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line<'a> {
    pub kind: Kind,
    /// Its number before and after the change.
    pub old: Option<u32>,
    pub new: Option<u32>,
    /// Without the sign in front.
    pub text: &'a str,
}

/// Reads "@@ -12,4 +12,6 @@": where the lines begin before and after.
fn place(line: &str) -> Option<(u32, u32)> {
    let mut parts = line.strip_prefix("@@ -")?.split(' ');
    let number = |part: &str| part.split(',').next()?.parse().ok();
    let old = number(parts.next()?)?;
    let new = number(parts.next()?.strip_prefix('+')?)?;
    Some((old, new))
}

/// The lines of a patch in order, with their numbers.
pub fn lines(patch: &str) -> Vec<Line<'_>> {
    let (mut old, mut new) = (0_u32, 0_u32);
    let mut out = vec![];
    for text in patch.lines() {
        if let Some((from, to)) = place(text) {
            (old, new) = (from, to);
            out.push(Line {
                kind: Kind::Place,
                old: None,
                new: None,
                text,
            });
            continue;
        }
        let (kind, rest) = match text.as_bytes().first() {
            Some(b'+') => (Kind::Added, &text[1..]),
            Some(b'-') => (Kind::Removed, &text[1..]),
            Some(b'\\') => (Kind::Note, text[1..].trim_start()),
            Some(b' ') => (Kind::Same, &text[1..]),
            // Some tools leave the space of an empty line out.
            _ => (Kind::Same, text),
        };
        let before = matches!(kind, Kind::Same | Kind::Removed);
        let after = matches!(kind, Kind::Same | Kind::Added);
        out.push(Line {
            kind,
            old: before.then_some(old),
            new: after.then_some(new),
            text: rest,
        });
        old = old.saturating_add(u32::from(before));
        new = new.saturating_add(u32::from(after));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_line_has_its_number_on_both_sides() {
        let patch = "@@ -3,3 +3,4 @@ fn main() {\n one\n-two\n+zwei\n+drei\n\n\\ No newline at end of file\n@@ -40 +41 @@\n+x";
        let found: Vec<_> = lines(patch)
            .into_iter()
            .map(|line| (line.kind, line.old, line.new, line.text))
            .collect();
        let expected = [
            (Kind::Place, None, None, "@@ -3,3 +3,4 @@ fn main() {"),
            (Kind::Same, Some(3), Some(3), "one"),
            (Kind::Removed, Some(4), None, "two"),
            (Kind::Added, None, Some(4), "zwei"),
            (Kind::Added, None, Some(5), "drei"),
            (Kind::Same, Some(5), Some(6), ""),
            (Kind::Note, None, None, "No newline at end of file"),
            (Kind::Place, None, None, "@@ -40 +41 @@"),
            (Kind::Added, None, Some(41), "x"),
        ];
        assert_eq!(found, expected);
    }

    #[test]
    fn odd_text_is_shown_as_it_is() {
        assert_eq!(lines("").len(), 0);
        let odd = lines("@@ nonsense\nä");
        assert!(odd.iter().all(|line| line.kind == Kind::Same));
        assert_eq!(odd[1].text, "ä");
    }
}
