//! Changes in the wire's words as requests of the Slides API. As for Docs, each step is also
//! made to the model here, and the next one takes its places from there. Masters, layouts,
//! animations and whatever isn't named stay as they are, because no request is about them.
use super::super::edit::Refusal;
use super::deck::{Affine, Deck, Shape, Slide};
use super::doc::{BREAK, Par, Unit};
use super::plan::{style_json, typable, with};
use super::whole::changed;
use aulora_api::documents::{
    Align, Geometry, Line, ListItem, ListKind, Paint, ShapeKind, SlideEdit, TextFormat,
};
use serde_json::{Map, Value, json};

const LEVELS: u8 = 8;
/// Far off any slide: four thousand inches.
const FAR: i64 = 4_000 * 914_400;
/// A line of a hundred points.
const THICK: u32 = 1_270_000;

const PLACE: &str = "that place isn't in the presentation";
const SEEN: &str = "the text there is another one";
const COUNT: &str = "there are more or fewer slides by now";
const NEW: &str = "a new slide can be filled once it is saved";
const EMPTY: &str = "Google gives a line without letters no look. Type something first";

fn no<T>(why: &'static str) -> Result<T, Refusal> {
    Err(Refusal::No(why.into()))
}

/// Makes requests, and the same changes to the model.
pub(super) struct Plan<'a> {
    deck: &'a mut Deck,
    /// What the names of new slides start with.
    mark: &'a str,
    made: usize,
    pub requests: Vec<Value>,
}

/// One text and where a paragraph of it starts, in Google's units.
struct Spot {
    slide: usize,
    shape: usize,
    paragraph: usize,
    start: u32,
}

fn color(text: &str) -> Result<Value, Refusal> {
    let (6, Ok(number)) = (text.len(), u32::from_str_radix(text, 16)) else {
        return no("a colour has six hexadecimal digits");
    };
    let part = |shift: u32| f64::from((number >> shift) & 0xff) / 255.0;
    Ok(json!({"rgbColor": {"red": part(16), "green": part(8), "blue": part(0)}}))
}

/// Paint as Google keeps it.
fn plain(paint: &Paint) -> Paint {
    match paint {
        Paint::None => Paint::None,
        Paint::Solid { color } => Paint::Solid {
            color: color.to_ascii_lowercase(),
        },
    }
}

impl<'a> Plan<'a> {
    pub fn new(deck: &'a mut Deck, mark: &'a str) -> Self {
        Self {
            deck,
            mark,
            made: 0,
            requests: Vec::new(),
        }
    }

    fn ask(&mut self, name: &str, request: Value) {
        self.requests.push(json!({ name: request }));
    }

    pub fn step(&mut self, edit: &SlideEdit) -> Result<(), Refusal> {
        match edit {
            SlideEdit::Type {
                slide,
                text,
                paragraph,
                seen,
                start,
                end,
                new,
            } => self.typed((*slide, *text, *paragraph), seen, (*start, *end), new),
            SlideEdit::FormatText {
                slide,
                text,
                paragraph,
                seen,
                start,
                end,
                format,
                clear,
            } => {
                let place = (*slide, *text, *paragraph);
                self.format_text(place, seen, (*start, *end), format, *clear)
            }
            SlideEdit::FormatParagraph {
                slide,
                text,
                paragraph,
                seen,
                align,
                level,
                list,
                no_list,
            } => {
                let place = (*slide, *text, *paragraph);
                self.format_paragraph(place, seen, *align, (*level, *list, *no_list))
            }
            SlideEdit::SplitParagraph {
                slide,
                text,
                paragraph,
                seen,
                at,
            } => self.split((*slide, *text, *paragraph), seen, *at),
            SlideEdit::JoinParagraphs {
                slide,
                text,
                paragraph,
                seen,
            } => self.join((*slide, *text, *paragraph), seen),
            SlideEdit::MoveSlide { seen, from, to } => self.shift(*seen, *from, *to),
            SlideEdit::AddSlide { seen, at, layout } => self.add(*seen, *at, *layout),
            SlideEdit::DuplicateSlide { seen, slide } => self.duplicate(*seen, *slide),
            SlideEdit::RemoveSlide { seen, slide } => self.remove(*seen, *slide),
            SlideEdit::PlaceShape {
                slide,
                shape,
                seen,
                geometry,
            } => self.place(*slide, *shape, *seen, geometry),
            SlideEdit::StyleShape {
                slide,
                shape,
                fill,
                line,
            } => self.paint(*slide, *shape, fill.as_ref(), line.as_ref()),
        }
    }

