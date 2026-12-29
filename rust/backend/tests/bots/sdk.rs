//! The Rust SDK against the real server, as a bot that runs anywhere uses it.
use crate::world::*;
use aulora_api::{Code, access::Permissions, chat::*};
use aulora_bot::{Bot, Error, Event};
use std::time::Duration;

#[tokio::test(flavor = "multi_thread")]
async fn a_rust_bot_does_what_the_1x_template_does() {
    // Without any hosting on this server.
    let Some(server) = workspace_with(&[]).await else {
        return;
    };
    let helper = talking(&server, "Helper").await;
    let token = give_token(&server, &helper.id).await;
    let bot = Bot::new(&format!("http://{}", server.address), &token).unwrap();
    assert_eq!(bot.me().await.unwrap().user, helper.user);
    let mut events = bot.listen().every(Duration::from_millis(20));
    let Event::Ready(me) = events.next().await.unwrap() else {
        panic!()
    };
    assert_eq!(me.name, "Helper");

    let ping = SendMessage {
        mentions: Mentions {
            users: vec![helper.user.clone()],
            ..Mentions::default()
        },
        ..text("general", "@Helper !ping")
    };
    let ping = run(&server, "mira", ping).await.unwrap();
    let Event::Message(message) = events.next().await.unwrap() else {
        panic!()
    };
    assert_eq!((&message.id, message.mentions_me), (&ping.id, true));
    message.react("👋").await.unwrap();
    // Twice is once.
    message.react("👋").await.unwrap();
    let mut pong = message.reply("pong").await.unwrap();
    let quoted = pong.reply_to.clone().unwrap();
    pong.edit("pong!").await.unwrap();
    let list = bot.messages(&id("general"), 10).await.unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].reactions[0].count, 1);
    assert_eq!(list[1].text(), "pong!");
    assert_eq!(list[1].reply_to.as_ref().unwrap().id, ping.id);
    // The answer to the bot says the same as the server.
    assert_eq!(list[1].reply_to, Some(quoted));
    bot.unreact(&ping.id, "👋").await.unwrap();
    pong.delete().await.unwrap();

    let reply = SendMessage {
        thread: Some(ping.id.clone()),
        ..text("general", "in the thread")
    };
    let reply = run(&server, "mira", reply).await.unwrap();
    let Event::Message(message) = events.next().await.unwrap() else {
        panic!("the bot heard itself")
    };
    assert_eq!(message.id, reply.id);
    let thread = bot.thread(&ping.id, 10).await.unwrap();
    assert_eq!(thread[0].text(), "in the thread");
    let error = message.reply("me too").await.unwrap_err();
    assert_eq!(error.code(), Some(Code::Denied), "{error}");

    assert_eq!(bot.channels().await.unwrap().len(), 2);
    assert_eq!(bot.members().await.unwrap().len(), 4);
    let error = bot.send(&id("secret"), "x").await.unwrap_err();
    assert_eq!(error.code(), Some(Code::NotFound));
    let error = bot.delete(&reply.id).await.unwrap_err();
    assert_eq!(error.code(), Some(Code::Denied));

    // Its rights and its session are looked at each time.
    grant(&server, "admin", &helper.id, Permissions::NONE, None)
        .await
        .unwrap();
    let error = bot.send(&id("general"), "x").await.unwrap_err();
    assert_eq!(error.code(), Some(Code::NotFound));
    switch(&server, &helper.id, false).await;
    let error = bot.channels().await.unwrap_err();
    assert_eq!(error, Error::Token("bot_disabled".into()));
    switch(&server, &helper.id, true).await;
    bot.me().await.unwrap();
    server.close().await;
}
