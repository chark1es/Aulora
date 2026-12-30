//! Adapted from GPUI 0.3.0 examples/input.rs, Copyright 2022 - 2025 Zed Industries, Inc.
//! Apache-2.0, see GPUI-LICENSE-APACHE. Adds Aulora styling, accessibility,
//! caret scrolling and composer-specific key bindings.
mod editing;
mod history;
mod render;
mod shape;
#[cfg(test)]
mod tests;
mod visual;
mod words;
use super::SemanticId;
use gpui::accesskit::{self, TextPosition, TextSelection};
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};

use gpui::{
    App, AvailableSpace, Bounds, ClipboardEntry, ClipboardItem, Context, CursorStyle, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, FocusHandle, Focusable, Global,
    GlobalElementId, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, Point, ScrollEvent, ShapedLine, SharedString, Style,
    Subscription, TextStyle, UTF16Selection, UnderlineStyle, WeakEntity, Window, WindowId, actions,
    div, fill, point, prelude::*, px, relative, size,
};

use history::Kind;
use shape::Shaped;
use unicode_segmentation::*;
use visual::{Caret, Lines, VisualLine};

actions!(
    text_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        SelectAll,
        Home,
        End,
        SelectHome,
        SelectEnd,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        DeleteWordLeft,
        DeleteWordRight,
        DeleteToStart,
        Undo,
        Redo,
        ShowCharacterPalette,
        Paste,
        Cut,
        Copy,
        Up,
        Down,
        SelectUp,
        SelectDown,
        Top,
        Bottom,
        NewLine,
    ]
);

#[derive(Default)]
struct ImeReplay {
    index: usize,
    preedits: usize,
    commits: usize,
}

/// The field with the last word that an input method began.
struct Composing(WeakEntity<TextInput>);
impl Global for Composing {}

/// Whoever is choosing a word has chosen the one that stands there. Nobody types in two windows
/// at once, so there is at most one.
pub(super) fn end_word(cx: &mut App) {
    let field = cx.try_global::<Composing>().and_then(|it| it.0.upgrade());
    if let Some(field) = field.filter(|field| field.read(cx).marked_range.is_some()) {
        field.update(cx, TextInput::end_word);
    }
}

pub(super) struct TextInput {
    replay: Option<ImeReplay>,
    focus_handle: FocusHandle,
    pub(super) content: SharedString,
    pub(super) placeholder: SharedString,
    pub(super) label: Option<SharedString>,
    pub(super) id: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    /// The caret draws before the next grapheme, not after the previous one.
    /// See [`Caret`].
    leading: bool,
    pub(super) marked_range: Option<Range<usize>>,
    /// The text before an input method began its word. Until that is chosen, nobody else gets it.
    settled: SharedString,
    /// What the text became elsewhere since then.
    waiting: Option<SharedString>,
    /// How many lines show at most. A field of one never holds a line break, and
    /// scrolls to the side.
    pub(super) rows: usize,
    /// Enter begins a new line, as in a document. Elsewhere it is for what is around the
    /// field, such as sending.
    pub(super) enters: bool,
    /// Up and Down belong to a list beside the field for now.
    pub(super) lends_arrows: bool,
    /// Files in the clipboard are for what is around the field.
    pub(super) leaves_files: bool,
    /// Shows a dot for each character, and gives the text to nobody.
    hidden: bool,
    last_layout: Option<Shaped>,
    /// How it was drawn, for what comes between two frames.
    style: Option<TextStyle>,
    line_height: Pixels,
    viewport: Option<Bounds<Pixels>>,
    /// Where the first line begins on screen.
    text_x: Pixels,
    text_y: Pixels,
    /// The part of the lines that is above the view.
    scroll: Pixels,
    /// The next frame brings the caret into view.
    follow: bool,
    /// Where Up and Down want to go, also across a shorter line.
    column: Option<Pixels>,
    is_selecting: bool,
    /// Hears in this window when something else gets the keyboard.
    leaves: Option<(WindowId, Subscription)>,
    history: history::History,
    colors: Cell<super::Colors>,
}

