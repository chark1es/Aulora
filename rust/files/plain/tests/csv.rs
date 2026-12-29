//! A grid edit changes the bytes of its own fields and no others.

use aulora_plain::{CsvEdit, CsvLimits, Grid, TextFile, TextLimits};
use rand::{Rng, SeedableRng, rngs::StdRng};

fn grid(text: &str) -> Grid {
    Grid::read(text, None, CsvLimits::default()).unwrap()
}

fn values(text: &str) -> Vec<Vec<String>> {
    let grid = grid(text);
    let rows = (0..grid.row_count()).map(|r| grid.row(r).unwrap());
    rows.map(|row| row.iter().map(|f| f.value.clone()).collect())
        .collect()
}

fn apply(text: &str, edit: &CsvEdit) -> Result<String, &'static str> {
    let mut file = TextFile::open(text.as_bytes(), TextLimits::default()).unwrap();
    file.apply_csv(1, &grid(text), edit).map_err(|why| why.0)?;
    let done = file.text().to_owned();
    while file.undo() {}
    assert_eq!(file.text(), text);
    Ok(done)
}

fn set(text: &str, row: usize, column: usize, value: &str) -> String {
    let edit = CsvEdit::Set {
        row,
        column,
        seen: grid(text).value(row, column).into(),
        value: value.into(),
    };
    apply(text, &edit).unwrap()
}

#[test]
fn quotes_breaks_and_short_rows_are_read() {
    let text = "a,\"b \"\"x\"\", c\",\r\n\"two\r\nlines\"\r\n\r\n=1+1,d";
    let found = values(text);
    assert_eq!(found[0], ["a", "b \"x\", c", ""]);
    assert_eq!(found[1], ["two\r\nlines"]);
    assert_eq!(found[2], [""]);
    // A formula is text here and stays text.
    assert_eq!(found[3], ["=1+1", "d"]);
    assert_eq!(grid(text).column_count(), 3);
    assert_eq!(values(""), Vec::<Vec<String>>::new());
}

#[test]
fn the_delimiter_is_worked_out_or_given() {
    for (text, delimiter) in [
        ("a,b\n1,2\n", ','),
        ("a;b;c\n1,5;2;3\n", ';'),
        ("a\tb\n1\t2,2\n", '\t'),
        ("a|b\n", '|'),
        ("alone\n", ','),
        // In quotes it parts nothing.
        ("a,\"b;c;d\"\n", ','),
        ("5\" pipe;3\" pipe\n", ';'),
    ] {
        assert_eq!(grid(text).delimiter, delimiter, "{text}");
    }
    let limits = CsvLimits::default();
    assert_eq!(
        Grid::read("a,b;c", Some(';'), limits).unwrap().value(0, 0),
        "a,b"
    );
    assert!(Grid::read("a", Some('x'), limits).is_err());
}

#[test]
fn the_line_that_names_the_delimiter_is_no_row() {
    let text = "sep=;\r\n1,5;2,5;3,5\r\n4;5;6\r\n";
    assert_eq!(values(text), [["1,5", "2,5", "3,5"], ["4", "5", "6"]]);
    assert_eq!(set(text, 0, 0, "7"), "sep=;\r\n7;2,5;3,5\r\n4;5;6\r\n");
    let gone = apply(text, &CsvEdit::RemoveColumn { column: 0 }).unwrap();
    assert_eq!(gone, "sep=;\r\n2,5;3,5\r\n5;6\r\n");
    let row = CsvEdit::InsertRow {
        row: 0,
        values: vec!["a".into(), "b".into()],
    };
    assert_eq!(apply("sep=|\n1|2\n", &row).unwrap(), "sep=|\na|b\n1|2\n");
    // Also if nothing else is there yet.
    assert_eq!(values("SEP=,\n"), Vec::<Vec<String>>::new());
    assert_eq!(apply("sep=,\n", &row).unwrap(), "sep=,\na,b\n");
    // These are only text.
    for text in ["sep=;", "sep=;;\n", "sep=x\n", "step=;\n"] {
        assert!(values(text)[0][0].contains("ep="), "{text}");
    }
}

