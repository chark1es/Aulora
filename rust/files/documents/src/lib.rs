//! Targeted edits to Word, Excel and PowerPoint files: bytes in, bytes out.
//! An edit replaces byte ranges inside the parts it has to, every other entry
//! of the package is copied as it was, and the result is checked before it is
//! returned. See `../../README.md`.

mod blank;
mod check;
#[cfg(test)]
mod corpus;
mod deck;
mod draft;
mod loss;
mod opc;
mod package;
mod parts;
mod session;
mod sheet;
mod shown;
mod slides;
mod text;
mod verify;
mod word;
mod wordml;
mod write;
mod xml;

pub use blank::blank;
pub use check::Format;
pub use deck::{
    Background, DeckModel, Geometry, Image, LayoutModel, Line, Paint, ShapeKind, ShapeModel,
    SlideEdit, SlideModel, SlideParagraph,
};
pub use loss::Loss;
pub use session::{Done, Session};
/// A row that says something of itself. Word's table rows are [`RowModel`].
pub use sheet::RowModel as SheetRow;
pub use sheet::{
    BookModel, Calculated, Cell, CellContent, CellEdit, CellFormat, ColumnModel, Conditions,
    Horizontal, Inherited, Outcome, Reads, Scope, Sheet, SheetEdit, SheetModel,
};
pub use slides::{Shape, Slide};
pub use text::{Locked, Paragraph, TextChange};
pub use wordml::{
    Align, Block, CellModel, ListItem, ListKind, ParagraphModel, RowModel, Style, TableModel,
    TextFormat, TextLink, TextRun, WordEdit, WordModel,
};

use parts::Parts;
use std::collections::{HashMap, HashSet};
use write::{Change, Changes};

/// The parts of a text, each with its look, by the address of the cell.
pub type Dressed = HashMap<String, Vec<(String, String)>>;

/// Why something was not done. The message can be shown to a user: it is one
/// of a fixed set and carries nothing from the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, thiserror::Error)]
#[error("{0}")]
pub struct Refusal(pub &'static str);

/// Bounds on what is read. None of them relies on a size a package declares.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// The package as given.
    pub input: u64,
    /// The bytes inflated from one part, and from all of them together.
    pub part: u64,
    pub total: u64,
    /// How deeply XML may nest, and how many elements the parts read may hold.
    pub depth: usize,
    pub nodes: usize,
    /// Edits in one call.
    pub edits: usize,
    /// References followed while working out which formulas depend on an edit.
    /// Past it, the remaining formulas are taken to depend on it.
    pub references: usize,
    /// Cells read and functions called in working out a workbook's formulas.
    /// Past it, the remaining results can't be told.
    pub steps: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            input: 100 * 1024 * 1024,
            part: 64 * 1024 * 1024,
            total: 256 * 1024 * 1024,
            depth: 256,
            nodes: 3_000_000,
            edits: 10_000,
            references: 500_000,
            steps: 20_000_000,
        }
    }
}

/// One change, with what the caller saw where it is to be made. Addresses are
/// those of the [`Outline`], and count from zero.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "edit", rename_all = "snake_case")]
pub enum Edit {
    /// A paragraph of a Word document's body.
    Word {
        paragraph: usize,
        change: TextChange,
    },
    /// A paragraph of a shape on a slide.
    Slide {
        slide: usize,
        shape: usize,
        paragraph: usize,
        change: TextChange,
    },
    Cell(CellEdit),
    /// A change to a Word document's structure or look. It must be the only
    /// edit in its call.
    WordStructure(WordEdit),
    /// The same for a presentation.
    SlideStructure(SlideEdit),
    /// The same for a workbook.
    SheetStructure(SheetEdit),
}

/// What a slide or a sheet is known by, in this version of its file and in others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    /// The number that the file keeps for it. A new one here never gets the number of one that
    /// was removed, but other programs do that.
    pub number: String,
    /// What the program that made it wrote into it, such as PowerPoint and Excel. A copy that is
    /// made here has the same.
    pub made: Option<String>,
}

