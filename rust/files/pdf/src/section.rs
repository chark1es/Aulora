//! One cross-reference section: a table and its trailer, with the stream a
//! hybrid file adds to it, or a stream alone.

use crate::Refusal;
use crate::filter;
use crate::lex::Lexer;
use crate::limits::{Budget, Limits, TOO_MUCH};
use crate::objects::stream_data;
use crate::parse::Parser;
use crate::value::{Dict, Value};
use crate::xref::{BROKEN, Entries, Location};

pub(crate) struct Section {
    pub entries: Entries,
    pub trailer: Dict,
    pub previous: Option<usize>,
    pub size: u64,
    pub stream: bool,
    /// Whether a hybrid file's stream names encryption.
    pub encrypted: bool,
    /// Free entries whose generation is above nought.
    pub freed: Vec<(u32, u16)>,
    /// Whether a table has an entry that isn't 20 bytes of the usual form.
    pub loose: bool,
}

/// A direct offset under `key`.
fn offset(trailer: &Dict, key: &[u8]) -> Result<Option<usize>, Refusal> {
    if !trailer.has(key) {
        return Ok(None);
    }
    let found = trailer.count(key).filter(|&at| at > 0);
    let found = found.and_then(|at| usize::try_from(at).ok());
    found.map(Some).ok_or(BROKEN)
}

fn finish(entries: Entries, trailer: Dict, stream: bool) -> Result<Section, Refusal> {
    if !trailer.sound() {
        return Err(BROKEN);
    }
    let previous = offset(&trailer, b"Prev")?;
    let size = trailer.count(b"Size").ok_or(BROKEN)?;
    Ok(Section {
        entries,
        trailer,
        previous,
        size,
        stream,
        encrypted: false,
        freed: Vec::new(),
        loose: false,
    })
}

pub(crate) fn read(
    data: &[u8],
    at: usize,
    limits: &Limits,
    budget: &Budget,
) -> Result<Section, Refusal> {
    if at >= data.len() {
        return Err(BROKEN);
    }
    let mut lexer = Lexer::new(data, at);
    lexer.skip();
    if !lexer.keyword(b"xref") {
        return stream(data, lexer.at, limits, budget);
    }
    let mut section = table(lexer, limits, budget)?;
    if let Some(at) = offset(&section.trailer, b"XRefStm")? {
        hybrid(&mut section, stream(data, at, limits, budget)?)?;
    }
    Ok(section)
}

/// The stream of a hybrid adds what its table leaves out. Where the table
/// lists a number the stream places, readers differ: the specification has the
/// stream fill in what the table calls free, and qpdf takes it as deleted.
/// Writers that hide objects put the stream in a later, empty section, which
/// both read alike.
fn hybrid(table: &mut Section, stream: Section) -> Result<(), Refusal> {
    for (number, location) in stream.entries {
        match table.entries.get(&number) {
            None => {
                table.entries.insert(number, location);
            }
            Some(&listed) if listed == location || location == Location::Free => {}
            Some(_) => return Err(BROKEN),
        }
    }
    table.size = table.size.max(stream.size);
    table.freed.extend(stream.freed);
    table.encrypted = stream.trailer.has(b"Encrypt");
    Ok(())
}

fn add(
    entries: &mut Entries,
    number: u64,
    location: Location,
    limits: &Limits,
) -> Result<(), Refusal> {
    let number = u32::try_from(number).map_err(|_| BROKEN)?;
    let earlier = entries.insert(number, location);
    if earlier.is_some_and(|earlier| earlier != location) {
        return Err(BROKEN);
    }
    if entries.len() > limits.objects {
        return Err(TOO_MUCH);
    }
    Ok(())
}

/// Whether the `count` entries from here are each 20 bytes, as PDFium reads
/// them: ten digits, five, `n` or `f` and two bytes of line end.
fn strict(mut lexer: Lexer, count: u64) -> bool {
    lexer.skip();
    let entries = lexer.rest().chunks(20);
    let good = entries.take(count as usize).filter(|e| {
        e.len() == 20
            && e[..10].iter().all(u8::is_ascii_digit)
            && e[11..16].iter().all(u8::is_ascii_digit)
            && (e[10], e[16]) == (b' ', b' ')
            && matches!(e[17], b'n' | b'f')
            && matches!(e[18], b' ' | b'\r' | b'\n')
            && matches!(e[19], b'\r' | b'\n')
    });
    good.count() as u64 == count
}

struct Table {
    entries: Entries,
    freed: Vec<(u32, u16)>,
    loose: bool,
}

/// One subsection's entries, `first` being the number of the first.
fn subsection(
    lexer: &mut Lexer,
    table: &mut Table,
    first: u64,
    count: u64,
    limits: &Limits,
    budget: &Budget,
) -> Result<(), Refusal> {
    table.loose |= count > 0 && !strict(*lexer, count);
    for nth in 0..count {
        let at = lexer.integer().ok_or(BROKEN)?;
        let generation = lexer.integer().and_then(|g| u16::try_from(g).ok());
        let number = first.saturating_add(nth);
        let location = if lexer.keyword(b"f") {
            if let (Some(generation @ 1..), Ok(number)) = (generation, u32::try_from(number)) {
                table.freed.push((number, generation));
            }
            Location::Free
        } else if lexer.keyword(b"n") {
            // Nothing is at offset 0, whatever generation is claimed.
            in_use(
                at,
                if at == 0 {
                    0
                } else {
                    generation.ok_or(BROKEN)?
                },
            )?
        } else {
            return Err(BROKEN);
        };
        add(&mut table.entries, number, location, limits)?;
        budget.record()?;
        budget.parse(20)?;
    }
    Ok(())
}

