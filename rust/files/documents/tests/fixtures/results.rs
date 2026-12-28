//! Formulas over a small table, with what Excel's documentation says each gives.
//! `~` stands before a reason: such a result can't be told.
#![allow(dead_code)]

use super::workbook::{Book, S, number, row, sheet, text};
use super::*;

/// Regions, amounts, rates and dates in A1 to D6, and odd values in F.
///
/// | A | B | C | D |
/// | --- | --- | --- | --- |
/// | Region | Amount | Rate | Day |
/// | North | 10 | 0.5 | 46384 |
/// | South | 20 | 1.5 | 45000 |
/// | East | 30 | 2.5 | 36585 |
/// | North | 40 | 3.5 | 43831 |
/// | Q1 | 5 | -1 | 61 |
pub fn data() -> String {
    let rows = [
        ("North", 10.0, 0.5, 46384.0),
        ("South", 20.0, 1.5, 45000.0),
        ("East", 30.0, 2.5, 36585.0),
        ("North", 40.0, 3.5, 43831.0),
        ("Q1", 5.0, -1.0, 61.0),
    ];
    let mut made = row(
        1,
        &["Region", "Amount", "Rate", "Day"]
            .iter()
            .zip(["A1", "B1", "C1", "D1"])
            .map(|(t, a)| text(a, t))
            .chain([
                text("F1", " two  words ").replace("<t>", "<t xml:space=\"preserve\">"),
                number("G1", 1.0),
            ])
            .collect::<Vec<_>>(),
    );
    for (at, (name, amount, rate, day)) in (2..).zip(rows) {
        let mut cells = vec![
            text(&format!("A{at}"), name),
            number(&format!("B{at}"), amount),
            number(&format!("C{at}"), rate),
            number(&format!("D{at}"), day),
        ];
        match at {
            2 => cells.push(format!("<c r=\"F{at}\" t=\"b\"><v>1</v></c>")),
            3 => cells.push(format!("<c r=\"F{at}\" t=\"e\"><v>#DIV/0!</v></c>")),
            4 => cells.push(text("F4", "12.5")),
            5 => cells.push(text("F5", "1,5")),
            _ => {}
        }
        if at < 6 {
            cells.push(number(&format!("G{at}"), f64::from(at)));
        }
        made += &row(at, &cells);
    }
    made
}

