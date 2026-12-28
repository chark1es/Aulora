//! The one list of keyboard commands. Dispatch, menus, tooltips and the
//! shortcut settings all read it, so a label never names a key that does
//! something else. Chords are written as GPUI writes keystrokes, such as
//! `ctrl-shift-t`, with `cmd` for the macOS Command key.
use std::{collections::HashMap, fmt, str::FromStr};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Platform {
    Mac,
    Windows,
    Linux,
}
impl Platform {
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

/// An exact set of modifiers and one key. An extra modifier never matches.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Chord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub cmd: bool,
    pub key: String,
}

impl FromStr for Chord {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        let mut chord = Self {
            ctrl: false,
            alt: false,
            shift: false,
            cmd: false,
            key: String::new(),
        };
        let mut rest = s;
        // The key can itself be a hyphen, as in `ctrl--`.
        while let Some((word, tail)) = rest.split_once('-').filter(|(_, tail)| !tail.is_empty()) {
            let held = match word {
                "ctrl" => &mut chord.ctrl,
                "alt" => &mut chord.alt,
                "shift" => &mut chord.shift,
                "cmd" => &mut chord.cmd,
                _ => break,
            };
            if std::mem::replace(held, true) {
                return Err(());
            }
            rest = tail;
        }
        let known = rest.chars().count() == 1 || NAMED.iter().any(|(name, _)| *name == rest);
        if !known || rest.contains(|c: char| c.is_whitespace() || c.is_uppercase()) {
            return Err(());
        }
        chord.key = rest.to_owned();
        Ok(chord)
    }
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (held, name) in [
            (self.ctrl, "ctrl-"),
            (self.alt, "alt-"),
            (self.shift, "shift-"),
            (self.cmd, "cmd-"),
        ] {
            if held {
                f.write_str(name)?;
            }
        }
        f.write_str(&self.key)
    }
}

/// Keys with a name of their own, and how a label shows them.
const NAMED: [(&str, &str); 28] = [
    ("tab", "Tab"),
    ("enter", "Enter"),
    ("escape", "Esc"),
    ("space", "Space"),
    ("backspace", "Backspace"),
    ("delete", "Delete"),
    ("left", "←"),
    ("right", "→"),
    ("up", "↑"),
    ("down", "↓"),
    ("home", "Home"),
    ("end", "End"),
    ("pageup", "Page Up"),
    ("pagedown", "Page Down"),
    ("insert", "Insert"),
    ("f1", "F1"),
    ("f2", "F2"),
    ("f3", "F3"),
    ("f4", "F4"),
    ("f5", "F5"),
    ("f6", "F6"),
    ("f7", "F7"),
    ("f8", "F8"),
    ("f9", "F9"),
    ("f10", "F10"),
    ("f11", "F11"),
    ("f12", "F12"),
    ("menu", "Menu"),
];
/// What Shift makes of the digits and symbols, on a US keyboard.
const US: [(&str, &str); 21] = [
    ("1", "!"),
    ("2", "@"),
    ("3", "#"),
    ("4", "$"),
    ("5", "%"),
    ("6", "^"),
    ("7", "&"),
    ("8", "*"),
    ("9", "("),
    ("0", ")"),
    ("-", "_"),
    ("=", "+"),
    ("[", "{"),
    ("]", "}"),
    ("\\", "|"),
    (";", ":"),
    ("'", "\""),
    ("`", "~"),
    (",", "<"),
    (".", ">"),
    ("/", "?"),
];

/// The British keyboard. Linux names a symbol outside ASCII by its keysym.
const UK: [(&str, &str); 20] = [
    ("1", "!"),
    ("2", "\""),
    ("3", "sterling"),
    ("4", "$"),
    ("5", "%"),
    ("6", "^"),
    ("7", "&"),
    ("8", "*"),
    ("9", "("),
    ("0", ")"),
    ("-", "_"),
    ("=", "+"),
    ("[", "{"),
    ("]", "}"),
    ("\\", "|"),
    (";", ":"),
    ("'", "@"),
    (",", "<"),
    (".", ">"),
    ("/", "?"),
];
const GERMAN: [(&str, &str); 15] = [
    ("1", "!"),
    ("2", "\""),
    ("3", "section"),
    ("4", "$"),
    ("5", "%"),
    ("6", "&"),
    ("7", "/"),
    ("8", "("),
    ("9", ")"),
    ("0", "="),
    ("-", "_"),
    ("+", "*"),
    ("#", "'"),
    (",", ";"),
    (".", ":"),
];