    // --- Text ---

    fn paragraph(
        &mut self,
        (slide, text, paragraph): (usize, usize, usize),
        seen: &str,
    ) -> Result<(Spot, &mut Par), Refusal> {
        let found = self.deck.slides.get_mut(slide);
        let found = found.ok_or(Refusal::No(PLACE.into()))?;
        if found.fresh {
            return no(NEW);
        }
        let at = found.text(text).ok_or(Refusal::No(PLACE.into()))?;
        let shape = &mut found.shapes[at];
        if !shape.exact {
            return no("this text holds something that can only be edited in Google");
        }
        let pars = shape.text.as_deref_mut().unwrap_or_default();
        let start = pars.iter().take(paragraph).map(Par::size).sum();
        let Some(par) = pars.get_mut(paragraph) else {
            return no(PLACE);
        };
        if par.text() != seen {
            return no(SEEN);
        }
        let spot = Spot {
            slide,
            shape: at,
            paragraph,
            start,
        };
        Ok((spot, par))
    }

    fn shape(&self, spot: &Spot) -> &Shape {
        &self.deck.slides[spot.slide].shapes[spot.shape]
    }

    fn pars(&mut self, spot: &Spot) -> &mut Vec<Par> {
        let shape = &mut self.deck.slides[spot.slide].shapes[spot.shape];
        shape.text.get_or_insert_default()
    }

    fn insert(&mut self, spot: &Spot, at: u32, text: &str) {
        let id = self.shape(spot).id.clone();
        let request = json!({"objectId": id, "insertionIndex": at, "text": text});
        self.ask("insertText", request);
    }

    fn delete(&mut self, spot: &Spot, from: u32, to: u32) {
        let id = self.shape(spot).id.clone();
        let request = json!({"objectId": id, "textRange": range(from, to)});
        self.ask("deleteText", request);
    }

    fn typed(
        &mut self,
        place: (usize, usize, usize),
        seen: &str,
        (start, end): (usize, usize),
        new: &str,
    ) -> Result<(), Refusal> {
        if !typable(new) {
            return no("the text has characters that Google Slides doesn't keep");
        }
        let (spot, par) = self.paragraph(place, seen)?;
        let Some(old) = par.units.get(start..end) else {
            return no(PLACE);
        };
        if let Some(why) = old.iter().find_map(|unit| unit.lock) {
            return no(why);
        }
        // As Google does it: the look of the letter before, or of the one after at the start.
        let near = end.checked_sub(1).or(Some(end));
        let near = near.and_then(|at| par.units.get(at));
        let look = near.map_or(0, |unit| unit.look);
        let units = new.chars().map(|letter| Unit {
            letter,
            size: letter.len_utf16() as u32,
            look,
            link: None,
            lock: None,
        });
        let (from, to) = (spot.start + par.offset(start), spot.start + par.offset(end));
        par.units.splice(start..end, units.collect::<Vec<_>>());
        par.touched = true;
        // First the new text behind the old one, so that it looks like it.
        if !new.is_empty() {
            self.insert(&spot, to, &new.replace('\n', &BREAK.to_string()));
        }
        if from < to {
            self.delete(&spot, from, to);
        }
        Ok(())
    }

