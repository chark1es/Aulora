use crate::{
    account::forgot,
    support::{Fixture, ORIGIN, Socket},
    world::{Answer, DAY, MINUTE, OWNER, PASSWORD, World, pair},
};
use aulora_api::{
    Client, Id, SYNC, Server, SessionOver,
    access::UpdateWorkspace,
    identity::{Confirm, DeleteAccount, RevokeOthers, RevokeSession, Sessions, path},
};
use aulora_backend::{COOKIE, Cleanup, Ctx, Module, Result, SETTLE};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const MIRA: &str = "mira@example.com";

fn password() -> Value {
    json!({"email": OWNER, "password": PASSWORD})
}

#[tokio::test(flavor = "multi_thread")]
async fn a_browser_gets_a_cookie_that_only_our_pages_can_use() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let answer = world
        .post_from_browser(path::SIGN_IN, password())
        .await
        .ok();
    assert_eq!(answer.body["type"], "session");
    assert!(answer.body.get("token").is_none());
    let cookie = answer.cookie.unwrap();
    for part in [
        "__Host-aulora=",
        "Path=/",
        "Secure",
        "HttpOnly",
        "SameSite=Lax",
    ] {
        assert!(cookie.contains(part), "{cookie}");
    }
    assert!(!cookie.contains("Domain"));

    let me = format!("{}/identity.me", aulora_api::QUERY);
    let with = |origin: Option<&str>| {
        let mut request = world
            .request(&me, &json!({}))
            .header("cookie", pair(&cookie));
        if let Some(origin) = origin {
            request = request.header("origin", origin);
        }
        world.send(request)
    };
    with(Some(ORIGIN)).await.ok();
    for origin in [None, Some("https://evil.example"), Some("null")] {
        assert_eq!(with(origin).await.status, 401, "{origin:?}");
    }

    // Another site can't sign its visitor in or out.
    let before = world.count("sessions").await;
    let forged = world
        .request(path::SIGN_IN, &password())
        .header("origin", "https://evil.example");
    world.send(forged).await.refused("denied");
    assert_eq!(world.count("sessions").await, before);

    let out = world
        .request(path::SIGN_OUT, &json!({}))
        .header("origin", ORIGIN)
        .header("cookie", pair(&cookie));
    assert_eq!(world.send(out).await.ok().cookie, None);
    assert_eq!(with(Some(ORIGIN)).await.status, 401);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_lasts_thirty_days_from_its_last_use() {
    let Some((world, token)) = World::new(&[]).await else {
        return;
    };
    for _ in 0..3 {
        world.server.advance(29 * DAY);
        assert!(world.works(&token).await);
    }
    world.server.advance(30 * DAY - 1);
    assert!(world.works(&token).await);
    world.server.advance(30 * DAY);
    assert!(!world.works(&token).await);
    world.server.close().await;
}

/// Stands for push devices, which belong to a session.
struct Push;
impl Cleanup for Push {
    async fn sessions(ctx: &mut Ctx, _: &Id, sessions: &[Id]) -> Result<()> {
        for session in sessions {
            sqlx::query("DELETE FROM push WHERE session = $1")
                .bind(session.as_str())
                .execute(ctx.db())
                .await?;
        }
        Ok(())
    }
    async fn account(ctx: &mut Ctx, user: &Id) -> Result<()> {
        sqlx::query("INSERT INTO push VALUES ($1)")
            .bind(format!("deleted {user}"))
            .execute(ctx.db())
            .await?;
        Ok(())
    }
}

fn push() -> Module {
    Module::new()
        .migration(90_001, "push", "CREATE TABLE push (session text)")
        .cleanup::<Push>()
}

