//! A move or a share that lets others read a file. A picture, a film or a sound can say where
//! it was made, and so can its older versions. The server looks at it first, and until the
//! person has answered, nothing changes. The rule is in `aulora-client-files`.
use crate::saving::{Changes, new_file, once};
use aulora_api::files::{Action, CopyClean, File, FilePlace, GetTells, Move, Person, Share, Told};
use aulora_client_files::{
    conflict::name_beside,
    save::Work,
    sharing::{Ask, Take, ask, is_looked_at, opens},
};
use aulora_web_identity::run;
use aulora_web_shell::Shell;
use aulora_web_ui::{Dialog, set_back};
use leptos::{prelude::*, task::spawn_local};

const UNSEEN: &str = "Nothing was shared, because nobody could look at this file.";

#[derive(Clone, Debug)]
pub enum Pass {
    Move(FilePlace),
    /// Everybody who may use it by name from then on, and who that was when somebody chose this.
    Share {
        seen: Vec<Person>,
        people: Vec<Person>,
    },
}

/// What waits for the server or for the person.
#[derive(Clone)]
struct Held {
    pass: Pass,
    /// Nothing while the server looks.
    told: Option<Told>,
}

#[derive(Clone, Copy)]
pub struct Passing {
    shell: Shell,
    /// The file as it is now.
    file: Signal<Option<File>>,
    done: Callback<()>,
    held: RwSignal<Option<Held>>,
    open: RwSignal<bool>,
    changes: Changes,
    /// An answer about an older change doesn't count.
    round: StoredValue<u32>,
}

impl Passing {
    pub fn new(shell: Shell, file: Signal<Option<File>>, done: Callback<()>) -> Self {
        let passing = Self {
            shell,
            file,
            done,
            held: RwSignal::new(None),
            open: RwSignal::new(false),
            changes: Changes::new(shell),
            round: StoredValue::new(0),
        };
        // Whoever closes the question says no. So does whoever looks at another file.
        let which = Memo::new(move |_| file.with(|file| file.as_ref().map(|file| file.id.clone())));
        Effect::new(move |before: Option<bool>| {
            let open = passing.open.get();
            let asked = passing
                .held
                .with_untracked(|held| held.as_ref().is_some_and(|held| held.told.is_some()));
            if before == Some(true) && !open && asked {
                passing.drop_it();
            }
            open
        });
        Effect::new(move |before: Option<()>| {
            // Read, and not only tracked: a memo that nobody reads never follows its file.
            which.with(|_| ());
            if before.is_some() {
                passing.drop_it();
            }
        });
        passing
    }

    /// Whether the server looks at the file now, or makes the copy.
    pub fn waits(&self) -> bool {
        let looks = |held: &Option<Held>| held.as_ref().is_some_and(|held| held.told.is_none());
        self.held.with(looks) || self.changes.any()
    }

    fn now(&self) -> Option<File> {
        self.file.try_get_untracked().flatten()
    }

    /// Makes the change, or asks before that.
    pub fn start(self, pass: Pass) {
        self.drop_it();
        let Some(file) = self.now() else { return };
        let (place, people) = match &pass {
            Pass::Move(place) => (place, &file.people),
            Pass::Share { people, .. } => (&file.place, people),
        };
        if is_looked_at(file.format) && opens(&file, place, people) {
            self.look(&file, pass);
        } else {
            self.go(&file, pass, None);
        }
    }

    /// `looked` is how many versions there were when the server looked at them.
    fn go(self, file: &File, pass: Pass, looked: Option<i64>) {
        let (shell, file) = (self.shell, file.id.clone());
        let done = move |()| {
            self.done.try_run(());
        };
        match pass {
            Pass::Move(place) => {
                let command = Move {
                    file,
                    place,
                    looked,
                };
                run(shell, command, done);
            }
            Pass::Share { seen, people } => {
                let command = Share {
                    file,
                    seen,
                    people,
                    looked,
                };
                run(shell, command, done);
            }
        }
    }

