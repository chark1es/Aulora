//! The icons, by name. Most are the desktop's own files, and the rest are drawn in
//! the same way: strokes of one weight, in one color, without a background.
//!
//! The page has all of them in one hidden drawing, which the bundler puts there, and
//! each use points to its part of it. So the Wasm has only their names.

/// One icon. In a view, `aulora_web_ui::icon` draws it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Icon(&'static str);

impl Icon {
    /// The address of its drawing in the page.
    pub fn address(self) -> String {
        format!("#icon-{}", self.0)
    }
}

macro_rules! icons {
    ($($name:ident $file:literal $from:ident)*) => {
        $(pub const $name: Icon = Icon($file);)*

        /// Every icon with its file.
        fn files() -> Vec<(&'static str, &'static str)> {
            vec![$(($file, icons!(@$from $file))),*]
        }
    };
    (@shared $file:literal) => {
        include_str!(concat!("../../../../crates/ui-gpui/assets/", $file, ".svg"))
    };
    (@own $file:literal) => {
        include_str!(concat!("../icons/", $file, ".svg"))
    };
}

icons! {
    ADD_REACTION "react" shared
    ALIGN "align" shared
    ANNOUNCE "announce" own
    ARCHIVE "archive" own
    AT "at" shared
    BELL "bell" shared
    BELL_OFF "bell-off" own
    BOARD "board" shared
    BOLD "bold" shared
    BOT "bot" own
    CALENDAR "calendar" shared
    CHAT "chat" shared
    CHECK "check" shared
    CLOCK "clock" own
    CLOSE "x" shared
    CLOUD "cloud" shared
    CODE "code" own
    COMMENT "comment" shared
    COPY "copy" shared
    DOWN "down" shared
    DOWNLOAD "download" shared
    EDIT "pen" shared
    EXIT "exit" own
    EXTERNAL "external" own
    EYE "eye" own
    FILE "file" own
    FILTER "filter" own
    FOLDER "storage" shared
    GITHUB "github" shared
    HANGUP "hangup" shared
    HASH "hash" shared
    HEADPHONES "headphones" shared
    IMAGE "image" own
    INFO "info" own
    ITALIC "italic" shared
    KEY "key" own
    LEFT "left" shared
    LINK "link" shared
    LIST "list" shared
    LOCK "lock" shared
    MAXIMIZE "maximize" shared
    MIC "mic" shared
    MIC_OFF "mic-off" own
    MINUS "minus" shared
    MORE "more" shared
    NOTES "notes" shared
    NUMBERED "numbered" own
    PEOPLE "people" own
    PERSON "person" own
    PIN "pin" own
    PLAY "play" own
    PLUS "plus" shared
    QUOTE "quote" own
    REDO "redo" shared
    REFRESH "refresh" own
    REPLY "reply" shared
    RIGHT "right" shared
    SCREEN "screen" own
    SEARCH "search" shared
    SEND "send" shared
    SETTINGS "settings" shared
    SHIELD "shield" own
    SIDE "side" shared
    SLIDES "slides" own
    SMILE "smile" own
    SPEAKER "speaker" own
    SPLIT "split" shared
    SWITCH "switch" shared
    TABLE "table" own
    TAG "tag" own
    TRASH "trash" own
    TYPE "type" own
    UNDERLINE "under" shared
    UNDO "undo" shared
    UP "up" shared
    UPLOAD "upload" own
    VIDEO "video" shared
    VIDEO_OFF "video-off" own
    WARNING "warning" own
    WAVE "wave" shared
}

/// The hidden drawing for the page.
pub fn sprite() -> String {
    let mut all = String::from(
        "<svg class=\"sprite\" width=\"0\" height=\"0\" aria-hidden=\"true\" focusable=\"false\">",
    );
    for (name, file) in files() {
        let file = file.trim();
        let file = file.replace(" xmlns=\"http://www.w3.org/2000/svg\"", "");
        let file = file.replacen("<svg", &format!("<symbol id=\"icon-{name}\""), 1);
        let file = file.replace("</svg>", "</symbol>");
        // They take the color of the text beside them.
        let file = file.replace("\"black\"", "\"currentColor\"");
        let words: Vec<&str> = file.split_whitespace().collect();
        all.push_str(&words.join(" "));
    }
    all.push_str("</svg>");
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_icon_is_in_the_page_once() {
        let sprite = sprite();
        let files = files();
        assert_eq!(sprite.matches("<symbol ").count(), files.len());
        assert_eq!(sprite.matches("</symbol>").count(), files.len());
        for (name, file) in files {
            let id = Icon(name).address().replacen('#', "id=\"", 1) + "\"";
            assert_eq!(sprite.matches(&id).count(), 1, "{name}");
            assert!(file.contains("viewBox="), "{name}");
        }
    }

    /// The policy forbids inline styles, and a theme changes every color.
    #[test]
    fn icons_bring_no_color_no_style_and_no_script() {
        let sprite = sprite();
        for bad in ["black", "style", "#", "<script", "href", "http", "url("] {
            assert!(!sprite.contains(bad), "{bad}");
        }
    }
}
