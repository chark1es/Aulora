//! The Slides API, as its reference describes it: a request names the revision that it was
//! made for, or it is made to whatever is there. All of it is done, or nothing.

use super::{Answer, Asked, Refusal, State, answer, fields::masked, refuse, routes::only};
use serde_json::{Map, Value, json};

type Style = Map<String, Value>;

/// A letter in UTF-16, or the end of a paragraph.
#[derive(Clone, Debug, PartialEq)]
pub enum Unit {
    Letter(u16, Style),
    /// Its style, and the preset and level of its list.
    End(Style, Option<(String, usize)>),
}

#[derive(Clone, Debug)]
pub struct Element {
    pub id: String,
    /// As the API names it: `shape`, `image`, `line`, `table` or `elementGroup`.
    pub kind: &'static str,
    /// In EMU.
    pub size: (f64, f64),
    pub transform: Value,
    /// Of a shape. The last end is always there, and Google never shows it alone.
    pub text: Vec<Unit>,
    pub looks: Style,
    pub placeholder: Option<&'static str>,
    pub children: Vec<Element>,
}

#[derive(Clone, Debug)]
pub struct Slide {
    pub id: String,
    pub layout: String,
    pub elements: Vec<Element>,
    /// What Google's API doesn't show and must never be lost.
    pub animations: u32,
    /// What the speaker reads.
    pub notes: &'static str,
}

#[derive(Clone, Debug)]
pub struct Presentation {
    pub slides: Vec<Slide>,
    /// With the design that each belongs to.
    pub layouts: Vec<(&'static str, &'static str)>,
    pub read_only: bool,
    revision: u64,
    next: u64,
    /// What somebody else does right before the next change arrives.
    pub first: Vec<Value>,
    /// And right after it is done.
    pub after: Vec<Value>,
}

type Done<T = ()> = Result<T, String>;

fn bad<T>(why: impl Into<String>) -> Done<T> {
    Err(why.into())
}

fn fields<'a>(value: &'a Value, known: &[&str]) -> Done<&'a Map<String, Value>> {
    let map = value.as_object().ok_or("no object")?;
    match map.keys().find(|key| !known.contains(&key.as_str())) {
        Some(odd) => bad(format!("unknown field {odd}")),
        None => Ok(map),
    }
}

fn units(text: &str) -> Vec<Unit> {
    let letters = text.encode_utf16().map(|letter| match letter {
        10 => Unit::End(Style::new(), None),
        letter => Unit::Letter(letter, Style::new()),
    });
    letters.chain([Unit::End(Style::new(), None)]).collect()
}

pub fn still(x: i64, y: i64) -> Value {
    json!({"scaleX": 1, "scaleY": 1, "translateX": x, "translateY": y, "unit": "EMU"})
}

impl Element {
    pub fn shape(id: &str, text: &str) -> Self {
        Self {
            id: id.into(),
            kind: "shape",
            size: (3_000_000.0, 3_000_000.0),
            transform: still(100_000, 200_000),
            text: units(text),
            looks: Style::new(),
            placeholder: None,
            children: Vec::new(),
        }
    }

    pub fn of(id: &str, kind: &'static str, children: Vec<Self>) -> Self {
        Self {
            kind,
            children,
            ..Self::shape(id, "")
        }
    }

    /// Paragraphs as lines.
    pub fn text(&self) -> String {
        let letters = self.text.iter().map(|unit| match unit {
            Unit::Letter(letter, _) => *letter,
            Unit::End(..) => 10,
        });
        let letters: Vec<u16> = letters.collect();
        let text = String::from_utf16(&letters).unwrap();
        text.strip_suffix('\n').unwrap().to_owned()
    }

    fn json(&self) -> Value {
        let (width, height) = self.size;
        let mut made = json!({
            "objectId": self.id,
            "size": {"width": {"magnitude": width, "unit": "EMU"},
                "height": {"magnitude": height, "unit": "EMU"}},
            "transform": self.transform,
        });
        made[self.kind] = match self.kind {
            "shape" => {
                let mut shape = json!({"shapeType": "TEXT_BOX", "shapeProperties": self.looks});
                if let Some(kind) = self.placeholder {
                    shape["placeholder"] = json!({"type": kind, "index": 0});
                }
                if self.text.len() > 1 {
                    shape["text"] = json!({"textElements": pieces(&self.text)});
                }
                shape
            }
            "image" => json!({"imageProperties": self.looks}),
            "line" => json!({"lineProperties": self.looks}),
            "elementGroup" => {
                let children: Vec<Value> = self.children.iter().map(Self::json).collect();
                json!({ "children": children })
            }
            _ => json!({}),
        };
        made
    }
}

