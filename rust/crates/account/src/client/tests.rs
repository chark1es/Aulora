use aulora_api::{
    Config, Server,
    identity::{GetMe, Removed},
};
use aulora_api_client::{Gate, News, Origin};
use serde_json::{Value, json};

use super::*;
use crate::{
    Problem, Status, explain,
    fixtures::{access, channel, id, user, workspace},
    read,
};

const NOW: Now = Now {
    ticks: 0,
    unix: 1_800_000_000_000,
};

const ENDED: Option<SessionOver> = Some(SessionOver::Ended);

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
        deleting: false,
        lapsed: None,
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
    assert_eq!(told(&mut all), [Told::Ready { lost: false }]);
    (all, out)
}

/// What was told, without what the connections said.
fn told(all: &mut Accounts) -> Vec<Told> {
    let mut told = all.told();
    told.retain(|one| !matches!(one, Told::News { .. }));
    told
}

/// Only what the connections said, without how they are.
fn news(all: &mut Accounts) -> Vec<News> {
    all.told()
        .into_iter()
        .filter_map(|one| match one {
            Told::News {
                news: News::Link(_) | News::Welcome { .. },
                ..
            } => None,
            Told::News { news, .. } => Some(news),
            _ => None,
        })
        .collect()
}

fn hear(all: &mut Accounts, socket: u64, frame: Server) -> Vec<Do> {
    all.handle(Event::Received { socket, frame }, NOW)
}

/// The frames that leave, as the server reads them.
fn frames(out: &[Do]) -> Vec<Value> {
    out.iter()
        .filter_map(|one| match one {
            Do::Frame { text, .. } => Some(serde_json::from_str(text).unwrap()),
            _ => None,
        })
        .collect()
}

/// Mira, whose connection is open, and its socket.
fn online() -> (Accounts, u64, u64) {
    let (mut all, out) = started(vec![kept("https://chat.example.org", "mira")]);
    let socket = sockets(&out)[0];
    let welcome = Server::Welcome {
        epoch: NOW.unix,
        user: id("mira"),
        session: id("s1"),
    };
    hear(&mut all, socket, welcome);
    all.told();
    let number = all.all()[0].number;
    (all, number, socket)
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
    let setup = json!({"claimed": true, "complete": true});
    let out = all.handle(reply(sent(&out, path::SETUP), setup), NOW);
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
    let expected = Told::SignedIn {
        number,
        removed: Some(removed),
    };
    // Before anything that its connection says: whoever hears that has to know the account.
    let first = all.told();
    assert_eq!(first[0], expected);
    let is_news = |one: &Told| matches!(one, Told::News { .. });
    assert!(first[1..].iter().all(is_news), "{first:?}");
    assert!(told(&mut all).is_empty());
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
            assert!(all.back().is_some());
        }
        choose(&mut all, "other.example.org");
        let second = sent(&all.act(act(), NOW), path::SIGN_IN);
        let late = Event::Replied {
            ticket: first,
            reply: None,
            refused: Some(Refusal::Expired),
        };
        // Neither its token nor its problem is about this server.
        if cancels {
            assert!(all.handle(late, NOW).is_empty());
        } else {
            // The session ends where it began, with its own token.
            let mut session = session.clone();
            session["token"] = json!("late");
            let out = all.handle(reply(first, session), NOW);
            let [
                Do::Send {
                    origin, token, ask, ..
                },
            ] = &out[..]
            else {
                panic!("the late session stays: {out:?}")
            };
            assert_eq!(origin.as_str(), "https://chat.example.org");
            assert_eq!(token.as_ref().unwrap().expose(), "late");
            assert_eq!(ask.path, path::SIGN_OUT);
        }
        assert!(all.all().is_empty());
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

/// The key store takes its time to forget them.
#[test]
fn whoever_signs_in_again_while_they_leave_has_left_first() {
    let mira = kept("https://chat.example.org", "mira");
    let (mut all, _) = started(vec![mira]);
    let number = all.all()[0].number;
    all.leave(number, NOW);
    told(&mut all);
    let session = json!({"type": "session", "user": "mira", "session": "s2", "token": "newer"});
    let out = sign_in(&mut all, session);
    // So whoever has something of the old one lets go of it before the new one begins.
    let told = told(&mut all);
    assert!(
        matches!(
            told[..],
            [
                Told::Left { number: gone, why: Gone::SignedOut, .. },
                Told::SignedIn { number: new, .. },
            ] if gone == number && new != number
        ),
        "{told:?}"
    );
    assert!(!all.all()[0].is_leaving());
    let [Do::Keep { saved, gone, .. }, ..] = &out[..] else {
        panic!("{out:?}")
    };
    assert_eq!(saved.accounts[0].session, id("s2"));
    assert_eq!(*gone, [id("s1")]);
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
    let out = all.handle(
        Event::Unauthorized {
            socket: first,
            reason: ENDED,
        },
        NOW,
    );
    assert_eq!(saved(&out), Some(&[other][..]));
    let expected = Told::Left {
        number: gone,
        name: "chat.example.org".into(),
        why: Gone::ByServer,
    };
    assert_eq!(told(&mut all), [expected]);
    // What that socket still says finds nobody.
    let late = Event::Received {
        socket: first,
        frame: Server::SignInRequired { reason: None },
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
    assert!(told(&mut all).is_empty());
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
        told(&mut all)[..],
        [Told::Left {
            why: Gone::SignedOut,
            ..
        }]
    ));
    // The app can end before that is written, so it names the session.
    let kept = out.iter().find_map(|one| match one {
        Do::Keep { ticket, gone, .. } => Some((*ticket, gone.clone())),
        _ => None,
    });
    let (ticket, gone) = kept.unwrap();
    assert_eq!(gone, [id("s1")]);
    // Neither the key store nor the disk takes it, so the next start could sign Mira in again.
    let came = |ticket, gone| Event::Saved {
        ticket,
        kept: true,
        gone,
    };
    let out_again = all.handle(came(ticket, Departed::Unsure), NOW);
    assert!(matches!(
        out_again[..],
        [Do::Wake {
            timer: Timer::Leave,
            ..
        }]
    ));
    assert!(all.is_leaving());
    assert_eq!(told(&mut all), [Told::Undeleted { noted: false }]);
    // It tries again by itself, and says that only once.
    for how in [Departed::Unsure, Departed::Noted] {
        let again = all.handle(Event::Woke(Timer::Leave), NOW);
        let [Do::Keep { ticket, gone, .. }] = &again[..] else {
            panic!("{again:?}")
        };
        assert_eq!(*gone, [id("s1")]);
        all.handle(came(*ticket, how), NOW);
        assert!(told(&mut all).is_empty());
        assert_eq!(all.is_leaving(), how == Departed::Unsure);
    }
    assert!(all.handle(Event::Woke(Timer::Leave), NOW).is_empty());
    let silence = Event::Replied {
        ticket: sent(&out, path::SIGN_OUT),
        reply: None,
        refused: None,
    };
    all.handle(silence, NOW);
    assert_eq!(told(&mut all), [Told::Untold]);
}

