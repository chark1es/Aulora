use std::cell::Cell;

use aulora_account::{
    Departed, Kept, Saved, Unopened,
    fixtures::{access, channel, direct, person, user, workspace},
};
use aulora_api::{
    Code, Config, Failure, Server, SessionOver,
    access::{Permission, Permissions},
};
use aulora_api_client::{Gate, Origin, Reply, Secret};
use serde_json::{Value, json};

use super::*;
use crate::{asking::Choice, view::Sign};

const NOW: Now = Now {
    ticks: 0,
    unix: 1_800_000_000_000,
};
const SERVER: &str = "https://chat.example.org";
/// An app's own words, which name its system's settings.
const AUTHORITY: &str = "Install your organization’s certificate authority in the settings.";

fn later(ticks: u64) -> Now {
    Now { ticks, ..NOW }
}

/// The same in every run, and never the same twice: two messages with one ID would be one.
fn chance() -> Chance {
    fn bytes() -> Option<[u8; 64]> {
        thread_local! {
            static COUNT: Cell<u64> = const { Cell::new(0) };
        }
        let mut bytes = std::array::from_fn(|at| at as u8);
        bytes[..8].copy_from_slice(&COUNT.replace(COUNT.get() + 1).to_be_bytes());
        Some(bytes)
    }
    Chance { unit: || 1., bytes }
}

fn started(saved: Result<Saved, Unopened>) -> (Client, Vec<Do>) {
    let device = Device {
        name: "Pixel 8".into(),
        platform: "android".into(),
    };
    let (mut client, first) = Client::new(device, chance(), AUTHORITY);
    assert!(matches!(first[..], [Do::Recall]));
    assert!(client.view().is_none());
    assert!(client.shown(true, NOW).is_empty());
    let out = client.handle(Event::Recalled(saved), NOW);
    (client, out)
}

fn kept(user: &str) -> Kept {
    Kept {
        origin: Origin::parse(SERVER).unwrap(),
        user: Id::new(user).unwrap(),
        session: Id::new("s1").unwrap(),
        token: Secret::new("t0ken"),
        deleting: false,
        lapsed: None,
    }
}

fn one_account() -> (Client, Vec<Do>) {
    started(Ok(Saved {
        accounts: vec![kept("mira")],
        visit: None,
    }))
}

/// The requests, each with its ticket, path and body.
fn sent(out: &[Do]) -> Vec<(u64, &str, Value)> {
    out.iter()
        .filter_map(|one| match one {
            Do::Send { ticket, ask, .. } => {
                let body = ask.body.as_ref().map(|body| body.expose());
                let body = body.map_or(Value::Null, |text| serde_json::from_str(text).unwrap());
                Some((*ticket, ask.path.as_str(), body))
            }
            _ => None,
        })
        .collect()
}

/// The ticket and the body of the only request, which goes to `path`.
fn only(out: &[Do], path: &str) -> (u64, Value) {
    let mut requests = sent(out);
    assert_eq!(requests.len(), 1, "{out:?}");
    let (ticket, to, body) = requests.remove(0);
    assert_eq!(to, path);
    (ticket, body)
}

fn socket(out: &[Do]) -> u64 {
    let open = out.iter().find_map(|one| match one {
        Do::Open { socket, token, .. } => {
            assert_eq!(token.expose(), "t0ken");
            Some(*socket)
        }
        _ => None,
    });
    open.expect("a socket")
}

fn saved(out: &[Do]) -> &Saved {
    let found = out.iter().find_map(|one| match one {
        Do::Keep { saved, .. } => Some(saved),
        _ => None,
    });
    found.expect("something to keep")
}

fn reply(ticket: u64, status: u16, body: Value) -> Event {
    Event::Replied {
        ticket,
        reply: Some(Reply {
            status,
            body: body.to_string(),
        }),
        refused: None,
    }
}

fn silence(ticket: u64) -> Event {
    Event::Replied {
        ticket,
        reply: None,
        refused: None,
    }
}

fn typed(fields: &[(Kind, &str)]) -> Typed {
    let mut typed = Typed::default();
    for (kind, text) in fields {
        typed.put(*kind, (*text).into());
    }
    typed
}

fn go(client: &mut Client, fields: &[(Kind, &str)]) -> Vec<Do> {
    client.act(&Action::Continue, &typed(fields), NOW)
}

/// The screen on top. Each look also checks that it is the same one for a phone that keeps
/// all of them.
fn view(client: &mut Client) -> View {
    let view = client.view().expect("a screen");
    let mut open = client.open().expect("screens");
    let top = open.stack.as_mut().and_then(|(_, screens)| screens.pop());
    let top = open.cover.or(top).unwrap_or(open.workspaces);
    assert_eq!(top, view);
    // The phones draw the rows of nothing else.
    let shape = &view.shape;
    let has_rows = shape.is_list || shape.paper.is_some() || shape.day.is_some();
    assert!(
        view.rows.is_empty() || has_rows,
        "{} shows no rows",
        shape.title
    );
    // What the apps call “More” says nothing of what it does, so it only opens something.
    for row in &view.rows {
        use crate::{board, channels, drive, notes};
        let opens = matches!(
            &row.more,
            None | Some(
                Action::Board(_, board::Act::Open(_))
                    | Action::Channels(_, channels::Act::Open(_))
                    | Action::Drive(_, drive::Act::Open(_))
                    | Action::Notes(_, notes::Act::Open(_) | notes::Act::Browse(_))
            )
        );
        assert!(opens, "{row:?}");
    }
    view
}