/// A marker for each paragraph, and a run for each stretch of the same look.
fn pieces(units: &[Unit]) -> Vec<Value> {
    let (mut made, mut from) = (Vec::new(), 0);
    let ends = units.iter().enumerate();
    for (end, unit) in ends {
        let Unit::End(style, bullet) = unit else {
            continue;
        };
        let mut marker = json!({"style": style});
        if let Some((preset, level)) = bullet {
            let glyph = match preset.as_str() {
                "NUMBERED_DIGIT_ALPHA_ROMAN" => "1.",
                "BULLET_CHECKBOX" => "❏",
                _ => "●",
            };
            marker["bullet"] = json!({"listId": "list", "glyph": glyph});
            // A 0 is left out.
            if *level > 0 {
                marker["bullet"]["nestingLevel"] = (*level).into();
            }
        }
        made.push(placed(from, end + 1, "paragraphMarker", marker));
        let none = Style::new();
        let mut run: Option<(usize, Vec<u16>, &Style)> = None;
        for (at, unit) in units[from..=end].iter().enumerate() {
            let (letter, style) = match unit {
                Unit::Letter(letter, style) => (*letter, style),
                Unit::End(..) => (10, run.as_ref().map_or(&none, |(_, _, style)| *style)),
            };
            match &mut run {
                Some((_, letters, look)) if *look == style => letters.push(letter),
                _ => {
                    if let Some(run) = run.take() {
                        made.push(written(run));
                    }
                    run = Some((from + at, vec![letter], style));
                }
            }
        }
        if let Some(run) = run {
            made.push(written(run));
        }
        from = end + 1;
    }
    made
}

fn placed(from: usize, to: usize, name: &str, what: Value) -> Value {
    let mut piece = json!({"endIndex": to, name: what});
    if from > 0 {
        piece["startIndex"] = from.into();
    }
    piece
}

fn written((from, letters, style): (usize, Vec<u16>, &Style)) -> Value {
    let to = from + letters.len();
    let run = json!({"content": String::from_utf16(&letters).unwrap(), "style": style});
    placed(from, to, "textRun", run)
}

impl Presentation {
    /// Slides with these texts, each in a box of its own.
    pub fn new(slides: &[(&str, &[&str])]) -> Self {
        let slides = slides.iter().map(|(id, texts)| {
            let boxes = texts.iter().enumerate();
            let boxes = boxes.map(|(at, text)| Element::shape(&format!("{id}_{at}"), text));
            Slide {
                id: (*id).into(),
                layout: "layout_title".into(),
                elements: boxes.collect(),
                animations: 1,
                notes: "",
            }
        });
        Self {
            slides: slides.collect(),
            layouts: vec![
                ("layout_title", "master_one"),
                ("layout_blank", "master_one"),
                ("layout_other", "master_two"),
            ],
            read_only: false,
            revision: 1,
            next: 0,
            first: Vec::new(),
            after: Vec::new(),
        }
    }

    pub fn order(&self) -> Vec<String> {
        self.slides.iter().map(|slide| slide.id.clone()).collect()
    }