impl TextInput {
    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        self.move_across(false, window, cx);
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        self.move_across(true, window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_across(false, window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_across(true, window, cx);
    }

    fn select_across(&mut self, right: bool, window: &Window, cx: &mut Context<Self>) {
        let lines = self.lines(window, cx);
        if self.select_step(&lines, right) {
            self.selection_changed(window, cx);
        }
    }

    /// Moves the end of the selection over one grapheme on screen. False at the
    /// end of the line.
    fn select_step(&mut self, line: &Lines, right: bool) -> bool {
        let caret = if self.selected_range.is_empty() {
            let (anchor, focus) = line.start_selection(self.caret(), right);
            if anchor == focus {
                return false;
            }
            self.selected_range = anchor.offset..anchor.offset;
            self.selection_reversed = false;
            focus
        } else {
            let Some(focus) = line.extend(&self.selected_range, self.selection_reversed, right)
            else {
                return false;
            };
            focus
        };
        self.extend_to(caret);
        true
    }

    /// The arrow keys follow the screen, whichever way the text reads.
    fn move_across(&mut self, right: bool, window: &Window, cx: &mut Context<Self>) {
        let line = self.lines(window, cx);
        let caret = if self.selected_range.is_empty() {
            line.step(self.caret(), right)
        } else {
            line.end(&self.selected_range, right)
        };
        self.move_to(caret, window, cx);
    }

    /// The order of the current text on screen. A key can arrive before an edit
    /// is painted, so shape the text again when the last layout is out of date.
    fn lines(&self, window: &Window, cx: &App) -> Rc<Lines> {
        if let Some(shaped) = self.last_layout.as_ref().filter(|it| it.fits(self)) {
            return shaped.visual();
        }
        let style = self.style.clone();
        let style = style.unwrap_or_else(|| window.text_style());
        let width = self.viewport.map(|viewport| viewport.size.width);
        Shaped::new(self, &style, width, window, cx).visual()
    }

    /// What stands on screen: the text, or a dot for each of its characters.
    fn shown(&self) -> SharedString {
        if self.hidden {
            shape::DOT
                .repeat(self.content.graphemes(true).count())
                .into()
        } else if self.rows == 1 && self.content.contains(BREAKS) {
            // As long as before, so that every place is still the same one.
            self.content.replace(BREAKS, " ").into()
        } else {
            self.content.clone()
        }
    }

    /// A text with the breaks that this field can hold. `None` if it is nothing
    /// but breaks, since a platform may deliver Return as text.
    fn accepted<'a>(&self, text: &'a str) -> Option<Cow<'a, str>> {
        if !text.contains(BREAKS) {
            return Some(text.into());
        }
        if text.trim_matches(BREAKS).is_empty() {
            return None;
        }
        Some(if self.rows > 1 {
            text.replace("\r\n", "\n").replace('\r', "\n").into()
        } else {
            text.replace(BREAKS, " ").into()
        })
    }

    fn up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        if self.lends_arrows {
            return cx.propagate();
        }
        self.move_line(false, false, window, cx);
    }
    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        if self.lends_arrows {
            return cx.propagate();
        }
        self.move_line(true, false, window, cx);
    }
    fn select_up(&mut self, _: &SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        self.move_line(false, true, window, cx);
    }
    fn select_down(&mut self, _: &SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        self.move_line(true, true, window, cx);
    }

    fn move_line(&mut self, down: bool, select: bool, window: &Window, cx: &mut Context<Self>) {
        let lines = self.lines(window, cx);
        let caret = self.caret();
        let x = self.column.unwrap_or_else(|| lines.x(caret));
        let next = lines.vertical(caret, down, x);
        if select {
            self.select_to(next, window, cx);
        } else {
            self.move_to(next, window, cx);
        }
        self.column = Some(x);
    }

    fn top(&mut self, _: &Top, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
    }
    fn bottom(&mut self, _: &Bottom, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), window, cx);
    }
    fn new_line(&mut self, _: &NewLine, window: &mut Window, cx: &mut Context<Self>) {
        self.replace(None, "\n", Kind::Whole, window, cx);
    }

    /// The start or the end of the caret's own line.
    fn edge(&self, end: bool, window: &Window, cx: &App) -> Caret {
        self.lines(window, cx).edge(self.caret(), end)
    }

    /// The words around an offset. Those of a password would say something
    /// about it, so it counts as one.
    fn words_around(&self, offset: usize) -> (usize, usize) {
        if self.hidden {
            return (0, self.content.len());
        }
        (
            words::before(&self.content, offset),
            words::after(&self.content, offset),
        )
    }

    pub(super) fn select_all(
        &mut self,
        _: &SelectAll,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx)
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.edge(false, window, cx), window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.edge(true, window, cx), window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        let previous = self.previous_boundary(self.cursor_offset());
        self.delete_to(previous, Kind::Key, window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.next_boundary(self.cursor_offset());
        self.delete_to(next, Kind::Key, window, cx);
    }

    fn select_home(&mut self, _: &SelectHome, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.edge(false, window, cx), window, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.edge(true, window, cx), window, cx);
    }

    fn word_left(&mut self, _: &WordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.word_across(false, window, cx), window, cx);
    }

    fn word_right(&mut self, _: &WordRight, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.word_across(true, window, cx), window, cx);
    }

    fn select_word_left(
        &mut self,
        _: &SelectWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_word(false, window, cx);
    }

    fn select_word_right(
        &mut self,
        _: &SelectWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_word(true, window, cx);
    }

    /// Goes on in the direction of the arrow key, as single steps do, until a
    /// word begins or ends there.
    fn word_across(&self, right: bool, window: &Window, cx: &App) -> Caret {
        let line = self.lines(window, cx);
        let mut caret = self.caret();
        let (before, after) = self.words_beside(&line, right);
        loop {
            let next = line.step(caret, right);
            if next == caret {
                return caret;
            }
            caret = next;
            if caret.offset == before || caret.offset == after {
                return caret;
            }
        }
    }

    /// The same for the selection, which grows by the same steps as with
    /// Shift and an arrow key alone.
    fn select_word(&mut self, right: bool, window: &Window, cx: &mut Context<Self>) {
        let line = self.lines(window, cx);
        let (before, after) = if self.selected_range.is_empty() {
            self.words_beside(&line, right)
        } else {
            self.words_around(self.cursor_offset())
        };
        while self.select_step(&line, right) {
            let at = self.cursor_offset();
            if at <= before || at >= after {
                break;
            }
        }
        self.selection_changed(window, cx);
    }

    /// Where the words begin and end around the text that an arrow key crosses
    /// first. Where the reading direction changes, that is not the text beside
    /// the caret's own offset.
    fn words_beside(&self, line: &Lines, right: bool) -> (usize, usize) {
        self.words_around(line.start_selection(self.caret(), right).0.offset)
    }

    fn delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.delete_to(
            self.words_around(self.cursor_offset()).0,
            Kind::Whole,
            window,
            cx,
        );
    }

    fn delete_word_right(
        &mut self,
        _: &DeleteWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.delete_to(
            self.words_around(self.cursor_offset()).1,
            Kind::Whole,
            window,
            cx,
        );
    }

    fn delete_to_start(&mut self, _: &DeleteToStart, window: &mut Window, cx: &mut Context<Self>) {
        let start = self.edge(false, window, cx).offset;
        self.delete_to(start, Kind::Whole, window, cx);
    }

    /// Deletes the selection, or else what is between the caret and `offset`.
    fn delete_to(
        &mut self,
        offset: usize,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.selected_range.is_empty() || self.marked_range.is_some() {
            return self.replace(None, "", Kind::Whole, window, cx);
        }
        let caret = self.cursor_offset();
        if caret == offset {
            window.play_system_bell();
            return;
        }
        let range = caret.min(offset)..caret.max(offset);
        self.replace(Some(range), "", kind, window, cx)
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        self.travel(history::History::undo, window, cx);
    }

    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        self.travel(history::History::redo, window, cx);
    }

    fn travel(
        &mut self,
        step: fn(&mut history::History, &str) -> Option<(String, usize)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The input method owns the text until the composition is over.
        if self.marked_range.is_some() {
            return;
        }
        let Some((text, caret)) = step(&mut self.history, &self.content) else {
            window.play_system_bell();
            return;
        };
        self.content = text.into();
        window.notify_text_input_changed(&self.focus_handle);
        self.move_to(caret, window, cx);
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_selecting = true;
        window.request_virtual_keyboard();

        if event.modifiers.shift {
            self.select_to(self.caret_at(event.position, window, cx), window, cx);
        } else {
            self.move_to(self.caret_at(event.position, window, cx), window, cx)
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            self.select_to(self.caret_at(event.position, window, cx), window, cx);
        }
    }

    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let item = cx.read_from_clipboard();
        let files = |entry: &ClipboardEntry| matches!(entry, ClipboardEntry::ExternalPaths(_));
        let has_files = item
            .as_ref()
            .is_some_and(|it| it.entries().iter().any(files));
        if self.leaves_files && has_files {
            return cx.propagate();
        }
        if let Some(text) = item.and_then(|item| item.text()) {
            // One space or break for each, also from Windows.
            let text = text.replace("\r\n", "\n");
            if let Some(text) = self.accepted(&text) {
                self.replace(None, &text, Kind::Whole, window, cx);
            }
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() && !self.hidden {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() && !self.hidden {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace(None, "", Kind::Whole, window, cx)
        }
    }

    /// Also ends the change that typing goes on with.
    fn selection_changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.history.pause();
        self.column = None;
        self.follow = true;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn move_to(&mut self, caret: impl Into<Caret>, window: &Window, cx: &mut Context<Self>) {
        let Caret { offset, leading } = caret.into();
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        self.leading = leading;
        self.selection_changed(window, cx);
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn caret(&self) -> Caret {
        Caret {
            offset: self.cursor_offset(),
            leading: self.leading,
        }
    }

    /// The place in the text as it is now. A press can come before an edit is
    /// painted, and the old line's offsets can lie inside a character.
    fn caret_at(&self, position: Point<Pixels>, window: &Window, cx: &App) -> Caret {
        if self.viewport.is_none() || self.content.is_empty() {
            return Caret::from(0);
        }
        let line = self.line_at(position.y);
        self.lines(window, cx).hit(line, position.x - self.text_x)
    }

    /// Which line is at this height on screen. There may be none.
    fn line_at(&self, y: Pixels) -> isize {
        let height = self.line_height.max(px(1.));
        ((y - self.text_y) / height).floor() as isize
    }

    /// Moves the lines without the caret. The next key brings it back into view.
    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let (Some(viewport), Some(shaped)) = (self.viewport, &self.last_layout) else {
            return;
        };
        let height = self.line_height * shaped.lines.len() as f32;
        let most = (height - viewport.size.height).max(px(0.));
        let moved = self.scroll - event.delta.pixel_delta(self.line_height).y;
        let moved = moved.clamp(px(0.), most);
        // At either end the conversation behind it scrolls on.
        if moved != self.scroll {
            self.scroll = moved;
            self.follow = false;
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn select_to(&mut self, caret: impl Into<Caret>, window: &Window, cx: &mut Context<Self>) {
        self.extend_to(caret.into());
        self.selection_changed(window, cx);
    }

    fn extend_to(&mut self, Caret { offset, leading }: Caret) {
        self.leading = leading;
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;

        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }

        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;

        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }

        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }

    pub(super) fn record_composition(&mut self, w: &Window, cx: &mut Context<Self>) {
        let Some(replay) = &mut self.replay else {
            return;
        };
        let corpus = include_str!("../fixtures/ime.txt");
        let Some(expected) = corpus.lines().nth(replay.index) else {
            return;
        };
        let ok = self.marked_range.is_none()
            && replay.preedits > 0
            && replay.commits == 1
            && self.content.as_ref() == expected;
        replay.index += 1;
        println!(
            "{}\t{}\t{}\t{}\t{}\t{ok}",
            replay.index,
            expected,
            self.content.escape_debug(),
            replay.preedits,
            replay.commits
        );
        replay.preedits = 0;
        replay.commits = 0;
        self.reset(w, cx);
    }

    pub(super) fn reset(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.content = "".into();
        self.selected_range = 0..0;
        self.selection_reversed = false;
        self.leading = false;
        self.marked_range = None;
        self.last_layout = None;
        self.viewport = None;
        self.scroll = px(0.);
        self.column = None;
        self.is_selecting = false;
        self.history = Default::default();
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// Keep the destination in the accessible name without repeating the heading
/// inside the visible composer.
pub(super) fn composer(cx: &mut App, label: impl Into<SharedString>) -> Entity<TextInput> {
    let field = field(cx, "composer", "Message");
    field.update(cx, |input, _| {
        input.label = Some(label.into());
        input.rows = COMPOSER_ROWS;
    });
    field
}

const BREAKS: [char; 2] = ['\r', '\n'];

/// How far a composer grows before it scrolls.
const COMPOSER_ROWS: usize = 8;

pub(super) fn field(
    cx: &mut App,
    id: &'static str,
    placeholder: &'static str,
) -> Entity<TextInput> {
    let field = cx.new(|cx| TextInput {
        // Initialize the local IME fixture.
        // nosemgrep: rust.lang.security.args.args
        replay: std::env::args()
            .any(|s| s == "--ime-replay")
            .then(ImeReplay::default),
        focus_handle: cx.focus_handle().tab_stop(true),
        content: "".into(),
        placeholder: placeholder.into(),
        id: id.into(),
        label: None,
        selected_range: 0..0,
        selection_reversed: false,
        leading: false,
        marked_range: None,
        settled: "".into(),
        waiting: None,
        rows: 1,
        enters: false,
        lends_arrows: false,
        leaves_files: false,
        hidden: false,
        last_layout: None,
        style: None,
        line_height: px(0.),
        viewport: None,
        text_x: px(0.),
        text_y: px(0.),
        scroll: px(0.),
        follow: true,
        column: None,
        is_selecting: false,
        leaves: None,
        history: Default::default(),
        colors: Cell::new(aulora_tokens::Scheme::Dark.palette()),
    });
    #[cfg(feature = "fixtures")]
    super::fixtures::made(&field);
    field
}

/// The field, to draw with `colors`. A field is its own view, so its parent
/// passes the palette on every frame and a field made later follows it too.
pub(super) fn themed(
    field: &Entity<TextInput>,
    colors: super::Colors,
    cx: &App,
) -> Entity<TextInput> {
    field.read(cx).colors.set(colors);
    field.clone()
}

pub(super) fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, Some("TextInput")),
        KeyBinding::new("delete", Delete, Some("TextInput")),
        KeyBinding::new("left", Left, Some("TextInput")),
        KeyBinding::new("right", Right, Some("TextInput")),
        KeyBinding::new("shift-left", SelectLeft, Some("TextInput")),
        KeyBinding::new("shift-right", SelectRight, Some("TextInput")),
        KeyBinding::new("home", Home, Some("TextInput")),
        KeyBinding::new("end", End, Some("TextInput")),
        KeyBinding::new("shift-home", SelectHome, Some("TextInput")),
        KeyBinding::new("shift-end", SelectEnd, Some("TextInput")),
        KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, Some("TextInput")),
        KeyBinding::new("cmd-a", SelectAll, Some("TextInput")),
        KeyBinding::new("cmd-v", Paste, Some("TextInput")),
        KeyBinding::new("cmd-c", Copy, Some("TextInput")),
        KeyBinding::new("cmd-x", Cut, Some("TextInput")),
        KeyBinding::new("ctrl-a", SelectAll, Some("TextInput")),
        KeyBinding::new("ctrl-v", Paste, Some("TextInput")),
        KeyBinding::new("ctrl-c", Copy, Some("TextInput")),
        KeyBinding::new("ctrl-x", Cut, Some("TextInput")),
        // Only where there can be more than one line. Elsewhere these keys
        // belong to the list or the menu beside the field.
        KeyBinding::new("up", Up, Some("TextArea")),
        KeyBinding::new("down", Down, Some("TextArea")),
        KeyBinding::new("shift-up", SelectUp, Some("TextArea")),
        KeyBinding::new("shift-down", SelectDown, Some("TextArea")),
        KeyBinding::new("shift-enter", NewLine, Some("TextArea")),
        KeyBinding::new("enter", NewLine, Some("TextPage")),
    ]);
    // Alt with an arrow is Back and Forward outside macOS.
    if cfg!(target_os = "macos") {
        cx.bind_keys([
            KeyBinding::new("alt-left", WordLeft, Some("TextInput")),
            KeyBinding::new("alt-right", WordRight, Some("TextInput")),
            KeyBinding::new("alt-shift-left", SelectWordLeft, Some("TextInput")),
            KeyBinding::new("alt-shift-right", SelectWordRight, Some("TextInput")),
            KeyBinding::new("alt-backspace", DeleteWordLeft, Some("TextInput")),
            KeyBinding::new("alt-delete", DeleteWordRight, Some("TextInput")),
            KeyBinding::new("cmd-left", Home, Some("TextInput")),
            KeyBinding::new("cmd-right", End, Some("TextInput")),
            KeyBinding::new("shift-cmd-left", SelectHome, Some("TextInput")),
            KeyBinding::new("shift-cmd-right", SelectEnd, Some("TextInput")),
            KeyBinding::new("cmd-backspace", DeleteToStart, Some("TextInput")),
            KeyBinding::new("cmd-up", Top, Some("TextArea")),
            KeyBinding::new("cmd-down", Bottom, Some("TextArea")),
            KeyBinding::new("cmd-z", Undo, Some("TextInput")),
            KeyBinding::new("shift-cmd-z", Redo, Some("TextInput")),
        ]);
    } else {
        cx.bind_keys([
            KeyBinding::new("ctrl-left", WordLeft, Some("TextInput")),
            KeyBinding::new("ctrl-right", WordRight, Some("TextInput")),
            KeyBinding::new("ctrl-shift-left", SelectWordLeft, Some("TextInput")),
            KeyBinding::new("ctrl-shift-right", SelectWordRight, Some("TextInput")),
            KeyBinding::new("ctrl-backspace", DeleteWordLeft, Some("TextInput")),
            KeyBinding::new("ctrl-delete", DeleteWordRight, Some("TextInput")),
            KeyBinding::new("ctrl-z", Undo, Some("TextInput")),
            KeyBinding::new("ctrl-home", Top, Some("TextArea")),
            KeyBinding::new("ctrl-end", Bottom, Some("TextArea")),
            KeyBinding::new("ctrl-shift-z", Redo, Some("TextInput")),
            KeyBinding::new("ctrl-y", Redo, Some("TextInput")),
        ]);
    }
}