/// They have agreed that what waits is lost. The key store can take a while after that, and the
/// network can come back meanwhile.
#[test]
fn nothing_is_sent_for_somebody_who_has_agreed_to_leave() {
    for is_online in [true, false] {
        let (mut all, number, socket) = online();
        if !is_online {
            let closed = Event::Closed {
                socket,
                refused: None,
            };
            all.handle(closed, NOW);
        }
        let (waits, _) = all.change(number, &DeleteAccount {}, NOW).unwrap();
        all.told();
        let out = all.leave(number, NOW);
        let closes = matches!(out[0], Do::Close { socket: closed } if closed == socket);
        assert_eq!(closes, is_online);
        assert!(saved(&out).is_some_and(<[_]>::is_empty));
        // The app shows that they are leaving, and hears of nothing that failed.
        let account = all.account(number).unwrap();
        assert!(account.is_leaving() && !account.is_online());
        assert_eq!(account.status(), Some(Status::Leaving));
        let only_link = |told: &[Told]| {
            let is_link = |one: &Told| {
                matches!(
                    one,
                    Told::News {
                        news: News::Link(_),
                        ..
                    }
                )
            };
            told.iter().all(is_link)
        };
        assert!(only_link(&all.told()), "{waits:?}");

        // Everything that opens a connection or sends something by itself, and what a person does.
        let later = Now {
            ticks: 600_000,
            unix: NOW.unix + 600_000,
        };
        let welcome = Server::Welcome {
            epoch: NOW.unix,
            user: id("mira"),
            session: id("s1"),
        };
        let mut out = vec![];
        for timer in [
            Timer::Live(number),
            Timer::Again(number),
            Timer::Counts(number),
        ] {
            out.extend(all.handle(Event::Woke(timer), later));
        }
        out.extend(all.network(false, later));
        out.extend(all.network(true, later));
        out.extend(all.shown(false, later));
        out.extend(all.shown(true, later));
        out.extend(all.handle(
            Event::Received {
                socket,
                frame: welcome,
            },
            later,
        ));
        out.extend(all.ask_sessions(number));
        out.extend(all.join(number, None, later));
        assert!(out.is_empty(), "{out:?}");
        assert!(all.change(number, &DeleteAccount {}, later).is_none());
        assert!(all.ask(number, &GetMe {}).is_none());
        assert!(all.ask_version(number).is_none());
        assert!(all.follow(number, "workspace", None, later).is_none());
        assert!(all.told().is_empty());
        assert!(all.account(number).unwrap().is_leaving());
    }
}

/// Theo signs out, and Mira stays. Only the vault knows what a write that failed has left of them.
#[test]
fn whoever_stays_hears_only_what_is_true_for_them() {
    let undeleted = Told::Undeleted { noted: true };
    for (stays, gone, says) in [
        // A phone gave up all of it, so that Theo can't come back.
        (false, Departed::Gone, vec![Told::Unsaved]),
        // A computer still has both.
        (true, Departed::Noted, vec![undeleted.clone()]),
        (false, Departed::Noted, vec![undeleted, Told::Unsaved]),
        (true, Departed::Gone, vec![]),
    ] {
        let origin = "https://chat.example.org";
        let (mut all, _) = started(vec![kept(origin, "mira"), kept(origin, "theo")]);
        let number = all.all()[1].number;
        let out = all.sign_out(number, NOW);
        told(&mut all);
        let ticket = out.iter().find_map(|one| match one {
            Do::Keep { ticket, .. } => Some(*ticket),
            _ => None,
        });
        let ticket = ticket.unwrap();
        let saved = Event::Saved {
            ticket,
            kept: stays,
            gone,
        };
        all.handle(saved, NOW);
        assert_eq!(told(&mut all), says, "{stays} {gone:?}");
    }
}

/// Mira deletes her account. Its number, its socket, the operation and what leaves.
fn deleting() -> (Accounts, u64, u64, Id, Vec<Do>) {
    let (mut all, number, socket) = online();
    let (op, out) = all.change(number, &DeleteAccount {}, NOW).unwrap();
    (all, number, socket, op, out)
}

fn marked(out: &[Do]) -> Option<bool> {
    saved(out).map(|kept| kept.iter().any(|one| one.deleting))
}

fn why(all: &mut Accounts) -> Vec<Gone> {
    let left = |one: Told| match one {
        Told::Left { why, .. } => Some(why),
        _ => None,
    };
    all.told().into_iter().filter_map(left).collect()
}

fn failed(op: &Id, code: Code) -> Server {
    let error = Failure {
        code,
        message: "Not like this.".into(),
        retry_after_ms: None,
    };
    let op = op.clone();
    Server::Failed { op, error }
}

fn welcome() -> Server {
    Server::Welcome {
        epoch: NOW.unix,
        user: id("mira"),
        session: id("s1"),
    }
}

/// The connection breaks, and the next one opens. Its socket.
fn reconnect(all: &mut Accounts, socket: u64) -> u64 {
    let closed = Event::Closed {
        socket,
        refused: None,
    };
    let out = all.handle(closed, NOW);
    let wake = out.iter().find_map(|one| match one {
        Do::Wake {
            timer: timer @ Timer::Live(_),
            after,
        } => Some((*timer, *after)),
        _ => None,
    });
    let (timer, after) = wake.unwrap();
    let later = Now {
        ticks: NOW.ticks + after,
        ..NOW
    };
    sockets(&all.handle(Event::Woke(timer), later))[0]
}

#[test]
fn a_deleted_account_leaves_at_once() {
    let (mut all, _, socket, op, out) = deleting();
    // Written down before anything leaves.
    assert!(matches!(out[0], Do::Keep { .. }));
    assert_eq!(marked(&out), Some(true));
    assert_eq!(frames(&out)[0]["name"], DeleteAccount::NAME);
    let output = Value::Null;
    let out = hear(&mut all, socket, Server::Done { op, output });
    assert!(all.all().is_empty());
    assert!(saved(&out).is_some_and(<[_]>::is_empty));
    assert!(out.iter().any(|one| matches!(one, Do::Close { .. })));
    assert_eq!(why(&mut all), [Gone::Deleted]);
}

#[test]
fn a_session_that_ends_while_its_account_is_deleted_leaves_nothing() {
    // The server ends all sessions before it answers.
    let (mut all, _, socket, ..) = deleting();
    hear(&mut all, socket, Server::SignInRequired { reason: None });
    assert_eq!(why(&mut all), [Gone::PerhapsDeleted]);

    // The connection breaks first, and the next one is refused.
    let (mut all, _, socket, ..) = deleting();
    let socket = reconnect(&mut all, socket);
    assert!(why(&mut all).is_empty());
    all.handle(
        Event::Unauthorized {
            socket,
            reason: None,
        },
        NOW,
    );
    assert_eq!(why(&mut all), [Gone::PerhapsDeleted]);
}

#[test]
fn a_refused_deletion_is_forgotten_at_once() {
    // The question for the password is one too. Nothing happens until it is answered.
    for code in [Code::ConfirmRequired, Code::Conflict, Code::Denied] {
        let (mut all, _, socket, op, _) = deleting();
        let out = hear(&mut all, socket, failed(&op, code));
        assert_eq!(marked(&out), Some(false), "{code:?}");
        assert!(why(&mut all).is_empty());
        hear(&mut all, socket, Server::SignInRequired { reason: ENDED });
        assert_eq!(why(&mut all), [Gone::ByServer], "{code:?}");
    }
}