/// What Shift makes of the digits and symbols on the keyboard in use. A key
/// press names only the symbol, and that is on another key in each country.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shifted(Vec<(String, String)>);

impl Default for Shifted {
    fn default() -> Self {
        Self::of(&US)
    }
}

impl Shifted {
    fn of(pairs: &[(&str, &str)]) -> Self {
        let pairs = pairs.iter();
        Self(pairs.map(|(a, b)| ((*a).into(), (*b).into())).collect())
    }

    /// Asks `shift` for each digit and symbol. Without any answer the platform
    /// doesn't know, and this is the US keyboard.
    pub fn ask(shift: impl Fn(&str) -> Option<String>) -> Self {
        let keys = US.iter().map(|(plain, _)| *plain);
        let pairs = keys.filter_map(|plain| {
            // French digits are the shifted ones, so Shift adds nothing.
            let symbol = shift(plain).filter(|symbol| symbol != plain)?;
            Some((plain.to_owned(), symbol))
        });
        let pairs: Vec<_> = pairs.collect();
        if pairs.is_empty() {
            Self::default()
        } else {
            Self(pairs)
        }
    }

    /// By the name that Linux has for the layout. On one that isn't known here,
    /// Shift with a digit does nothing, which is better than the wrong thing.
    pub fn named(layout: &str) -> Self {
        match layout {
            "" | "unknown" | "Chinese" | "Korean" | "Polish" => Self::default(),
            "English (UK)" => Self::of(&UK),
            "English (programmer Dvorak)" => Self(Vec::new()),
            _ if layout.starts_with("English (") => Self::default(),
            "German" | "German (no dead keys)" | "German (Austria)" => Self::of(&GERMAN),
            _ => Self(Vec::new()),
        }
    }
}

impl Chord {
    /// The chord as a key press reports it. Every platform reports Shift with a
    /// digit or symbol as the shifted symbol, and Shift as not held.
    fn pressed(&self, shifted: &Shifted) -> Self {
        let Shifted(shifted) = shifted;
        let symbol = shifted.iter().find(|(plain, _)| *plain == self.key);
        match symbol {
            Some((_, symbol)) if self.shift => Self {
                shift: false,
                key: symbol.clone(),
                ..self.clone()
            },
            // Some tables write the symbol together with Shift, and Linux keeps
            // Shift with a symbol that it calls by its keysym's name.
            _ if self.shift && shifted.iter().any(|(_, symbol)| *symbol == self.key) => Self {
                shift: false,
                ..self.clone()
            },
            _ => self.clone(),
        }
    }

    /// How the platform's own menus write it, such as `⇧⌘T` or `Ctrl+Shift+T`.
    pub fn label(&self, platform: Platform) -> String {
        let key = NAMED
            .iter()
            .find(|(name, _)| *name == self.key)
            .map_or_else(|| self.key.to_uppercase(), |(_, label)| (*label).to_owned());
        let mut label = String::new();
        let mac = platform == Platform::Mac;
        for (held, symbol, name) in [
            (self.ctrl, "⌃", "Ctrl+"),
            (self.alt, "⌥", "Alt+"),
            (self.shift, "⇧", "Shift+"),
            (self.cmd, "⌘", "Super+"),
        ] {
            if held {
                label.push_str(if mac { symbol } else { name });
            }
        }
        label + &key
    }

    /// Chords the system or an input method takes, or that type a character.
    fn reserved(&self, platform: Platform) -> bool {
        let is = |chord: &str| chord.parse().as_ref() == Ok(self);
        let function = self.key.starts_with('f') && self.key.len() > 1;
        match platform {
            Platform::Windows => {
                self.cmd || (self.ctrl && self.alt) || is("alt-f4") || is("alt-space")
            }
            Platform::Linux => self.cmd || is("ctrl-shift-u") || is("ctrl-.") || is("ctrl-;"),
            Platform::Mac => {
                ["cmd-tab", "cmd-space", "ctrl-space", "cmd-`"]
                    .into_iter()
                    .chain(["shift-cmd-3", "shift-cmd-4", "shift-cmd-5"])
                    .any(is)
                    || (function && !self.alt && !self.cmd && !self.shift)
            }
        }
    }
}

/// Keys that every field has for its text, or a page for what someone writes there, on each
/// platform. A command with one of them would run instead, so nobody could copy any more.
/// They are held together with Ctrl or Command.
const WRITING: [&str; 10] = ["a", "b", "c", "i", "s", "v", "x", "y", "z", "enter"];
const MOVING: [&str; 8] = [
    "left",
    "right",
    "up",
    "down",
    "home",
    "end",
    "backspace",
    "delete",
];

