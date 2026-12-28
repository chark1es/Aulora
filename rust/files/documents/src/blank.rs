//! New files: a document of one empty paragraph with the usual headings, a workbook of
//! one empty sheet, and a presentation of one title slide with three layouts. They are
//! written out here, so that the same call always gives the same bytes.

use crate::{Format, Refusal, write::new_entry};

const DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const OPEN: &str = "http://schemas.openxmlformats.org";
const A4: &str = "<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/><w:pgMar w:top=\"1440\" \
    w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"708\" w:footer=\"708\" \
    w:gutter=\"0\"/></w:sectPr>";

/// A part: its name, the end of its content type, and its text.
type Part = (&'static str, &'static str, String);

fn links(all: &[(&str, &str)]) -> String {
    let each = (1..).zip(all).map(|(n, (kind, target))| {
        format!(
            "<Relationship Id=\"rId{n}\" Type=\"{OPEN}/officeDocument/2006/relationships/{kind}\" \
             Target=\"{target}\"/>"
        )
    });
    let each: String = each.collect();
    format!(
        "{DECLARATION}<Relationships xmlns=\"{OPEN}/package/2006/relationships\">{each}\
         </Relationships>"
    )
}

/// The first part is the main one. A relationships part has no type of its own.
fn package(parts: &[Part]) -> Result<Vec<u8>, Refusal> {
    let typed = parts.iter().filter(|p| !p.1.is_empty());
    let overrides = typed.map(|(name, kind, _)| {
        format!(
            "<Override PartName=\"/{name}\" ContentType=\"application/\
             vnd.openxmlformats-officedocument.{kind}+xml\"/>"
        )
    });
    let types = format!(
        "{DECLARATION}<Types xmlns=\"{OPEN}/package/2006/content-types\"><Default \
         Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>{}</Types>",
        overrides.collect::<String>()
    );
    let root = links(&[("officeDocument", parts[0].0)]);
    let mut all = vec![
        ("[Content_Types].xml", types.as_str()),
        ("_rels/.rels", root.as_str()),
    ];
    all.extend(parts.iter().map(|p| (p.0, p.2.as_str())));
    let (mut made, mut directory) = (Vec::new(), Vec::new());
    for (name, text) in &all {
        let (local, record) = new_entry(name, text.as_bytes(), made.len())?;
        made.extend(local);
        directory.extend(record);
    }
    // The end record: one disk, how many entries, and where the directory is.
    let count = (all.len() as u16).to_le_bytes();
    let offset = (made.len() as u32).to_le_bytes();
    let size = (directory.len() as u32).to_le_bytes();
    made.extend(directory);
    made.extend(b"PK\x05\x06\0\0\0\0");
    made.extend([count, count].concat());
    made.extend([size, offset].concat());
    made.extend([0, 0]);
    Ok(made)
}

fn word() -> Vec<Part> {
    let space = format!("xmlns:w=\"{OPEN}/wordprocessingml/2006/main\"");
    let heading = |id: &str, name: &str, level: Option<u8>, size: u32| {
        let outline = level.map(|n| format!("<w:outlineLvl w:val=\"{n}\"/>"));
        format!(
            "<w:style w:type=\"paragraph\" w:styleId=\"{id}\"><w:name w:val=\"{name}\"/>\
             <w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/><w:pPr>\
             <w:keepNext/><w:spacing w:before=\"240\" w:after=\"120\"/>{}</w:pPr><w:rPr><w:b/><w:bCs/>\
             <w:sz w:val=\"{size}\"/><w:szCs w:val=\"{size}\"/></w:rPr></w:style>",
            outline.unwrap_or_default()
        )
    };
    let styles = format!(
        "{DECLARATION}<w:styles {space}><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts \
         w:ascii=\"Calibri\" w:hAnsi=\"Calibri\" w:eastAsia=\"Calibri\" w:cs=\"Calibri\"/>\
         <w:sz w:val=\"22\"/><w:szCs w:val=\"22\"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr>\
         <w:spacing w:after=\"160\" w:line=\"259\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault>\
         </w:docDefaults><w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\">\
         <w:name w:val=\"Normal\"/><w:qFormat/></w:style>{}{}{}{}</w:styles>",
        heading("Title", "Title", None, 56),
        heading("Heading1", "heading 1", Some(0), 32),
        heading("Heading2", "heading 2", Some(1), 28),
        heading("Heading3", "heading 3", Some(2), 24),
    );
    vec![
        (
            "word/document.xml",
            "wordprocessingml.document.main",
            format!("{DECLARATION}<w:document {space}><w:body><w:p/>{A4}</w:body></w:document>"),
        ),
        ("word/styles.xml", "wordprocessingml.styles", styles),
        (
            "word/_rels/document.xml.rels",
            "",
            links(&[("styles", "styles.xml")]),
        ),
    ]
}

