//! Text fields for features, such as a form. The composer, the search field and
//! this one are the same field underneath, with the same keys and accessibility.
use super::*;
use std::ops::Range;

/// Keep it for as long as the form is there. Clones are the same field.
#[derive(Clone)]
pub struct Field {
    input: Entity<input::TextInput>,
    label: SharedString,
    password: bool,
}

impl Field {
    /// One line of text. `id` comes from [`features::Host::control_id`], and
    /// `label` stands above the field.
    pub fn line(id: impl Into<SharedString>, label: impl Into<SharedString>, cx: &mut App) -> Self {
        let (id, label) = (id.into(), label.into());
        let input = input::field(cx, "field", "");
        input.update(cx, |input, _| {
            input.id = id;
            input.label = Some(label.clone());
        });
        Self {
            input,
            label,
            password: false,
        }
    }

    /// Text that can have several lines. It shows up to `rows` of them and then
    /// scrolls. Shift+Enter begins a new one.
    pub fn text(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        rows: usize,
        cx: &mut App,
    ) -> Self {
        let field = Self::line(id, label, cx);
        field.input.update(cx, |input, _| input.rows = rows.max(1));
        field
    }

    /// A document, such as a note: like [`Self::text`], but Enter begins a new line. Tab goes
    /// on to the next control, as in every other field, so that nobody is caught in it. Say
    /// with [`Self::set_rows`] how many lines fit.
    pub fn editor(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        cx: &mut App,
    ) -> Self {
        let field = Self::text(id, label, 8, cx);
        field.input.update(cx, |input, _| input.enters = true);
        field
    }

    /// How many lines of [`Self::text`] or [`Self::editor`] show before it scrolls. It can be
    /// called while the field is drawn.
    pub fn set_rows(&self, rows: usize, cx: &mut App) {
        self.input.update(cx, |input, _| input.rows = rows.max(2));
    }

    /// One line that shows dots, with a button to look at it. Nobody can copy
    /// it, and screen readers don't say it, until it is shown.
    pub fn password(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        cx: &mut App,
    ) -> Self {
        let field = Self::line(id, label, cx);
        field.input.update(cx, |input, cx| input.hide(true, cx));
        Self {
            password: true,
            ..field
        }
    }

    /// An example of what goes in, in the empty field.
    #[must_use]
    pub fn placeholder(self, text: impl Into<SharedString>, cx: &mut App) -> Self {
        let text = text.into();
        self.input.update(cx, |input, _| input.placeholder = text);
        self
    }

    /// If files are in the clipboard, Paste is for whatever is around the field, which sees
    /// the key then. Otherwise their paths would be pasted as text.
    #[must_use]
    pub fn leave_files(self, cx: &mut App) -> Self {
        self.input.update(cx, |input, _| input.leaves_files = true);
        self
    }

    /// The text. A word that somebody is still composing isn't in it before they have chosen it:
    /// it could be read, sent or saved as it is spelled halfway.
    pub fn value(&self, cx: &App) -> SharedString {
        self.input.read(cx).settled().clone()
    }

    /// Takes the word that somebody is composing as it stands there, such as before it is sent.
    pub fn end_word(&self, cx: &mut App) {
        self.input.update(cx, |input, cx| input.end_word(cx));
    }

    /// Whether an input method is composing. Enter is its key then.
    pub fn is_composing(&self, cx: &App) -> bool {
        self.input.read(cx).marked_range.is_some()
    }

    /// Replaces the text. While an input method is composing in it, only [`Self::value`] has it at
    /// once. It is shown when the word is chosen: then both are there, and [`Self::observe`] says so.
    pub fn set_value(&self, value: impl Into<SharedString>, cx: &mut App) {
        let value = value.into();
        self.input.update(cx, |input, cx| {
            if input.marked_range.is_some() {
                input.wait_with(value);
            } else {
                input.restore(value, cx);
            }
        });
    }

