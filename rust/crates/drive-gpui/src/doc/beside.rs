//! What somebody typed while others were faster, beside how the document reads now: where both
//! differ, who has changed it, and a choice for each place. What to compare and which steps a
//! choice takes, `meanwhile` says.

use aulora_api::files::{Review, Side};
use aulora_client_edit::{grid::Area, meanwhile::Meanwhile};
use aulora_drive::Cells;
use gpui::{Modifiers, Role};

use super::*;
use crate::half::{self, Half};

const KEYS: &str =
    "Up and down go through the changes, left keeps what stands there now and right takes yours.";
const OLDER: &str = "The document has changed, or another tab is shown. This can be saved once the tab is here as it is now.";
const REST: &str = "This can’t be taken over here, and is gone once you go on. Copy it before:";
const NOTHING: &str = "Everything stays as it is now, and what you typed goes.";

/// What a comparison was made of. Another one is made as soon as any of it changes.
#[derive(PartialEq)]
struct Of {
    revision: Option<String>,
    tab: Option<String>,
    cells: Option<(Cells, (u32, u32))>,
    unsaved: Option<Edits>,
    review: Vec<Review>,
}

pub(super) struct Beside {
    of: Of,
    /// Nothing if there is nothing to compare, such as after another format.
    own: Option<Meanwhile>,
    picks: Vec<Option<Side>>,
    /// The change that somebody is at.
    at: usize,
    /// So often somebody has chosen something. It is nowhere but here.
    chosen: u64,
    /// Which comparison this is. The next one can show another change at the same place.
    round: u64,
}

impl Beside {
    /// Another number for other choices, and 0 for none.
    pub fn revision(&self) -> u64 {
        self.chosen
    }
}

/// The cells of a sheet that are here.
pub(super) fn area_of((cells, size): (Cells, (u32, u32))) -> Area {
    let range = |from: u32, count: u32, all: u32| {
        let to = from.saturating_add(count).min(all);
        from.min(to) as usize..to as usize
    };
    Area::new(
        range(cells.at.0, cells.count.0, size.0),
        range(cells.at.1, cells.count.1, size.1),
    )
}

impl DocView {
    /// Compares again if either of the two has changed. Choices stay where nothing else did.
    pub(super) fn compare(&mut self, doc: &Doc, region: Region) {
        let review = match doc.stop() {
            Some(Stop::Read { review }) => review.as_slice(),
            Some(Stop::Moved { .. } | Stop::Unsure | Stop::Refused(_)) => &[],
            Some(Stop::Conflict(_) | Stop::Gone) | None => {
                self.beside = None;
                return;
            }
        };
        // Until the newest one is here, the older one stays as it is.
        if !doc.is_beside() {
            return;
        }
        let of = Of {
            revision: doc.revision().map(str::to_owned),
            tab: doc.tab().map(str::to_owned),
            cells: doc.cells(),
            unsaved: doc.unsaved(),
            review: review.to_vec(),
        };
        if self.beside.as_ref().is_some_and(|before| before.of == of) {
            return;
        }
        let area = of.cells.map(area_of);
        let area = area.as_ref().and_then(|area| Some((doc.tab()?, area)));
        let mut own = doc
            .content()
            .and_then(|now| Meanwhile::in_region(region, of.unsaved.as_ref(), review, now, area));
        if doc.stop() == Some(&Stop::Unsure)
            && let Some(own) = &mut own
        {
            own.doubt_all();
        }
        let before = self.beside.take();
        let same = before
            .as_ref()
            .is_some_and(|before| before.of.revision == of.revision);
        let chosen = before.as_ref().map_or(0, |before| before.chosen);
        let round = before.as_ref().map_or(0, |before| before.round + 1);
        let old = before.and_then(|before| Some((before.own?, before.picks, before.at)));
        let (picks, at) = match (&mut own, old) {
            (Some(own), Some((old, picks, at))) => {
                if same {
                    own.recall(&old);
                }
                let mut picks = old.carry(&picks, own);
                if !same {
                    own.ask_again(&mut picks);
                }
                let last = own.len().saturating_sub(1);
                (picks, at.min(last))
            }
            (Some(own), None) => {
                let picks = own.first_picks();
                let open = picks.iter().position(Option::is_none);
                (picks, open.unwrap_or(0))
            }
            (None, _) => (vec![], 0),
        };
        self.beside = Some(Beside {
            of,
            own,
            picks,
            at,
            chosen,
            round,
        });
    }