fn workbook() -> Vec<Part> {
    let space = format!("xmlns=\"{OPEN}/spreadsheetml/2006/main\"");
    let relations = format!("xmlns:r=\"{OPEN}/officeDocument/2006/relationships\"");
    let styles = format!(
        "{DECLARATION}<styleSheet {space}><fonts count=\"1\"><font><sz val=\"11\"/>\
         <name val=\"Calibri\"/><family val=\"2\"/></font></fonts><fills count=\"2\"><fill>\
         <patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/>\
         </fill></fills><borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/>\
         </border></borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" \
         fillId=\"0\" borderId=\"0\"/></cellStyleXfs><cellXfs count=\"1\"><xf numFmtId=\"0\" \
         fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/></cellXfs><cellStyles count=\"1\">\
         <cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>"
    );
    vec![
        (
            "xl/workbook.xml",
            "spreadsheetml.sheet.main",
            format!(
                "{DECLARATION}<workbook {space} {relations}><sheets><sheet name=\"Sheet1\" \
                 sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>"
            ),
        ),
        (
            "xl/worksheets/sheet1.xml",
            "spreadsheetml.worksheet",
            format!("{DECLARATION}<worksheet {space}><sheetData/></worksheet>"),
        ),
        ("xl/styles.xml", "spreadsheetml.styles", styles),
        (
            "xl/_rels/workbook.xml.rels",
            "",
            links(&[
                ("worksheet", "worksheets/sheet1.xml"),
                ("styles", "styles.xml"),
            ]),
        ),
    ]
}

/// The colours, fonts and effects a presentation has to define.
fn theme() -> String {
    let colors = [
        ("dk1", "000000"),
        ("lt1", "FFFFFF"),
        ("dk2", "1F2937"),
        ("lt2", "E5E7EB"),
        ("accent1", "2563EB"),
        ("accent2", "DC2626"),
        ("accent3", "16A34A"),
        ("accent4", "CA8A04"),
        ("accent5", "9333EA"),
        ("accent6", "0891B2"),
        ("hlink", "2563EB"),
        ("folHlink", "9333EA"),
    ];
    let colors =
        colors.map(|(name, color)| format!("<a:{name}><a:srgbClr val=\"{color}\"/></a:{name}>"));
    let font = "<a:latin typeface=\"Calibri\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/>";
    let fill = "<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>";
    let lines = [6350, 12_700, 19_050].map(|width| format!("<a:ln w=\"{width}\">{fill}</a:ln>"));
    let effects = "<a:effectStyle><a:effectLst/></a:effectStyle>".repeat(3);
    format!(
        "{DECLARATION}<a:theme xmlns:a=\"{OPEN}/drawingml/2006/main\" name=\"Aulora\">\
         <a:themeElements><a:clrScheme name=\"Aulora\">{}</a:clrScheme>\
         <a:fontScheme name=\"Aulora\"><a:majorFont>{font}</a:majorFont>\
         <a:minorFont>{font}</a:minorFont></a:fontScheme><a:fmtScheme name=\"Aulora\">\
         <a:fillStyleLst>{fills}</a:fillStyleLst><a:lnStyleLst>{}</a:lnStyleLst>\
         <a:effectStyleLst>{effects}</a:effectStyleLst><a:bgFillStyleLst>{fills}\
         </a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>",
        colors.concat(),
        lines.concat(),
        fills = fill.repeat(3),
    )
}

/// A placeholder: its ID, name, kind, and where it is if it says so.
fn holder(id: u32, name: &str, kind: &str, place: Option<[u32; 4]>) -> String {
    let place = place.map(|[x, y, width, height]| {
        format!(
            "<a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{width}\" cy=\"{height}\"/></a:xfrm>"
        )
    });
    format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{name}\"/><p:cNvSpPr><a:spLocks \
         noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph {kind}/></p:nvPr></p:nvSpPr><p:spPr>{}</p:spPr>\
         <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr lang=\"en-US\"/></a:p></p:txBody>\
         </p:sp>",
        place.unwrap_or_default()
    )
}

