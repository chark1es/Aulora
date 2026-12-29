//! The offline field trip note. Every row is its own control: the checkbox
//! packs an item and the text opens in place for editing. Edits reach the
//! shared note as they are typed, so leaving a field never loses one.
use super::*;
use aulora_notes::{Entry, EntryId, Notes, Section};
use std::cell::{Cell, RefCell};

mod editing;
#[cfg(test)]
mod tests;

const SESSION: &str = "Offline · This session only";

struct Words {
    id: &'static str,
    title: &'static str,
    add: &'static str,
    edit: &'static str,
    added: &'static str,
}
const fn words(section: Section) -> Words {
    match section {
        Section::Itinerary => Words {
            id: "itinerary",
            title: "Itinerary",
            add: "Add to itinerary",
            edit: "Edit itinerary entry",
            added: "Added to itinerary",
        },
        Section::Packing => Words {
            id: "packing",
            title: "Packing list",
            add: "Add to packing list",
            edit: "Edit packing item",
            added: "Added to packing list",
        },
    }
}

/// The entry in the edit field.
struct Edit {
    server: usize,
    entry: EntryId,
    /// What Escape puts back.
    before: SharedString,
    /// The field's text when it last matched the note. The field also notifies
    /// when only its caret moves.
    seen: SharedString,
}

#[derive(Clone)]
struct Handles {
    packed: FocusHandle,
    text: FocusHandle,
}

/// One tab's place in the note. The note itself is shared.
pub(super) struct View {
    scroll: ScrollHandle,
    adds: [Entity<input::TextInput>; Section::ALL.len()],
    field: Entity<input::TextInput>,
    remove: FocusHandle,
    editing: Option<Edit>,
    /// Whether the edit field is on screen. A popup takes focus from the field
    /// and gives it back, so the field stays open behind one.
    open: Cell<bool>,
    /// Kept for removed entries too, to notice focus left on one of them.
    handles: RefCell<HashMap<EntryId, Handles>>,
    /// Focus in the last frame. A row scrolls into view only when this changes,
    /// so it never fights the wheel.
    focused: RefCell<Option<FocusHandle>>,
    result: Cell<Option<EntryId>>,
    _subscriptions: [Subscription; 3],
}

impl View {
    pub(super) fn new(tab: Tab, cx: &mut Context<Shell>) -> Self {
        let adds = Section::ALL.map(|section| {
            let words = words(section);
            let field = input::field(cx, words.id, words.add);
            field.update(cx, |f, _| f.id = note_id(tab, format!("{}.add", words.id)));
            field
        });
        let field = input::field(cx, "edit", "");
        field.update(cx, |f, _| f.id = note_id(tab, "edit"));
        let subscriptions = [
            // The Add button follows the draft.
            cx.observe(&adds[0], |_, _, cx| cx.notify()),
            cx.observe(&adds[1], |_, _, cx| cx.notify()),
            cx.observe(&field, move |shell, _, cx| shell.sync_note(tab, cx)),
        ];
        Self {
            scroll: ScrollHandle::new(),
            adds,
            field,
            remove: cx.focus_handle().tab_stop(true),
            editing: None,
            open: Cell::new(false),
            handles: RefCell::default(),
            focused: RefCell::default(),
            result: Cell::default(),
            _subscriptions: subscriptions,
        }
    }

    /// Every text field in this view.
    pub(super) fn fields(&self) -> [&Entity<input::TextInput>; 3] {
        [&self.adds[0], &self.adds[1], &self.field]
    }

    pub(super) fn reveal_entry(&self, id: EntryId, w: &mut Window, cx: &mut Context<Shell>) {
        self.focused.take();
        self.result.set(Some(id));
        w.focus(&self.handles(id, cx).text, cx);
        cx.notify();
    }

    fn add_field(&self, section: Section) -> &Entity<input::TextInput> {
        &self.adds[section as usize]
    }

    fn handles(&self, entry: EntryId, cx: &App) -> Handles {
        self.handles
            .borrow_mut()
            .entry(entry)
            .or_insert_with(|| Handles {
                packed: cx.focus_handle().tab_stop(true),
                text: cx.focus_handle().tab_stop(true),
            })
            .clone()
    }

