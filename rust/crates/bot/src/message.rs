use crate::{Bot, Result};
use aulora_api::chat::{self, Mentions, Quote, SendMessage};
use std::ops::Deref;

/// A message as it was when it arrived, with the fields of
/// [`chat::Message`] and what a bot often does with one.
#[derive(Clone, Debug)]
pub struct Message {
    bot: Bot,
    data: chat::Message,
}

impl Deref for Message {
    type Target = chat::Message;
    fn deref(&self) -> &chat::Message {
        &self.data
    }
}

impl Message {
    pub(crate) fn new(bot: Bot, data: chat::Message) -> Self {
        Self { bot, data }
    }

    /// Empty if the message is deleted.
    pub fn text(&self) -> &str {
        self.data.body.as_deref().unwrap_or_default()
    }

    /// Answers with a quote, in the same thread if the message is in one.
    pub async fn reply(&self, body: impl Into<String>) -> Result<Message> {
        let reply = SendMessage {
            channel: self.data.channel.clone(),
            body: body.into(),
            thread: self.data.thread.clone(),
            reply_to: Some(self.data.id.clone()),
            attachments: Vec::new(),
            mentions: Mentions::default(),
        };
        let mut sent = self.bot.send_message(reply).await?;
        // The server answers with the ID alone, and only this message knows what it said.
        let text = self.data.body.as_ref();
        sent.data.reply_to = Some(Quote {
            id: self.data.id.clone(),
            author: self.data.author.clone(),
            excerpt: text.map(|text| text.chars().take(Quote::EXCERPT).collect()),
        });
        Ok(sent)
    }

    pub async fn react(&self, emoji: &str) -> Result<()> {
        self.bot.react(&self.data.id, emoji).await
    }

    /// Also changes this copy.
    pub async fn edit(&mut self, body: impl Into<String>) -> Result<()> {
        let body = body.into();
        self.bot.edit(&self.data.id, body.as_str()).await?;
        self.data.body = Some(body);
        Ok(())
    }

    pub async fn delete(&self) -> Result<()> {
        self.bot.delete(&self.data.id).await
    }
}
