//! A copy of a PDF in which its highlights and drawings are a part of the pages, so that every
//! program shows and prints them.

use super::*;

const COPY: &str = "Every program shows and prints what is drawn into the pages. Comments stay as they are, and so \
                    does a mark that has a note, so that it can still be read. The file here stays as it is. Whoever has the copy can still get the pages without the marks out of it.";
const MADE: &str = "The copy is in My files.";

/// The copy that is being made, and the one that was made last.
#[derive(Default)]
pub(super) struct Drawn {
    act: Option<u64>,
    made: Option<Id>,
}

impl FileView {
    /// Whether this was about the copy.
    pub(super) fn hear_drawn(&mut self, say: &Say) -> bool {
        let (act, made) = match say {
            Say::Saved { act, file, .. } => (act, Ok(file)),
            Say::Acted {
                act,
                result: Err(why),
            } => (act, Err(why)),
            _ => return false,
        };
        if self.drawn.act != Some(*act) {
            return false;
        }
        self.drawn.act = None;
        self.said = Some(match made {
            Ok(file) => {
                self.drawn.made = Some(file.clone());
                (MADE.into(), false)
            }
            Err(why) => (why.clone().into(), true),
        });
        true
    }

    fn draw_copy(&mut self, cx: &mut Context<Self>) {
        let current = self.sheet(cx).and_then(Sheet::file);
        let current = current.map(|file| file.revision);
        let Some(revision) = self.looking.or(current) else {
            return;
        };
        let id = self.id.clone();
        self.drawn.act = self.files.update(cx, |files, cx| {
            files.with(cx, |drive, now| {
                drive.draw_copy(&id, revision, "with marks", now)
            })
        });
        self.said = Some(("The copy is being made…".into(), false));
        cx.notify();
    }

    /// Nothing if no mark of the file can be drawn.
    pub(super) fn drawn_copy(&self, cx: &Context<Self>) -> Option<Div> {
        let is_saved = self.is_marked(cx)?;
        let colors = self.host.colors(cx);
        let online = self.files.read(cx).drive(cx).is_some_and(Drive::is_online);
        let may = online && is_saved && self.drawn.act.is_none();
        let words = if is_saved {
            COPY
        } else {
            "Save your marks first. Then a copy can have them drawn into its pages."
        };
        let open = self.drawn.made.clone().map(|file| {
            let host = self.host.clone();
            self.press("drawn-open", "Open the copy", true, cx, move |_, w, cx| {
                if let Some(route) = route_to("file", &file) {
                    host.open(&route, Place::Here, w, cx);
                }
            })
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .pb_3()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(self.button(
                            "drawn-copy",
                            "Make a copy with the marks drawn in",
                            may,
                            cx,
                            Self::draw_copy,
                        ))
                        .children(open),
                )
                .child(kit::note(colors, self.id("drawn-note"), words)),
        )
    }
}