    /// The entry whose text is being edited in this frame.
    fn open_entry(&self, popup: bool, notes: &Notes, w: &Window, cx: &App) -> Option<EntryId> {
        if self.remove.is_focused(w) || self.field.focus_handle(cx).is_focused(w) {
            self.open.set(true);
        } else if !popup {
            self.open.set(false);
        }
        let edit = self.editing.as_ref().filter(|_| self.open.get())?;
        notes.get(edit.entry).map(Entry::id)
    }

    /// Whether `focused` belongs to a control this frame doesn't draw. Another
    /// window can remove the entry someone is on here.
    fn stranded(
        &self,
        focused: &FocusHandle,
        open: Option<EntryId>,
        notes: &Notes,
        cx: &App,
    ) -> bool {
        let editor = self.remove == *focused || self.field.focus_handle(cx) == *focused;
        (editor && open.is_none())
            || self.handles.borrow().iter().any(|(id, handles)| {
                (handles.text == *focused || handles.packed == *focused) && notes.get(*id).is_none()
            })
    }

    fn focus_moved(&self, focused: Option<&FocusHandle>) -> bool {
        let mut last = self.focused.borrow_mut();
        let moved = last.as_ref() != focused;
        *last = focused.cloned();
        moved
    }

    /// Scrolls the row it is in into view. GPUI doesn't follow focus.
    fn reveal(&self) -> Canvas<()> {
        let scroll = self.scroll.clone();
        canvas(
            move |block, w, cx| {
                let view = scroll.bounds();
                let mut offset = scroll.offset();
                if block.top() < view.top() {
                    offset.y += view.top() - block.top() + s(2);
                } else if block.bottom() > view.bottom() {
                    offset.y -= block.bottom() - view.bottom() + s(2);
                } else {
                    return;
                }
                offset.y = offset.y.clamp(-scroll.max_offset().y, px(0.));
                scroll.set_offset(offset);
                // This frame already placed the page at the old offset.
                w.defer(cx, |w, _| w.refresh());
            },
            |_, _, _, _| (),
        )
        .absolute()
        .inset_0()
    }
}

fn note_id(tab: Tab, name: impl std::fmt::Display) -> SharedString {
    format!("notes.{}.{name}", tab.0).into()
}
fn entry_id(tab: Tab, entry: EntryId, name: &str) -> SharedString {
    note_id(tab, format!("{}.{name}", entry.0))
}
/// The composer's focus frame, for a field that has no border at rest.
fn field_frame(colors: Colors, field: Control) -> Control {
    field
        .bg(c(colors.surface_2))
        .border_color(c(colors.focus))
        .shadow(vec![
            BoxShadow::new(px(0.), px(0.), c(colors.focus).into()).spread_radius(px(1.)),
        ])
}
/// Moves focus off a control that is no longer drawn, unless it has already
/// gone somewhere else.
fn rescue(lost: FocusHandle, target: FocusHandle) -> Canvas<()> {
    canvas(
        move |_, w, cx| {
            w.defer(cx, move |w, cx| {
                if lost.is_focused(w) {
                    w.focus(&target, cx)
                }
            })
        },
        |_, _, _, _| (),
    )
    .absolute()
    .size(px(1.))
}

/// What every row needs to draw itself.
#[derive(Clone, Copy)]
struct Frame {
    tab: Tab,
    colors: Colors,
    open: Option<EntryId>,
    moved: bool,
}

