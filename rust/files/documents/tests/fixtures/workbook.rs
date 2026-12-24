//! Workbooks: a builder for any set of sheets, and `Ridgeline-Budget.xlsx`.

use super::*;

pub const S: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

fn kind(part: &str) -> String {
    format!("{MAIN}.spreadsheetml.{part}+xml")
}

pub fn text(address: &str, value: &str) -> String {
    format!("<c r=\"{address}\" t=\"inlineStr\"><is><t>{value}</t></is></c>")
}

pub fn number(address: &str, value: f64) -> String {
    format!("<c r=\"{address}\"><v>{value}</v></c>")
}

/// A formula with a stored result.
pub fn formula(address: &str, formula: &str, cached: f64) -> String {
    format!("<c r=\"{address}\"><f>{formula}</f><v>{cached}</v></c>")
}

pub fn row(number: u32, cells: &[String]) -> String {
    format!("<row r=\"{number}\">{}</row>", cells.concat())
}

/// A worksheet: what comes before `sheetData`, its rows and what follows.
pub fn sheet(before: &str, rows: &str, after: &str) -> String {
    format!(
        "{DECLARATION}<worksheet xmlns=\"{S}\" xmlns:r=\"{LINK}\">{before}\
         <sheetData>{rows}</sheetData>{after}</worksheet>"
    )
}

