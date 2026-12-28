//! Prints the stylesheet. It is a file and not an injected `<style>`, because
//! the content security policy allows no inline styles.
fn main() {
    print!("{}", aulora_web_theme::stylesheet());
}