/// Each formula, and its result: a number, `"text"`, TRUE, an error or `~`.
pub const RESULTS: &[(&str, &str)] = &[
    // Operators.
    ("1+2*3-4/2", "5"),
    ("-2^2", "4"),
    ("2^3^2", "64"),
    ("50%*B3", "10"),
    ("0.1+0.2=0.3", "TRUE"),
    ("1-0.9-0.1", "0"),
    ("B2&\" of \"&A2", "\"10 of North\""),
    ("1/3&\"\"", "\"0.333333333333333\""),
    ("A2=\"NORTH\"", "TRUE"),
    ("A2<A3", "TRUE"),
    ("1<\"a\"", "TRUE"),
    ("\"a\"<TRUE", "~"),
    ("TRUE=1", "~"),
    ("TRUE=TRUE", "TRUE"),
    ("Z9=FALSE", "TRUE"),
    ("+A2", "\"North\""),
    ("TRUE&A2", "\"TRUENorth\""),
    ("Z9=0", "TRUE"),
    ("Z9=\"\"", "TRUE"),
    ("Z9", "0"),
    ("Z9+1", "1"),
    ("F2+1", "2"),
    ("F4*2", "25"),
    ("\"12.5\"*2", "25"),
    ("1/\"0.5\"", "2"),
    ("-\"1.5\"", "-1.5"),
    ("ABS(\"-12.5\")", "12.5"),
    ("ROUND(F4,0)", "13"),
    ("(1&\".5\")+1", "2.5"),
    ("A2+1", "#VALUE!"),
    ("F3+1", "#DIV/0!"),
    ("1/0", "#DIV/0!"),
    ("F5+1", "~"),
    ("0^0", "~"),
    ("B2:B6+1", "~"),
    ("\"a-b\"<\"ab\"", "~"),
    // Sums and counts.
    ("SUM(B2:B6)", "105"),
    ("SUM(B:B)", "105"),
    ("SUM(B2:B6,C2,TRUE)", "106.5"),
    ("SUM(B2:B6,C2,\"3\",TRUE)", "109.5"),
    ("SUM(B2:B6,\"x\")", "#VALUE!"),
    ("SUM(F1:F2)", "0"),
    ("SUM(F4,1)", "1"),
    ("SUM(1,F4*2)", "26"),
    ("SUM(1,\"2.5\")", "3.5"),
    ("SUM(1,1&2)", "13"),
    ("SUMSQ(\"3\",1)", "10"),
    ("PRODUCT(\"3\",2)", "6"),
    ("MAX(\"3\",1)", "3"),
    ("MIN(\"3\",4)", "3"),
    ("MEDIAN(\"3\",1)", "2"),
    ("VARP(\"3\",1)", "1"),
    ("VAR(\"3\",1)", "2"),
    ("COUNT(\"12.5\",1)", "2"),
    ("SUM(A2:A6)", "0"),
    ("SUM(F1:F3)", "#DIV/0!"),
    ("AVERAGE(B2:B6)", "21"),
    ("AVERAGE(A2:A6)", "#DIV/0!"),
    ("AVERAGE(3,TRUE)", "~"),
    ("COUNT(A1:D6)", "15"),
    ("COUNT(A1:F6)", "15"),
    ("COUNT(1,TRUE)", "2"),
    ("COUNTA(F1:F6)", "5"),
    ("COUNTBLANK(F1:F6)", "1"),
    ("MIN(B2:C6)", "-1"),
    ("MAX(B2:B6,99)", "99"),
    ("MAX(A2:A6)", "0"),
    ("MEDIAN(B2:B6)", "20"),
    ("PRODUCT(B2:B4)", "6000"),
    ("SUMSQ(B2,B3)", "500"),
    ("LARGE(B2:B6,2)", "30"),
    ("SMALL(B2:B6,9)", "#NUM!"),
    ("RANK(B3,B2:B6)", "3"),
    ("RANK(B3,B2:B6,1)", "3"),
    ("RANK(7,B2:B6)", "#N/A"),
    ("VARP(B2:B6)", "164"),
    ("STDEV(1,2,3,4,5)^2", "2.5"),
    ("QUARTILE(B2:B6,1)", "10"),
    ("PERCENTILE(B2:B5,0.5)", "25"),
    // With a condition.
    ("COUNTIF(A2:A6,\"north\")", "2"),
    ("COUNTIF(A2:A6,\"*th\")", "3"),
    ("COUNTIF(A2:A6,\"?ast\")", "1"),
    ("COUNTIF(A2:A6,\"<>North\")", "3"),
    ("COUNTIF(B2:B9,\">=20\")", "3"),
    ("COUNTIF(B2:B9,\"<>20\")", "7"),
    ("COUNTIF(B2:B9,B3)", "1"),
    ("SUMIF(A2:A6,\"North\",B2:B6)", "50"),
    ("SUMIF(A2:A6,\"North\",B2)", "50"),
    ("SUMIF(B2:B6,\"<20\")", "15"),
    ("SUMIFS(B2:B6,A2:A6,\"North\",C2:C6,\">1\")", "40"),
    ("COUNTIFS(A2:A6,\"North\",B2:B6,\">10\")", "1"),
    ("AVERAGEIF(A2:A6,\"North\",B2:B6)", "25"),
    ("AVERAGEIF(A2:A6,\"West\",B2:B6)", "#DIV/0!"),
    ("_xlfn.MAXIFS(B2:B6,A2:A6,\"North\")", "40"),
    ("COUNTIF(F1:F6,12.5)", "~"),
    ("COUNTIF(F2:F2,1)", "~"),
    ("COUNTIF(A2:A6,\"\")", "~"),
    ("SUMPRODUCT(B2:B4,C2:C4)", "110"),
    ("SUMPRODUCT((A2:A6=\"North\")*B2:B6)", "50"),
    ("SUMPRODUCT(--(B2:B6>10),C2:C6)", "7.5"),
    ("SUMPRODUCT(B2:B4,C2:C3)", "#VALUE!"),
    ("SUMPRODUCT(F2:F2,B2:B2)", "0"),
    // Arithmetic.
    ("ROUND(2.5,0)", "3"),
    ("ROUND(-2.5,0)", "-3"),
    ("ROUND(1.005,2)", "1.01"),
    ("ROUND(1234.5,-2)", "1200"),
    ("ROUNDUP(1.21,1)", "1.3"),
    ("ROUNDUP(1.2,1)", "1.2"),
    ("ROUNDDOWN(-1.29,1)", "-1.2"),
    ("TRUNC(-3.7)", "-3"),
    ("INT(-3.2)", "-4"),
    ("MOD(-3,2)", "1"),
    ("MOD(3,-2)", "-1"),
    ("MOD(3,0)", "#DIV/0!"),
    ("QUOTIENT(-7,2)", "-3"),
    ("ABS(C6)", "1"),
    ("SIGN(C6)", "-1"),
    ("SQRT(16)", "4"),
    ("SQRT(-1)", "#NUM!"),
    ("POWER(2,10)", "1024"),
    ("LN(EXP(2))", "2"),
    ("LOG(8,2)", "3"),
    ("LOG10(1000)", "3"),
    ("CEILING(7,3)", "9"),
    ("FLOOR(7,3)", "6"),
    ("EVEN(3)", "4"),
    ("ODD(2)", "3"),
    ("FACT(5)", "120"),
    ("COMBIN(5,2)", "10"),
    ("GCD(12,18)", "6"),
    ("LCM(4,6)", "12"),
    ("DEGREES(PI())", "180"),
    ("ISEVEN(B2)", "TRUE"),
    ("ISODD(B2)", "FALSE"),
    ("PMT(0,10,1000)", "-100"),
    ("FV(0.1,2,0,-100)", "121"),
    ("PV(0.1,1,0,-110)", "100"),
    ("NPV(0.1,110,121)", "200"),
    ("SLN(100,10,9)", "10"),
    // Choices.
    ("IF(B2>5,\"big\",\"small\")", "\"big\""),
    ("IF(B2>50,1)", "FALSE"),
    ("IF(B2>5,,1)", "0"),
    ("IF(TRUE,1,RAND())", "1"),
    ("IF(\"x\",1,2)", "#VALUE!"),
    ("IFERROR(1/0,\"none\")", "\"none\""),
    ("IFERROR(F3,7)", "7"),
    ("_xlfn.IFNA(1/0,7)", "#DIV/0!"),
    ("AND(B2>5,C2<1)", "TRUE"),
    ("OR(B2>50,C2>1)", "FALSE"),
    ("NOT(TRUE)", "FALSE"),
    ("AND(A2:B2)", "TRUE"),
    ("AND({1,0})", "FALSE"),
    ("AND({\"x\"})", "#VALUE!"),
    ("AND({\"x\",TRUE})", "TRUE"),
    ("OR({\"x\",FALSE})", "FALSE"),
    ("_xlfn.XOR({\"x\",TRUE,TRUE})", "FALSE"),
    ("NOT({\"x\",TRUE})", "~"),
    ("NOT(\"x\")", "#VALUE!"),
    ("NOT(F4)", "~"),
    ("IF(\"1\",1,2)", "~"),
    ("IF(\"TRUE\",1,2)", "~"),
    ("_xlfn.XOR(TRUE,TRUE,TRUE)", "TRUE"),
    ("CHOOSE(2,B2,B3,B4)", "20"),
    ("SUM(CHOOSE(2,B2,B3:B4))", "50"),
    ("_xlfn.IFS(B2>50,1,B2>5,2)", "2"),
    ("_xlfn.SWITCH(B2,20,\"a\",10,\"b\",\"c\")", "\"b\""),
    ("ISBLANK(Z9)", "TRUE"),
    ("ISERROR(F3)", "TRUE"),
    ("ISNA(NA())", "TRUE"),
    ("ISNUMBER(F4)", "FALSE"),
    ("ISNUMBER(F2)", "FALSE"),
    ("ISLOGICAL(TRUE)", "TRUE"),
    ("ISTEXT(F4)", "TRUE"),
    ("N(TRUE)", "1"),
    // Looking up.
    ("VLOOKUP(\"south\",A2:C6,2,FALSE)", "20"),
    ("VLOOKUP(\"West\",A2:C6,2,FALSE)", "#N/A"),
    ("VLOOKUP(\"South\",A2:C6,4,FALSE)", "#REF!"),
    ("VLOOKUP(2.5,G1:G5,1)", "2"),
    ("VLOOKUP(20,B2:C6,2)", "~"),
    ("HLOOKUP(\"Rate\",A1:D6,3,FALSE)", "1.5"),
    ("MATCH(30,B2:B6,0)", "3"),
    ("MATCH(3.5,G1:G5)", "3"),
    ("MATCH(0,G1:G5)", "#N/A"),
    ("MATCH(1,F2:F3,0)", "~"),
    ("INDEX(A1:D6,3,2)", "20"),
    ("INDEX(B2:B6,MATCH(\"East\",A2:A6,0))", "30"),
    ("SUM(INDEX(A2:D6,0,2))", "105"),
    ("INDEX(B2:B6,9)", "#REF!"),
    ("_xlfn.XLOOKUP(\"East\",A2:A6,B2:B6)", "30"),
    ("_xlfn.XLOOKUP(\"West\",A2:A6,B2:B6,\"none\")", "\"none\""),
    ("ROWS(A2:C6)*COLUMNS(A2:C6)", "15"),
    ("ROWS({1,2,3;4,5,6})", "2"),
    ("COLUMNS({1,2,3;4,5,6})", "3"),
    ("ROWS(B2)", "1"),
    ("ROW(B5)", "5"),
    // Text.
    ("LEFT(A2,2)&RIGHT(A2)&MID(A2,2,3)", "\"Nohort\""),
    ("LEN(F1)", "12"),
    ("TRIM(F1)", "\"two words\""),
    ("UPPER(A2)&LOWER(A2)", "\"NORTHnorth\""),
    ("PROPER(\"it's a TEST\")", "\"It'S A Test\""),
    ("SUBSTITUTE(\"a-b-c\",\"-\",\"+\")", "\"a+b+c\""),
    ("SUBSTITUTE(\"a-b-c\",\"-\",\"+\",2)", "\"a-b+c\""),
    ("REPLACE(\"abcdef\",2,3,\"X\")", "\"aXef\""),
    ("FIND(\"t\",A2)", "4"),
    ("FIND(\"T\",A2)", "#VALUE!"),
    ("SEARCH(\"T\",A2)", "4"),
    ("EXACT(A2,\"north\")", "FALSE"),
    ("REPT(\"ab\",3)", "\"ababab\""),
    ("CONCATENATE(A2,1)", "\"North1\""),
    ("CONCATENATE(A2,1,TRUE)", "\"North1TRUE\""),
    ("_xlfn.CONCAT(A2:A3,\"!\")", "\"NorthSouth!\""),
    (
        "_xlfn.TEXTJOIN(\", \",TRUE,A2:A4,Z9)",
        "\"North, South, East\"",
    ),
    ("TEXT(1234.5,\"#,##0.00\")", "\"1,234.50\""),
    ("TEXT(0.256,\"0%\")", "\"26%\""),
    ("TEXT(D2,\"yyyy\")", "~"),
    ("VALUE(\"12.5\")", "12.5"),
    ("LEN(\"\u{1f389}\")", "~"),
    // Dates.
    ("DATE(2026,12,28)", "46384"),
    ("DATE(2026,14,1)", "46419"),
    ("YEAR(D2)*10000+MONTH(D2)*100+DAY(D2)", "20261228"),
    ("DAY(D4)", "29"),
    ("WEEKDAY(D2)", "2"),
    ("WEEKDAY(D2,2)", "1"),
    ("EDATE(DATE(2026,1,31),1)", "46081"),
    ("EOMONTH(DATE(2024,1,15),1)", "45351"),
    ("_xlfn.DAYS(D2,D3)", "1384"),
    ("HOUR(0.75)*100+MINUTE(0.5104166666666666)", "1815"),
    ("TIME(6,0,0)", "0.25"),
    ("YEAR(60)", "~"),
    ("TODAY()", "~"),
    ("RAND()", "~"),
    ("OFFSET(B2,1,0)", "~"),
    ("BESSELJ(1,2)", "~"),
    ("{1,2;3,4}", "1"),
];