    fn format_text(
        &mut self,
        place: (usize, usize, usize),
        seen: &str,
        (start, end): (usize, usize),
        format: &TextFormat,
        clear: bool,
    ) -> Result<(), Refusal> {
        let (mut style, fields) = style_json(format)?;
        // Slides has another word for the same colour than Docs.
        if let Some(ink) = style.get_mut("foregroundColor") {
            *ink = json!({"opaqueColor": ink["color"].take()});
        }
        let (spot, par) = self.paragraph(place, seen)?;
        let Some(units) = par.units.get(start..end) else {
            return no(PLACE);
        };
        if units.is_empty() || (fields.is_empty() && !clear) {
            return Ok(());
        }
        if let Some(why) = units.iter().find_map(|unit| unit.lock) {
            return no(why);
        }
        let looks: Vec<u32> = units.iter().map(|unit| unit.look).collect();
        let (from, to) = (spot.start + par.offset(start), spot.start + par.offset(end));
        par.touched = true;
        let looks: Vec<u32> = looks
            .into_iter()
            .map(|look| self.look(look, format, clear))
            .collect();
        if let Some(par) = self.pars(&spot).get_mut(spot.paragraph) {
            for (unit, look) in par.units[start..end].iter_mut().zip(looks) {
                unit.look = look;
            }
        }
        let id = self.shape(&spot).id.clone();
        if clear {
            // Naming a field without a value takes it away.
            let all = "bold,italic,underline,strikethrough,fontSize,foregroundColor,\
                       weightedFontFamily";
            let request =
                json!({"objectId": id, "textRange": range(from, to), "style": {}, "fields": all});
            self.ask("updateTextStyle", request);
        }
        if !fields.is_empty() {
            let request = json!({"objectId": id, "textRange": range(from, to), "style": style,
                "fields": fields.join(",")});
            self.ask("updateTextStyle", request);
        }
        Ok(())
    }

    /// The number of a look once `format` is set.
    fn look(&mut self, old: u32, format: &TextFormat, clear: bool) -> u32 {
        let (looks, wholes) = (&mut self.deck.looks, &mut self.deck.whole_looks);
        let whole = wholes.get(old as usize).copied().unwrap_or_default();
        let whole = changed(&whole, &(format, clear));
        let old = looks.get(old as usize).cloned().unwrap_or_default();
        let new = with(old, format, clear);
        let at = wholes.iter().rposition(|own| *own == whole);
        let at = at.unwrap_or_else(|| {
            looks.push(new);
            wholes.push(whole);
            looks.len() - 1
        });
        u32::try_from(at).unwrap_or(0)
    }

