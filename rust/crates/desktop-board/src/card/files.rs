//! What is on a card besides its texts: files, and links to other things.

use std::{path::PathBuf, rc::Rc};

use aulora_api::{
    access::Addon,
    board::{Card, Link, LinkKind, github_link},
};
use aulora_boards::{Added, FileInfo, Going, github_name};
use aulora_client_board::Change;
use aulora_client_files::words::{clean, size};
use aulora_local_files::{REMOVE, SEND, WARNING};
use aulora_ui_gpui::kit::{self, Kind};
use aulora_workspace::Route;
use gpui::{
    App, Context, Div, PathPromptOptions, PromptButton, PromptLevel, SharedString, Window,
    prelude::*,
};

use super::CardView;
use crate::{
    Chosen, FromGitHub,
    desk::{col, row},
    model::{Said, Saving},
};

const NO_DIALOG: &str = "The dialog for files couldn’t be opened.";
const NOT_A_LINK: &str = "Use the address of a repository, an issue or a pull request there.";

/// How far a file is, and whether that is a problem.
fn state(one: &Added) -> (String, bool) {
    match &one.going {
        Going::Preparing => ("Getting ready…".into(), false),
        Going::Asks => (WARNING.into(), true),
        Going::Sending { done, all, waits } => {
            let word = if *waits { "Waiting" } else { "Sending" };
            (format!("{word}, {} of {}", size(*done), size(*all)), false)
        }
        Going::There => ("Sent".into(), false),
        Going::Failed(why) => (why.clone(), true),
    }
}

fn saving(how: &Saving) -> (SharedString, bool) {
    match how {
        Saving::Going { done, all } => {
            let words = format!("Saving, {} of {}", size(*done), size(*all));
            (words.into(), false)
        }
        Saving::Done => ("Saved".into(), false),
        Saving::Failed(why) => (why.clone(), true),
    }
}

/// Where downloads go, unless someone chooses another place.
fn downloads() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let home = PathBuf::from(home.unwrap_or_default());
    let downloads = home.join("Downloads");
    if downloads.is_dir() { downloads } else { home }
}

impl CardView {
    fn may_attach(&self, cx: &App) -> bool {
        let now = self.desk.now(cx);
        self.desk.boards(cx).is_some_and(|boards| {
            let may = boards.may_card(&self.id, now, |rights, card| rights.attach(card));
            may.is_ok()
        })
    }

    pub(super) fn attach(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let id = self.id.clone();
        self.desk
            .model
            .update(cx, |model, cx| model.attach(&id, paths, cx));
    }

