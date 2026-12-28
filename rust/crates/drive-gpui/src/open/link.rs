//! How an open file stands with Google Drive: whether both sides are the same, what waits for
//! somebody, versions that are missing or in doubt, and where a copy came from.

use aulora_api::files::{DriveLink, Gap, LinkStep};
use aulora_client_files::link::{
    END, Ends, HAS_ENDED, Offer, Standing, asks_holder, depth, ends, gap_offers, offers, standing,
    turn,
};
use aulora_feature::UploadState;
use aulora_workspace::Route;

use super::*;
use crate::managing::frame;

/// Somebody has the bytes of a version that couldn't be fetched, and they are on their way.
pub(super) struct Supplying {
    link: Id,
    gap: i64,
    sending: Entity<aulora_feature::Sending>,
    _follows: Subscription,
}

/// The question whether this link is to end.
pub(super) struct EndingLink {
    link: Id,
    focus: FocusHandle,
    /// Somebody has said yes, and the server hasn't answered yet.
    act: Option<u64>,
}

fn stands(link: &DriveLink) -> (&'static str, bool) {
    match standing(link) {
        Standing::Synced => ("Linked to Google Drive. Both are kept the same.", false),
        Standing::Gaps => (
            "Linked to Google Drive. Some versions are missing or in doubt.",
            true,
        ),
        Standing::Waiting => (
            "The link to Google Drive has stopped until somebody looks at it.",
            true,
        ),
        Standing::Stopped => ("The link to Google Drive has ended.", false),
    }
}

fn step_words(step: &LinkStep) -> &'static str {
    match step {
        LinkStep::Retry => "Try again",
        LinkStep::Resume => "Go on",
        LinkStep::Approve { .. } => "Go on with these people",
        LinkStep::Review { .. } => "I have looked at it",
        LinkStep::Acknowledge { .. } => "Go on without it",
        LinkStep::Supply { .. } => "Upload the missing version",
        LinkStep::End { .. } => "End the link",
    }
}

impl FileView {
    pub(super) fn links(&self, sheet: &Sheet, account: &Account, cx: &Context<Self>) -> Vec<Div> {
        let Some(file) = sheet.file() else {
            return vec![];
        };
        let linked = sheet
            .links()
            .enumerate()
            .map(|(at, (id, link))| match link {
                Some(link) => self.link(at, id, link, file, account, cx),
                None => div().child(kit::note(
                    self.host.colors(cx),
                    self.id(&format!("link.{at}")),
                    "Linked to Google Drive. Loading how it stands…",
                )),
            });
        linked.chain(self.copied(sheet, cx)).collect()
    }

