//! Adapted from GPUI 0.3.0 examples/input.rs, Copyright 2022 - 2025 Zed Industries, Inc.
//! Apache-2.0, see GPUI-LICENSE-APACHE. Adds Aulora styling, accessibility,
//! caret scrolling and composer-specific key bindings.
mod editing;
mod history;
mod render;
#[cfg(test)]
mod tests;
mod visual;
mod words;
use super::SemanticId;
use gpui::accesskit::{self, TextPosition, TextSelection};
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, GlobalElementId, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, ShapedLine,
    SharedString, Style, TextRun, UTF16Selection, UnderlineStyle, Window, actions, div, fill,
    point, prelude::*, px, relative, size,
};

use history::Kind;
use unicode_segmentation::*;
use visual::{Caret, VisualLine};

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
    ]
);

#[derive(Default)]
struct ImeReplay {
    index: usize,
    preedits: usize,
    commits: usize,
}

pub(super) struct TextInput {
    replay: Option<ImeReplay>,
    focus_handle: FocusHandle,
    pub(super) content: SharedString,
    pub(super) placeholder: SharedString,
    label: Option<SharedString>,
    pub(super) id: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    /// The caret draws before the next grapheme, not after the previous one.
    /// See [`Caret`].
    leading: bool,
    pub(super) marked_range: Option<Range<usize>>,
    last_layout: Option<ShapedLine>,
    viewport: Option<Bounds<Pixels>>,
    text_x: Pixels,
    is_selecting: bool,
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
        let line = self.visual_line(window);
        if self.select_step(&line, right) {
            self.selection_changed(window, cx);
        }
    }

    /// Moves the end of the selection over one grapheme on screen. False at the
    /// end of the line.
    fn select_step(&mut self, line: &VisualLine, right: bool) -> bool {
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
        let line = self.visual_line(window);
        let caret = if self.selected_range.is_empty() {
            line.step(self.caret(), right)
        } else {
            line.end(&self.selected_range, right)
        };
        self.move_to(caret, window, cx);
    }

    /// The order of the current text on screen. A key can arrive before an edit
    /// is painted, so shape the text again when the last layout is out of date.
    fn visual_line(&self, window: &Window) -> VisualLine {
        if self.content.is_empty() {
            return VisualLine::default();
        }
        match &self.last_layout {
            Some(line) if line.text == self.content => VisualLine::new(line),
            _ => VisualLine::new(&render::shape(self, window)),
        }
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
        self.move_to(0, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), window, cx);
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
        self.select_to(0, window, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.content.len(), window, cx);
    }

    fn word_left(&mut self, _: &WordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.word_across(false, window), window, cx);
    }

    fn word_right(&mut self, _: &WordRight, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.word_across(true, window), window, cx);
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
    fn word_across(&self, right: bool, window: &Window) -> Caret {
        let line = self.visual_line(window);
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
        let line = self.visual_line(window);
        let (before, after) = if self.selected_range.is_empty() {
            self.words_beside(&line, right)
        } else {
            let from = self.cursor_offset();
            (
                words::before(&self.content, from),
                words::after(&self.content, from),
            )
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
    fn words_beside(&self, line: &VisualLine, right: bool) -> (usize, usize) {
        let from = line.start_selection(self.caret(), right).0.offset;
        (
            words::before(&self.content, from),
            words::after(&self.content, from),
        )
    }

    fn delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.delete_to(
            words::before(&self.content, self.cursor_offset()),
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
            words::after(&self.content, self.cursor_offset()),
            Kind::Whole,
            window,
            cx,
        );
    }

    fn delete_to_start(&mut self, _: &DeleteToStart, window: &mut Window, cx: &mut Context<Self>) {
        self.delete_to(0, Kind::Whole, window, cx);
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
            self.select_to(self.caret_at(event.position, window), window, cx);
        } else {
            self.move_to(self.caret_at(event.position, window), window, cx)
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
            self.select_to(self.caret_at(event.position, window), window, cx);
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
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let text = text.replace("\r\n", " ").replace(['\r', '\n'], " ");
            self.replace(None, &text, Kind::Whole, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace(None, "", Kind::Whole, window, cx)
        }
    }

    /// Also ends the change that typing goes on with.
    fn selection_changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.history.pause();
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
    fn caret_at(&self, position: Point<Pixels>, window: &Window) -> Caret {
        let Some(bounds) = self.viewport.filter(|_| !self.content.is_empty()) else {
            return Caret::from(0);
        };
        if position.y < bounds.top() {
            return Caret::from(0);
        }
        if position.y > bounds.bottom() {
            return self.content.len().into();
        }
        self.visual_line(window).hit(position.x - self.text_x)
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
    field.update(cx, |input, _| input.label = Some(label.into()));
    field
}

pub(super) fn field(
    cx: &mut App,
    id: &'static str,
    placeholder: &'static str,
) -> Entity<TextInput> {
    cx.new(|cx| TextInput {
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
        last_layout: None,
        viewport: None,
        text_x: px(0.),
        is_selecting: false,
        history: Default::default(),
        colors: Cell::new(aulora_tokens::Scheme::Dark.palette()),
    })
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
            KeyBinding::new("ctrl-shift-z", Redo, Some("TextInput")),
            KeyBinding::new("ctrl-y", Redo, Some("TextInput")),
        ]);
    }
}

impl TextInput {
    /// Takes text that was joined with a change from elsewhere, and leaves the
    /// caret after what was typed here.
    pub(super) fn rejoin(&mut self, value: SharedString, caret: usize, cx: &mut Context<Self>) {
        self.restore(value, cx);
        self.selected_range = caret..caret;
        cx.notify();
    }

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
        // These changes belong to the text that is gone.
        self.history = Default::default();
        cx.notify()
    }
}
