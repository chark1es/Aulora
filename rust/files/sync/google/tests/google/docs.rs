//! The Docs API, as its reference describes it. A tab is one row of units, as Google counts
//! places: a UTF-16 unit, a line end, and one each for a table, a row, a cell and the end of
//! a table. Every unit has a name of its own, so a change to an older revision finds its
//! places in the latest one.
//!
//! Anything that the reference calls invalid gets a 400, and so does a field it doesn't
//! know. That Google really puts two changes together like this is a guess: the reference
//! only says that it does.

use super::{Answer, Asked, Refusal, State, answer, refuse, routes::only};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

type Style = Map<String, Value>;

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Letter(u16, Style),
    /// Something that is no text, by its name in a paragraph's elements.
    Object(String),
    End(Paragraph),
    Section,
    Table,
    Row,
    Cell,
    TableEnd,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Paragraph {
    pub style: Style,
    /// Its list and level.
    pub bullet: Option<(String, u64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Unit {
    name: u64,
    pub what: What,
    pub suggested: bool,
}

#[derive(Clone, Debug)]
pub struct Tab {
    pub id: String,
    pub title: String,
    pub parent: Option<String>,
    pub units: Vec<Unit>,
    /// Each by its ID, with a name and the units it is on.
    pub ranges: BTreeMap<String, (String, BTreeSet<u64>)>,
    lists: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
pub struct Document {
    pub tabs: Vec<Tab>,
    /// Every revision with its number, the latest last.
    history: Vec<(u64, Vec<Tab>)>,
    /// How many revisions back a change may still name.
    pub reach: usize,
    /// Mira may read it, and no more.
    pub read_only: bool,
    next: u64,
}

const STYLES: [&str; 9] = [
    "NORMAL_TEXT",
    "TITLE",
    "SUBTITLE",
    "HEADING_1",
    "HEADING_2",
    "HEADING_3",
    "HEADING_4",
    "HEADING_5",
    "HEADING_6",
];
const TEXT: [&str; 8] = [
    "bold",
    "italic",
    "underline",
    "strikethrough",
    "fontSize",
    "foregroundColor",
    "weightedFontFamily",
    "link",
];
const PARAGRAPH: [&str; 4] = [
    "namedStyleType",
    "alignment",
    "indentStart",
    "indentFirstLine",
];

type Done<T = ()> = Result<T, String>;

fn bad<T>(why: impl Into<String>) -> Done<T> {
    Err(why.into())
}

/// The fields of a request, all of them known.
fn fields<'a>(request: &'a Value, known: &[&str]) -> Done<&'a Map<String, Value>> {
    let Some(map) = request.as_object() else {
        return bad("no object");
    };
    match map.keys().find(|key| !known.contains(&key.as_str())) {
        Some(odd) => bad(format!("unknown field {odd}")),
        None => Ok(map),
    }
}

fn number(value: &Value, name: &str) -> Done<usize> {
    let found = value[name].as_u64();
    found.map(|n| n as usize).ok_or(format!("no {name}"))
}

impl Document {
    pub fn new(tabs: &[(&str, &[&str])]) -> Self {
        let mut doc = Self {
            tabs: Vec::new(),
            history: Vec::new(),
            reach: 100,
            read_only: false,
            next: 1,
        };
        for (at, (title, paragraphs)) in tabs.iter().enumerate() {
            let mut what = vec![What::Section];
            for text in *paragraphs {
                let letter = |unit| What::Letter(unit, Style::new());
                what.extend(text.encode_utf16().map(letter));
                what.push(What::End(plain()));
            }
            let units = what.into_iter().map(|what| doc.unit(what)).collect();
            doc.tabs.push(Tab {
                id: format!("t.{at}"),
                title: (*title).into(),
                parent: None,
                units,
                ranges: BTreeMap::new(),
                lists: BTreeMap::new(),
            });
        }
        doc.keep();
        doc
    }

    fn name(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn unit(&mut self, what: What) -> Unit {
        Unit {
            name: self.name(),
            what,
            suggested: false,
        }
    }

    fn keep(&mut self) {
        let number = self.name();
        self.history.push((number, self.tabs.clone()));
    }

    pub fn revision(&self) -> String {
        format!("rev-{}", self.history.last().unwrap().0)
    }

    /// Something that Mira's program can't have done, such as a picture or a suggestion.
    pub fn alter(&mut self, change: impl FnOnce(&mut Tab)) {
        change(&mut self.tabs[0]);
        self.keep();
    }

    pub fn put_object(&mut self, tab: usize, index: usize, name: &str) {
        let unit = self.unit(What::Object(name.into()));
        self.tabs[tab].units.insert(index, unit);
        self.keep();
    }

    /// The text of a tab: line ends as `\n`, and `|` in front of each cell.
    pub fn text(&self, tab: usize) -> String {
        let mut letters = Vec::new();
        for unit in &self.tabs[tab].units {
            match &unit.what {
                What::Letter(letter, _) => letters.push(*letter),
                What::End(_) => letters.push(u16::from(b'\n')),
                What::Cell => letters.push(u16::from(b'|')),
                What::Object(_) => letters.push(0xfffc),
                _ => {}
            }
        }
        String::from_utf16(&letters).unwrap()
    }

    pub fn marks(&self) -> usize {
        self.tabs.iter().map(|tab| tab.ranges.len()).sum()
    }

    /// What the named ranges are called, in order.
    pub fn names(&self) -> Vec<String> {
        let ranges = self.tabs.iter().flat_map(|tab| tab.ranges.values());
        let mut names: Vec<String> = ranges.map(|(name, _)| name.clone()).collect();
        names.sort();
        names
    }

    /// All requests, or none.
    pub fn change(&mut self, body: &Value) -> Done<Vec<Value>> {
        fields(body, &["requests", "writeControl"])?;
        let requests = body["requests"].as_array().ok_or("no requests")?;
        if requests.is_empty() {
            return bad("no requests");
        }
        let control = &body["writeControl"];
        if !control.is_null() {
            fields(control, &["requiredRevisionId", "targetRevisionId"])?;
        }
        if let Some(required) = control["requiredRevisionId"].as_str()
            && required != self.revision()
        {
            return bad("not the latest revision");
        }
        let latest = self.history.len() - 1;
        let base = match control["targetRevisionId"].as_str() {
            None => latest,
            Some(target) => {
                let known = |(number, _): &(u64, Vec<Tab>)| format!("rev-{number}") == target;
                let at = self.history.iter().position(known);
                at.ok_or("no such revision")?
            }
        };
        if latest - base > self.reach {
            return bad("the target revision is too far behind");
        }
        let before = self.history[base].1.clone();
        let mut own = before.clone();
        let mut replies = Vec::new();
        for request in requests {
            replies.push(self.one(&mut own, request)?);
            for tab in &mut own {
                structure(&tab.units)?;
                vanish(tab);
            }
        }
        let tabs = if base == latest {
            own
        } else {
            together(&before, own, self.tabs.clone())?
        };
        self.tabs = tabs;
        self.tabs.iter_mut().for_each(vanish);
        self.keep();
        Ok(replies)
    }

    fn one(&mut self, tabs: &mut Vec<Tab>, request: &Value) -> Done<Value> {
        let map = request.as_object().ok_or("no request")?;
        let (1, Some((name, body))) = (map.len(), map.iter().next()) else {
            return bad("a request has one kind");
        };
        match name.as_str() {
            "addDocumentTab" => return self.add_tab(tabs, body),
            "updateDocumentTabProperties" => {
                fields(body, &["tabProperties", "fields"])?;
                let wanted = fields(&body["tabProperties"], &["tabId", "title"])?;
                if body["fields"] != "title" {
                    return bad("only a title is changed here");
                }
                let tab = find(tabs, &wanted["tabId"])?;
                tab.title = wanted["title"].as_str().ok_or("no title")?.into();
                return Ok(json!({}));
            }
            "deleteTab" => {
                fields(body, &["tabId"])?;
                let id = find(tabs, &body["tabId"])?.id.clone();
                tabs.retain(|tab| tab.id != id && tab.parent.as_ref() != Some(&id));
                if tabs.is_empty() {
                    return bad("the last tab");
                }
                return Ok(json!({}));
            }
            "deleteNamedRange" => {
                fields(body, &["namedRangeId"])?;
                let id = body["namedRangeId"].as_str().ok_or("no ID")?;
                let mut gone = tabs.iter_mut().map(|tab| tab.ranges.remove(id));
                return match gone.any(|range| range.is_some()) {
                    true => Ok(json!({})),
                    false => bad("no such range"),
                };
            }
            _ => {}
        }
        let place = [
            &body["range"],
            &body["location"],
            &body["tableCellLocation"]["tableStartLocation"],
        ];
        let place = place.into_iter().find(|place| !place.is_null());
        let tab = find(tabs, &place.ok_or("no place")?["tabId"])?;
        match name.as_str() {
            "insertText" => self.insert_text(tab, body)?,
            "deleteContentRange" => {
                fields(body, &["range"])?;
                let (start, end) = range(tab, &body["range"])?;
                let next = tab.units.get(end).map(|unit| &unit.what);
                let last = &tab.units[end - 1].what;
                if matches!(last, What::End(_)) && matches!(next, Some(What::Table)) {
                    return bad("the line end in front of a table");
                }
                tab.units.drain(start..end);
            }
            "updateTextStyle" => {
                fields(body, &["range", "textStyle", "fields"])?;
                let (start, end) = range(tab, &body["range"])?;
                let set = mask(&body["textStyle"], &body["fields"], &TEXT)?;
                for unit in &mut tab.units[start..end] {
                    if let What::Letter(_, style) = &mut unit.what {
                        apply(style, &set);
                    }
                }
            }
            "updateParagraphStyle" => {
                fields(body, &["range", "paragraphStyle", "fields"])?;
                let set = mask(&body["paragraphStyle"], &body["fields"], &PARAGRAPH)?;
                for at in ends(tab, &body["range"])? {
                    if let What::End(paragraph) = &mut tab.units[at].what {
                        apply(&mut paragraph.style, &set);
                    }
                }
            }
            "createParagraphBullets" => self.bullets(tab, body)?,
            "deleteParagraphBullets" => {
                fields(body, &["range"])?;
                for at in ends(tab, &body["range"])? {
                    if let What::End(paragraph) = &mut tab.units[at].what
                        && let Some((_, level)) = paragraph.bullet.take()
                    {
                        let indent = json!({"magnitude": 36 * (level + 1), "unit": "PT"});
                        paragraph.style.insert("indentStart".into(), indent);
                    }
                }
            }
            "insertTable" => {
                fields(body, &["location", "rows", "columns"])?;
                let at = inside(tab, number(&body["location"], "index")?)?;
                let end = paragraph_at(tab, at)?;
                let mut made = vec![What::End(end), What::Table];
                for _ in 0..number(body, "rows")? {
                    made.push(What::Row);
                    for _ in 0..number(body, "columns")? {
                        made.extend([What::Cell, What::End(plain())]);
                    }
                }
                made.push(What::TableEnd);
                self.put(tab, at, made);
            }
            "insertTableRow" | "deleteTableRow" | "insertTableColumn" | "deleteTableColumn" => {
                self.table(tab, name, body)?;
            }
            "createNamedRange" => {
                fields(body, &["name", "range"])?;
                let (start, end) = range(tab, &body["range"])?;
                let on = tab.units[start..end].iter().map(|unit| unit.name).collect();
                let title = body["name"].as_str().ok_or("no name")?;
                if !(1..=256).contains(&title.len()) {
                    return bad("the name's length");
                }
                let id = format!("kix.{}", self.name());
                tab.ranges.insert(id.clone(), (title.into(), on));
                return Ok(json!({"createNamedRange": {"namedRangeId": id}}));
            }
            other => return bad(format!("unknown request {other}")),
        }
        Ok(json!({}))
    }

    fn put(&mut self, tab: &mut Tab, at: usize, made: Vec<What>) {
        let made: Vec<Unit> = made.into_iter().map(|what| self.unit(what)).collect();
        tab.units.splice(at..at, made);
    }

    fn add_tab(&mut self, tabs: &mut Vec<Tab>, body: &Value) -> Done<Value> {
        fields(body, &["tabProperties"])?;
        let wanted = fields(&body["tabProperties"], &["title", "index", "parentTabId"])?;
        let parent = wanted.get("parentTabId").and_then(Value::as_str);
        let among: Vec<usize> = (0..tabs.len())
            .filter(|at| tabs[*at].parent.as_deref() == parent)
            .collect();
        let index = number(&body["tabProperties"], "index")?;
        if index > among.len() {
            return bad("no such place for a tab");
        }
        let at = among.get(index).copied().unwrap_or(tabs.len());
        let units = [What::Section, What::End(plain())];
        let units = units.into_iter().map(|what| self.unit(what)).collect();
        let tab = Tab {
            id: format!("t.{}", self.name()),
            title: wanted["title"].as_str().unwrap_or_default().into(),
            parent: parent.map(str::to_owned),
            units,
            ranges: BTreeMap::new(),
            lists: BTreeMap::new(),
        };
        let reply = json!({"addDocumentTab": {"tabProperties": {"tabId": tab.id}}});
        tabs.insert(at, tab);
        Ok(reply)
    }

    fn insert_text(&mut self, tab: &mut Tab, body: &Value) -> Done {
        fields(body, &["location", "text"])?;
        let at = inside(tab, number(&body["location"], "index")?)?;
        let text = body["text"].as_str().ok_or("no text")?;
        let style = |unit: Option<&Unit>| match unit.map(|unit| &unit.what) {
            Some(What::Letter(_, style)) => Some(style.clone()),
            _ => None,
        };
        let look = style(at.checked_sub(1).and_then(|at| tab.units.get(at)));
        let look = look
            .or_else(|| style(tab.units.get(at)))
            .unwrap_or_default();
        let end = paragraph_at(tab, at)?;
        let kept = text.chars().filter(
            |c| !matches!(c, '\0'..='\u{8}' | '\u{c}'..='\u{1f}' | '\u{e000}'..='\u{f8ff}'),
        );
        let mut made = Vec::new();
        for letter in kept {
            if letter == '\n' {
                made.push(What::End(end.clone()));
                continue;
            }
            let units = letter.encode_utf16(&mut [0; 2]).to_vec();
            made.extend(
                units
                    .into_iter()
                    .map(|unit| What::Letter(unit, look.clone())),
            );
        }
        self.put(tab, at, made);
        Ok(())
    }

    fn bullets(&mut self, tab: &mut Tab, body: &Value) -> Done {
        fields(body, &["range", "bulletPreset"])?;
        let preset = body["bulletPreset"].as_str().ok_or("no preset")?;
        let known = [
            "BULLET_DISC_CIRCLE_SQUARE",
            "NUMBERED_DECIMAL_ALPHA_ROMAN",
            "BULLET_CHECKBOX",
        ];
        if !known.contains(&preset) {
            return bad("no such preset");
        }
        let list = format!("kix.list{}", self.name());
        tab.lists.insert(list.clone(), preset.into());
        // From the last, so that the places of the others stay.
        for at in ends(tab, &body["range"])?.into_iter().rev() {
            let start = start_of(tab, at);
            let tabs = tab.units[start..at].iter();
            let tabs = tabs.take_while(|unit| matches!(unit.what, What::Letter(9, _)));
            let level = tabs.count();
            if let What::End(paragraph) = &mut tab.units[at].what {
                paragraph.bullet = Some((list.clone(), level as u64));
                paragraph.style.remove("indentStart");
            }
            tab.units.drain(start..start + level);
        }
        Ok(())
    }

    fn table(&mut self, tab: &mut Tab, name: &str, body: &Value) -> Done {
        let extra = match name {
            "insertTableRow" => "insertBelow",
            "insertTableColumn" => "insertRight",
            _ => "tableCellLocation",
        };
        fields(body, &["tableCellLocation", extra])?;
        let place = &body["tableCellLocation"];
        fields(place, &["tableStartLocation", "rowIndex", "columnIndex"])?;
        let start = number(&place["tableStartLocation"], "index")?;
        let (row, column) = (number(place, "rowIndex")?, number(place, "columnIndex")?);
        let cells = cells(&tab.units, start)?;
        let there = cells.get(row).and_then(|row| row.get(column));
        there.ok_or("no such cell")?;
        let empty = || [What::Cell, What::End(plain())];
        let last = |at: usize| cells[at].last().unwrap().1;
        let after = body[extra] == true;
        match name {
            "insertTableRow" => {
                let at = if after {
                    last(row)
                } else {
                    cells[row][0].0 - 1
                };
                let mut made = vec![What::Row];
                made.extend(cells[row].iter().flat_map(|_| empty()));
                self.put(tab, at, made);
            }
            "deleteTableRow" => {
                drop(tab.units.drain(cells[row][0].0 - 1..last(row)));
            }
            "insertTableColumn" => {
                for row in cells.iter().rev() {
                    let (start, end) = row[column];
                    self.put(tab, if after { end } else { start }, empty().into());
                }
            }
            _ => {
                for row in cells.iter().rev() {
                    tab.units.drain(row[column].0..row[column].1);
                }
            }
        }
        Ok(())
    }

    // --- Reading ---

    fn read(&self) -> Value {
        let top = self.tabs.iter().filter(|tab| tab.parent.is_none());
        let tabs: Vec<Value> = top
            .enumerate()
            .map(|(at, tab)| self.tab(tab, at, 0))
            .collect();
        let mut body = json!({"documentId": "synthetic", "title": "synthetic", "tabs": tabs});
        if !self.read_only {
            body["revisionId"] = self.revision().into();
        }
        body
    }

    fn tab(&self, tab: &Tab, index: usize, level: u32) -> Value {
        let inside = self.tabs.iter();
        let inside = inside.filter(|child| child.parent.as_ref() == Some(&tab.id));
        let children: Vec<Value> = inside
            .enumerate()
            .map(|(at, child)| self.tab(child, at, level + 1))
            .collect();
        let mut names: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
        for (id, (name, _)) in &tab.ranges {
            let range = json!({"namedRangeId": id, "name": name});
            names.entry(name).or_default().push(range);
        }
        let names: Map<String, Value> = names
            .into_iter()
            .map(|(name, found)| (name.into(), json!({"name": name, "namedRanges": found})))
            .collect();
        let lists: Map<String, Value> = tab
            .lists
            .iter()
            .map(|(id, preset)| {
                let level = match preset.as_str() {
                    "BULLET_CHECKBOX" => json!({"glyphType": "GLYPH_TYPE_UNSPECIFIED"}),
                    "NUMBERED_DECIMAL_ALPHA_ROMAN" => json!({"glyphType": "DECIMAL"}),
                    _ => json!({"glyphSymbol": "●"}),
                };
                let levels = vec![level; 9];
                (
                    id.clone(),
                    json!({"listProperties": {"nestingLevels": levels}}),
                )
            })
            .collect();
        let styles: Vec<Value> = STYLES
            .iter()
            .map(|id| json!({"namedStyleType": id, "textStyle": {}, "paragraphStyle": {}}))
            .collect();
        let mut properties = json!({"tabId": tab.id, "title": tab.title, "index": index});
        if level > 0 {
            properties["nestingLevel"] = level.into();
            properties["parentTabId"] = tab.parent.clone().into();
        }
        let (content, _) = elements(&tab.units, 0, tab.units.len());
        json!({
            "tabProperties": properties,
            "childTabs": children,
            "documentTab": {
                "body": {"content": content}, "lists": lists, "namedRanges": names,
                "namedStyles": {"styles": styles},
            },
        })
    }
}

/// A named range is gone once nothing is left of what it was on.
fn vanish(tab: &mut Tab) {
    let there: BTreeSet<u64> = tab.units.iter().map(|unit| unit.name).collect();
    tab.ranges.retain(|_, (_, on)| {
        on.retain(|name| there.contains(name));
        !on.is_empty()
    });
}

fn plain() -> Paragraph {
    let style = json!({"namedStyleType": "NORMAL_TEXT", "direction": "LEFT_TO_RIGHT"});
    Paragraph {
        style: style.as_object().unwrap().clone(),
        bullet: None,
    }
}

fn find<'a>(tabs: &'a mut [Tab], id: &Value) -> Done<&'a mut Tab> {
    let id = id.as_str().ok_or("no tab is named")?;
    let tab = tabs.iter_mut().find(|tab| tab.id == id);
    tab.ok_or("no such tab".into())
}