/// The formulas above that LibreOffice works out by another rule than the one
/// Microsoft documents: what it gives, and the rule. See `calc/rules.rs`. Of an error only
/// that there is one counts.
pub const DIFFERENT: &[(&str, &str, &str)] = &[
    ("SUM(B2:B6,C2,\"3\",TRUE)", "#VALUE!", NUMERAL),
    ("SUM(1,\"2.5\")", "#VALUE!", NUMERAL),
    ("SUM(1,1&2)", "#VALUE!", NUMERAL),
    ("SUMSQ(\"3\",1)", "#VALUE!", NUMERAL),
    ("PRODUCT(\"3\",2)", "#VALUE!", NUMERAL),
    ("MAX(\"3\",1)", "#VALUE!", NUMERAL),
    ("MIN(\"3\",4)", "#VALUE!", NUMERAL),
    ("MEDIAN(\"3\",1)", "#VALUE!", NUMERAL),
    ("VARP(\"3\",1)", "#VALUE!", NUMERAL),
    ("VAR(\"3\",1)", "#VALUE!", NUMERAL),
    ("AND({\"x\",TRUE})", "#VALUE!", PASSED),
    ("OR({\"x\",FALSE})", "#VALUE!", PASSED),
    ("_xlfn.XOR({\"x\",TRUE,TRUE})", "#VALUE!", PASSED),
    ("SUM(F1:F2)", "1", NO_NUMBER),
    ("COUNT(A1:F6)", "16", NO_NUMBER),
    ("SUMPRODUCT(F2:F2,B2:B2)", "10", NO_NUMBER),
    ("ISNUMBER(F2)", "TRUE", NO_NUMBER),
    ("TRUE&A2", "\"1North\"", WORD),
    ("CONCATENATE(A2,1,TRUE)", "\"North11\"", WORD),
];
const NUMERAL: &str = "text that is a number counts in SUM, MAX and the like";
const PASSED: &str = "AND, OR and XOR pass over text in an array";
const NO_NUMBER: &str = "TRUE and FALSE in cells aren't numbers";
const WORD: &str = "TRUE and FALSE are words where text is expected";