impl Mark {
    /// Whether both can be the same slide or sheet, as far as a file tells.
    pub fn is(&self, other: &Self) -> bool {
        let made = self.made.as_ref().zip(other.made.as_ref());
        !self.number.is_empty()
            && self.number == other.number
            && made.is_none_or(|(own, other)| own == other)
    }
}

/// What a file holds that an edit can address.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(tag = "format", content = "holds", rename_all = "snake_case")]
pub enum Outline {
    Word(Vec<Paragraph>),
    Slides(Vec<Slide>),
    Sheets(Vec<Sheet>),
}

#[derive(Debug)]
pub struct Applied {
    pub bytes: Vec<u8>,
    /// The parts rewritten and removed, in the package's order.
    pub changed: Vec<String>,
    pub removed: Vec<String>,
    /// The parts that weren't there before.
    pub added: Vec<String>,
    /// Charts and pivot caches that cover a cell whose value changed, or may
    /// have. Their stored values were left as they were.
    pub stale_caches: Vec<String>,
}

const ALONE: Refusal = Refusal("a change to the structure has to be made by itself");

/// What an editor wants done to a package.
pub(crate) struct Plan {
    /// Entries to rewrite, with their new text.
    pub replace: Vec<(usize, String)>,
    pub remove: Vec<usize>,
    /// New entries: names and content.
    pub add: Vec<(String, Vec<u8>)>,
    pub stale_caches: Vec<String>,
    pub expected: Expected,
}

/// What the result must read back as.
pub(crate) enum Expected {
    Outline(Outline),
    Word(WordModel),
    /// The model, and the slide of it that a layout filled in.
    Deck(DeckModel, Option<usize>),
    Book(sheet::Shape),
}

pub struct Document<'a> {
    format: Format,
    parts: Parts<'a>,
    main: usize,
}

impl<'a> Document<'a> {
    /// Takes a Word, Excel or PowerPoint package that passes the type check.
    pub fn open(format: Format, bytes: &'a [u8], limits: Limits) -> Result<Self, Refusal> {
        if bytes.len() as u64 > limits.input {
            return Err(Refusal("the file is too large to edit"));
        }
        let main = format.check(bytes).map_err(Refusal)?;
        let main = main.ok_or(Refusal("only Office files can be edited"))?;
        let parts = Parts::open(bytes, limits)?;
        let main = parts.find(&main).ok_or(Refusal("main part is missing"))?;
        Ok(Self {
            format,
            parts,
            main,
        })
    }

    pub fn outline(&self) -> Result<Outline, Refusal> {
        self.parts.reset();
        self.read_outline()
    }

    /// A Word document as blocks, for a client to show.
    pub fn word(&self) -> Result<WordModel, Refusal> {
        self.parts.reset();
        if self.format != Format::Docx {
            return Err(Refusal("not a Word document"));
        }
        wordml::read(&self.parts, self.main)
    }

    /// A presentation as slides and shapes, for a client to show.
    pub fn deck(&self) -> Result<DeckModel, Refusal> {
        self.parts.reset();
        if self.format != Format::Pptx {
            return Err(Refusal("not a presentation"));
        }
        deck::read(&self.parts, self.main)
    }

    /// The bytes of a picture in a presentation, by [`Image::part`]: a PNG, a JPEG or a WebP.
    /// Whether it can be decoded isn't looked at.
    pub fn image(&self, part: &str) -> Result<Vec<u8>, Refusal> {
        self.parts.reset();
        if self.format != Format::Pptx {
            return Err(Refusal("not a presentation"));
        }
        deck::image(&self.parts, part)
    }

    /// A workbook's sheets, rows, columns and formats, for a client to show
    /// around the cells of the [`Outline`].
    pub fn workbook(&self) -> Result<BookModel, Refusal> {
        self.parts.reset();
        if self.format != Format::Xlsx {
            return Err(Refusal("not a workbook"));
        }
        sheet::read(&self.parts, self.main)
    }

