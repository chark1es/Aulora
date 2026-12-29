//! Commands that make something new. If nobody knows whether one worked, it goes again under the ID
//! that it had. The server recognizes that, and makes nothing twice.

use aulora_api::{
    Code, Command, EPOCH_MS, Failure, Id,
    access::{CreateCategory, CreateChannel, CreateInvite, CreateRole},
    board::{CreateBoard, CreateCard},
    bots::{CreateBot, CreateMcpToken},
    guests::CreateGuestLink,
    notes::{CreateFolder, CreateNote, CreateTag},
    webhooks::CreateWebhook,
};
use aulora_api_client::News;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// These make something that would be there twice.
const MAKING: [&str; 13] = [
    CreateBoard::NAME,
    CreateBot::NAME,
    CreateCard::NAME,
    CreateCategory::NAME,
    CreateChannel::NAME,
    CreateFolder::NAME,
    CreateGuestLink::NAME,
    CreateInvite::NAME,
    CreateMcpToken::NAME,
    CreateNote::NAME,
    CreateRole::NAME,
    CreateTag::NAME,
    CreateWebhook::NAME,
];
/// Whoever tries again does it soon. Later the same words mean another one.
const SOON: u64 = 60 * 60 * 1000;

/// Whether nobody knows what became of an operation that failed like this. Any other failure says
/// that the server did nothing. A limit is asked before the server looks whether it did this one
/// already, so it says nothing about a copy that left earlier.
pub fn is_unclear(failure: &Failure) -> bool {
    matches!(
        failure.code,
        Code::Unavailable | Code::SignInRequired | Code::RateLimited
    )
}

/// A command that may happen only once, also if the app ends before the answer. Write it down
/// together with the form that it came from, before it leaves with
/// [`Accounts::run`](crate::Accounts::run). Until there is a clear answer, the next try, also one
/// after a start, runs the same one again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Once {
    pub op: Id,
    /// When somebody wanted it, by the server's clock.
    pub(crate) at: i64,
    pub(crate) name: String,
    pub(crate) args: Value,
}

impl Once {
    /// The server may have forgotten what became of it. Then it could happen twice, so somebody
    /// has to look. `server` is the server's time.
    pub fn is_old(&self, server: i64) -> bool {
        server - self.at > EPOCH_MS / 2
    }

    pub fn is<C: Command>(&self) -> bool {
        self.name == C::NAME
    }

    /// Whether both make the same kind of thing.
    pub fn is_like(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

struct Made {
    /// Of the account.
    number: u64,
    op: Id,
    name: String,
    args: Value,
    at: u64,
    is_unclear: bool,
}

/// What was made by command here a moment ago, for whoever presses the button again. It is only in
/// memory: after a start nothing is left of such a form, and the list has what was made.
#[derive(Default)]
pub(crate) struct Makes(Vec<Made>);

impl Makes {
    /// The ID that the same command had, if nobody knows what became of it.
    pub fn again(&mut self, number: u64, name: &str, args: &Value, now: u64) -> Option<Id> {
        self.0.retain(|one| now.saturating_sub(one.at) < SOON);
        let mut unclear = self.0.iter_mut().filter(|one| one.is_unclear);
        let same =
            unclear.find(|one| one.number == number && one.name == name && one.args == *args)?;
        same.is_unclear = false;
        Some(same.op.clone())
    }

    /// This one leaves for the first time.
    pub fn left(&mut self, number: u64, op: &Id, name: &str, args: &Value, now: u64) {
        // Nobody minds a second empty note, and whoever wants another one says the same again.
        let is_empty = name == CreateNote::NAME && args["body"] == "";
        if MAKING.contains(&name) && !is_empty {
            self.0.push(Made {
                number,
                op: op.clone(),
                name: name.to_owned(),
                args: args.clone(),
                at: now,
                is_unclear: false,
            });
        }
    }

    pub fn hear(&mut self, number: u64, news: &News) {
        let (op, is_unclear) = match news {
            News::Done { op, .. } => (op, false),
            News::Failed { op, error } => (op, is_unclear(error)),
            _ => return,
        };
        self.0.retain_mut(|one| {
            let is_own = one.number == number && one.op == *op;
            one.is_unclear |= is_own;
            !is_own || is_unclear
        });
    }

    /// The account has lost its session, and with it every answer that was on its way.
    pub fn lose(&mut self, number: u64) {
        for one in self.0.iter_mut().filter(|one| one.number == number) {
            one.is_unclear = true;
        }
    }

    /// The account is gone from this device.
    pub fn forget(&mut self, number: u64) {
        self.0.retain(|one| one.number != number);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::fixtures::id;

    fn failed(op: &Id, code: Code) -> News {
        News::Failed {
            op: op.clone(),
            error: Failure {
                code,
                message: "Not now.".into(),
                retry_after_ms: None,
            },
        }
    }

    #[test]
    fn only_what_had_no_clear_answer_goes_again_as_the_same() {
        let (mut makes, op) = (Makes::default(), id("a"));
        let (board, huts) = (CreateBoard::NAME, json!({"name": "Huts"}));
        makes.left(1, &op, board, &huts, 0);
        // It is still on its way, and whoever wants a second one gets it.
        assert_eq!(makes.again(1, board, &huts, 1), None);
        makes.hear(1, &failed(&op, Code::Unavailable));
        assert_eq!(makes.again(2, board, &huts, 1), None);
        assert_eq!(makes.again(1, board, &json!({"name": "Cabins"}), 1), None);
        assert_eq!(makes.again(1, CreateRole::NAME, &huts, 1), None);
        assert_eq!(makes.again(1, board, &huts, 1), Some(op.clone()));
        assert_eq!(makes.again(1, board, &huts, 1), None);
        // Too much at once says nothing about the one before.
        makes.hear(1, &failed(&op, Code::RateLimited));
        assert_eq!(makes.again(1, board, &huts, 1), Some(op.clone()));
        // The server has said no, so the next one is another.
        makes.hear(1, &failed(&op, Code::Invalid));
        makes.lose(1);
        assert_eq!(makes.again(1, board, &huts, 1), None);
    }

    #[test]
    fn a_lost_session_an_hour_and_an_empty_note_count_too() {
        let (mut makes, op) = (Makes::default(), id("a"));
        let (note, words) = (CreateNote::NAME, json!({"title": "", "body": "Roof"}));
        makes.left(1, &op, note, &words, 0);
        makes.left(1, &id("b"), note, &json!({"title": "", "body": ""}), 0);
        makes.lose(1);
        assert_eq!(makes.0.len(), 1);
        assert_eq!(makes.again(1, note, &words, SOON), None);
        makes.left(1, &op, note, &words, 0);
        makes.lose(1);
        assert_eq!(makes.again(1, note, &words, SOON - 1), Some(op));
        makes.forget(1);
        assert!(makes.0.is_empty());
    }
}
