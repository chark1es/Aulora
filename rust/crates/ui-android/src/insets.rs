//! How much of the window the system bars and the keyboard take, in pixels.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Edges {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Tells the bars from the keyboard before Android 11, which reports the bottom of both
/// as one. `stable` is how much the navigation bar takes there, keyboard or not.
pub fn apart(all: Edges, stable: i32) -> (Edges, i32) {
    let keyboard = if all.bottom > stable { all.bottom } else { 0 };
    let bars = Edges {
        bottom: all.bottom.min(stable),
        ..all
    };
    (bars, keyboard)
}

/// The padding that keeps a screen clear of `bars` and of a keyboard at the bottom
/// of a window that is `height` tall.
///
/// A keyboard can claim any height, even all of it, such as one that floats or
/// draws over the app. Whatever it claims, `room` stays for the screen below the
/// top bars. That has to be what the screen needs and no more: everything above the
/// real room is behind the keyboard.
pub fn padding(bars: Edges, keyboard: i32, height: i32, room: i32) -> Edges {
    let most = height - bars.top - room;
    Edges {
        bottom: keyboard.min(most).max(bars.bottom),
        ..bars
    }
}

/// Whether there is room for a screen's title, or only for the rest of it. The
/// title gives way so that a keyboard never squeezes the field that someone is
/// typing in. Without a keyboard it always stays.
pub fn title_fits(padding: Edges, bars: Edges, height: i32, needed: i32) -> bool {
    padding.bottom <= bars.bottom || height - padding.top - padding.bottom >= needed
}

#[cfg(test)]
mod tests {
    use super::*;

    const BARS: Edges = Edges {
        left: 0,
        top: 136,
        right: 0,
        bottom: 63,
    };

    /// 120 dp on the same screen.
    const ROOM: i32 = 315;

    #[test]
    fn older_versions_tell_the_keyboard_only_by_its_height() {
        // Without a keyboard, with one, and with the navigation bar hidden.
        assert_eq!(apart(BARS, 63), (BARS, 0));
        let open = Edges {
            bottom: 900,
            ..BARS
        };
        assert_eq!(apart(open, 63), (BARS, 900));
        let bare = Edges { bottom: 0, ..BARS };
        assert_eq!(apart(bare, 63), (bare, 0));
        // It never seems to be there when it isn't, and so the title stays.
        let (bars, keyboard) = apart(BARS, 63);
        assert!(title_fits(padding(bars, keyboard, 400, 56), bars, 400, 420));
    }

    /// A phone of 360 dp, on its side, with an ordinary keyboard of 260 dp. In dp.
    #[test]
    fn a_small_phone_on_its_side_shows_the_whole_field() {
        let bars = Edges {
            top: 24,
            bottom: 0,
            ..BARS
        };
        let field = 56;
        let left = padding(bars, 260, 360, field);
        assert_eq!(left.bottom, 260);
        assert!(360 - left.top - left.bottom >= field);
        // With the room of a reply, 28 dp of it would be behind the keyboard, and with
        // more room even the field.
        assert_eq!(padding(bars, 260, 360, 104).bottom, 232);
    }

    #[test]
    fn an_ordinary_keyboard_gets_what_it_asks_for() {
        assert_eq!(padding(BARS, 0, 2400, ROOM), BARS);
        assert_eq!(padding(BARS, 900, 2400, ROOM).bottom, 900);
        // Landscape, with less to spare. This keyboard is 260 dp tall.
        let bars = Edges {
            left: 118,
            top: 63,
            ..BARS
        };
        let expected = Edges {
            bottom: 682,
            ..bars
        };
        assert_eq!(padding(bars, 682, 1080, ROOM), expected);
        assert!(!title_fits(expected, bars, 1080, 420));
        assert!(title_fits(padding(bars, 546, 1080, ROOM), bars, 1080, 420));
        assert!(title_fits(bars, bars, 400, 420));
    }

    #[test]
    fn the_screen_keeps_its_room_whatever_a_keyboard_claims() {
        for claim in [1950, 2264, 2400, 9999, i32::MAX] {
            let left = padding(BARS, claim, 2400, ROOM);
            assert_eq!(2400 - left.top - left.bottom, ROOM, "{claim}");
            assert!(!title_fits(left, BARS, 2400, 420));
        }
        // A window too short even for that still stays clear of the bars.
        assert_eq!(padding(BARS, 2264, 500, ROOM), BARS);
        assert_eq!(padding(BARS, -5, 2400, ROOM), BARS);
    }
}
