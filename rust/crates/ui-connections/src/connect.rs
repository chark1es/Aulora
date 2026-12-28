//! The page for accounts at other services: connecting, what each may do, and taking it back.
//! For an owner, also how this server is set up for them.

use aulora_api::{
    Code,
    connections::{Connection, Service, Setup, SetupLevel, Source, State},
};
use aulora_client_connections::{
    connect::{Offer, about, confirm, goes, name, offers, stand},
    words::count,
};
use aulora_connections::{Goal, Services, Stage};
use aulora_ui_gpui::{
    Field,
    features::Host,
    kit::{self, Kind},
};
use gpui::{Context, Div, Entity, FocusHandle, Focusable, Subscription, Window, prelude::*};

use crate::{
    model::{Model, press},
    parts::{Age, Look, OfAccount, find_account, line, stack},
};

pub struct ConnectView {
    model: Option<Entity<Model>>,
    host: Host,
    focus: FocusHandle,
    /// The service that someone wants to disconnect, until they have confirmed it.
    leaves: Option<Service>,
    /// For the registration of a GitHub App.
    organization: Field,
    _follows: Option<Subscription>,
}

/// Names a control for a service.
fn key(service: Service) -> &'static str {
    match service {
        Service::Github => "github",
        Service::GoogleCalendar => "calendar",
        Service::GoogleDrive => "drive",
    }
}

impl ConnectView {
    pub fn new(host: Host, cx: &mut Context<Self>) -> Self {
        Self {
            organization: Field::line(
                host.control_id("connect.organization"),
                "Organization at GitHub, or nothing for your own account",
                cx,
            ),
            focus: cx.focus_handle().tab_stop(true),
            leaves: None,
            _follows: None,
            model: None,
            host,
        }
    }

    fn leave(&mut self, service: Service, cx: &mut Context<Self>) {
        self.leaves = Some(service);
        if let Some(model) = self
            .model
            .as_ref()
            .filter(|_| service == Service::GoogleDrive)
        {
            model.update(cx, |model, cx| model.drive(cx, Services::open_affected));
        }
        cx.notify();
    }

    /// Asks once more, with everything that goes.
    fn leaving(
        &self,
        look: &Look,
        model: &Entity<Model>,
        services: &Services,
        service: Service,
        cx: &Context<Self>,
    ) -> Div {
        let affected = services.links().affected();
        let drive = service == Service::GoogleDrive;
        let links = affected.get().filter(|_| drive);
        let ready = !drive || (links.is_some() && !affected.is_loading());
        let reviewed: Vec<_> = links
            .into_iter()
            .flatten()
            .map(|one| one.link.to_string())
            .collect();
        let more = links.filter(|links| !links.is_empty()).map(|links| {
            let unsent = links
                .iter()
                .filter(|one| one.unsent || one.uncertain)
                .count();
            let mut words = format!(
                "{} in Aulora will no longer be linked to Google Drive.",
                count(links.len() as u64, "file", "files")
            );
            if unsent > 0 {
                let some = count(unsent as u64, "file has", "files have");
                words.push_str(&format!(" {some} changes that Drive may not have yet."));
            }
            look.text("leave.links", words)
        });
        let id = key(service);
        let disconnect = if ready {
            look.button(&format!("{id}.leave.yes"), "Disconnect", Kind::Main, {
                let press = press(model, move |services, accounts, now| {
                    services.disconnect(accounts, service, reviewed.clone(), now)
                });
                let this = cx.weak_entity();
                move |event: &gpui::ClickEvent, w: &mut Window, cx: &mut gpui::App| {
                    press(event, w, cx);
                    let _ = this.update(cx, |this, cx| {
                        this.leaves = None;
                        cx.notify();
                    });
                }
            })
        } else {
            look.waiting(&format!("{id}.leave.yes"), "Disconnect")
        };
        let keep = look.button(
            &format!("{id}.leave.no"),
            "Keep it",
            Kind::Other,
            cx.listener(|this, _, _, cx| {
                this.leaves = None;
                cx.notify();
            }),
        );
        stack()
            .child(look.text("leave.goes", goes(service)))
            .children(more)
            .when(!ready, |x| {
                x.child(look.status(
                    &format!("{id}.leave.wait"),
                    "Looking which files this ends…",
                ))
            })
            .child(line().child(disconnect).child(keep))
    }