#[test]
fn setting_a_field_leaves_the_rest() {
    let text = "a,\"b\",c\r\n1,2\r\n";
    assert_eq!(set(text, 0, 0, "x"), "x,\"b\",c\r\n1,2\r\n");
    assert_eq!(set(text, 0, 1, "y"), "a,\"y\",c\r\n1,2\r\n");
    assert_eq!(
        set(text, 1, 0, "1,\"5\""),
        "a,\"b\",c\r\n\"1,\"\"5\"\"\",2\r\n"
    );
    assert_eq!(set(text, 1, 1, "x\ny"), "a,\"b\",c\r\n1,\"x\r\ny\"\r\n");
    // Past the row's last field, those between are made.
    assert_eq!(set(text, 1, 3, "z"), "a,\"b\",c\r\n1,2,,z\r\n");
    assert_eq!(set("a\nb\n", 1, 0, ""), "a\n\"\"\n");
}

#[test]
fn rows_and_columns_come_and_go() {
    let text = "a,b\n1\n3,4";
    let row = |row, values: &[&str]| CsvEdit::InsertRow {
        row,
        values: values.iter().map(|v| (*v).to_owned()).collect(),
    };
    let done = |edit| apply(text, &edit).unwrap();
    assert_eq!(done(row(1, &["x", "y,"])), "a,b\nx,\"y,\"\n1\n3,4");
    assert_eq!(done(row(3, &["x"])), "a,b\n1\n3,4\nx");
    assert_eq!(apply("", &row(0, &["x"])).unwrap(), "x\n");
    assert_eq!(apply("a\n", &row(1, &[""])).unwrap(), "a\n\"\"\n");
    assert_eq!(done(CsvEdit::RemoveRow { row: 0 }), "1\n3,4");
    assert_eq!(done(CsvEdit::RemoveRow { row: 2 }), "a,b\n1");
    assert_eq!(done(CsvEdit::InsertColumn { column: 0 }), ",a,b\n,1\n,3,4");
    assert_eq!(done(CsvEdit::InsertColumn { column: 1 }), "a,,b\n1,\n3,,4");
    assert_eq!(done(CsvEdit::InsertColumn { column: 2 }), "a,b,\n1\n3,4,");
    assert_eq!(done(CsvEdit::RemoveColumn { column: 0 }), "b\n\"\"\n4");
    assert_eq!(done(CsvEdit::RemoveColumn { column: 1 }), "a\n1\n3");
}

#[test]
fn an_edit_leaves_it_clear_which_character_parts_the_columns() {
    // Quoted for a comma alone, these would be three columns.
    assert_eq!(set("A,B", 0, 0, "x;y;z"), "\"x;y;z\",B");
    assert_eq!(set("A,B", 0, 1, "x;y;z"), "A,\"x;y;z\"");
    assert_eq!(set("a;b\n", 0, 0, "x,y,z"), "\"x,y,z\";b\n");
    // It is clear without quotes too, so there are none.
    assert_eq!(set("a,b\n1,2\n", 1, 0, "x;y"), "a,b\nx;y,2\n");
    assert_eq!(set("a;b\n1;2\n", 0, 0, "x,y"), "x,y;b\n1;2\n");
    // What parts them now was in a field that nobody touched.
    let gone = apply("x;y,1\nz;w,2\n", &CsvEdit::RemoveColumn { column: 1 });
    assert_eq!(gone.unwrap(), "\"x;y\"\n\"z;w\"\n");
    let row = CsvEdit::InsertRow {
        row: 0,
        values: vec!["p;q".into(), "r|s|t".into()],
    };
    let made = apply("a\r\nb,c\r\n", &row).unwrap();
    assert_eq!(made, "\"p;q\",\"r|s|t\"\r\na\r\nb,c\r\n");
    // A line that would name a delimiter is still a row.
    assert_eq!(set("a\nb\n", 0, 0, "sep=;"), "\"sep=;\"\nb\n");
    assert_eq!(set("a;\nb;c\n", 0, 0, "sep="), "\"sep=\";\nb;c\n");
    // The first row would have one column, and then a comma is as good.
    let first = CsvEdit::RemoveRow { row: 0 };
    let why = "after that the file would be read as a table with other columns";
    assert_eq!(apply("a;b\nc\nd;e\n", &first), Err(why));
}

#[test]
fn a_last_row_that_becomes_empty_stays() {
    let remove = |text: &str, column| apply(text, &CsvEdit::RemoveColumn { column }).unwrap();
    for (text, column, made) in [
        ("a,b\nx,", 0, "b\n\"\""),
        ("a,b\n,x", 1, "a\n\"\""),
        ("a,b\nx,\n", 0, "b\n\n"),
        ("a,b\nx", 0, "b\n\"\""),
        ("a,b,c\nx,", 0, "b,c\n\"\""),
    ] {
        assert_eq!(remove(text, column), made, "{text:?}");
        assert_eq!(values(made).len(), 2, "{text:?}");
    }
    // An empty line in front of the last row.
    let made = apply("a\n\nb", &CsvEdit::RemoveRow { row: 2 }).unwrap();
    assert_eq!((made.as_str(), values(&made).len()), ("a\n\n", 2));
}