    pub fn element(&mut self, id: &str) -> Done<&mut Element> {
        fn find<'a>(all: &'a mut [Element], id: &str) -> Option<&'a mut Element> {
            for element in all {
                if element.id == id {
                    return Some(element);
                }
                if let Some(found) = find(&mut element.children, id) {
                    return Some(found);
                }
            }
            None
        }
        let mut slides = self.slides.iter_mut();
        let found = slides.find_map(|slide| find(&mut slide.elements, id));
        found.ok_or(format!("no object {id}"))
    }

    fn taken(&mut self, id: &str) -> bool {
        self.slides.iter().any(|slide| slide.id == id) || self.element(id).is_ok()
    }

    fn revision(&self) -> String {
        format!("rev-{}", self.revision)
    }

    /// All requests, or none.
    pub fn change(&mut self, body: &Value) -> Done<Vec<Value>> {
        fields(body, &["requests", "writeControl"])?;
        let first = std::mem::take(&mut self.first);
        if !first.is_empty() {
            self.change(&json!({"requests": first}))?;
        }
        if !body["writeControl"].is_null() {
            let control = fields(&body["writeControl"], &["requiredRevisionId"])?;
            if control["requiredRevisionId"] != self.revision() {
                return bad("not the latest revision");
            }
        }
        let requests = body["requests"].as_array().ok_or("no requests")?;
        if requests.is_empty() {
            return bad("no requests");
        }
        let mut made = self.clone();
        for request in requests {
            made.one(request)?;
        }
        made.revision += 1;
        *self = made;
        Ok(vec![json!({}); requests.len()])
    }

    fn one(&mut self, request: &Value) -> Done {
        let map = request.as_object().ok_or("no request")?;
        let (1, Some((name, body))) = (map.len(), map.iter().next()) else {
            return bad("a request has one kind");
        };
        let id = body["objectId"].as_str().unwrap_or_default().to_owned();
        match name.as_str() {
            "insertText" => {
                fields(body, &["objectId", "insertionIndex", "text"])?;
                let at = body["insertionIndex"].as_u64().ok_or("no index")? as usize;
                let text = body["text"].as_str().ok_or("no text")?;
                let element = self.element(&id)?;
                if element.kind != "shape" || at >= element.text.len() {
                    return bad("no such place");
                }
                let style = |unit: Option<&Unit>| match unit {
                    Some(Unit::Letter(_, style)) => Some(style.clone()),
                    _ => None,
                };
                let look = style(at.checked_sub(1).and_then(|at| element.text.get(at)));
                let look = look
                    .or_else(|| style(element.text.get(at)))
                    .unwrap_or_default();
                let mut end = element.text[at..].iter();
                let end = end.find(|unit| matches!(unit, Unit::End(..)));
                let end = end.cloned().ok_or("no end")?;
                let new: Vec<Unit> = text
                    .encode_utf16()
                    .map(|letter| match letter {
                        10 => end.clone(),
                        letter => Unit::Letter(letter, look.clone()),
                    })
                    .collect();
                element.text.splice(at..at, new);
            }
            "deleteText" => {
                fields(body, &["objectId", "textRange"])?;
                let element = self.element(&id)?;
                let (from, to) = range(element, &body["textRange"])?;
                element.text.drain(from..to);
            }
            "updateTextStyle" => {
                fields(body, &["objectId", "textRange", "style", "fields"])?;
                let element = self.element(&id)?;
                let (from, to) = range(element, &body["textRange"])?;
                for unit in &mut element.text[from..to] {
                    if let Unit::Letter(_, style) = unit {
                        set(style, &body["style"], &body["fields"])?;
                    }
                }
            }
            "updateParagraphStyle" => {
                fields(body, &["objectId", "textRange", "style", "fields"])?;
                let element = self.element(&id)?;
                for at in ends(element, &body["textRange"])? {
                    if let Unit::End(style, _) = &mut element.text[at] {
                        set(style, &body["style"], &body["fields"])?;
                    }
                }
            }
            "deleteParagraphBullets" => {
                fields(body, &["objectId", "textRange"])?;
                let element = self.element(&id)?;
                for at in ends(element, &body["textRange"])? {
                    if let Unit::End(style, bullet) = &mut element.text[at]
                        && let Some((_, level)) = bullet.take()
                    {
                        let indent = json!({"magnitude": 36 * (level + 1), "unit": "PT"});
                        style.insert("indentStart".into(), indent);
                    }
                }
            }
            "createParagraphBullets" => {
                fields(body, &["objectId", "textRange", "bulletPreset"])?;
                let preset = body["bulletPreset"].as_str().ok_or("no preset")?;
                let known = [
                    "BULLET_DISC_CIRCLE_SQUARE",
                    "NUMBERED_DIGIT_ALPHA_ROMAN",
                    "BULLET_CHECKBOX",
                ];
                if !known.contains(&preset) {
                    return bad("no such preset");
                }
                let element = self.element(&id)?;
                // From the last, so that the places of the others stay.
                for at in ends(element, &body["textRange"])?.into_iter().rev() {
                    let mut before = element.text[..at].iter();
                    let before = before.rposition(|unit| matches!(unit, Unit::End(..)));
                    let start = before.map_or(0, |at| at + 1);
                    let tabs = element.text[start..at].iter();
                    let tabs = tabs.take_while(|unit| matches!(unit, Unit::Letter(9, _)));
                    let level = tabs.count();
                    if let Unit::End(style, bullet) = &mut element.text[at] {
                        *bullet = Some((preset.into(), level));
                        style.remove("indentStart");
                    }
                    element.text.drain(start..start + level);
                }
            }
            "updatePageElementTransform" => {
                fields(body, &["objectId", "transform", "applyMode"])?;
                let known = [
                    "scaleX",
                    "shearX",
                    "shearY",
                    "scaleY",
                    "translateX",
                    "translateY",
                    "unit",
                ];
                fields(&body["transform"], &known)?;
                if body["applyMode"] != "ABSOLUTE" {
                    return bad("only used with ABSOLUTE here");
                }
                self.element(&id)?.transform = body["transform"].clone();
            }
            "updateShapeProperties" | "updateImageProperties" | "updateLineProperties" => {
                let (kind, properties) = match name.as_str() {
                    "updateShapeProperties" => ("shape", "shapeProperties"),
                    "updateImageProperties" => ("image", "imageProperties"),
                    _ => ("line", "lineProperties"),
                };
                fields(body, &["objectId", "fields", properties])?;
                let element = self.element(&id)?;
                if element.kind != kind {
                    return bad("another kind of object");
                }
                set(&mut element.looks, &body[properties], &body["fields"])?;
                // Painting something shows it again.
                for (name, inner) in [
                    ("shapeBackgroundFill", "solidFill"),
                    ("outline", "outlineFill"),
                ] {
                    let painted = !body[properties][name][inner].is_null();
                    if let Some(look) = element.looks.get_mut(name).filter(|_| painted) {
                        look["propertyState"] = "RENDERED".into();
                    }
                }
            }
            "updateSlidesPosition" => {
                fields(body, &["slideObjectIds", "insertionIndex"])?;
                let index = body["insertionIndex"].as_u64().ok_or("no index")? as usize;
                let Some([id]) = body["slideObjectIds"].as_array().map(Vec::as_slice) else {
                    return bad("only one is moved here");
                };
                let from = self.slides.iter().position(|slide| slide.id == *id);
                let from = from.ok_or("no such slide")?;
                if index > self.slides.len() {
                    return bad("no such place");
                }
                let slide = self.slides.remove(from);
                let to = if index > from { index - 1 } else { index };
                self.slides.insert(to, slide);
            }
            "createSlide" => {
                fields(
                    body,
                    &["objectId", "insertionIndex", "slideLayoutReference"],
                )?;
                self.free(&id)?;
                let index = body["insertionIndex"].as_u64().ok_or("no index")? as usize;
                let layout = &body["slideLayoutReference"]["layoutId"];
                let known = self.layouts.iter().find(|(id, _)| layout == *id);
                let (layout, master) = *known.ok_or("no such layout")?;
                if index > self.slides.len() {
                    return bad("no such place");
                }
                let near = self.slides.get(index.saturating_sub(1));
                let near = near.map(|slide| self.master(slide));
                if near.is_some_and(|near| near != master) {
                    return bad("the layout isn't in the current master");
                }
                let slide = Slide {
                    elements: vec![Element::shape(&format!("{id}_title"), "")],
                    id,
                    layout: layout.into(),
                    animations: 0,
                    notes: "",
                };
                self.slides.insert(index, slide);
            }
            "duplicateObject" => {
                fields(body, &["objectId", "objectIds"])?;
                let at = self.slides.iter().position(|slide| slide.id == id);
                let at = at.ok_or("no such slide")?;
                let new = body["objectIds"][&id].as_str().ok_or("no new ID")?;
                self.free(new)?;
                let mut copy = self.slides[at].clone();
                copy.id = new.into();
                for element in &mut copy.elements {
                    self.next += 1;
                    element.id = format!("copy_{}", self.next);
                }
                self.slides.insert(at + 1, copy);
            }
            "deleteObject" => {
                fields(body, &["objectId"])?;
                let before = self.slides.len();
                self.slides.retain(|slide| slide.id != id);
                if self.slides.len() == before {
                    return bad("only slides are removed here");
                }
            }
            other => return bad(format!("unknown request {other}")),
        }
        Ok(())
    }

    fn master(&self, slide: &Slide) -> &'static str {
        let layout = self.layouts.iter().find(|(id, _)| slide.layout == *id);
        layout.unwrap().1
    }

    fn free(&mut self, id: &str) -> Done {
        let fine = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':');
        if !(5..=50).contains(&id.len()) || !id.chars().all(fine) || id.starts_with(['-', ':']) {
            return bad("no such ID can be given");
        }
        match self.taken(id) {
            true => bad("the ID is taken"),
            false => Ok(()),
        }
    }

    fn json(&self) -> Value {
        let slides = self.slides.iter().map(|slide| {
            let elements: Vec<Value> = slide.elements.iter().map(Element::json).collect();
            let mut notes = Element::shape("notes", slide.notes);
            notes.placeholder = Some("BODY");
            json!({"objectId": slide.id, "pageElements": elements, "slideProperties":
                {"layoutObjectId": slide.layout, "masterObjectId": self.master(slide),
                    "notesPage": {"pageElements": [notes.json()]}}})
        });
        let layouts = self.layouts.iter().map(|(id, master)| {
            json!({"objectId": id, "layoutProperties":
                {"masterObjectId": master, "displayName": id}})
        });
        let mut body = json!({
            "pageSize": {"width": {"magnitude": 9_144_000, "unit": "EMU"},
                "height": {"magnitude": 405, "unit": "PT"}},
            "masters": [{"objectId": "master_one"}, {"objectId": "master_two"}],
            "layouts": layouts.collect::<Vec<_>>(),
            "slides": slides.collect::<Vec<_>>(),
        });
        if !self.read_only {
            body["revisionId"] = self.revision().into();
        }
        body
    }
}