#[test]
fn a_deletion_that_failed_costs_no_draft_later() {
    for code in [Code::Unavailable, Code::Expired] {
        // The same connection goes on, and says nothing by itself.
        let unclear = || {
            let (mut all, _, socket, op, _) = deleting();
            // It tries again some times before it gives up.
            for _ in 0..10 {
                let out = hear(&mut all, socket, failed(&op, code));
                if out.iter().any(|one| matches!(one, Do::Send { .. })) {
                    let path = format!("{}/{}", aulora_api::QUERY, GetMe::NAME);
                    return (all, socket, sent(&out, &path));
                }
            }
            panic!("nobody asked after {code:?}")
        };
        let (mut all, socket, ticket) = unclear();
        let out = all.handle(reply(ticket, json!({})), NOW);
        assert_eq!(marked(&out), Some(false), "{code:?}");
        hear(&mut all, socket, Server::SignInRequired { reason: None });
        assert_eq!(all.all()[0].lapse(), Some(Lapse::Unknown), "{code:?}");
        assert!(why(&mut all).is_empty());

        // It ends at once.
        let (mut all, socket, _) = unclear();
        hear(&mut all, socket, Server::SignInRequired { reason: None });
        assert_eq!(why(&mut all), [Gone::PerhapsDeleted], "{code:?}");

        // What was on its way before the deletion proves nothing, whoever says first that the
        // session is over.
        let own = || Server::Snapshot {
            stream: "user:mira".into(),
            head: 1,
            data: user(true, &[], false),
        };
        for by_answer in [true, false] {
            let (mut all, socket, ticket) = unclear();
            hear(&mut all, socket, own());
            assert!(all.all()[0].kept.deleting);
            if by_answer {
                let error = Failure {
                    code: Code::SignInRequired,
                    message: "Sign in.".into(),
                    retry_after_ms: None,
                };
                let refused = Reply {
                    status: 401,
                    body: serde_json::to_string(&error).unwrap(),
                };
                let refused = Event::Replied {
                    ticket,
                    reply: Some(refused),
                    refused: None,
                };
                all.handle(refused, NOW);
            } else {
                hear(&mut all, socket, Server::SignInRequired { reason: None });
            }
            assert_eq!(why(&mut all), [Gone::PerhapsDeleted], "{code:?}");
        }

        // Nobody answers, so it stays open until the server says something else.
        let (mut all, socket, ticket) = unclear();
        let silence = Event::Replied {
            ticket,
            reply: None,
            refused: None,
        };
        all.handle(silence, NOW);
        assert!(all.all()[0].kept.deleting);
        assert_eq!(marked(&hear(&mut all, socket, own())), Some(false));
        hear(&mut all, socket, Server::SignInRequired { reason: ENDED });
        assert_eq!(why(&mut all), [Gone::ByServer], "{code:?}");
    }
}

#[test]
fn a_mark_that_cant_be_saved_says_nothing_about_the_sign_in() {
    let unsaved = |all: &mut Accounts, out: &[Do]| {
        let ticket = out.iter().find_map(|one| match one {
            Do::Keep { ticket, .. } => Some(*ticket),
            _ => None,
        });
        let ticket = ticket.unwrap();
        all.handle(
            Event::Saved {
                ticket,
                kept: false,
                gone: Departed::Gone,
            },
            NOW,
        );
        told(all)
    };
    let (mut all, _, socket, op, out) = deleting();
    assert!(unsaved(&mut all, &out).is_empty());
    let out = hear(&mut all, socket, failed(&op, Code::ConfirmRequired));
    assert!(unsaved(&mut all, &out).is_empty());
}

#[test]
fn a_deletion_outlives_the_app() {
    let (mut all, _, socket, op, out) = deleting();
    let kept = saved(&out).unwrap().to_vec();
    // The connection comes back, and the operation is still on its way.
    let socket = reconnect(&mut all, socket);
    let out = hear(&mut all, socket, welcome());
    let again = frames(&out);
    assert!(again.iter().any(|one| one["op"] == op.as_str()));
    assert!(marked(&out).is_none() && all.all()[0].kept.deleting);

    // The app ends there. The next run is refused.
    let (mut all, out) = started(kept.clone());
    let socket = sockets(&out)[0];
    all.handle(
        Event::Unauthorized {
            socket,
            reason: None,
        },
        NOW,
    );
    assert_eq!(why(&mut all), [Gone::PerhapsDeleted]);

    // Or the account is still there, and is one like any other.
    let (mut all, out) = started(kept);
    let socket = sockets(&out)[0];
    let out = hear(&mut all, socket, welcome());
    assert_eq!(marked(&out), Some(false));
    hear(&mut all, socket, Server::SignInRequired { reason: ENDED });
    assert_eq!(why(&mut all), [Gone::ByServer]);
}

/// The question whether an account without a session is gone for good, by its ticket.
fn asks_why(out: &[Do]) -> Option<u64> {
    let path = format!("{}/{}", aulora_api::QUERY, GetMe::NAME);
    out.iter().find_map(|one| match one {
        Do::Send { ticket, ask, .. } if ask.path == path => Some(*ticket),
        _ => None,
    })
}

/// A refusal as the server words it, with this reason.
fn refusal(ticket: u64, reason: Option<SessionOver>) -> Event {
    let mut body = json!({"code": "sign_in_required", "message": "Sign in."});
    if let Some(reason) = reason {
        body["reason"] = reason.name().into();
    }
    Event::Replied {
        ticket,
        reply: Some(Reply {
            status: 401,
            body: body.to_string(),
        }),
        refused: None,
    }
}

#[test]
fn whoever_only_has_to_sign_in_again_keeps_the_account() {
    for (reason, lapse) in [
        (Some(SessionOver::PasswordChanged), Lapse::PasswordChanged),
        (Some(SessionOver::RanOut), Lapse::RanOut),
        (None, Lapse::Unknown),
    ] {
        // The live connection says so, or refuses to open, or a question has it for an answer.
        for way in ["frame", "socket", "answer"] {
            let (mut all, number, mut socket) = online();
            let named = Server::Snapshot {
                stream: "workspace".into(),
                head: 1,
                data: workspace(&[], &[channel("general", "text", 0)]),
            };
            let own = Server::Snapshot {
                stream: "user:mira".into(),
                head: 1,
                data: user(true, &[], false),
            };
            hear(&mut all, socket, own);
            hear(&mut all, socket, named);
            all.told();
            let out = match way {
                "frame" => hear(&mut all, socket, Server::SignInRequired { reason }),
                "socket" => {
                    socket = reconnect(&mut all, socket);
                    all.told();
                    all.handle(Event::Unauthorized { socket, reason }, NOW)
                }
                _ => {
                    let (ticket, _) = all.ask(number, &GetMe {}).unwrap();
                    all.handle(refusal(ticket, reason), NOW)
                }
            };
            let account = &all.all()[0];
            assert_eq!((account.number, account.lapse()), (number, Some(lapse)));
            assert_eq!(account.status(), Some(Status::SignedOut));
            // It has its name, and shows nothing else.
            assert_eq!(account.name(), "Ridgeline", "{way}");
            assert!(account.readable().is_empty());
            let expected = Told::Lapsed {
                number,
                name: "Ridgeline".into(),
                why: lapse,
            };
            assert_eq!(told(&mut all).last(), Some(&expected), "{way}");
            let kept = saved(&out).unwrap().to_vec();
            assert_eq!(kept[0].lapsed.as_ref().map(|it| it.why), Some(lapse));
            // Only a refusal without a reason is asked about at once.
            assert_eq!(asks_why(&out).is_some(), reason.is_none(), "{way}");

            // Nothing more leaves for it.
            assert!(all.ask(number, &GetMe {}).is_none());
            assert!(all.change(number, &DeleteAccount {}, NOW).is_none());
            assert!(all.follow(number, "calls", None, NOW).is_none());
            assert!(all.ask_sessions(number).is_empty());
            assert!(sockets(&all.shown(false, NOW)).is_empty());
            assert!(sockets(&all.shown(true, NOW)).is_empty());

            // That holds after a restart too.
            let (all, out) = started(kept);
            assert!(sockets(&out).is_empty() && asks_why(&out).is_some());
            assert_eq!(all.all()[0].lapse(), Some(lapse));
            assert_eq!(all.all()[0].name(), "Ridgeline");
        }
    }
}

/// Mira, who has to sign in again because of a new password.
fn lapsed() -> (Accounts, u64) {
    let (mut all, number, socket) = online();
    let reason = Some(SessionOver::PasswordChanged);
    hear(&mut all, socket, Server::SignInRequired { reason });
    all.told();
    (all, number)
}