fn low(unit: Option<&Unit>) -> bool {
    matches!(
        unit.map(|unit| &unit.what),
        Some(What::Letter(0xdc00..=0xdfff, _))
    )
}

/// A place where text can go: in a paragraph, and not between two halves of a letter.
fn inside(tab: &Tab, at: usize) -> Done<usize> {
    let unit = tab.units.get(at);
    let there = matches!(
        unit.map(|unit| &unit.what),
        Some(What::Letter(..) | What::Object(_) | What::End(_))
    );
    if there && !low(unit) {
        Ok(at)
    } else {
        bad(format!("{at} is in no paragraph"))
    }
}

fn range(tab: &Tab, value: &Value) -> Done<(usize, usize)> {
    fields(value, &["startIndex", "endIndex", "tabId"])?;
    let (start, end) = (number(value, "startIndex")?, number(value, "endIndex")?);
    if start == 0 || start >= end || end > tab.units.len() {
        return bad(format!("no such range: {start} to {end}"));
    }
    if low(tab.units.get(start)) || low(tab.units.get(end)) {
        return bad("half a letter");
    }
    Ok((start, end))
}

fn paragraph_at(tab: &Tab, at: usize) -> Done<Paragraph> {
    let mut after = tab.units[at..].iter();
    let end = after.find_map(|unit| match &unit.what {
        What::End(paragraph) => Some(paragraph.clone()),
        _ => None,
    });
    end.ok_or("no paragraph".into())
}

