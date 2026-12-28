//! What others made that is in the app, with the licences that it came under. A list leads to
//! all texts of one part, in its place.
use aulora_notices::{Notices, Part};
use aulora_prose::Prose;
use aulora_ui_gpui::{
    Field,
    features::{Feature, Host, Manifest, Screen},
    kit::{self, Kind},
    rows::{ListState, RowKey, list},
};
use aulora_workspace::Route;
use gpui::{
    AnyElement, AnyView, App, AppContext, Context, Entity, FocusHandle, Focusable, KeyDownEvent,
    ListOffset, Modifiers, SharedString, Subscription, Window, div, prelude::*, px,
};
use std::rc::Rc;

const NAME: &str = "Licences";
const ABOUT: &str = "Aulora is built with the work of many others. Here is each part of it, with \
    the licence that it came under.";

pub struct LicencesFeature;

impl Feature for LicencesFeature {
    fn manifest(&self) -> Manifest {
        Manifest {
            // Settings leads to it by this name.
            id: "licences",
            name: NAME,
            glyph: "list",
        }
    }
    fn title(&self, route: &Route) -> Option<SharedString> {
        route.is_home().then(|| NAME.into())
    }
    fn open(&self, _: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        Rc::new(LicencesScreen(cx.new(|cx| LicencesView::new(host, cx))))
    }
}

struct LicencesScreen(Entity<LicencesView>);
impl Screen for LicencesScreen {
    fn revision(&self, _: &App) -> u64 {
        0
    }
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.focus_handle(cx)
    }
}

struct LicencesView {
    host: Host,
    field: Field,
    /// Nothing until they are read. They are a megabyte, which goes when the tab closes.
    notices: Option<Notices>,
    /// Those that fit what is in the field, by their place in all, each with its row.
    found: Vec<(usize, FocusHandle)>,
    list: ListState,
    /// The part that Tab leads to.
    current: Option<usize>,
    /// The part that is shown instead of the list, with its texts.
    open: Option<(usize, Prose)>,
    _typed: Subscription,
}

/// The version and the licence.
fn about(part: &Part) -> String {
    match part.version.as_str() {
        "" => part.license.clone(),
        version => format!("{version} · {}", part.license),
    }
}

/// The places of the parts that have the phrase in their name or their licence.
fn matching(parts: &[Part], phrase: &str) -> Vec<usize> {
    let phrase = phrase.trim().to_lowercase();
    let has = |text: &str| text.to_lowercase().contains(&phrase);
    let parts = parts.iter().enumerate();
    let parts = parts.filter(|(_, part)| has(&part.name) || has(&part.license));
    parts.map(|(at, _)| at).collect()
}

impl LicencesView {
    fn new(host: Host, cx: &mut Context<Self>) -> Self {
        let field = Field::line(host.control_id("licences.name"), "Find a part by name", cx)
            .placeholder("Name or licence", cx);
        let read = cx
            .background_executor()
            .spawn(async { Notices::of_this_app() });
        cx.spawn(async move |this, cx| {
            let notices = read.await;
            let _ = this.update(cx, |this, cx| {
                this.notices = Some(notices);
                this.look(cx);
            });
        })
        .detach();
        Self {
            _typed: field.observe(cx, |this: &mut Self, cx| this.look(cx)),
            host,
            field,
            notices: None,
            found: vec![],
            list: ListState::new(0, px(400.)).from_top(),
            current: None,
            open: None,
        }
    }

    fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("licences.{name}"))
    }

    fn part(&self, at: usize) -> Option<&Part> {
        self.notices.as_ref()?.parts.get(at)
    }

    /// Someone typed in the field, or moved the caret.
    fn look(&mut self, cx: &mut Context<Self>) {
        let Some(notices) = &self.notices else { return };
        let new = matching(&notices.parts, &self.field.value(cx));
        cx.notify();
        if self.found.iter().map(|(at, _)| at).eq(&new) {
            return;
        }
        let new = new.into_iter().map(|at| (at, cx.focus_handle()));
        let old = std::mem::replace(&mut self.found, new.collect()).len();
        let rows = self.found.iter().map(|(at, focus)| {
            let key = RowKey {
                id: *at as u64,
                revision: 0,
            };
            (key, Some(focus.clone()))
        });
        self.list.splice_rows(0..old, rows);
        self.list.scroll_to(ListOffset::default());
        self.current = None;
    }

    /// Shows the texts of the part in this row.
    fn open(&mut self, row: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some((at, _)) = self.found.get(row) else {
            return;
        };
        let (at, id) = (*at, self.id("texts"));
        let Some((notices, part)) = self.notices.as_ref().zip(self.part(at)) else {
            return;
        };
        let mut prose = Prose::new(id, format!("Licence of {}", part.name), cx);
        prose.set_texts(notices.texts(part));
        w.focus(prose.focus_handle(), cx);
        self.current = Some(at);
        self.open = Some((at, prose));
        cx.notify();
    }

    /// Back to the list, where someone was in it.
    fn close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open = None;
        let row = self
            .found
            .iter()
            .position(|(at, _)| Some(*at) == self.current);
        match row {
            Some(row) => self.go_to(row, w, cx),
            None => w.focus(&self.field.focus_handle(cx), cx),
        }
        cx.notify();
    }

    fn go_to(&mut self, row: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some((at, focus)) = self.found.get(row) else {
            return;
        };
        self.current = Some(*at);
        self.list.scroll_to_reveal_item(row);
        w.focus(focus, cx);
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        // macOS reports the arrow keys with the function modifier.
        let modifiers = Modifiers {
            function: false,
            ..event.keystroke.modifiers
        };
        if modifiers != Modifiers::default() {
            return;
        }
        let key = event.keystroke.key.as_str();
        if self.open.is_some() {
            if key == "escape" {
                self.close(w, cx);
                cx.stop_propagation();
            }
            return;
        }
        let types = self.field.focus_handle(cx).is_focused(w);
        if types && self.field.is_composing(cx) {
            return;
        }
        let here = self.found.iter().position(|(_, row)| row.is_focused(w));
        let last = self.found.len().saturating_sub(1);
        let next = match (here, key) {
            (None, "down") if types => 0,
            (None, "enter") if types && !event.is_held => {
                cx.stop_propagation();
                return self.open(0, w, cx);
            }
            (Some(0), "up") => {
                w.focus(&self.field.focus_handle(cx), cx);
                return cx.stop_propagation();
            }
            (Some(row), "up") => row - 1,
            (Some(row), "down") => (row + 1).min(last),
            (Some(_), "home") => 0,
            (Some(_), "end") => last,
            _ => return,
        };
        self.go_to(next, w, cx);
        cx.stop_propagation();
    }

    /// The row that Tab leads to: where someone was, or else the first one in view.
    fn stop(&self) -> Option<usize> {
        let view = self.list.in_view();
        let here = self
            .found
            .iter()
            .position(|(at, _)| Some(*at) == self.current);
        here.filter(|row| view.contains(row)).or(Some(view.start))
    }

    fn row(&self, row: usize, stop: Option<usize>, w: &Window, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let found = self.found.get(row);
        let Some(((at, focus), part)) = found.and_then(|found| Some((found, self.part(found.0)?)))
        else {
            return div().into_any_element();
        };
        let about = about(part);
        let focus = focus.clone().tab_stop(stop == Some(row));
        kit::item(
            colors,
            self.id(&format!("part.{at}")),
            format!("{}, {about}", part.name),
            &focus,
        )
        .w_full()
        .px_6()
        .py_2()
        .cursor_pointer()
        .hover(|x| x.bg(kit::color(colors.surface_2)))
        .when(focus.is_focused(w), |x| x.bg(kit::color(colors.surface_2)))
        .child(kit::text(part.name.clone()).truncate())
        .child(kit::muted(colors, about).truncate())
        .on_click(cx.listener(move |this, _, w, cx| this.open(row, w, cx)))
        .into_any_element()
    }

    fn all(&self, w: &Window, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let status = match &self.notices {
            None => Some("Loading…"),
            Some(_) if self.found.is_empty() => Some("No part has that in its name or licence."),
            Some(_) => None,
        };
        let status = status.map(|words| {
            let status = kit::status(colors, self.id("status"), words, false);
            div().px_6().py_2().child(status)
        });
        let (view, stop) = (cx.entity().downgrade(), self.stop());
        let rows = list(self.list.clone(), move |row, w, cx| {
            let row = view.update(cx, |this, cx| this.row(row, stop, w, cx));
            row.unwrap_or_else(|_| div().into_any_element())
        });
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap_3()
                    .px_6()
                    .py_4()
                    .child(kit::title(self.id("title"), NAME))
                    .child(kit::paragraph(self.id("about"), ABOUT))
                    .child(self.field.show_bare(colors, w, cx)),
            )
            .children(status)
            .child(div().flex_1().min_h_0().w_full().child(rows.size_full()))
            .into_any_element()
    }

    fn one(&self, part: &Part, prose: &Prose, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let back = kit::button(colors, self.id("back"), "All licences", Kind::Other, true)
            .on_click(cx.listener(|this, _, w, cx| this.close(w, cx)));
        let note = part.note.clone();
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .items_start()
                    .gap_2()
                    .px_6()
                    .py_4()
                    .child(back)
                    .child(kit::title(self.id("part"), part.name.clone()))
                    .child(kit::note(colors, self.id("license"), about(part)))
                    // Before the texts, because it says whose they are.
                    .children(note.map(|note| kit::paragraph(self.id("note"), note))),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(prose.show(&self.host, None, cx)),
            )
            .into_any_element()
    }
}

