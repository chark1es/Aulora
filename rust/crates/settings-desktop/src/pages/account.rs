//! One's own account.

use aulora_api::{
    attachments::{SetLogo, Variant},
    identity::{GetMe, RevokeOthers, RevokeSession, Session, Sessions, Unlink},
    notifications::{Devices, RevokeDevice},
    people::{GetProfile, GetStatus, RemoveAvatar, SetStatus},
};
use aulora_api_client::Secret;
use aulora_local_files::disk;
use aulora_settings::{Field, Page, Picture, Revealed, Settings, secret, words};
use aulora_ui_gpui::{AccountRequest, kit::Kind};
use gpui::{
    AnyElement, Bounds, Context, PathPromptOptions, Role, canvas, fill, point, prelude::*, px, size,
};
use std::{path::Path, rc::Rc};

use super::about;
use crate::{
    form::{Button, Form, button},
    view::{Act, View},
    when::ago,
};

pub fn profile(view: &mut View, form: &mut Form) {
    let Some(me) = form.answer(view, &GetMe {}) else {
        return;
    };
    form.muted(me.email.clone());
    let profile = form.answer(
        view,
        &GetProfile {
            user: me.user.clone(),
        },
    );
    form.section("What others see");
    form.line(view, Field::Name, "Name", Ok(()));
    if let Some(profile) = profile {
        form.lines(view, Field::About, "About you", Ok(()));
        form.line(view, Field::Status, "Status text", Ok(()));
        form.save(view);
        let now = form.face(view, &me.user, 16);
        picture(
            form,
            now,
            "Your picture",
            &Page::Profile,
            profile.person.avatar.is_some(),
        );
    } else {
        form.save(view);
    }
    if let Some(status) = form.answer(view, &GetStatus {}) {
        let options = words::CHOICES.map(|choice| (key(choice), words::choice(choice)));
        form.choice(
            "status",
            "Status",
            &options,
            key(status.choice),
            Ok(()),
            |view, value, cx| {
                let choice = words::CHOICES.into_iter().find(|one| key(*one) == value);
                if let Some(choice) = choice {
                    change(view, SetStatus { choice }, cx);
                }
            },
        );
    }
    form.section("This computer");
    form.button("sign-out", "Sign out", Kind::Other, |view, _, cx| {
        view.host.request(AccountRequest::SignOut, cx);
    });
}

fn key(choice: aulora_api::people::Choice) -> &'static str {
    use aulora_api::people::Choice;
    match choice {
        Choice::Automatic => "automatic",
        Choice::Idle => "idle",
        Choice::Dnd => "dnd",
        Choice::Invisible => "invisible",
    }
}

/// Sends a command from the page that is shown.
pub fn change<C: aulora_api::Command>(view: &View, command: C, cx: &mut Context<View>) {
    if let Some(page) = view.page().cloned() {
        view.drive(cx, |settings, accounts, now| {
            settings.change(accounts, &page, command, now)
        });
    }
}

/// Chooses a picture for the profile, or the logo of the workspace.
/// `now` is the one that others see.
pub fn picture(
    form: &mut Form,
    now: Option<AnyElement>,
    label: &'static str,
    page: &Page,
    has: bool,
) {
    let (choose, own) = (page.clone(), page.clone());
    let mut buttons = vec![button(
        "picture.choose",
        "Choose…",
        Ok(()),
        move |_, _, cx| {
            choose_picture(choose.clone(), cx);
        },
    )];
    if has {
        buttons.push(button(
            "picture.remove",
            "Remove",
            Ok(()),
            move |view, _, cx| {
                if own == Page::Workspace {
                    change(view, SetLogo { attachment: None }, cx);
                } else {
                    change(view, RemoveAvatar {}, cx);
                }
            },
        ));
    }
    let detail = if has {
        "There is one. PNG, JPEG, GIF, WebP or AVIF, at most 4 MB."
    } else {
        "None yet. PNG, JPEG, GIF, WebP or AVIF, at most 4 MB."
    };
    form.row_with(now, "picture", label, detail, buttons);
}

fn choose_picture(page: Page, cx: &mut Context<View>) {
    let chosen = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Choose".into()),
    });
    cx.spawn(async move |this, cx| {
        let Ok(Ok(Some(paths))) = chosen.await else {
            // Nobody chose anything.
            return;
        };
        let Some(path) = paths.into_iter().next() else {
            return;
        };
        let read = cx.background_executor().spawn(async move { read(&path) });
        let picture = read.await;
        let _ = this.update(cx, |view, cx| {
            view.drive(cx, |settings, accounts, now| {
                settings.set_picture(accounts, &page, picture, now)
            });
        });
    })
    .detach();
}

