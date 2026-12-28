//! A paragraph as a row of items, and a range of its text replaced. Word and
//! PowerPoint differ only in how the items are found and written.

use crate::{
    Refusal,
    xml::{Ns, Splices, Xml, escape, writable},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Stands for anything that is not text, such as a drawing or a field mark.
pub(crate) const OBJECT: char = '\u{fffc}';
/// Edits to one paragraph times what each has to pass over.
const MAX_WORK: usize = 20_000_000;

/// A stretch of a paragraph's text that no edit may touch, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Locked {
    pub start: usize,
    pub end: usize,
    pub reason: &'static str,
}

/// Offsets count Unicode scalar values. A tab or line break is one, and so is
/// anything that is not text, which reads as U+FFFC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Paragraph {
    pub text: String,
    pub locked: Vec<Locked>,
}

/// Replace `start..end` of a paragraph the caller saw as `seen`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextChange {
    pub seen: String,
    pub start: usize,
    pub end: usize,
    pub text: String,
}

pub(crate) struct Item {
    /// The text element an edit would rewrite.
    pub node: Option<usize>,
    /// The run it stands in and the element it is there.
    pub place: Option<(usize, usize)>,
    /// The element it stands for, in a run or beside the runs.
    pub element: Option<usize>,
    pub text: String,
    pub lock: Option<&'static str>,
}

impl Item {
    pub fn object(reason: &'static str) -> Self {
        Self {
            node: None,
            place: None,
            element: None,
            text: OBJECT.to_string(),
            lock: Some(reason),
        }
    }

    pub fn fixed(c: char, reason: &'static str) -> Self {
        Self {
            node: None,
            place: None,
            element: None,
            text: c.to_string(),
            lock: Some(reason),
        }
    }

    pub fn length(&self) -> usize {
        self.text.chars().count()
    }
}

#[derive(Default)]
pub(crate) struct Runs(pub Vec<Item>);

/// The new text of each element that changes.
pub(crate) type Rewrites = BTreeMap<usize, String>;

impl Runs {
    pub fn paragraph(&self) -> Paragraph {
        let mut made = Paragraph {
            text: String::new(),
            locked: Vec::new(),
        };
        let mut at = 0;
        for item in &self.0 {
            let end = at + item.length();
            made.text.push_str(&item.text);
            if let Some(reason) = item.lock.filter(|_| end > at) {
                match made.locked.last_mut() {
                    Some(last) if last.end == at && last.reason == reason => last.end = end,
                    _ => made.locked.push(Locked {
                        start: at,
                        end,
                        reason,
                    }),
                }
            }
            at = end;
        }
        made
    }

    /// Where each item starts and ends.
    pub fn spans(&self) -> Vec<(usize, usize)> {
        let mut at = 0;
        let each = self.0.iter().map(|item| {
            let start = at;
            at += item.length();
            (start, at)
        });
        each.collect()
    }

    /// The item new text goes to when the range is empty: the run that ends at
    /// or holds the point, else the one that starts there.
    pub fn typing(&self, spans: &[(usize, usize)], at: usize) -> Result<usize, Refusal> {
        let open = |i: &usize| self.0[*i].lock.is_none() && self.0[*i].node.is_some();
        let all = || 0..self.0.len();
        if let Some(i) = all().find(|&i| spans[i].0 < at && at < spans[i].1) {
            return match self.0[i].lock {
                Some(reason) => Err(Refusal(reason)),
                None => Ok(i),
            };
        }
        let before = all()
            .filter(open)
            .find(|&i| spans[i].0 < at && spans[i].1 == at);
        let after = || all().filter(open).find(|&i| spans[i].0 == at);
        before.or_else(after).ok_or_else(|| {
            let near = all().find(|&i| spans[i].0 <= at && at <= spans[i].1);
            let reason = near.and_then(|i| self.0[i].lock);
            Refusal(reason.unwrap_or("there is no text run there to hold new text"))
        })
    }

    /// The items a non-empty range covers, all of which must be plain text.
    fn covered(
        &self,
        spans: &[(usize, usize)],
        change: &TextChange,
    ) -> Result<Vec<usize>, Refusal> {
        let covered =
            (0..self.0.len()).filter(|&i| spans[i].0 < change.end && spans[i].1 > change.start);
        covered
            .map(|i| match self.0[i].lock {
                Some(reason) => Err(Refusal(reason)),
                None => Ok(i),
            })
            .collect()
    }