    fn service(
        &self,
        look: &Look,
        model: &Entity<Model>,
        services: &Services,
        one: &Connection,
        cx: &Context<Self>,
    ) -> Div {
        let (service, id) = (one.service, key(one.service));
        let links = services.links();
        let offset = model.read(cx).offset();
        let now = model.read(cx).access().server_time(cx);
        let ending = links.is_ending(service);
        let busy = ending || *links.stage() != Stage::Idle;
        let offers = offers(one);
        let wants = offers.iter().find_map(|offer| offer.access());
        let buttons = offers.into_iter().map(|offer| {
            let name = format!("{id}.{}", offer.button());
            match offer.access() {
                _ if busy => look.waiting(&name, offer.button()),
                None => look.button(
                    &name,
                    offer.button(),
                    Kind::Other,
                    cx.listener(move |this, _, _, cx| this.leave(service, cx)),
                ),
                Some(access) => {
                    let kind = match offer {
                        Offer::Connect(_) => Kind::Main,
                        _ => Kind::Other,
                    };
                    let press = press(model, move |services, accounts, now| {
                        services.connect(accounts, service, access, now)
                    });
                    look.button(&name, offer.button(), kind, press)
                }
            }
        });
        let buttons: Vec<_> = buttons.collect();
        let leaves = self.leaves == Some(service) && one.id.is_some() && !ending;
        stack()
            .child(kit::section(look.id(&format!("{id}.title")), name(service)))
            .child(look.status(&format!("{id}.stand"), stand(one, now, &offset)))
            .children(wants.map(|access| look.text(&format!("{id}.about"), about(service, access))))
            .when(ending, |x| {
                x.child(look.status(&format!("{id}.ending"), "Disconnecting…"))
            })
            .map(|x| {
                if leaves {
                    x.child(self.leaving(look, model, services, service, cx))
                } else {
                    x.child(line().children(buttons))
                }
            })
    }

    /// How far someone is with the browser.
    fn stage(&self, look: &Look, model: &Entity<Model>, stage: &Stage) -> Option<Div> {
        let cancel = |words: &'static str| {
            look.button("cancel", words, Kind::Other, press(model, Services::cancel))
        };
        let wait = |words: &'static str| stack().child(look.status("stage", words));
        Some(match stage {
            Stage::Idle => return None,
            Stage::Starting(_) => wait("Opening your browser…").child(cancel("Cancel")),
            Stage::Away(Goal::App) => wait(
                "Go on in your browser. Aulora asks GitHub for an app there, and you confirm it.",
            )
            .child(cancel("Cancel")),
            Stage::Away(_) => wait("Go on in your browser. When you’re done, you come back here.")
                .child(cancel("Cancel")),
            Stage::Collecting(_) => wait("Looking whose account it is…").child(cancel("Cancel")),
            Stage::Settling(_) => wait("Connecting…"),
            Stage::Asks(pending) => {
                let yes = press(model, Services::agree);
                stack()
                    .child(look.problem("confirm", confirm(pending)))
                    .child(
                        line()
                            .child(look.button("agree", "Connect", Kind::Main, yes))
                            .child(cancel("Use another account")),
                    )
            }
        })
    }

    /// For owners: what this server has.
    fn setup(&self, look: &Look, model: &Entity<Model>, one: &Setup) -> Div {
        let id = key(one.service);
        let words = match one.level {
            SetupLevel::Ready => "Ready",
            SetupLevel::Incomplete => "Incomplete",
            SetupLevel::Off => "Not set up",
        };
        let missing = (!one.missing.is_empty()).then(|| {
            look.note(
                &format!("{id}.setup.missing"),
                format!("Not set: {}", one.missing.join(", ")),
            )
        });
        let manage = one.manage_url.clone().map(|url| {
            let host = self.host.clone();
            look.button(
                &format!("{id}.setup.manage"),
                "Open its settings at GitHub",
                Kind::Quiet,
                move |_, _, cx| host.open_external(&url, cx),
            )
        });
        let registered = one.source == Some(Source::Registered);
        let remove = registered.then(|| {
            let press = press(model, Services::remove_app);
            look.button(
                &format!("{id}.setup.remove"),
                "Forget this app",
                Kind::Other,
                press,
            )
        });
        stack()
            .child(look.text(
                &format!("{id}.setup"),
                format!("{}: {words}", name(one.service)),
            ))
            .child(look.note(&format!("{id}.setup.detail"), one.detail.clone()))
            .children(missing)
            .child(look.note(
                &format!("{id}.setup.address"),
                format!("Address for the service: {}", one.callback),
            ))
            .children(registered.then(|| {
                look.note(
                    "setup.forget",
                    "If Aulora forgets it, everyone has to connect GitHub again. Delete the \
                         app at GitHub too.",
                )
            }))
            .child(line().children(manage).children(remove))
    }

    fn register(&self, look: &Look, model: &Entity<Model>, w: &Window, cx: &Context<Self>) -> Div {
        let (field, model) = (self.organization.clone(), model.clone());
        let go = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut gpui::App| {
            let organization = field.value(cx).trim().to_owned();
            let organization = (!organization.is_empty()).then_some(organization);
            model.update(cx, |model, cx| {
                model.drive(cx, |services, accounts, now| {
                    services.register_app(accounts, organization, now)
                });
            });
        };
        stack()
            .child(look.text(
                "register.about",
                "GitHub needs an app of this server. You can register one with two presses, one \
                 here and one at GitHub.",
            ))
            .child(self.organization.show(look.colors, w, cx))
            .child(line().child(look.button("register", "Register a GitHub App", Kind::Other, go)))
    }
}