impl Chord {
    /// Whether these keys are for writing. See [`WRITING`].
    fn writes(&self, platform: Platform) -> bool {
        let is = |keys: &[&str]| keys.contains(&self.key.as_str());
        let mac = platform == Platform::Mac;
        let (held, other) = if mac {
            (self.cmd, self.ctrl)
        } else {
            (self.ctrl, self.cmd)
        };
        let only_held = held && !other && !self.alt;
        // Whole words, which a Mac goes over with Option.
        let words = mac && self.alt && !self.cmd && !self.ctrl;
        (only_held && !self.shift && is(&WRITING))
            || (only_held && self.shift && self.key == "z")
            || ((only_held || words) && is(&MOVING))
    }
}

/// A command and the chords it starts with on each platform.
#[derive(Debug)]
pub struct Command {
    pub id: &'static str,
    /// As menus and settings show it.
    pub label: &'static str,
    mac: &'static [&'static str],
    others: &'static [&'static str],
}

const fn command(
    id: &'static str,
    label: &'static str,
    mac: &'static [&'static str],
    others: &'static [&'static str],
) -> Command {
    Command {
        id,
        label,
        mac,
        others,
    }
}

/// The shortcut table of 01g. The first chord is the one labels show.
pub static COMMANDS: &[Command] = &[
    command(
        "jump",
        "Jump to…",
        &["cmd-k", "shift-cmd-k"],
        &["ctrl-k", "ctrl-shift-k"],
    ),
    command("new-tab", "New Tab", &["cmd-t"], &["ctrl-t"]),
    command(
        "search",
        "Search Workspace",
        &["shift-cmd-f"],
        &["ctrl-shift-f"],
    ),
    command("find", "Find", &["cmd-f"], &["ctrl-f"]),
    command("find-next", "Find Next", &["cmd-g"], &["f3"]),
    command(
        "find-previous",
        "Find Previous",
        &["shift-cmd-g"],
        &["shift-f3"],
    ),
    command("tab-1", "Tab 1", &["cmd-1"], &["alt-1"]),
    command("tab-2", "Tab 2", &["cmd-2"], &["alt-2"]),
    command("tab-3", "Tab 3", &["cmd-3"], &["alt-3"]),
    command("tab-4", "Tab 4", &["cmd-4"], &["alt-4"]),
    command("tab-5", "Tab 5", &["cmd-5"], &["alt-5"]),
    command("tab-6", "Tab 6", &["cmd-6"], &["alt-6"]),
    command("tab-7", "Tab 7", &["cmd-7"], &["alt-7"]),
    command("tab-8", "Tab 8", &["cmd-8"], &["alt-8"]),
    command("last-tab", "Last Tab", &["cmd-9"], &["alt-9"]),
    command(
        "next-tab",
        "Next Tab",
        &["ctrl-tab", "shift-cmd-]"],
        &["ctrl-tab", "ctrl-pagedown"],
    ),
    command(
        "previous-tab",
        "Previous Tab",
        &["ctrl-shift-tab", "shift-cmd-["],
        &["ctrl-shift-tab", "ctrl-pageup"],
    ),
    command("close-tab", "Close Tab", &["cmd-w"], &["ctrl-w"]),
    command(
        "reopen-tab",
        "Reopen Closed Tab",
        &["shift-cmd-t"],
        &["ctrl-shift-t"],
    ),
    command(
        "move-tab",
        "Move Tab to New Window",
        &["shift-cmd-n"],
        &["ctrl-shift-n"],
    ),
    command(
        "other-pane",
        "Show in the Other Pane",
        &["cmd-\\"],
        &["ctrl-\\"],
    ),
    command("next-pane", "Next Pane", &["alt-cmd-right", "f6"], &["f6"]),
    command(
        "previous-pane",
        "Previous Pane",
        &["alt-cmd-left", "shift-f6"],
        &["shift-f6"],
    ),
    // These wait in the menus and in Jump for a shortcut of the reader's own.
    command("split-left", "Split Left", &[], &[]),
    command("split-right", "Split Right", &[], &[]),
    command("pane-left", "Move Tab to Left Pane", &[], &[]),
    command("pane-right", "Move Tab to Right Pane", &[], &[]),
    command("feature-1", "Chat & Calls", &["alt-cmd-1"], &["ctrl-1"]),
    command("feature-2", "Meetings", &["alt-cmd-2"], &["ctrl-2"]),
    command("feature-3", "Board", &["alt-cmd-3"], &["ctrl-3"]),
    command("feature-4", "Notes", &["alt-cmd-4"], &["ctrl-4"]),
    command("feature-5", "GitHub", &["alt-cmd-5"], &["ctrl-5"]),
    command("feature-6", "Calendar", &["alt-cmd-6"], &["ctrl-6"]),
    command("feature-7", "Drive", &["alt-cmd-7"], &["ctrl-7"]),
    command("server-1", "Server 1", &["ctrl-cmd-1"], &["ctrl-shift-1"]),
    command("server-2", "Server 2", &["ctrl-cmd-2"], &["ctrl-shift-2"]),
    command("server-3", "Server 3", &["ctrl-cmd-3"], &["ctrl-shift-3"]),
    command("server-4", "Server 4", &["ctrl-cmd-4"], &["ctrl-shift-4"]),
    command("server-5", "Server 5", &["ctrl-cmd-5"], &["ctrl-shift-5"]),
    command("server-6", "Server 6", &["ctrl-cmd-6"], &["ctrl-shift-6"]),
    command("server-7", "Server 7", &["ctrl-cmd-7"], &["ctrl-shift-7"]),
    command("server-8", "Server 8", &["ctrl-cmd-8"], &["ctrl-shift-8"]),
    command("server-9", "Server 9", &["ctrl-cmd-9"], &["ctrl-shift-9"]),
    command("back", "Back", &["cmd-["], &["alt-left"]),
    command("forward", "Forward", &["cmd-]"], &["alt-right"]),
    command("mute", "Mute", &["shift-cmd-m"], &["ctrl-shift-m"]),
    command("deafen", "Deafen", &["shift-cmd-d"], &["ctrl-shift-d"]),
    command("settings", "Settings…", &["cmd-,"], &["ctrl-,"]),
    command(
        "text-larger",
        "Larger Text",
        &["cmd-=", "cmd-+", "shift-cmd-+"],
        &["ctrl-=", "ctrl-+", "ctrl-shift-+", "ctrl-shift-="],
    ),
    command("text-smaller", "Smaller Text", &["cmd--"], &["ctrl--"]),
    command("text-reset", "Actual Size", &["cmd-0"], &["ctrl-0"]),
    command("full-screen", "Full Screen", &["ctrl-cmd-f"], &["f11"]),
    command("quit", "Quit Aulora", &["cmd-q"], &["ctrl-q"]),
    command("diagnostics", "Diagnostics", &[], &[]),
    command("updates", "Updates", &[], &[]),
];
/// Explorer's own search key, which Microsoft Pinyin leaves alone.
const WINDOWS_SEARCH: &str = "ctrl-e";

