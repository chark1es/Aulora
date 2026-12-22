//! Original artwork and controls from the Ember Loam mockup.
use gpui::*;
use std::{
    borrow::Cow,
    sync::{Arc, LazyLock},
};

pub fn fonts(cx: &App) {
    cx.text_system()
        .add_fonts(vec![
            Cow::Borrowed(include_bytes!("../assets/fonts/dmsans-400.ttf").as_slice()),
            Cow::Borrowed(include_bytes!("../assets/fonts/dmsans-500.ttf").as_slice()),
            Cow::Borrowed(include_bytes!("../assets/fonts/dmsans-600.ttf").as_slice()),
            Cow::Borrowed(include_bytes!("../assets/fonts/dmsans-700.ttf").as_slice()),
            Cow::Borrowed(include_bytes!("../assets/fonts/spacegrotesk-400.ttf").as_slice()),
            Cow::Borrowed(include_bytes!("../assets/fonts/spacegrotesk-500.ttf").as_slice()),
            Cow::Borrowed(include_bytes!("../assets/fonts/spacegrotesk-600.ttf").as_slice()),
            Cow::Borrowed(include_bytes!("../assets/fonts/spacegrotesk-700.ttf").as_slice()),
        ])
        .expect("bundled Ember Loam fonts");
}
fn editing_icon(name: &str) -> &'static [u8] {
    match name {
        "type" => include_bytes!("../assets/type.svg"),
        "send" => include_bytes!("../assets/send.svg"),
        "comment" => include_bytes!("../assets/comment.svg"),
        "undo" => include_bytes!("../assets/undo.svg"),
        "redo" => include_bytes!("../assets/redo.svg"),
        "bold" => include_bytes!("../assets/bold.svg"),
        "italic" => include_bytes!("../assets/italic.svg"),
        "under" => include_bytes!("../assets/under.svg"),
        "link" => include_bytes!("../assets/link.svg"),
        "list" => include_bytes!("../assets/list.svg"),
        "align" => include_bytes!("../assets/align.svg"),
        "pen" => include_bytes!("../assets/pen.svg"),
        "check" => include_bytes!("../assets/check.svg"),
        "cloud" => include_bytes!("../assets/cloud.svg"),
        _ => panic!("unknown icon {name}"),
    }
}
pub fn icon(name: &str) -> Svg {
    let bytes: &[u8] = match name {
        "side" => include_bytes!("../assets/side.svg"),
        "split" => include_bytes!("../assets/split.svg"),
        "left" => include_bytes!("../assets/left.svg"),
        "right" => include_bytes!("../assets/right.svg"),
        "down" => include_bytes!("../assets/down.svg"),
        "up" => include_bytes!("../assets/up.svg"),
        "switch" => include_bytes!("../assets/switch.svg"),
        "minus" => include_bytes!("../assets/minus.svg"),
        "maximize" => include_bytes!("../assets/maximize.svg"),
        "x" => include_bytes!("../assets/x.svg"),
        "search" => include_bytes!("../assets/search.svg"),
        "bell" => include_bytes!("../assets/bell.svg"),
        "chat" => include_bytes!("../assets/chat.svg"),
        "video" => include_bytes!("../assets/video.svg"),
        "board" => include_bytes!("../assets/board.svg"),
        "notes" => include_bytes!("../assets/notes.svg"),
        "github" => include_bytes!("../assets/github.svg"),
        "calendar" => include_bytes!("../assets/calendar.svg"),
        "storage" => include_bytes!("../assets/storage.svg"),
        "hash" => include_bytes!("../assets/hash.svg"),
        "lock" => include_bytes!("../assets/lock.svg"),
        "plus" => include_bytes!("../assets/plus.svg"),
        "wave" => include_bytes!("../assets/wave.svg"),
        "mic" => include_bytes!("../assets/mic.svg"),
        "hangup" => include_bytes!("../assets/hangup.svg"),
        "headphones" => include_bytes!("../assets/headphones.svg"),
        "settings" => include_bytes!("../assets/settings.svg"),
        "people" => include_bytes!("../assets/people.svg"),
        "pin" => include_bytes!("../assets/pin.svg"),
        "more" => include_bytes!("../assets/more.svg"),
        "download" => include_bytes!("../assets/download.svg"),
        "smile" => include_bytes!("../assets/smile.svg"),
        "react" => include_bytes!("../assets/react.svg"),
        "reply" => include_bytes!("../assets/reply.svg"),
        "at" => include_bytes!("../assets/at.svg"),
        _ => editing_icon(name),
    };
    svg()
        .data(bytes)
        .text_color(gpui::rgb(aulora_tokens::RAIL_TEXT.0))
        .size(px(16.))
        .flex_none()
}

pub fn art(name: &str) -> Img {
    macro_rules! cached {
        ($name:literal) => {{
            static IMAGE: LazyLock<Arc<Image>> = LazyLock::new(|| {
                Arc::new(Image::from_bytes(
                    ImageFormat::Svg,
                    include_bytes!(concat!("../assets/", $name, ".svg")).to_vec(),
                ))
            });
            IMAGE.clone()
        }};
    }
    let image = match name {
        "aulora" => cached!("aulora"),
        "mira" => cached!("mira"),
        "nina" => cached!("nina"),
        "eli" => cached!("eli"),
        "theo" => cached!("theo"),
        "liv" => cached!("liv"),
        "valley" => cached!("valley"),
        "heart" => cached!("heart"),
        "flame" => cached!("flame"),
        "eyes" => cached!("eyes"),
        _ => panic!("unknown artwork {name}"),
    };
    img(image).object_fit(ObjectFit::Cover).flex_none()
}
