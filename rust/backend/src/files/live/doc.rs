//! A Google Doc as the Docs API gives it, and as the wire's Word model.
//!
//! Google counts places in UTF-16 units over the whole tab, with one more for each table,
//! row and cell. The wire counts paragraphs, and characters in each. So the tree here keeps
//! the size of everything. If the sizes don't add up to the places that Google gave, the
//! tab is shown and can't be edited: a wrong place would change something else.
use super::{
    super::{edit::Refusal, engines::Part},
    whole::{Whole, whole},
};
use aulora_api::documents::{
    Align, Block, Link, ListItem, ListKind, Locked, Paragraph, Run, Style, Table, TableCell,
    TableRow, TextFormat, WordEdit,
};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

/// Reads as this character: a picture, a mention and so on.
pub(super) const OBJECT: char = '\u{fffc}';
/// Google's break inside a paragraph. The wire has `\n`, as in a Word file.
pub(super) const BREAK: char = '\u{b}';
pub(super) const NORMAL: &str = "NORMAL_TEXT";
const SUGGESTED: &str = "a suggestion in Google Docs waits there";
const BY_SUGGESTION: &str = "a suggestion in Google Docs changes this paragraph";

// --- What Google sends, as far as it is used ---

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RawDocument {
    revision_id: Option<String>,
    #[serde(default)]
    tabs: Vec<RawTab>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawTab {
    #[serde(default)]
    tab_properties: RawTabProperties,
    #[serde(default)]
    child_tabs: Vec<RawTab>,
    #[serde(default)]
    document_tab: RawDocumentTab,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawTabProperties {
    tab_id: String,
    title: String,
    nesting_level: u32,
    index: usize,
    parent_tab_id: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawDocumentTab {
    body: RawBody,
    lists: HashMap<String, RawList>,
    named_styles: RawStyles,
    named_ranges: BTreeMap<String, RawRanges>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawBody {
    content: Vec<RawElement>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawRanges {
    named_ranges: Vec<RawRange>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawRange {
    named_range_id: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawList {
    list_properties: RawListProperties,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawListProperties {
    nesting_levels: Vec<RawLevel>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawLevel {
    glyph_type: String,
    glyph_symbol: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawStyles {
    styles: Vec<RawStyle>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawStyle {
    named_style_type: String,
    text_style: RawText,
}

/// Google leaves out what is 0.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawElement {
    start_index: u32,
    end_index: u32,
    paragraph: Option<RawParagraph>,
    table: Option<RawTable>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawParagraph {
    elements: Vec<RawPiece>,
    paragraph_style: RawParagraphStyle,
    bullet: Option<RawBullet>,
    positioned_object_ids: Vec<String>,
    suggested_paragraph_style_changes: serde_json::Map<String, serde_json::Value>,
    suggested_bullet_changes: serde_json::Map<String, serde_json::Value>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawParagraphStyle {
    named_style_type: Option<String>,
    alignment: Option<String>,
    direction: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawBullet {
    list_id: String,
    nesting_level: u8,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawPiece {
    start_index: u32,
    end_index: u32,
    text_run: Option<RawRun>,
    #[serde(flatten)]
    other: HashMap<String, serde_json::Value>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawRun {
    content: String,
    text_style: RawText,
    suggested_insertion_ids: Vec<String>,
    suggested_deletion_ids: Vec<String>,
    suggested_text_style_changes: serde_json::Map<String, serde_json::Value>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawText {
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    strikethrough: Option<bool>,
    font_size: Option<RawSize>,
    foreground_color: Option<RawOptionalColor>,
    weighted_font_family: Option<RawFont>,
    link: Option<RawLink>,
}

/// An address, or a place in the document itself. Google also names tabs, headings and bookmarks, each in
/// more than one way.
#[derive(Default, Deserialize)]
#[serde(default)]
struct RawLink {
    url: Option<String>,
    #[serde(flatten)]
    place: BTreeMap<String, Value>,
}

impl RawLink {
    /// For a place in the document it begins with `#`, and names it as Google does. **Whoever compares two
    /// readings has to see that it leads to another heading.**
    fn target(&self) -> String {
        if let Some(url) = &self.url {
            return url.clone();
        }
        // By their names, one after the other.
        let parts = self.place.iter().map(|(name, of)| match of {
            Value::String(id) => format!("{name}={id}"),
            of => format!("{name}={of}"),
        });
        format!("#{}", parts.collect::<Vec<_>>().join("&"))
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawSize {
    magnitude: f64,
    unit: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawOptionalColor {
    color: Option<RawColor>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawColor {
    rgb_color: RawRgb,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawRgb {
    red: f64,
    green: f64,
    blue: f64,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawFont {
    font_family: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawTable {
    columns: u32,
    table_rows: Vec<RawRow>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawRow {
    table_cells: Vec<RawCell>,
    suggested_insertion_ids: Vec<String>,
    suggested_deletion_ids: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawCell {
    content: Vec<RawElement>,
    table_cell_style: RawCellStyle,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawCellStyle {
    row_span: Option<u32>,
    column_span: Option<u32>,
}

// --- The tree ---

#[derive(Clone, Debug)]
pub(super) struct Doc {
    /// None if the person may only read it.
    pub revision: Option<String>,
    /// Each after its parent, in the order that Google shows.
    pub tabs: Vec<Tab>,
}

#[derive(Clone, Debug)]
pub(super) struct Tab {
    pub id: String,
    pub title: String,
    pub level: u32,
    pub index: usize,
    pub parent: Option<String>,
    pub styles: Vec<Style>,
    pub looks: Vec<TextFormat>,
    /// Where its links lead.
    pub links: Vec<String>,
    pub body: Vec<Node>,
    /// Names and IDs of the ranges that Aulora left, see `Plan::mark`.
    pub marks: Vec<(String, String)>,
    /// All places are what Google says they are.
    pub exact: bool,
    /// Everything that Google said of it, also of its headers and footnotes.
    pub whole: Whole,
}

#[derive(Clone, Debug)]
pub(super) enum Node {
    Paragraph(Par),
    Table(Grid),
    /// A section break or a table of contents.
    Fixed(u32),
}

#[derive(Clone, Debug, Default)]
pub(super) struct Par {
    pub units: Vec<Unit>,
    pub style: Option<String>,
    pub align: Option<Align>,
    pub right_to_left: bool,
    pub list: Option<ListItem>,
    /// Why all of it can't be edited.
    pub closed: Option<&'static str>,
    /// Pictures beside the text hang on it, which aren't shown here and would go with it.
    pub holds: bool,
    /// This edit changed it.
    pub touched: bool,
    /// Everything that Google said of it, before this edit.
    pub whole: Whole,
}

/// One character, or one thing that isn't text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Unit {
    pub letter: char,
    /// In Google's units.
    pub size: u32,
    /// Its place in [`Tab::looks`].
    pub look: u32,
    /// Where it leads, by its place in [`Tab::links`].
    pub link: Option<u32>,
    pub lock: Option<&'static str>,
}

#[derive(Clone, Debug)]
pub(super) struct Grid {
    pub rows: Vec<Vec<Cell>>,
    pub columns: usize,
    /// Cells that are merged or missing, so a row or column isn't one of each.
    pub uneven: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Cell {
    pub across: u32,
    /// By a merged cell to its left. Nothing of it is shown.
    pub hidden: bool,
    /// By a merged cell above it.
    pub continues: bool,
    pub body: Vec<Node>,
    /// Everything else that Google said of it, of its row and of its column, before this edit.
    pub frame: Whole,
}

pub(super) fn sizes(body: &[Node]) -> u32 {
    body.iter().map(Node::size).sum()
}

impl Node {
    pub fn size(&self) -> u32 {
        match self {
            Self::Paragraph(par) => par.size(),
            // One for the table and one for its end, one for each row and each cell.
            Self::Table(grid) => {
                let cells = |row: &Vec<Cell>| {
                    let each = row.iter().map(|cell| 1 + sizes(&cell.body));
                    1 + each.sum::<u32>()
                };
                2 + grid.rows.iter().map(cells).sum::<u32>()
            }
            Self::Fixed(size) => *size,
        }
    }
}

impl Par {
    /// With the line end.
    pub fn size(&self) -> u32 {
        self.offset(self.units.len()) + 1
    }

    /// Google's units before this character.
    pub fn offset(&self, at: usize) -> u32 {
        self.units[..at].iter().map(|unit| unit.size).sum()
    }

    pub fn text(&self) -> String {
        self.units.iter().map(|unit| unit.letter).collect()
    }
}

// --- Reading ---

fn read_format(raw: &RawText) -> TextFormat {
    let size = raw.font_size.as_ref();
    let size = size.filter(|size| size.unit == "PT" && size.magnitude > 0.0);
    let color = raw.foreground_color.as_ref();
    let part = |value: f64| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    TextFormat {
        bold: raw.bold,
        italic: raw.italic,
        underline: raw.underline,
        strike: raw.strikethrough,
        size: size.map(|size| (size.magnitude * 2.0).round() as u32),
        color: color.and_then(|color| color.color.as_ref()).map(|color| {
            let RawRgb { red, green, blue } = color.rgb_color;
            format!("{:02x}{:02x}{:02x}", part(red), part(green), part(blue))
        }),
        font: raw
            .weighted_font_family
            .as_ref()
            .map(|font| font.font_family.clone())
            .filter(|name| !name.is_empty()),
    }
}

/// What a piece that isn't text is.
fn object(names: &HashMap<String, serde_json::Value>) -> &'static str {
    for (name, reason) in [
        ("inlineObjectElement", "a picture is there"),
        ("footnoteReference", "a footnote is there"),
        ("pageBreak", "a page break is there"),
        ("columnBreak", "a column break is there"),
        ("horizontalRule", "a line is there"),
        ("equation", "an equation is there"),
        ("person", "somebody is mentioned there"),
        ("richLink", "a link with a card is there"),
        ("dateElement", "a date is there"),
        ("dropdown", "a list to choose from is there"),
        ("autoText", "a page number is there"),
    ] {
        if names.contains_key(name) {
            return reason;
        }
    }
    "something that can't be edited here is there"
}

/// The place of an address among those that are known.
pub(super) fn linked(links: &mut Vec<String>, target: &str) -> u32 {
    let known = links.iter().rposition(|known| known == target);
    let at = known.unwrap_or_else(|| {
        links.push(target.to_owned());
        links.len() - 1
    });
    u32::try_from(at).unwrap_or(0)
}

struct Reader<'a> {
    looks: Vec<TextFormat>,
    links: Vec<String>,
    lists: &'a HashMap<String, RawList>,
    exact: bool,
}

impl Reader<'_> {
    fn look(&mut self, raw: &RawText) -> u32 {
        let format = read_format(raw);
        // The same few come again and again, mostly one after another.
        let known = self.looks.iter().rposition(|look| *look == format);
        let at = known.unwrap_or_else(|| {
            self.looks.push(format);
            self.looks.len() - 1
        });
        u32::try_from(at).unwrap_or(0)
    }

    fn link(&mut self, raw: &RawText) -> Option<u32> {
        let target = raw.link.as_ref()?.target();
        Some(linked(&mut self.links, &target))
    }

    fn paragraph(&mut self, raw: &RawParagraph) -> Par {
        let mut units = Vec::new();
        let mut end = false;
        for piece in &raw.elements {
            // Nothing follows the line end.
            self.exact &= !end;
            let Some(run) = &piece.text_run else {
                units.push(Unit {
                    letter: OBJECT,
                    size: piece.end_index.saturating_sub(piece.start_index),
                    look: 0,
                    link: None,
                    lock: Some(object(&piece.other)),
                });
                continue;
            };
            let look = self.look(&run.text_style);
            let link = self.link(&run.text_style);
            let waits = !run.suggested_insertion_ids.is_empty()
                || !run.suggested_deletion_ids.is_empty()
                || !run.suggested_text_style_changes.is_empty();
            for letter in run.content.chars() {
                self.exact &= !end;
                if letter == '\n' {
                    end = true;
                    continue;
                }
                units.push(Unit {
                    letter: if letter == BREAK { '\n' } else { letter },
                    size: letter.len_utf16() as u32,
                    look,
                    link,
                    lock: waits.then_some(SUGGESTED),
                });
            }
        }
        self.exact &= end;
        let style = &raw.paragraph_style;
        let right_to_left = style.direction.as_deref() == Some("RIGHT_TO_LEFT");
        let changing = !raw.suggested_paragraph_style_changes.is_empty()
            || !raw.suggested_bullet_changes.is_empty();
        Par {
            units,
            style: style.named_style_type.clone(),
            align: style
                .alignment
                .as_deref()
                .and_then(|name| match (name, right_to_left) {
                    ("START", false) | ("END", true) => Some(Align::Left),
                    ("END", false) | ("START", true) => Some(Align::Right),
                    ("CENTER", _) => Some(Align::Center),
                    ("JUSTIFIED", _) => Some(Align::Justify),
                    _ => None,
                }),
            right_to_left,
            list: raw.bullet.as_ref().map(|bullet| self.list(bullet)),
            closed: changing.then_some(BY_SUGGESTION),
            holds: !raw.positioned_object_ids.is_empty(),
            touched: false,
            whole: Whole::default(),
        }
    }

    fn list(&self, bullet: &RawBullet) -> ListItem {
        let level = usize::from(bullet.nesting_level);
        let list = self.lists.get(&bullet.list_id);
        let known = list.and_then(|list| list.list_properties.nesting_levels.get(level));
        let kind = match known {
            Some(raw) if !raw.glyph_symbol.is_empty() => ListKind::Bullet,
            Some(raw) if matches!(raw.glyph_type.as_str(), "" | "GLYPH_TYPE_UNSPECIFIED") => {
                ListKind::Check
            }
            Some(raw) if raw.glyph_type != "NONE" => ListKind::Number,
            _ => ListKind::Bullet,
        };
        ListItem {
            kind,
            level: bullet.nesting_level,
        }
    }

    fn table(&mut self, raw: &RawTable) -> Grid {
        let columns = raw.columns as usize;
        // For each column, how many rows a cell above still covers.
        let mut above = vec![0u32; columns];
        let mut uneven = false;
        let mut rows = Vec::with_capacity(raw.table_rows.len());
        for row in &raw.table_rows {
            uneven |= row.table_cells.len() != columns;
            // Google says which rows are only suggested, and they count all the same.
            uneven |= !row.suggested_insertion_ids.is_empty();
            uneven |= !row.suggested_deletion_ids.is_empty();
            let (mut cells, mut left) = (Vec::with_capacity(columns), 0u32);
            for (column, cell) in row.table_cells.iter().enumerate() {
                let style = &cell.table_cell_style;
                let across = style.column_span.unwrap_or(1).max(1);
                let down = style.row_span.unwrap_or(1).max(1);
                uneven |= across > 1 || down > 1;
                let hidden = left > 0;
                left = left.saturating_sub(1);
                let covered = above.get(column).copied().unwrap_or(0) > 0;
                if let Some(rest) = above.get_mut(column) {
                    *rest = rest.saturating_sub(1);
                }
                if !hidden && !covered {
                    left = across - 1;
                    for rest in above.iter_mut().skip(column).take(across as usize) {
                        *rest = down - 1;
                    }
                }
                cells.push(Cell {
                    across,
                    hidden: hidden && !covered,
                    continues: covered,
                    body: self.body(&cell.content),
                    // That comes once the whole tab is read.
                    frame: Whole::default(),
                });
            }
            rows.push(cells);
        }
        Grid {
            rows,
            columns,
            uneven,
        }
    }

    fn body(&mut self, raw: &[RawElement]) -> Vec<Node> {
        let mut nodes = Vec::with_capacity(raw.len());
        for element in raw {
            let node = match (&element.paragraph, &element.table) {
                (Some(paragraph), _) => Node::Paragraph(self.paragraph(paragraph)),
                (None, Some(table)) => Node::Table(self.table(table)),
                (None, None) => Node::Fixed(element.end_index.saturating_sub(element.start_index)),
            };
            self.exact &= u64::from(element.start_index) + u64::from(node.size())
                == u64::from(element.end_index);
            nodes.push(node);
        }
        nodes
    }
}

/// `HEADING_2` is `Heading 2`.
fn style_name(id: &str) -> String {
    let mut name = id.replace('_', " ").to_lowercase();
    if let Some(first) = name.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    name
}

fn read_style(raw: &RawStyle) -> Style {
    let id = raw.named_style_type.clone();
    let heading = id.strip_prefix("HEADING_");
    Style {
        name: style_name(&id),
        kind: "paragraph".into(),
        based_on: (id != NORMAL).then(|| NORMAL.into()),
        heading: heading.and_then(|level| level.parse().ok()),
        format: read_format(&raw.text_style),
        id,
    }
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// Each paragraph with the pictures that are in it or hang on it, in the order of the tree.
fn wholes(content: &Value, tab: &Value, found: &mut Vec<Whole>) {
    for element in list(content) {
        let paragraph = &element["paragraph"];
        if paragraph.is_object() {
            let inside = list(&paragraph["elements"]).iter().filter_map(|piece| {
                let id = piece["inlineObjectElement"]["inlineObjectId"].as_str()?;
                Some(&tab["inlineObjects"][id])
            });
            let beside = list(&paragraph["positionedObjectIds"]).iter();
            let beside = beside.filter_map(|id| Some(&tab["positionedObjects"][id.as_str()?]));
            found.push(whole([paragraph].into_iter().chain(inside).chain(beside)));
            continue;
        }
        for row in list(&element["table"]["tableRows"]) {
            for cell in list(&row["tableCells"]) {
                wholes(&cell["content"], tab, found);
            }
        }
    }
}

/// Each cell with what isn't text in it: its colour, its borders, how high its row is and how wide
/// its column. In the order of the tree, a cell before those that are inside it.
fn frames(content: &Value, found: &mut Vec<Whole>) {
    for element in list(content) {
        let table = &element["table"];
        let columns = &table["tableStyle"]["tableColumnProperties"];
        for row in list(&table["tableRows"]) {
            for (at, cell) in list(&row["tableCells"]).iter().enumerate() {
                found.push(whole([
                    &cell["tableCellStyle"],
                    &cell["suggestedTableCellStyleChanges"],
                    &row["tableRowStyle"],
                    &row["suggestedTableRowStyleChanges"],
                    &columns[at],
                ]));
                frames(&cell["content"], found);
            }
        }
    }
}

fn set_frames(body: &mut [Node], from: &mut impl Iterator<Item = Whole>) {
    for node in body {
        let Node::Table(grid) = node else { continue };
        for cell in grid.rows.iter_mut().flatten() {
            cell.frame = from.next().unwrap_or_default();
            set_frames(&mut cell.body, from);
        }
    }
}

fn set_wholes(body: &mut [Node], from: &mut impl Iterator<Item = Whole>) {
    for node in body {
        match node {
            Node::Paragraph(par) => par.whole = from.next().unwrap_or_default(),
            Node::Table(grid) => {
                for cell in grid.rows.iter_mut().flatten() {
                    set_wholes(&mut cell.body, from);
                }
            }
            Node::Fixed(_) => {}
        }
    }
}

fn read_tab(raw: &RawTab, all: &Value, tabs: &mut Vec<Tab>) {
    let inside = &raw.document_tab;
    let mut reader = Reader {
        looks: vec![TextFormat::default()],
        links: Vec::new(),
        lists: &inside.lists,
        exact: true,
    };
    let mut body = reader.body(&inside.body.content);
    let own = &all["documentTab"];
    let mut found = Vec::new();
    wholes(&own["body"]["content"], own, &mut found);
    set_wholes(&mut body, &mut found.into_iter());
    let mut found = Vec::new();
    frames(&own["body"]["content"], &mut found);
    set_frames(&mut body, &mut found.into_iter());
    let mut at = 0;
    for (element, node) in inside.body.content.iter().zip(&body) {
        reader.exact &= element.start_index == at;
        at += node.size();
    }
    let marks = inside.named_ranges.iter().flat_map(|(name, found)| {
        let ours = found
            .named_ranges
            .iter()
            .filter(|_| super::docs::is_marker(name));
        ours.map(|range| (name.clone(), range.named_range_id.clone()))
    });
    let known = &raw.tab_properties;
    tabs.push(Tab {
        id: known.tab_id.clone(),
        title: known.title.clone(),
        level: known.nesting_level,
        index: known.index,
        parent: known.parent_tab_id.clone().filter(|id| !id.is_empty()),
        styles: inside.named_styles.styles.iter().map(read_style).collect(),
        marks: marks.collect(),
        exact: reader.exact,
        looks: reader.looks,
        links: reader.links,
        body,
        whole: whole([own]),
    });
    for (at, child) in raw.child_tabs.iter().enumerate() {
        read_tab(child, &all["childTabs"][at], tabs);
    }
}

pub(super) fn read(bytes: &[u8]) -> Result<Doc, Refusal> {
    let odd = |_| Refusal::No("Google's answer can't be read".into());
    let raw: RawDocument = serde_json::from_slice(bytes).map_err(odd)?;
    let all: Value = serde_json::from_slice(bytes).map_err(odd)?;
    let mut tabs = Vec::new();
    for (at, tab) in raw.tabs.iter().enumerate() {
        read_tab(tab, &all["tabs"][at], &mut tabs);
    }
    if tabs.is_empty() {
        return Err(Refusal::No("the document has no tabs".into()));
    }
    Ok(Doc {
        revision: raw.revision_id.filter(|id| !id.is_empty()),
        tabs,
    })
}

// --- For the wire ---

pub(super) fn shown(par: &Par, looks: &[TextFormat], links: &[String], index: usize) -> Paragraph {
    let (mut runs, mut locked): (Vec<Run>, Vec<Locked>) = (Vec::new(), Vec::new());
    let mut leads: Vec<Link> = Vec::new();
    let mut last: Option<Unit> = None;
    for (at, unit) in par.units.iter().enumerate() {
        match runs.last_mut() {
            Some(run) if last.is_some_and(|last| last.look == unit.look) => run.end = at + 1,
            _ => runs.push(Run {
                start: at,
                end: at + 1,
                format: looks.get(unit.look as usize).cloned().unwrap_or_default(),
            }),
        }
        if let Some(target) = unit.link.and_then(|link| links.get(link as usize)) {
            match leads.last_mut() {
                Some(link) if link.end == at && link.target == *target => link.end = at + 1,
                _ => leads.push(Link {
                    start: at,
                    end: at + 1,
                    target: target.clone(),
                }),
            }
        }
        if let Some(reason) = unit.lock.or(par.closed) {
            match locked.last_mut() {
                Some(part) if part.end == at && part.reason == reason => part.end = at + 1,
                _ => locked.push(Locked {
                    start: at,
                    end: at + 1,
                    reason: reason.into(),
                }),
            }
        }
        last = Some(*unit);
    }
    Paragraph {
        index,
        text: par.text(),
        locked,
        runs,
        links: leads,
        style: par.style.clone(),
        align: par.align,
        list: par.list,
    }
}

#[derive(Default)]
struct Count {
    paragraphs: usize,
    tables: usize,
}

fn block(node: &Node, tab: &Tab, count: &mut Count) -> Block {
    match node {
        Node::Paragraph(par) => {
            let index = count.paragraphs;
            count.paragraphs += 1;
            Block::Paragraph(shown(par, &tab.looks, &tab.links, index))
        }
        Node::Table(grid) => {
            let index = count.tables;
            count.tables += 1;
            let mut rows = Vec::with_capacity(grid.rows.len());
            for row in &grid.rows {
                let mut cells = Vec::with_capacity(row.len());
                for cell in row {
                    // Counted also where nothing is shown, as the edits count.
                    let blocks: Vec<Block> = cell
                        .body
                        .iter()
                        .map(|node| block(node, tab, count))
                        .collect();
                    if !cell.hidden {
                        cells.push(TableCell {
                            span: cell.across,
                            continues: cell.continues,
                            blocks: if cell.continues { Vec::new() } else { blocks },
                        });
                    }
                }
                rows.push(TableRow { cells });
            }
            Block::Table(Table { index, rows })
        }
        Node::Fixed(_) => Block::Other,
    }
}

/// All paragraphs, in the order that the wire counts them.
fn paragraphs<'a>(body: &'a [Node], found: &mut Vec<&'a Par>) {
    for node in body {
        match node {
            Node::Paragraph(par) => found.push(par),
            Node::Table(grid) => {
                for cell in grid.rows.iter().flatten() {
                    paragraphs(&cell.body, found);
                }
            }
            Node::Fixed(_) => {}
        }
    }
}

impl Tab {
    pub fn blocks(&self) -> Vec<Block> {
        // The first section has a break of its own that nobody sees.
        let first = matches!(self.body.first(), Some(Node::Fixed(1)));
        let mut count = Count::default();
        let nodes = self.body.iter().skip(usize::from(first));
        nodes.map(|node| block(node, self, &mut count)).collect()
    }

    /// The text of every paragraph, in the order that the wire counts them.
    pub fn texts(&self) -> Vec<(String, bool)> {
        fn walk(body: &[Node], found: &mut Vec<(String, bool)>) {
            for node in body {
                match node {
                    Node::Paragraph(par) => found.push((par.text(), par.touched)),
                    Node::Table(grid) => {
                        for cell in grid.rows.iter().flatten() {
                            walk(&cell.body, found);
                        }
                    }
                    Node::Fixed(_) => {}
                }
            }
        }
        let mut found = Vec::new();
        walk(&self.body, &mut found);
        found
    }

    /// Its paragraphs and tables as they stand in each other, in the order that the wire counts
    /// them.
    pub fn parts(&self) -> Vec<Part> {
        fn walk(body: &[Node], (paragraphs, tables): (&mut usize, &mut usize)) -> Vec<Part> {
            let each = body.iter().map(|node| match node {
                Node::Paragraph(par) => {
                    *paragraphs += 1;
                    Part::Paragraph(*paragraphs - 1, par.text())
                }
                Node::Table(grid) => {
                    *tables += 1;
                    let own = *tables - 1;
                    let mut rows = Vec::with_capacity(grid.rows.len());
                    for row in &grid.rows {
                        let cells = row.iter();
                        let cells =
                            cells.map(|cell| walk(&cell.body, (&mut *paragraphs, &mut *tables)));
                        rows.push(cells.collect());
                    }
                    Part::Table(own, rows)
                }
                Node::Fixed(_) => Part::Other,
            });
            each.collect()
        }
        walk(&self.body, (&mut 0, &mut 0))
    }

    /// Everything that a removed paragraph, row or column takes with it. For a new look, a link or
    /// letters that are typed over, all that the paragraph has, since something in it goes. None
    /// for any other step, and for a place that isn't there.
    pub fn loses(&self, edit: &WordEdit) -> Option<Vec<Whole>> {
        fn tables<'a>(body: &'a [Node], found: &mut Vec<&'a Grid>) {
            for node in body {
                let Node::Table(grid) = node else { continue };
                found.push(grid);
                for cell in grid.rows.iter().flatten() {
                    tables(&cell.body, found);
                }
            }
        }
        /// A cell with all that is in it.
        fn inside(cell: &Cell, found: &mut Vec<Whole>) {
            found.push(cell.frame);
            for node in &cell.body {
                match node {
                    Node::Paragraph(par) => found.push(par.whole),
                    Node::Table(grid) => {
                        for cell in grid.rows.iter().flatten() {
                            inside(cell, found);
                        }
                    }
                    Node::Fixed(_) => {}
                }
            }
        }
        let grid = |table: usize| {
            let mut all = Vec::new();
            tables(&self.body, &mut all);
            all.get(table).copied()
        };
        let paragraph = |at: usize| {
            let mut all = Vec::new();
            paragraphs(&self.body, &mut all);
            all.get(at).map(|par| vec![par.whole])
        };
        let mut gone = Vec::new();
        match edit {
            WordEdit::Type { start, end, .. } if start == end => return None,
            WordEdit::Type { paragraph: at, .. }
            | WordEdit::RemoveParagraph { paragraph: at, .. }
            | WordEdit::FormatText { paragraph: at, .. }
            | WordEdit::FormatParagraph { paragraph: at, .. }
            | WordEdit::Link { paragraph: at, .. } => return paragraph(*at),
            // The look of the second goes.
            WordEdit::JoinParagraphs { paragraph: at, .. } => return paragraph(*at + 1),
            WordEdit::RemoveRow { table, row, .. } => {
                for cell in grid(*table)?.rows.get(*row)? {
                    inside(cell, &mut gone);
                }
            }
            WordEdit::RemoveColumn { table, column, .. } => {
                for row in &grid(*table)?.rows {
                    inside(row.get(*column)?, &mut gone);
                }
            }
            WordEdit::SplitParagraph { .. }
            | WordEdit::InsertTable { .. }
            | WordEdit::InsertRow { .. }
            | WordEdit::InsertColumn { .. } => return None,
        }
        Some(gone)
    }

    /// About how much memory it takes.
    pub fn weight(&self) -> usize {
        fn walk(body: &[Node]) -> usize {
            let each = body.iter().map(|node| match node {
                Node::Paragraph(par) => {
                    size_of::<Node>() + par.units.len() * size_of::<Unit>() + 64
                }
                Node::Table(grid) => {
                    let cells = grid.rows.iter().flatten();
                    cells.map(|cell| 96 + walk(&cell.body)).sum::<usize>() + 128
                }
                Node::Fixed(_) => size_of::<Node>(),
            });
            each.sum()
        }
        walk(&self.body)
            + self.looks.len() * size_of::<TextFormat>()
            + self.links.iter().map(|link| link.len() + 32).sum::<usize>()
            + 1024
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A document with a table of two rows and one column. The second cell is as `cell` says.
    fn table(cell: Value, row: Value, column: Value) -> Tab {
        let text = |text: &str| json!([{"paragraph": {"elements": [{"textRun": {"content": format!("{text}\n")}}]}}]);
        let first = json!({"tableCells": [{"content": text("one"), "tableCellStyle": {}}]});
        let second = json!({"tableCells": [{"content": text("two"), "tableCellStyle": cell}],
            "tableRowStyle": row});
        let style = json!({"tableColumnProperties": [column]});
        let table = json!({"columns": 1, "tableRows": [first, second], "tableStyle": style});
        let content = json!([{"table": table}]);
        let tab = json!({"tabProperties": {"tabId": "t.0", "title": "One"},
            "documentTab": {"body": {"content": content}}});
        let bytes = serde_json::to_vec(&json!({"revisionId": "r", "tabs": [tab]})).unwrap();
        read(&bytes).unwrap().tabs.remove(0)
    }

    #[test]
    fn a_row_goes_with_the_look_of_its_cells() {
        let plain = || table(json!({}), json!({}), json!({}));
        let row = |row: usize| WordEdit::RemoveRow {
            table: 0,
            seen: 2,
            row,
        };
        let column = WordEdit::RemoveColumn {
            table: 0,
            seen: 1,
            column: 0,
        };
        let own = plain();
        assert!(own.loses(&row(1)).is_some());
        assert_eq!(own.loses(&row(1)), plain().loses(&row(1)));
        let red = json!({"backgroundColor": {"color": {"rgbColor": {"red": 1.0}}}});
        for theirs in [
            table(red, json!({}), json!({})),
            table(
                json!({}),
                json!({"minRowHeight": {"magnitude": 40}}),
                json!({}),
            ),
        ] {
            assert_ne!(own.loses(&row(1)), theirs.loses(&row(1)));
            assert_ne!(own.loses(&column), theirs.loses(&column));
            // The other row is as it was.
            assert_eq!(own.loses(&row(0)), theirs.loses(&row(0)));
        }
        let wider = table(json!({}), json!({}), json!({"width": {"magnitude": 90}}));
        assert_ne!(own.loses(&column), wider.loses(&column));
    }

    /// Council 9, 505 of seat 5.
    #[test]
    fn a_link_says_which_place_in_the_document_it_leads_to() {
        let target = |link: Value| {
            let run = json!({"content": "tides\n", "textStyle": {"link": link}});
            let content = json!([{"endIndex": 6, "paragraph": {"elements": [{"textRun": run}]}}]);
            let tab = json!({"tabProperties": {"tabId": "t.0", "title": "One"},
                "documentTab": {"body": {"content": content}}});
            let bytes = serde_json::to_vec(&json!({"revisionId": "r", "tabs": [tab]})).unwrap();
            let blocks = read(&bytes).unwrap().tabs[0].blocks();
            let Some(Block::Paragraph(own)) = blocks.first() else {
                panic!("{blocks:?}")
            };
            own.links[0].target.clone()
        };
        assert_eq!(
            target(json!({"url": "https://a.example"})),
            "https://a.example"
        );
        assert_eq!(target(json!({"headingId": "h.1"})), "#headingId=h.1");
        let heading = |id: &str| target(json!({"heading": {"id": id, "tabId": "t.0"}}));
        assert!(heading("h.1").starts_with('#') && heading("h.1") == heading("h.1"));
        assert_ne!(heading("h.1"), heading("h.2"));
        assert_ne!(
            target(json!({"tabId": "t.1"})),
            target(json!({"bookmarkId": "t.1"}))
        );
    }

    #[test]
    fn letters_that_are_typed_over_go_and_new_ones_take_nothing() {
        let own = table(json!({}), json!({}), json!({}));
        let typed = |start: usize, end: usize| WordEdit::Type {
            paragraph: 1,
            seen: "two".into(),
            start,
            end,
            new: "x".into(),
        };
        assert!(own.loses(&typed(0, 3)).is_some());
        assert_eq!(own.loses(&typed(3, 3)), None);
    }
}
