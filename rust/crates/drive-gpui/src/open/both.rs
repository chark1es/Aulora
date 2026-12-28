//! Two versions that wait for a decision, next to each other: where they differ, who has changed
//! it, and a choice for each place. What was chosen becomes one new version, and both that it was
//! made of stay in the history. What to compare and which steps that takes, `compare` says.

use std::{ops::Range, rc::Rc};

use aulora_api::files::PageSource;
use aulora_client_edit::compare::{By, Comparison, Missing, NO_CHANGES, Row, WORDS_ONLY};
use aulora_pdf_view::PdfView;
use gpui::{HighlightStyle, ObjectFit, StyledText, UniformListScrollHandle, img, relative};

use super::*;

const APART: &str = "These two versions can’t be compared here. Look at one after the other.";
const NOT_LOADED: &str = "A version couldn’t be loaded.";
const DECIDED: &str = "Somebody else has decided between these versions.";
const KEYS: &str =
    "Up and down go through the changes, left takes the current one’s and right the other one’s.";

/// What there is to see of the two.
enum Sides {
    /// Until all of both is here.
    Loading,
    Words(Rc<Comparison>),
    /// By their numbers in the model.
    Pictures([u64; 2]),
    Pages([Entity<PdfView>; 2]),
    Apart,
}

/// Choices that somebody has made for an older pair of the same conflict.
struct Before {
    comparison: Rc<Comparison>,
    picks: Vec<Option<Side>>,
}

pub(super) struct Both {
    compared: Compared,
    sides: Sides,
    picks: Vec<Option<Side>>,
    /// The change that somebody is at.
    at: usize,
    /// So often somebody has chosen something. It is nowhere but here.
    chosen: u64,
    before: Option<Before>,
    focus: FocusHandle,
    rows: UniformListScrollHandle,
}

impl Both {
    fn words(&self) -> Option<&Rc<Comparison>> {
        match &self.sides {
            Sides::Words(words) => Some(words),
            _ => None,
        }
    }
}

const SIDES: [Side; 2] = [Side::Current, Side::Other];

impl FileView {
    /// Another number for other choices, and 0 for none.
    pub(super) fn both_revision(&self) -> u64 {
        self.both.as_ref().map_or(0, |both| both.chosen)
    }

    /// Shows both versions of a conflict.
    pub(super) fn look_at_both(&mut self, conflict: i64, cx: &mut Context<Self>) {
        if self.is_busy(cx) || self.has_marks(cx) {
            return;
        }
        if let Some(compared) = self.compared.get(&conflict).cloned() {
            self.open_both(compared, None, cx);
        }
    }

    fn open_both(&mut self, compared: Compared, before: Option<Before>, cx: &mut Context<Self>) {
        self.close_both(cx);
        if self.looking.take().is_some() {
            self.paper.clear();
        }
        let sheet = self.sheet(cx);
        let viewer = sheet.and_then(Sheet::shown).map(|shown| shown.viewer);
        let is_large = sheet
            .and_then(Sheet::file)
            .is_some_and(|file| file.size > MOST_SHOWN);
        let revisions = SIDES.map(|side| compared.revision(side));
        let id = self.id.clone();
        let sides = match viewer {
            Some(Viewer::Picture) if is_large => Sides::Apart,
            Some(Viewer::Picture) => {
                let open = |revision| {
                    self.files
                        .update(cx, |files, cx| files.open_picture(&id, revision, cx))
                };
                Sides::Pictures(revisions.map(open))
            }
            Some(Viewer::Pages(Pdf::Server)) => {
                let access = self.files.read(cx).access().clone();
                let (host, name) = (self.host.clone(), self.name(cx));
                Sides::Pages(revisions.map(|revision| {
                    let of = PageSource::File {
                        file: id.clone(),
                        revision,
                    };
                    let own = format!("{id}.{revision}.both");
                    let name = format!("{name}, version {revision}");
                    let (host, access) = (host.clone(), access.clone());
                    cx.new(|cx| PdfView::new(host, access, of, own, name, cx))
                }))
            }
            Some(Viewer::Nothing | Viewer::Pages(_)) | None => Sides::Apart,
            Some(_) => Sides::Loading,
        };
        let is_loading = matches!(sides, Sides::Loading);
        let focus = cx.focus_handle().tab_stop(true);
        self.next = Some(focus.clone());
        self.both = Some(Both {
            compared,
            sides,
            picks: vec![],
            at: 0,
            chosen: 0,
            before,
            focus,
            rows: UniformListScrollHandle::new(),
        });
        if is_loading {
            self.load_both(cx);
        }
        self.follow_both(cx);
        cx.notify();
    }

