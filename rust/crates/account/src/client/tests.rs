use aulora_api::{Config, Server, identity::Removed};
use aulora_api_client::{Gate, Origin};
use serde_json::{Value, json};

use super::*;
use crate::{Problem, Status, explain, fixtures::id};

const NOW: Now = Now {
    ticks: 0,
    unix: 1_800_000_000_000,
};

fn chance() -> Chance {
    Chance {
        unit: || 1.,
        bytes: || Some(std::array::from_fn(|at| at as u8)),
    }
}

fn kept(server: &str, user: &str) -> Kept {
    Kept {
        origin: Origin::parse(server).unwrap(),
        user: id(user),
        session: id("s1"),
        token: Secret::new("t0ken"),
    }
}

fn started(accounts: Vec<Kept>) -> (Accounts, Vec<Do>) {
    let (mut all, first) = Accounts::new(Device::default(), chance());
    assert!(matches!(first[..], [Do::Recall]));
    all.shown(true, NOW);
    let saved = Saved {
        accounts,
        visit: None,
    };
    let out = all.handle(Event::Recalled(Ok(saved)), NOW);
    assert_eq!(all.told(), [Told::Ready { lost: false }]);
    (all, out)
}

fn sockets(out: &[Do]) -> Vec<u64> {
    out.iter()
        .filter_map(|one| match one {
            Do::Open { socket, .. } => Some(*socket),
            _ => None,
        })
        .collect()
}

/// The accounts that are to be written, if any are.
fn saved(out: &[Do]) -> Option<&[Kept]> {
    out.iter().find_map(|one| match one {
        Do::Keep { saved, .. } => Some(&saved.accounts[..]),
        _ => None,
    })
}

/// The ticket of the request that goes to `path`.
fn sent(out: &[Do], to: &str) -> u64 {
    let found = out.iter().find_map(|one| match one {
        Do::Send { ticket, ask, .. } if ask.path == to => Some(*ticket),
        _ => None,
    });
    found.unwrap_or_else(|| panic!("nothing went to {to}: {out:?}"))
}

fn reply(ticket: u64, body: Value) -> Event {
    Event::Replied {
        ticket,
        reply: Some(Reply {
            status: 200,
            body: body.to_string(),
        }),
        refused: None,
    }
}

/// Goes to the ways to sign in to a server that has a password and one provider.
fn choose_server(all: &mut Accounts) {
    all.begin();
    choose(all, "chat.example.org");
}

fn choose(all: &mut Accounts, address: &str) {
    let out = all.act(Act::Address(address), NOW);
    let [Do::Check { ticket, .. }] = out[..] else {
        panic!("the version wasn't asked for: {out:?}")
    };
    assert!(all.enter().unwrap().is_busy());
    let config = Config {
        api_version: 2,
        version: "2.0.0".into(),
        min_client_version: "2.0.0".into(),
        recommended_client_version: None,
        capabilities: vec![],
    };
    let open = Event::Checked {
        ticket,
        gate: Gate::Open(Box::new(config)),
        refused: None,
    };
    let out = all.handle(open, NOW);
    let methods = json!({"local": true, "register": false, "minPasswordLength": 12,
        "providers": [{"id": "google", "name": "Google"}]});
    all.handle(reply(sent(&out, path::METHODS), methods), NOW);
}

fn sign_in(all: &mut Accounts, session: Value) -> Vec<Do> {
    choose_server(all);
    let act = Act::Password {
        email: "mira@example.org",
        password: "secret",
    };
    let out = all.act(act, NOW);
    all.handle(reply(sent(&out, path::SIGN_IN), session), NOW)
}

#[test]
fn a_sign_in_is_kept_first_and_told_once() {
    let (mut all, out) = started(vec![]);
    assert!(out.is_empty() && all.enter().is_none());
    let removed = json!({"password": true, "providers": [], "sessions": 0});
    let session = json!({"type": "session", "user": "mira", "session": "s1", "token": "t0ken",
        "removed": removed});
    let out = sign_in(&mut all, session);
    assert!(matches!(out[0], Do::Keep { .. }));
    let mira = kept("https://chat.example.org", "mira");
    assert_eq!(saved(&out), Some(&[mira][..]));
    assert_eq!(sockets(&out).len(), 1);
    assert!(all.enter().is_none());
    let removed = Removed {
        password: true,
        providers: vec![],
        sessions: 0,
    };
    assert!(explain(&removed).unwrap().contains("the old password"));
    let number = all.all()[0].number;
    let told = Told::SignedIn {
        number,
        removed: Some(removed),
    };
    assert_eq!(all.told(), [told]);
    assert!(all.told().is_empty());
}

/// Both attempts are at the same step, and count their requests alike.
#[test]
fn a_late_answer_never_signs_in_to_another_server() {
    let act = || Act::Password {
        email: "mira@example.org",
        password: "secret",
    };
    let session = json!({"type": "session", "user": "mira", "session": "s1", "token": "t0ken"});
    for cancels in [false, true] {
        let (mut all, _) = started(vec![]);
        choose_server(&mut all);
        let first = sent(&all.act(act(), NOW), path::SIGN_IN);
        if cancels {
            all.cancel();
            all.begin();
        } else {
            assert!(all.back());
        }
        choose(&mut all, "other.example.org");
        let second = sent(&all.act(act(), NOW), path::SIGN_IN);
        let late = Event::Replied {
            ticket: first,
            reply: None,
            refused: Some(Refusal::Expired),
        };
        // Neither its token nor its problem is about this server.
        let out = match cancels {
            true => all.handle(late, NOW),
            false => all.handle(reply(first, session.clone()), NOW),
        };
        assert!(out.is_empty() && all.all().is_empty(), "{out:?}");
        let enter = all.enter().unwrap();
        assert!(enter.is_busy() && enter.problem().is_none());
        let out = all.handle(reply(second, session.clone()), NOW);
        let other = kept("https://other.example.org", "mira");
        assert_eq!(saved(&out), Some(&[other][..]));
    }
}

