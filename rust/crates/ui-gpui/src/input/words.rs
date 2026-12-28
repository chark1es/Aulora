//! Where words begin and end, for moving and deleting by word.
use unicode_segmentation::UnicodeSegmentation;

/// The start of the word before `offset`, or of the text.
pub(super) fn before(text: &str, offset: usize) -> usize {
    let starts = text.unicode_word_indices().map(|(start, _)| start);
    starts.take_while(|it| *it < offset).last().unwrap_or(0)
}

/// Where the caret goes from `offset` towards the end of the text: past the
/// word, or on Windows to the next one.
pub(super) fn after(text: &str, offset: usize) -> usize {
    let mut words = text.unicode_word_indices();
    words
        .find_map(|(start, word)| {
            let stop = if cfg!(windows) {
                start
            } else {
                start + word.len()
            };
            (stop > offset).then_some(stop)
        })
        .unwrap_or(text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_found_in_every_script() {
        let text = "Lake, l’été 地図";
        let starts = |at| before(text, at);
        assert_eq!(starts(text.len()), text.find('図').unwrap());
        assert_eq!(starts(text.find('地').unwrap()), 6);
        assert_eq!((starts(6), starts(3), starts(0)), (0, 0, 0));
        let (first, second) = if cfg!(windows) {
            (6, text.find('地').unwrap())
        } else {
            (4, 6 + "l’été".len())
        };
        assert_eq!((after(text, 0), after(text, first)), (first, second));
        assert_eq!(after(text, text.len()), text.len());
    }
}