    /// Both versions, and the one that they come from.
    fn load_both(&mut self, cx: &mut Context<Self>) {
        let Some(compared) = self.both.as_ref().map(|both| both.compared.clone()) else {
            return;
        };
        let id = self.id.clone();
        self.call(cx, |drive, now| drive.read_both(&id, &compared, now));
        let base = compared.base();
        self.call(cx, |drive, now| drive.read_version(&id, base, now));
    }

    pub(super) fn close_both(&mut self, cx: &mut Context<Self>) {
        let Some(both) = self.both.take() else { return };
        if let Sides::Pictures(views) = both.sides {
            self.files.update(cx, |files, cx| {
                for view in views {
                    files.close_picture(view, cx);
                }
            });
        }
    }

    fn leave_both(&mut self, cx: &mut Context<Self>) {
        self.close_both(cx);
        self.next = Some(self.focus.clone());
        cx.notify();
    }

    /// Compares them once all of both is here. What somebody has before them doesn't change when
    /// one of the two moves on.
    pub(super) fn follow_both(&mut self, cx: &mut Context<Self>) {
        let Some(both) = &self.both else { return };
        let Some(sheet) = self.sheet(cx) else { return };
        let conflict = both.compared.conflict.id;
        let is_open = sheet.conflicts().iter().any(|one| one.id == conflict);
        // One's own decision says so by itself.
        if !is_open && self.acts.is_empty() {
            self.close_both(cx);
            self.said = Some((DECIDED.into(), false));
            return;
        }
        if !matches!(both.sides, Sides::Loading) {
            return;
        }
        let whole = |revision: i64| {
            let (there, all) = sheet.progress(revision);
            let content = sheet.content_of(revision);
            content.filter(|_| all == Some(there))
        };
        let [current, other] = SIDES.map(|side| whole(both.compared.revision(side)));
        let base = whole(both.compared.base());
        let base_is_gone = sheet.problem(both.compared.base()).is_some();
        let (Some(current), Some(other)) = (current, other) else {
            return;
        };
        if base.is_none() && !base_is_gone {
            return;
        }
        let words = Comparison::new(current, other, base).map(Rc::new);
        let Some(both) = &mut self.both else { return };
        let Some(words) = words else {
            both.sides = Sides::Apart;
            return;
        };
        both.picks = match both.before.take() {
            Some(before) => before.comparison.carry(&before.picks, &words),
            None => words.first_picks(),
        };
        both.sides = Sides::Words(words);
        let open = both.picks.iter().position(Option::is_none);
        self.go_to_change(open.unwrap_or(0), cx);
    }

    fn go_to_change(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(both) = &mut self.both else { return };
        let Some(words) = both.words().cloned() else {
            return;
        };
        both.at = at.min(words.len().saturating_sub(1));
        if let Some(row) = words.row_of(both.at) {
            both.rows.scroll_to_item(row, ScrollStrategy::Center);
        }
        cx.notify();
    }

    fn take_side(&mut self, side: Side, cx: &mut Context<Self>) {
        let Some(both) = &mut self.both else { return };
        if let Some(pick) = both.picks.get_mut(both.at) {
            *pick = Some(side);
            both.chosen += 1;
            cx.notify();
        }
    }

