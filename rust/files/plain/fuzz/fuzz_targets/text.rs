//! Any text can be edited as text and as a table, and undone to the byte.
#![no_main]

use aulora_plain::{CsvEdit, CsvLimits, Grid, TextEdit, TextFile, TextLimits};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let [first, second, data @ ..] = data else {
        return;
    };
    let Ok(mut file) = TextFile::open(data, TextLimits::default()) else {
        return;
    };
    let ends = [*first, *second].map(|n| usize::from(n).min(file.text().len()));
    let (start, end) = (ends[0].min(ends[1]), ends[0].max(ends[1]));
    let seen = file.text().get(start..end).unwrap_or_default().to_owned();
    let edit = TextEdit {
        start,
        end,
        seen,
        text: "a\nb".into(),
    };
    let _ = file.apply(1, &[edit]);
    file.model();
    file.find("a", true);
    if let Ok(grid) = Grid::read(file.text(), None, CsvLimits::default())
        && grid.row_count() > 0
    {
        let row = usize::from(*first) % grid.row_count();
        let column = usize::from(*second) % 8;
        let set = CsvEdit::Set {
            row,
            column,
            seen: grid.value(row, column).to_owned(),
            value: "x,\"y\"".into(),
        };
        file.apply_csv(2, &grid, &set).unwrap();
        let again = Grid::read(file.text(), Some(grid.delimiter), CsvLimits::default()).unwrap();
        assert_eq!(again.value(row, column), "x,\"y\"");
        assert_eq!(again.row_count(), grid.row_count());
    }
    while file.undo() {}
    assert_eq!(file.to_bytes(), data);
});
