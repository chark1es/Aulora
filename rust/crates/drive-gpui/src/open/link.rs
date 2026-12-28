//! How an open file stands with Google Drive: whether both sides are the same, what waits for
//! somebody, versions that are missing or in doubt, and where a copy came from.

use aulora_api::files::{DriveLink, File, FilePlace, Gap, LinkStep};
use aulora_client_files::link::{Offer, Standing, gap_offers, offers, standing};
use aulora_feature::UploadState;
use aulora_workspace::Route;

use super::*;

/// Somebody has the bytes of a version that couldn't be fetched, and they are on their way.
pub(super) struct Supplying {
    link: Id,
    gap: i64,
    sending: Entity<aulora_feature::Sending>,
    _follows: Subscription,
}

fn stands(link: &DriveLink) -> (&'static str, bool) {
    match standing(link) {
        Standing::Synced => ("Linked to Google Drive. Both are kept the same.", false),
        Standing::Gaps => (
            "Linked to Google Drive. Some versions are missing or in doubt.",
            true,
        ),
        Standing::Waiting => ("The link to Google Drive waits for you.", true),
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
        let purge = link.early_purge.then(|| {
            "The next upload can make Google Drive delete old versions of this file earlier than \
             usual."
                .to_owned()
        });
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
            .children(link.reasons.iter().enumerate().map(|(nth, words)| {
                kit::paragraph(self.id(&format!("link.{at}.reason.{nth}")), words.clone())
            }))
            .children(link.notices.iter().enumerate().map(|(nth, words)| {
                let id = self.id(&format!("link.{at}.notice.{nth}"));
                kit::note(colors, id, words.clone())
            }))
            .children(people.map(|it| kit::paragraph(self.id(&format!("link.{at}.people")), it)))
            .children(purge.map(|it| kit::note(colors, self.id(&format!("link.{at}.purge")), it)))
            .children(copy.map(|it| kit::note(colors, self.id(&format!("link.{at}.copy")), it)))
            .child(self.offered(&format!("link.{at}"), id, all, cx))
            .children(gaps)
            .children(on_its_way.map(|_| {
                let id = self.id(&format!("link.{at}.sending"));
                kit::status(colors, id, "Uploading the missing version…", false)
            }))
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

/// Who can use a file now, for somebody who says that it may go on with them.
fn readers(file: &File, account: &Account) -> String {
    let place = match &file.place {
        FilePlace::Private => None,
        FilePlace::Channel(id) => {
            let title = account.lists.channel(id).map(|it| account.lists.title(it));
            let title = title.unwrap_or_else(|| "a channel".into());
            Some(format!("everybody in {title}"))
        }
    };
    let owner = std::iter::once(&file.owner).chain(file.people.iter().map(|it| &it.user));
    let people = owner.map(|id| account.lists.called(id).to_owned());
    let all: Vec<String> = people.chain(place).collect();
    format!("These can use it now: {}.", all.join(", "))
}
