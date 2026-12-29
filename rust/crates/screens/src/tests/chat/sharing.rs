//! What another app shares, and where it goes.

use super::*;

impl Phone {
    fn share(&mut self, text: &str, files: usize) {
        let text = (!text.is_empty()).then(|| text.to_owned());
        self.call(|client, now| client.share(text, files, now));
    }

    fn share_here(&mut self) {
        self.act(&Action::ShareIn(self.account, id("general")));
    }

    /// What the client wants to put into the field.
    fn field(&mut self) -> String {
        self.board().field.fill.unwrap_or_default()
    }

    /// The same, and the field has it then. Every app says so, and is told only of what is new.
    fn filled(&mut self) -> String {
        let text = self.field();
        self.write(&text);
        text
    }
}

#[test]
fn shared_text_goes_below_what_is_written_and_is_not_sent() {
    let mut phone = Phone::with(vec![message(1, "theo")]);
    phone.write("look:");
    phone.does("m1", Does::Choose);
    phone.share("  https://example.org/a \n", 0);
    // It lies on everything, and names only where they can write.
    let list = view(&mut phone.client);
    assert_eq!(list.shape.title, "Share in…");
    let places: Vec<_> = list.rows.iter().filter(|row| !row.is_heading).collect();
    let [place] = places[..] else {
        panic!("{places:?}")
    };
    assert_eq!(place.title, "general");
    let tap = place.tap.clone().unwrap().0;
    assert!(phone.client.is_sharing());
    phone.client.hints();
    phone.act(&tap);
    assert!(!phone.client.is_sharing());
    assert_eq!(view(&mut phone.client).shape.room, Some(phone.room()));
    assert_eq!(phone.field(), "look:\nhttps://example.org/a");
    // Whatever lay on the conversation is gone.
    assert!(phone.client.panes.open(&phone.account).len() == 1);
    // There are no files, so nobody has to add any.
    assert_eq!(phone.client.hints(), [Hint::Write(phone.room())]);
    assert!(phone.left("chat.send").is_empty());
}

#[test]
fn a_conversation_that_was_not_open_keeps_its_draft() {
    let mut phone = Phone::with(vec![]);
    phone.write("from before");
    phone.act(&Action::Back);
    phone.share("shared", 2);
    phone.share_here();
    assert_eq!(phone.field(), "from before\nshared");
    let room = phone.room();
    let hints = phone.client.hints();
    assert_eq!(hints, [Hint::Shared(room.clone()), Hint::Write(room)]);
}

#[test]
fn an_edit_makes_way_for_what_is_shared() {
    let mut phone = Phone::with(vec![message(1, "mira")]);
    phone.does("m1", Does::Edit);
    phone.write("another text");
    phone.share("shared", 0);
    phone.share_here();
    assert!(!phone.board().field.is_edit);
    assert_eq!(phone.filled(), "shared");
    // What they had changed is still there, and so it is after the app has ended.
    phone.does("m1", Does::Edit);
    assert_eq!(phone.filled(), "another text");
    phone.share("more", 0);
    phone.share_here();
    assert_eq!(phone.filled(), "shared\nmore");
    phone.pass(1_000);
    let mut phone = phone.again();
    phone.act(&Action::OpenChannel(phone.account, id("general")));
    let window = Window {
        messages: vec![message(1, "mira")],
        older: false,
        newer: false,
    };
    let data = serde_json::to_value(ChannelSnapshot { window, read: 0 }).unwrap();
    phone.hear(snapshot("chat:general", data));
    assert_eq!(phone.filled(), "shared\nmore");
    phone.does("m1", Does::Edit);
    assert_eq!(phone.filled(), "another text");
}

#[test]
fn someone_can_change_their_mind() {
    let mut phone = Phone::with(vec![]);
    phone.share("", 0);
    assert!(!phone.client.is_sharing());
    phone.share("shared", 1);
    phone.act(&Action::Back);
    assert!(!phone.client.is_sharing());
    // The conversation is still open, and has nothing of it.
    assert_eq!(view(&mut phone.client).shape.room, Some(phone.room()));
    assert_eq!(phone.field(), "");
    // A tap that comes too late does nothing.
    phone.client.hints();
    phone.share_here();
    assert!(phone.client.hints().is_empty());
}

#[test]
fn only_a_place_that_takes_files_is_offered_for_files() {
    let mut phone = Phone::with(vec![]);
    let mut general = channel("general", "text", 0);
    let send = Permissions::of(&[Permission::ViewChannel, Permission::SendMessages]);
    general["permissions"] = json!(send.bits().to_string());
    phone.hear(snapshot("workspace", workspace(&[], &[general])));
    phone.share("shared", 0);
    assert_eq!(view(&mut phone.client).rows.len(), 2);
    phone.share("shared", 1);
    let list = view(&mut phone.client);
    assert!(list.rows.is_empty());
    let said = "There is no conversation where you can add files.";
    assert_eq!(list.status.as_deref(), Some(said));
}

#[test]
fn it_waits_for_the_accounts_and_needs_one() {
    let device = Device {
        name: "Pixel 8".into(),
        platform: "android".into(),
    };
    let begin = |saved: Saved| {
        let (mut client, _) = Client::new(device.clone(), chance(), AUTHORITY);
        client.share(Some("shared".into()), 0, NOW);
        assert!(client.is_sharing() && client.view().is_none());
        client.handle(Event::Recalled(Ok(saved)), NOW);
        client
    };
    let mut client = begin(Saved {
        accounts: vec![kept("mira")],
        visit: None,
    });
    assert!(client.is_sharing());
    let list = view(&mut client);
    assert_eq!(list.shape.title, "Share in…");
    assert_eq!(list.status.as_deref(), Some("Loading…"));
    let mut client = begin(Saved::default());
    assert!(!client.is_sharing());
    let said = "Sign in first, then share it again.";
    assert_eq!(status(&mut client), said);
}