    fn format_paragraph(
        &mut self,
        place: (usize, usize, usize),
        seen: &str,
        align: Option<Align>,
        (level, kind, no_list): (Option<u8>, Option<ListKind>, bool),
    ) -> Result<(), Refusal> {
        if level.is_some_and(|level| level > LEVELS) {
            return no("a list has at most nine levels");
        }
        let (spot, par) = self.paragraph(place, seen)?;
        let was = par.list;
        let list = match (kind, was.filter(|_| !no_list)) {
            (Some(kind), was) => Some(ListItem {
                kind,
                level: level.or(was.map(|was| was.level)).unwrap_or(0),
            }),
            (None, Some(was)) => level.map(|level| ListItem { level, ..was }),
            (None, None) if level.is_some_and(|level| level > 0) => {
                return no("in Google Slides only a list has levels");
            }
            (None, None) => None,
        };
        let list = list.filter(|list| was != Some(*list));
        let leaves = was.is_some() && (no_list || list.is_some());
        if align.is_none() && list.is_none() && !leaves {
            return Ok(());
        }
        // Google would take tabs in front for a level of the list.
        let tabs = par.units.iter().take_while(|unit| unit.letter == '\t');
        let front = if list.is_some() { tabs.count() } else { 0 };
        if par.units.len() == front {
            return no(EMPTY);
        }
        par.units.drain(..front);
        par.touched = true;
        let right_to_left = par.right_to_left;
        // Without the line end, which the last paragraph doesn't really have.
        let (start, mut end) = (spot.start, spot.start + par.offset(par.units.len()));
        if align.is_some() {
            par.align = align;
        }
        if leaves {
            par.list = None;
        }
        if list.is_some() {
            par.list = list;
        }
        if front > 0 {
            self.delete(&spot, start, start + front as u32);
        }
        let id = self.shape(&spot).id.clone();
        if let Some(align) = align {
            let name = match (align, right_to_left) {
                (Align::Left, false) | (Align::Right, true) => "START",
                (Align::Right, false) | (Align::Left, true) => "END",
                (Align::Center, _) => "CENTER",
                (Align::Justify, _) => "JUSTIFIED",
            };
            let request = json!({"objectId": id, "textRange": range(start, end),
                "style": {"alignment": name}, "fields": "alignment"});
            self.ask("updateParagraphStyle", request);
        }
        if leaves {
            let request = json!({"objectId": id, "textRange": range(start, end)});
            self.ask("deleteParagraphBullets", request);
            // Google leaves the paragraph where it stood, as if it still had a bullet.
            let request = json!({"objectId": id, "textRange": range(start, end), "style": {},
                "fields": "indentStart,indentFirstLine"});
            self.ask("updateParagraphStyle", request);
        }
        if let Some(list) = list {
            // Google counts the tabs in front for the level, and takes them away.
            if list.level > 0 {
                self.insert(&spot, start, &"\t".repeat(list.level.into()));
                end += u32::from(list.level);
            }
            let preset = match list.kind {
                ListKind::Bullet => "BULLET_DISC_CIRCLE_SQUARE",
                ListKind::Number => "NUMBERED_DIGIT_ALPHA_ROMAN",
                ListKind::Check => "BULLET_CHECKBOX",
            };
            let request = json!({"objectId": id, "textRange": range(start, end),
                "bulletPreset": preset});
            self.ask("createParagraphBullets", request);
        }
        Ok(())
    }

    fn split(
        &mut self,
        place: (usize, usize, usize),
        seen: &str,
        at: usize,
    ) -> Result<(), Refusal> {
        let (spot, par) = self.paragraph(place, seen)?;
        if at > par.units.len() {
            return no(PLACE);
        }
        let there = spot.start + par.offset(at);
        par.touched = true;
        let mut second = par.clone();
        second.units = par.units.split_off(at);
        self.pars(&spot).insert(spot.paragraph + 1, second);
        self.insert(&spot, there, "\n");
        Ok(())
    }

    fn join(&mut self, place: (usize, usize, usize), seen: &str) -> Result<(), Refusal> {
        let (spot, par) = self.paragraph(place, seen)?;
        let end = spot.start + par.offset(par.units.len());
        let pars = self.pars(&spot);
        if spot.paragraph + 1 >= pars.len() {
            return no("no paragraph follows it");
        }
        let next = pars.remove(spot.paragraph + 1);
        let par = &mut pars[spot.paragraph];
        par.units.extend(next.units);
        par.touched = true;
        self.delete(&spot, end, end + 1);
        Ok(())
    }

    // --- Slides ---

    fn counted(&self, seen: usize, slide: usize) -> Result<&Slide, Refusal> {
        if self.deck.slides.len() != seen {
            return no(COUNT);
        }
        match self.deck.slides.get(slide) {
            Some(slide) => Ok(slide),
            None => no(PLACE),
        }
    }

    /// `to` is its place afterwards.
    fn shift(&mut self, seen: usize, from: usize, to: usize) -> Result<(), Refusal> {
        let id = self.counted(seen, from)?.id.clone();
        self.counted(seen, to)?;
        if from == to {
            return Ok(());
        }
        let slide = self.deck.slides.remove(from);
        self.deck.slides.insert(to, slide);
        // Google counts as if it were still where it was.
        let index = if to > from { to + 1 } else { to };
        let request = json!({"slideObjectIds": [id], "insertionIndex": index});
        self.ask("updateSlidesPosition", request);
        Ok(())
    }