fn range(element: &Element, range: &Value) -> Done<(usize, usize)> {
    fields(range, &["type", "startIndex", "endIndex"])?;
    if element.text.len() <= 1 {
        return bad("the object has no text");
    }
    let number = |name: &str| range[name].as_u64().map(|n| n as usize);
    let (Some(from), Some(to)) = (number("startIndex"), number("endIndex")) else {
        return bad("no range");
    };
    // The last end is not really there.
    if range["type"] != "FIXED_RANGE" || from >= to || to >= element.text.len() {
        return bad(format!("no such range: {range}"));
    }
    Ok((from, to))
}

/// The ends of all paragraphs that a range touches.
fn ends(element: &Element, asked: &Value) -> Done<Vec<usize>> {
    let (from, to) = range(element, asked)?;
    let mut found = Vec::new();
    for (at, unit) in element.text.iter().enumerate().skip(from) {
        if matches!(unit, Unit::End(..)) {
            found.push(at);
            if at + 1 >= to {
                break;
            }
        }
    }
    Ok(found)
}

/// Copies every field that the mask names, or takes it away.
fn set(to: &mut Style, from: &Value, mask: &Value) -> Done {
    let known = [
        "bold",
        "italic",
        "underline",
        "strikethrough",
        "fontSize",
        "foregroundColor",
        "weightedFontFamily",
        "alignment",
        "indentStart",
        "indentFirstLine",
        "shapeBackgroundFill",
        "outline",
        "lineFill",
        "weight",
    ];
    for name in mask.as_str().ok_or("no fields")?.split(',') {
        let top = name.split('.').next().unwrap_or_default();
        if !known.contains(&top) {
            return bad(format!("unknown field {name}"));
        }
        put(to, name, from);
    }
    // What is set has to be named, or Google says nothing and does nothing.
    let named = |key: &String| {
        let mut names = mask.as_str().unwrap_or_default().split(',');
        names.any(|name| name.split('.').next() == Some(key.as_str()))
    };
    match from.as_object().is_some_and(|map| map.keys().all(named)) {
        true => Ok(()),
        false => bad("a value that the mask doesn't name"),
    }
}

