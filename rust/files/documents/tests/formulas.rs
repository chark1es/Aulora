//! Which new formulas are written: only ones Excel takes without offering to
//! repair the workbook.

mod common;
mod fixtures;

use aulora_documents::Format;
use common::*;
use fixtures::workbook::{Book, number, row, sheet};

/// `Data!A1` set, with the names `Rate` and `Cells`.
fn named() -> Vec<u8> {
    let rows = row(1, &[number("A1", 1.0)]);
    let mut book = Book::new(vec![("Data", sheet("", &rows, ""))]);
    book.workbook = "<definedNames><definedName name=\"Rate\">Data!$A$1</definedName>\
        <definedName name=\"Cells\">Data!$A$1:$A$3</definedName></definedNames>"
        .into();
    book.build()
}

/// Why `text` isn't written to `Data!B1`; None once it is and reads back.
fn verdict(bytes: &[u8], text: &str) -> Option<&'static str> {
    let edit = set(bytes, "Data", "B1", formula(text));
    match apply(Format::Xlsx, bytes, &[edit]) {
        Ok(done) => {
            assert_eq!(content(&done.bytes, "Data", "B1"), formula(text));
            None
        }
        Err(refusal) => Some(refusal.0),
    }
}

/// The formulas that didn't get the verdict expected.
fn wrong(cases: &[&str], expected: Option<&str>) -> Vec<String> {
    let bytes = named();
    let got = cases.iter().map(|c| (c, verdict(&bytes, c)));
    got.filter(|(_, got)| *got != expected)
        .map(|(case, got)| format!("{case}: {got:?}"))
        .collect()
}

#[test]
fn a_new_formula_must_be_one_excel_will_take() {
    let bytes = named();
    let good = [
        "A1+1",
        "SUM(A1:A3,-2)*3%",
        "IF(A1>=2,\"a \"\"b\"\"\",#N/A)",
        "Data!A1&Rate",
        "SUM({1,2;3,4})",
        "TODAY()-(1+A:A)",
        "_xlfn.XLOOKUP(1,A1:A3,B1:B3,)",
    ];
    assert_eq!(wrong(&good, None), Vec::<String>::new());
    let invalid = "the formula isn't valid";
    let unsupported = "the formula uses something this editor can't write";
    let function = "the formula uses a function this editor can't write safely";
    for (bad, why) in [
        ("", invalid),
        ("1+", invalid),
        ("SUM(A1", invalid),
        ("SUM(1,)+)", invalid),
        ("(1+2", invalid),
        ("SUM((A1,B1))", unsupported),
        ("(1,2)", unsupported),
        ("1E308", invalid),
        ("SUM(1,2E400)", invalid),
        ("1 2", invalid),
        ("\"open", invalid),
        ("{A1}", invalid),
        ("SUM(1+)", invalid),
        ("XLOOKUP(1,A1,A1)", function),
        ("MYADDIN()", function),
        ("SUM(Sales[Qty])", unsupported),
        ("[1]Sheet1!A1", unsupported),
        ("A1#", unsupported),
        (
            "Nowhere!A1",
            "the formula names a sheet the workbook doesn't have",
        ),
        (
            "Unknown+1",
            "the formula uses a name the workbook doesn't define",
        ),
    ] {
        assert_eq!(verdict(&bytes, bad), Some(why), "{bad}");
    }
}

#[test]
fn a_new_formula_gives_each_function_a_count_it_takes() {
    let bad = [
        "VLOOKUP(1)",
        "IF()",
        "IF(1)",
        "ROUND(1)",
        "PI(1)",
        "NOW(1)",
        "RAND(,)",
        "SUMIFS(A1,A1)",
        "SUMIFS(A1,A1,1,A1)",
        "COUNTIFS(A1)",
        "COUNTIFS(A1,1,A1)",
        "AVERAGEIFS(A1,A1,1,A1)",
        "_xlfn.IFS(TRUE,1,FALSE)",
        "_xlfn.MAXIFS(A1,A1)",
        "_xlfn.SWITCH(1,2)",
        "SUM(IF(1,2,3,4))",
    ];
    let why = "the formula gives a function the wrong number of arguments";
    assert_eq!(wrong(&bad, Some(why)), Vec::<String>::new());
    let good = [
        "IF(1,,2)",
        "SUMIFS(A1,A1,1)",
        "COUNTIFS(A1,1,A1,2)",
        "SUM(1,)",
        "PI()+NOW()",
        "_xlfn.SWITCH(1,2,3)",
        "_xlfn.SWITCH(1,2,3,4)",
        "_xlfn.IFS(TRUE,1)",
        "IF(SUM(1,2,3),MAX(4,5),0)",
    ];
    assert_eq!(wrong(&good, None), Vec::<String>::new());
}

#[test]
fn a_text_constant_in_a_formula_has_excels_limit() {
    let text = |length: usize| format!("\"{}\"", "x".repeat(length));
    let bytes = named();
    assert_eq!(verdict(&bytes, &text(255)), None);
    assert_eq!(verdict(&bytes, &text(256)), Some("the formula isn't valid"));
    // A doubled quote is one character.
    let quotes = format!("\"{}\"", "\"\"".repeat(255));
    assert_eq!(verdict(&bytes, &quotes), None);
}