    /// A name that no other edit gives, and a repeat of this one gives again.
    fn name(&mut self) -> String {
        self.made += 1;
        format!("{}-{}", self.mark, self.made)
    }

    fn add(&mut self, seen: usize, at: usize, layout: usize) -> Result<(), Refusal> {
        if self.deck.slides.len() != seen {
            return no(COUNT);
        }
        let Some(wanted) = self.deck.layouts.get(layout).filter(|_| at <= seen) else {
            return no(PLACE);
        };
        // Google takes the design of the slide in front.
        let near = self.deck.slides.get(at.saturating_sub(1));
        let master = near
            .map(|slide| &slide.master)
            .or(self.deck.masters.first());
        if master != Some(&wanted.master) {
            return no("that layout belongs to another design than the slides there");
        }
        let (id, master) = (wanted.id.clone(), wanted.master.clone());
        let name = self.name();
        let slide = Slide::made(name.clone(), layout, master);
        self.deck.slides.insert(at, slide);
        let request = json!({"objectId": name, "insertionIndex": at,
            "slideLayoutReference": {"layoutId": id}});
        self.ask("createSlide", request);
        Ok(())
    }

    fn duplicate(&mut self, seen: usize, slide: usize) -> Result<(), Refusal> {
        let mut copy = self.counted(seen, slide)?.clone();
        if copy.fresh {
            return no(NEW);
        }
        let old = copy.id;
        copy.id = self.name();
        // Google names what is on it.
        copy.fresh = true;
        let names = json!({ old.as_str(): copy.id });
        self.deck.slides.insert(slide + 1, copy);
        let request = json!({"objectId": old, "objectIds": names});
        self.ask("duplicateObject", request);
        Ok(())
    }

    fn remove(&mut self, seen: usize, slide: usize) -> Result<(), Refusal> {
        let id = self.counted(seen, slide)?.id.clone();
        if seen == 1 {
            return no("one slide has to stay");
        }
        self.deck.slides.remove(slide);
        self.ask("deleteObject", json!({"objectId": id}));
        Ok(())
    }

    // --- Shapes ---

    fn find(&mut self, slide: usize, shape: u32) -> Result<&mut Shape, Refusal> {
        let Some(slide) = self.deck.slides.get_mut(slide) else {
            return no(PLACE);
        };
        if slide.fresh {
            return no(NEW);
        }
        match slide.shape(shape) {
            Some(at) => Ok(&mut slide.shapes[at]),
            None => no("that shape isn't on the slide"),
        }
    }

    fn place(
        &mut self,
        slide: usize,
        shape: u32,
        seen: Option<Geometry>,
        to: &Geometry,
    ) -> Result<(), Refusal> {
        let shape = self.find(slide, shape)?;
        if shape.grouped {
            return no("the shape is part of a group");
        }
        if shape.geometry != seen {
            return no("the shape moved since it was read");
        }
        let Some(was) = seen else {
            return no("this shape is slanted, and can only be moved in Google");
        };
        let near = |n: i64| (-FAR..=FAR).contains(&n);
        let long = |n: i64| (0..=FAR).contains(&n);
        if ![to.x, to.y].into_iter().all(near) || ![to.width, to.height].into_iter().all(long) {
            return no("the shape would be too large or too far away");
        }
        let sized = (was.width, was.height) != (to.width, to.height);
        if shape.kind == ShapeKind::Table && sized {
            return no("a table is as large as its rows and columns");
        }
        let Some(made) = Affine::of(to, shape.extent) else {
            return no("the shape can't have that size");
        };
        if was == *to {
            return Ok(());
        }
        shape.geometry = made.geometry(shape.extent);
        shape.moved = true;
        let transform = json!({"scaleX": made.scale_x, "shearX": made.shear_x,
            "shearY": made.shear_y, "scaleY": made.scale_y, "translateX": made.x,
            "translateY": made.y, "unit": "EMU"});
        let request = json!({"objectId": shape.id, "transform": transform,
            "applyMode": "ABSOLUTE"});
        self.ask("updatePageElementTransform", request);
        Ok(())
    }

