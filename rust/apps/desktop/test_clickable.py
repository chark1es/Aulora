"""Tries the check on small screens that are right, and on ones that are wrong."""

import unittest
from pathlib import Path

from clickable import App, File

BUTTON = """
pub fn button(name: &str) -> Stateful<Div> {
    div().id("b").role(Role::Button).aria_label(name).focusable()
}
"""


def lacks(*texts):
    files = [File(Path(f"crates/one/src/{at}.rs"), text) for at, text in enumerate(texts)]
    found, _ = App(files).missing()
    return [what for _, _, what in found]


class Clickable(unittest.TestCase):
    def test_a_bare_element_lacks_everything(self):
        text = 'fn a() { div().id("x").on_click(go) }'
        self.assertEqual(lacks(text), [["a role", "a name", "the keyboard"]])

    def test_what_comes_after_the_press_counts_too(self):
        text = "fn a() { div().on_click(go).role(Role::Button).aria_label(x).tab_index(0) }"
        self.assertEqual(lacks(text), [])

    def test_children_say_nothing_of_the_element(self):
        text = "fn a() { div().child(div().role(R).aria_label(x).focusable()).on_click(go) }"
        self.assertEqual(lacks(text), [["a role", "a name", "the keyboard"]])

    def test_functions_variables_and_closures_are_followed(self):
        for text in (
            'fn a() { button("x").on_click(go) }',
            'fn a() { let one = button("x"); let one = one.on_click(go); one.child(y) }',
            'fn a() { let make = |name| { let x = 1; button(name) }; make("x").on_click(go) }',
            'fn a() { button("x").when(on, |x| x.on_click(go)) }',
            "fn a(own: Stateful<Div>) { own.on_click(go) } fn b() { a(button(x)) }",
            "fn a() { frame(button(x), 1).on_click(go) }\n"
            "fn frame(own: Stateful<Div>, at: usize) -> Stateful<Div> { own.p_1() }",
        ):
            with self.subTest(text):
                self.assertEqual(lacks(text + BUTTON), [])

    def test_every_branch_has_to_have_it(self):
        text = "fn a() { let x = if on { button(x) } else { div() }; x.on_click(go) }" + BUTTON
        self.assertEqual(len(lacks(text)), 1)
        text = "fn a() { one(k).on_click(go) }\nfn one(k: K) { match k { A => button(x), %s } }"
        self.assertEqual(lacks(text % "B => { button(y) }" + BUTTON), [])
        self.assertEqual(len(lacks(text % "B => { div() }" + BUTTON)), 1)

    def test_a_function_of_the_module_above_is_not_the_one_beside_it(self):
        own = "pub fn row() { div().role(R).aria_label(x).focusable() }\n"
        text = own + "pub fn cell() { super::row().role(R).aria_label(x) }\n"
        text += "fn a() { cell().on_click(go) }"
        self.assertEqual(lacks(text, "pub fn row() { div().flex() }"), [["the keyboard"]])

    def test_what_nobody_can_follow_counts_as_missing(self):
        self.assertEqual(len(lacks("fn a() { elsewhere::thing().on_click(go) }")), 1)

    def test_an_entry_has_the_keyboard_of_its_list(self):
        text = "fn a() { div().role(R).aria_label(x).when(on, |x| x%s).on_click(go) }"
        self.assertEqual(lacks(text % ".aria_active_descendant()"), [])
        self.assertEqual(lacks(text % ".bg(y)"), [["the keyboard"]])

    def test_only_a_reason_makes_an_exception(self):
        text = "fn a() {\n%s\n    div()\n        .on_mouse_down(MouseButton::Left, go)\n}"
        self.assertEqual(lacks(text % "    // Mouse only: Escape does it."), [])
        self.assertEqual(len(lacks(text % "    // It is only a bar.")), 1)
        far = "fn b() {}\n// Mouse only: Escape does it.\nfn c() {}\n" + text % ""
        self.assertEqual(len(lacks(far)), 1)

    def test_a_menu_and_what_is_written_somewhere_are_no_presses(self):
        for text in (
            "fn a() { div().on_mouse_down(MouseButton::Right, menu) }",
            'fn a() { "div().on_click(go)" } // div().on_click(go)',
            "fn a() {}\n#[cfg(test)]\nmod tests {\n    fn b() { div().on_click(go) }\n}",
        ):
            with self.subTest(text):
                self.assertEqual(lacks(text), [])


if __name__ == "__main__":
    unittest.main()