/// The line ends of all paragraphs that a range touches.
fn ends(tab: &Tab, value: &Value) -> Done<Vec<usize>> {
    let (start, end) = range(tab, value)?;
    let mut found = Vec::new();
    for (at, unit) in tab.units.iter().enumerate().skip(start) {
        if matches!(unit.what, What::End(_)) {
            found.push(at);
            if at + 1 >= end {
                break;
            }
        }
    }
    Ok(found)
}

fn start_of(tab: &Tab, end: usize) -> usize {
    let before = tab.units[..end]
        .iter()
        .rposition(|unit| !matches!(unit.what, What::Letter(..) | What::Object(_)));
    before.map_or(0, |at| at + 1)
}

/// What to set, and `None` for what goes back to its default.
fn mask(style: &Value, names: &Value, known: &[&str]) -> Done<Vec<(String, Option<Value>)>> {
    let style = fields(style, known)?;
    let names = names.as_str().ok_or("no fields")?;
    let mut set = Vec::new();
    for name in names.split(',') {
        if !known.contains(&name) {
            return bad(format!("unknown field {name}"));
        }
        let value = style.get(name).cloned();
        if name == "namedStyleType" && !STYLES.iter().any(|id| value == Some(json!(id))) {
            return bad("no such style");
        }
        set.push((name.to_owned(), value));
    }
    match style
        .keys()
        .find(|name| !names.split(',').any(|it| it == *name))
    {
        Some(odd) => bad(format!("{odd} isn't in the mask")),
        None => Ok(set),
    }
}