    /// Whether a click is for what is shown. A pointer can go down on one comparison and up on the
    /// next, and then nobody has seen what they would take.
    fn is_seen(&mut self) -> bool {
        let round = self.beside.as_ref().map(|beside| beside.round);
        self.pressed
            .take()
            .is_none_or(|pressed| Some(pressed) == round)
    }

    fn go_to_change(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(beside) = &mut self.beside {
            beside.at = at.min(beside.picks.len().saturating_sub(1));
            cx.notify();
        }
    }

    fn take_side(&mut self, side: Side, cx: &mut Context<Self>) {
        if let Some(beside) = &mut self.beside
            && let Some(pick) = beside.picks.get_mut(beside.at)
        {
            *pick = Some(side);
            beside.chosen += 1;
            cx.notify();
        }
    }

    /// Takes theirs for each cell that has no choice yet and still reads as before. Whoever has
    /// filled many cells doesn't have to go through all of them. One that would lose the look of a part
    /// of its text isn't among them.
    fn take_as_before(&mut self, cx: &mut Context<Self>) {
        if let Some(beside) = &mut self.beside
            && let Some(own) = &beside.own
        {
            for (at, pick) in beside.picks.iter_mut().enumerate() {
                if pick.is_none() && own.is_as_before(at) {
                    *pick = Some(Side::Other);
                }
            }
            beside.chosen += 1;
            cx.notify();
        }
    }