#[test]
fn a_second_sign_in_to_the_same_account_replaces_the_first() {
    let mira = kept("https://chat.example.org", "mira");
    let theo = kept("https://chat.example.org", "theo");
    let (mut all, _) = started(vec![mira, theo]);
    let before: Vec<u64> = all.all().iter().map(|account| account.number).collect();
    let session = json!({"type": "session", "user": "mira", "session": "s2", "token": "newer"});
    let out = sign_in(&mut all, session);
    let kept = saved(&out).unwrap();
    let sessions: Vec<_> = kept
        .iter()
        .map(|k| (k.user.as_str(), k.session.as_str()))
        .collect();
    assert_eq!(sessions, [("theo", "s1"), ("mira", "s2")]);
    // The older session would only lie around on the server.
    sent(&out, path::SIGN_OUT);
    assert!(all.account(before[0]).is_none() && all.account(before[1]).is_some());
}

#[test]
fn one_account_that_ends_leaves_the_others_alone() {
    let mira = kept("https://chat.example.org", "mira");
    let other = kept("https://team.example.com", "mira");
    let (mut all, out) = started(vec![mira, other.clone()]);
    let [first, second] = sockets(&out)[..] else {
        panic!("{out:?}")
    };
    let gone = all.all()[0].number;
    let out = all.handle(Event::Unauthorized { socket: first }, NOW);
    assert_eq!(saved(&out), Some(&[other][..]));
    let told = Told::Left {
        number: gone,
        name: "chat.example.org".into(),
        by_server: true,
    };
    assert_eq!(all.told(), [told]);
    // What that socket still says finds nobody.
    let late = Event::Received {
        socket: first,
        frame: Server::SignInRequired,
    };
    assert!(all.handle(late, NOW).is_empty());
    let welcome = Server::Welcome {
        epoch: NOW.unix,
        user: id("mira"),
        session: id("s1"),
    };
    let event = Event::Received {
        socket: second,
        frame: welcome,
    };
    all.handle(event, NOW);
    assert_eq!(all.all()[0].status(), Some(Status::Loading));
    assert!(all.told().is_empty());
}

#[test]
fn signing_out_doesnt_wait_for_the_server() {
    let (mut all, out) = started(vec![kept("https://chat.example.org", "mira")]);
    let open = sockets(&out)[0];
    let number = all.all()[0].number;
    let out = all.sign_out(number, NOW);
    assert!(matches!(out[0], Do::Close { socket } if socket == open));
    assert!(saved(&out).is_some_and(<[_]>::is_empty));
    assert!(all.all().is_empty());
    assert!(matches!(
        all.told()[..],
        [Told::Left {
            by_server: false,
            ..
        }]
    ));
    let silence = Event::Replied {
        ticket: sent(&out, path::SIGN_OUT),
        reply: None,
        refused: None,
    };
    all.handle(silence, NOW);
    assert_eq!(all.told(), [Told::Untold]);
}

#[test]
fn sign_ins_that_cant_be_opened_now_stay_until_someone_starts_over() {
    let (mut all, _) = Accounts::new(Device::default(), chance());
    let busy = || Event::Recalled(Err(Unopened::Busy));
    assert!(all.handle(busy(), NOW).is_empty());
    assert!(all.is_stuck() && !all.is_ready());
    assert!(matches!(all.recall_again()[..], [Do::Recall]));
    assert!(all.handle(busy(), NOW).is_empty());
    assert!(all.told().is_empty());
    // Nothing is written before the next sign-in.
    assert!(all.start_over(NOW).is_empty());
    assert!(all.is_ready() && !all.is_stuck());
    assert_eq!(all.told(), [Told::Ready { lost: true }]);
}

#[test]
fn a_step_that_doesnt_fit_does_nothing() {
    let (mut all, _) = started(vec![]);
    // Nobody is adding a workspace.
    assert!(all.act(Act::Address("chat.example.org"), NOW).is_empty());
    choose_server(&mut all);
    for act in [
        Act::Address("other.example.org"),
        Act::Code("123456"),
        Act::Resend,
        Act::Retry,
        // The server doesn't offer either.
        Act::ShowRegister,
        Act::Provider("github"),
    ] {
        assert!(all.act(act, NOW).is_empty());
        let enter = all.enter().unwrap();
        assert_eq!(enter.problem(), None);
        let origin = enter.rules().unwrap().origin();
        assert_eq!(origin.as_str(), "https://chat.example.org");
    }
}

#[test]
fn without_chance_nobody_goes_to_a_provider() {
    let (mut all, _) = started(vec![]);
    choose_server(&mut all);
    all.chance.bytes = || None;
    assert!(all.act(Act::Provider("google"), NOW).is_empty());
    let said = Problem::Said("This device couldn’t start a secure sign-in.".into());
    assert_eq!(all.enter().unwrap().problem(), Some(said));
}