impl TextInput {
    /// Takes text that changed elsewhere, and leaves the lines where they are. `chosen` is what
    /// is selected in it then, or where the caret is. Undo forgets what was typed before: it
    /// would bring back what somebody else has changed since.
    pub(super) fn take_over(
        &mut self,
        value: SharedString,
        chosen: Range<usize>,
        cx: &mut Context<Self>,
    ) {
        if self.content == value || self.marked_range.is_some() {
            return;
        }
        let reversed = self.selection_reversed;
        // Most paragraphs are the same, and don't have to be shaped again.
        let layout = self.last_layout.take();
        self.rejoin(value, 0, cx);
        self.last_layout = layout;
        self.selected_range = self.part(chosen);
        self.selection_reversed = reversed && !self.selected_range.is_empty();
        self.follow = false;
    }

    /// Takes text that was joined with a change from elsewhere, and leaves the
    /// caret after what was typed here.
    pub(super) fn rejoin(&mut self, value: SharedString, caret: usize, cx: &mut Context<Self>) {
        self.restore(value, cx);
        self.selected_range = caret..caret;
        cx.notify();
    }

    /// The text without a word that somebody is still choosing. If it has changed elsewhere since that
    /// began, it is that: whoever compares it with what they gave must not take the old one for new.
    pub(super) fn settled(&self) -> &SharedString {
        if self.marked_range.is_some() {
            self.waiting.as_ref().unwrap_or(&self.settled)
        } else {
            &self.content
        }
    }

