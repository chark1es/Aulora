//! A server that never stops sending, because it is broken or means harm.

use aulora_api::identity::path::SIGN_OUT;

use super::*;

/// There is always more than anybody takes.
fn noise(socket: u64, most: usize) -> (Vec<Event>, bool) {
    let one = |_| Event::Received {
        socket,
        frame: Server::Signal {
            stream: "chat:nowhere".into(),
            kind: "typing".into(),
            data: Value::Null,
        },
    };
    ((0..most).map(one).collect(), true)
}

impl Phone {
    /// One turn of the main thread with the network. How many events that were.
    fn floods(&mut self) -> usize {
        let (socket, now) = (self.socket, self.now());
        let mut taken = 0;
        let take = |most| {
            taken = most;
            noise(socket, most)
        };
        let (out, more) = self.client.hear_some(take, now);
        self.settle(out);
        assert!(more, "the app has to come back for the rest");
        taken
    }
}

#[test]
fn whoever_is_flooded_can_still_sign_out() {
    let mut phone = Phone::new();
    let number = phone.account;
    for _ in 0..3 {
        // This comes back, although the server never ends, and then there is time for a tap.
        assert!((1..=100).contains(&phone.floods()));
    }
    phone.act(&Action::OpenChannel(number, id("general")));
    assert_eq!(phone.title(), "general");
    phone.floods();
    phone.act(&Action::SignOut(number));
    // The server hears of it too, although its own noise goes on.
    phone.floods();
    let asked = sent(&phone.out);
    assert!(asked.iter().any(|(_, path, _)| *path == SIGN_OUT));
    assert!(!phone.client.has(number));
    // Nothing of what still comes brings the account back.
    phone.floods();
    assert!(!phone.client.has(number));
}

#[test]
fn a_quiet_server_needs_no_second_turn() {
    let mut phone = Phone::new();
    let now = phone.now();
    let (_, more) = phone.client.hear_some(|_| (vec![], false), now);
    assert!(!more);
}