#[derive(Default)]
pub struct Book {
    /// Sheet names and XML, in order.
    pub sheets: Vec<(&'static str, String)>,
    /// What follows `sheets` in the workbook.
    pub workbook: String,
    /// Extra parts, their content types and the workbook's links to them.
    pub parts: Vec<(&'static str, String)>,
    pub types: Vec<(&'static str, String)>,
    pub links: Vec<(&'static str, &'static str, &'static str)>,
}

impl Book {
    pub fn new(sheets: Vec<(&'static str, String)>) -> Self {
        Self {
            sheets,
            ..Self::default()
        }
    }

    pub fn build(&self) -> Vec<u8> {
        let names: Vec<String> = (1..=self.sheets.len())
            .map(|n| format!("xl/worksheets/sheet{n}.xml"))
            .collect();
        let ids: Vec<String> = (1..=self.sheets.len()).map(|n| format!("rId{n}")).collect();
        let targets: Vec<String> = (1..=self.sheets.len())
            .map(|n| format!("worksheets/sheet{n}.xml"))
            .collect();
        let mut links: Vec<(&str, &str, &str)> = ids
            .iter()
            .zip(&targets)
            .map(|(id, target)| (id.as_str(), "worksheet", target.as_str()))
            .collect();
        links.extend(self.links.iter().copied());
        let listed: String = self
            .sheets
            .iter()
            .enumerate()
            .map(|(i, (name, _))| {
                format!(
                    "<sheet name=\"{name}\" sheetId=\"{0}\" r:id=\"rId{0}\"/>",
                    i + 1
                )
            })
            .collect();
        let workbook = format!(
            "{DECLARATION}<workbook xmlns=\"{S}\" xmlns:r=\"{LINK}\"><sheets>{listed}</sheets>{}</workbook>",
            self.workbook
        );
        let worksheet = kind("worksheet");
        let mut types: Vec<(&str, &str)> = names
            .iter()
            .map(|n| (n.as_str(), worksheet.as_str()))
            .collect();
        types.extend(self.types.iter().map(|(n, k)| (*n, k.as_str())));
        let mut parts = vec![
            ("xl/workbook.xml", workbook),
            ("xl/_rels/workbook.xml.rels", relationships(&links)),
        ];
        let sheets = names.iter().zip(&self.sheets);
        parts.extend(sheets.map(|(name, (_, xml))| (name.as_str(), xml.clone())));
        parts.extend(self.parts.iter().cloned());
        package("xl/workbook.xml", "spreadsheetml.sheet", &types, &parts)
    }

    pub fn shared_strings(&mut self, strings: &[&str]) {
        let items: String = strings
            .iter()
            .map(|s| format!("<si><t>{s}</t></si>"))
            .collect();
        let xml = format!("{DECLARATION}<sst xmlns=\"{S}\">{items}</sst>");
        self.parts.push(("xl/sharedStrings.xml", xml));
        self.types
            .push(("xl/sharedStrings.xml", kind("sharedStrings")));
        self.links
            .push(("rId90", "sharedStrings", "sharedStrings.xml"));
    }

    /// Styles 0 (locked), 1 (bold, locked) and 2 (unlocked).
    pub fn styles(&mut self) {
        let xml = format!(
            "{DECLARATION}<styleSheet xmlns=\"{S}\"><fonts count=\"2\"><font/><font><b/></font></fonts>\
             <fills count=\"1\"><fill/></fills><borders count=\"1\"><border/></borders>\
             <cellStyleXfs count=\"1\"><xf/></cellStyleXfs><cellXfs count=\"3\"><xf xfId=\"0\"/>\
             <xf fontId=\"1\" xfId=\"0\" applyFont=\"1\"/>\
             <xf xfId=\"0\" applyProtection=\"1\"><protection locked=\"0\"/></xf></cellXfs></styleSheet>"
        );
        self.parts.push(("xl/styles.xml", xml));
        self.types.push(("xl/styles.xml", kind("styles")));
        self.links.push(("rId91", "styles", "styles.xml"));
    }
}

fn chart() -> String {
    format!(
        "{DECLARATION}<c:chartSpace xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\" \
         xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><c:chart><c:plotArea><c:layout/>\
         <c:barChart><c:barDir val=\"col\"/><c:ser><c:idx val=\"0\"/><c:order val=\"0\"/>\
         <c:cat><c:strRef><c:f>Costs!$A$2:$A$4</c:f></c:strRef></c:cat>\
         <c:val><c:numRef><c:f>Costs!$B$2:$B$4</c:f><c:numCache><c:formatCode>General</c:formatCode>\
         <c:ptCount val=\"3\"/><c:pt idx=\"0\"><c:v>100</c:v></c:pt><c:pt idx=\"1\"><c:v>200</c:v></c:pt>\
         <c:pt idx=\"2\"><c:v>300</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser>\
         <c:axId val=\"1\"/><c:axId val=\"2\"/></c:barChart><c:catAx><c:axId val=\"1\"/><c:scaling/>\
         <c:axPos val=\"b\"/><c:crossAx val=\"2\"/></c:catAx><c:valAx><c:axId val=\"2\"/><c:scaling/>\
         <c:axPos val=\"l\"/><c:crossAx val=\"1\"/></c:valAx></c:plotArea></c:chart></c:chartSpace>"
    )
}

fn drawing() -> String {
    format!(
        "{DECLARATION}<xdr:wsDr xmlns:xdr=\"http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing\" \
         xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
         xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\" xmlns:r=\"{LINK}\">\
         <xdr:twoCellAnchor><xdr:from><xdr:col>4</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>1</xdr:row>\
         <xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:col>10</xdr:col><xdr:colOff>0</xdr:colOff>\
         <xdr:row>12</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to><xdr:graphicFrame macro=\"\">\
         <xdr:nvGraphicFramePr><xdr:cNvPr id=\"2\" name=\"Chart 1\"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr>\
         <xdr:xfrm/><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/chart\">\
         <c:chart r:id=\"rId1\"/></a:graphicData></a:graphic></xdr:graphicFrame><xdr:clientData/>\
         </xdr:twoCellAnchor></xdr:wsDr>"
    )
}

/// The budget's first sheet, with its merged heading and its inputs.
fn costs() -> String {
    let bold = "<c r=\"A1\" s=\"1\" t=\"s\"><v>0</v></c><c r=\"B1\" s=\"1\"/><c r=\"C1\" s=\"1\"/>";
    let line = |n: u32, label: &str, value: f64| {
        row(
            n,
            &[
                text(&format!("A{n}"), label),
                number(&format!("B{n}"), value),
            ],
        )
    };
    let costs = [
        row(1, &[bold.to_owned()]),
        line(2, "Rent", 100.0),
        line(3, "Power", 200.0),
        line(4, "Water", 300.0),
        line(7, "Units", 10.0),
    ]
    .concat();
    sheet(
        "<dimension ref=\"A1:C7\"/>",
        &costs,
        "<mergeCells count=\"1\"><mergeCell ref=\"A1:C1\"/></mergeCells><drawing r:id=\"rId1\"/>",
    )
}

/// The M0d workbook: `Costs!B7` is 10 and `Summary!B2` is five times it, with
/// a named range, a merged heading, a chart over other cells and no
/// calculation chain.
pub fn budget() -> Vec<u8> {
    let costs = costs();
    let summary = [
        row(1, &[text("A1", "Summary")]),
        row(2, &[text("A2", "Total"), formula("B2", "Costs!B7*5", 50.0)]),
        row(
            3,
            &[text("A3", "Fixed"), formula("B3", "SUM(FixedCosts)", 600.0)],
        ),
    ]
    .concat();
    let summary = sheet("<dimension ref=\"A1:B3\"/>", &summary, "");
    let mut book = Book::new(vec![("Costs", costs), ("Summary", summary)]);
    book.workbook = "<definedNames><definedName name=\"FixedCosts\">Costs!$B$2:$B$4</definedName></definedNames>".into();
    book.shared_strings(&["Ridgeline budget"]);
    book.styles();
    book.parts.extend([
        (
            "xl/worksheets/_rels/sheet1.xml.rels",
            relationships(&[("rId1", "drawing", "../drawings/drawing1.xml")]),
        ),
        (
            "xl/drawings/_rels/drawing1.xml.rels",
            relationships(&[("rId1", "chart", "../charts/chart1.xml")]),
        ),
        ("xl/drawings/drawing1.xml", drawing()),
        ("xl/charts/chart1.xml", chart()),
    ]);
    book.types.extend([
        ("xl/drawings/drawing1.xml", format!("{MAIN}.drawing+xml")),
        (
            "xl/charts/chart1.xml",
            format!("{MAIN}.drawingml.chart+xml"),
        ),
    ]);
    book.build()
}