    /// Takes what the text became elsewhere, once the word that is being composed is chosen.
    pub(super) fn wait_with(&mut self, value: SharedString) {
        self.waiting = Some(value);
    }

    /// The word is chosen, or gone. What changed elsewhere meanwhile comes in beside it.
    fn catch_up(&mut self, cx: &mut Context<Self>) {
        if let Some(theirs) = self.waiting.take() {
            let (text, caret) = super::drafts::merge(&self.settled, &self.content, &theirs);
            self.rejoin(text.into(), caret, cx);
        }
    }

    /// Takes the word as it stands there, without asking the input method.
    pub(super) fn end_word(&mut self, cx: &mut Context<Self>) {
        if self.marked_range.take().is_some() {
            self.history.composed(&self.content);
            self.catch_up(cx);
            cx.notify();
        }
    }

    pub(super) fn only_caret(&self) -> Option<usize> {
        let alone = self.selected_range.is_empty() && self.marked_range.is_none();
        alone.then(|| self.cursor_offset())
    }

    /// Replaces a part of the text as one change. A part that isn't there any more stays.
    pub(super) fn put(
        &mut self,
        range: Range<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let there = self.content.get(range.clone()).is_some();
        if there
            && self.marked_range.is_none()
            && let Some(text) = self.accepted(text)
        {
            self.replace(Some(range), &text, Kind::Whole, window, cx);
        }
    }