fn put(to: &mut Style, name: &str, from: &Value) {
    let Some((outer, inner)) = name.split_once('.') else {
        match &from[name] {
            Value::Null => drop(to.remove(name)),
            value => drop(to.insert(name.into(), value.clone())),
        }
        return;
    };
    let there = to.entry(outer).or_insert_with(|| json!({}));
    if let Some(there) = there.as_object_mut() {
        put(there, inner, &from[outer]);
    }
}

// --- The routes ---

fn deck<'a>(state: &'a mut State, file: &str) -> Result<&'a mut Presentation, Refusal> {
    let there = state.files.get(file).is_some_and(|file| !file.trashed);
    let deck = state.decks.get_mut(file).filter(|_| there);
    deck.ok_or_else(|| refuse(404, "notFound"))
}

pub fn get(state: &mut State, asked: &Asked, file: &str) -> Answer {
    only(state, asked, &["fields"])?;
    let mask = asked.get("fields").unwrap_or("*").to_owned();
    let deck = deck(state, file)?;
    Ok(answer(200, Some(masked(&deck.json(), &mask))))
}

pub fn update(state: &mut State, asked: &Asked, file: &str) -> Answer {
    only(state, asked, &[])?;
    let deck = deck(state, file)?;
    if deck.read_only {
        return Err(refuse(403, "forbidden"));
    }
    match deck.change(&asked.json()) {
        Ok(replies) => {
            let control = json!({"requiredRevisionId": deck.revision()});
            let after = std::mem::take(&mut deck.after);
            if !after.is_empty() {
                deck.change(&json!({"requests": after})).unwrap();
            }
            state.touch(file);
            let body = json!({"presentationId": file, "replies": replies,
                "writeControl": control});
            Ok(answer(200, Some(body)))
        }
        Err(why) => {
            state.refusals.push(why);
            Err(refuse(400, "badRequest"))
        }
    }
}