    fn paint(
        &mut self,
        slide: usize,
        shape: u32,
        fill: Option<&Paint>,
        line: Option<&Line>,
    ) -> Result<(), Refusal> {
        let shape = self.find(slide, shape)?;
        let fits = match shape.kind {
            ShapeKind::Shape => true,
            ShapeKind::Picture | ShapeKind::Connector => fill.is_none(),
            _ => false,
        };
        if !fits {
            return no("that kind of shape can't be painted so");
        }
        let connector = shape.kind == ShapeKind::Connector;
        let (mut all, mut fields) = (Map::new(), Vec::new());
        match fill {
            Some(Paint::None) => {
                all.insert(
                    "shapeBackgroundFill".into(),
                    json!({"propertyState": "NOT_RENDERED"}),
                );
                fields.push("shapeBackgroundFill.propertyState");
            }
            Some(Paint::Solid { color: ink }) => {
                let solid = json!({"color": color(ink)?, "alpha": 1});
                all.insert("shapeBackgroundFill".into(), json!({"solidFill": solid}));
                fields.push("shapeBackgroundFill.solidFill.color");
                fields.push("shapeBackgroundFill.solidFill.alpha");
            }
            None => {}
        }
        let mut edge = Map::new();
        let paint = line.and_then(|line| line.paint.as_ref());
        match paint {
            Some(Paint::None) if connector => return no("a line without a colour is no line"),
            Some(Paint::None) => {
                edge.insert("propertyState".into(), "NOT_RENDERED".into());
                fields.push("outline.propertyState");
            }
            Some(Paint::Solid { color: ink }) => {
                let solid = json!({"solidFill": {"color": color(ink)?, "alpha": 1}});
                let (name, both) = if connector {
                    let both = ["lineFill.solidFill.color", "lineFill.solidFill.alpha"];
                    ("lineFill", both)
                } else {
                    let both = [
                        "outline.outlineFill.solidFill.color",
                        "outline.outlineFill.solidFill.alpha",
                    ];
                    ("outlineFill", both)
                };
                edge.insert(name.into(), solid);
                fields.extend(both);
            }
            None => {}
        }
        if let Some(width) = line.and_then(|line| line.width) {
            if !(1..=THICK).contains(&width) {
                return no("a line is up to a hundred points wide");
            }
            edge.insert("weight".into(), json!({"magnitude": width, "unit": "EMU"}));
            fields.push(if connector {
                "weight"
            } else {
                "outline.weight"
            });
        }
        if fields.is_empty() {
            return Ok(());
        }
        if let Some(fill) = fill {
            shape.fill = Some(plain(fill));
            shape.whole_fill = changed(&shape.whole_fill, fill);
        }
        if let Some(line) = line {
            shape.whole_line = changed(&shape.whole_line, line);
        }
        if let Some(paint) = paint {
            shape.line.paint = Some(plain(paint));
        }
        if let Some(width) = line.and_then(|line| line.width) {
            shape.line.width = Some(width);
        }
        let (request, properties) = match shape.kind {
            ShapeKind::Connector => ("updateLineProperties", "lineProperties"),
            ShapeKind::Picture => ("updateImageProperties", "imageProperties"),
            _ => ("updateShapeProperties", "shapeProperties"),
        };
        if connector {
            all = edge;
        } else if !edge.is_empty() {
            all.insert("outline".into(), edge.into());
        }
        let id = shape.id.clone();
        let body = json!({"objectId": id, properties: all, "fields": fields.join(",")});
        self.ask(request, body);
        Ok(())
    }
}

fn range(from: u32, to: u32) -> Value {
    json!({"type": "FIXED_RANGE", "startIndex": from, "endIndex": to})
}