/// The picture as others get it, or words for the person. The file itself stays as it is.
fn read(path: &Path) -> Result<Picture, String> {
    let chosen = disk::pick(path)?;
    if chosen.asks {
        return Err(Picture::UNCLEANABLE.into());
    }
    let picked = chosen.picked;
    if picked.size > Picture::LARGEST {
        return Err(Picture::UNFIT.into());
    }
    let bytes = disk::read(&picked.source, Variant::Original, 0..picked.size);
    let bytes = bytes.ok_or("This file can’t be read any more. Choose it again.")?;
    Picture::new(picked.name, bytes.0).map_err(str::to_owned)
}

pub fn security(view: &mut View, form: &mut Form) {
    let Some(me) = form.answer(view, &GetMe {}) else {
        return;
    };
    form.section("Address");
    form.text(me.email.clone());
    if !me.email_verified {
        verify(view, form);
    }

    form.section("Password");
    let save: Act = Rc::new(|view, w, cx| {
        let current = view
            .has_input("current")
            .then(|| view.take_secret("current", w, cx));
        let new = view.take_secret("new", w, cx);
        view.drive(cx, |settings, accounts, now| {
            settings.set_password(accounts, current.as_ref(), &new, now)
        });
    });
    if me.has_password {
        form.secret(view, "current", "Current password", None);
    }
    form.secret(view, "new", "New password", Some(save.clone()));
    form.muted(
        "Every other device is signed out then, and keeps what nobody has sent there yet. To delete what is on a lost \
         device, sign it out in the list of devices.",
    );
    let words = if me.has_password {
        "Change password"
    } else {
        "Set a password"
    };
    form.main("password", words, true, save);

    factor(view, form, me.factor, me.backup_codes_left);
    providers(view, form, &me.providers);

    form.section("Delete this account");
    // The app asks first, because it knows what isn't sent or saved in all windows.
    form.button("delete", "Delete account…", Kind::Other, |view, _, cx| {
        view.host.request(AccountRequest::Delete, cx);
    });
}

fn verify(view: &mut View, form: &mut Form) {
    form.muted("Nobody has confirmed this address yet.");
    let model = view.model.clone();
    let waits = model.is_some_and(|model| model.read(form.cx).settings.is_verifying());
    if waits {
        let enter: Act = Rc::new(|view, w, cx| {
            let code = view.take_secret("mailed", w, cx);
            view.drive(cx, |settings, accounts, now| {
                settings.verify(accounts, &code, now)
            });
        });
        form.own(view, "mailed", "Code from the mail", Some(enter.clone()));
        form.main("verify", "Confirm", true, enter);
    }
    let words = if waits {
        "Send another code"
    } else {
        "Send a code"
    };
    form.button("mail-code", words, Kind::Other, |view, _, cx| {
        view.drive(cx, Settings::mail_code);
    });
}

fn factor(view: &mut View, form: &mut Form, on: bool, left: usize) {
    form.section("Second factor");
    revealed(view, form);
    let model = view.model.clone();
    let enrolling = model.and_then(|model| {
        let settings = &model.read(form.cx).settings;
        settings.enrolling().cloned()
    });
    if let Some(enrolling) = enrolling.filter(|_| !on) {
        form.text("Scan this with your authenticator app, or type the key into it.");
        qr(form, enrolling.address.expose());
        form.copyable("factor.key", "The key for your app", enrolling.key.expose());
        let enable = with_code("factor-on", |settings, accounts, code, now| {
            settings.enable_factor(accounts, code, now)
        });
        form.own(view, "factor-on", "Code from the app", Some(enable.clone()));
        form.main("factor.on", "Turn on", true, enable);
    } else if on {
        let codes = if left == 1 {
            "1 backup code is left.".to_owned()
        } else {
            format!("{left} backup codes are left.")
        };
        form.text(format!("It’s on. {codes}"));
        form.button(
            "factor.codes",
            "Make new backup codes",
            Kind::Other,
            |view, _, cx| {
                view.drive(cx, Settings::renew_codes);
            },
        );
        let remove = with_code("factor-off", |settings, accounts, code, now| {
            settings.remove_factor(accounts, code, now)
        });
        form.own(
            view,
            "factor-off",
            "Code, to turn it off",
            Some(remove.clone()),
        );
        form.main("factor.off", "Turn off", true, remove);
    } else {
        form.text("Asks for a code from your phone when you sign in on a new device.");
        form.button("factor.begin", "Set it up", Kind::Other, |view, _, cx| {
            view.drive(cx, Settings::enroll);
        });
    }
}

