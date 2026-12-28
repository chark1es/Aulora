//! Answers `!ping`, and waves when it is mentioned. The same as the starter code
//! of the other SDKs.
use aulora_bot::{Bot, Event};

#[tokio::main]
async fn main() -> aulora_bot::Result<()> {
    Bot::from_env()?
        .run(|event| async move {
            match event {
                Event::Ready(me) => println!("{} is ready", me.name),
                Event::Message(message) => {
                    if message.mentions_me {
                        message.react("👋").await?;
                    }
                    if message.text().trim() == "!ping" {
                        message.reply("pong").await?;
                    }
                }
                _ => {}
            }
            Ok(())
        })
        .await
}
