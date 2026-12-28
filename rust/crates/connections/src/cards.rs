//! What is under messages with a link to GitHub. The rule for who sees what is that of
//! `aulora_client_connections::card`.

use aulora_api::{
    Failure, Id,
    github::{GetCards, GetPreview, Preview, Resolve},
};
use aulora_client_connections::card::{Ask, Cards, Own, Shown, question};

use crate::{
    Ctx, Part, Say,
    loaded::{Loaded, parse},
};

/// The links in the messages that are or were on screen.
#[derive(Default)]
pub struct Linked {
    cards: Cards,
    connection: Option<Id>,
    /// One question at a time, with its ticket.
    asking: Option<(u64, Ask)>,
    offer: Option<Offer>,
}

/// Someone wants to show others what a link leads to.
struct Offer {
    message: Id,
    /// What they would see.
    preview: Loaded<Preview>,
}

impl Linked {
    /// What to show under a message.
    pub fn of(&self, message: &Id) -> Vec<Shown<'_>> {
        self.cards.of(message)
    }

    /// The links in a message of this person, for showing them to others. Without an account
    /// at GitHub there is nothing to show.
    pub fn own(&self, message: &Id) -> Vec<Own> {
        match self.connection {
            Some(_) => self.cards.own(message),
            None => vec![],
        }
    }

    pub(crate) fn see(&mut self, ctx: &mut Ctx<'_>, messages: &[(Id, String)]) {
        for (message, text) in messages {
            self.cards.see(message, text);
        }
        self.go(ctx);
    }

    /// Its author showed something to others, or took that back.
    pub(crate) fn changed(&mut self, ctx: &mut Ctx<'_>, message: &Id) {
        self.cards.changed(message);
        self.go(ctx);
    }

    pub(crate) fn online(&mut self, ctx: &mut Ctx<'_>) {
        // No answer comes any more to what was asked before.
        if let Some((_, ask)) = self.asking.take() {
            self.cards.failed(ask);
        }
        self.cards.again();
        self.go(ctx);
    }

    /// Takes the connection that is in use now. What another one saw is nobody's business.
    pub(crate) fn whose(&mut self, ctx: &mut Ctx<'_>, connection: Option<&Id>) {
        if self.connection.as_ref() == connection {
            return;
        }
        self.connection = connection.cloned();
        self.offer = None;
        self.asking
            .take_if(|(_, ask)| matches!(ask, Ask::Resolve(_)));
        self.cards.stranger();
        self.go(ctx);
        ctx.changed(Part::Cards);
    }

    /// Nobody may see anything here any more.
    pub(crate) fn close(&mut self, ctx: &mut Ctx<'_>) {
        *self = Self::default();
        ctx.changed(Part::Cards);
    }

    fn go(&mut self, ctx: &mut Ctx<'_>) {
        if self.asking.is_some() {
            return;
        }
        let Some(ask) = self.cards.ask(self.connection.is_some()) else {
            return;
        };
        let ticket = match &ask {
            Ask::Cards(messages) => {
                let messages = messages.clone();
                ctx.ask(&GetCards { messages })
            }
            Ask::Resolve(urls) => ctx.read(&Resolve { urls: urls.clone() }),
        };
        match ticket {
            Some(ticket) => self.asking = Some((ticket, ask)),
            None => self.cards.failed(ask),
        }
    }

    pub(crate) fn answered(
        &mut self,
        ctx: &mut Ctx<'_>,
        ticket: u64,
        answer: &Result<String, Failure>,
    ) -> bool {
        if let Some(offer) = &mut self.offer
            && offer.preview.answered(ticket, answer, ctx.server)
        {
            let message = offer.message.clone();
            let say = match offer.preview.get() {
                Some(preview) => Say::Offer {
                    message,
                    question: question(preview, "Everyone who can read this message"),
                },
                None => {
                    let why = offer.preview.problem().map(|why| why.message.clone());
                    self.offer = None;
                    Say::NotOffered {
                        message,
                        why: why.unwrap_or_default(),
                    }
                }
            };
            ctx.step.says.push(say);
            return true;
        }
        let Some((_, ask)) = self.asking.take_if(|(own, _)| *own == ticket) else {
            return false;
        };
        let failed = match &ask {
            Ask::Cards(messages) => parse(answer).map(|found| self.cards.cards(messages, found)),
            Ask::Resolve(_) => parse(answer).map(|found| self.cards.resolved(found)),
        };
        if failed.is_err() {
            self.cards.failed(ask);
        }
        self.go(ctx);
        ctx.changed(Part::Cards);
        true
    }

    /// A preview works once and not for long, so each time asks anew.
    pub(crate) fn offer(&mut self, ctx: &mut Ctx<'_>, message: Id, url: &str) {
        let Some(ticket) = ctx.read(&GetPreview { url: url.into() }) else {
            let why = "You’re offline. Try again once you’re connected.".into();
            ctx.step.says.push(Say::NotOffered { message, why });
            return;
        };
        let mut preview = Loaded::default();
        preview.asks(Some(ticket));
        self.offer = Some(Offer { message, preview });
    }

    /// The message and its preview, once somebody has read what others will see. The offer is
    /// over then.
    pub(crate) fn offered(&mut self) -> Option<(Id, Id)> {
        let offer = self.offer.take()?;
        Some((offer.message, offer.preview.get()?.id.clone()))
    }
}
