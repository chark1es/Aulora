//! A bot's code, and how a runner gets it.
use crate::{support::call, world::*};
use aulora_api::{COMMAND, Code, Id, MAX_CLIENT_FRAME, MAX_LARGE_FRAME, bots::*};
use aulora_backend::execute;
use serde_json::{Value, json};

async fn source(server: &crate::support::Fixture, bot: &Id, revision: Option<i64>) -> Source {
    let question = GetSource {
        bot: bot.clone(),
        revision,
    };
    ask(server, "admin", question).await.unwrap()
}

fn paths(source: &Source) -> Vec<&str> {
    source.files.iter().map(|file| file.path.as_str()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn each_change_makes_a_revision_that_stays_as_it_is() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = run(&server, "admin", new_bot("Helper")).await.unwrap();
    let first = source(&server, &bot, None).await;
    assert_eq!(paths(&first), ["main.ts"]);
    assert!(first.files[0].content.contains("!ping"));

    let change = SaveFiles {
        delete: vec!["main.ts".into(), "never.ts".into()],
        ..save(&bot, vec![file("a.ts", "1"), file("b.ts", "2")])
    };
    // Twice at once under one ID is one revision.
    let (admin, _) = server.sign_in("admin").await;
    let once = call("save", server.now(), &change);
    let (one, two) = tokio::join!(
        execute(&server.state, &admin, &once),
        execute(&server.state, &admin, &once)
    );
    assert_eq!((one.unwrap(), two.unwrap()), (json!(2), json!(2)));
    let next = run(&server, "admin", save(&bot, vec![file("a.ts", "3")])).await;
    assert_eq!(next.unwrap(), 3);
    let same = run(&server, "admin", save(&bot, vec![file("a.ts", "3")])).await;
    assert_eq!(same.unwrap(), 3);
    assert_eq!(source(&server, &bot, Some(1)).await, first);
    let second = source(&server, &bot, Some(2)).await;
    assert_eq!(second.files, [file("a.ts", "1"), file("b.ts", "2")]);
    let third = source(&server, &bot, None).await;
    assert_eq!(third.files, [file("a.ts", "3"), file("b.ts", "2")]);

    // Values go in and never come out.
    run(&server, "admin", set(&bot, "KEY", "synthetic-value"))
        .await
        .unwrap();
    let fourth = source(&server, &bot, None).await;
    assert_eq!(fourth.env[0].name, "KEY");
    assert!(fourth.env[0].changed);
    assert!(
        !serde_json::to_string(&fourth)
            .unwrap()
            .contains("synthetic-value")
    );
    let python = SaveFiles {
        language: Some(Language::Python),
        ..save(&bot, vec![])
    };
    assert_eq!(run(&server, "admin", python).await.unwrap(), 5);
    assert_eq!(look(&server, &bot).await.language, Language::Python);
    let sealed = "SELECT count(*) FROM bot_files WHERE content NOT LIKE 'aulora-sse-v1.%'";
    assert_eq!(count(&server, sealed).await, 0);

    for bad in [
        save(&bot, vec![file("../x", "")]),
        save(&bot, vec![file("a.ts", ""), file("a.ts", "")]),
        save(&bot, vec![file("big.ts", &"x".repeat(MAX_FILE_BYTES + 1))]),
        save(
            &bot,
            (0..MAX_FILES).map(|n| file(&format!("f{n}"), "")).collect(),
        ),
        save(
            &bot,
            (0..5)
                .map(|n| file(&format!("f{n}"), &"x".repeat(MAX_FILE_BYTES)))
                .collect(),
        ),
    ] {
        assert_eq!(code(run(&server, "admin", bad).await), Code::Invalid);
    }
    for (name, value) in [
        ("lower", "x"),
        ("AULORA_TOKEN", "x"),
        ("BIG", "x".repeat(MAX_ENV_BYTES + 1).as_str()),
    ] {
        let refused = run(&server, "admin", set(&bot, name, value)).await;
        assert_eq!(code(refused), Code::Invalid, "{name}");
    }
    assert_eq!(look(&server, &bot).await.revision, 5);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_save_never_writes_over_what_somebody_changed_since() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = run(&server, "admin", new_bot("Helper")).await.unwrap();
    let both = vec![file("a.ts", "1"), file("b.ts", "1")];
    assert_eq!(run(&server, "admin", save(&bot, both)).await.unwrap(), 2);
    let from = |base: i64, files: Vec<File>| SaveFiles {
        base: Some(base),
        ..save(&bot, files)
    };
    // Two began from the same text, and neither has heard of the other.
    let (one, two) = tokio::join!(
        run(&server, "admin", from(2, vec![file("a.ts", "one")])),
        run(&server, "owner", from(2, vec![file("a.ts", "two")]))
    );
    let (won, lost, kept) = if one.is_ok() {
        (one, two, "one")
    } else {
        (two, one, "two")
    };
    assert_eq!(won.unwrap(), 3);
    let refused = lost.unwrap_err();
    assert_eq!(refused.code(), Code::Conflict);
    assert!(refused.into_failure().message.starts_with("a.ts was"));
    let now = source(&server, &bot, None).await;
    assert_eq!(now.files[0], file("a.ts", kept));

    // Another file is nobody's loss, and neither is the same text.
    let other = from(2, vec![file("b.ts", "2")]);
    assert_eq!(run(&server, "admin", other).await.unwrap(), 4);
    let same = from(2, vec![file("a.ts", kept)]);
    assert_eq!(run(&server, "admin", same).await.unwrap(), 4);
    let delete = |base: i64, path: &str| SaveFiles {
        delete: vec![path.into()],
        ..from(base, vec![])
    };
    let gone = run(&server, "admin", delete(2, "b.ts")).await;
    assert_eq!(code(gone), Code::Conflict);
    assert_eq!(run(&server, "admin", delete(4, "b.ts")).await.unwrap(), 5);
    let gone = run(&server, "admin", from(4, vec![file("b.ts", "3")])).await;
    assert_eq!(code(gone), Code::Conflict);

    let speak = |base: i64, language: Language| SaveFiles {
        language: Some(language),
        ..from(base, vec![])
    };
    let python = speak(5, Language::Python);
    assert_eq!(run(&server, "admin", python).await.unwrap(), 6);
    let back = run(&server, "admin", speak(5, Language::Typescript)).await;
    assert_eq!(code(back), Code::Conflict);
    let back = run(&server, "admin", speak(6, Language::Typescript)).await;
    assert_eq!(back.unwrap(), 7);
    // Nobody knows what was in this one.
    let never = run(&server, "admin", from(99, vec![file("a.ts", "x")])).await;
    assert_eq!(code(never), Code::Conflict);
    assert_eq!(look(&server, &bot).await.revision, 7);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn old_revisions_go_and_the_deployed_one_stays() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = run(&server, "admin", new_bot("Helper")).await.unwrap();
    run(&server, "admin", save(&bot, vec![file("a.ts", "live")]))
        .await
        .unwrap();
    deploy(&server, &bot, 2).await.unwrap();
    for n in 0..60 {
        run(
            &server,
            "admin",
            save(&bot, vec![file("a.ts", &n.to_string())]),
        )
        .await
        .unwrap();
    }
    let revisions = Revisions { bot: bot.clone() };
    let revisions = ask(&server, "admin", revisions).await.unwrap();
    let numbers: Vec<i64> = revisions.iter().map(|r| r.revision).collect();
    let expected: Vec<i64> = (13..=62).rev().chain([2]).collect();
    assert_eq!(numbers, expected);
    // The files of the others went with them: 51 times `a.ts`, once `main.ts`.
    assert_eq!(count(&server, "SELECT count(*) FROM bot_files").await, 52);
    let live = source(&server, &bot, Some(2)).await;
    assert_eq!(live.files[0].content, "live");
    let gone = GetSource {
        bot: bot.clone(),
        revision: Some(3),
    };
    assert_eq!(code(ask(&server, "admin", gone).await), Code::NotFound);
    assert_eq!(code(deploy(&server, &bot, 3).await), Code::NotFound);
    server.close().await;
}

/// The largest file, also if every byte of it is escaped with another.
#[tokio::test(flavor = "multi_thread")]
async fn the_largest_file_fits_into_one_command() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = run(&server, "admin", new_bot("Helper")).await.unwrap();
    let (_, token) = server.sign_in("admin").await;
    let bearer = format!("Bearer {token}");
    let send = async |op: &str, files: Vec<File>| {
        let command = serde_json::to_value(call(op, server.now(), &save(&bot, files))).unwrap();
        let size = command.to_string().len();
        let answer = http(&server, "POST", COMMAND, &bearer, Some(command)).await;
        (size, answer)
    };
    let largest = || vec![file("big.ts", &"\n".repeat(MAX_FILE_BYTES))];
    for _ in 0..2 {
        let (size, answer) = send("large", largest()).await;
        assert!((MAX_CLIENT_FRAME..MAX_LARGE_FRAME).contains(&size));
        assert_eq!(answer, (200, json!(2)));
    }
    // Three of them wouldn't, and one after the other they do.
    for (n, name) in ["big.ts", "a.ts", "b.ts"].into_iter().enumerate() {
        let one = file(name, &"\t".repeat(MAX_FILE_BYTES));
        let (size, answer) = send(&format!("part-{n}"), vec![one]).await;
        assert!(3 * size > MAX_LARGE_FRAME);
        assert_eq!(answer, (200, json!(n + 3)));
    }
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_switch_there_are_no_hosted_bots() {
    // An installation of 1.x has the token, and that alone starts nothing.
    let Some(server) = workspace_with(&[]).await else {
        return;
    };
    let bot = run(&server, "admin", new_bot("Helper")).await.unwrap();
    assert_eq!(code(deploy(&server, &bot, 1).await), Code::Conflict);
    let unavailable = (503, json!({"error": "bots_unavailable"}));
    assert_eq!(runner(&server, "GET", "desired", None).await, unavailable);
    let named = Some(json!({"botId": bot}));
    assert_eq!(
        runner(&server, "POST", "credential", named).await,
        unavailable
    );
    let status = ask(&server, "admin", GetRunner {}).await.unwrap();
    assert!(!status.hosting && !status.online);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_runner_of_1x_gets_what_a_person_deployed() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await;
    let id = bot.id.clone();
    for wrong in ["", "Bearer", "Bearer wrong", "Bot synthetic-runner-token"] {
        let refused = http(&server, "GET", "/bots/runner/desired", wrong, None).await;
        assert_eq!(refused, (401, json!({"error": "unauthorized"})));
    }
    // Switched on and saved isn't deployed.
    let empty = (200, json!({"bots": []}));
    assert_eq!(runner(&server, "GET", "desired", None).await, empty);
    let status = ask(&server, "admin", GetRunner {}).await.unwrap();
    assert!(status.hosting && status.online);
    server.advance(30_000);
    assert!(!ask(&server, "admin", GetRunner {}).await.unwrap().online);

    run(&server, "admin", set(&id, "KEY", "synthetic-value"))
        .await
        .unwrap();
    deploy(&server, &id, 2).await.unwrap();
    // A later draft changes nothing that runs.
    run(&server, "admin", save(&id, vec![file("main.ts", "draft")]))
        .await
        .unwrap();
    let (_, desired) = runner(&server, "GET", "desired", None).await;
    let expected = json!({"bots": [{"botId": id, "userId": bot.user, "name": "Helper",
        "language": "typescript", "entry": "main.ts", "revision": 2, "restartNonce": 0}]});
    assert_eq!(desired, expected);
    let get = format!("bundle?botId={id}");
    let (status, bundle) = runner(&server, "GET", &get, None).await;
    assert_eq!((status, &bundle["revision"]), (200, &json!(2)));
    assert_eq!(bundle["env"], json!({"KEY": "synthetic-value"}));
    assert_eq!(bundle["entry"], "main.ts");
    let files = bundle["files"].as_array().unwrap();
    assert_eq!(files.len(), 1);
    assert!(files[0]["content"].as_str().unwrap().contains("!ping"));
    let restart = RestartBot { bot: id.clone() };
    run(&server, "admin", restart).await.unwrap();
    let (_, desired) = runner(&server, "GET", "desired", None).await;
    assert_eq!(desired["bots"][0]["restartNonce"], 1);

    // Each start gets a token, and the one before stops working.
    let named = || Some(json!({"botId": id}));
    let (_, first) = runner(&server, "POST", "credential", named()).await;
    let (_, second) = runner(&server, "POST", "credential", named()).await;
    let token = |credential: &Value| credential["token"].as_str().unwrap().to_owned();
    assert_eq!(exchange(&server, &token(&first)).await.0, 401);
    let (status, access) = exchange(&server, &token(&second)).await;
    assert_eq!(status, 200);
    let session = access["token"].as_str().unwrap();
    let hi = text("general", "hi");
    assert_eq!(order(&server, session, &hi).await.0, 200);

    // Undeployed, it loses that token, and its session at once.
    let stop = Undeploy { bot: id.clone() };
    run(&server, "admin", stop).await.unwrap();
    assert_eq!(runner(&server, "GET", "desired", None).await, empty);
    assert_eq!(order(&server, session, &hi).await.0, 401);
    assert_eq!(exchange(&server, &token(&second)).await.0, 401);
    let missing = (404, json!({"error": "not_found"}));
    assert_eq!(runner(&server, "GET", &get, None).await, missing);
    assert_eq!(
        runner(&server, "POST", "credential", named()).await,
        missing
    );

    // Neither does one run that is switched off.
    deploy(&server, &id, 3).await.unwrap();
    switch(&server, &id, false).await;
    assert_eq!(runner(&server, "GET", "desired", None).await, empty);
    assert_eq!(runner(&server, "GET", &get, None).await, missing);
    let no_id = runner(&server, "GET", "bundle", None).await;
    assert_eq!(no_id, (400, json!({"error": "invalid_bot"})));
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn reports_and_logs_are_bounded_and_keep_no_secret() {
    let Some(server) = workspace().await else {
        return;
    };
    let bot = talking(&server, "Helper").await.id;
    run(&server, "admin", set(&bot, "KEY", "synthetic-value"))
        .await
        .unwrap();
    deploy(&server, &bot, 2).await.unwrap();
    let report = json!({"botId": bot, "status": "crashed",
        "message": format!("bad key synthetic-value {}", "x".repeat(1000))});
    let ok = (200, json!({"ok": true}));
    assert_eq!(runner(&server, "POST", "report", Some(report)).await, ok);
    let seen = look(&server, &bot).await;
    assert_eq!(seen.status, Status::Crashed);
    let message = seen.status_message.unwrap();
    assert!(message.starts_with("bad key [redacted] x") && message.len() == 500);

    let line = |text: String| json!({"stream": "stdout", "text": text, "at": server.now()});
    let batch = |lines: Vec<Value>| Some(json!({"botId": bot, "lines": lines}));
    for round in 0..3 {
        let lines = (0..200).map(|n| line(format!("{}", round * 200 + n)));
        let sent = runner(&server, "POST", "logs", batch(lines.collect())).await;
        assert_eq!(sent, ok);
    }
    let long = format!("synthetic-value {}", "é".repeat(5000));
    assert_eq!(
        runner(&server, "POST", "logs", batch(vec![line(long)])).await,
        ok
    );
    assert_eq!(count(&server, "SELECT count(*) FROM bot_logs").await, 500);
    let logs = |limit| Logs {
        bot: bot.clone(),
        limit,
    };
    let lines = ask(&server, "admin", logs(Some(1000))).await.unwrap();
    assert_eq!(lines.len(), 500);
    assert_eq!(
        (lines[0].text.as_str(), lines[498].text.as_str()),
        ("101", "599")
    );
    assert!(lines[499].text.starts_with("[redacted] é"));
    assert!(lines[499].text.len() <= 4096);
    assert_eq!(ask(&server, "admin", logs(None)).await.unwrap().len(), 200);
    let sealed = "SELECT count(*) FROM bot_logs WHERE line NOT LIKE 'aulora-sse-v1.%'";
    assert_eq!(count(&server, sealed).await, 0);

    let invalid = (400, json!({"error": "invalid_body"}));
    for (path, body) in [
        ("report", json!({"botId": bot, "status": "happy"})),
        ("report", json!({"status": "running"})),
        ("logs", json!({"botId": bot, "lines": "x"})),
        (
            "logs",
            json!({"botId": bot, "lines": [{"stream": "x", "text": "", "at": 1}]}),
        ),
        (
            "logs",
            json!({"botId": bot, "lines": vec![line("x".into()); 201]}),
        ),
        ("credential", json!({})),
    ] {
        assert_eq!(
            runner(&server, "POST", path, Some(body)).await,
            invalid,
            "{path}"
        );
    }
    let missing = (404, json!({"error": "not_found"}));
    for (path, body) in [
        ("report", json!({"botId": "x", "status": "running"})),
        ("logs", json!({"botId": "x", "lines": []})),
        ("credential", json!({"botId": "x"})),
    ] {
        assert_eq!(runner(&server, "POST", path, Some(body)).await, missing);
    }
    server.close().await;
}