    /// What is selected, or an empty part where the caret is. Nothing while an input method
    /// is composing.
    pub(super) fn chosen(&self) -> Option<Range<usize>> {
        let composing = self.marked_range.is_some();
        (!composing).then(|| self.selected_range.clone())
    }

    /// The nearest part of the text that there is, without half of a character.
    pub(super) fn part(&self, part: Range<usize>) -> Range<usize> {
        let whole = |at: usize| self.content.floor_char_boundary(at);
        whole(part.start)..whole(part.end.max(part.start))
    }

    pub(super) fn choose(&mut self, part: Range<usize>, window: &Window, cx: &mut Context<Self>) {
        let part = self.part(part);
        self.move_to(part.start, window, cx);
        if !part.is_empty() {
            self.select_to(part.end, window, cx);
        }
    }

    pub(super) fn is_hidden(&self) -> bool {
        self.hidden
    }

    /// Shows dots instead of the text, or the text again.
    pub(super) fn hide(&mut self, hidden: bool, cx: &mut Context<Self>) {
        self.hidden = hidden;
        // It would keep what was typed, and Undo would show how it came about.
        self.history = Default::default();
        cx.notify();
    }

    /// The text stays exactly as it is given, also in a field of one line, which only shows a
    /// break as a space. Whoever opens something and changes nothing gives it back unchanged.
    pub(super) fn restore(&mut self, value: SharedString, cx: &mut Context<Self>) {
        if self.content == value || self.marked_range.is_some() {
            return;
        }
        self.content = value;
        let end = self.content.len();
        self.selected_range = end..end;
        self.selection_reversed = false;
        self.leading = false;
        self.last_layout = None;
        self.follow = true;
        // These changes belong to the text that is gone.
        self.history = Default::default();
        cx.notify()
    }
}