    fn copied(&self, sheet: &Sheet, cx: &Context<Self>) -> Option<Div> {
        let copy = sheet.copy_of()?;
        let now = self.files.read(cx).server_time(cx);
        let words = format!(
            "A copy of a Google document, fetched {}.",
            moment(copy.fetched_at, now, &self.zone)
        );
        let own = copy.google.clone().map(|google| {
            let host = self.host.clone();
            let open = self.press(
                "copy.open",
                "Open the document",
                true,
                cx,
                move |_, w, cx| {
                    if let Some(route) = route_to("google", &google) {
                        host.open(&route, Place::Here, w, cx);
                    }
                },
            );
            let may = sheet.file().is_some_and(|file| file.can_edit);
            let again = self.press("copy.again", "Fetch it again", may, cx, |this, _, cx| {
                let id = this.id.clone();
                this.act(cx, |drive, now| drive.refresh_copy(&id, now));
            });
            div().flex().flex_wrap().gap_2().child(again).child(open)
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(kit::note(self.host.colors(cx), self.id("copied"), words))
                .children(own),
        )
    }

    fn link(
        &self,
        at: usize,
        id: &Id,
        link: &DriveLink,
        file: &File,
        account: &Account,
        cx: &Context<Self>,
    ) -> Div {
        let colors = self.host.colors(cx);
        let (words, problem) = stands(link);
        let all = offers(link, file.can_edit);
        let approves = |offer: &Offer| matches!(offer, Offer::Step(LinkStep::Approve { .. }));
        let people = all.iter().any(approves).then(|| readers(file, account));
        let holder = asks_holder(link).map(|why| match &link.holder {
            Some(holder) => format!("{why} Ask {}.", account.lists.called(holder)),
            None => why.to_owned(),
        });
        // An ended link says nothing true about Drive any more.
        let history = (standing(link) != Standing::Stopped).then(|| depth(&link.history));
        let now = self.files.read(cx).server_time(cx);
        let waits = link.waiting_since;
        let waits = waits.map(|since| turn(&moment(since, now, &self.zone)));
        let copy = link.copy.as_ref().map(|copy| {
            format!(
                "Your version is in Google Drive as “{}”, beside the other one.",
                clean(&copy.name)
            )
        });
        let gaps = link.gaps.iter().filter(|gap| !gap.reviewed);
        let gaps = gaps.map(|gap| self.gap(at, id, gap, file, cx));
        let on_its_way = self.supplying.as_ref().filter(|it| it.link == *id);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(kit::status(
                colors,
                self.id(&format!("link.{at}")),
                words,
                problem,
            ))
            .children(waits.map(|it| kit::note(colors, self.id(&format!("link.{at}.waits")), it)))
            .children(link.reasons.iter().enumerate().map(|(nth, words)| {
                kit::paragraph(self.id(&format!("link.{at}.reason.{nth}")), words.clone())
            }))
            .children(link.notices.iter().enumerate().map(|(nth, words)| {
                let id = self.id(&format!("link.{at}.notice.{nth}"));
                kit::note(colors, id, words.clone())
            }))
            .children(people.map(|it| kit::paragraph(self.id(&format!("link.{at}.people")), it)))
            .children(holder.map(|it| kit::note(colors, self.id(&format!("link.{at}.holder")), it)))
            .children(
                history.map(|it| kit::note(colors, self.id(&format!("link.{at}.history")), it)),
            )
            .children(copy.map(|it| kit::note(colors, self.id(&format!("link.{at}.copy")), it)))
            .child(self.offered(&format!("link.{at}"), id, all, cx))
            .children(ends(link).map(|asked| self.end(at, id, asked, cx)))
            .children(gaps)
            .children(on_its_way.map(|_| {
                let id = self.id(&format!("link.{at}.sending"));
                kit::status(colors, id, "Uploading the missing version…", false)
            }))
    }

    /// The button, or the question once somebody has pressed it. It says what is open now, and
    /// that is what goes with the answer.
    fn end(&self, at: usize, link: &Id, asked: Ends, cx: &Context<Self>) -> AnyElement {
        let online = self.files.read(cx).drive(cx).is_some_and(Drive::is_online);
        let name = format!("link.{at}.end");
        let own = self.ending.as_ref().filter(|own| own.link == *link);
        let Some(own) = own else {
            let link = link.clone();
            let begin = self.press(&name, END, online, cx, move |this, _, cx| {
                this.ask_to_end(link.clone(), cx);
            });
            return div().flex().child(begin).into_any_element();
        };
        let step = asked.step();
        let ready = online && own.act.is_none();
        let end = self.press(
            &format!("{name}.yes"),
            asked.end,
            ready,
            cx,
            move |this, _, cx| {
                this.end_link(step.clone(), cx);
            },
        );
        let keep = self.press(
            &format!("{name}.no"),
            asked.keep,
            true,
            cx,
            |this, _, cx| {
                this.keep_link(cx);
            },
        );
        let text = asked.text.into_iter().enumerate();
        let text =
            text.map(|(nth, words)| kit::paragraph(self.id(&format!("{name}.{nth}")), words));
        let colors = self.host.colors(cx);
        frame(
            colors,
            self.id(&name),
            "End the link to Google Drive",
            &own.focus,
        )
        .children(text)
        .child(div().flex().flex_wrap().gap_2().child(end).child(keep))
        .into_any_element()
    }

    fn ask_to_end(&mut self, link: Id, cx: &mut Context<Self>) {
        let id = self.id.clone();
        self.call(cx, |drive, now| drive.look_at_link(&id, &link, now));
        let focus = cx.focus_handle();
        self.next = Some(focus.clone());
        self.ending = Some(EndingLink {
            link,
            focus,
            act: None,
        });
        self.said = None;
        cx.notify();
    }

    fn end_link(&mut self, step: LinkStep, cx: &mut Context<Self>) {
        let (id, files) = (self.id.clone(), self.files.clone());
        let Some(own) = &mut self.ending else { return };
        let link = own.link.clone();
        own.act = files.update(cx, |files, cx| {
            files.with(cx, |drive, now| drive.decide_link(&id, &link, step, now))
        });
        self.acts.extend(own.act);
        self.said = None;
        // The question goes with the link, and the answer can come after that.
        self.next = Some(self.focus.clone());
        cx.notify();
    }

    /// Somebody else has ended it meanwhile. Nothing is left to be asked.
    pub(super) fn follow_links(&mut self, cx: &App) {
        let there = |own: &EndingLink| {
            let sheet = self.sheet(cx);
            sheet.is_some_and(|sheet| sheet.links().any(|(id, _)| *id == own.link))
        };
        if self
            .ending
            .as_ref()
            .is_some_and(|own| own.act.is_none() && !there(own))
        {
            self.ending = None;
        }
    }

    /// Whether the question has the keyboard.
    pub(super) fn asks_to_end(&self, w: &Window, cx: &Context<Self>) -> bool {
        let own = self.ending.as_ref();
        own.is_some_and(|own| own.focus.contains_focused(w, cx))
    }

    pub(super) fn keep_link(&mut self, cx: &mut Context<Self>) {
        self.ending = None;
        self.next = Some(self.focus.clone());
        cx.notify();
    }

    /// The server has answered. If something else was open by then, the question stays and says so.
    pub(super) fn has_ended(&mut self, act: u64, done: bool) {
        let Some(own) = self.ending.as_mut().filter(|own| own.act == Some(act)) else {
            return;
        };
        own.act = None;
        if done {
            self.ending = None;
            self.next = Some(self.focus.clone());
            self.said = Some((HAS_ENDED.into(), false));
        }
    }

    fn gap(&self, at: usize, link: &Id, gap: &Gap, file: &File, cx: &Context<Self>) -> Div {
        let name = format!("link.{at}.gap.{}", gap.id);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(kit::paragraph(
                self.id(&format!("{name}.why")),
                gap.detail.clone(),
            ))
            .child(self.offered(&name, link, gap_offers(gap, file.can_edit), cx))
    }

    fn offered(&self, name: &str, link: &Id, all: Vec<Offer>, cx: &Context<Self>) -> Div {
        let online = self.files.read(cx).drive(cx).is_some_and(Drive::is_online);
        let buttons = all.into_iter().enumerate().map(|(at, offer)| {
            let (name, link) = (format!("{name}.{at}"), link.clone());
            match offer {
                Offer::Step(step) => {
                    self.press(&name, step_words(&step), online, cx, move |this, _, cx| {
                        let (id, link, step) = (this.id.clone(), link.clone(), step.clone());
                        this.act(cx, |drive, now| drive.decide_link(&id, &link, step, now));
                    })
                }
                Offer::Pick => {
                    let host = self.host.clone();
                    let words = "Pick it in Google Drive again";
                    self.press(&name, words, online, cx, move |_, w, cx| {
                        if let Ok(route) = Route::home("connections") {
                            host.open(&route, Place::Here, w, cx);
                        }
                    })
                }
                Offer::Supply { gap } => {
                    let free = online && self.supplying.is_none();
                    let words = "Upload the missing version";
                    self.press(&name, words, free, cx, move |this, _, cx| {
                        this.supply(link.clone(), gap, cx);
                    })
                }
            }
        });
        div().flex().flex_wrap().gap_2().children(buttons)
    }

    /// Someone chooses the file with the bytes of a version that couldn't be fetched.
    fn supply(&mut self, link: Id, gap: i64, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Upload".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let sent = this.update(cx, |this, cx| {
                this.files
                    .update(cx, |files, cx| files.send_alone(path, cx))
            });
            let Ok(sent) = sent else { return };
            let sent = sent.await;
            let _ = this.update(cx, |this, cx| {
                match sent {
                    Ok(sending) => {
                        let follows = cx.observe(&sending, |this, _, cx| this.supplied(cx));
                        this.supplying = Some(Supplying {
                            link,
                            gap,
                            sending,
                            _follows: follows,
                        });
                    }
                    Err(why) => this.said = Some((why.into(), true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn supplied(&mut self, cx: &mut Context<Self>) {
        let Some(own) = &self.supplying else { return };
        match own.sending.read(cx).state().clone() {
            UploadState::Going | UploadState::Waiting => return,
            UploadState::There(upload) => {
                let (id, link, gap) = (self.id.clone(), own.link.clone(), own.gap);
                let step = LinkStep::Supply { gap, upload };
                self.act(cx, |drive, now| drive.decide_link(&id, &link, step, now));
            }
            UploadState::Failed(why) => self.said = Some((why.into(), true)),
        }
        self.supplying = None;
        cx.notify();
    }
}