type WithCode = fn(
    &mut Settings,
    &mut aulora_account::Accounts,
    &aulora_api_client::Secret,
    aulora_account::Now,
) -> aulora_settings::Step;

fn with_code(key: &'static str, act: WithCode) -> Act {
    Rc::new(move |view, w, cx| {
        let code = view.take_secret(key, w, cx);
        view.drive(cx, |settings, accounts, now| {
            act(settings, accounts, &code, now)
        });
    })
}

/// What this page shows only once.
pub fn revealed(view: &View, form: &mut Form) {
    let Some((model, page)) = view.model.clone().zip(view.page().cloned()) else {
        return;
    };
    let Some(shown) = model.read(form.cx).settings.revealed(&page).cloned() else {
        return;
    };
    form.status("revealed", shown.what.message(), true);
    if shown.what == Revealed::ClientToken {
        return client_token(view, form, &shown.texts, page);
    }
    let all: Vec<&str> = shown.texts.iter().map(|text| text.expose()).collect();
    let all = all.join("\n");
    if shown.texts.len() == 1 {
        form.text(all.clone());
    } else {
        for text in &shown.texts {
            form.text(text.expose().to_owned());
        }
    }
    form.buttons(vec![
        button("revealed.copy", "Copy", Ok(()), move |view, _, cx| {
            view.copy(&all, cx)
        }),
        hide(page),
    ]);
}

fn hide(page: Page) -> Button {
    button("revealed.hide", "Hide", Ok(()), move |view, _, cx| {
        if let Some(model) = &view.model {
            model.update(cx, |model, cx| {
                model.settings.hide(&page);
                cx.notify();
            });
        }
    })
}

/// A token, ready to paste into the client that it is for.
fn client_token(view: &View, form: &mut Form, texts: &[Secret], page: Page) {
    let origin = about(view, form.cx, |account, _| account.kept.origin.to_string());
    let origin = origin.unwrap_or_default();
    for token in texts.iter().map(Secret::expose) {
        for (id, name, text) in [
            (
                "claude",
                "the command for Claude Code",
                secret::claude_code(&origin, token),
            ),
            (
                "servers",
                "the settings for other clients",
                secret::mcp_servers(&origin, token),
            ),
            ("token", "the token alone", token.to_owned()),
        ] {
            form.text(text.clone());
            let id = format!("revealed.{id}");
            let words = format!("Copy {name}");
            form.button(&id, words, Kind::Other, move |view, _, cx| {
                view.copy(&text, cx);
            });
        }
    }
    form.buttons(vec![hide(page)]);
}

/// Dark squares on white, whatever the theme is, because readers want it so.
fn qr(form: &mut Form, text: &str) {
    const BORDER: i32 = 4;
    let Ok(code) = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Medium) else {
        return;
    };
    let name = form.host.control_id("settings.factor.qr");
    let squares = canvas(
        |_, _, _| (),
        move |bounds: Bounds<gpui::Pixels>, (), w, _| {
            let whole = code.size() + 2 * BORDER;
            // Whole pixels, or thin lines show between the squares.
            let one = (bounds.size.width / whole as f32).floor();
            w.paint_quad(fill(bounds, gpui::white()));
            for y in 0..code.size() {
                for x in 0..code.size() {
                    if code.get_module(x, y) {
                        let at = |n: i32| one * (n + BORDER) as f32;
                        let origin = bounds.origin + point(at(x), at(y));
                        w.paint_quad(fill(Bounds::new(origin, size(one, one)), gpui::black()));
                    }
                }
            }
        },
    );
    form.add(
        gpui::div()
            .id(name.clone())
            .accessibility_id(name)
            .role(Role::Image)
            .aria_label("Code for your authenticator app")
            .size(px(240.))
            .child(squares.size_full()),
    );
}

