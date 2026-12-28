//! A restored copy has the real server's work, addresses and secrets, and must not
//! reach anybody. The same work is planted in two worlds. In one the real server does
//! it, which shows that all of it was due. In the other a copy tries.
use super::{
    github::{Hook, deliver},
    world::{HOOK, HOUR, SETTINGS, World},
};
use aulora_api::{
    calendar::{Calendar, Calendars, Create, Draft, When},
    connections::{Access, Service},
    github::{Repositories, SendComment},
    identity::path as auth,
    licensing::path as licensing,
    notifications::REGISTER_DEVICE,
};
use aulora_backend::{modules, run_next, start};
use serde_json::{Value, json};
use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

const MAIN: &str = "mira@example.com";

/// Notices whoever connects by themselves, past the server's own client, whose
/// requests end at `Net`. Every address that a deployment can set leads here.
struct Wire {
    port: u16,
    touched: Arc<AtomicUsize>,
}

impl Wire {
    async fn new() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let touched = Arc::new(AtomicUsize::new(0));
        let count = touched.clone();
        tokio::spawn(async move {
            while listener.accept().await.is_ok() {
                count.fetch_add(1, Ordering::SeqCst);
            }
        });
        Self { port, touched }
    }
    fn touched(&self) -> usize {
        self.touched.load(Ordering::SeqCst)
    }
}

/// Something of every kind that leaves the server is due.
async fn busy() -> Option<(World, Wire)> {
    let wire = Wire::new().await;
    let (http, https) = (
        format!("http://127.0.0.1:{}", wire.port),
        format!("https://127.0.0.1:{}", wire.port),
    );
    let port = wire.port.to_string();
    let mut settings = SETTINGS.to_vec();
    settings.extend([
        ("LIVEKIT_API_URL", http.as_str()),
        ("LIVEKIT_API_KEY", "synthetic"),
        ("LIVEKIT_API_SECRET", "synthetic"),
        ("S3_ENDPOINT_URL", http.as_str()),
        ("S3_ACCESS_KEY", "fixture"),
        ("S3_SECRET_KEY", "fixture-secret"),
        ("PUSH_RELAY_URL", http.as_str()),
        ("PUSH_RELAY_TOKEN", "synthetic"),
        ("AULORA_LICENSE_SERVER_URL", https.as_str()),
        ("AULORA_DRIVE_ENDPOINT", http.as_str()),
        ("SMTP_HOST", "127.0.0.1"),
        ("SMTP_PORT", port.as_str()),
        ("SMTP_TLS", "none"),
        ("AULORA_EMAIL_FROM", "team@example.com"),
    ]);
    let world = World::with(&settings).await?;
    {
        let mut octo = world.net.octo.lock().unwrap();
        octo.person(1, "mira");
        octo.person(2, "theo");
        octo.repo("octo/app", false, &[1, 2]);
        octo.open("octo/app", 1, false, 2, "An issue");
        octo.open("octo/app", 2, true, 2, "A change");
        let mut google = world.net.google.lock().unwrap();
        google.person("g-mira", MAIN);
        let entry = json!({"summary": "Mira", "timeZone": "UTC", "accessRole": "owner",
            "primary": true});
        google.calendar(MAIN, &["g-mira"], entry);
    }
    let (mira, theo) = (world.member("mira").await, world.member("theo").await);
    let boss = world.member("boss").await;
    world
        .sql("UPDATE members SET owner = true WHERE user_id = 'boss'")
        .await;
    for (person, service, account) in [
        (&mira, Service::Github, "1"),
        (&theo, Service::Github, "2"),
        (&mira, Service::GoogleCalendar, "g-mira"),
        (&mira, Service::GoogleDrive, "g-mira"),
    ] {
        world.connect(person, service, Access::Write, account).await;
    }
    world.drain().await;

    // A comment to post, an event to write, a grant to revoke, and news of a pull
    // request, which GitHub has to be asked about.
    let comment = SendComment {
        repository: "octo/app".into(),
        number: 1,
        body: "Looks good".into(),
    };
    world.command(&mira, &comment).await.ok();
    let calendars: Vec<Calendar> = world.query(&mira, &Calendars {}).await.read();
    let time = |at| When::Time {
        at,
        zone: "UTC".into(),
    };
    let start = world.server.now() + 24 * HOUR;
    let create = Create {
        calendar: calendars[0].id.clone(),
        draft: Draft {
            title: "Review".into(),
            description: String::new(),
            location: String::new(),
            start: time(start),
            end: time(start + HOUR),
        },
    };
    world.command(&mira, &create).await.ok();
    world.disconnect(&theo, Service::Github).await;
    let hook = Hook {
        event: "pull_request",
        delivery: "d-1",
        key: HOOK,
    };
    let news = json!({
        "action": "review_requested", "requested_reviewer": {"id": 1}, "sender": {"id": 2},
        "pull_request": {"user": {"id": 2}, "assignees": []},
    });
    assert_eq!(deliver(&world, &hook, &news).await, 204);
    // A license to check, a password to reset by mail, and a phone to wake.
    let key = json!({"key": format!("AULORA2_{}", "a".repeat(43))});
    world.post(&boss, licensing::KEY, key).await.ok();
    world
        .sql(
            "INSERT INTO accounts (user_id, email, name, created_at)
              VALUES ('mira', 'mira@example.com', 'mira', 1)",
        )
        .await;
    let forgot = json!({"email": MAIN});
    world.post(&mira, auth::RESET, forgot).await.ok();
    let device = json!({"platform": "ios", "target": {"type": "ios", "token": "ab".repeat(32)}});
    world.post(&mira, REGISTER_DEVICE, device).await.ok();
    let now = world.server.now();
    let notice = format!(
        "INSERT INTO notices (id, kind, subject, audience, created_at, expires_at)
         VALUES ('n', 'meeting', 'm', '{{\"people\": [\"mira\"]}}', {}, {})",
        now - HOUR,
        now + HOUR
    );
    world.sql(&notice).await;
    // Someone to put out of a call, and bytes of deleted files that may go now.
    let evicted = format!(
        "INSERT INTO call_evictions (room, identity, at) VALUES ('team_gone_1', 'theo#1', {now})"
    );
    world.sql(&evicted).await;
    world
        .sql(
            "INSERT INTO jobs (id, kind, payload, run_at, created_at)
              VALUES ('room', 'calls.room', '{\"room\": \"team_gone_1\"}', 0, 0)",
        )
        .await;
    world
        .sql(
            "INSERT INTO attachment_objects (key, record, size, state, changed_at)
              VALUES ('a/gone', 'gone:original:0', 5, 'doomed', 1)",
        )
        .await;
    world
        .sql(
            "INSERT INTO file_objects (key, file_id, state, lease_until)
              VALUES ('o/' || repeat('0', 32), '', 'void', 0)",
        )
        .await;
    // What finds this work by itself comes now. The checkup isn't among it.
    world
        .sql(
            "UPDATE jobs SET run_at = 0 WHERE kind IN ('attachments.sweep', 'files.keep',
                'files.drive', 'notifications.sweep', 'calls.sweep', 'github.queue')",
        )
        .await;
    Some((world, wire))
}