/// The table on `Data` and each formula in column A of `Results`, unstored.
pub fn book() -> Vec<u8> {
    let formulas: String = (1u32..)
        .zip(RESULTS)
        .map(|(at, (formula, _))| {
            let formula = formula.replace('&', "&amp;").replace('<', "&lt;");
            // References mean the table's sheet.
            let formula = on_data(&formula);
            format!("<row r=\"{at}\"><c r=\"A{at}\"><f>{formula}</f></c></row>")
        })
        .collect();
    Book::new(vec![
        ("Data", sheet("", &data(), "")),
        ("Results", sheet("", &formulas, "")),
    ])
    .build()
}

/// Puts `Data!` in front of each cell, range and column a formula names.
fn on_data(formula: &str) -> String {
    let (mut made, mut quoted, mut last) = (String::new(), false, ' ');
    let chars: Vec<char> = formula.chars().collect();
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        quoted ^= c == '"';
        let starts = !quoted && c.is_ascii_uppercase() && !last.is_alphanumeric() && last != '.';
        if starts && last != ':' && last != '_' {
            let word: String = chars[at..]
                .iter()
                .take_while(|c| c.is_ascii_alphanumeric())
                .collect();
            let letters = word.trim_end_matches(|c: char| c.is_ascii_digit());
            let next = chars.get(at + word.len());
            let cell = letters.len() == 1 && letters.len() < word.len() && next != Some(&'(');
            let column = word.len() == 1 && next == Some(&':');
            if cell || column {
                made += "Data!";
            }
        }
        made.push(c);
        last = c;
        at += 1;
    }
    made
}

