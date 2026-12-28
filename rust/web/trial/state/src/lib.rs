//! What both renderers draw. Neither has rules of its own, so a difference in
//! the results comes from the renderer.
use aulora_tokens::Scheme;
use serde_json::json;

pub const MESSAGES: usize = 10_000;
pub const SECTIONS: usize = 60;
pub const EMAIL: &str = "eli@example.test";
pub const PASSWORD: &str = "synthetic-password";
pub const WRONG: &str = "That email and password don't match.";
pub const DOCUMENT: &str = "Ridgeline field guide";
const ME: &str = "Eli Rowan";

/// Short, long, multi-line, right-to-left and CJK, so that heights and shaping vary.
const BODIES: [&str; 9] = [
    "Looks good!",
    "I updated the route labels and moved the legend below the map.",
    "The elevation profile is easier to follow now. The little switchbacks above the lake are still hard to read on a phone, especially in bright sunlight.",
    "Can we make one more pass at the trailhead signs?",
    "Let’s check the northern loop with the guides. We should pack spare batteries and a paper copy of the chart. I’ll take a route recording for the elevation comparison and share it after the hike.",
    "Packing list:\n1. Paper map\n2. Spare batteries\n3. Water filter",
    "北側のルートを確認しました。明日の朝に写真を送ります。",
    "الخريطة الجديدة أوضح بكثير. شكرًا لكم!",
    "Done 🏔️ 👩🏽‍🚒",
];
const AUTHORS: [&str; 5] = [
    "Mira Solen",
    "Theo Park",
    "Eli Rowan",
    "Nina Vale",
    "Liv Chen",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub author: &'static str,
    pub time: String,
    pub body: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    SignIn,
    Chat,
    Document,
}

pub struct Trial {
    pub screen: Screen,
    pub scheme: Scheme,
    pub channel: usize,
    pub messages: Vec<Message>,
    pub problem: Option<&'static str>,
    /// What a live region says next.
    pub announcement: String,
}

pub fn channels() -> impl Iterator<Item = &'static str> {
    aulora_chat::DIRECTORY.iter().map(|c| c.title)
}

pub fn section(index: usize) -> (String, [&'static str; 3]) {
    let body = |offset| BODIES[1 + (index + offset) % 4];
    (
        format!("Section {}", index + 1),
        [body(0), body(1), body(2)],
    )
}

fn history() -> Vec<Message> {
    let mut seed = 0xA010_2026_u32;
    (0..MESSAGES)
        .map(|i| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            Message {
                author: AUTHORS[(seed >> 24) as usize % AUTHORS.len()],
                time: format!("{:02}:{:02}", i / 60 % 24, i % 60),
                body: BODIES[(seed >> 12) as usize % BODIES.len()].into(),
            }
        })
        .collect()
}

impl Trial {
    /// Starts from an address such as `/?theme=light#chat`.
    pub fn new(query: &str, hash: &str) -> Self {
        Self {
            screen: match hash {
                "#chat" => Screen::Chat,
                "#document" => Screen::Document,
                _ => Screen::SignIn,
            },
            scheme: if query.contains("theme=light") {
                Scheme::Light
            } else {
                Scheme::Dark
            },
            channel: 0,
            messages: history(),
            problem: None,
            announcement: String::new(),
        }
    }

    pub fn title(&self) -> &'static str {
        aulora_chat::DIRECTORY[self.channel].title
    }

    pub fn sign_in(&mut self, email: &str, password: &str) -> bool {
        let ok = email.trim() == EMAIL && password == PASSWORD;
        self.problem = (!ok).then_some(WRONG);
        if ok {
            self.screen = Screen::Chat;
        }
        ok
    }

    pub fn open(&mut self, channel: usize) {
        if channel < aulora_chat::DIRECTORY.len() {
            self.channel = channel;
        }
    }

    /// Whether the text was sent. The caller then clears its field.
    pub fn send(&mut self, body: &str) -> bool {
        let body = body.trim();
        if body.is_empty() {
            return false;
        }
        self.announcement = format!("{ME}: {body}");
        self.messages.push(Message {
            author: ME,
            time: "now".into(),
            body: body.into(),
        });
        true
    }

    /// What the tests read where a renderer shows nothing that they can query.
    pub fn probe(&self, draft: &str, composing: bool, scroll_top: f64) -> String {
        json!({
            "screen": format!("{:?}", self.screen),
            "scheme": format!("{:?}", self.scheme),
            "channel": self.title(),
            "messages": self.messages.len(),
            "last": self.messages.last().map(|m| &m.body),
            "problem": self.problem,
            "draft": draft,
            "composing": composing,
            "scrollTop": scroll_top,
        })
        .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_picks_the_screen_and_theme() {
        let trial = Trial::new("?theme=light", "#chat");
        assert_eq!((trial.screen, trial.scheme), (Screen::Chat, Scheme::Light));
        assert_eq!(trial.messages.len(), MESSAGES);
        assert_eq!(Trial::new("", "").screen, Screen::SignIn);
    }

    #[test]
    fn only_the_right_password_signs_in() {
        let mut trial = Trial::new("", "");
        assert!(!trial.sign_in(EMAIL, "no"));
        assert_eq!((trial.screen, trial.problem), (Screen::SignIn, Some(WRONG)));
        assert!(trial.sign_in(EMAIL, PASSWORD));
        assert_eq!((trial.screen, trial.problem), (Screen::Chat, None));
    }

    #[test]
    fn a_blank_message_is_not_sent() {
        let mut trial = Trial::new("", "#chat");
        assert!(!trial.send(" \n"));
        assert!(trial.send(" こんにちは "));
        assert_eq!(trial.messages.last().unwrap().body, "こんにちは");
        assert_eq!(trial.messages.len(), MESSAGES + 1);
    }
}