fn table(mut lexer: Lexer, limits: &Limits, budget: &Budget) -> Result<Section, Refusal> {
    let from = lexer.at;
    let mut table = Table {
        entries: Entries::new(),
        freed: Vec::new(),
        loose: false,
    };
    while !lexer.keyword(b"trailer") {
        budget.record()?;
        let first = lexer.integer().ok_or(BROKEN)?;
        let count = lexer.integer().ok_or(BROKEN)?;
        subsection(&mut lexer, &mut table, first, count, limits, budget)?;
    }
    let mut parser = Parser::new(lexer, limits);
    let trailer = match parser.item()?.value {
        Value::Dict(dict) => dict,
        _ => return Err(BROKEN),
    };
    budget.parse(parser.lexer.at - from)?;
    let mut section = finish(table.entries, trailer, false)?;
    (section.freed, section.loose) = (table.freed, table.loose);
    Ok(section)
}

/// An entry at offset 0, which some writers leave, holds nothing.
fn in_use(offset: u64, generation: u16) -> Result<Location, Refusal> {
    let offset = usize::try_from(offset).map_err(|_| BROKEN)?;
    Ok(if offset == 0 {
        Location::Free
    } else {
        Location::At { offset, generation }
    })
}

fn stream(data: &[u8], at: usize, limits: &Limits, budget: &Budget) -> Result<Section, Refusal> {
    let mut lexer = Lexer::new(data, at);
    let header = (lexer.integer(), lexer.integer(), lexer.keyword(b"obj"));
    if !matches!(header, (Some(_), Some(_), true)) {
        return Err(BROKEN);
    }
    let mut parser = Parser::new(lexer, limits);
    let dict = match parser.item()?.value {
        Value::Dict(dict) if dict.name(b"Type") == Some(b"XRef") => dict,
        _ => return Err(BROKEN),
    };
    budget.parse(parser.lexer.at - at)?;
    let length = dict.count(b"Length").ok_or(BROKEN)?;
    let raw = stream_data(parser.lexer, length)?;
    let decoded = filter::decode(&dict, raw, limits, budget)?;
    let (entries, freed) = listed(&dict, &decoded, limits, budget)?;
    let mut section = finish(entries, dict, true)?;
    section.freed = freed;
    Ok(section)
}

fn numbers(value: Option<&Value>) -> Option<Vec<u64>> {
    let Value::Array(array) = value? else {
        return None;
    };
    let items = array.items.iter().map(|item| match item.value {
        Value::Int(number) => u64::try_from(number).ok(),
        _ => None,
    });
    items.collect()
}

/// The widths of an entry's three fields.
fn widths(dict: &Dict) -> Result<[usize; 3], Refusal> {
    let widths = numbers(dict.get(b"W")).ok_or(BROKEN)?;
    match widths[..] {
        [a, b, c] if a <= 8 && (1..=8).contains(&b) && c <= 8 => {
            Ok([a as usize, b as usize, c as usize])
        }
        _ => Err(BROKEN),
    }
}

type Listed = (Entries, Vec<(u32, u16)>);

fn listed(dict: &Dict, data: &[u8], limits: &Limits, budget: &Budget) -> Result<Listed, Refusal> {
    let widths = widths(dict)?;
    let size = dict.count(b"Size").ok_or(BROKEN)?;
    let index = match dict.get(b"Index") {
        None => vec![0, size],
        found => numbers(found).filter(|i| i.len() % 2 == 0).ok_or(BROKEN)?,
    };
    let mut records = data.chunks_exact(widths.iter().sum());
    let mut entries = Entries::new();
    let mut freed = Vec::new();
    for range in index.chunks(2) {
        for nth in 0..range[1] {
            let record = records.next().ok_or(BROKEN)?;
            budget.record()?;
            let (location, generation) = entry(record, widths)?;
            let number = range[0].saturating_add(nth);
            add(&mut entries, number, location, limits)?;
            if let (Location::Free, Some(generation @ 1..)) = (location, generation) {
                freed.push((u32::try_from(number).map_err(|_| BROKEN)?, generation));
            }
        }
    }
    Ok((entries, freed))
}

/// Where a record puts its object and, for a free one, its generation.
fn entry(record: &[u8], widths: [usize; 3]) -> Result<(Location, Option<u16>), Refusal> {
    let field = |from: usize, width: usize| {
        let bytes = record[from..from + width].iter();
        bytes.fold(0u64, |sum, &b| sum << 8 | u64::from(b))
    };
    let kind = if widths[0] == 0 {
        1
    } else {
        field(0, widths[0])
    };
    let second = field(widths[0], widths[1]);
    let third = field(widths[0] + widths[1], widths[2]);
    let location = match kind {
        0 => Location::Free,
        1 => in_use(second, u16::try_from(third).map_err(|_| BROKEN)?)?,
        2 => Location::In {
            stream: u32::try_from(second).map_err(|_| BROKEN)?,
            index: u32::try_from(third).map_err(|_| BROKEN)?,
        },
        _ => return Err(BROKEN),
    };
    let freed = (kind == 0).then(|| u16::try_from(third).ok()).flatten();
    Ok((location, freed))
}