    /// The same for a text that changed elsewhere while someone is in it. `chosen` is what is
    /// selected in the new value, in bytes, or an empty part for the caret. The lines stay
    /// where they are. Undo begins anew, so that it can't bring back what somebody else has
    /// changed.
    pub fn set_value_at(&self, value: impl Into<SharedString>, chosen: Range<usize>, cx: &mut App) {
        let value = value.into();
        self.input.update(cx, |input, cx| {
            if input.marked_range.is_some() {
                input.wait_with(value);
            } else {
                input.take_over(value, chosen, cx);
            }
        });
    }

    /// What is selected, in bytes. An empty part where the caret is if nothing is, and nothing
    /// at all while an input method is composing.
    pub fn selection(&self, cx: &App) -> Option<Range<usize>> {
        self.input.read(cx).chosen()
    }

    /// Selects a part, in bytes, and brings it into view, also while something else has the
    /// keyboard, such as the field of a search. Nothing happens while an input method is composing.
    pub fn select(&self, part: Range<usize>, w: &Window, cx: &mut App) {
        self.input.update(cx, |input, cx| {
            if input.marked_range.is_none() {
                input.choose(part, w, cx);
            }
        });
    }

    /// Like [`Self::replace`], and then selects `select`, which counts bytes in the whole value
    /// after the change. Parts that don't fit the text go to the edge of a character. Nothing
    /// happens while an input method is composing.
    pub fn replace_and_select(
        &self,
        range: Range<usize>,
        text: &str,
        select: Range<usize>,
        w: &mut Window,
        cx: &mut App,
    ) {
        self.input.update(cx, |input, cx| {
            if input.marked_range.is_none() {
                input.put(input.part(range), text, w, cx);
                input.choose(select, w, cx);
            }
        });
    }

    /// Where the next letter goes, in bytes. Nothing while text is selected or an input
    /// method is composing.
    pub fn caret(&self, cx: &App) -> Option<usize> {
        self.input.read(cx).only_caret()
    }

    /// Puts `text` in the place of a part of the value, and the caret behind it. Undo takes
    /// it back.
    pub fn replace(&self, range: Range<usize>, text: &str, w: &mut Window, cx: &mut App) {
        self.input
            .update(cx, |input, cx| input.put(range, text, w, cx));
    }

    /// Up and Down go to whatever is around the field instead of its lines, such as a list
    /// to choose from.
    pub fn lend_arrows(&self, lent: bool, cx: &mut App) {
        self.input.update(cx, |input, _| input.lends_arrows = lent);
    }

    /// Empties the field, and forgets what Undo would bring back. Call this once
    /// a password has been used.
    pub fn clear(&self, w: &mut Window, cx: &mut App) {
        let password = self.password;
        self.input.update(cx, |input, cx| {
            input.reset(w, cx);
            if password {
                input.hide(true, cx);
            }
        });
    }

    /// Calls `f` after every change, and also when only the caret has moved.
    pub fn observe<T: 'static>(
        &self,
        cx: &mut Context<T>,
        mut f: impl FnMut(&mut T, &mut Context<T>) + 'static,
    ) -> Subscription {
        cx.observe(&self.input, move |this, _, cx| f(this, cx))
    }

    /// The label and the field below it.
    pub fn show(&self, colors: Colors, w: &Window, cx: &App) -> impl IntoElement + use<> {
        col()
            .w_full()
            .gap_1()
            .child(
                tiny(self.label.clone())
                    .text_color(c(colors.text))
                    .whitespace_normal(),
            )
            .child(self.show_bare(colors, w, cx))
    }

    /// Only the field, for a place where a placeholder is enough, such as a filter.
    /// Screen readers still say the label.
    pub fn show_bare(&self, colors: Colors, w: &Window, cx: &App) -> impl IntoElement + use<> {
        let handle = self.focus_handle(cx);
        row()
            .min_h(s(9))
            .px_2()
            .py_1()
            .gap_2()
            .rounded(s(1))
            .bg(c(colors.surface_1))
            .border_1()
            .border_color(c(colors.control))
            .when(handle.is_focused(w), |x| x.shadow(ring(colors)))
            // Mouse only: the field in it takes the keyboard itself.
            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                w.focus(&handle, cx);
                w.prevent_default();
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(input::themed(&self.input, colors, cx)),
            )
            .when(self.password, |x| x.child(self.eye(colors, cx)))
    }

    fn eye(&self, colors: Colors, cx: &App) -> Control {
        let input = self.input.read(cx);
        let hidden = input.is_hidden();
        let word = if hidden { "Show" } else { "Hide" };
        let name = format!("{word} {}", self.label.to_lowercase());
        let id = format!("{}.show", input.id);
        let input = self.input.clone();
        control(colors, id, name)
            .px_2()
            .hover(|x| x.bg(c(colors.surface_3)))
            .child(tiny(word).text_color(c(colors.rail_text)))
            .on_click(move |_, _, cx| input.update(cx, |input, cx| input.hide(!hidden, cx)))
    }
}