    /// The addresses of a workbook's cells whose text looks one way in one part and another way in
    /// the next, for each sheet in order. Setting such a cell gives all of it one look.
    pub fn parted(&self) -> Result<Vec<HashSet<String>>, Refusal> {
        self.parts.reset();
        if self.format != Format::Xlsx {
            return Err(Refusal("not a workbook"));
        }
        let all = sheet::dressed(&self.parts, self.main)?.into_iter();
        let parted = all.map(|own| {
            let own = own.into_iter().filter(|(_, dress)| dress.differs);
            own.map(|(address, _)| address).collect::<HashSet<_>>()
        });
        Ok(parted.collect())
    }

    /// The looks that a workbook's texts have themselves, apart from their cells: by the address,
    /// for each sheet in order. Setting such a cell drops them.
    pub fn dressed(&self) -> Result<Vec<Dressed>, Refusal> {
        self.parts.reset();
        if self.format != Format::Xlsx {
            return Err(Refusal("not a workbook"));
        }
        let all = sheet::dressed(&self.parts, self.main)?.into_iter();
        let looks = all.map(|own| {
            let own = own.into_iter();
            own.map(|(address, dress)| (address, dress.parts))
                .collect::<Dressed>()
        });
        Ok(looks.collect())
    }

    /// What a workbook's formulas give, for a client to show before a save.
    /// Nothing is written: a result that can't be told for certain says so.
    pub fn calculate(&self, scope: Scope) -> Result<Vec<Calculated>, Refusal> {
        self.parts.reset();
        if self.format != Format::Xlsx {
            return Err(Refusal("not a workbook"));
        }
        sheet::calculate(&self.parts, self.main, scope)
    }

    fn read_outline(&self) -> Result<Outline, Refusal> {
        match self.format {
            Format::Docx => word::outline(&self.parts, self.main),
            Format::Pptx => slides::outline(&self.parts, self.main),
            _ => sheet::outline(&self.parts, self.main),
        }
    }

    /// What an edit takes away for good, all of it. **Compare that before an edit that was made
    /// for one version is made to another**: what isn't the same was changed by somebody else,
    /// and this edit's author hasn't seen it. None if it takes nothing away.
    ///
    /// Parts of the file that go along, such as pictures, are compared by their size and the
    /// checksum that the package has of them.
    pub fn loses(&self, edit: &Edit) -> Result<Option<Loss>, Refusal> {
        self.parts.reset();
        loss::of(&self.parts, self.main, self.format, edit)
    }

    /// What a presentation knows each slide by, or a workbook each sheet, in their order. It stays
    /// when the slide or the sheet is moved, renamed or changed, and a copy gets a new one.
    /// **Two versions of a file are compared by it**: slides can look the same and be two.
    pub fn ids(&self) -> Result<Vec<Mark>, Refusal> {
        self.parts.reset();
        match self.format {
            Format::Pptx => slides::ids(&self.parts, self.main),
            Format::Docx => Err(Refusal("a Word document has no slides or sheets")),
            _ => sheet::ids(&self.parts, self.main),
        }
    }

    /// What formulas would read: a sheet, the row and the column of a cell in it, from 1 on, and the
    /// formula there, without its `=`. **Compare that before a formula that was written for one
    /// version is put into another.** None for a sheet that isn't there.
    pub fn reads(
        &self,
        formulas: &[(&str, (u32, u32), &str)],
    ) -> Result<Vec<Option<Reads>>, Refusal> {
        self.parts.reset();
        if matches!(self.format, Format::Docx | Format::Pptx) {
            return Err(Refusal("not a workbook"));
        }
        sheet::reads(&self.parts, self.main, formulas)
    }