#[test]
fn what_does_not_fit_is_refused() {
    let limits = CsvLimits {
        rows: 2,
        columns: 2,
        fields: 3,
    };
    let refused = |text| Grid::read(text, Some(','), limits).unwrap_err().0;
    let large = "the table is too large to show as a grid";
    assert_eq!(refused("a\nb\nc\n"), large);
    assert_eq!(refused("a,b,c"), large);
    assert_eq!(refused("a,b\nc,d"), large);
    let quotes = "the table's quotes don't match, so it can only be edited as text";
    assert_eq!(refused("\"a"), quotes);
    assert_eq!(refused("\"a\"b"), quotes);
    let text = "a,b\n";
    let edit = CsvEdit::Set {
        row: 0,
        column: 0,
        seen: "x".into(),
        value: "y".into(),
    };
    assert_eq!(
        apply(text, &edit),
        Err("the field changed since it was read")
    );
    let gone = CsvEdit::RemoveRow { row: 1 };
    assert_eq!(apply(text, &gone), Err("no such row"));
    let only = CsvEdit::RemoveColumn { column: 0 };
    assert_eq!(apply("a\n", &only), Err("the only column can't be removed"));
    // A grid read from other text says so rather than editing the wrong place.
    let mut file = TextFile::open(b"longer,text\n", TextLimits::default()).unwrap();
    let found = file.apply_csv(1, &grid(text), &CsvEdit::RemoveRow { row: 0 });
    assert_eq!(found.unwrap_err().0, "the text changed since it was read");
}

/// Random tables and edits against a table held as rows of strings.
#[test]
fn random_edits_make_the_table_they_should() {
    let mut random = StdRng::seed_from_u64(11);
    let words = [
        "",
        "a",
        "b c",
        "1,5",
        "say \"hi\"",
        "two\nlines",
        "é",
        "x;y;z",
        "p|q",
        "\t",
    ];
    for _ in 0..500 {
        let (width, ended) = (random.random_range(2..5), random.random_bool(0.5));
        let word = |random: &mut StdRng| words[random.random_range(0..words.len())].to_owned();
        let mut table: Vec<Vec<String>> = (0..random.random_range(1..5))
            .map(|_| (0..width).map(|_| word(&mut random)).collect())
            .collect();
        let quote = |v: &String| format!("\"{}\"", v.replace('"', "\"\""));
        let mut text: String = table
            .iter()
            .map(|row| row.iter().map(quote).collect::<Vec<_>>().join(",") + "\n")
            .collect();
        if !ended {
            text.pop();
        }
        for _ in 0..4 {
            let row = random.random_range(0..table.len());
            let width = table[0].len();
            let column = random.random_range(0..width);
            let edit = match random.random_range(0..5) {
                0 => {
                    let value = word(&mut random);
                    let seen = std::mem::replace(&mut table[row][column], value.clone());
                    CsvEdit::Set {
                        row,
                        column,
                        seen,
                        value,
                    }
                }
                1 => {
                    let values: Vec<String> = (0..width).map(|_| word(&mut random)).collect();
                    table.insert(row, values.clone());
                    CsvEdit::InsertRow { row, values }
                }
                2 if table.len() > 1 => {
                    table.remove(row);
                    CsvEdit::RemoveRow { row }
                }
                3 if width > 1 => {
                    table.iter_mut().for_each(|r| drop(r.remove(column)));
                    CsvEdit::RemoveColumn { column }
                }
                _ => {
                    table
                        .iter_mut()
                        .for_each(|r| r.insert(column, String::new()));
                    CsvEdit::InsertColumn { column }
                }
            };
            text = {
                let read = Grid::read(&text, Some(','), CsvLimits::default()).unwrap();
                let mut file = TextFile::open(text.as_bytes(), TextLimits::default()).unwrap();
                file.apply_csv(1, &read, &edit).unwrap();
                file.text().to_owned()
            };
            let read = grid(&text);
            let rows = (0..read.row_count()).map(|r| read.row(r).unwrap());
            let found: Vec<Vec<String>> = rows
                .map(|row| row.iter().map(|f| f.value.clone()).collect())
                .collect();
            assert_eq!(found, table, "{edit:?} gave {text:?}");
        }
    }
}