    /// Whether a key was for the comparison.
    pub(super) fn beside_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(beside) = &self.beside else {
            return false;
        };
        let stroke = &event.keystroke;
        // macOS reports the arrow keys with the function modifier.
        let modifiers = Modifiers {
            function: false,
            ..stroke.modifiers
        };
        let is_here = !beside.picks.is_empty() && self.beside_focus.contains_focused(w, cx);
        if modifiers != Modifiers::default() || !is_here {
            return false;
        }
        let at = beside.at;
        match stroke.key.as_str() {
            "down" => self.go_to_change(at + 1, cx),
            "up" => self.go_to_change(at.saturating_sub(1), cx),
            "left" => self.take_side(Side::Current, cx),
            "right" => self.take_side(Side::Other, cx),
            _ => return false,
        }
        true
    }

    /// Whether the choices were made for what is shown now.
    fn is_newest(&self, doc: &Doc) -> bool {
        let of = self.beside.as_ref().map(|beside| &beside.of);
        doc.is_beside() && of.is_some_and(|of| of.revision.as_deref() == doc.revision())
    }

    /// Sends what was chosen. If somebody is faster once more, it all comes back.
    fn save_beside(&mut self, cx: &mut Context<Self>) {
        let is_newest = self.doc(cx).is_some_and(|doc| self.is_newest(doc));
        let own = self.beside.as_ref().filter(|_| is_newest);
        let steps = own.and_then(|it| it.own.as_ref()?.steps(&it.picks).ok());
        let Some(steps) = steps else { return };
        self.end(steps, cx);
    }

    /// All that was typed is in the document already.
    pub(super) fn is_there(&self) -> bool {
        let own = self.beside.as_ref().and_then(|it| it.own.as_ref());
        own.is_some_and(|own| own.is_empty() && own.rest().is_empty())
    }

    // What is drawn.

    /// Nothing if there is nothing to compare.
    pub(super) fn drawn_beside(&self, doc: &Doc, cx: &Context<Self>) -> Option<AnyElement> {
        let beside = self.beside.as_ref()?;
        let own = beside.own.as_ref()?;
        let colors = self.host.colors(cx);
        let there = own.there().enumerate().map(|(at, words)| {
            let id = self.id(&format!("beside.there.{at}"));
            kit::paragraph(id, words.to_owned()).line_clamp(2)
        });
        let rest = own.rest().iter().enumerate().map(|(at, words)| {
            let id = self.id(&format!("beside.rest.{at}"));
            kit::paragraph(id, words.clone()).line_clamp(4)
        });
        let rest: Vec<_> = rest.collect();
        let is_newest = self.is_newest(doc);
        let steps = own.steps(&beside.picks);
        let open = beside.picks.iter().filter(|pick| pick.is_none()).count();
        let (state, may) = match (&steps, open) {
            _ if !is_newest => (OLDER.to_owned(), false),
            (Err(at), 0) => (
                format!(
                    "Scroll to {} first. This only goes into a cell that you see.",
                    own.place(*at)
                ),
                false,
            ),
            (Err(_), 1) => ("One change has no choice yet.".to_owned(), false),
            (Err(_), _) => (format!("{open} changes have no choice yet."), false),
            (Ok(None), _) => (NOTHING.to_owned(), true),
            (Ok(Some(_)), _) => ("Everything is chosen.".to_owned(), true),
        };
        let online = self.files.read(cx).drive(cx).is_some_and(Drive::is_online);
        let ready = may && online && doc.can_edit();
        // If all of it is there already, there is nothing to choose or save.
        let end = (!own.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap_2()
                .child(kit::status(colors, self.id("beside.state"), state, false))
                .child(self.press(
                    "beside.save",
                    "Save what is chosen",
                    ready,
                    cx,
                    |this, w, cx| {
                        if this.is_seen() {
                            // The button goes, and the keyboard stays in the document.
                            w.focus(&this.focus, cx);
                            this.save_beside(cx);
                        }
                    },
                ))
        });
        let panel = div()
            .id(self.id("beside"))
            .role(Role::Group)
            .aria_label("Yours beside how it is now")
            .when(!own.is_empty(), |x| x.track_focus(&self.beside_focus))
            .capture_any_mouse_down(cx.listener(|this, _, _, _| {
                this.pressed = this.beside.as_ref().map(|beside| beside.round);
            }))
            .capture_key_down(cx.listener(|this, _, _, _| this.pressed = None))
            .flex()
            .flex_col()
            .gap_2()
            .children((!own.is_empty()).then(|| self.change(beside, own, cx)))
            .children(there)
            .children((!rest.is_empty()).then(|| kit::note(colors, self.id("beside.rest"), REST)))
            .children(rest)
            .children(end);
        Some(panel.into_any_element())
    }

    /// The change that somebody is at, and the choice between its two sides.
    fn change(&self, beside: &Beside, own: &Meanwhile, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let at = beside.at;
        let pick = beside.picks.get(at).copied().flatten();
        let short = format!(
            "Change {} of {}, {}. {}",
            at + 1,
            own.len(),
            own.place(at),
            own.who(at)
        );
        // It is read out whenever another change or choice is there.
        let told = kit::status(colors, self.id("beside.where"), short, false);
        let half = |side: Side| {
            let is_taken = pick == Some(side);
            let (name, title, label) = match (side, is_taken) {
                (Side::Current, true) => ("beside.now", "Now", "It stays as it is"),
                (Side::Current, false) => ("beside.now", "Now", "Leave it as it is"),
                (Side::Other, true) => ("beside.mine", "Yours", "Yours is taken"),
                (Side::Other, false) => ("beside.mine", "Yours", "Take yours"),
            };
            let half = Half {
                name,
                title: Some(title.into()),
                text: own.text(at, side).to_owned(),
                marks: own.marks(at, side),
                label,
            };
            half::drawn(self, half, cx, move |this, cx| {
                if this.is_seen() {
                    this.take_side(side, cx);
                }
            })
        };
        let step = |name: &str, label: &'static str, may: bool, to: usize| {
            self.press(name, label, may, cx, move |this, _, cx| {
                if this.is_seen() {
                    this.go_to_change(to, cx);
                }
            })
        };
        let last = own.len() - 1;
        let open = beside.picks.iter().position(Option::is_none);
        let is_open = |(at, pick): &(usize, &Option<Side>)| pick.is_none() && own.is_as_before(*at);
        let as_before = beside.picks.iter().enumerate().filter(is_open).count();
        let steps = (last > 0).then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(step(
                    "beside.before",
                    "Previous change",
                    at > 0,
                    at.saturating_sub(1),
                ))
                .child(step("beside.next", "Next change", at < last, at + 1))
                .child(step(
                    "beside.open",
                    "Next without a choice",
                    open.is_some(),
                    open.unwrap_or(at),
                ))
                .children((as_before > 1).then(|| {
                    let words = "Take yours wherever a cell reads as before";
                    self.press("beside.as-before", words, true, cx, |this, w, cx| {
                        if this.is_seen() {
                            // The button goes.
                            w.focus(&this.beside_focus, cx);
                            this.take_as_before(cx);
                        }
                    })
                }))
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(told.aria_label(own.spoken(at, pick)))
            .child(
                div()
                    .flex()
                    .children([Side::Current, Side::Other].map(half)),
            )
            .children(steps)
            .child(kit::note(colors, self.id("beside.keys"), KEYS))
    }
}