    /// New text goes to the run where the range starts; the others only lose
    /// what the range covered of them.
    fn splice(
        &self,
        spans: &[(usize, usize)],
        change: &TextChange,
        texts: &mut BTreeMap<usize, Vec<char>>,
    ) -> Result<(), Refusal> {
        let covered = if change.start == change.end {
            vec![self.typing(spans, change.start)?]
        } else {
            self.covered(spans, change)?
        };
        for (nth, &i) in covered.iter().enumerate() {
            let chars = texts
                .entry(i)
                .or_insert_with(|| self.0[i].text.chars().collect());
            let (start, end) = spans[i];
            let from = change.start.saturating_sub(start);
            let to = change.end.min(end) - start;
            let new = if nth == 0 { change.text.as_str() } else { "" };
            chars.splice(from..to, new.chars());
        }
        Ok(())
    }

    /// What the changes make of this paragraph. They are checked against it as
    /// it is now; None if they leave it as it is.
    pub fn plan(&self, changes: &[&TextChange]) -> Result<Option<(Rewrites, String)>, Refusal> {
        let now = self.paragraph().text;
        let chars: Vec<char> = now.chars().collect();
        let mut wanted = Vec::new();
        for change in changes {
            if change.seen != now {
                return Err(Refusal("the paragraph changed since it was read"));
            }
            let range = chars.get(change.start..change.end);
            let range = range.ok_or(Refusal("the range isn't in the paragraph"))?;
            if !change.text.chars().eq(range.iter().copied()) {
                new_text(&change.text)?;
                wanted.push(*change);
            }
        }
        if wanted.is_empty() {
            return Ok(None);
        }
        let work = wanted.len().saturating_mul(self.0.len() + chars.len() / 16);
        if work > MAX_WORK {
            return Err(Refusal("too many edits at once"));
        }
        // From the end, so that earlier offsets stay true.
        wanted.sort_by_key(|c| std::cmp::Reverse((c.start, c.end)));
        if wanted
            .windows(2)
            .any(|w| w[1].end > w[0].start || w[1].start == w[0].start)
        {
            return Err(Refusal("two edits overlap"));
        }
        let (spans, mut texts) = (self.spans(), BTreeMap::new());
        for change in wanted {
            self.splice(&spans, change, &mut texts)?;
        }
        Ok(Some(self.rewrites(texts)))
    }

    fn rewrites(&self, texts: BTreeMap<usize, Vec<char>>) -> (Rewrites, String) {
        let (mut rewrites, mut whole) = (Rewrites::new(), String::new());
        for (i, item) in self.0.iter().enumerate() {
            let Some(chars) = texts.get(&i) else {
                whole.push_str(&item.text);
                continue;
            };
            let text: String = chars.iter().collect();
            whole.push_str(&text);
            if let Some(node) = item.node.filter(|_| text != item.text) {
                rewrites.insert(node, text);
            }
        }
        (rewrites, whole)
    }
}

pub(crate) fn new_text(text: &str) -> Result<(), Refusal> {
    if !text.chars().all(writable) {
        return Err(Refusal(
            "the new text holds a character the file can't store",
        ));
    }
    if text.contains(['\n', '\r', '\t']) {
        return Err(Refusal("new text can't hold a line break or a tab"));
    }
    Ok(())
}

/// Replace the content of a text element. `blanks` is for WordprocessingML,
/// which drops blanks at either end unless told to keep them.
pub(crate) fn write(
    xml: &Xml,
    node: usize,
    text: &str,
    blanks: bool,
    splices: &mut Splices,
) -> Result<(), Refusal> {
    let element = &xml.nodes[node];
    if element.marked || !element.children.is_empty() {
        return Err(Refusal(
            "the text there holds markup that an edit would lose",
        ));
    }
    if blanks && text.trim_matches([' ', '\t', '\r', '\n']) != text && !xml.preserves(node) {
        let space = xml.find_attribute(node, Ns::Xml, "space");
        let after_name = element.span.start + 1 + element.qname.len();
        let span = space.map_or(after_name..after_name, |a| a.span.clone());
        splices.replace(span, " xml:space=\"preserve\"");
    }
    if element.empty {
        let tail = element.span.end - 2..element.span.end;
        splices.replace(tail, format!(">{}</{}>", escape(text), element.qname));
    } else {
        splices.replace(element.content.clone(), escape(text));
    }
    Ok(())
}