impl Focusable for Field {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{manifest::controls, press, tree, type_text};
    use core::prelude::v1::test;

    struct Form(Vec<Field>);
    impl Render for Form {
        fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let colors = Scheme::Dark.palette();
            let fields = self.0.iter().map(|field| field.show(colors, w, cx));
            col().size_full().children(fields.collect::<Vec<_>>())
        }
    }

    #[test]
    fn a_form_can_be_filled_in_and_read_with_the_keyboard_alone() {
        let (mut shell, _) = crate::tests::shell();
        let window = shell.cx.open_window(size(px(600.), px(400.)), |w, cx| {
            let fields = vec![
                Field::line("address", "Address", cx).placeholder("chat.example.com", cx),
                Field::password("password", "Password", cx),
                Field::text("about", "About you", 3, cx),
            ];
            w.focus(&fields[0].focus_handle(cx), cx);
            Form(fields)
        });
        let mut v = VisualTestContext::from_window(window.into(), &shell.cx);
        v.simulate_accessibility_activation();
        v.run_until_parked();
        let form = window.root(&mut v.cx).unwrap();
        let value = |v: &mut VisualTestContext, i: usize| {
            v.update(|_, cx| form.read(cx).0[i].value(cx).to_string())
        };
        // In the app the shell does this for Tab.
        let next = |v: &mut VisualTestContext| {
            v.update(|w, cx| w.focus_next(cx));
            v.run_until_parked();
        };
        type_text(&mut v, "a.example");
        next(&mut v);
        type_text(&mut v, "lamp");
        assert_eq!(value(&mut v, 0), "a.example");
        assert_eq!(value(&mut v, 1), "lamp");
        let page = tree(&mut v);
        assert!(!page.to_string().contains("lamp"));
        let role = |page: &serde_json::Value, id: &str| controls(page)[id]["role"].clone();
        assert_eq!(role(&page, "address"), "TextInput");
        assert_eq!(role(&page, "password"), "PasswordInput");
        assert_eq!(role(&page, "about"), "MultilineTextInput");
        let name = |page: &serde_json::Value| controls(page)["password.show"]["label"].clone();
        assert_eq!(name(&page), "Show password");
        // The button is the next stop, and changes only how it looks.
        next(&mut v);
        press(&mut v, "enter");
        let page = tree(&mut v);
        assert_eq!(name(&page), "Hide password");
        assert_eq!(role(&page, "password"), "TextInput");
        assert_eq!(value(&mut v, 1), "lamp");
        v.update(|w, cx| {
            let field = form.read(cx).0[1].clone();
            field.clear(w, cx);
        });
        v.run_until_parked();
        assert_eq!(value(&mut v, 1), "");
        assert_eq!(role(&tree(&mut v), "password"), "PasswordInput");
    }

    #[test]
    fn a_word_is_chosen_once_somebody_goes_on_to_something_else() {
        struct Two([Field; 2]);
        impl Render for Two {
            fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let all = self.0.each_ref();
                div().children(all.map(|field| field.show(Scheme::Dark.palette(), w, cx)))
            }
        }
        let (mut shell, _) = crate::tests::shell();
        let window = shell.cx.open_window(size(px(600.), px(400.)), |w, cx| {
            let all = [("first", "First"), ("second", "Second")];
            let all = all.map(|(id, label)| Field::line(id, label, cx));
            w.focus(&all[0].focus_handle(cx), cx);
            Two(all)
        });
        let mut v = VisualTestContext::from_window(window.into(), &shell.cx);
        v.update(|w, _| w.activate_window());
        v.run_until_parked();
        let root = window.root(&mut v.cx).unwrap();
        let [first, second] = v.update(|_, cx| root.read(cx).0.clone());
        v.update(|w, cx| {
            first.input.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(None, "地", None, w, cx);
            });
        });
        v.run_until_parked();
        assert!(v.update(|_, cx| first.is_composing(cx)));
        // Another app comes to the front, such as the one that offers the words.
        v.deactivate_window();
        v.run_until_parked();
        assert!(v.update(|_, cx| first.is_composing(cx)));
        v.update(|w, _| w.activate_window());
        v.run_until_parked();
        v.update(|w, cx| w.focus(&second.focus_handle(cx), cx));
        v.run_until_parked();
        assert!(v.update(|_, cx| !first.is_composing(cx) && first.value(cx) == "地"));
    }

    #[test]
    fn a_word_belongs_to_nobody_else_until_it_is_chosen() {
        struct One(Field);
        impl Render for One {
            fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div().child(self.0.show(Scheme::Dark.palette(), w, cx))
            }
        }
        let (mut shell, _) = crate::tests::shell();
        let window = shell.cx.open_window(size(px(600.), px(400.)), |w, cx| {
            let field = Field::text("draft", "Draft", 4, cx);
            field.set_value("maps ", cx);
            w.focus(&field.focus_handle(cx), cx);
            One(field)
        });
        let mut v = VisualTestContext::from_window(window.into(), &shell.cx);
        v.run_until_parked();
        let field = window.root(&mut v.cx).unwrap();
        let field = v.update(|_, cx| field.read(cx).0.clone());
        let compose = |word: &str, v: &mut VisualTestContext| {
            v.update(|w, cx| {
                field.input.update(cx, |input, cx| {
                    input.replace_and_mark_text_in_range(None, word, None, w, cx);
                });
            });
        };
        let value = |v: &mut VisualTestContext| v.update(|_, cx| field.value(cx).to_string());
        compose("ろ", &mut v);
        compose("ろーぷ", &mut v);
        assert_eq!(value(&mut v), "maps ");
        // Another window changes the same draft. Nothing of it is lost, and nothing of the word.
        v.update(|_, cx| field.set_value("two maps ", cx));
        assert!(v.update(|_, cx| field.is_composing(cx)));
        // Whoever gave it that finds it there, and doesn't take the old text for a newer one.
        assert_eq!(value(&mut v), "two maps ");
        compose("ロープ", &mut v);
        v.update(|_, cx| input::end_word(cx));
        assert_eq!(value(&mut v), "two maps ロープ");
        // Given up, there is only what the others wrote.
        compose("そ", &mut v);
        v.update(|_, cx| field.set_value("three", cx));
        compose("", &mut v);
        assert_eq!(value(&mut v), "three");
    }

    #[test]
    fn a_list_beside_the_field_can_have_its_arrow_keys() {
        struct Chooser(Field, Vec<String>);
        impl Render for Chooser {
            fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let field = self.0.show(Scheme::Dark.palette(), w, cx);
                let heard = cx.listener(|this: &mut Self, e: &KeyDownEvent, _, _| {
                    this.1.push(e.keystroke.key.clone());
                });
                div().size_full().on_key_down(heard).child(field)
            }
        }
        let (mut shell, _) = crate::tests::shell();
        let window = shell.cx.open_window(size(px(600.), px(400.)), |w, cx| {
            let field = Field::text("about", "About you", 3, cx);
            w.focus(&field.focus_handle(cx), cx);
            Chooser(field, vec![])
        });
        let mut v = VisualTestContext::from_window(window.into(), &shell.cx);
        let root = window.root(&mut v.cx).unwrap();
        let field = v.update(|_, cx| root.read(cx).0.clone());
        let caret = |v: &mut VisualTestContext| v.update(|_, cx| field.caret(cx));
        v.simulate_input("hi @th");
        let heard = |v: &mut VisualTestContext| v.update(|_, cx| root.read(cx).1.clone());
        let arrows = |v: &mut VisualTestContext| {
            let keys = heard(v).into_iter();
            keys.filter(|key| key == "up" || key == "down").count()
        };
        press(&mut v, "up");
        assert_eq!((arrows(&mut v), caret(&mut v)), (0, Some(0)));
        press(&mut v, "down");
        v.update(|_, cx| field.lend_arrows(true, cx));
        press(&mut v, "up");
        press(&mut v, "down");
        assert_eq!((arrows(&mut v), caret(&mut v)), (2, Some(6)));

        v.update(|w, cx| field.replace(3..6, "@Theo ", w, cx));
        v.run_until_parked();
        let value = |v: &mut VisualTestContext| v.update(|_, cx| field.value(cx).to_string());
        assert_eq!(value(&mut v), "hi @Theo ");
        assert_eq!(caret(&mut v), Some(9));
        press(
            &mut v,
            if cfg!(target_os = "macos") {
                "cmd-z"
            } else {
                "ctrl-z"
            },
        );
        assert_eq!(value(&mut v), "hi @th");
        press(&mut v, "shift-left");
        assert_eq!(caret(&mut v), None);
    }

    #[test]
    fn a_document_has_its_own_enter_and_keeps_its_caret() {
        struct Page(Field, Vec<String>);
        impl Render for Page {
            fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                self.0.set_rows(5, cx);
                let field = self.0.show(Scheme::Dark.palette(), w, cx);
                let heard = cx.listener(|this: &mut Self, e: &KeyDownEvent, _, _| {
                    this.1.push(e.keystroke.key.clone());
                });
                div().size_full().on_key_down(heard).child(field)
            }
        }
        let (mut shell, _) = crate::tests::shell();
        let window = shell.cx.open_window(size(px(600.), px(400.)), |w, cx| {
            let field = Field::editor("page", "Page", cx);
            w.focus(&field.focus_handle(cx), cx);
            Page(field, vec![])
        });
        let mut v = VisualTestContext::from_window(window.into(), &shell.cx);
        let root = window.root(&mut v.cx).unwrap();
        let field = v.update(|_, cx| root.read(cx).0.clone());
        let state = |v: &mut VisualTestContext| {
            v.run_until_parked();
            v.update(|_, cx| (field.value(cx).to_string(), field.selection(cx).unwrap()))
        };
        v.simulate_input("one");
        press(&mut v, "enter");
        v.simulate_input("two");
        assert_eq!(state(&mut v), ("one\ntwo".into(), 7..7));
        // Whatever is around the field hears of Tab, but not of Enter.
        press(&mut v, "tab");
        let heard = v.update(|_, cx| root.read(cx).1.clone());
        assert!(heard.contains(&"tab".into()) && !heard.contains(&"enter".into()));
        v.update(|w, cx| field.replace_and_select(4..7, "**two**", 6..9, w, cx));
        assert_eq!(state(&mut v), ("one\n**two**".into(), 6..9));
        let undo = if cfg!(target_os = "macos") {
            "cmd-z"
        } else {
            "ctrl-z"
        };
        press(&mut v, undo);
        assert_eq!(state(&mut v).0, "one\ntwo");
        // Somebody else changes what is before the caret.
        v.update(|_, cx| field.set_value_at("ones\ntwo", 5..5, cx));
        assert_eq!(state(&mut v), ("ones\ntwo".into(), 5..5));
        // Undo would take their letter away again.
        press(&mut v, undo);
        assert_eq!(state(&mut v).0, "ones\ntwo");
        // What is selected stays selected, and the next letter takes its place.
        v.update(|_, cx| field.set_value_at("one\nand two", 8..11, cx));
        assert_eq!(state(&mut v), ("one\nand two".into(), 8..11));
        v.simulate_input("x");
        assert_eq!(state(&mut v).0, "one\nand x");
        // Parts that aren't there, or that split a letter.
        v.update(|_, cx| field.set_value("né", cx));
        v.update(|w, cx| field.replace_and_select(2..90, "o", 1..90, w, cx));
        assert_eq!(state(&mut v), ("no".into(), 1..2));
        // An input method is composing, and nothing gets in its way.
        v.update(|w, cx| {
            field.input.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(None, "地", None, w, cx);
            });
            assert_eq!(field.selection(cx), None);
            field.replace_and_select(0..1, "x", 0..0, w, cx);
            field.set_value_at("else", 0..0, cx);
            assert_eq!(field.input.read(cx).content, "n地");
            // Nobody else gets the word yet, and the document says what others have written.
            assert_eq!(field.value(cx), "else");
        });
        // Once it is chosen it is in the document, beside what somebody else wrote meanwhile.
        let choose = |v: &mut VisualTestContext| {
            v.update(|w, cx| field.input.update(cx, |input, cx| input.unmark_text(w, cx)));
        };
        choose(&mut v);
        assert_eq!(state(&mut v), ("else地".into(), 7..7));
        v.update(|w, cx| {
            field.input.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(None, "図", None, w, cx);
            });
        });
        choose(&mut v);
        assert_eq!(state(&mut v), ("else地図".into(), 10..10));
    }

    /// Prints how long each key takes, in microseconds, with a screen reader and without one.
    /// The workflow "Rust typing times" reads that and says what is too much. Only a release
    /// build says anything about the app.
    #[test]
    #[ignore = "a measurement"]
    fn how_long_a_key_takes_in_the_longest_note() {
        struct Page(Field);
        impl Render for Page {
            fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                self.0.set_rows(20, cx);
                let field = self.0.show(Scheme::Dark.palette(), w, cx);
                div().size_full().child(field)
            }
        }
        let line = "A line of a long note, as long as people write them. ";
        // As many characters as a note can have, but for what is typed here.
        let paragraph: String = line.chars().cycle().take(198).collect();
        let text = [paragraph.as_str(); 500].join("\n");
        for reader in [false, true] {
            let (mut shell, _) = crate::tests::shell();
            let window = shell.cx.open_window(size(px(900.), px(700.)), |w, cx| {
                let field = Field::editor("page", "Page", cx);
                field.set_value(text.clone(), cx);
                w.focus(&field.focus_handle(cx), cx);
                Page(field)
            });
            let mut v = VisualTestContext::from_window(window.into(), &shell.cx);
            if reader {
                v.simulate_accessibility_activation();
            }
            v.run_until_parked();
            let times: Vec<String> = (0..200)
                .map(|_| {
                    let start = std::time::Instant::now();
                    v.simulate_input("x");
                    v.update(|w, cx| w.draw(cx).clear(cx));
                    start.elapsed().as_micros().to_string()
                })
                .collect();
            let with = if reader { "with" } else { "without" };
            println!(
                "typing: Desktop, {with} a screen reader | {} | {}",
                text.lines().count(),
                times.join(" ")
            );
        }
    }

    #[test]
    fn enter_in_a_field_for_messages_is_for_what_is_around_it() {
        struct Around(Field, usize);
        impl Render for Around {
            fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let field = self.0.show(Scheme::Dark.palette(), w, cx);
                let heard = cx.listener(|this: &mut Self, e: &KeyDownEvent, _, _| {
                    this.1 += usize::from(e.keystroke.key == "enter");
                });
                div().size_full().on_key_down(heard).child(field)
            }
        }
        let (mut shell, _) = crate::tests::shell();
        let window = shell.cx.open_window(size(px(600.), px(400.)), |w, cx| {
            let field = Field::text("message", "Message", 3, cx);
            w.focus(&field.focus_handle(cx), cx);
            Around(field, 0)
        });
        let mut v = VisualTestContext::from_window(window.into(), &shell.cx);
        let root = window.root(&mut v.cx).unwrap();
        v.simulate_input("hi");
        press(&mut v, "enter");
        press(&mut v, "shift-enter");
        v.update(|_, cx| {
            let around = root.read(cx);
            assert_eq!(
                (around.0.value(cx).to_string(), around.1),
                ("hi\n".into(), 1)
            );
        });
    }
}