fn apply(style: &mut Style, set: &[(String, Option<Value>)]) {
    for (name, value) in set {
        match value {
            Some(value) => drop(style.insert(name.clone(), value.clone())),
            None => drop(style.remove(name)),
        }
    }
}

/// For each row, where its cells start and end.
fn cells(units: &[Unit], start: usize) -> Done<Vec<Vec<(usize, usize)>>> {
    if !matches!(units.get(start).map(|unit| &unit.what), Some(What::Table)) {
        return bad(format!("no table starts at {start}"));
    }
    let (mut depth, mut rows): (usize, Vec<Vec<(usize, usize)>>) = (0, Vec::new());
    for (at, unit) in units.iter().enumerate().skip(start) {
        let close = |rows: &mut Vec<Vec<(usize, usize)>>| {
            if let Some(cell) = rows.last_mut().and_then(|row| row.last_mut())
                && cell.1 == 0
            {
                cell.1 = at;
            }
        };
        match unit.what {
            What::Table => depth += 1,
            What::Row if depth == 1 => {
                close(&mut rows);
                rows.push(Vec::new());
            }
            What::Cell if depth == 1 => {
                close(&mut rows);
                rows.last_mut().unwrap().push((at, 0));
            }
            What::TableEnd => {
                if depth == 1 {
                    close(&mut rows);
                    return Ok(rows);
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    bad("a table without an end")
}

/// Every body and cell ends with a paragraph, every table follows one, and all rows are
/// whole.
fn structure(units: &[Unit]) -> Done {
    let mut open: Vec<&What> = Vec::new();
    let mut before = &What::Section;
    if !matches!(units.first().map(|unit| &unit.what), Some(What::Section)) {
        return bad("the first section is gone");
    }
    for unit in &units[1..] {
        let ended = matches!(before, What::End(_));
        match &unit.what {
            What::Table if !ended => return bad("a table that follows no paragraph"),
            What::Table => open.push(&What::Table),
            What::Row => {
                if matches!(open.last(), Some(What::Cell)) {
                    if !ended {
                        return bad("a cell without a last paragraph");
                    }
                    open.truncate(open.len() - 2);
                }
                if !matches!(open.last(), Some(What::Table)) {
                    return bad("a row outside of a table");
                }
                open.push(&What::Row);
            }
            What::Cell => {
                if matches!(open.last(), Some(What::Cell)) {
                    if !ended {
                        return bad("a cell without a last paragraph");
                    }
                    open.pop();
                }
                if !matches!(open.last(), Some(What::Row)) {
                    return bad("a cell outside of a row");
                }
                open.push(&What::Cell);
            }
            What::TableEnd => {
                if !matches!(open.last(), Some(What::Cell)) || !ended {
                    return bad("a table that isn't whole");
                }
                open.truncate(open.len() - 3);
            }
            What::Section => return bad("a second section"),
            What::Letter(..) | What::Object(_) | What::End(_) => {
                if matches!(open.last(), Some(What::Table | What::Row)) {
                    return bad("text between cells");
                }
            }
        }
        before = &unit.what;
    }
    if open.is_empty() && matches!(before, What::End(_)) {
        Ok(())
    } else {
        bad("the body doesn't end with a paragraph")
    }
}

/// Puts what `own` changed of `base` into `latest`.
fn together(base: &[Tab], own: Vec<Tab>, mut latest: Vec<Tab>) -> Done<Vec<Tab>> {
    for old in base {
        if !own.iter().any(|tab| tab.id == old.id) {
            latest.retain(|tab| tab.id != old.id);
        }
    }
    for tab in own {
        let Some(old) = base.iter().find(|old| old.id == tab.id) else {
            latest.push(tab);
            continue;
        };
        // Somebody else removed it, and this change with it.
        let Some(now) = latest.iter_mut().find(|now| now.id == tab.id) else {
            continue;
        };
        if tab.title != old.title {
            now.title.clone_from(&tab.title);
        }
        now.lists.extend(tab.lists);
        now.ranges
            .retain(|id, _| !old.ranges.contains_key(id) || tab.ranges.contains_key(id));
        now.ranges.extend(tab.ranges);
        let known: BTreeMap<u64, &What> = old
            .units
            .iter()
            .map(|unit| (unit.name, &unit.what))
            .collect();
        let kept: BTreeSet<u64> = tab.units.iter().map(|unit| unit.name).collect();
        now.units
            .retain(|unit| !known.contains_key(&unit.name) || kept.contains(&unit.name));
        let mut at = 0;
        for unit in tab.units {
            let there = now.units.iter().position(|it| it.name == unit.name);
            match (known.get(&unit.name), there) {
                (None, _) => {
                    now.units.insert(at, unit);
                    at += 1;
                }
                (Some(before), Some(place)) => {
                    if **before != unit.what {
                        now.units[place].what = unit.what;
                    }
                    at = place + 1;
                }
                // Somebody else took it away.
                (Some(_), None) => {}
            }
        }
        structure(&now.units)?;
    }
    Ok(latest)
}

/// Paragraphs and tables between two places, and where they end.
fn elements(units: &[Unit], from: usize, to: usize) -> (Vec<Value>, usize) {
    let (mut found, mut at) = (Vec::new(), from);
    while at < to {
        match &units[at].what {
            What::Section => {
                // Google leaves out a 0.
                found.push(json!({"endIndex": at + 1, "sectionBreak": {}}));
                at += 1;
            }
            What::Table => {
                let rows = cells(units, at).unwrap();
                let end = rows.last().unwrap().last().unwrap().1 + 1;
                let made: Vec<Value> = rows
                    .iter()
                    .map(|row| {
                        let made: Vec<Value> = row
                            .iter()
                            .map(|(start, end)| {
                                let (content, _) = elements(units, start + 1, *end);
                                let style = json!({"rowSpan": 1, "columnSpan": 1});
                                json!({"startIndex": start, "endIndex": end,
                                    "content": content, "tableCellStyle": style})
                            })
                            .collect();
                        json!({"startIndex": row[0].0 - 1, "endIndex": row.last().unwrap().1,
                            "tableCells": made})
                    })
                    .collect();
                found.push(json!({"startIndex": at, "endIndex": end, "table": {
                    "rows": rows.len(), "columns": rows[0].len(), "tableRows": made}}));
                at = end;
            }
            _ => {
                let end = at
                    + units[at..]
                        .iter()
                        .position(|unit| matches!(unit.what, What::End(_)))
                        .unwrap();
                found.push(paragraph(units, at, end));
                at = end + 1;
            }
        }
    }
    (found, at)
}

fn paragraph(units: &[Unit], start: usize, end: usize) -> Value {
    let mut pieces: Vec<Value> = Vec::new();
    let mut at = start;
    while at <= end {
        let first = &units[at];
        let mut to = at + 1;
        let empty = Style::new();
        let look = |unit: &Unit| match &unit.what {
            What::Letter(letter, style) => Some((*letter, style.clone())),
            What::End(_) => Some((10, empty.clone())),
            _ => None,
        };
        let Some((letter, style)) = look(first) else {
            let What::Object(name) = &first.what else {
                panic!("{first:?}");
            };
            pieces.push(json!({"startIndex": at, "endIndex": to, (name.as_str()): {}}));
            at = to;
            continue;
        };
        let mut letters = vec![letter];
        while to <= end {
            let next = look(&units[to]).filter(|(_, next)| *next == style);
            let same = units[to].suggested == first.suggested;
            let Some((letter, _)) = next.filter(|_| same) else {
                break;
            };
            letters.push(letter);
            to += 1;
        }
        let text = String::from_utf16(&letters).unwrap();
        let mut run = json!({"content": text, "textStyle": style});
        if first.suggested {
            run["suggestedInsertionIds"] = json!(["suggest.1"]);
        }
        pieces.push(json!({"startIndex": at, "endIndex": to, "textRun": run}));
        at = to;
    }
    let What::End(known) = &units[end].what else {
        panic!("no line end");
    };
    let mut made = json!({"elements": pieces, "paragraphStyle": known.style});
    if let Some((list, level)) = &known.bullet {
        made["bullet"] = json!({"listId": list});
        if *level > 0 {
            made["bullet"]["nestingLevel"] = (*level).into();
        }
    }
    json!({"startIndex": start, "endIndex": end + 1, "paragraph": made})
}

// --- The routes ---

pub fn get(state: &mut State, asked: &Asked, file: &str) -> Answer {
    only(
        state,
        asked,
        &["includeTabsContent", "suggestionsViewMode", "fields"],
    )?;
    if !asked.is("includeTabsContent") {
        state.violations.push("a document without its tabs".into());
    }
    let doc = document(state, file)?;
    Ok(answer(200, Some(doc.read())))
}

fn document<'a>(state: &'a mut State, file: &str) -> Result<&'a mut Document, Refusal> {
    let there = state.files.get(file).is_some_and(|file| !file.trashed);
    let doc = state.docs.get_mut(file).filter(|_| there);
    doc.ok_or_else(|| refuse(404, "notFound"))
}

pub fn update(state: &mut State, asked: &Asked, file: &str) -> Answer {
    only(state, asked, &[])?;
    let doc = document(state, file)?;
    if doc.read_only {
        return Err(refuse(403, "forbidden"));
    }
    let made = doc.change(&asked.json());
    let revision = doc.revision();
    match made {
        Ok(replies) => {
            let control = json!({"requiredRevisionId": revision});
            let body = json!({"documentId": file, "replies": replies, "writeControl": control});
            Ok(answer(200, Some(body)))
        }
        Err(why) => {
            // For the tests: Google's words aren't something to rely on.
            state.refusals.push(why);
            Err(refuse(400, "badRequest"))
        }
    }
}