/// Why a chord can't be given to a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    UnknownCommand,
    /// It would type text, or it moves around everywhere.
    NeedsModifier,
    /// The system or an input method takes it.
    Reserved,
    /// Fields and pages need it, such as for copying.
    Writing,
    /// This other command has it.
    Taken(&'static str),
}

/// The chords in force: the defaults, with the reader's own on top.
#[derive(Clone, Debug)]
pub struct Keymap {
    platform: Platform,
    shifted: Shifted,
    /// By what a key press reports. See [`Chord::pressed`].
    chords: HashMap<Chord, &'static str>,
    /// Only what differs from the defaults. `None` is no shortcut at all.
    custom: HashMap<&'static str, Option<Chord>>,
}

impl Default for Keymap {
    fn default() -> Self {
        Self::new(Platform::current())
    }
}

impl Keymap {
    pub fn new(platform: Platform) -> Self {
        let mut keymap = Self {
            platform,
            shifted: Shifted::default(),
            chords: HashMap::new(),
            custom: HashMap::new(),
        };
        keymap.rebuild();
        keymap
    }

    fn defaults(&self, command: &Command) -> Vec<Chord> {
        let texts = if self.platform == Platform::Mac {
            command.mac
        } else {
            command.others
        };
        let extra = (self.platform == Platform::Windows && command.id == "search")
            .then_some(WINDOWS_SEARCH);
        texts
            .iter()
            .copied()
            .chain(extra)
            .filter_map(|text| text.parse().ok())
            .collect()
    }

    fn rebuild(&mut self) {
        let mut chords = HashMap::new();
        let all = COMMANDS.iter().flat_map(|command| {
            let own = self.chords_of(command).into_iter();
            own.map(|chord| (chord, command.id))
        });
        // On some keyboards a symbol with a key of its own is also a digit's
        // with Shift. Its own key comes first.
        let (with_shift, plain): (Vec<_>, Vec<_>) = all.partition(|(chord, _)| chord.shift);
        for (chord, id) in plain.into_iter().chain(with_shift) {
            chords.entry(chord.pressed(&self.shifted)).or_insert(id);
        }
        self.chords = chords;
    }

