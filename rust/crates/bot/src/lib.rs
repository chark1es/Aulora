//! Write bots for Aulora in Rust. The README beside this has a quick start.
//!
//! ```no_run
//! use aulora_bot::{Bot, Event};
//!
//! #[tokio::main]
//! async fn main() -> aulora_bot::Result<()> {
//!     Bot::from_env()?
//!         .run(|event| async move {
//!             if let Event::Message(message) = event
//!                 && message.text().trim() == "!ping"
//!             {
//!                 message.reply("pong").await?;
//!             }
//!             Ok(())
//!         })
//!         .await
//! }
//! ```
mod client;
mod error;
mod events;
mod message;
mod run;

/// Every command, query and type of the server.
pub use aulora_api as api;
pub use aulora_api::{Code, Id};
pub use client::{Bot, Identity};
pub use error::{Error, Result};
pub use events::{Event, Events, Reaction};
pub use message::Message;
