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

/// Two people are signed in at this server, or one person at two servers.
fn two(accounts: Vec<Kept>) -> Phone {
    let users: Vec<Id> = accounts.iter().map(|one| one.user.clone()).collect();
    let (client, out) = started(Ok(Saved {
        accounts,
        visit: None,
    }));
    let mut phone = Phone::before(client, &out, BTreeMap::new());
    let sockets = out.iter().filter_map(|one| match one {
        Do::Open { socket, .. } => Some(*socket),
        _ => None,
    });
    let sockets: Vec<u64> = sockets.collect();
    phone.settle(out);
    let mut general = channel("general", "text", 0);
    general["permissions"] = json!(Permissions::ALL.bits().to_string());
    for (name, socket) in users.iter().zip(sockets) {
        phone.socket = socket;
        phone.hear(Server::Welcome {
            epoch: NOW.unix,
            user: name.clone(),
            session: id("s1"),
        });
        phone.hear(snapshot(&format!("user:{name}"), user(true, &[], false)));
        let general = std::slice::from_ref(&general);
        phone.hear(snapshot("workspace", workspace(&[], general)));
    }
    phone
}

/// The sessions of both are over, by their sockets.
fn end_both(phone: &mut Phone, sockets: [u64; 2]) {
    for socket in sockets {
        phone.socket = socket;
        let reason = Some(SessionOver::RanOut);
        phone.hear(Server::SignInRequired { reason });
    }
}

fn headings(phone: &mut Phone) -> Vec<String> {
    phone.share("shared", 0);
    let rows = view(&mut phone.client).rows.into_iter();
    let titles = rows.filter(|row| row.is_heading).map(|row| row.title);
    let titles = titles.collect();
    phone.act(&Action::Back);
    titles
}

fn workspaces(phone: &mut Phone) -> Vec<String> {
    phone.act(&Action::Switch);
    titles(&mut phone.client)
}

const NAMES: &str = "/v2/query/people.by_id";

#[test]
fn two_people_in_one_workspace_are_told_apart() {
    for (theo, wanted) in [
        (
            "Theo Park",
            ["Ridgeline (Mira Holt)", "Ridgeline (Theo Park)"],
        ),
        // Two can have the same name.
        (
            "Mira Holt",
            ["Ridgeline (Mira Holt, mira)", "Ridgeline (Mira Holt, theo)"],
        ),
    ] {
        let mut phone = two(vec![kept("mira"), kept("theo")]);
        // Nobody has said what they are called.
        let ids = ["Ridgeline (mira)", "Ridgeline (theo)"];
        assert_eq!(workspaces(&mut phone), ids);
        assert_eq!(headings(&mut phone), ids);
        let names = json!([
            person("mira", "Mira Holt", None),
            person("theo", theo, None),
        ]);
        assert!(phone.answer(NAMES, names), "the phone asks");
        assert_eq!(workspaces(&mut phone), wanted);
        assert_eq!(headings(&mut phone), wanted);

        // Each heading has the way to its own account below it.
        phone.share("shared", 0);
        let rows = view(&mut phone.client).rows;
        let all = phone.client.accounts.all();
        let numbers: Vec<u64> = all.iter().map(|own| own.number).collect();
        for (at, number) in numbers.iter().enumerate() {
            assert_eq!(rows[2 * at].title, wanted[at]);
            let tap = rows[2 * at + 1].tap.clone().unwrap().0;
            assert_eq!(tap, Action::ShareIn(*number, id("general")));
        }
        phone.act(&Action::Back);
        // Whoever goes there sees whose list it is.
        phone.act(&Action::OpenWorkspace(numbers[1]));
        assert_eq!(view(&mut phone.client).shape.title, wanted[1]);
    }
}

/// Removing one of them deletes what its person hasn't sent.
#[test]
fn the_question_before_removing_an_account_says_whose_it_is() {
    for is_named in [true, false] {
        let mut phone = two(vec![kept("mira"), kept("theo")]);
        if is_named {
            let names = json!([
                person("mira", "Mira Holt", None),
                person("theo", "Theo Park", None),
            ]);
            assert!(phone.answer(NAMES, names));
        }
        let last = phone.socket;
        let sockets = phone.out.iter().filter_map(|one| match one {
            Do::Open { socket, .. } => Some(*socket),
            _ => None,
        });
        let sockets: Vec<u64> = sockets.collect();
        assert_eq!(sockets.last(), Some(&last));
        end_both(&mut phone, [sockets[0], sockets[1]]);
        let wanted = if is_named {
            ["Ridgeline (Mira Holt)", "Ridgeline (Theo Park)"]
        } else {
            // Nobody can ask any more.
            ["Ridgeline (mira)", "Ridgeline (theo)"]
        };
        assert_eq!(workspaces(&mut phone), wanted);
        let all = phone.client.accounts.all();
        let numbers: Vec<u64> = all.iter().map(|own| own.number).collect();
        for (number, title) in numbers.into_iter().zip(wanted) {
            phone.act(&Action::OpenWorkspace(number));
            assert_eq!(view(&mut phone.client).shape.title, title);
            phone.press("Remove from this phone");
            let question = format!("Remove {title} from this phone?");
            assert_eq!(view(&mut phone.client).shape.title, question);
            phone.act(&Action::Back);
        }
    }
}

#[test]
fn two_workspaces_with_one_name_say_where_they_are() {
    let other = Kept {
        origin: Origin::parse("https://team.example.com").unwrap(),
        ..kept("mira")
    };
    let mut phone = two(vec![kept("mira"), other]);
    let wanted = [
        "Ridgeline (chat.example.org)",
        "Ridgeline (team.example.com)",
    ];
    assert_eq!(workspaces(&mut phone), wanted);
    assert_eq!(headings(&mut phone), wanted);
}