fn status(client: &mut Client) -> String {
    view(client).status.unwrap_or_default()
}

fn titles(client: &mut Client) -> Vec<String> {
    rows(client).into_iter().map(|row| row.title).collect()
}

/// Without those at the top of a workspace that lead to its files, its people and its channels.
fn rows(client: &mut Client) -> Vec<Row> {
    use crate::{channels, drive, people};
    let mut rows = view(client).rows;
    rows.retain(|row| {
        let leads = matches!(
            &row.tap,
            Some((
                Action::OpenThreads(_)
                    | Action::People(
                        _,
                        people::Act::Open(people::Pane::Members | people::Pane::New)
                    )
                    | Action::Channels(_, channels::Act::Open(channels::Pane::Manage))
                    | Action::Drive(_, drive::Act::Open(drive::Pane::Home)),
                _
            ))
        );
        !leads
    });
    rows
}

/// Every account asks by itself for its meetings and its connections, whatever a test is about.
fn is_aside(one: &Do) -> bool {
    match one {
        Do::Send { ask, .. } => ask.path == "/v2/query/connections.list",
        Do::Frame { text, .. } => text.contains(r#""stream":"meetings""#),
        _ => false,
    }
}

fn frame(client: &mut Client, socket: u64, frame: Server) -> Vec<Do> {
    let mut out = client.handle(Event::Received { socket, frame }, NOW);
    out.retain(|one| !is_aside(one));
    out
}

fn snapshot(stream: &str, data: Value) -> Server {
    Server::Snapshot {
        stream: stream.into(),
        head: 1,
        data,
    }
}

fn welcome() -> Server {
    Server::Welcome {
        epoch: NOW.unix,
        user: Id::new("mira").unwrap(),
        session: Id::new("s1").unwrap(),
    }
}

/// The answer of a server that this client can use.
fn open_gate(out: &[Do]) -> Event {
    let [Do::Check { ticket, origin }] = out else {
        panic!("the version wasn't asked for: {out:?}")
    };
    assert_eq!(origin.as_str(), SERVER);
    let config = Config {
        api_version: 2,
        version: "2.0.0".into(),
        min_client_version: "2.0.0".into(),
        recommended_client_version: None,
        capabilities: vec![],
    };
    Event::Checked {
        ticket: *ticket,
        gate: Gate::Open(Box::new(config)),
        refused: None,
    }
}

fn session() -> Value {
    json!({"type": "session", "user": "mira", "session": "s1", "token": "t0ken"})
}

/// At the ways to sign in, on a phone without any account.
fn at_the_ways() -> Client {
    let (mut client, out) = started(Ok(Saved::default()));
    assert!(out.is_empty());
    let out = go(&mut client, &[(Kind::Address, "chat.example.org")]);
    let gate = open_gate(&out);
    let out = client.handle(gate, NOW);
    let (ticket, _) = only(&out, "/v2/setup");
    let setup = json!({"claimed": true, "complete": true});
    let out = client.handle(reply(ticket, 200, setup), NOW);
    let (ticket, _) = only(&out, "/v2/auth/methods");
    let methods = json!({"local": true, "register": false, "minPasswordLength": 12,
        "providers": [{"id": "google", "name": "Google"}]});
    client.handle(reply(ticket, 200, methods), NOW);
    client
}

#[test]
fn someone_signs_in_and_sees_their_channels() {
    let mut client = at_the_ways();
    let shape = view(&mut client).shape;
    assert_eq!(shape.fields, [Kind::Email, Kind::Password]);
    let labels: Vec<_> = shape.buttons.iter().map(|b| b.label.as_str()).collect();
    assert_eq!(
        labels,
        ["Sign in", "Continue with Google", "Forgot your password?"]
    );
    let fields = [
        (Kind::Email, "mira@example.org"),
        (Kind::Password, "secret"),
    ];
    let out = go(&mut client, &fields);
    let (ticket, body) = only(&out, "/v2/auth/sign-in");
    assert_eq!(body["device"]["name"], "Pixel 8");
    assert!(view(&mut client).busy);
    let out = client.handle(reply(ticket, 200, session()), NOW);
    // It is kept before anything else happens with it.
    assert!(matches!(out[0], Do::Keep { .. }));
    assert_eq!(saved(&out).accounts, [kept("mira")]);

    let socket = socket(&out);
    assert_eq!(status(&mut client), "Connecting…");
    let out = frame(&mut client, socket, welcome());
    let asked: Vec<_> = out
        .iter()
        .filter_map(|one| match one {
            Do::Frame { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        asked,
        [r#"{"type":"subscribe","stream":"user:mira","cursor":null}"#]
    );
    let directs = [direct("d1", &["mira", "theo"])];
    let out = frame(
        &mut client,
        socket,
        snapshot("user:mira", user(true, &directs, false)),
    );
    let (ticket, body) = only(&out, "/v2/query/people.by_id");
    assert_eq!(body, json!({"users": ["theo"]}));
    frame(
        &mut client,
        socket,
        snapshot(
            "workspace",
            workspace(&[], &[channel("general", "text", 0)]),
        ),
    );
    client.handle(
        reply(ticket, 200, json!([person("theo", "Theo Park", None)])),
        NOW,
    );
    assert_eq!(view(&mut client).shape.title, "Ridgeline");
    assert_eq!(
        titles(&mut client),
        ["Channels", "general", "Conversations", "Theo Park"]
    );
    assert_eq!(view(&mut client).status, None);

    // The rows that stay are the same rows.
    let before = rows(&mut client);
    let fewer = Server::Event {
        stream: "user:mira".into(),
        seq: 2,
        kind: "access".into(),
        data: Some(access(&[], false)),
    };
    frame(&mut client, socket, fewer);
    assert_eq!(rows(&mut client), before[2..]);
    assert!(client.back());
    assert_eq!(titles(&mut client), ["Ridgeline"]);
    assert!(!client.back());
}

#[test]
fn a_server_that_cant_be_used_says_why_and_gets_nothing() {
    let (mut client, _) = started(Ok(Saved::default()));
    assert!(go(&mut client, &[(Kind::Address, "http://chat.example.org")]).is_empty());
    assert!(status(&mut client).contains("https://"));
    for (gate, refused, words) in [
        (Gate::Offline, None, "Can’t reach"),
        (Gate::Unknown, None, "isn’t an Aulora server"),
        (Gate::OldServer, None, "1.x"),
        (Gate::Offline, Some(Refusal::UnknownAuthority), "authority"),
        (Gate::Offline, Some(Refusal::Expired), "expired"),
        (Gate::Offline, Some(Refusal::WrongName), "another address"),
    ] {
        let out = go(&mut client, &[(Kind::Address, "chat.example.org")]);
        let [Do::Check { ticket, .. }] = out[..] else {
            panic!("{out:?}")
        };
        assert!(view(&mut client).busy);
        let event = Event::Checked {
            ticket,
            gate,
            refused,
        };
        assert!(client.handle(event, NOW).is_empty());
        assert!(status(&mut client).contains(words), "{words}");
        if refused == Some(Refusal::UnknownAuthority) {
            assert_eq!(status(&mut client), AUTHORITY);
        }
        // What was typed is still there.
        assert_eq!(client.typed(Kind::Address), "chat.example.org");
    }
}

#[test]
fn a_visit_is_saved_before_the_browser_opens_and_survives_the_app() {
    let mut client = at_the_ways();
    let google = Action::Provider("google".into());
    let out = client.act(&google, &Typed::default(), NOW);
    let [Do::Keep { ticket, saved, .. }] = &out[..] else {
        panic!("{out:?}")
    };
    assert!(saved.visit.is_some());
    let out = client.handle(
        Event::Saved {
            ticket: *ticket,
            kept: true,
            gone: Departed::Gone,
        },
        NOW,
    );
    let [Do::Browse(page)] = &out[..] else {
        panic!("{out:?}")
    };
    let tx = page.split("&tx=").nth(1).unwrap();
    let back =
        format!("aulora://auth/callback?code=abc&server=https%3A%2F%2Fchat.example.org&tx={tx}");

    // Android ended the app. The address is there before the saved visit is.
    let text = serde_json::to_string(saved).unwrap();
    let (mut client, _) = Client::new(Device::default(), chance(), AUTHORITY);
    assert!(client.returned(back, NOW).is_empty());
    let saved: Saved = serde_json::from_str(&text).unwrap();
    let out = client.handle(Event::Recalled(Ok(saved.clone())), NOW);
    let requests = sent(&out);
    let (ticket, path, body) = requests.last().unwrap();
    assert_eq!((*path, &body["code"]), ("/v2/auth/exchange", &json!("abc")));
    let out = client.handle(reply(*ticket, 200, session()), NOW);
    assert_eq!(self::saved(&out).visit, None);
    socket(&out);

    // Nobody waits for one from yesterday.
    let (mut client, _) = Client::new(Device::default(), chance(), AUTHORITY);
    let tomorrow = Now {
        unix: NOW.unix + 86_400_000,
        ..NOW
    };
    // It is only forgotten: no page opens, and no request goes out.
    let out = client.handle(Event::Recalled(Ok(saved)), tomorrow);
    let [Do::Keep { saved, .. }] = &out[..] else {
        panic!("{out:?}")
    };
    assert_eq!(*saved, Saved::default());
    assert_eq!(view(&mut client).shape.fields, [Kind::Address]);
}

#[test]
fn a_session_that_the_server_ended_leaves_nothing_here() {
    let reason = Some(SessionOver::Ended);
    // While the app is open, and when it comes back.
    for connected in [true, false] {
        let (mut client, out) = one_account();
        let socket = socket(&out);
        let out = if connected {
            frame(&mut client, socket, welcome());
            frame(&mut client, socket, Server::SignInRequired { reason })
        } else {
            client.handle(Event::Unauthorized { socket, reason }, NOW)
        };
        assert!(saved(&out).accounts.is_empty());
        assert_eq!(view(&mut client).shape.fields, [Kind::Address]);
        assert_eq!(
            status(&mut client),
            "You were signed out of chat.example.org."
        );
    }
}

#[test]
fn signing_out_forgets_the_account_even_if_the_server_is_away() {
    let (mut client, out) = one_account();
    let number = client.accounts.all()[0].number;
    let socket = socket(&out);
    assert!(client.has(number));
    let mut out = client.act(&Action::SignOut(number), &Typed::default(), NOW);
    assert!(saved(&out).accounts.is_empty());
    // The app can end now, and then the next start signs them in again. So nobody may think that
    // they have left.
    assert!(client.has(number) && client.accounts.all()[0].is_leaving());
    let closes = |out: &[Do]| {
        let mut all = out.iter();
        all.any(|one| matches!(one, Do::Close { socket: closed } if *closed == socket))
    };
    // But nothing is sent for them from here on.
    assert!(closes(&out));
    forgets(&mut client, &mut out, NOW);
    assert!(!client.has(number));
    let (ticket, _) = only(&out, "/v2/auth/sign-out");
    assert_eq!(status(&mut client), "");
    client.handle(silence(ticket), NOW);
    assert_eq!(status(&mut client), UNTOLD);
    // Whatever that socket still says finds nobody.
    assert!(frame(&mut client, socket, welcome()).is_empty());
}

#[test]
fn a_refused_certificate_is_explained_on_a_live_connection_too() {
    let (mut client, out) = one_account();
    let old = socket(&out);
    let refused = Some(Refusal::Expired);
    let closed = Event::Closed {
        socket: old,
        refused,
    };
    let out = client.handle(closed, NOW);
    assert_eq!(status(&mut client), Refusal::Expired.message());
    let [Do::Wake { timer, after }] = out[..] else {
        panic!("{out:?}")
    };
    let out = client.handle(Event::Woke(timer), later(after));
    let new = socket(&out);
    assert_ne!(old, new);
    frame(&mut client, new, welcome());
    assert_eq!(status(&mut client), "Loading…");
}

#[test]
fn a_question_that_a_busy_server_left_open_is_asked_again() {
    let (mut client, out) = one_account();
    let socket = socket(&out);
    frame(&mut client, socket, welcome());
    let directs = [direct("d1", &["mira", "theo"])];
    let out = frame(
        &mut client,
        socket,
        snapshot("user:mira", user(true, &directs, false)),
    );
    let (first, _) = only(&out, "/v2/query/people.by_id");
    let out = client.handle(silence(first), NOW);
    let [Do::Wake { timer, after }] = out[..] else {
        panic!("{out:?}")
    };
    let out = client.handle(Event::Woke(timer), later(after));
    let (second, _) = only(&out, "/v2/query/people.by_id");
    assert_ne!(first, second);
    client.handle(reply(second, 200, json!([])), NOW);
    assert_eq!(titles(&mut client), ["Conversations", "Former member"]);
}

#[test]
fn someone_outside_joins_with_a_link_that_they_paste() {
    let (mut client, out) = one_account();
    let socket = socket(&out);
    frame(&mut client, socket, welcome());
    let out = frame(
        &mut client,
        socket,
        snapshot("user:mira", user(false, &[], false)),
    );
    let (ticket, _) = only(&out, "/v2/query/access.joining");
    let joining = json!({"workspace": "Ridgeline", "member": false, "inviteOnly": true,
        "banned": false, "allowlisted": false, "emailVerified": true, "emailHint": null});
    client.handle(reply(ticket, 200, joining), NOW);
    let shape = view(&mut client).shape;
    assert_eq!(shape.title, "Join Ridgeline");
    assert_eq!(shape.fields, [Kind::Invite]);
    // There is no way in without an invite.
    assert!(shape.buttons.iter().all(|b| b.action != Action::Join));
    assert!(go(&mut client, &[]).is_empty());
    assert_eq!(status(&mut client), "Enter the invite as you got it.");

    let link = "https://chat.example.org/invite/abcd-efgh";
    let out = go(&mut client, &[(Kind::Invite, link)]);
    let [Do::Frame { text, .. }, ..] = &out[..] else {
        panic!("{out:?}")
    };
    let call: Value = serde_json::from_str(text).unwrap();
    assert_eq!(call["name"], "access.redeem_invite");
    assert_eq!(call["args"], json!({"code": "ABCDEFGH"}));
    assert!(view(&mut client).busy);
    let failed = Server::Failed {
        op: Id::new(call["op"].as_str().unwrap()).unwrap(),
        error: Failure {
            code: Code::NotFound,
            message: "There's no invite with that code.".into(),
            retry_after_ms: None,
        },
    };
    frame(&mut client, socket, failed);
    assert_eq!(status(&mut client), "There's no invite with that code.");
    assert!(!view(&mut client).busy);

    // Once it works, the lists come by themselves.
    let access = access(&[channel("general", "text", 0)], false);
    let member = Server::Event {
        stream: "user:mira".into(),
        seq: 2,
        kind: "access".into(),
        data: Some(access),
    };
    frame(&mut client, socket, member);
    assert_eq!(titles(&mut client), ["Channels", "general"]);
}

#[test]
fn a_damaged_file_means_signing_in_again() {
    let (mut client, out) = started(Err(Unopened::Lost));
    assert!(out.is_empty());
    assert_eq!(status(&mut client), RESET);
}

#[test]
fn a_busy_key_store_takes_nobodys_sign_ins() {
    let (mut client, out) = started(Err(Unopened::Busy));
    assert!(out.is_empty());
    assert_eq!(view(&mut client).shape.text.as_deref(), Some(BUSY));
    let out = client.act(&Action::Retry, &Typed::default(), NOW);
    assert!(matches!(out[..], [Do::Recall]));
    let saved = Saved {
        accounts: vec![kept("mira")],
        visit: None,
    };
    socket(&client.handle(Event::Recalled(Ok(saved)), NOW));

    // Nothing touches the file until someone signs in again.
    let (mut client, _) = started(Err(Unopened::Busy));
    assert!(
        client
            .act(&Action::Continue, &Typed::default(), NOW)
            .is_empty()
    );
    assert_eq!(view(&mut client).shape.fields, [Kind::Address]);
}

#[test]
fn a_sign_in_that_wont_last_is_said() {
    let (mut client, _) = started(Ok(Saved {
        accounts: vec![kept("mira"), kept("theo")],
        visit: None,
    }));
    let number = client.accounts.all()[1].number;
    let out = client.act(&Action::SignOut(number), &Typed::default(), NOW);
    let ticket = out.iter().find_map(|one| match one {
        Do::Keep { ticket, .. } => Some(*ticket),
        _ => None,
    });
    let event = Event::Saved {
        ticket: ticket.expect("something to keep"),
        kept: false,
        gone: Departed::Gone,
    };
    // A phone gives up its whole file then, so that nobody comes back who has left.
    client.handle(event, NOW);
    assert_eq!(status(&mut client), UNSAVED);
}

#[test]
fn a_sign_in_that_is_still_there_is_said_too() {
    let (mut client, _) = started(Ok(Saved {
        accounts: vec![kept("mira"), kept("theo")],
        visit: None,
    }));
    let number = client.accounts.all()[1].number;
    let out = client.act(&Action::SignOut(number), &Typed::default(), NOW);
    let ticket = out.iter().find_map(|one| match one {
        Do::Keep { ticket, .. } => Some(*ticket),
        _ => None,
    });
    let event = Event::Saved {
        ticket: ticket.expect("something to keep"),
        kept: true,
        gone: Departed::Noted,
    };
    client.handle(event, NOW);
    assert_eq!(status(&mut client), UNDELETED);
}

#[test]
fn a_phone_that_was_put_away_early_doesnt_look_active() {
    let (mut client, _) = Client::new(Device::default(), chance(), AUTHORITY);
    client.shown(true, NOW);
    client.shown(false, NOW);
    let saved = Saved {
        accounts: vec![kept("mira")],
        visit: None,
    };
    let out = client.handle(Event::Recalled(Ok(saved)), NOW);
    let socket = socket(&out);
    let out = frame(&mut client, socket, welcome());
    let away = r#"{"type":"activity","active":false}"#;
    assert!(
        out.iter()
            .any(|one| matches!(one, Do::Frame { text, .. } if text == away))
    );
}

fn labels(client: &mut Client) -> Vec<String> {
    let shape = view(client).shape;
    shape.buttons.into_iter().map(|b| b.label).collect()
}

fn tap(client: &mut Client, action: Action) -> Vec<Do> {
    acts(client, &action, &Typed::default(), NOW)
}

/// What a tap does on a phone whose key store answers at once if somebody leaves with it.
fn acts(client: &mut Client, action: &Action, typed: &Typed, now: Now) -> Vec<Do> {
    let mut out = client.act(action, typed, now);
    let leaves = |one: &Do| matches!(one, Do::Keep { gone, .. } if !gone.is_empty());
    if out.iter().any(leaves) {
        forgets(client, &mut out, now);
    }
    out
}

/// The phone has deleted the sign-in of whoever leaves with this, and only then they are gone.
fn forgets(client: &mut Client, out: &mut Vec<Do>, now: Now) {
    let ticket = out.iter().find_map(|one| match one {
        Do::Keep { ticket, gone, .. } if !gone.is_empty() => Some(*ticket),
        _ => None,
    });
    let event = Event::Saved {
        ticket: ticket.expect("somebody leaves"),
        kept: true,
        gone: Departed::Gone,
    };
    out.extend(client.handle(event, now));
}

#[test]
fn a_workspace_is_found_again_as_it_was_left() {
    let other = Kept {
        origin: Origin::parse("https://team.example.com").unwrap(),
        ..kept("mira")
    };
    let (mut client, _) = started(Ok(Saved {
        accounts: vec![kept("mira"), other],
        visit: None,
    }));
    let numbers: Vec<u64> = client.accounts.all().iter().map(|a| a.number).collect();
    let [first, second] = numbers[..] else {
        panic!("{numbers:?}")
    };
    // Neither is open yet.
    assert_eq!(view(&mut client).shape.title, "Workspaces");
    tap(&mut client, Action::OpenWorkspace(first));
    assert_eq!(labels(&mut client), ["Search", "Account", "Switch"]);
    tap(&mut client, Action::OpenAccount(first));

    tap(&mut client, Action::Switch);
    tap(&mut client, Action::OpenWorkspace(second));
    assert_eq!(view(&mut client).shape.title, "team.example.com");
    // The first still shows the account.
    tap(&mut client, Action::Switch);
    tap(&mut client, Action::OpenWorkspace(first));
    assert_eq!(view(&mut client).shape.title, "Account");
    // Back closes one after the other, and then leaves the app.
    assert!(client.back());
    assert_eq!(view(&mut client).shape.title, "chat.example.org");
    assert!(client.back());
    assert_eq!(view(&mut client).shape.title, "Workspaces");
    assert!(!client.back());

    // With one workspace there is nowhere to switch to.
    tap(&mut client, Action::OpenWorkspace(second));
    tap(&mut client, Action::SignOut(second));
    assert_eq!(view(&mut client).shape.title, "Workspaces");
    tap(&mut client, Action::OpenWorkspace(first));
    assert_eq!(labels(&mut client), ["Search", "Account"]);
}

#[test]
fn a_list_keeps_its_place_as_long_as_its_account() {
    let (mut client, _) = one_account();
    let number = client.accounts.all()[0].number;
    let shape = view(&mut client).shape;
    let spot = shape.spot.expect("a list");
    assert_eq!(spot, Spot::Channels(number));
    assert_eq!(client.spot(spot), None);
    client.leave_spot(spot, Some((4, 0.5)));
    assert_eq!(client.spot(spot), Some((4, 0.5)));
    // The account begins at the top each time that someone opens them.
    client.leave_spot(Spot::Account(number), Some((9, 0.)));
    tap(&mut client, Action::OpenAccount(number));
    assert_eq!(client.spot(Spot::Account(number)), None);

    tap(&mut client, Action::SignOut(number));
    // The list closes last, and must not bring it back.
    client.leave_spot(spot, Some((4, 0.5)));
    assert_eq!(client.spot(spot), None);
}

#[test]
fn signing_out_asks_first() {
    let (mut client, _) = one_account();
    let number = client.accounts.all()[0].number;
    tap(&mut client, Action::OpenAccount(number));
    let press = |client: &mut Client, label: &str| {
        let buttons = view(client).shape.buttons;
        let button = buttons.into_iter().find(|button| button.label == label);
        let button = button.unwrap();
        tap(client, button.action);
        button.is_danger
    };
    press(&mut client, "Sign out");
    assert!(view(&mut client).shape.title.starts_with("Sign out of"));
    // Nobody should find that question later.
    let place = serde_json::to_string(&client.place()).unwrap();
    assert!(!place.contains("Ask"), "{place}");
    press(&mut client, "Cancel");
    assert_eq!(view(&mut client).shape.title, "Account");
    assert!(client.has(number));
    press(&mut client, "Sign out");
    assert!(press(&mut client, "Sign out"));
    assert!(!client.has(number));
}

#[test]
fn one_out_of_several_is_chosen_and_the_list_closes() {
    let (mut client, _) = one_account();
    let number = client.accounts.all()[0].number;
    let pick = Pick {
        title: "Show first".into(),
        text: Some("For this workspace.".into()),
        options: vec![
            Choice::new("Search", false, Action::OpenSearch(number)),
            Choice::new("Licences", true, Action::OpenLicences(number)),
        ],
    };
    let open = Action::Pick(number, Box::new(pick));
    tap(&mut client, open.clone());
    let list = view(&mut client);
    let signs = list.rows.iter().map(|row| (row.check, row.sign));
    let signs: Vec<_> = signs.collect();
    assert_eq!(
        signs,
        [
            (None, Sign::Tick),
            (Some(false), Sign::One),
            (Some(true), Sign::One)
        ]
    );
    tap(&mut client, list.rows[2].tap.clone().unwrap().0);
    assert_eq!(view(&mut client).shape.title, "Licences");
    // A second tap comes too late, and one that names nothing does nothing.
    tap(&mut client, Action::Chosen(0));
    assert_eq!(view(&mut client).shape.title, "Licences");
    assert!(client.back());
    tap(&mut client, open);
    tap(&mut client, Action::Chosen(7));
    assert_eq!(view(&mut client).shape.title, "Show first");
}

#[test]
fn the_licences_are_under_the_account() {
    let (mut client, _) = one_account();
    let number = client.accounts.all()[0].number;
    tap(&mut client, Action::OpenAccount(number));
    let rows = view(&mut client).rows;
    let row = rows.into_iter().find(|row| row.title == "Licences");
    tap(&mut client, row.unwrap().tap.unwrap().0);
    let list = view(&mut client);
    assert_eq!(list.shape.title, "Licences");
    let ring = list.rows.iter().find(|row| row.title == "ring").unwrap();
    tap(&mut client, ring.tap.clone().unwrap().0);
    let page = view(&mut client);
    assert_eq!(page.shape.title, "ring");
    assert!(
        page.rows
            .iter()
            .any(|row| row.detail.contains("Permission"))
    );
    // They are only here while someone reads them.
    assert!(client.licences.is_some());
    for _ in 0..2 {
        tap(&mut client, Action::Back);
    }
    assert_eq!(view(&mut client).shape.title, "Account");
    assert!(client.licences.is_none());
}

/// The titles of a workspace's screens, from the bottom up.
fn stack(client: &mut Client) -> Vec<String> {
    let (_, screens) = client.open().expect("screens").stack.expect("a workspace");
    screens.into_iter().map(|view| view.shape.title).collect()
}

#[test]
fn the_screens_below_are_there_for_a_swipe() {
    let (mut client, _) = one_account();
    let number = client.accounts.all()[0].number;
    tap(&mut client, Action::OpenAccount(number));
    let open = account::Act::Open(account::Pane::Devices);
    tap(&mut client, Action::Own(number, open));
    assert_eq!(
        stack(&mut client),
        ["chat.example.org", "Account", "Devices"]
    );
    // One that was let go halfway, and one that wasn't.
    client.settle(number, 3, NOW);
    assert_eq!(stack(&mut client).len(), 3);
    client.settle(number, 2, NOW);
    assert_eq!(view(&mut client).shape.title, "Account");
    // What was closed isn't what the next tap means.
    assert!(go(&mut client, &[]).is_empty());
    client.settle(number, 1, NOW);
    assert_eq!(stack(&mut client), ["chat.example.org"]);

    // Adding a workspace covers it, and leaves it as it was.
    tap(&mut client, Action::OpenAccount(number));
    tap(&mut client, Action::AddWorkspace);
    let open = client.open().unwrap();
    assert_eq!(open.cover.unwrap().shape.fields, [Kind::Address]);
    assert_eq!(stack(&mut client).len(), 2);
    assert!(client.back());
    assert_eq!(view(&mut client).shape.title, "Account");
}

#[test]
fn a_notice_is_only_where_someone_looks() {
    let (mut client, _) = started(Ok(Saved {
        accounts: vec![kept("mira"), kept("theo")],
        visit: None,
    }));
    let numbers: Vec<u64> = client.accounts.all().iter().map(|a| a.number).collect();
    tap(&mut client, Action::OpenWorkspace(numbers[0]));
    client.tell("Look.");
    let open = client.open().unwrap();
    assert_eq!(open.workspaces.status, None);
    assert_eq!(open.stack.unwrap().1[0].status.as_deref(), Some("Look."));
    tap(&mut client, Action::Switch);
    client.tell("Look.");
    assert_eq!(status(&mut client), "Look.");
}

#[test]
fn what_waits_is_on_the_channel_and_on_its_workspace() {
    let (mut client, out) = one_account();
    let socket = socket(&out);
    frame(&mut client, socket, welcome());
    frame(
        &mut client,
        socket,
        snapshot("user:mira", user(true, &[], false)),
    );
    let channels = ["c1", "c2"].map(|name| {
        let mut channel = channel(name, "text", 0);
        // To see it and to read what was there before.
        let may = Permissions::of(&[Permission::ViewChannel, Permission::ReadHistory]);
        channel["permissions"] = json!(may);
        channel
    });
    let lists = snapshot("workspace", workspace(&[], &channels));
    let (ticket, _) = only(&frame(&mut client, socket, lists), "/v2/query/chat.unread");
    let count = |channel: &str, unread: u32, mentions: u32| {
        json!({"channel": channel, "read": 0, "unread": unread, "mentions": mentions,
            "massMentions": 0, "threads": 0, "lastAt": null, "lastAuthor": null, "cursor": 1})
    };
    let counts = json!([count("c1", 120, 2), count("c2", 1, 0)]);
    client.handle(reply(ticket, 200, counts), NOW);
    let rows = rows(&mut client);
    let badge = |at: usize| rows[at].badge.clone().and_then(|badge| badge.count);
    assert_eq!((badge(1), badge(2)), (Some("2".into()), None));
    assert_eq!(rows[1].spoken(), "c1, 2 mentions, 99+ unread messages");
    assert_eq!(rows[2].spoken(), "c2, 1 unread message");
    tap(&mut client, Action::Switch);
    let rows = view(&mut client).rows;
    assert_eq!(rows[0].spoken(), "Ridgeline, 2 for you, chat.example.org");
}

#[test]
fn the_next_run_opens_what_was_open() {
    let two = || {
        let other = Kept {
            origin: Origin::parse("https://team.example.com").unwrap(),
            ..kept("mira")
        };
        vec![other, kept("mira")]
    };
    let run = |accounts: Vec<Kept>, place: Option<Place>| {
        let (mut client, _) = Client::new(Device::default(), chance(), AUTHORITY);
        client.resume(place.unwrap_or_default());
        // Nothing may replace what the last run left before the accounts are here.
        assert_eq!(client.place(), None);
        let saved = Saved {
            accounts,
            visit: None,
        };
        let out = client.handle(Event::Recalled(Ok(saved)), NOW);
        (client, out)
    };
    let (mut client, _) = run(two(), None);
    assert_eq!(view(&mut client).shape.title, "Workspaces");
    let second = client.accounts.all()[1].number;
    tap(&mut client, Action::OpenAccount(second));
    let open = account::Act::Open(account::Pane::Password);
    tap(&mut client, Action::Own(second, open));
    let place = client.place();
    let text = serde_json::to_string(&place).unwrap();
    let read: Option<Place> = serde_json::from_str(&text).unwrap();
    assert_eq!(read, place);

    // Nobody finds a form that they had half filled in.
    let (mut client, _) = run(two(), read);
    assert_eq!(stack(&mut client), ["chat.example.org", "Account"]);
    // An account that is gone takes its place along.
    let (mut client, _) = run(two()[..1].to_vec(), place);
    assert_eq!(stack(&mut client), ["team.example.com"]);
}

#[test]
fn a_page_that_ended_the_app_is_not_opened_again() {
    use crate::reopening::{CLOSED, Note, SETTLED};
    let name = format!("aulora-reopening-{}", std::process::id());
    let path = std::env::temp_dir().join(name);
    let _ = std::fs::remove_file(&path);
    let run_at = |path: &std::path::Path, place: Option<Place>| {
        let (mut client, _) = Client::new(Device::default(), chance(), AUTHORITY);
        let mut note = Note::begin(path.to_owned(), place, &mut client);
        note.try_now(&mut client);
        client.shown(true, NOW);
        let saved = Saved {
            accounts: vec![kept("mira")],
            visit: None,
        };
        client.handle(Event::Recalled(Ok(saved)), NOW);
        (client, note)
    };
    let run = |place: &Option<Place>| run_at(&path, place.clone());
    let (list, page) = (["chat.example.org"], ["chat.example.org", "Account"]);

    let (mut client, mut note) = run(&None);
    note.follow(&client);
    assert!(!path.exists(), "nothing was to be opened");
    let own = client.accounts.all()[0].number;
    tap(&mut client, Action::OpenAccount(own));
    let place = client.place();

    // The app ends right after it has opened the page again.
    let (mut client, mut note) = run(&place);
    assert_eq!(stack(&mut client), page);
    client.tick(later(SETTLED - 1));
    note.follow(&client);
    assert!(path.exists());
    let (mut client, mut note) = run(&place);
    assert_eq!(stack(&mut client), list);
    assert_eq!(status(&mut client), CLOSED);
    note.follow(&client);
    assert!(!path.exists());
    assert_ne!(
        client.place(),
        place,
        "the start after that would try again"
    );
    // Anyone can still open it.
    tap(&mut client, Action::OpenAccount(own));
    assert_eq!(stack(&mut client), page);

    // It was there for long enough.
    let (mut client, mut note) = run(&place);
    assert!(client.wake().is_some_and(|at| at <= SETTLED));
    client.tick(later(SETTLED));
    note.follow(&client);
    assert!(!path.exists());
    // Someone left the app.
    let (mut client, mut note) = run(&place);
    client.shown(false, NOW);
    note.follow(&client);
    assert!(!path.exists());
    // Someone went back to the list, and it can end there without taking anything along.
    let (mut client, mut note) = run(&place);
    tap(&mut client, Action::Back);
    note.follow(&client);
    assert!(!path.exists());

    // Someone left it before the accounts were there.
    let (mut client, _) = Client::new(Device::default(), chance(), AUTHORITY);
    let mut note = Note::begin(path.clone(), place.clone(), &mut client);
    note.try_now(&mut client);
    client.shown(true, NOW);
    note.follow(&client);
    assert!(path.exists());
    client.shown(false, NOW);
    note.follow(&client);
    assert!(!path.exists());

    // Without a note nobody could tell next time, so nothing is tried. This folder is a file.
    std::fs::write(&path, b"").unwrap();
    let (mut client, _) = run_at(&path.join("note"), place);
    assert_eq!(stack(&mut client), list);
    std::fs::remove_file(&path).unwrap();
}

/// iOS starts it for a push that shows nothing, and ends it again without a word.
#[test]
fn a_start_that_nobody_sees_says_nothing_about_the_open_pages() {
    use crate::reopening::{CLOSED, Note};
    let name = format!("aulora-unseen-{}", std::process::id());
    let path = std::env::temp_dir().join(name);
    let _ = std::fs::remove_file(&path);
    let unseen = |place: &Option<Place>| {
        let (mut client, _) = Client::new(Device::default(), chance(), AUTHORITY);
        let mut note = Note::begin(path.clone(), place.clone(), &mut client);
        let saved = Saved {
            accounts: vec![kept("mira")],
            visit: None,
        };
        client.handle(Event::Recalled(Ok(saved)), NOW);
        note.follow(&client);
        (client, note)
    };
    let (list, page) = (["chat.example.org"], ["chat.example.org", "Account"]);
    let (mut client, _) = unseen(&None);
    let own = client.accounts.all()[0].number;
    tap(&mut client, Action::OpenAccount(own));
    let place = client.place();

    let (client, _) = unseen(&place);
    assert!(!path.exists(), "nobody saw it");
    assert_eq!(client.place(), place);
    // The next one goes on until somebody opens the app, and shows the page then.
    let (mut client, mut note) = unseen(&place);
    note.try_now(&mut client);
    assert!(path.exists());
    client.shown(true, NOW);
    note.follow(&client);
    assert!(path.exists());
    assert_eq!(stack(&mut client), page);

    // That page has ended the app. A start for a push leaves this as it is.
    let (client, _) = unseen(&place);
    assert!(path.exists());
    assert_eq!(client.place(), place);
    let (mut client, mut note) = unseen(&place);
    note.try_now(&mut client);
    client.shown(true, NOW);
    assert_eq!(stack(&mut client), list);
    assert_eq!(status(&mut client), CLOSED);
    note.follow(&client);
    assert!(!path.exists());
}

mod chat;