impl Shell {
    fn note_checkbox(
        &self,
        frame: Frame,
        entry: &Entry,
        packed: bool,
        cx: &Context<Self>,
    ) -> Control {
        let Frame { tab, colors, .. } = frame;
        let id = entry.id();
        let handles = self.views.notes[&tab].handles(id, cx);
        control(colors, "packed", entry.text().to_owned())
            .stable(entry_id(tab, id, "packed"))
            .role(Role::CheckBox)
            .aria_toggled(if packed {
                Toggled::True
            } else {
                Toggled::False
            })
            .track_focus(&handles.packed)
            .size(s(7))
            .mt(px(1.))
            .hover(|x| x.bg(c(colors.surface_3)))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_note(id, cx)))
            .child(
                row()
                    .size(s(4))
                    .justify_center()
                    .rounded(s(1))
                    .border_1()
                    .border_color(c(colors.control))
                    .when(packed, |x| {
                        x.bg(c(colors.accent)).border_color(c(colors.accent)).child(
                            icon(colors, "check")
                                .size(s(3))
                                .text_color(c(colors.on_accent)),
                        )
                    }),
            )
    }

    fn note_text(&self, frame: Frame, entry: &Entry, cx: &Context<Self>) -> Control {
        let Frame { tab, colors, .. } = frame;
        let id = entry.id();
        let text = entry.text().to_owned();
        let handles = self.views.notes[&tab].handles(id, cx);
        control(colors, "text", format!("Edit {text}"))
            .stable(entry_id(tab, id, "text"))
            .track_focus(&handles.text)
            .flex_1()
            .min_w_0()
            .justify_start()
            .px_2()
            .py_1()
            .cursor_text()
            .hover(|x| x.bg(c(colors.surface_3)))
            .when(entry.packed() == Some(true), |x| {
                x.text_color(c(colors.text_muted)).line_through()
            })
            .on_click(cx.listener(move |this, _, w, cx| this.edit_note(tab, id, w, cx)))
            .child(div().flex_1().min_w_0().child(text))
    }

    /// The field covers the text it replaces. That text still sets the height,
    /// so opening or leaving a wrapped entry never moves the rows below.
    fn note_editor(&self, frame: Frame, entry: &Entry, cx: &Context<Self>) -> Control {
        let Frame { tab, colors, .. } = frame;
        let view = &self.views.notes[&tab];
        let slot = div()
            .id("editor")
            .relative()
            .flex_1()
            .min_w_0()
            .px_2()
            .py_1()
            .rounded(s(1))
            .border_1();
        field_frame(colors, slot)
            .child(div().invisible().child(entry.text().to_owned()))
            .child(
                row().absolute().inset_0().px_2().child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(input::themed(&view.field, colors, cx)),
                ),
            )
    }

    fn note_row(&self, frame: Frame, entry: &Entry, w: &Window, cx: &Context<Self>) -> Control {
        let Frame {
            tab,
            colors,
            open,
            moved,
        } = frame;
        let id = entry.id();
        let view = &self.views.notes[&tab];
        let handles = view.handles(id, cx);
        let editing = open == Some(id);
        // A press on a clipped row must not scroll it away before the release.
        let result = view.result.get() == Some(id) && handles.text.is_focused(w);
        let focused = editing
            || result
            || w.last_input_was_keyboard()
                && (handles.text.is_focused(w) || handles.packed.is_focused(w));
        let line = row()
            .id(entry_id(tab, id, "row"))
            .stable(entry_id(tab, id, "row"))
            .role(Role::ListItem)
            .aria_label(entry.text().to_owned())
            .relative()
            .items_start()
            .when_some(entry.packed(), |x, packed| {
                x.child(self.note_checkbox(frame, entry, packed, cx))
            });
        let line = if editing {
            line.on_key_down(cx.listener(move |this, e, w, cx| this.note_key(tab, e, w, cx)))
                .child(self.note_editor(frame, entry, cx))
                .child(
                    muted_button(colors, "Remove", "x")
                        .stable(note_id(tab, "remove"))
                        .aria_label(format!("Remove {}", entry.text()))
                        .track_focus(&view.remove)
                        .mt(px(1.))
                        .on_click(
                            cx.listener(move |this, _, w, cx| this.remove_note(tab, id, w, cx)),
                        ),
                )
        } else {
            // Remove's place, so the text wraps alike while it is edited.
            line.child(self.note_text(frame, entry, cx))
                .child(div().w(s(7)).flex_none())
        };
        line.when(result, |x| x.bg(c(colors.surface_2)).rounded(s(1)))
            .when(moved && focused, |x| x.child(view.reveal()))
    }

    fn note_add(&self, frame: Frame, section: Section, w: &Window, cx: &Context<Self>) -> Control {
        let Frame {
            tab, colors, moved, ..
        } = frame;
        let words = words(section);
        let view = &self.views.notes[&tab];
        let field = view.add_field(section);
        let handle = field.focus_handle(cx);
        let focused = handle.is_focused(w);
        let line = row()
            .id("add")
            .relative()
            .h(s(8))
            .pr_1()
            .rounded(s(1))
            .border_1()
            .border_color(transparent_black())
            .cursor_text();
        let line = if focused {
            field_frame(colors, line)
        } else {
            line.hover(|x| x.bg(c(colors.surface_3)))
        };
        // Mouse only: the field in it takes the keyboard itself.
        line.on_mouse_down(MouseButton::Left, move |_, w, cx| {
            w.focus(&handle, cx);
            w.prevent_default();
        })
        .on_key_down(cx.listener(move |this, e: &KeyDownEvent, w, cx| {
            // Enter on the Add button is that button's.
            let field = this.views.notes[&tab].add_field(section);
            if e.keystroke.key == "enter"
                && e.keystroke.modifiers == Modifiers::default()
                && field.focus_handle(cx).is_focused(w)
                && field.read(cx).marked_range.is_none()
            {
                this.add_note(tab, section, w, cx);
                cx.stop_propagation();
            }
        }))
        .child(
            row()
                .w(s(7))
                .flex_none()
                .justify_center()
                .child(icon(colors, "plus").text_color(c(colors.text_muted))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(input::themed(field, colors, cx)),
        )
        .when(!field.read(cx).content.trim().is_empty(), |x| {
            x.child(
                control(colors, "Add", words.add)
                    .stable(note_id(tab, format!("{}.commit", words.id)))
                    .h(s(6))
                    .px_2()
                    .text_color(c(colors.accent_text))
                    .font_weight(weight(Weight::Semibold))
                    .hover(|x| x.bg(c(colors.surface_3)))
                    .on_click(cx.listener(move |this, _, w, cx| this.add_note(tab, section, w, cx)))
                    .child("Add"),
            )
        })
        .when(moved && focused, |x| x.child(view.reveal()))
    }

    fn note_section(
        &self,
        frame: Frame,
        section: Section,
        w: &Window,
        cx: &Context<Self>,
    ) -> Control {
        let words = words(section);
        let entries = self.notes.read(cx)[self.server].entries(section);
        col()
            .id(words.id)
            .child(
                heading(words.title)
                    .id("heading")
                    .stable(note_id(frame.tab, words.id))
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(words.title)
                    .px_2()
                    .mb_1(),
            )
            .when(!entries.is_empty(), |x| {
                x.child(
                    col()
                        .id("entries")
                        .stable(note_id(frame.tab, format!("{}.list", words.id)))
                        .role(Role::List)
                        .aria_label(words.title)
                        .children(
                            entries
                                .iter()
                                .map(|entry| self.note_row(frame, entry, w, cx)),
                        ),
                )
            })
            .child(self.note_add(frame, section, w, cx))
    }

    pub(super) fn notes(&self, tab: Tab, width: f32, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.colors();
        let view = &self.views.notes[&tab];
        let notes = &self.notes.read(cx)[self.server];
        let page = &self.views.previews[&tab];
        let focused = w.focused(cx);
        if let Some(id) = view.result.get()
            && !view.handles(id, cx).text.is_focused(w)
        {
            view.result.set(None);
        }
        let open = view.open_entry(self.popup.is_some(), notes, w, cx);
        let frame = Frame {
            tab,
            colors,
            open,
            moved: view.focus_moved(focused.as_ref()),
        };
        let lost = focused.filter(|focused| view.stranded(focused, open, notes, cx));
        col().flex_1().min_w_0().min_h_0().bg(c(colors.chat)).child(
            col()
                .id(("preview", tab.0 as usize))
                .stable(format!("preview.{}", tab.0))
                .track_focus(page)
                .role(Role::Article)
                .aria_label(navigation::title(self.views.routes[&tab]))
                .aria_description(SESSION)
                .on_key_down(cx.listener(move |this, e, w, cx| this.scroll_note(tab, e, w, cx)))
                .flex_1()
                .min_h_0()
                .track_scroll(&view.scroll)
                .overflow_y_scroll()
                .focus_visible(|x| {
                    x.shadow(vec![
                        BoxShadow::new(px(0.), px(0.), c(colors.focus).into())
                            .spread_radius(px(2.))
                            .inset(),
                    ])
                })
                .child(
                    col()
                        .flex_none()
                        .w_full()
                        .max_w(d(640.))
                        .mx_auto()
                        .py_4()
                        .gap_5()
                        .map(|x| if width < 400. { x.px_2() } else { x.px_4() })
                        .children(
                            Section::ALL.map(|section| self.note_section(frame, section, w, cx)),
                        )
                        .child(tiny(SESSION).px_2().text_color(c(colors.text_muted))),
                )
                .children(lost.map(|lost| rescue(lost, page.clone()))),
        )
    }
}