    /// Whether a key was for the comparison.
    pub(super) fn both_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(both) = &self.both else { return false };
        let stroke = &event.keystroke;
        // macOS reports the arrow keys with the function modifier.
        let modifiers = Modifiers {
            function: false,
            ..stroke.modifiers
        };
        if modifiers != Modifiers::default() || !both.focus.contains_focused(w, cx) {
            return false;
        }
        let (at, has_words) = (both.at, both.words().is_some());
        match stroke.key.as_str() {
            "escape" => self.leave_both(cx),
            "down" if has_words => self.go_to_change(at + 1, cx),
            "up" if has_words => self.go_to_change(at.saturating_sub(1), cx),
            "left" if has_words => self.take_side(Side::Current, cx),
            "right" if has_words => self.take_side(Side::Other, cx),
            _ => return false,
        }
        true
    }

    /// Goes on with the versions that are there now. What was chosen stays where both still say
    /// the same.
    fn compare_newest(&mut self, now: Compared, cx: &mut Context<Self>) {
        let before = self.both.as_mut().and_then(|both| {
            let picks = std::mem::take(&mut both.picks);
            match &both.sides {
                Sides::Words(words) => Some(Before {
                    comparison: words.clone(),
                    picks,
                }),
                // The older one wasn't even here.
                _ => both.before.take(),
            }
        });
        let chosen = self.both_revision();
        self.compared.insert(now.conflict.id, now.clone());
        self.open_both(now, before, cx);
        if let Some(both) = &mut self.both {
            both.chosen = chosen;
        }
    }

    fn save_both(&mut self, cx: &mut Context<Self>) {
        let Some(both) = &self.both else { return };
        let decision = both.words().map(|words| words.decision(&both.picks));
        let Some(Ok(decision)) = decision else { return };
        let compared = both.compared.clone();
        self.act(cx, |drive, now| drive.decide(&compared, decision, now));
    }

    // What is drawn.

    pub(super) fn drawn_both(&self, both: &Both, sheet: &Sheet, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let head = sheet.file().map_or(0, |file| file.revision);
        let moved = match both.compared.standing(head, sheet.conflicts()) {
            Standing::Moved(now) => Some(now),
            Standing::Same | Standing::Decided => None,
        };
        let is_moved = moved.is_some();
        let newer = moved.map(|now| {
            let again = self.button(
                "both.again",
                "Compare the newest ones",
                true,
                cx,
                move |this, cx| this.compare_newest(now.clone(), cx),
            );
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap_2()
                .child(kit::status(colors, self.id("both.moved"), MOVED, true))
                .child(again)
        });
        let names = [
            format!("Version {}, the current one", both.compared.head),
            format!("Version {}, the other one", both.compared.conflict.tip),
        ];
        let headings = names.iter().enumerate().map(|(at, name)| {
            let heading = kit::section(self.id(&format!("both.name.{at}")), name.clone());
            div().w(relative(0.5)).min_w_0().px_2().child(heading)
        });
        let halves = |halves: [AnyElement; 2]| {
            let half = |half| div().w(relative(0.5)).h_full().min_w_0().px_2().child(half);
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .children(halves.map(half))
                .into_any_element()
        };
        let body = match &both.sides {
            Sides::Loading => self.loading_both(both, sheet, cx),
            Sides::Apart => {
                kit::status(colors, self.id("both.apart"), APART, false).into_any_element()
            }
            Sides::Pictures(views) => halves([0, 1].map(|at| {
                let picture = self.files.read(cx).picture(views[at]);
                self.half_picture(at, picture, &names[at], cx)
            })),
            Sides::Pages(views) => halves([0, 1].map(|at| views[at].clone().into_any_element())),
            Sides::Words(words) => self.words_of_both(both, words, sheet, is_moved, cx),
        };
        div()
            .id(self.id("both"))
            .role(Role::Group)
            .aria_label("Both versions side by side")
            .track_focus(&both.focus)
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .children(newer)
            .child(div().flex().flex_none().children(headings))
            .child(body)
            .child(div().flex().flex_none().child(self.button(
                "both.back",
                "Back",
                true,
                cx,
                Self::leave_both,
            )))
            .into_any_element()
    }

    fn loading_both(&self, both: &Both, sheet: &Sheet, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let revisions = SIDES.map(|side| both.compared.revision(side));
        let problem = revisions.iter().find_map(|at| sheet.problem(*at));
        // After a broken connection nothing is on its way any more.
        let waits = revisions
            .into_iter()
            .chain([both.compared.base()])
            .all(|at| sheet.progress(at) != (0, None) || sheet.problem(at).is_some());
        if waits && problem.is_none() {
            return kit::status(
                colors,
                self.id("both.loads"),
                "Loading both versions…",
                false,
            )
            .into_any_element();
        }
        let online = self.files.read(cx).drive(cx).is_some_and(Drive::is_online);
        let words = problem.unwrap_or(NOT_LOADED).to_owned();
        let again = self.button("both.load", "Load them again", online, cx, |this, cx| {
            this.load_both(cx);
            cx.notify();
        });
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .child(kit::status(colors, self.id("both.loads"), words, true))
            .child(again)
            .into_any_element()
    }

    fn half_picture(
        &self,
        at: usize,
        picture: Option<&Picture>,
        name: &str,
        cx: &App,
    ) -> AnyElement {
        let id = self.id(&format!("both.picture.{at}"));
        let say = |words: &'static str, problem| {
            kit::status(self.host.colors(cx), id.clone(), words, problem).into_any_element()
        };
        match picture {
            Some(Picture::Here(picture)) => div()
                .id(id.clone())
                .role(Role::Image)
                .aria_label(format!("Picture, {name}"))
                .size_full()
                .child(
                    img(picture.clone())
                        .size_full()
                        .object_fit(ObjectFit::ScaleDown),
                )
                .into_any_element(),
            Some(Picture::Loading) => say("Loading…", false),
            Some(Picture::Failed) | None => say(NOT_LOADED, true),
        }
    }

    fn words_of_both(
        &self,
        both: &Both,
        words: &Rc<Comparison>,
        sheet: &Sheet,
        is_moved: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = self.host.colors(cx);
        if words.is_empty() {
            return kit::status(colors, self.id("both.same"), NO_CHANGES, false).into_any_element();
        }
        let list = uniform_list(
            self.id("both.rows"),
            words.rows().len(),
            cx.processor(|this, range, _, cx| this.rows_of_both(range, cx)),
        )
        .track_scroll(&both.rows);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_2()
            .child(
                list.flex_1()
                    .w_full()
                    .border_1()
                    .border_color(kit::color(colors.border)),
            )
            .child(self.change_of_both(both, words, cx))
            .child(self.end_of_both(both, words, sheet, is_moved, cx))
            .into_any_element()
    }

    /// The lines in view, each with that of the other version beside it.
    fn rows_of_both(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let cx = &*cx;
        let colors = self.host.colors(cx);
        let Some((both, words)) = self
            .both
            .as_ref()
            .and_then(|both| Some((both, both.words()?)))
        else {
            return vec![];
        };
        let row = |(at, row): (usize, &Row)| {
            let pick = row.change.and_then(|change| both.picks[change]);
            let half = |side: Side| {
                let line = match side {
                    Side::Current => row.current,
                    Side::Other => row.other,
                };
                let name = match side {
                    Side::Current => "current",
                    Side::Other => "other",
                };
                let id = self.id(&format!("both.{name}.{at}"));
                let taken = pick == Some(side);
                div()
                    .w(relative(0.5))
                    .min_w_0()
                    .flex()
                    .gap_2()
                    .px_2()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    // What is taken stands out by its weight too, not by its colour alone.
                    .when(row.change.is_some(), |x| x.bg(kit::color(colors.surface_2)))
                    .when(taken, |x| {
                        x.bg(kit::color(colors.highlight))
                            .text_color(kit::color(colors.ink))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                    })
                    .children(line.map(|line| {
                        let number = div().flex_none().w(kit::space(12));
                        number
                            .when(!taken, |x| x.text_color(kit::color(colors.text_muted)))
                            .child((line + 1).to_string())
                    }))
                    .children(line.map(|line| {
                        let words = words.line(side, line).to_owned();
                        kit::paragraph(id, words).truncate()
                    }))
            };
            let here = row.change == Some(both.at);
            let line = div()
                .id(self.id(&format!("both.row.{at}")))
                .flex()
                .w_full()
                .h(kit::space(6))
                .border_l_2()
                .border_color(kit::color(if here { colors.text } else { colors.chat }))
                .children(SIDES.map(half));
            match row.change {
                Some(change) => line
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.go_to_change(change, cx)))
                    .into_any_element(),
                None => line.into_any_element(),
            }
        };
        let end = range.end.min(words.rows().len());
        let rows = words.rows()[range.start.min(end)..end].iter();
        (range.start..end).zip(rows).map(row).collect()
    }

    /// All of the change that somebody is at, and the choice between its two sides.
    fn change_of_both(&self, both: &Both, words: &Comparison, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.host.colors(cx);
        let (at, pick) = (both.at, both.picks.get(both.at).copied().flatten());
        let who = match words.by(at) {
            By::Current => "Only the current version has changed this.",
            By::Other => "Only the other version has changed this.",
            By::Both => "Both versions have changed this. Choose one.",
            By::Unknown => "The versions differ here. Choose one.",
        };
        let short = format!(
            "Change {} of {}, {}. {who}",
            at + 1,
            words.len(),
            words.place(at)
        );
        let spoken = words.spoken(at, pick);
        // It is read out whenever another change or choice is there.
        let told = kit::status(colors, self.id("both.where"), short, false);
        let (current, other) = words.apart(at);
        let marked = HighlightStyle {
            color: Some(kit::color(colors.ink).into()),
            background_color: Some(kit::color(colors.highlight).into()),
            font_weight: Some(gpui::FontWeight::BOLD),
            ..HighlightStyle::default()
        };
        let half = |(side, apart): (Side, Range<usize>)| {
            let text = words.text(at, side);
            let marks = (!apart.is_empty()).then_some((apart, marked));
            let shown = match text.is_empty() {
                true => kit::muted(colors, "Nothing").into_any_element(),
                false => StyledText::new(text)
                    .with_highlights(marks)
                    .into_any_element(),
            };
            let (name, taken, takes) = match side {
                Side::Current => (
                    "both.take.current",
                    "Taken from the current one",
                    "Take the current one’s",
                ),
                Side::Other => (
                    "both.take.other",
                    "Taken from the other one",
                    "Take the other one’s",
                ),
            };
            let label = if pick == Some(side) { taken } else { takes };
            let take = self.button(name, label, true, cx, move |this, cx| {
                this.take_side(side, cx)
            });
            div()
                .w(relative(0.5))
                .min_w_0()
                .px_2()
                .flex()
                .flex_col()
                .items_start()
                .gap_2()
                .child(
                    div()
                        .id(self.id(&format!("{name}.text")))
                        .w_full()
                        .max_h(kit::space(32))
                        .overflow_y_scroll()
                        .child(shown),
                )
                .child(take)
        };
        let last = words.len() - 1;
        let step = |name: &str, label: &'static str, may: bool, to: usize| {
            self.button(name, label, may, cx, move |this, cx| {
                this.go_to_change(to, cx);
            })
        };
        let open = both.picks.iter().position(Option::is_none);
        div()
            .id(self.id("both.change"))
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .child(told.aria_label(spoken))
            .child(
                div()
                    .flex()
                    .children([(Side::Current, current), (Side::Other, other)].map(half)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(step(
                        "both.before",
                        "Previous change",
                        at > 0,
                        at.saturating_sub(1),
                    ))
                    .child(step("both.next", "Next change", at < last, at + 1))
                    .child(step(
                        "both.open",
                        "Next without a choice",
                        open.is_some(),
                        open.unwrap_or(at),
                    )),
            )
            .child(kit::note(colors, self.id("both.keys"), KEYS))
    }

    /// Whether it can be saved, and if not, what is missing.
    fn end_of_both(
        &self,
        both: &Both,
        words: &Comparison,
        sheet: &Sheet,
        is_moved: bool,
        cx: &Context<Self>,
    ) -> Div {
        let colors = self.host.colors(cx);
        let decision = words.decision(&both.picks);
        let open = both.picks.iter().filter(|pick| pick.is_none()).count();
        let (state, problem) = match &decision {
            Ok(Decision::Keep {
                side: Side::Current,
            }) => (
                "Everything is taken from the current one, so it stays as it is.".to_owned(),
                false,
            ),
            Ok(Decision::Keep { .. }) => (
                "Everything is taken from the other one, so it becomes the current one.".to_owned(),
                false,
            ),
            Ok(_) => (
                "Everything is chosen. Both versions stay in the history.".to_owned(),
                false,
            ),
            Err(Missing::Choice(_)) if open == 1 => ("One change has no choice yet.".into(), false),
            Err(Missing::Choice(_)) => (format!("{open} changes have no choice yet."), false),
            Err(Missing::Way(at, why)) => (
                format!(
                    "Change {}: {why} Choose the other side there, or keep one version as a whole.",
                    at + 1
                ),
                true,
            ),
        };
        let online = self.files.read(cx).drive(cx).is_some_and(Drive::is_online);
        let may = sheet.file().is_some_and(|file| file.can_edit);
        let ready = decision.is_ok() && online && may && !is_moved && self.acts.is_empty();
        let save = self.button(
            "both.save",
            "Save one version made of both",
            ready,
            cx,
            Self::save_both,
        );
        let only = words.has_more_than_words();
        let only = only.then(|| kit::note(colors, self.id("both.only"), WORDS_ONLY));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .items_start()
            .gap_2()
            .children(only)
            .child(kit::status(colors, self.id("both.state"), state, problem))
            .child(save)
    }
}