    fn look(self, file: &File, pass: Pass) {
        self.round.update_value(|round| *round += 1);
        let own = self.round.get_value();
        self.held.set(Some(Held { pass, told: None }));
        let question = GetTells {
            file: file.id.clone(),
        };
        spawn_local(async move {
            let http = self.shell.http();
            let told = http.call::<Told>(GetTells::PATH, &question).await;
            if self.round.try_get_value() != Some(own) {
                return;
            }
            let (Some(held), Some(file)) = (self.held.get_untracked(), self.now()) else {
                return;
            };
            match told {
                // Somebody has saved another one meanwhile, and nobody knows what that says.
                Ok(told) if told.revision < file.revision => self.look(&file, held.pass),
                Ok(told) if ask(&told, file.format).is_some() => {
                    let told = Some(told);
                    self.held.set(Some(Held { told, ..held }));
                    self.open.set(true);
                }
                Ok(told) => {
                    self.held.set(None);
                    self.go(&file, held.pass, Some(told.versions));
                }
                Err(failure) => {
                    self.drop_it();
                    self.shell.tell(format!("{UNSEEN} {}", failure.message));
                }
            }
        });
    }

    /// Nothing happens, and what somebody has just clicked shows what is true again.
    pub fn drop_it(self) {
        self.round.update_value(|round| *round += 1);
        if self.held.with_untracked(Option::is_some) {
            self.held.set(None);
            self.open.set(false);
            set_back();
        }
    }

    fn asks(&self) -> Option<Ask> {
        self.held.with(|held| {
            let told = held.as_ref()?.told.as_ref()?;
            ask(told, self.now()?.format)
        })
    }

    fn answer(self, take: Take) {
        let (held, file) = (self.held.get_untracked(), self.now());
        let (Some(Held { pass, told }), Some(file)) = (held, file) else {
            return self.drop_it();
        };
        let Some(told) = told.filter(|_| take != Take::Leave) else {
            return self.drop_it();
        };
        self.held.set(None);
        self.open.set(false);
        if told.revision < file.revision {
            return self.look(&file, pass);
        }
        if take == Take::AsItIs {
            return self.go(&file, pass, Some(told.versions));
        }
        // The others get a copy. The file itself stays as it is and where it is.
        set_back();
        let (Some(copy), Some(named)) = (new_file(), file.name.clone()) else {
            return self.shell.tell("Give the file a name first.");
        };
        let (name, place, seen, mut people) = match pass {
            Pass::Move(place) => (named, place, file.people.clone(), file.people.clone()),
            // It lies beside the first one, so it is called something else.
            Pass::Share { seen, people } => {
                let name = name_beside(&named, "copy");
                (name, FilePlace::Private, seen, people)
            }
        };
        // Whoever makes it owns it.
        let me = self.shell.user().get_untracked();
        people.retain(|person| Some(&person.user) != me.as_ref());
        let said = format!(
            "There are two files now: “{name}” for the others, without what the file told, and \
             yours, which stays as it is."
        );
        let work = Work::CopyClean(CopyClean {
            file: file.id,
            revision: told.revision,
            copy,
            once: once(),
            name,
            place,
            seen,
            people,
        });
        self.changes.send(work, move |_| {
            self.shell.tell(said);
            self.done.try_run(());
        });
    }
}

/// The question, over the dialog that it comes from.
#[component]
pub fn Question(passing: Passing) -> impl IntoView {
    let text = move || passing.asks().map(|ask| ask.text);
    let answers = move || {
        let answers = passing.asks()?.answers;
        let button = |(take, words): (Take, &'static str)| {
            view! {
                <button class="button" type="button" on:click=move |_| passing.answer(take)>
                    {words}
                </button>
            }
        };
        Some(answers.map(button).collect_view())
    };
    view! {
        <Dialog open=passing.open title="Before others can open it">
            <p>{text}</p>
            <div class="actions">{answers}</div>
        </Dialog>
    }
}