#[test]
fn an_array_constant_is_a_rectangle_of_constants() {
    let bad = [
        "SUM({1,2;3})",
        "SUM({1;2,3})",
        "SUM({})",
        "SUM({1,})",
        "SUM({-\"a\"})",
        "SUM({-TRUE})",
        "SUM({1+1})",
        "SUM({--1})",
        "SUM({10%})",
        "SUM({A1})",
        "SUM({{1}})",
        "SUM({(1)})",
    ];
    assert_eq!(
        wrong(&bad, Some("the formula isn't valid")),
        Vec::<String>::new()
    );
    let good = [
        "SUM({-1,+2;3,-4.5E2})",
        "COUNTA({\"a\",TRUE;FALSE,#N/A})",
        "SUM({1;2;3})*SUM({4})",
    ];
    assert_eq!(wrong(&good, None), Vec::<String>::new());
}

/// Each function with a parameter Excel only takes as a reference, with `?`
/// where that parameter stands. The rest of each call is sound.
const REFERENCE_ARGUMENTS: [&str; 57] = [
    "COUNTIF(?,1)",
    "COUNTIFS(?,1)",
    "COUNTIFS(A1:A3,1,?,2)",
    "COUNTBLANK(?)",
    "SUMIF(?,1)",
    "SUMIF(A1:A3,1,?)",
    "AVERAGEIF(?,1)",
    "AVERAGEIF(A1:A3,1,?)",
    "SUMIFS(?,A1:A3,1)",
    "SUMIFS(A1:A3,?,1)",
    "SUMIFS(A1:A3,A1:A3,1,?,2)",
    "AVERAGEIFS(?,A1:A3,1)",
    "AVERAGEIFS(A1:A3,?,1)",
    "_xlfn.MAXIFS(?,A1:A3,1)",
    "_xlfn.MAXIFS(A1:A3,?,1)",
    "_xlfn.MINIFS(?,A1:A3,1)",
    "_xlfn.MINIFS(A1:A3,?,1)",
    "RANK(1,?)",
    "_xlfn.RANK.EQ(1,?)",
    "_xlfn.RANK.AVG(1,?,0)",
    "SUBTOTAL(9,?)",
    "SUBTOTAL(9,A1:A3,?)",
    "_xlfn.AGGREGATE(9,4,?)",
    "_xlfn.AGGREGATE(9,4,A1:A3,?)",
    "_xlfn.AGGREGATE(A1,4,?)",
    "ROW(?)",
    "COLUMN(?)",
    "AREAS(?)",
    "PHONETIC(?)",
    "OFFSET(?,1,0)",
    "CELL(\"row\",?)",
    "SUM(COUNTIF(?,1),2)",
    "IF(COUNTBLANK(?)>0,1,2)",
    "DAVERAGE(?,1,A1:A3)",
    "DAVERAGE(A1:A3,1,?)",
    "DCOUNT(?,1,A1:A3)",
    "DCOUNT(A1:A3,1,?)",
    "DCOUNTA(?,1,A1:A3)",
    "DCOUNTA(A1:A3,1,?)",
    "DGET(?,1,A1:A3)",
    "DGET(A1:A3,1,?)",
    "DMAX(?,1,A1:A3)",
    "DMAX(A1:A3,1,?)",
    "DMIN(?,1,A1:A3)",
    "DMIN(A1:A3,1,?)",
    "DPRODUCT(?,1,A1:A3)",
    "DPRODUCT(A1:A3,1,?)",
    "DSTDEV(?,1,A1:A3)",
    "DSTDEV(A1:A3,1,?)",
    "DSTDEVP(?,1,A1:A3)",
    "DSTDEVP(A1:A3,1,?)",
    "DSUM(?,1,A1:A3)",
    "DSUM(A1:A3,1,?)",
    "DVAR(?,1,A1:A3)",
    "DVAR(A1:A3,1,?)",
    "DVARP(?,1,A1:A3)",
    "DVARP(A1:A3,1,?)",
];

/// The cases that didn't get the verdict expected, with `argument` put in.
fn put_in(bytes: &[u8], argument: &str, expected: Option<&str>) -> Vec<String> {
    let formulas = REFERENCE_ARGUMENTS.iter().map(|f| f.replace('?', argument));
    formulas
        .map(|f| (verdict(bytes, &f), f))
        .filter(|(got, _)| *got != expected)
        .map(|(got, f)| format!("{f}: {got:?}"))
        .collect()
}

const NOT_A_REFERENCE: &str = "the formula gives a value where only a cell or range will do";

#[test]
fn a_parameter_that_takes_a_reference_is_not_given_a_value() {
    let bytes = named();
    for value in [
        "1", "\"a\"", "{1,2}", "A1+1", "-A1", "SUM(A1)", "TRUE", "#N/A", "1+#REF!",
    ] {
        let wrong = put_in(&bytes, value, Some(NOT_A_REFERENCE));
        assert_eq!(wrong, Vec::<String>::new(), "{value}");
    }
}