    /// What each name and each table of a workbook stands for. It counts for every formula that
    /// [goes through one](Reads::by_name).
    pub fn defined(&self) -> Result<Vec<String>, Refusal> {
        self.parts.reset();
        if self.format != Format::Xlsx {
            return Err(Refusal("not a workbook"));
        }
        sheet::defined(&self.parts, self.main)
    }

    /// What changes the results of a workbook's formulas besides contents, names and tables.
    pub fn conditions(&self) -> Result<Conditions, Refusal> {
        self.parts.reset();
        if self.format != Format::Xlsx {
            return Err(Refusal("not a workbook"));
        }
        sheet::conditions(&self.parts, self.main)
    }

    /// How cells look that a workbook doesn't have, for each sheet in order.
    pub fn inherited(&self) -> Result<Vec<Inherited>, Refusal> {
        self.parts.reset();
        if self.format != Format::Xlsx {
            return Err(Refusal("not a workbook"));
        }
        sheet::inherited_styles(&self.parts, self.main)
    }

    /// All the edits or none. Addresses and what was seen refer to the file as
    /// it is now, not as earlier edits in the list leave it.
    pub fn apply(&self, edits: &[Edit]) -> Result<Applied, Refusal> {
        if edits.len() > self.parts.limits.edits {
            return Err(Refusal("too many edits at once"));
        }
        // Nothing asked for is answered without reading the file further.
        if edits.is_empty() {
            return Ok(self.unchanged());
        }
        self.parts.reset();
        let plan = match self.format {
            Format::Docx if edits.iter().any(|e| matches!(e, Edit::WordStructure(_))) => {
                let [Edit::WordStructure(edit)] = edits else {
                    return Err(ALONE);
                };
                wordml::plan(&self.parts, self.main, edit)?
            }
            Format::Docx => word::plan(&self.parts, self.main, edits)?,
            Format::Pptx if edits.iter().any(|e| matches!(e, Edit::SlideStructure(_))) => {
                let [Edit::SlideStructure(edit)] = edits else {
                    return Err(ALONE);
                };
                deck::plan(&self.parts, self.main, edit)?
            }
            Format::Pptx => slides::plan(&self.parts, self.main, edits)?,
            _ if edits.iter().any(|e| matches!(e, Edit::SheetStructure(_))) => {
                let [Edit::SheetStructure(edit)] = edits else {
                    return Err(ALONE);
                };
                sheet::reshape(&self.parts, self.main, edit)?
            }
            _ => sheet::plan(&self.parts, self.main, edits)?,
        };
        let Some(plan) = plan else {
            return Ok(self.unchanged());
        };
        if self.parts.signed()? {
            return Err(Refusal("the file is digitally signed"));
        }
        self.write(plan)
    }

    fn unchanged(&self) -> Applied {
        Applied {
            bytes: self.parts.bytes.to_vec(),
            changed: Vec::new(),
            removed: Vec::new(),
            added: Vec::new(),
            stale_caches: Vec::new(),
        }
    }

    fn write(&self, plan: Plan) -> Result<Applied, Refusal> {
        let mut changes = Changes::new();
        for (part, text) in &plan.replace {
            changes.insert(*part, Change::Replace(text.clone().into_bytes()));
        }
        for part in &plan.remove {
            changes.insert(*part, Change::Remove);
        }
        let bytes = write::rewrite(self.parts.bytes, &self.parts.archive, &changes, &plan.add)?;
        verify::check(self, &bytes, &changes, &plan)?;
        let mut order: Vec<usize> = changes.keys().copied().collect();
        order.sort_unstable();
        let named = |removed: bool| {
            let wanted = order.iter();
            let wanted = wanted.filter(|&i| matches!(changes[i], Change::Remove) == removed);
            wanted.map(|&i| self.parts.name(i)).collect()
        };
        Ok(Applied {
            changed: named(false),
            removed: named(true),
            added: plan.add.into_iter().map(|(name, _)| name).collect(),
            stale_caches: plan.stale_caches,
            bytes,
        })
    }
}
