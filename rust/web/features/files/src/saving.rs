//! Changes of content on their way to the server. Each arrives once, also if an
//! answer gets lost.
use aulora_api::{
    Code, Failure, Id,
    files::{Action, CopyClean, Create, Import, Once, Restore, Save, Saved},
};
use aulora_client_files::save::{Outcome, Saving, Work};
use aulora_web_client::new_id;
use aulora_web_shell::{Shell, pause};
use leptos::{prelude::*, task::spawn_local};
use serde_json::Value;
use std::time::Duration;

const GONE: &str = "The file isn't there any more, or you can't change it now.";
/// How often a change without a connection looks for one.
const LOOK: Duration = Duration::from_millis(500);

/// `Err(None)` if someone else is signed in by now, or nobody.
type Answer = Result<Saved, Option<String>>;

/// The changes that began in one view. The page isn't left without a question
/// while there are some.
#[derive(Clone, Copy)]
pub struct Changes {
    shell: Shell,
    count: RwSignal<usize>,
}

/// Each change gets its own. The epoch is filled in when it leaves.
pub fn once() -> Once {
    Once {
        save: new_id(),
        epoch: 0,
    }
}

impl Changes {
    pub fn new(shell: Shell) -> Self {
        let count = RwSignal::new(0);
        shell.protect(Signal::derive(move || count.get() > 0));
        Self { shell, count }
    }

    pub fn any(&self) -> bool {
        self.count.get() > 0
    }

    /// Goes on until there is an answer. Says why if it is no.
    pub fn send(self, work: Work, done: impl FnOnce(Saved) + 'static) {
        let shell = self.shell;
        self.start(
            work,
            Box::new(move |saved: Answer| match saved {
                Ok(saved) => done(saved),
                Err(Some(why)) => shell.tell(why),
                Err(None) => {}
            }),
        );
    }

    /// The same for one of many, whose answers somebody else puts together.
    pub fn send_one(self, work: Work, done: impl FnOnce(Result<Saved, String>) + 'static) {
        let done = move |saved: Answer| done(saved.map_err(Option::unwrap_or_default));
        self.start(work, Box::new(done));
    }

    fn start(self, work: Work, done: Box<dyn FnOnce(Answer)>) {
        self.count.update(|count| *count += 1);
        spawn_local(async move {
            let saved = carry(self.shell, work).await;
            self.count.try_update(|count| *count -= 1);
            done(saved);
        });
    }
}

async fn carry(shell: Shell, work: Work) -> Answer {
    let (live, user) = (shell.live(), shell.user());
    let own = user.get_untracked();
    let mut saving = Saving::new(work);
    loop {
        if user.with_untracked(|now| *now != own) {
            return Err(None);
        }
        let next = live
            .epoch()
            .and_then(|epoch| saving.next(epoch, live.clock()).cloned());
        let Some(work) = next else {
            pause(LOOK).await;
            continue;
        };
        let answer = send(shell, &work).await;
        let answer = match &answer {
            Ok(saved) => Ok(saved.clone()),
            Err(failure) => Err(Some(failure)),
        };
        match saving.answered(answer, live.clock()) {
            Outcome::Saved { saved } => return Ok(saved),
            Outcome::Later(_) => {}
            // The page asks for that by itself.
            Outcome::SignIn => return Err(None),
            Outcome::Moved(why) | Outcome::Refused(why) => return Err(Some(why)),
            Outcome::Gone => return Err(Some(GONE.into())),
        }
    }
}

async fn send(shell: Shell, work: &Work) -> Result<Saved, Failure> {
    let (path, body) = match work {
        Work::Create(it) => (Create::PATH, serde_json::to_value(it)),
        Work::Save(it) => (Save::PATH, serde_json::to_value(it)),
        Work::Restore(it) => (Restore::PATH, serde_json::to_value(it)),
        Work::CopyClean(it) => (CopyClean::PATH, serde_json::to_value(it)),
        Work::Import(it) => (Import::PATH, serde_json::to_value(it)),
        // None of the others begins in this client.
        _ => ("", Ok(Value::Null)),
    };
    match body {
        Ok(body) if !path.is_empty() => shell.http().call(path, &body).await,
        _ => Err(Failure {
            code: Code::Invalid,
            message: "That can't be done here.".into(),
            retry_after_ms: None,
        }),
    }
}

/// 32 hexadecimal digits, as a new file wants them.
pub fn new_file() -> Option<Id> {
    let digits: String = new_id()
        .to_string()
        .chars()
        .filter(|letter| *letter != '-')
        .collect();
    Id::new(digits)
}