    fn choose_files(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Add".into()),
        });
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update(cx, |this, cx| match chosen {
                Ok(Ok(Some(paths))) => this.attach(paths, cx),
                Ok(Err(_)) => this.tell(NO_DIALOG, cx),
                // Nobody chose anything.
                Ok(Ok(None)) | Err(_) => {}
            });
        })
        .detach();
    }

    fn tell(&self, why: &str, cx: &mut Context<Self>) {
        let said = Said(aulora_boards::Say::Tell(why.to_owned()));
        self.desk.model.update(cx, |_, cx| cx.emit(said));
    }

    /// Asks where a file should be, and saves it there.
    fn save_as(&mut self, file: FileInfo, cx: &mut Context<Self>) {
        let name = clean(file.name.as_deref().unwrap_or_default());
        let chosen = cx.prompt_for_new_path(&downloads(), Some(&name));
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update(cx, |this, cx| match chosen {
                Ok(Ok(Some(target))) => {
                    let model = this.desk.model.clone();
                    model.update(cx, |model, cx| model.save(&file, target, cx));
                }
                Ok(Err(_)) => this.tell(NO_DIALOG, cx),
                Ok(Ok(None)) | Err(_) => {}
            });
        })
        .detach();
    }

    fn ask_to_detach(&self, file: FileInfo, w: &mut Window, cx: &mut Context<Self>) {
        let answers = [PromptButton::cancel("Cancel"), PromptButton::new("Remove")];
        let answer = w.prompt(
            PromptLevel::Warning,
            "Remove this file from the card?",
            Some("It is deleted if no other card has it."),
            &answers,
            cx,
        );
        cx.spawn(async move |this, cx| {
            if matches!(answer.await, Ok(1)) {
                let _ = this.update(cx, |this, cx| {
                    let (desk, id) = (this.desk.clone(), this.id.clone());
                    desk.with(cx, |boards, now| boards.detach(&id, &file.id, now));
                });
            }
        })
        .detach();
    }

    pub(super) fn files(&self, card: &Card, cx: &Context<Self>) -> Div {
        let colors = self.desk.colors(cx);
        let edits = self.edits(cx).is_ok();
        let sheet = self.sheet(cx);
        let model = self.desk.model.read(cx);
        let there = card.files.iter().map(|id| {
            let about = sheet.and_then(|sheet| sheet.file(id));
            let control = |part: &str| self.desk.id(&format!("file.{part}.{id}"));
            let Some(about) = about else {
                let Some(why) = sheet.and_then(|sheet| sheet.file_problem()) else {
                    return col().child(kit::note(colors, control("loading"), "Loading a file…"));
                };
                let words = format!("A file couldn’t be loaded. {why}");
                let again = kit::button(colors, control("again"), "Try again", Kind::Other, true);
                return col()
                    .gap_1()
                    .child(kit::status(colors, control("problem"), words, true))
                    .child(row().child(again.on_click(cx.listener(|this, _, _, cx| {
                        let (desk, id) = (this.desk.clone(), this.id.clone());
                        desk.with(cx, |boards, now| boards.look_again(&id, now));
                    }))));
            };
            let Some(about) = about else {
                return col().child(kit::note(
                    colors,
                    control("gone"),
                    "This file isn’t there any more.",
                ));
            };
            let name = clean(about.name.as_deref().unwrap_or_default());
            let how = model.saving(id);
            let busy = matches!(how, Some(Saving::Going { .. }));
            let all = format!("{name}, {}", size(about.size));
            let (own, gone) = (about.clone(), about.clone());
            let status = how
                .map(saving)
                .map(|(words, problem)| kit::status(colors, control("state"), words, problem));
            col()
                .w_full()
                .child(
                    row()
                        .w_full()
                        .gap_2()
                        .child(
                            kit::paragraph(control("name"), all)
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .child(
                            kit::button(colors, control("save"), "Save", Kind::Quiet, !busy)
                                .aria_label(format!("Save {name} on this computer"))
                                .when(!busy, |x| {
                                    x.on_click(cx.listener(move |this, _, _, cx| {
                                        this.save_as(own.clone(), cx);
                                    }))
                                }),
                        )
                        .when(edits, |x| {
                            x.child(
                                kit::button(colors, control("remove"), "Remove", Kind::Quiet, true)
                                    .aria_label(format!("Remove {name} from the card"))
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.ask_to_detach(gone.clone(), w, cx);
                                    })),
                            )
                        }),
                )
                .children(status)
        });
        let there: Vec<Div> = there.collect();
        let coming = self.desk.boards(cx).map(|boards| boards.uploads(&self.id));
        let coming = coming.unwrap_or_default();
        let nothing = there.is_empty() && coming.is_empty();
        let coming = coming.iter().map(|one| self.coming(one, cx));
        let coming: Vec<Div> = coming.collect();
        self.section("files", "Files")
            .when(nothing, |x| {
                let id = self.desk.id("files.none");
                x.child(kit::note(colors, id, "No files."))
            })
            .children(there)
            .children(coming)
            .when(self.may_attach(cx), |x| {
                x.child(
                    row().child(
                        kit::button(
                            colors,
                            self.desk.id("card.attach"),
                            "Add files",
                            Kind::Other,
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.choose_files(cx))),
                    ),
                )
            })
    }

    /// A file on its way to the card.
    fn coming(&self, one: &Added, cx: &Context<Self>) -> Div {
        let colors = self.desk.colors(cx);
        let (words, problem) = state(one);
        let asks = one.going == Going::Asks;
        let stop = match (asks, problem) {
            (true, _) => REMOVE,
            (false, true) => "Discard",
            (false, false) => "Stop",
        };
        let (file, name) = (one.file, clean(&one.name));
        let id = |part: &str| self.desk.id(&format!("coming.{part}.{file}"));
        let button = |part: &str, words: &'static str| {
            kit::button(colors, id(part), words, Kind::Quiet, true)
                .aria_label(format!("{words} {name}"))
        };
        row()
            .w_full()
            .flex_wrap()
            .gap_2()
            .child(
                kit::paragraph(id("name"), name.clone())
                    .min_w_0()
                    .truncate(),
            )
            .child(kit::status(colors, id("state"), words, problem))
            .when(asks, |x| {
                x.child(
                    button("anyway", SEND).on_click(cx.listener(move |this, _, _, cx| {
                        let desk = this.desk.clone();
                        desk.with(cx, |boards, now| boards.send_anyway(file, now));
                    })),
                )
            })
            .when(problem && !asks, |x| {
                x.child(button("again", "Try again").on_click(cx.listener(
                    move |this, _, _, cx| {
                        let desk = this.desk.clone();
                        desk.with(cx, |boards, now| boards.retry(file, now));
                    },
                )))
            })
            .child(
                button("stop", stop).on_click(cx.listener(move |this, _, _, cx| {
                    let desk = this.desk.clone();
                    desk.with(cx, |boards, now| boards.stop(file, now));
                })),
            )
    }

    // Links.

    pub(super) fn add_link(&mut self, cx: &mut Context<Self>) {
        let url = self.link.value(cx).trim().to_owned();
        if url.is_empty() {
            return;
        }
        if github_link(&url).is_none() {
            self.link_problem = Some(NOT_A_LINK);
            return cx.notify();
        }
        let link = self.link.clone();
        link.set_value("", cx);
        self.change(Change::GithubLink(url, true), cx);
    }

    /// Whether something can be chosen from GitHub here.
    fn has_github(&self, cx: &App) -> bool {
        let account = self.desk.model.read(cx).access().workspace(cx);
        let about = account.and_then(|account| account.lists.workspace());
        cx.has_global::<FromGitHub>()
            && about.is_some_and(|about| about.addons.contains(&Addon::Github))
    }

    fn choose_link(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self.chooser.take().is_some() {
            return;
        }
        let this = cx.weak_entity();
        let chosen: Chosen = Rc::new(move |url, _, cx| {
            let _ = this.update(cx, |this, cx| {
                this.chooser = None;
                this.change(Change::GithubLink(url, true), cx);
                cx.notify();
            });
        });
        let host = self.desk.host.clone();
        self.chooser = cx.update_global::<FromGitHub, _>(|from, cx| (from.0)(&host, chosen, cx));
        if self.chooser.is_none() {
            self.link_problem = Some("Connect your GitHub account first, in Connected accounts.");
        }
    }

    /// What it points to, and where that is. It never says more than this person knows from
    /// elsewhere, because they may not be allowed to see it.
    fn target(&self, link: &Link, cx: &App) -> (String, Option<Route>, Option<String>) {
        let id = link.id.as_str();
        let object = |feature, kind, id: &str| Route::object(feature, kind, id).ok();
        match link.kind {
            LinkKind::Channel => {
                let account = self.desk.model.read(cx).access().workspace(cx);
                let name = account.and_then(|account| {
                    let channel = account.lists.channel(&link.id)?;
                    Some(account.lists.title(channel))
                });
                let name = name.unwrap_or_else(|| "A channel".to_owned());
                (name, object("chat", "channel", id), None)
            }
            LinkKind::Message => {
                let channel = link.within.as_ref();
                let route = channel.and_then(|it| object("chat", "channel", it.as_str()));
                ("A message".into(), route, Some(id.to_owned()))
            }
            LinkKind::Meeting => ("A meeting".into(), object("meetings", "meeting", id), None),
            LinkKind::Note => ("A note".into(), object("notes", "note", id), None),
            LinkKind::Card => {
                let known = self.desk.boards(cx).and_then(|boards| {
                    let whole = boards.card(&link.id).and_then(|sheet| sheet.card());
                    let board = self.card(cx).and_then(|card| boards.board(&card.board));
                    let here = board.and_then(|board| board.card(&link.id));
                    whole.map(|card| &card.summary).or(here)
                });
                let name = known.map(|card| crate::board::title(card).to_string());
                let name = name.unwrap_or_else(|| "Another card".to_owned());
                (name, crate::route("card", &link.id), None)
            }
            LinkKind::Drive => ("A file in Drive".into(), object("drive", "file", id), None),
        }
    }

    pub(super) fn links(&self, card: &Card, w: &Window, cx: &Context<Self>) -> Option<Div> {
        let edits = self.edits(cx).is_ok();
        if !edits && card.github_links.is_empty() && card.links.is_empty() {
            return None;
        }
        let colors = self.desk.colors(cx);
        let line = |at: usize, name: String, open: gpui::Stateful<Div>, change: Change| {
            let id = self.desk.id(&format!("link.remove.{at}"));
            row()
                .w_full()
                .gap_2()
                .child(open.flex_1().min_w_0().justify_start())
                .when(edits, |x| {
                    x.child(
                        kit::button(colors, id, "Remove", Kind::Quiet, true)
                            .aria_label(format!("Remove the link to {name}"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.change(change.clone(), cx);
                            })),
                    )
                })
        };
        let open = |at: usize, name: &str| {
            let id = self.desk.id(&format!("link.open.{at}"));
            kit::button(colors, id, name.to_owned(), Kind::Quiet, true)
        };
        let github = card.github_links.iter().enumerate().map(|(at, url)| {
            let name = github_name(url);
            let (host, address) = (self.desk.host.clone(), url.clone());
            let button = open(at, &name)
                .aria_label(format!("{name} on GitHub"))
                .on_click(move |_, _, cx| host.open_external(&address, cx));
            line(at, name, button, Change::GithubLink(url.clone(), false))
        });
        let github: Vec<Div> = github.collect();
        let first = github.len();
        let inside = card.links.iter().enumerate().map(|(at, link)| {
            let at = first + at;
            let (name, route, place) = self.target(link, cx);
            let host = self.desk.host.clone();
            let button = open(at, &name).when_some(route, |x, route| {
                x.on_click(move |event, w, cx| {
                    let to = crate::desk::place_of(event, cx);
                    match &place {
                        Some(place) => host.open_at(&route, place, to, w, cx),
                        None => host.open(&route, to, w, cx),
                    }
                })
            });
            line(at, name, button, Change::Link(link.clone(), false))
        });
        let inside: Vec<Div> = inside.collect();
        let ready = !self.link.value(cx).trim().is_empty();
        let new = edits.then(|| {
            col()
                .w_full()
                .gap_2()
                .child(
                    row()
                        .items_end()
                        .gap_2()
                        .child(
                            col()
                                .flex_1()
                                .min_w_0()
                                .child(self.link.show(colors, w, cx)),
                        )
                        .child(
                            kit::button(
                                colors,
                                self.desk.id("link.add"),
                                "Link it",
                                Kind::Other,
                                ready,
                            )
                            .when(ready, |x| {
                                x.on_click(cx.listener(|this, _, _, cx| this.add_link(cx)))
                            }),
                        ),
                )
                .child(kit::note(
                    colors,
                    self.desk.id("link.note"),
                    "Everyone who sees this board sees the address.",
                ))
                .when(self.has_github(cx), |x| {
                    let open = self.chooser.is_some();
                    let words = if open {
                        "Close the choice"
                    } else {
                        "Choose from GitHub"
                    };
                    let id = self.desk.id("link.choose");
                    x.child(
                        row().child(
                            kit::button(colors, id, words, Kind::Other, true)
                                .aria_expanded(open)
                                .on_click(cx.listener(|this, _, _, cx| this.choose_link(cx))),
                        ),
                    )
                })
                .children(self.chooser.clone())
                .children(
                    self.link_problem
                        .map(|why| kit::status(colors, self.desk.id("link.problem"), why, true)),
                )
        });
        Some(
            self.section("links", "Links")
                .children(github)
                .children(inside)
                .children(new),
        )
    }
}