fn providers(view: &mut View, form: &mut Form, own: &[String]) {
    let Some(model) = view.model.clone() else {
        return;
    };
    let methods = model.read(form.cx).settings.methods().value.cloned();
    let waits = model.read(form.cx).settings.visit().is_some();
    let offered = methods.map(|methods| methods.providers).unwrap_or_default();
    if offered.is_empty() && own.is_empty() {
        return;
    }
    form.section("Other ways to sign in");
    if waits {
        form.status("visit", "Go on in your browser. It leads back here.", false);
        form.button(
            "visit.cancel",
            "Stop waiting",
            Kind::Quiet,
            |view, _, cx| {
                if let Some(model) = &view.model {
                    model.update(cx, |model, cx| {
                        model.settings.forget_visit(false);
                        cx.notify();
                    });
                }
            },
        );
    }
    for provider in &offered {
        let (id, name) = (provider.id.clone(), provider.name.clone());
        let connected = own.contains(&id);
        let act = if connected {
            let unlink = id.clone();
            button(
                format!("unlink.{id}"),
                "Disconnect",
                Ok(()),
                move |view, _, cx| {
                    let provider = unlink.clone();
                    change(view, Unlink { provider }, cx);
                },
            )
        } else {
            let connect = id.clone();
            button(
                format!("connect.{id}"),
                "Connect",
                Ok(()),
                move |view, _, cx| {
                    view.drive(cx, |settings, accounts, now| {
                        settings.connect(accounts, &connect, now)
                    });
                },
            )
        };
        let detail = if connected {
            "Connected"
        } else {
            "Not connected"
        };
        form.row(&format!("provider.{id}"), name, detail, vec![act]);
    }
    // The server doesn't offer these any more, and they are still connected.
    for id in own
        .iter()
        .filter(|id| offered.iter().all(|one| one.id != **id))
    {
        let unlink = id.clone();
        let act = button(
            format!("unlink.{id}"),
            "Disconnect",
            Ok(()),
            move |view, _, cx| {
                let provider = unlink.clone();
                change(view, Unlink { provider }, cx);
            },
        );
        let detail = "Connected, and this server doesn’t offer it now";
        form.row(&format!("provider.{id}"), id.clone(), detail, vec![act]);
    }
}

fn name_of(session: &Session) -> String {
    let device = &session.device;
    let names = [&device.name, &device.platform];
    let name = names.into_iter().find(|name| !name.is_empty());
    name.cloned().unwrap_or("Unknown device".into())
}

pub fn devices(view: &mut View, form: &mut Form) {
    let now = view.server_time(form.cx);
    form.section("Signed-in devices");
    if let Some(sessions) = form.answer(view, &Sessions {}) {
        for session in &sessions {
            let name = name_of(session);
            if session.current {
                form.row(session.id.as_str(), name, "This device", vec![]);
                continue;
            }
            let (id, asked) = (session.id.clone(), name.clone());
            let end = button(
                format!("end.{id}"),
                "End session",
                Ok(()),
                move |view, w, cx| {
                    let session = id.clone();
                    view.ask(
                    &format!("End the session on {asked}?"),
                    "Someone has to sign in again there. Messages that it hasn’t sent may be lost.",
                    "End session",
                    Rc::new(move |view, _, cx| {
                        let session = session.clone();
                        change(view, RevokeSession { session }, cx);
                    }),
                    w,
                    cx,
                );
                },
            );
            let seen = format!("Last used {}", ago(session.seen_at, now));
            form.row(session.id.as_str(), name, seen, vec![end]);
        }
        if sessions.len() > 1 {
            form.button(
                "end-others",
                "Sign out every other device",
                Kind::Other,
                |view, w, cx| {
                    view.ask(
                        "Sign out every other device?",
                        "Someone has to sign in again on each of them.",
                        "Sign them out",
                        Rc::new(|view, _, cx| change(view, RevokeOthers {}, cx)),
                        w,
                        cx,
                    );
                },
            );
        }
    }
    form.section("Devices that get notifications");
    if let Some(devices) = form.answer(view, &Devices {}) {
        if devices.is_empty() {
            form.muted("None.");
        }
        for device in devices {
            let name = device.name.clone().unwrap_or(device.platform.clone());
            let seen = ago(device.seen_at, now);
            let detail = if device.push {
                format!("Last seen {seen}")
            } else {
                format!("Last seen {seen}. Nothing can wake it now.")
            };
            let id = device.id.clone();
            let remove = button(
                format!("device.{id}"),
                "Remove",
                Ok(()),
                move |view, _, cx| {
                    let device = id.clone();
                    change(view, RevokeDevice { device }, cx);
                },
            );
            let row = format!("push.{}", device.id);
            form.row(&row, name, detail, vec![remove]);
        }
    }
}