/// What the real server asks for when it does that work.
const LEAVES: [&str; 9] = [
    "POST api.github.com/repos/octo/app/issues/1/comments",
    "POST www.googleapis.com/calendar/v3/calendars/mira",
    "DELETE api.github.com/applications/github-client/grant",
    "GET api.github.com/search/issues",
    "POST 127.0.0.1/api/v1/licenses/validate",
    "POST 127.0.0.1/v1/wake",
    "POST 127.0.0.1/twirp/livekit.RoomService/RemoveParticipant",
    "DELETE 127.0.0.1/aulora/a/gone",
    "DELETE 127.0.0.1/aulora/o/00000000",
];

#[tokio::test(flavor = "multi_thread")]
async fn the_real_server_does_all_of_the_planted_work() {
    let Some((world, wire)) = busy().await else {
        return;
    };
    let before = LEAVES.map(|place| world.net.count(place));
    let touched = wire.touched();
    world.drain().await;
    for (place, before) in LEAVES.iter().zip(before) {
        assert!(world.net.count(place) > before, "nobody asked for {place}");
    }
    // Mail has connections of its own, so this is where it shows.
    assert!(wire.touched() > touched, "no letter left");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restored_copy_does_none_of_it() {
    let Some((world, wire)) = busy().await else {
        return;
    };
    let mut settings = world.server.state.settings().clone();
    settings.origin = "https://copy.example".into();
    let pool = world.server.state.pool().clone();
    let (router, copy) = start(pool, settings, modules()).await.unwrap();
    assert!(copy.held().is_some());
    let (asked, touched) = (world.net.lines("").len(), wire.touched());
    // Again and again, as its jobs are tried again and its periodic work comes up.
    for _ in 0..4 {
        while run_next(&copy).await.unwrap() {}
        world.advance(HOUR);
    }
    // Neither does it ask while somebody waits.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let service = router.into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
    let mira = world.session("mira").await;
    let list = json!(Repositories {
        installation: 1,
        page: 1,
    });
    let path = <Repositories as aulora_api::github::Fetch>::PATH;
    let request = world
        .http
        .post(format!("http://{address}{path}"))
        .header("content-type", "application/json")
        .bearer_auth(&mira.token)
        .body(list.to_string());
    let answer = world.send(request).await;
    assert!(answer.status >= 400, "{answer:?}");
    assert_ne!(answer.body, Value::Null);

    let since = world.net.lines("").split_off(asked);
    assert!(since.is_empty(), "the copy asked {since:?}");
    assert_eq!(
        wire.touched(),
        touched,
        "the copy connected past its client"
    );
    // What the real server's bucket has stays known, so nothing there is lost.
    for left in [
        "attachment_objects WHERE key = 'a/gone'",
        "file_objects WHERE state = 'claimed'",
    ] {
        assert_eq!(world.count(left).await, 1, "{left}");
    }
    world.server.close().await;
}