/// Whether the person owns the workspace. The server decides it again.
fn is_owner(model: &Model, cx: &gpui::App) -> bool {
    let account = model.access().workspace(cx);
    let me = account.and_then(|account| account.lists.me());
    me.is_some_and(|me| me.owner)
}

impl OfAccount for ConnectView {
    fn host(&self) -> &Host {
        &self.host
    }
    fn model(&self) -> Option<&Entity<Model>> {
        self.model.as_ref()
    }
    fn attach(&mut self, model: Entity<Model>, cx: &mut Context<Self>) {
        self._follows = Some(cx.observe(&model, |_, _, cx| cx.notify()));
        // Whoever opens this page wants to see how things are now.
        let owner = is_owner(model.read(cx), cx);
        model.update(cx, |model, cx| {
            model.drive(cx, Services::refresh_links);
            if owner {
                model.drive(cx, Services::open_setup);
            }
        });
        self.model = Some(model);
    }
}

impl Focusable for ConnectView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ConnectView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let missing = find_account(self, cx);
        let look = Look::new(&self.host, "connect", cx);
        let page = kit::page(look.id("page"), "Connected accounts").track_focus(&self.focus);
        let column = kit::column().child(kit::title(look.id("title"), "Connected accounts"));
        let model = self.model.clone();
        let Some(model) = model else {
            return page.child(column.child(look.text("missing.account", missing)));
        };
        let read = model.read(cx);
        let Some(services) = read.services(cx) else {
            return page.child(column.child(look.text("missing.account", missing)));
        };
        let (offset, now) = (read.offset(), read.access().server_time(cx));
        let links = services.links();
        let problem = links.problem().map(|failure| {
            let words = match failure.code {
                Code::ConfirmRequired => {
                    "Confirm that it’s you first, in the settings under your account. Then try \
                     again."
                }
                _ => failure.message.as_str(),
            };
            look.problem("problem", words.to_owned())
        });
        let age = Age::of(links.all()).words(services.is_online(), now, &offset);
        let all: Vec<_> = links
            .all()
            .get()
            .into_iter()
            .flatten()
            // Nobody can do anything about these.
            .filter(|one| one.state != State::Unavailable || one.id.is_some())
            .map(|one| self.service(&look, &model, services, one, cx))
            .collect();
        let nothing = links.all().get().is_some() && all.is_empty();
        let owner = is_owner(read, cx);
        let setup = links.setup().get().filter(|_| owner).map(|setup| {
            let github = setup.iter().find(|one| one.service == Service::Github);
            let free = github.is_some_and(|one| one.level == SetupLevel::Off);
            let all: Vec<_> = setup
                .iter()
                .map(|one| self.setup(&look, &model, one))
                .collect();
            stack()
                .child(kit::section(look.id("setup"), "For owners: this server"))
                .children(all)
                .when(free, |x| x.child(self.register(&look, &model, w, cx)))
        });
        page.child(
            column
                .children(look.notice(&model, cx))
                .children(problem)
                .children(self.stage(&look, &model, links.stage()))
                .children(all)
                .when(nothing, |x| {
                    x.child(look.text(
                        "nothing",
                        "This server isn’t set up for GitHub, Google Calendar or Google Drive.",
                    ))
                })
                .children(setup)
                .child(look.status("age", age)),
        )
    }
}