    /// The defaults on the same keyboard.
    pub fn fresh(&self) -> Self {
        let mut keymap = Self::new(self.platform);
        keymap.set_shifted(self.shifted.clone());
        keymap
    }

    /// Follows the keyboard layout.
    pub fn set_shifted(&mut self, shifted: Shifted) {
        if self.shifted != shifted {
            self.shifted = shifted;
            self.rebuild();
        }
    }

    fn chords_of(&self, command: &Command) -> Vec<Chord> {
        match self.custom.get(command.id) {
            Some(chord) => chord.iter().cloned().collect(),
            None => self.defaults(command),
        }
    }

    /// The command for exactly these keys.
    pub fn command(&self, chord: &Chord) -> Option<&'static str> {
        self.chords.get(&chord.pressed(&self.shifted)).copied()
    }

    /// The first chord of a command, which is the one to show.
    pub fn chord(&self, id: &str) -> Option<Chord> {
        let command = COMMANDS.iter().find(|command| command.id == id)?;
        self.chords_of(command).into_iter().next()
    }

    /// The command's shortcut for a label, or an empty string without one.
    pub fn label(&self, id: &str) -> String {
        self.chord(id)
            .map(|chord| chord.label(self.platform))
            .unwrap_or_default()
    }

    /// What somebody has just pressed, as a label names it: Shift with the digit, and not the
    /// symbol that a key press reports. Nothing for a key that no shortcut can have, such as one
    /// for the volume.
    pub fn recorded(&self, pressed: &Chord) -> Option<Chord> {
        let Shifted(pairs) = &self.shifted;
        // A symbol with a key of its own is that key, as in `rebuild`.
        let has_key = pairs.iter().any(|(plain, _)| *plain == pressed.key);
        let under = pairs.iter().find(|(_, symbol)| *symbol == pressed.key);
        let chord = match under.filter(|_| !has_key) {
            Some((plain, _)) => Chord {
                shift: true,
                key: plain.clone(),
                ..pressed.clone()
            },
            None => pressed.clone(),
        };
        // It is stored as text.
        let again = chord.to_string().parse().ok();
        again.filter(|again| *again == chord)
    }

    /// Whether somebody has changed this command's shortcut, or taken it away.
    pub fn is_changed(&self, id: &str) -> bool {
        self.custom.contains_key(id)
    }

    /// The shortcut that a command has by itself, for a label.
    pub fn usual(&self, id: &str) -> String {
        let command = COMMANDS.iter().find(|command| command.id == id);
        let first = command.and_then(|command| self.defaults(command).into_iter().next());
        first.map_or_else(String::new, |chord| chord.label(self.platform))
    }

    /// Gives a command its only chord, or none. Its usual one is no change, and brings the
    /// others back that it has beside that one.
    pub fn rebind(&mut self, id: &str, chord: Option<Chord>) -> Result<(), Refused> {
        let command = COMMANDS
            .iter()
            .find(|command| command.id == id)
            .ok_or(Refused::UnknownCommand)?;
        if let Some(chord) = &chord {
            let function = chord.key.starts_with('f') && chord.key.len() > 1;
            let plain = !chord.ctrl && !chord.alt && !chord.cmd;
            // This also keeps Tab, Enter, Escape and the arrows as they are.
            if plain && !function {
                return Err(Refused::NeedsModifier);
            }
            if chord.reserved(self.platform) {
                return Err(Refused::Reserved);
            }
            if chord.writes(self.platform) {
                return Err(Refused::Writing);
            }
            if let Some(owner) = self.command(chord).filter(|owner| *owner != command.id) {
                return Err(Refused::Taken(owner));
            }
            if self.defaults(command).first() == Some(chord) && self.reset(id).is_ok() {
                return Ok(());
            }
        }
        self.custom.insert(command.id, chord);
        self.rebuild();
        Ok(())
    }

    /// Back to the default chords, unless another command has taken one.
    pub fn reset(&mut self, id: &str) -> Result<(), Refused> {
        let command = COMMANDS
            .iter()
            .find(|command| command.id == id)
            .ok_or(Refused::UnknownCommand)?;
        let taken = self
            .defaults(command)
            .iter()
            .find_map(|chord| self.command(chord).filter(|owner| *owner != command.id));
        if let Some(owner) = taken {
            return Err(Refused::Taken(owner));
        }
        self.custom.remove(command.id);
        self.rebuild();
        Ok(())
    }

    /// One `command chord` line for each change, for the preferences file.
    pub fn changes(&self) -> String {
        let mut lines: Vec<_> = self
            .custom
            .iter()
            .map(|(id, chord)| match chord {
                Some(chord) => format!("{id} {chord}\n"),
                None => format!("{id} none\n"),
            })
            .collect();
        lines.sort();
        lines.concat()
    }

    /// Applies saved changes. A line this version can't use, such as one for
    /// a command it lacks, keeps the default. The rest still applies.
    pub fn apply(&mut self, changes: &str) {
        let parsed: Vec<_> = changes
            .lines()
            .filter_map(|line| {
                let (id, chord) = line.split_once(' ')?;
                match chord {
                    "none" => Some((id, None)),
                    chord => Some((id, Some(chord.parse().ok()?))),
                }
            })
            .collect();
        // Two commands may have swapped chords, so free the old ones first.
        for (id, _) in &parsed {
            let _ = self.rebind(id, None);
        }
        for (id, chord) in parsed {
            if chord.is_some() && self.rebind(id, chord).is_err() {
                let _ = self.reset(id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const ALL: [Platform; 3] = [Platform::Mac, Platform::Windows, Platform::Linux];
    fn chord(text: &str) -> Chord {
        text.parse().unwrap()
    }

    #[test]
    fn defaults_are_valid_unique_and_free_of_system_chords() {
        let ids: HashSet<_> = COMMANDS.iter().map(|command| command.id).collect();
        assert_eq!(ids.len(), COMMANDS.len());
        for platform in ALL {
            let keymap = Keymap::new(platform);
            let mut seen = HashMap::new();
            for command in COMMANDS {
                let texts = if platform == Platform::Mac {
                    command.mac
                } else {
                    command.others
                };
                let chords = keymap.defaults(command);
                assert!(
                    chords.len() >= texts.len(),
                    "{} has a bad chord",
                    command.id
                );
                for chord in chords {
                    // I-14 keeps F6 on macOS for the replay, where readers can
                    // still press Fn.
                    let replay = platform == Platform::Mac && chord.key == "f6";
                    assert!(replay || !chord.reserved(platform), "{chord} {platform:?}");
                    assert!(!chord.writes(platform), "{chord} {platform:?}");
                    assert_eq!(keymap.command(&chord), Some(command.id));
                    // One key press can be written in two ways.
                    let other = seen.insert(chord.pressed(&keymap.shifted), command.id);
                    assert!(other.is_none_or(|id| id == command.id), "{chord}");
                }
            }
        }
    }

    /// The digits and symbols as GPUI reports them on a US keyboard.
    #[test]
    fn shifted_digits_and_symbols_arrive_as_their_symbol() {
        for platform in [Platform::Windows, Platform::Linux] {
            let keymap = Keymap::new(platform);
            for (n, symbol) in "!@#$%^&*(".chars().enumerate() {
                let server = format!("server-{}", n + 1);
                let pressed = chord(&format!("ctrl-{symbol}"));
                assert_eq!(keymap.command(&pressed), Some(server.as_str()));
                let label = format!("Ctrl+Shift+{}", n + 1);
                assert_eq!(keymap.label(&server), label);
            }
        }
        let mac = Keymap::new(Platform::Mac);
        assert_eq!(mac.command(&chord("cmd-{")), Some("previous-tab"));
        assert_eq!(mac.command(&chord("cmd-}")), Some("next-tab"));
        assert_eq!(mac.command(&chord("cmd-+")), Some("text-larger"));
        // Both ways to write it are the same key press.
        let mut linux = Keymap::new(Platform::Linux);
        let taken = Err(Refused::Taken("server-1"));
        assert_eq!(linux.rebind("find", Some(chord("ctrl-!"))), taken);
        // Letters and named keys keep their Shift.
        assert_eq!(linux.command(&chord("ctrl-t")), Some("new-tab"));
        assert_eq!(linux.command(&chord("ctrl-shift-t")), Some("reopen-tab"));
    }

    /// `&` is over 7 on a US keyboard and over 6 on a German one.
    #[test]
    fn shifted_digits_follow_the_keyboard_layout() {
        let servers = |shifted: Shifted, symbols: &str| -> Vec<_> {
            let mut keymap = Keymap::new(Platform::Linux);
            keymap.set_shifted(shifted);
            let keys = symbols.split(' ');
            keys.map(|key| {
                // What Linux reports for a symbol outside ASCII.
                let named = key.len() > 1 && key.is_ascii();
                let press = Chord {
                    ctrl: true,
                    alt: false,
                    shift: named,
                    cmd: false,
                    key: key.to_owned(),
                };
                let id = keymap.command(&press)?;
                id.strip_prefix("server-")?.parse::<usize>().ok()
            })
            .collect()
        };
        let all: Vec<_> = (1..=9).map(Some).collect();
        for (layout, symbols) in [
            ("English (US)", "! @ # $ % ^ & * ("),
            ("English (UK)", "! \" sterling $ % ^ & * ("),
            ("German", "! \" section $ % & / ( )"),
        ] {
            assert_eq!(servers(Shifted::named(layout), symbols), all, "{layout}");
        }
        // Any other one does nothing rather than the wrong thing.
        let unknown = servers(Shifted::named("French"), "& ! ( %");
        assert_eq!(unknown, [None; 4]);
        // Windows says it for every layout. Here `1` needs Shift itself.
        let french = Shifted::ask(|key| Some(if key == "2" { "é" } else { key }.to_owned()));
        assert_eq!(servers(french, "& 1 é"), [None, None, Some(2)]);
        assert_eq!(Shifted::ask(|_| None), Shifted::default());

        // The keys that a symbol has to itself still work.
        let mut german = Keymap::new(Platform::Linux);
        german.set_shifted(Shifted::named("German"));
        assert_eq!(german.command(&chord("ctrl-+")), Some("text-larger"));
        assert_eq!(german.command(&chord("ctrl-1")), Some("feature-1"));
        assert_eq!(german.command(&chord("ctrl-shift-t")), Some("reopen-tab"));
    }

    #[test]
    fn an_extra_modifier_never_matches() {
        let keymap = Keymap::new(Platform::Linux);
        assert_eq!(keymap.command(&chord("ctrl-w")), Some("close-tab"));
        for other in ["w", "ctrl-shift-w", "ctrl-alt-w", "ctrl-cmd-w", "cmd-w"] {
            assert_eq!(keymap.command(&chord(other)), None, "{other}");
        }
        assert_eq!(keymap.command(&chord("ctrl-e")), None);
        let windows = Keymap::new(Platform::Windows);
        assert_eq!(windows.command(&chord("ctrl-e")), Some("search"));
    }

    #[test]
    fn labels_follow_the_platform_and_the_reader() {
        let mut mac = Keymap::new(Platform::Mac);
        let mut linux = Keymap::new(Platform::Linux);
        assert_eq!(mac.label("reopen-tab"), "⇧⌘T");
        assert_eq!(linux.label("reopen-tab"), "Ctrl+Shift+T");
        assert_eq!(
            (mac.label("back"), linux.label("back")),
            ("⌘[".into(), "Alt+←".into())
        );
        assert_eq!(linux.label("text-smaller"), "Ctrl+-");
        assert_eq!(linux.label("diagnostics"), "");
        linux
            .rebind("reopen-tab", Some(chord("ctrl-alt-z")))
            .unwrap();
        mac.rebind("reopen-tab", None).unwrap();
        assert_eq!(linux.label("reopen-tab"), "Ctrl+Alt+Z");
        assert_eq!(linux.command(&chord("ctrl-shift-t")), None);
        assert_eq!(mac.label("reopen-tab"), "");
    }

    #[test]
    fn a_chord_that_could_not_work_is_refused_and_changes_nothing() {
        for (platform, text, why) in [
            (Platform::Linux, "ctrl-k", Refused::Taken("jump")),
            (Platform::Linux, "ctrl-shift-u", Refused::Reserved),
            (Platform::Linux, "cmd-j", Refused::Reserved),
            (Platform::Windows, "ctrl-alt-j", Refused::Reserved),
            (Platform::Mac, "ctrl-space", Refused::Reserved),
            (Platform::Mac, "f5", Refused::Reserved),
            (Platform::Linux, "ctrl-c", Refused::Writing),
            (Platform::Windows, "ctrl-shift-left", Refused::Writing),
            (Platform::Linux, "ctrl-enter", Refused::Writing),
            (Platform::Mac, "shift-cmd-z", Refused::Writing),
            (Platform::Mac, "alt-backspace", Refused::Writing),
            (Platform::Linux, "j", Refused::NeedsModifier),
            (Platform::Linux, "shift-j", Refused::NeedsModifier),
            (Platform::Linux, "shift-tab", Refused::NeedsModifier),
        ] {
            let mut keymap = Keymap::new(platform);
            assert_eq!(keymap.rebind("find", Some(chord(text))), Err(why), "{text}");
            assert_eq!(keymap.changes(), "");
        }
        let mut keymap = Keymap::new(Platform::Linux);
        assert_eq!(keymap.rebind("fly", None), Err(Refused::UnknownCommand));
        assert_eq!(keymap.rebind("find", Some(chord("f4"))), Ok(()));
        assert_eq!(keymap.rebind("find-next", Some(chord("ctrl-f"))), Ok(()));
        assert_eq!(keymap.reset("find"), Err(Refused::Taken("find-next")));
    }

    /// As the page for shortcuts hears them.
    #[test]
    fn what_somebody_presses_becomes_what_a_label_says() {
        let mut linux = Keymap::new(Platform::Linux);
        let record = |keymap: &Keymap, text: &str| {
            let chord = keymap.recorded(&chord(text))?;
            Some(chord.label(Platform::Linux))
        };
        for (pressed, label) in [
            ("ctrl-j", "Ctrl+J"),
            ("ctrl-shift-j", "Ctrl+Shift+J"),
            // Shift with 1, as a key press reports it.
            ("ctrl-!", "Ctrl+Shift+1"),
            ("alt-f9", "Alt+F9"),
            ("ctrl-=", "Ctrl+="),
        ] {
            assert_eq!(record(&linux, pressed).as_deref(), Some(label));
        }
        // It works afterwards, by the same keys.
        let bang = linux.recorded(&chord("alt-!")).unwrap();
        linux.rebind("find", Some(bang)).unwrap();
        assert_eq!(linux.command(&chord("alt-!")), Some("find"));
        linux.set_shifted(Shifted::named("German"));
        // Linux names this symbol, and it has no key of its own.
        let section = Chord {
            key: "section".into(),
            ..chord("ctrl-shift-j")
        };
        let label = linux.recorded(&section).map(|own| own.to_string());
        assert_eq!(label.as_deref(), Some("ctrl-shift-3"));
        // This one has.
        assert_eq!(record(&linux, "ctrl-+").as_deref(), Some("Ctrl++"));
        let volume = Chord {
            key: "audiomute".into(),
            ..chord("ctrl-j")
        };
        assert_eq!(linux.recorded(&volume), None);
    }

    #[test]
    fn the_usual_shortcut_is_no_change() {
        let mut keymap = Keymap::new(Platform::Linux);
        assert_eq!(keymap.usual("next-tab"), "Ctrl+Tab");
        assert_eq!(keymap.usual("split-left"), "");
        keymap.rebind("next-tab", Some(chord("ctrl-j"))).unwrap();
        assert!(keymap.is_changed("next-tab"));
        assert_eq!(keymap.command(&chord("ctrl-pagedown")), None);
        keymap.rebind("next-tab", Some(chord("ctrl-tab"))).unwrap();
        assert!(!keymap.is_changed("next-tab"));
        assert_eq!(keymap.command(&chord("ctrl-pagedown")), Some("next-tab"));
        assert_eq!(keymap.changes(), "");
        // Another command can have taken one of the others meanwhile.
        keymap.rebind("next-tab", None).unwrap();
        keymap.rebind("find", Some(chord("ctrl-pagedown"))).unwrap();
        keymap.rebind("next-tab", Some(chord("ctrl-tab"))).unwrap();
        assert_eq!(keymap.command(&chord("ctrl-pagedown")), Some("find"));
        assert_eq!(keymap.command(&chord("ctrl-tab")), Some("next-tab"));
    }

    #[test]
    fn changes_survive_a_restart_including_a_swap() {
        let mut keymap = Keymap::new(Platform::Linux);
        keymap.rebind("find", None).unwrap();
        keymap.rebind("jump", Some(chord("ctrl-f"))).unwrap();
        keymap.rebind("find", Some(chord("ctrl-k"))).unwrap();
        let mut restored = Keymap::new(Platform::Linux);
        restored.apply(&format!(
            "{}teleport ctrl-j\nquit nonsense chord\nmute\n",
            keymap.changes()
        ));
        assert_eq!(restored.changes(), keymap.changes());
        assert_eq!(restored.command(&chord("ctrl-f")), Some("jump"));
        assert_eq!(restored.command(&chord("ctrl-k")), Some("find"));
        assert_eq!(restored.command(&chord("ctrl-q")), Some("quit"));
    }

    #[test]
    fn chords_round_trip_and_reject_anything_else() {
        for text in ["f3", "ctrl--", "ctrl-alt-shift-cmd-pagedown", "shift-cmd-]"] {
            assert_eq!(chord(text).to_string(), text);
        }
        for bad in [
            "",
            "ctrl-",
            "ctrl-ctrl-a",
            "hyper-a",
            "ctrl-A",
            "ctrl-ab",
            "ctrl- ",
        ] {
            assert!(bad.parse::<Chord>().is_err(), "{bad:?}");
        }
    }
}