#[test]
fn an_account_without_a_session_can_still_be_gone_for_good() {
    // Someone looks at the app again, or the network comes back.
    for by_network in [true, false] {
        let (mut all, number) = lapsed();
        let look = |all: &mut Accounts| {
            let out = if by_network {
                all.network(true, NOW)
            } else {
                all.shown(true, NOW)
            };
            asks_why(&out).unwrap()
        };
        // Neither of these says anything new.
        for reason in [None, Some(SessionOver::PasswordChanged)] {
            let ticket = look(&mut all);
            assert!(all.handle(refusal(ticket, reason), NOW).is_empty());
            assert!(all.told().is_empty() && all.account(number).is_some());
        }
        let ticket = look(&mut all);
        let silence = Event::Replied {
            ticket,
            reply: None,
            refused: None,
        };
        assert!(all.handle(silence, NOW).is_empty());
        let ticket = look(&mut all);
        let out = all.handle(refusal(ticket, ENDED), NOW);
        assert!(saved(&out).is_some_and(<[_]>::is_empty));
        assert_eq!(why(&mut all), [Gone::ByServer]);
    }
}

#[test]
fn the_reason_can_come_after_the_refusal() {
    let (mut all, number, socket) = online();
    let out = hear(&mut all, socket, Server::SignInRequired { reason: None });
    all.told();
    let reason = Some(SessionOver::RanOut);
    let out = all.handle(refusal(asks_why(&out).unwrap(), reason), NOW);
    assert!(saved(&out).is_some());
    assert_eq!(all.account(number).unwrap().lapse(), Some(Lapse::RanOut));
    assert!(matches!(
        told(&mut all)[..],
        [Told::Lapsed {
            why: Lapse::RanOut,
            ..
        }]
    ));
}

#[test]
fn whoever_signs_in_again_goes_on_with_the_account() {
    let (mut all, number) = lapsed();
    let out = all.begin_again(number, NOW);
    let asks = |one: &Do| matches!(one, Do::Check { origin, .. } if origin.as_str() == "https://chat.example.org");
    assert!(out.iter().any(asks), "{out:?}");
    assert!(all.enter().unwrap().is_busy());

    // Somebody else signs in there. Mira's drafts are not theirs.
    let session = json!({"type": "session", "user": "theo", "session": "s7", "token": "other"});
    sign_in(&mut all, session);
    assert_eq!(all.all().len(), 2);
    assert!(all.account(number).unwrap().lapse().is_some());

    let session = json!({"type": "session", "user": "mira", "session": "s2", "token": "newer"});
    let out = sign_in(&mut all, session);
    assert!(all.account(number).is_none());
    let mira = all.all().iter().find(|own| own.kept.user == id("mira"));
    assert!(mira.is_some_and(|own| own.lapse().is_none()));
    assert!(
        saved(&out)
            .unwrap()
            .iter()
            .all(|kept| kept.lapsed.is_none())
    );
    // It isn't gone, and there is no older session to end.
    assert!(why(&mut all).is_empty());
    let ends = |one: &Do| matches!(one, Do::Send { ask, .. } if ask.path == path::SIGN_OUT);
    assert!(!out.iter().any(ends));
}

#[test]
fn removing_an_account_without_a_session_asks_nobody() {
    let (mut all, number) = lapsed();
    let out = all.sign_out(number, NOW);
    assert!(saved(&out).is_some_and(<[_]>::is_empty));
    assert!(!out.iter().any(|one| matches!(one, Do::Send { .. })));
    assert_eq!(why(&mut all), [Gone::SignedOut]);
}

#[test]
fn a_new_password_during_a_deletion_means_that_nothing_was_deleted() {
    let (mut all, number, socket, ..) = deleting();
    let reason = Some(SessionOver::PasswordChanged);
    let out = hear(&mut all, socket, Server::SignInRequired { reason });
    assert_eq!(marked(&out), Some(false));
    let lapse = all.account(number).unwrap().lapse();
    assert_eq!(lapse, Some(Lapse::PasswordChanged));
}

#[test]
fn a_sign_in_from_before_this_mark_can_still_be_read() {
    let mira = kept("https://chat.example.org", "mira");
    let text = serde_json::to_string(&mira).unwrap();
    assert!(!text.contains("deleting") && !text.contains("lapsed"));
    assert_eq!(serde_json::from_str::<Kept>(&text).unwrap(), mira);
    let marked = Kept {
        deleting: true,
        ..mira.clone()
    };
    let text = serde_json::to_string(&marked).unwrap();
    assert_eq!(serde_json::from_str::<Kept>(&text).unwrap(), marked);
    assert!(marked.is_same(&mira) && marked != mira);
}