/// A workbook with a table, names, a circle and dates from 1904.
pub fn wired() -> Vec<u8> {
    let formula = |at: &str, f: &str| format!("<c r=\"{at}\"><f>{f}</f></c>");
    let rows = [
        row(
            1,
            &[
                text("A1", "Item"),
                text("B1", "Cost"),
                formula("D1", "SUM(Costs[Cost])"),
            ],
        ),
        row(
            2,
            &[
                text("A2", "a"),
                number("B2", 2.0),
                formula("C2", "Costs[[#This Row],[Cost]]"),
            ],
        ),
        row(
            3,
            &[text("A3", "b"), number("B3", 3.0), formula("D3", "Total*2")],
        ),
        row(
            4,
            &[
                formula("B4", "SUM(B2:B3)"),
                formula("D4", "D5+1"),
                formula("D5", "D4"),
            ],
        ),
    ];
    // A cell belongs in its own row.
    let rows = rows.concat().replace("<c r=\"D5\"><f>D4</f></c></row>", "</row><row r=\"5\"><c r=\"D5\"><f>D4</f></c><c r=\"E5\"><f>YEAR(1000)</f></c><c r=\"F5\"><f>Missing+1</f></c></row>");
    let mut book = Book::new(vec![(
        "Data",
        sheet(
            "",
            &rows,
            "<tableParts count=\"1\"><tablePart r:id=\"rId1\"/></tableParts>",
        ),
    )]);
    book.workbook =
        "<definedNames><definedName name=\"Total\">Data!$B$4</definedName></definedNames>".into();
    book.parts.push((
        "xl/worksheets/_rels/sheet1.xml.rels",
        relationships(&[("rId1", "table", "../tables/table1.xml")]),
    ));
    book.parts.push((
        "xl/tables/table1.xml",
        format!(
            "<table xmlns=\"{S}\" id=\"1\" name=\"Costs\" displayName=\"Costs\" ref=\"A1:B4\" totalsRowCount=\"1\">\
             <tableColumns count=\"2\"><tableColumn id=\"1\" name=\"Item\"/><tableColumn id=\"2\" name=\"Cost\"/>\
             </tableColumns></table>"
        ),
    ));
    book.types.push((
        "xl/tables/table1.xml",
        format!("{MAIN}.spreadsheetml.table+xml"),
    ));
    book.build()
}
