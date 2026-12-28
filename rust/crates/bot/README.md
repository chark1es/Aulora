# aulora-bot

Write bots for Aulora in Rust. A bot is a program that runs wherever you like, with an API token. It needs
nothing from Aulora beside the address of the workspace.

## Quick start

1. In Aulora, create a bot, switch it on and give it the permissions that it needs, for example
   `ViewChannel`, `ReadHistory`, `SendMessages` and `AddReactions`. A new bot has none.
2. Make an API token for it. Aulora shows it once.
3. Add the crate. It isn't on crates.io yet:

   ```toml
   aulora-bot = { git = "https://github.com/chark1es/Aulora" }
   tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
   ```

4. Write the bot. This one is [`examples/hello.rs`](examples/hello.rs):

   ```rust,ignore
   use aulora_bot::{Bot, Event};

   #[tokio::main]
   async fn main() -> aulora_bot::Result<()> {
       Bot::from_env()?
           .run(|event| async move {
               if let Event::Message(message) = event
                   && message.text().trim() == "!ping"
               {
                   message.reply("pong").await?;
               }
               Ok(())
           })
           .await
   }
   ```

5. Run it:

   ```sh
   export AULORA_SITE_URL="https://team.example"
   export AULORA_TOKEN="abt_..."
   cargo run
   ```

## What there is

| Call | For |
| --- | --- |
| `Bot::from_env`, `Bot::new(url, token)` | A bot. Copies are cheap and share the session |
| `bot.run(handler)` | Calls the handler for each event until Ctrl+C or SIGTERM. Handlers don't wait for each other |
| `bot.listen()`, `events.next()` | The same as a loop of your own |
| `bot.me()`, `channels()`, `members()` | Who the bot is, and what it sees |
| `bot.messages(channel, limit)`, `thread(message, limit)` | The newest messages, oldest first |
| `bot.send(channel, text)`, `edit`, `delete`, `react`, `unreact` | Writing |
| `bot.send_message(…)` | The same with mentions, a thread, a quote or files that are already uploaded |
| `message.reply(text)`, `react`, `edit`, `delete`, `text()`, `mentions_me` | The same for a message that arrived |
| `bot.ask(query)`, `bot.order(command)` | Everything else in `aulora_bot::api`, under the bot's rights |

The events are `Ready`, `Message`, `MessageUpdate`, `MessageDelete`, `ReactionAdd`, `ReactionRemove` and
`Missed`.

## Good to know

- **Nothing happens twice.** Each command has an ID that the server remembers, so it is sent again after a
  lost answer. After about two seconds without success the error comes back to you.
- **Events of the last hour are kept.** Store `events.cursor()` and start with `bot.listen_from(cursor)`,
  and the bot goes on where it was. `Missed` says that it was away for longer.
- **A bot doesn't hear itself,** unless you ask with `events.with_own()`.
- **Don't print messages.** If Aulora runs your program, everybody who manages bots can read what it prints,
  and what it says when it crashes. They may not be in the conversation or see the channel that a message
  came from. Print IDs instead of texts, also in errors.
- **With another token, a bot leaves conversations.** It stays only in those that the person who made the
  token is in. Whoever writes to it again begins a new one.
- **A name in a text tells nobody.** Put the person into `mentions`.
- **Errors.** `error.code()` says why the server refused, for example `Code::Denied`. If the token was
  replaced, `is_final()` is true and `run` ends. While a bot is switched off, it keeps asking.
- The address can use `http`, for a server in the same network. Over the internet use `https`, or others can
  read the token.

## What is different from the 1.x SDKs

- Two settings instead of three. There is no `AULORA_CONVEX_URL`.
- `bot.call` is replaced by `ask` and `order`, whose arguments and answers have types.
- Members come with their nickname and without their account's name.
- Handlers get one `Event` instead of being registered by name.