impl Focusable for LicencesView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.open {
            Some((_, prose)) => prose.focus_handle().clone(),
            None => self.field.focus_handle(cx),
        }
    }
}

impl Render for LicencesView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.host.colors(cx);
        let open = self.open.as_ref();
        let shown = open.and_then(|(at, prose)| Some(self.one(self.part(*at)?, prose, cx)));
        div()
            .id(self.id("page"))
            .size_full()
            .bg(kit::color(colors.chat))
            .on_key_down(cx.listener(Self::key))
            .child(shown.unwrap_or_else(|| self.all(w, cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{chat::tests::Stage, desktop::tests::type_in};
    use gpui::TestAppContext;

    #[test]
    fn a_part_is_found_by_its_name_and_by_its_licence() {
        let parts = Notices::of_this_app().parts;
        assert_eq!(matching(&parts, " ").len(), parts.len());
        let named = |phrase: &str| -> Vec<&str> {
            let found = matching(&parts, phrase).into_iter();
            found.map(|at| parts[at].name.as_str()).collect()
        };
        assert!(named("SQLITE").contains(&"SQLite"));
        assert!(named("ofl-1.1").contains(&"DM Sans"));
        assert_eq!(named("no such part"), [""; 0]);
    }

    #[gpui::test]
    fn settings_lead_to_every_licence_with_the_keyboard_alone(cx: &mut TestAppContext) {
        let mut stage = Stage::new(cx);
        stage.go("settings", cx);
        stage.tab_to(NAME, cx);
        stage.press("enter", cx);
        // They are read beside the windows.
        stage.wait("the parts", cx, |this, cx| {
            !this.page(cx).contains("Loading…")
        });
        assert_eq!(stage.focused(cx), "Find a part by name");
        type_in(stage.window, "sqlite", cx);
        stage.press("down end", cx);
        assert!(stage.focused(cx).to_lowercase().contains("sqlite"));
        while !stage.focused(cx).starts_with("SQLite, ") {
            let before = stage.focused(cx);
            stage.press("up", cx);
            assert_ne!(stage.focused(cx), before);
        }
        let row = stage.focused(cx);
        stage.press("enter", cx);
        assert_eq!(stage.focused(cx), "Licence of SQLite");
        let page = stage.page(cx);
        assert!(page.contains("May you do good and not evil."), "{page}");
        assert!(page.contains("Public domain"));
        // And back to where someone was.
        stage.press("escape", cx);
        assert_eq!(stage.focused(cx), row);
        assert!(!stage.page(cx).contains("May you do good"));
    }
}