#[test]
fn sign_ins_that_cant_be_opened_now_stay_until_someone_starts_over() {
    let (mut all, _) = Accounts::new(Device::default(), chance());
    let busy = || Event::Recalled(Err(Unopened::Busy));
    assert!(all.handle(busy(), NOW).is_empty());
    assert!(all.is_stuck() && !all.is_ready());
    assert!(matches!(all.recall_again()[..], [Do::Recall]));
    assert!(all.handle(busy(), NOW).is_empty());
    assert!(told(&mut all).is_empty());
    // Nothing is written before the next sign-in.
    assert!(all.start_over(NOW).is_empty());
    assert!(all.is_ready() && !all.is_stuck());
    assert_eq!(told(&mut all), [Told::Ready { lost: true }]);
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

#[test]
fn only_the_page_that_someone_waits_for_opens() {
    fn choose_provider(all: &mut Accounts) -> Event {
        let out = all.act(Act::Provider("google"), NOW);
        let [Do::Keep { ticket, .. }] = out[..] else {
            panic!("the visit wasn't saved first: {out:?}")
        };
        Event::Saved {
            ticket,
            kept: true,
            gone: Departed::Gone,
        }
    }
    fn page(out: &[Do]) -> Option<&str> {
        match out {
            [Do::Browse(page)] => Some(page),
            [] => None,
            _ => panic!("something else: {out:?}"),
        }
    }
    let (mut all, _) = started(vec![]);
    choose_server(&mut all);
    // Back to the ways of the same server, and there again.
    let first = choose_provider(&mut all);
    assert!(all.back().is_some());
    assert_eq!(page(&all.handle(first, NOW)), None);
    let second = choose_provider(&mut all);
    assert!(all.back().is_some() && all.back().is_some());
    choose(&mut all, "other.example.org");
    let third = choose_provider(&mut all);
    assert_eq!(page(&all.handle(second, NOW)), None, "another server");
    let out = all.handle(third, NOW);
    assert!(
        page(&out)
            .unwrap()
            .starts_with("https://other.example.org/")
    );
    // Someone who gave up altogether.
    let (mut all, _) = started(vec![]);
    choose_server(&mut all);
    let only = choose_provider(&mut all);
    all.cancel();
    assert_eq!(page(&all.handle(only, NOW)), None);
}

/// The app can end at any time, and goes on with a saved visit when it starts.
#[test]
fn a_visit_that_someone_gave_up_is_forgotten_at_once() {
    fn visit(out: &[Do]) -> Option<bool> {
        out.iter().find_map(|one| match one {
            Do::Keep { saved, .. } => Some(saved.visit.is_some()),
            _ => None,
        })
    }
    let ways: [fn(&mut Accounts) -> Vec<Do>; 4] = [
        Accounts::cancel,
        Accounts::begin,
        Accounts::no_browser,
        |all| all.back().unwrap(),
    ];
    for give_up in ways {
        let (mut all, _) = started(vec![]);
        choose_server(&mut all);
        let out = all.act(Act::Provider("google"), NOW);
        assert_eq!(visit(&out), Some(true));
        assert_eq!(visit(&give_up(&mut all)), Some(false));
        // Once is enough.
        assert_eq!(visit(&all.cancel()), None);
    }
    // An account that ends meanwhile doesn't cost someone their visit.
    let (mut all, _) = started(vec![kept("https://chat.example.org", "theo")]);
    let theo = all.all()[0].number;
    choose_server(&mut all);
    all.act(Act::Provider("google"), NOW);
    assert_eq!(visit(&all.sign_out(theo, NOW)), Some(true));
    // Nor does one stay that is over by the next start.
    let out = all.act(Act::Retry, NOW);
    assert_eq!(visit(&out), None, "someone is still expected back");
    let Do::Keep { saved, .. } = all.keep(Asked::Nothing) else {
        panic!("it always keeps")
    };
    let (mut next, _) = Accounts::new(Device::default(), chance());
    let late = Now {
        unix: NOW.unix + 24 * 60 * 60 * 1_000,
        ..NOW
    };
    let out = next.handle(Event::Recalled(Ok(saved)), late);
    assert_eq!(visit(&out), Some(false));
    assert!(next.enter().is_none());
}

#[test]
fn a_followed_stream_tells_the_app_until_it_lets_go() {
    let (mut all, number, socket) = online();
    assert!(all.follow(99, "chat:c1", None, NOW).is_none());
    let (reader, out) = all.follow(number, "chat:c1", Some(7), NOW).unwrap();
    assert_eq!(
        frames(&out),
        [json!({"type": "subscribe", "stream": "chat:c1", "cursor": 7})]
    );
    // A second view of the same conversation shares it.
    let (second, out) = all.follow(number, "chat:c1", None, NOW).unwrap();
    all.told();
    let snapshot = || Server::Snapshot {
        stream: "chat:c1".into(),
        head: 8,
        data: json!({"any": "thing"}),
    };
    hear(&mut all, socket, snapshot());
    let heard = news(&mut all);
    assert!(
        matches!(&heard[..], [News::Snapshot { stream, head: 8, .. }] if stream == "chat:c1"),
        "{heard:?}, after {out:?}"
    );
    all.unfollow(number, reader, NOW);
    // The other view still follows it, so typing in it goes out.
    let typing = json!({"typing": true});
    let out = all.signal(number, "chat:c1", "typing", typing, NOW);
    assert_eq!(frames(&out).len(), 1);
    let closed = Server::Closed {
        stream: "chat:c1".into(),
        error: Failure {
            code: Code::Denied,
            message: "No.".into(),
            retry_after_ms: None,
        },
    };
    hear(&mut all, socket, closed);
    assert!(matches!(&news(&mut all)[..], [News::Closed { .. }]));
    all.unfollow(number, second, NOW);
}

#[test]
fn a_question_gets_its_answer_or_says_that_nobody_did() {
    let (mut all, number, _) = online();
    let question = aulora_api::access::Channels { after: None };
    assert!(all.ask(99, &question).is_none());
    let (ticket, out) = all.ask(number, &question).unwrap();
    assert_eq!(sent(&out, "/v2/query/access.channels"), ticket);
    let page = crate::fixtures::access(&[], false);
    all.handle(reply(ticket, page), NOW);
    let [
        Told::Answer {
            ticket: answered,
            answer: Ok(text),
            ..
        },
    ] = &told(&mut all)[..]
    else {
        panic!("no answer")
    };
    assert_eq!(*answered, ticket);
    let page = read::<aulora_api::access::Channels>(text).unwrap();
    assert!(page.channels.is_empty() && page.me.is_some());

    let (ticket, _) = all.ask(number, &question).unwrap();
    let silence = Event::Replied {
        ticket,
        reply: None,
        refused: None,
    };
    all.handle(silence, NOW);
    let told = told(&mut all);
    assert!(
        matches!(&told[..], [Told::Answer { answer: Err(why), .. }] if why.code == Code::Unavailable),
        "{told:?}"
    );
}

#[test]
fn a_change_is_answered_under_its_own_id() {
    let (mut all, number, socket) = online();
    let command = Join {};
    assert!(all.change(99, &command, NOW).is_none());
    let (op, out) = all.change(number, &command, NOW).unwrap();
    let call = &frames(&out)[0];
    assert_eq!(
        (&call["op"], &call["name"]),
        (&json!(op.as_str()), &json!(Join::NAME))
    );
    let done = Server::Done {
        op: op.clone(),
        output: json!(true),
    };
    hear(&mut all, socket, done);
    let output = json!(true);
    assert_eq!(news(&mut all), [News::Done { op, output }]);

    // The account's own work isn't the app's.
    let out = all.end_session(number, id("s9"), NOW);
    let op = id(frames(&out)[0]["op"].as_str().unwrap());
    let output = Value::Null;
    hear(&mut all, socket, Server::Done { op, output });
    assert!(news(&mut all).is_empty());
}

#[test]
fn an_operation_from_an_outbox_leaves_only_while_online() {
    let call = || Call::new(id("op1"), NOW.unix, &Join {}).unwrap();
    let (mut all, number, socket) = online();
    let out = all.transmit(number, call(), NOW);
    assert_eq!(frames(&out)[0]["type"], "command");
    let closed = Event::Closed {
        socket,
        refused: None,
    };
    all.handle(closed, NOW);
    assert!(all.transmit(number, call(), NOW).is_empty());
    assert!(all.check(number, call(), NOW).is_empty());
}

/// The lists know three streams. Whatever another one says isn't about them, even if it
/// looks the same.
/// A channel that Mira may read.
fn readable(name: &str) -> Value {
    use aulora_api::access::{Permission, Permissions};
    let may = Permissions::of(&[Permission::ViewChannel, Permission::ReadHistory]);
    let mut channel = channel(name, "text", 0);
    channel["permissions"] = json!(may);
    channel
}

fn unread(channel: &str, count: u32, mentions: u32, read: i64, cursor: i64) -> Value {
    json!({"channel": channel, "read": read, "unread": count, "mentions": mentions,
        "massMentions": 0, "threads": 0, "lastAt": null, "lastAuthor": null, "cursor": cursor})
}

fn subscribed(out: &[Do]) -> Vec<(String, Value)> {
    let frames = frames(out).into_iter();
    let frames = frames.filter(|frame| frame["type"] == "subscribe");
    frames
        .map(|frame| {
            (
                frame["stream"].as_str().unwrap().into(),
                frame["cursor"].clone(),
            )
        })
        .collect()
}

#[test]
fn unread_messages_are_counted_and_followed() {
    const UNREAD: &str = "/v2/query/chat.unread";
    let (mut all, number, socket) = online();
    let snapshot = |stream: &str, data| Server::Snapshot {
        stream: stream.into(),
        head: 1,
        data,
    };
    // Each has to be the next one of its stream, or it is skipped.
    let event = |stream: &str, seq, kind: &str, data| Server::Event {
        stream: stream.into(),
        seq,
        kind: kind.into(),
        data: Some(data),
    };
    hear(
        &mut all,
        socket,
        snapshot("user:mira", user(true, &[], false)),
    );
    // The second one can't be read, so it has no counts.
    let channels = [readable("c1"), channel("c2", "text", 1)];
    let out = hear(
        &mut all,
        socket,
        snapshot("workspace", workspace(&[], &channels)),
    );
    let ticket = sent(&out, UNREAD);
    let out = all.handle(reply(ticket, json!([unread("c1", 3, 1, 4, 7)])), NOW);
    assert_eq!(subscribed(&out), [("activity:c1".into(), json!(7))]);
    let count = |all: &Accounts| {
        let account = all.account(number).unwrap();
        let one = account
            .unread(&id("c1"))
            .map(|one| (one.unread, one.mentions));
        (one, account.waiting().for_you, account.waiting().activity)
    };
    assert_eq!(count(&all), (Some((3, 1)), 1, true));

    // An event, and then an answer that is older than it.
    hear(
        &mut all,
        socket,
        event("activity:c1", 8, "activity", unread("c1", 5, 2, 4, 8)),
    );
    let read = event("user:mira", 2, "read", json!({"id": "c1", "seq": 8}));
    let ticket = sent(&hear(&mut all, socket, read), UNREAD);
    all.handle(reply(ticket, json!([unread("c1", 3, 1, 4, 7)])), NOW);
    assert_eq!(count(&all).0, Some((5, 2)));
    // One that knows that everything was read on another device.
    let read = event("user:mira", 3, "read", json!({"id": "c1", "seq": 9}));
    let ticket = sent(&hear(&mut all, socket, read), UNREAD);
    let out = all.handle(reply(ticket, json!([unread("c1", 0, 0, 9, 8)])), NOW);
    assert!(subscribed(&out).is_empty());
    assert_eq!(count(&all), (Some((0, 0)), 0, false));

    // Several threads were seen elsewhere, which asks once.
    let seen = |seq| event("user:mira", seq, "threads", json!({}));
    let wakes = |out: &[Do]| -> Vec<u64> {
        let after = |one: &Do| match one {
            Do::Wake {
                timer: Timer::Counts(own),
                after,
            } if *own == number => Some(*after),
            _ => None,
        };
        out.iter().filter_map(after).collect()
    };
    assert_eq!(wakes(&hear(&mut all, socket, seen(4))).len(), 1);
    assert!(wakes(&hear(&mut all, socket, seen(5))).is_empty());
    let ticket = sent(&all.handle(Event::Woke(Timer::Counts(number)), NOW), UNREAD);

    // Without the channel nothing of it is left, also not from an answer on its way.
    let lost = event("workspace", 2, "access", access(&[], false));
    hear(&mut all, socket, lost);
    assert_eq!(count(&all), (None, 0, false));
    all.handle(reply(ticket, json!([unread("c1", 9, 9, 9, 99)])), NOW);
    assert_eq!(count(&all), (None, 0, false));
}

/// The server allows only so many streams, and whoever has more channels hears of the rest late.
#[test]
fn a_new_channel_takes_the_stream_of_the_quietest() {
    const UNREAD: &str = "/v2/query/chat.unread";
    let (mut all, _, socket) = online();
    let member = Server::Snapshot {
        stream: "user:mira".into(),
        head: 1,
        data: user(true, &[], false),
    };
    hear(&mut all, socket, member);
    let names: Vec<String> = (100..280).map(|at| format!("c{at}")).collect();
    let channels: Vec<Value> = names.iter().map(|name| readable(name)).collect();
    let lists = Server::Snapshot {
        stream: "workspace".into(),
        head: 1,
        data: workspace(&[], &channels),
    };
    let ticket = sent(&hear(&mut all, socket, lists), UNREAD);
    let counts = names.iter().zip(100..).map(|(name, at)| {
        let mut one = unread(name, 0, 0, 1, 7);
        one["lastAt"] = json!(at);
        one
    });
    let counts: Vec<Value> = counts.collect();
    let out = all.handle(reply(ticket, json!(counts)), NOW);
    assert_eq!(subscribed(&out).len(), 180);

    // Nobody has written there yet, and the ID says when it was made.
    let new = format!("{:012x}{:020x}", NOW.unix, 1);
    let made = Server::Event {
        stream: "workspace".into(),
        seq: 2,
        kind: "channel".into(),
        data: Some(readable(&new)),
    };
    let ticket = sent(&hear(&mut all, socket, made), UNREAD);
    let out = all.handle(reply(ticket, json!([unread(&new, 0, 0, 0, 0)])), NOW);
    // The old one goes first, or the server could have no room.
    let streams = frames(&out).into_iter().filter(|frame| {
        let kind = frame["type"].as_str();
        kind.is_some_and(|kind| kind.ends_with("subscribe"))
    });
    let streams: Vec<Value> = streams.collect();
    let expected = [
        json!({"type": "unsubscribe", "stream": "activity:c100"}),
        json!({"type": "subscribe", "stream": format!("activity:{new}"), "cursor": 0}),
    ];
    assert_eq!(streams, expected);
}

/// Each mark asks for the counts of one channel, and each answer would like the others again in a
/// minute.
#[test]
fn whoever_reads_all_the_time_still_hears_of_the_channels_without_a_stream() {
    const UNREAD: &str = "/v2/query/chat.unread";
    let (mut all, number, socket) = online();
    let at = |ticks: u64| Now {
        ticks,
        unix: NOW.unix + i64::try_from(ticks).unwrap(),
    };
    // As the thread of the timers does it: a newer one replaces the one that runs.
    let rings = |out: &[Do], now: u64, timer: Timer, before: Option<u64>| {
        let found = out.iter().rev().find_map(|one| match one {
            Do::Wake { timer: own, after } if *own == timer => Some(now + after),
            _ => None,
        });
        found.or(before)
    };
    let counts = Timer::Counts(number);
    let member = Server::Snapshot {
        stream: "user:mira".into(),
        head: 1,
        data: user(true, &[], false),
    };
    hear(&mut all, socket, member);
    // One more than there are streams for. Something happened last in the first one.
    let names: Vec<String> = (100..281).map(|at| format!("c{at}")).collect();
    let channels: Vec<Value> = names.iter().map(|name| readable(name)).collect();
    let lists = Server::Snapshot {
        stream: "workspace".into(),
        head: 1,
        data: workspace(&[], &channels),
    };
    let ticket = sent(&hear(&mut all, socket, lists), UNREAD);
    let found = names.iter().zip((100..281).rev()).map(|(name, at)| {
        let mut one = unread(name, 0, 0, 1, 7);
        one["lastAt"] = json!(at);
        one
    });
    let found: Vec<Value> = found.collect();
    let out = all.handle(reply(ticket, json!(found)), at(0));
    assert_eq!(subscribed(&out).len(), 180);
    let mut due = rings(&out, 0, counts, None);
    assert_eq!(due, Some(60_000));

    for (seq, now) in [(2, 25_000), (3, 50_000)] {
        let read = Server::Event {
            stream: "user:mira".into(),
            seq,
            kind: "read".into(),
            data: Some(json!({"id": "c100", "seq": seq})),
        };
        let frame = Event::Received {
            socket,
            frame: read,
        };
        let out = all.handle(frame, at(now));
        due = rings(&out, now, counts, due);
        let mut one = unread("c100", 0, 0, seq, 7);
        one["lastAt"] = json!(280);
        let answer = reply(sent(&out, UNREAD), json!([one]));
        due = rings(&all.handle(answer, at(now)), now, counts, due);
    }
    assert_eq!(due, Some(60_000));

    let out = all.handle(Event::Woke(counts), at(60_000));
    let asked = out.iter().find_map(|one| match one {
        Do::Send { ask, .. } if ask.path == UNREAD => ask.body.as_ref(),
        _ => None,
    });
    let asked: Value = serde_json::from_str(asked.unwrap().expose()).unwrap();
    assert_eq!(asked["channels"], json!(["c280"]));
    let answer = reply(sent(&out, UNREAD), json!([unread("c280", 1, 1, 1, 8)]));
    let out = all.handle(answer, at(60_000));
    let account = all.account(number).unwrap();
    assert_eq!(account.unread(&id("c280")).unwrap().mentions, 1);
    // And so on, every minute.
    assert_eq!(rings(&out, 60_000, counts, None), Some(120_000));
}

/// The same for what a busy server left open.
#[test]
fn a_later_failure_puts_no_question_off() {
    const UNREAD: &str = "/v2/query/chat.unread";
    let (mut all, number, socket) = online();
    let snapshot = |stream: &str, data| Server::Snapshot {
        stream: stream.into(),
        head: 1,
        data,
    };
    let member = snapshot("user:mira", user(true, &[], false));
    hear(&mut all, socket, member);
    let lists = snapshot("workspace", workspace(&[], &[readable("c1")]));
    let first = sent(&hear(&mut all, socket, lists), UNREAD);
    let read = Server::Event {
        stream: "user:mira".into(),
        seq: 2,
        kind: "read".into(),
        data: Some(json!({"id": "c1", "seq": 4})),
    };
    let second = sent(&hear(&mut all, socket, read), UNREAD);
    let fails = |all: &mut Accounts, ticket, ticks| {
        let silence = Event::Replied {
            ticket,
            reply: None,
            refused: None,
        };
        let out = all.handle(silence, Now { ticks, ..NOW });
        let again =
            |one: &Do| matches!(one, Do::Wake { timer: Timer::Again(own), .. } if *own == number);
        out.iter().any(again)
    };
    assert!(fails(&mut all, first, 0));
    assert!(!fails(&mut all, second, 3_000));
    let now = Now {
        ticks: 5_000,
        ..NOW
    };
    let out = all.handle(Event::Woke(Timer::Again(number)), now);
    let asks = |one: &&Do| matches!(one, Do::Send { ask, .. } if ask.path == UNREAD);
    assert_eq!(out.iter().filter(asks).count(), 2);
    // Nothing waits any more, so the next failure sets it again.
    assert!(fails(&mut all, sent(&out, UNREAD), 6_000));
}

#[test]
fn a_thread_that_was_seen_elsewhere_stays_seen() {
    const UNREAD: &str = "/v2/query/chat.unread";
    let (mut all, number, socket) = online();
    let snapshot = |stream: &str, data| Server::Snapshot {
        stream: stream.into(),
        head: 1,
        data,
    };
    let event = |seq, kind: &str, data| Server::Event {
        stream: "user:mira".into(),
        seq,
        kind: kind.into(),
        data: Some(data),
    };
    let counts = |threads: u32| {
        let mut one = unread("c1", 0, 0, 4, 7);
        one["threads"] = json!(threads);
        json!([one])
    };
    let threads = |all: &Accounts| {
        let account = all.account(number).unwrap();
        account.unread(&id("c1")).map(|one| one.threads)
    };
    let me = snapshot("user:mira", user(true, &[], false));
    hear(&mut all, socket, me);
    let lists = snapshot("workspace", workspace(&[], &[readable("c1")]));
    let ticket = sent(&hear(&mut all, socket, lists), UNREAD);
    all.handle(reply(ticket, counts(1)), NOW);
    assert_eq!(threads(&all), Some(1));
    // This answer takes its time, and the thread is seen on another device meanwhile.
    let read = event(2, "read", json!({"id": "c1", "seq": 4}));
    let slow = sent(&hear(&mut all, socket, read), UNREAD);
    hear(&mut all, socket, event(3, "threads", json!({})));
    let out = all.handle(Event::Woke(Timer::Counts(number)), NOW);
    all.handle(reply(sent(&out, UNREAD), counts(0)), NOW);
    assert_eq!(threads(&all), Some(0));
    all.handle(reply(slow, counts(1)), NOW);
    assert_eq!(threads(&all), Some(0));
}

/// Their phone was busy for weeks while this device was off. So a snapshot takes the place of the
/// person's own events, and the other streams go on from where they were.
#[test]
fn a_later_snapshot_of_the_person_asks_for_rights_and_all_counts() {
    const UNREAD: &str = "/v2/query/chat.unread";
    let (mut all, number, socket) = online();
    let snapshot = |stream: &str, head, data| Server::Snapshot {
        stream: stream.into(),
        head,
        data,
    };
    let hears = |all: &mut Accounts, stream: &str, head, data| {
        hear(all, socket, snapshot(stream, head, data))
    };
    let out = hears(&mut all, "user:mira", 1, user(true, &[], false));
    assert!(!out.iter().any(is_counting), "nothing was missed yet");
    let channels = [readable("c1")];
    let out = hears(&mut all, "workspace", 1, workspace(&[], &channels));
    let ticket = sent(&out, UNREAD);
    let out = all.handle(reply(ticket, json!([unread("c1", 3, 1, 4, 7)])), NOW);
    assert_eq!(subscribed(&out), [("activity:c1".into(), json!(7))]);

    // Another view asks for the same once more, and nothing was missed.
    let event = Server::Event {
        stream: "user:mira".into(),
        seq: 2,
        kind: "note".into(),
        data: Some(json!({"id": "theo"})),
    };
    hear(&mut all, socket, event);
    let out = hears(&mut all, "user:mira", 2, user(true, &[], false));
    let asks = |one: &Do| is_counting(one) || matches!(one, Do::Send { .. });
    assert!(!out.iter().any(asks), "{out:?}");

    let out = hears(&mut all, "user:mira", 9_000, user(true, &[], false));
    assert!(out.iter().any(is_counting));
    let rights = sent(&out, "/v2/query/access.channels");
    let mut page = access(&channels, false);
    page["me"]["owner"] = json!(true);
    all.handle(reply(rights, page), NOW);
    // It has a stream of its own, which says nothing of what was read on the phone.
    let out = all.handle(Event::Woke(Timer::Counts(number)), NOW);
    let ticket = sent(&out, UNREAD);
    all.handle(reply(ticket, json!([unread("c1", 0, 0, 9, 7)])), NOW);
    let account = all.account(number).unwrap();
    assert!(account.lists.me().unwrap().owner);
    assert_eq!(account.unread(&id("c1")).unwrap().unread, 0);
    // Once is enough.
    let out = all.handle(Event::Woke(Timer::Counts(number)), NOW);
    assert!(out.is_empty(), "{out:?}");
}

fn is_counting(one: &Do) -> bool {
    matches!(
        one,
        Do::Wake {
            timer: Timer::Counts(_),
            ..
        }
    )
}

#[test]
fn what_someone_has_hidden_is_asked_for_until_all_of_it_is_here() {
    const MORE: &str = "/v2/query/access.preferences";
    let (mut all, number, socket) = online();
    let hidden = |channel: &str| json!([{"channel": channel, "pinnedAt": null, "hidden": true}]);
    let mut own = user(true, &[], false);
    own["preferences"] = hidden("c1");
    own["morePreferences"] = json!(true);
    let snapshot = Server::Snapshot {
        stream: "user:mira".into(),
        head: 1,
        data: own,
    };
    let ticket = sent(&hear(&mut all, socket, snapshot), MORE);
    let page = |channel: &str, more: bool| json!({"preferences": hidden(channel), "more": more});
    let out = all.handle(reply(ticket, page("c2", true)), NOW);
    all.handle(reply(sent(&out, MORE), page("c3", false)), NOW);
    let lists = &all.account(number).unwrap().lists;
    let is_hidden = ["c1", "c2", "c3", "c4"].map(|one| lists.is_hidden(&id(one)));
    assert_eq!(is_hidden, [true, true, true, false]);
}

/// All windows close, and the app goes on in the tray or not at all.
#[test]
fn without_a_window_only_an_app_that_keeps_hearing_hears_everything() {
    const UNREAD: &str = "/v2/query/chat.unread";
    for hears in [true, false] {
        let (mut all, number, socket) = online();
        all.keep_hearing(hears);
        let snapshot = |stream: &str, data| Server::Snapshot {
            stream: stream.into(),
            head: 1,
            data,
        };
        let member = snapshot("user:mira", user(true, &[], false));
        hear(&mut all, socket, member);
        let channels = [readable("c1")];
        let lists = snapshot("workspace", workspace(&[], &channels));
        let ticket = sent(&hear(&mut all, socket, lists), UNREAD);
        all.handle(reply(ticket, json!([unread("c1", 0, 0, 4, 7)])), NOW);
        let frames = frames(&all.shown(false, NOW));
        // Nobody is at this device either way.
        let away = json!({"type": "activity", "active": false});
        assert!(frames.contains(&away));
        let rests = frames.iter().filter(|one| one["type"] == "unsubscribe");
        let rests: Vec<&str> = rests.map(|one| one["stream"].as_str().unwrap()).collect();
        let rest: &[&str] = if hears {
            &[]
        } else {
            &["activity:c1", "people", "workspace"]
        };
        assert_eq!(rests, rest);
        // The counts that no stream brings.
        let read = Server::Event {
            stream: "user:mira".into(),
            seq: 2,
            kind: "threads".into(),
            data: Some(json!({})),
        };
        hear(&mut all, socket, read);
        let out = all.handle(Event::Woke(Timer::Counts(number)), NOW);
        assert_eq!(!out.is_empty(), hears);
        if !hears {
            continue;
        }
        let count = Server::Event {
            stream: "activity:c1".into(),
            seq: 8,
            kind: "activity".into(),
            data: Some(unread("c1", 2, 1, 4, 8)),
        };
        hear(&mut all, socket, count);
        let mut renamed = workspace(&[], &channels)["workspace"].clone();
        renamed["name"] = json!("Harbor");
        let renamed = Server::Event {
            stream: "workspace".into(),
            seq: 2,
            kind: "workspace".into(),
            data: Some(renamed),
        };
        hear(&mut all, socket, renamed);
        let account = all.account(number).unwrap();
        assert_eq!(account.waiting().for_you, 1);
        assert_eq!(account.name(), "Harbor");
    }
}

/// The app starts straight into the tray, or someone signs in from another program.
#[test]
fn an_account_that_comes_without_a_window_keeps_hearing_too() {
    let (mut all, _) = Accounts::new(Device::default(), chance());
    all.keep_hearing(true);
    let saved = Saved {
        accounts: vec![kept("https://chat.example.org", "mira")],
        visit: None,
    };
    let out = all.handle(Event::Recalled(Ok(saved)), NOW);
    let socket = sockets(&out)[0];
    let welcome = Server::Welcome {
        epoch: NOW.unix,
        user: id("mira"),
        session: id("s1"),
    };
    let away = json!({"type": "activity", "active": false});
    assert!(frames(&hear(&mut all, socket, welcome)).contains(&away));
    let member = Server::Snapshot {
        stream: "user:mira".into(),
        head: 1,
        data: user(true, &[], false),
    };
    let streams: Vec<String> = subscribed(&hear(&mut all, socket, member))
        .into_iter()
        .map(|(stream, _)| stream)
        .collect();
    assert_eq!(streams, ["people", "workspace"]);
}

#[test]
fn another_stream_never_changes_the_lists() {
    let (mut all, number, socket) = online();
    let user = Server::Snapshot {
        stream: "user:mira".into(),
        head: 1,
        data: crate::fixtures::user(true, &[], false),
    };
    hear(&mut all, socket, user);
    let (_reader, _) = all.follow(number, "chat:c1", None, NOW).unwrap();
    let outside = crate::fixtures::user(false, &[], false);
    let chat = Server::Snapshot {
        stream: "chat:c1".into(),
        head: 1,
        data: outside,
    };
    hear(&mut all, socket, chat);
    let event = Server::Event {
        stream: "chat:c1".into(),
        seq: 2,
        kind: "access".into(),
        data: Some(json!({"me": null, "channels": [], "more": false})),
    };
    hear(&mut all, socket, event);
    let account = all.account(number).unwrap();
    assert_eq!(account.lists.standing(), crate::Standing::Member);
}

#[test]
fn a_file_goes_in_parts_and_comes_back_from_its_address() {
    let (mut all, _) = started(vec![kept("https://chat.example.org", "mira")]);
    let number = all.all()[0].number;
    let bytes = Bytes(b"tiles".to_vec());
    let path = "/v2/attachments/a1/original/0";
    let (ticket, out) = all.put(number, path.into(), bytes.clone()).unwrap();
    assert!(matches!(&out[..], [Do::Put { token, .. }] if token.expose() == "t0ken"));
    assert!(!format!("{out:?}").contains("116"), "no byte is printed");
    let arrived = Event::Replied {
        ticket,
        reply: Some(Reply {
            status: 204,
            body: String::new(),
        }),
        refused: None,
    };
    all.handle(arrived, NOW);
    let answer = Ok(String::new());
    assert_eq!(
        told(&mut all),
        [Told::Answer {
            number,
            ticket,
            answer
        }]
    );

    // An address is a path on the account's own server, whatever the server says.
    for elsewhere in ["https://b.example/x", "@b.example/x", ".b.example/x", ""] {
        assert!(all.fetch(number, elsewhere, None).is_none(), "{elsewhere}");
    }
    let address = "/v2/attachments/content/t1";
    let mut fetch = |status: u16, body: Option<Bytes>| {
        let (ticket, _) = all.fetch(number, address, Some(0..5)).unwrap();
        let event = Event::Fetched {
            ticket,
            status,
            bytes: body,
        };
        all.handle(event, NOW);
        match told(&mut all).remove(0) {
            Told::Fetched { bytes, .. } => bytes,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(fetch(206, Some(bytes.clone())), Ok(bytes));
    assert_eq!(fetch(0, None).unwrap_err().code, Code::Unavailable);
    let why = json!({"code": "not_found", "message": "Not there."}).to_string();
    let gone = fetch(404, Some(Bytes(why.into_bytes()))).unwrap_err();
    assert_eq!(gone.code, Code::NotFound);
}

#[test]
fn a_link_from_anywhere_leaves_the_page_as_it_is() {
    let (mut all, _) = started(vec![]);
    all.begin();
    all.act(Act::Address("http://chat.example.org"), NOW);
    let said = |all: &Accounts| {
        let problem = all.enter().unwrap().problem();
        problem.map(|problem| problem.message().to_owned())
    };
    let before = said(&all);
    assert!(before.is_some());
    let link = "aulora://auth/callback?code=x&tx=y&server=https%3A%2F%2Fchat.example.org";
    assert!(all.returned(link, NOW).is_empty());
    assert_eq!(said(&all), before);
}

#[test]
fn what_no_sign_in_waits_for_is_passed_on_and_never_printed() {
    let link = "aulora://auth/callback?code=x&tx=y&server=https%3A%2F%2Fchat.example.org";
    let returned = Told::Returned {
        address: Secret::new(link),
    };
    let (mut all, _) = started(vec![]);
    told(&mut all);
    assert!(all.returned(link, NOW).is_empty());
    assert_eq!(told(&mut all), std::slice::from_ref(&returned));
    assert!(!format!("{returned:?}").contains("code"));

    // The app was started by it, so the saved sign-ins come later.
    let (mut all, _) = Accounts::new(Device::default(), chance());
    assert!(all.returned(link, NOW).is_empty());
    assert!(told(&mut all).is_empty());
    all.handle(Event::Recalled(Ok(Saved::default())), NOW);
    assert_eq!(told(&mut all), [Told::Ready { lost: false }, returned]);
}

#[test]
fn a_password_goes_to_its_own_path_and_only_once() {
    let (mut all, _) = started(vec![kept("https://chat.example.org", "mira")]);
    let number = all.all()[0].number;
    let request = || Request::post("/v2/auth/confirm", &json!({"password": "owner-owner"}));
    let (ticket, out) = all.call(number, request()).unwrap();
    let [Do::Send { token, ask, .. }] = &out[..] else {
        panic!("{out:?}");
    };
    assert!(token.is_some());
    assert_eq!(ask.path, "/v2/auth/confirm");
    assert!(!format!("{out:?}").contains("owner-owner"));

    // Nobody answered, so it may have worked. That is for the app to find out.
    let nobody = Event::Replied {
        ticket,
        reply: None,
        refused: None,
    };
    assert!(all.handle(nobody, NOW).is_empty());
    let said = told(&mut all);
    let [Told::Answer { answer, .. }] = &said[..] else {
        panic!("{said:?}");
    };
    assert_eq!(answer.as_ref().unwrap_err().code, Code::Unavailable);
    assert!(all.call(number + 9, request()).is_none());
}