#[test]
fn a_parameter_that_takes_a_reference_is_given_each_kind_of_one() {
    let bytes = named();
    for reference in [
        "A2",
        "$A$1:$A$3",
        "Data!A:A",
        "'Data'!1:3",
        "Cells",
        "Data!Cells",
        "#REF!",
        "Data!#REF!",
        "(A2)",
        "OFFSET(A1,1,0)",
        "INDIRECT(\"A2\")",
        "INDEX(A1:A3,2)",
        "IF(A1>0,A2,Cells)",
        "CHOOSE(1,A2,INDEX(A1:A3,2))",
    ] {
        let wrong = put_in(&bytes, reference, None);
        assert_eq!(wrong, Vec::<String>::new(), "{reference}");
    }
}

#[test]
fn a_call_gives_a_reference_only_if_all_its_results_do() {
    let bytes = named();
    for value in [
        "IF(A1>0,A2,1)",
        "IF(A1>0,A2)",
        "IF(A1>0,A2,)",
        "CHOOSE(1,A2,\"b\")",
        "_xlfn.IFS(A1>0,A2)",
        "",
    ] {
        let formula = format!("COUNTBLANK({value})");
        let got = verdict(&bytes, &formula);
        // With nothing inside, the count of arguments is what is wrong.
        let count = "the formula gives a function the wrong number of arguments";
        let why = if value.is_empty() {
            count
        } else {
            NOT_A_REFERENCE
        };
        assert_eq!(got, Some(why), "{formula}");
    }
    // Left out, where the parameter may be.
    for formula in ["ROW()", "COLUMN()", "CELL(\"row\")", "SUMIF(A1:A3,1,)"] {
        assert_eq!(verdict(&bytes, formula), None, "{formula}");
    }
    // AGGREGATE's array form takes a value.
    for formula in [
        "_xlfn.AGGREGATE(14,6,A1:A3*2,1)",
        "_xlfn.AGGREGATE(15,6,{1,2},1)",
    ] {
        assert_eq!(verdict(&bytes, formula), None, "{formula}");
    }
    assert_eq!(verdict(&bytes, "ROWS({1;2})+COLUMNS(A1*1)"), None);
}

const INVALID: &str = "the formula isn't valid";

#[test]
fn a_comma_follows_only_a_complete_argument_or_none() {
    let bad = [
        "SUM(1+,2)",
        "IF(A1*,4,5)",
        "SUM(-,1)",
        "SUM(A1&,1)",
        "SUM(1,2<,3)",
    ];
    assert_eq!(wrong(&bad, Some(INVALID)), Vec::<String>::new());
    let good = ["IF(A1,,5)", "IF(,4,5)", "SUM(1%,-2,)"];
    assert_eq!(wrong(&good, None), Vec::<String>::new());
}

/// Every pair of neighbours, at the top, in a call and in parentheses, judged
/// against what may stand before and after each.
#[test]
fn every_pair_of_neighbouring_tokens_is_judged() {
    let tokens = ["1", "+", "*", "%", ",", "(", ")"];
    let bytes = named();
    let mut mistaken = Vec::new();
    for (open, close) in [("", ""), ("SUM(", ")"), ("(", ")")] {
        for first in tokens {
            for second in tokens {
                let text = format!("{open}1+{first}{second}{close}");
                let wanted = expected(&text);
                if (verdict(&bytes, &text).is_none()) != wanted {
                    mistaken.push(format!("{text}: should be {wanted}"));
                }
            }
        }
    }
    assert_eq!(mistaken, Vec::<String>::new());
}

/// A reading of these few tokens by recursive descent, sharing nothing with the
/// state machine it judges.
fn expected(text: &str) -> bool {
    let chars: Vec<char> = text.strip_prefix("SUM").unwrap_or(text).chars().collect();
    let call = text.starts_with("SUM(");
    let mut at = 0;
    let parsed = if call {
        arguments(&chars, &mut at)
    } else {
        expression(&chars, &mut at)
    };
    parsed && at == chars.len()
}

fn expression(chars: &[char], at: &mut usize) -> bool {
    loop {
        while matches!(chars.get(*at), Some('+')) {
            *at += 1;
        }
        match chars.get(*at) {
            // Digits side by side are one number.
            Some('1') => {
                while chars.get(*at) == Some(&'1') {
                    *at += 1;
                }
            }
            Some('(') => {
                *at += 1;
                if !expression(chars, at) || chars.get(*at) != Some(&')') {
                    return false;
                }
                *at += 1;
            }
            _ => return false,
        }
        while chars.get(*at) == Some(&'%') {
            *at += 1;
        }
        if !matches!(chars.get(*at), Some('+' | '*')) {
            return true;
        }
        *at += 1;
    }
}

/// `(` then arguments, each an expression or nothing, then `)`.
fn arguments(chars: &[char], at: &mut usize) -> bool {
    *at += 1;
    loop {
        if !matches!(chars.get(*at), Some(',' | ')')) && !expression(chars, at) {
            return false;
        }
        match chars.get(*at) {
            Some(',') => *at += 1,
            Some(')') => {
                *at += 1;
                return true;
            }
            _ => return false,
        }
    }
}