#[tokio::test(flavor = "multi_thread")]
async fn sessions_are_listed_and_end_with_their_devices() {
    let Some(world) = World::with(&[], vec![push()]).await else {
        return;
    };
    let one = world.claim(crate::world::TOKEN).await.ok().token();
    world.test_mail(&one).await.ok();
    world.server.advance(MINUTE);
    let two = world.sign_in(OWNER, PASSWORD).await.ok().token();
    world.server.advance(MINUTE);
    let three = world.sign_in(OWNER, PASSWORD).await.ok().token();
    let list = async |token: &str| world.query(token, &Sessions {}).await.ok().body;
    let sessions = list(&three).await;
    let sessions = sessions.as_array().unwrap();
    assert_eq!(sessions.len(), 3);
    assert_eq!(sessions[0]["current"], true);
    assert_eq!(
        sessions[0]["device"],
        json!({"name": "Laptop", "platform": "linux"})
    );
    assert!(sessions[0]["seenAt"].as_i64() > sessions[2]["seenAt"].as_i64());
    for session in sessions {
        let id = session["id"].as_str().unwrap();
        let add = format!("INSERT INTO push VALUES ('{id}')");
        world.sql(&add).await.unwrap();
    }

    let id = |value: &Value| Id::new(value["id"].as_str().unwrap()).unwrap();
    // Someone else's session doesn't exist for Mira.
    let mira = world.account(MIRA).await;
    let session = id(&sessions[1]);
    let revoke = RevokeSession { session };
    world.command(&mira, &revoke).await.refused("not_found");
    assert!(world.works(&two).await);
    world.command(&three, &revoke).await.ok();
    assert!(!world.works(&two).await && world.works(&one).await);
    assert_eq!(world.count("push").await, 2);
    world.command(&three, &revoke).await.refused("not_found");
    world.command(&three, &RevokeOthers {}).await.ok();
    assert!(!world.works(&one).await && world.works(&three).await);
    assert!(world.works(&mira).await);
    assert_eq!(world.count("push").await, 1);
    world.post_as(path::SIGN_OUT, &three, json!({})).await.ok();
    assert!(!world.works(&three).await);
    assert_eq!(world.count("push").await, 0);

    // One that nobody used ends by itself, and its device with it.
    let last = world.sign_in(OWNER, PASSWORD).await.ok();
    let add = format!("INSERT INTO push VALUES ('{}')", last.text("session"));
    world.sql(&add).await.unwrap();
    world.server.advance(30 * DAY);
    world.drain().await;
    assert_eq!(world.count("push").await, 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_is_deleted_with_what_is_personal() {
    let Some(world) = World::with(&[], vec![push()]).await else {
        return;
    };
    let owner = world.claim(crate::world::TOKEN).await.ok().token();
    world.test_mail(&owner).await.ok();
    world.take_letters();
    // Mira never joined the workspace.
    let mira = world.account(MIRA).await;
    let app = world.protect(&mira).await;
    let user = world.user(&mira).await;
    let other = world.sign_in(MIRA, PASSWORD).await.ok().text("challenge");
    world.server.advance(10 * MINUTE);
    let delete = DeleteAccount {};
    world
        .command(&mira, &delete)
        .await
        .refused("confirm_required");
    let code = app.code(world.server.now());
    world.confirm(&mira, Confirm::Code(code)).await.ok();
    world.command(&mira, &delete).await.ok();
    assert!(!world.works(&mira).await);
    for (table, left) in [
        ("factors", 0),
        ("logins", 0),
        ("factor_challenges", 0),
        ("accounts", 1),
        ("users", 2),
    ] {
        assert_eq!(world.count(table).await, left, "{table}");
    }
    let hook = format!("SELECT 1 FROM push WHERE session = 'deleted {user}'");
    assert_eq!(world.sql(&hook).await, Ok(1));
    world
        .answer(&other, &app.codes[0])
        .await
        .refused("sign_in_required");
    world.sign_in(MIRA, PASSWORD).await.refused("invalid");
    // The address is free again, for someone else as far as we know.
    let again = world.account(MIRA).await;
    assert_ne!(world.user(&again).await, user);

    // The last owner has to stay, and nothing has changed.
    world
        .confirm(&owner, Confirm::Password(PASSWORD.into()))
        .await
        .ok();
    world.command(&owner, &delete).await.refused("conflict");
    assert!(world.works(&owner).await);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_proof_is_fresh_for_ten_minutes() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let mira = world.account(MIRA).await;
    let enroll = || world.post_as(path::FACTOR_ENROLL, &mira, json!({}));
    world.server.advance(10 * MINUTE - 1);
    enroll().await.ok();
    world.server.advance(1);
    enroll().await.refused("confirm_required");
    let confirm = |proof| world.confirm(&mira, proof);
    confirm(Confirm::Password("wrong".into()))
        .await
        .refused("invalid");
    confirm(Confirm::Code("123456".into()))
        .await
        .refused("conflict");
    enroll().await.refused("confirm_required");
    confirm(Confirm::Password(PASSWORD.into())).await.ok();
    enroll().await.ok();
    // Guesses are limited, also for someone who found an open laptop.
    let mut statuses = vec![];
    for _ in 0..12 {
        statuses.push(confirm(Confirm::Password("wrong".into())).await.status);
    }
    assert!(statuses.contains(&429));
    world.server.close().await;
}

/// What a browser does with our cookie: the answer that arrives last decides.
/// A cookie is gone when its time is over.
#[derive(Default)]
struct Browser {
    cookie: String,
    /// The end of the cookie's life in seconds, counted from its arrival.
    life: i64,
}

impl Browser {
    fn receive(&mut self, answer: &Answer) {
        if let Some(cookie) = &answer.cookie {
            self.cookie = pair(cookie).to_owned();
            let mut parts = cookie.split("; ");
            let life = parts.find_map(|part| part.strip_prefix("Max-Age="));
            self.life = life.unwrap().parse().unwrap();
        }
    }
    async fn sign_in(&mut self, world: &World, email: &str) {
        let wire = json!({"email": email, "password": PASSWORD});
        let answer = world.post_with(path::SIGN_IN, &self.cookie, wire).await;
        self.receive(&answer.ok());
    }
    async fn command<C: aulora_api::Command>(&self, world: &World, command: &C) -> Answer {
        let op = format!("browser-{}", rand::random::<u64>());
        let call = crate::support::call(&op, world.server.now(), command);
        world
            .post_with(aulora_api::COMMAND, &self.cookie, json!(call))
            .await
    }
    async fn email(&self, world: &World) -> Value {
        let me = format!("{}/identity.me", aulora_api::QUERY);
        let answer = world.post_with(&me, &self.cookie, json!({})).await;
        answer.body["email"].clone()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_alone_ends_a_session_in_a_browser() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let (mut daily, mut forgotten) = (Browser::default(), Browser::default());
    daily.sign_in(&world, OWNER).await;
    forgotten.sign_in(&world, OWNER).await;
    assert_eq!(daily.life, 400 * 24 * 60 * 60);
    for day in 1..=60 {
        world.server.advance(DAY);
        // The browser still sends it.
        assert!(day * DAY / 1000 < daily.life);
        assert_eq!(daily.email(&world).await, OWNER, "day {day}");
    }
    // This one would still be sent as well, and opens nothing.
    assert_eq!(forgotten.email(&world).await, Value::Null);
    world.server.advance(30 * DAY - 1);
    assert_eq!(daily.email(&world).await, OWNER);
    world.server.advance(30 * DAY);
    assert_eq!(daily.email(&world).await, Value::Null);
    // The next sign-in brings a new cookie with its whole life.
    let ended = daily.cookie.clone();
    daily.life = 0;
    daily.sign_in(&world, OWNER).await;
    assert_ne!(daily.cookie, ended);
    assert_eq!(daily.life, 400 * 24 * 60 * 60);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_late_answer_leaves_the_next_person_signed_in() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    world.account(MIRA).await;
    let mut browser = Browser::default();
    browser.sign_in(&world, OWNER).await;
    let theirs = browser.cookie.clone();
    let out = world
        .post_with(path::SIGN_OUT, &theirs, json!({}))
        .await
        .ok();
    // Mira is faster than that answer.
    browser.sign_in(&world, MIRA).await;
    browser.receive(&out);
    assert_ne!(browser.cookie, theirs);
    assert_eq!(browser.email(&world).await, MIRA);

    // Nothing else that ends a session, or finds it ended, touches the cookie.
    let session = async |browser: &Browser| {
        let sessions = format!("{}/identity.sessions", aulora_api::QUERY);
        let list = world.post_with(&sessions, &browser.cookie, json!({})).await;
        let list = list.ok().body;
        let mut list = list.as_array().unwrap().iter();
        let own = list.find(|session| session["current"] == true).unwrap();
        Id::new(own["id"].as_str().unwrap()).unwrap()
    };
    let changed = json!({"current": PASSWORD, "password": "Synthetic-pass-2"});
    let own = RevokeSession {
        session: session(&browser).await,
    };
    let started = Instant::now();
    for (answer, status) in [
        (browser.command(&world, &RevokeOthers {}).await, 200),
        (
            world
                .post_with(path::PASSWORD, &browser.cookie, changed)
                .await,
            200,
        ),
        (browser.command(&world, &own).await, 200),
        (browser.command(&world, &RevokeOthers {}).await, 401),
        (
            world
                .post_with(path::SIGN_OUT, &browser.cookie, json!({}))
                .await,
            401,
        ),
    ] {
        assert_eq!((answer.status, &answer.cookie), (status, &None));
    }
    // The three that others rely on have waited.
    assert!(started.elapsed() >= 3 * SETTLE);

    // An ended account and an expired session don't touch it either.
    let mut browser = Browser::default();
    let wire = json!({"email": MIRA, "password": "Synthetic-pass-2"});
    browser.receive(&world.post_from_browser(path::SIGN_IN, wire).await.ok());
    let deleted = browser.command(&world, &DeleteAccount {}).await.ok();
    assert_eq!(deleted.cookie, None);
    browser.sign_in(&world, OWNER).await;
    world.server.advance(30 * DAY);
    let expired = browser.command(&world, &RevokeOthers {}).await;
    assert_eq!((expired.status, expired.cookie), (401, None));
    world.server.close().await;
}

/// Whoever finds the cookie of an ended session learns nothing from it, not
/// even that there was one.
#[tokio::test(flavor = "multi_thread")]
async fn a_leftover_cookie_is_like_none() {
    let Some((world, _)) = World::new(&[]).await else {
        return;
    };
    let mut browser = Browser::default();
    browser.sign_in(&world, OWNER).await;
    let left = browser.cookie.clone();
    world.post_with(path::SIGN_OUT, &left, json!({})).await.ok();
    let unknown = format!("{COOKIE}=never-given-out");
    let query = |name: &str| format!("{}/{name}", aulora_api::QUERY);
    let posts = [
        (query("identity.me"), json!({})),
        (query("identity.sessions"), json!({})),
        (query("access.joining"), json!({})),
        (query("access.inspect_invite"), json!({"code": "x"})),
        (aulora_api::COMMAND.to_owned(), json!({"malformed": true})),
        (path::SIGN_OUT.to_owned(), json!({})),
        (path::VERIFY_OWN.to_owned(), json!({})),
        (
            path::SIGN_IN.to_owned(),
            json!({"email": OWNER, "password": "wrong"}),
        ),
        (
            path::CLAIM.to_owned(),
            json!({"token": "x", "workspace": "x", "email": OWNER, "password": "x", "name": "x"}),
        ),
        (
            path::FACTOR.to_owned(),
            json!({"challenge": "x", "code": "x"}),
        ),
        (
            path::EXCHANGE.to_owned(),
            json!({"code": "x", "verifier": "x"}),
        ),
    ];
    for (route, body) in &posts {
        let request = || world.request(route, body).header("origin", ORIGIN);
        let none = world.send(request()).await;
        assert!(none.status >= 400, "{route}");
        for cookie in [&left, &unknown] {
            let with = world.send(request().header("cookie", cookie)).await;
            assert_eq!(
                (with.status, &with.body, &with.cookie),
                (none.status, &none.body, &none.cookie),
                "{route}"
            );
        }
    }
    // The last is the socket, which refuses before anything else.
    for (route, status) in [(path::SETUP, 200), (path::METHODS, 200), (SYNC, 401)] {
        let url = format!("http://{}{route}", world.server.address);
        let request = || world.http.get(&url).header("origin", ORIGIN);
        let none = world.send(request()).await;
        assert_eq!(none.status, status, "{route}");
        for cookie in [&left, &unknown] {
            let with = world.send(request().header("cookie", cookie)).await;
            assert_eq!((with.status, &with.body), (none.status, &none.body));
        }
    }
    browser.sign_in(&world, OWNER).await;
    assert_ne!(browser.cookie, left);
    assert_eq!(browser.email(&world).await, OWNER);
    world.server.close().await;
}

fn over(reason: SessionOver) -> Server {
    let reason = Some(reason);
    Server::SignInRequired { reason }
}

/// What a device hears if it asks with this token, which has to be over.
async fn told(world: &World, token: &str) -> Option<SessionOver> {
    let answer = world.query(token, &Sessions {}).await;
    assert_eq!(answer.status, 401);
    answer.refused("sign_in_required");
    // Nothing about anybody or anything else.
    let known = ["code", "message", "reason"];
    let mut fields = answer.body.as_object().unwrap().keys();
    assert!(
        fields.all(|name| known.contains(&name.as_str())),
        "{answer:?}"
    );
    assert_eq!(answer.body["message"], "Sign in again to continue.");
    SessionOver::of(&answer.body)
}

/// A device that is signed in, with an open socket.
struct Phone {
    token: String,
    session: Id,
    socket: Socket,
}

impl Phone {
    async fn of(world: &World, email: &str) -> Self {
        let answer = world.sign_in(email, PASSWORD).await.ok();
        let token = answer.token();
        Self {
            session: Id::new(answer.text("session")).unwrap(),
            socket: world.server.connect(&token).await,
            token,
        }
    }

    /// What it hears, which has to be the same on its socket and over HTTP.
    async fn hears(&mut self, world: &World) -> Option<SessionOver> {
        let last = loop {
            match self.socket.next().await {
                Some(Server::SignInRequired { reason }) => break reason,
                Some(_) => {}
                None => panic!("the socket closed without a word"),
            }
        };
        assert_eq!(self.socket.next().await, None);
        assert_eq!(told(world, &self.token).await, last);
        last
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_learns_why_its_session_is_over() {
    use SessionOver::{Ended, PasswordChanged};
    let Some((world, laptop)) = World::new(&[]).await else {
        return;
    };
    world.drain().await;
    world.take_letters();
    // Signed out from elsewhere, by itself, and with all others.
    let mut phone = Phone::of(&world, OWNER).await;
    let revoke = RevokeSession {
        session: phone.session.clone(),
    };
    world.command(&laptop, &revoke).await.ok();
    assert_eq!(phone.hears(&world).await, Some(Ended));
    let mut phone = Phone::of(&world, OWNER).await;
    let out = world.post_as(path::SIGN_OUT, &phone.token, json!({}));
    out.await.ok();
    assert_eq!(phone.hears(&world).await, Some(Ended));
    let mut phone = Phone::of(&world, OWNER).await;
    world.command(&laptop, &RevokeOthers {}).await.ok();
    assert_eq!(phone.hears(&world).await, Some(Ended));

    // By a password that was changed, and one that was reset. Then the laptop hears it too.
    let mut phone = Phone::of(&world, OWNER).await;
    let change = json!({"current": PASSWORD, "password": "Second-pass-2"});
    world.post_as(path::PASSWORD, &laptop, change).await.ok();
    assert_eq!(phone.hears(&world).await, Some(PasswordChanged));
    world.letter(OWNER).await;
    let mut socket = world.server.connect(&laptop).await;
    let link = forgot(&world, OWNER).await;
    let reset = json!({"token": link, "password": PASSWORD});
    world.post(path::RESET_FINISH, reset).await.ok();
    assert_eq!(socket.next().await, Some(over(PasswordChanged)));
    assert_eq!(told(&world, &laptop).await, Some(PasswordChanged));

    // With the whole account, also for a device that was signed out before.
    let mira = world.account(MIRA).await;
    let mut phone = Phone::of(&world, MIRA).await;
    world.command(&mira, &DeleteAccount {}).await.ok();
    assert_eq!(phone.hears(&world).await, Some(Ended));
    assert_eq!(told(&world, &mira).await, Some(Ended));

    // Whoever loses their place after that has nothing to come back to, and an old reason
    // doesn't hide it.
    world.sql("DELETE FROM members").await.unwrap();
    assert_eq!(told(&world, &laptop).await, Some(Ended));

    // Nobody knows a token that somebody made up, and it tells them nothing.
    assert_eq!(told(&world, "made-up").await, None);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reason_stays_for_a_season_after_a_session_ran_out() {
    use SessionOver::{Ended, RanOut};
    let Some((world, laptop)) = World::new(&[]).await else {
        return;
    };
    let mut phone = Phone::of(&world, OWNER).await;
    let lost = world.sign_in(OWNER, PASSWORD).await.ok();
    let revoke = RevokeSession {
        session: Id::new(lost.text("session")).unwrap(),
    };
    world.command(&laptop, &revoke).await.ok();
    let lost = lost.token();
    let left = "SELECT 1 FROM sessions WHERE revoked_at IS NOT NULL AND (device IS NOT NULL
        OR platform IS NOT NULL)";
    assert_eq!(world.sql(left).await, Ok(0), "it says which device it was");

    // Nobody tells a socket that time has passed. The next request finds out.
    world.server.advance(30 * DAY);
    phone.socket.subscribe("workspace", None).await;
    assert_eq!(phone.hears(&world).await, Some(RanOut));
    world.drain().await;
    assert_eq!(told(&world, &phone.token).await, Some(RanOut));
    assert_eq!(told(&world, &lost).await, Some(Ended));

    world.server.advance(59 * DAY);
    world.drain().await;
    assert_eq!(told(&world, &lost).await, Some(Ended));
    world.server.advance(DAY);
    world.drain().await;
    // It was signed out a month before the phone.
    assert_eq!(told(&world, &lost).await, None);
    assert_eq!(told(&world, &phone.token).await, Some(RanOut));
    world.server.advance(30 * DAY);
    world.drain().await;
    assert_eq!(told(&world, &phone.token).await, None);
    assert_eq!(world.count("sessions").await, 0);
    world.server.close().await;
}

/// Follows the workspace, from now on.
async fn follow(socket: &mut Socket) {
    socket.subscribe("workspace", None).await;
    while !matches!(socket.next().await, Some(Server::Ready { .. })) {}
}

/// Every frame until the server closes the socket. All of it has to happen
/// before `end`.
async fn rest(socket: &mut Socket, end: Instant) -> Vec<Server> {
    let mut frames = vec![];
    while let Some(frame) = socket.next().await {
        assert!(Instant::now() < end, "{frame:?}");
        frames.push(frame);
    }
    assert!(Instant::now() < end, "the socket stayed open");
    frames
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_answers_at_once_and_ends_every_socket_soon() {
    let Some((world, laptop)) = World::new(&[]).await else {
        return;
    };
    let phone = world.sign_in(OWNER, PASSWORD).await.ok().token();
    let second = world.second().await;
    // Two tabs of the laptop, at two servers, and the phone.
    let mut one = world.server.connect(&laptop).await;
    let mut two = Fixture::connect_to(&second, &laptop).await;
    let mut other = Fixture::connect_to(&second, &phone).await;
    for socket in [&mut one, &mut two, &mut other] {
        follow(socket).await;
    }
    let started = Instant::now();
    world.post_as(path::SIGN_OUT, &laptop, json!({})).await.ok();
    let answered = Instant::now();
    assert!(answered - started < SETTLE);
    assert!(!world.works(&laptop).await);
    let rename = UpdateWorkspace {
        name: Some("Renamed after it".into()),
        description: None,
        icon_seed: None,
        before_name: None,
        before_description: None,
    };
    world.command(&phone, &rename).await.ok();
    let end = answered + Duration::from_secs(2);
    let (one, two) = tokio::join!(rest(&mut one, end), rest(&mut two, end));
    for frames in [one, two] {
        assert_eq!(frames, [over(SessionOver::Ended)]);
    }
    // The change did go out, to whoever may see it.
    let Some(Server::Event { data, .. }) = other.next().await else {
        panic!("the phone missed the change");
    };
    assert_eq!(data.unwrap()["name"], "Renamed after it");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_socket_that_ends_its_own_session_hears_of_that_and_nothing_else() {
    let Some((world, laptop)) = World::new(&[]).await else {
        return;
    };
    let phone = world.sign_in(OWNER, PASSWORD).await.ok().token();
    let list = world.query(&laptop, &Sessions {}).await.ok().body;
    let mut list = list.as_array().unwrap().iter();
    let own = list.find(|session| session["current"] == true).unwrap();
    let revoke = RevokeSession {
        session: Id::new(own["id"].as_str().unwrap()).unwrap(),
    };
    let mut socket = world.server.connect(&laptop).await;
    let mut other = world.server.connect(&phone).await;
    for socket in [&mut socket, &mut other] {
        follow(socket).await;
    }
    let started = Instant::now();
    let call = crate::support::call("own", socket.epoch, &revoke);
    let op = call.op.clone();
    socket.send(&Client::Command(call)).await;
    while world.works(&laptop).await {
        assert!(started.elapsed() < SETTLE);
    }
    let rename = UpdateWorkspace {
        name: Some("Renamed after it".into()),
        description: None,
        icon_seed: None,
        before_name: None,
        before_description: None,
    };
    world.command(&phone, &rename).await.ok();
    while !matches!(other.next().await, Some(Server::Event { .. })) {}
    let output = Value::Null;
    assert_eq!(socket.next().await, Some(Server::Done { op, output }));
    assert!(started.elapsed() >= SETTLE);
    assert_eq!(socket.next().await, Some(over(SessionOver::Ended)));
    assert_eq!(socket.next().await, None);
    world.server.close().await;
}