fn deck() -> Vec<Part> {
    let spaces = format!(
        "xmlns:a=\"{OPEN}/drawingml/2006/main\" \
         xmlns:r=\"{OPEN}/officeDocument/2006/relationships\" \
         xmlns:p=\"{OPEN}/presentationml/2006/main\""
    );
    let tree = |shapes: &str| {
        format!(
            "<p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/>\
             </p:nvGrpSpPr><p:grpSpPr/>{shapes}</p:spTree>"
        )
    };
    let own = "<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>";
    let layout = |name: &str, kind: &str, shapes: &str| {
        format!(
            "{DECLARATION}<p:sldLayout {spaces} type=\"{kind}\"><p:cSld name=\"{name}\">{}\
             </p:cSld>{own}</p:sldLayout>",
            tree(shapes)
        )
    };
    let title = holder(
        2,
        "Title 1",
        "type=\"title\"",
        Some([838_200, 365_125, 10_515_600, 1_325_563]),
    );
    let body = holder(
        3,
        "Text 2",
        "type=\"body\" idx=\"1\"",
        Some([838_200, 1_825_625, 10_515_600, 4_351_338]),
    );
    let first = holder(
        2,
        "Title 1",
        "type=\"ctrTitle\"",
        Some([1_524_000, 1_122_363, 9_144_000, 2_387_600]),
    ) + &holder(
        3,
        "Subtitle 2",
        "type=\"subTitle\" idx=\"1\"",
        Some([1_524_000, 3_602_038, 9_144_000, 1_655_762]),
    );
    let content =
        holder(2, "Title 1", "type=\"title\"", None) + &holder(3, "Content 2", "idx=\"1\"", None);
    let shown = holder(2, "Title 1", "type=\"ctrTitle\"", None)
        + &holder(3, "Subtitle 2", "type=\"subTitle\" idx=\"1\"", None);
    let master = format!(
        "{DECLARATION}<p:sldMaster {spaces}><p:cSld><p:bg><p:bgRef idx=\"1001\">\
         <a:schemeClr val=\"bg1\"/></p:bgRef></p:bg>{}</p:cSld><p:clrMap bg1=\"lt1\" tx1=\"dk1\" \
         bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" \
         accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" \
         folHlink=\"folHlink\"/><p:sldLayoutIdLst><p:sldLayoutId id=\"2147483649\" r:id=\"rId1\"/>\
         <p:sldLayoutId id=\"2147483650\" r:id=\"rId2\"/><p:sldLayoutId id=\"2147483651\" \
         r:id=\"rId3\"/></p:sldLayoutIdLst></p:sldMaster>",
        tree(&(title + &body))
    );
    let back = || links(&[("slideMaster", "../slideMasters/slideMaster1.xml")]);
    vec![
        (
            "ppt/presentation.xml",
            "presentationml.presentation.main",
            format!(
                "{DECLARATION}<p:presentation {spaces}><p:sldMasterIdLst><p:sldMasterId \
                 id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst><p:sldIdLst><p:sldId \
                 id=\"256\" r:id=\"rId2\"/></p:sldIdLst><p:sldSz cx=\"12192000\" cy=\"6858000\"/>\
                 <p:notesSz cx=\"6858000\" cy=\"9144000\"/></p:presentation>"
            ),
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            "",
            links(&[
                ("slideMaster", "slideMasters/slideMaster1.xml"),
                ("slide", "slides/slide1.xml"),
                ("theme", "theme/theme1.xml"),
            ]),
        ),
        (
            "ppt/slides/slide1.xml",
            "presentationml.slide",
            format!(
                "{DECLARATION}<p:sld {spaces}><p:cSld>{}</p:cSld>{own}</p:sld>",
                tree(&shown)
            ),
        ),
        (
            "ppt/slides/_rels/slide1.xml.rels",
            "",
            links(&[("slideLayout", "../slideLayouts/slideLayout1.xml")]),
        ),
        (
            "ppt/slideMasters/slideMaster1.xml",
            "presentationml.slideMaster",
            master,
        ),
        (
            "ppt/slideMasters/_rels/slideMaster1.xml.rels",
            "",
            links(&[
                ("slideLayout", "../slideLayouts/slideLayout1.xml"),
                ("slideLayout", "../slideLayouts/slideLayout2.xml"),
                ("slideLayout", "../slideLayouts/slideLayout3.xml"),
                ("theme", "../theme/theme1.xml"),
            ]),
        ),
        (
            "ppt/slideLayouts/slideLayout1.xml",
            "presentationml.slideLayout",
            layout("Title slide", "title", &first),
        ),
        ("ppt/slideLayouts/_rels/slideLayout1.xml.rels", "", back()),
        (
            "ppt/slideLayouts/slideLayout2.xml",
            "presentationml.slideLayout",
            layout("Title and content", "obj", &content),
        ),
        ("ppt/slideLayouts/_rels/slideLayout2.xml.rels", "", back()),
        (
            "ppt/slideLayouts/slideLayout3.xml",
            "presentationml.slideLayout",
            layout("Blank", "blank", ""),
        ),
        ("ppt/slideLayouts/_rels/slideLayout3.xml.rels", "", back()),
        ("ppt/theme/theme1.xml", "theme", theme()),
    ]
}

/// An empty file of an Office format.
pub fn blank(format: Format) -> Result<Vec<u8>, Refusal> {
    package(&match format {
        Format::Docx => word(),
        Format::Xlsx => workbook(),
        Format::Pptx => deck(),
        Format::Pdf => return Err(Refusal("only Office files can be made here")),
    })
}
