//! What writes down calls and sums them up, for whoever manages transcripts.

use aulora_api::{
    access::{Addon, Permission},
    transcripts::{GetTranscriptionSettings, InstallModel, MODELS, ModelStatus},
};
use aulora_client_calls::transcript::speech;
use aulora_settings::{Field, Page};
use aulora_ui_gpui::kit::Kind;
use std::rc::Rc;

use super::{about, account::change, may};
use crate::{
    form::{Form, button},
    view::{Act, View},
};

/// The field for the key of the service. It is only ever typed in.
const KEY: &str = "transcripts.key";

const SERVICES: [(&str, &str); 2] = [
    ("openrouter", "OpenRouter"),
    ("other", "Another one with the interface of OpenAI"),
];

/// What Enter and the button do on this page.
pub fn save(view: &mut View, w: &mut gpui::Window, cx: &mut gpui::Context<View>) {
    let key = view.take_typed(KEY, w, cx);
    view.drive(cx, |settings, accounts, now| {
        settings.save_transcripts(accounts, key.as_ref(), now)
    });
}

pub fn transcripts(view: &mut View, form: &mut Form) {
    let Some(found) = form.answer(view, &GetTranscriptionSettings {}) else {
        return;
    };
    let on = about(view, form.cx, |account, _| {
        let workspace = account.lists.workspace();
        workspace.is_some_and(|workspace| workspace.addons.contains(&Addon::Transcription))
    });
    let on = on == Ok(true);
    if !on {
        let words = "Transcripts are switched off in this workspace, so nobody can make one. What \
                     you change here counts once they are on.";
        form.status("off", words, true);
        if may(view, form.cx, |rights| {
            rights.sees(Permission::ManageWorkspace)
        })
        .is_ok()
        {
            let detail = "Under “Parts of Aulora”";
            form.link("workspace", "Switch them on", detail, Page::Workspace);
        }
    }

    form.section("Speech");
    let (words, download) = speech(&found.service);
    let failed = found.service.model_status == ModelStatus::Failed;
    form.status("speech", words, failed || !found.service.installed);
    // The server refuses it while transcripts are off.
    if let Some(words) = download.filter(|_| on) {
        form.button("model", words, Kind::Other, |view, _, cx| {
            let model = MODELS[0].to_owned();
            change(view, InstallModel { model }, cx);
        });
    }
    form.muted("It runs on this server. What is said is never stored as sound.");

    form.section("Summaries");
    form.text(
        "A summary is written by a service elsewhere. Whoever asks for one sends it the whole \
         transcript.",
    );
    let service = form.written(view, &Field::Provider);
    let service = service.map(|written| written.text).unwrap_or_default();
    form.choice(
        "service",
        "Who writes them",
        &SERVICES,
        &service,
        Ok(()),
        |view, value, cx| {
            view.write(Field::Provider, value.to_owned(), cx);
        },
    );
    if service == "other" {
        let label = "Address of the service, such as https://llm.example.com/v1";
        form.line(view, Field::Address, label, Ok(()));
    }
    if let Some(problem) = &found.address_problem {
        form.status("address", problem.clone(), true);
    }
    let save: Act = Rc::new(View::save);
    let label = if found.has_key { "New key" } else { "Key" };
    form.secret(view, KEY, label, Some(save.clone()));
    form.muted(if found.has_key {
        "One is saved. Leave this empty to keep it. For another address it has to be typed again."
    } else {
        "None is saved, so nobody can ask for a summary."
    });
    form.line(
        view,
        Field::Model,
        "Model. Empty takes the usual one of the service",
        Ok(()),
    );
    form.line(
        view,
        Field::Language,
        "Language of summaries. Empty takes that of the call",
        Ok(()),
    );
    form.line(
        view,
        Field::Style,
        "Style, such as: short, for people who weren’t there",
        Ok(()),
    );
    let mut buttons = vec![];
    if on {
        let test = button("try", "Try the service", Ok(()), |view, _, cx| {
            // It stays in its field, since nothing is saved by this.
            let key = view.typed_secret(KEY, cx);
            view.drive(cx, |settings, accounts, now| {
                settings.test_transcripts(accounts, key.as_ref(), now)
            });
        });
        buttons.push(test);
    }
    if found.has_key {
        buttons.push(button(
            "forget",
            "Forget the key…",
            Ok(()),
            |view, w, cx| {
                let forget: Act = Rc::new(|view, _, cx| {
                    view.drive(cx, |settings, accounts, now| {
                        settings.forget_transcripts_key(accounts, now)
                    });
                });
                view.ask(
                "Forget the key of the service?",
                "Nobody can ask for a summary until there is another one. Those that are written \
                 stay.",
                "Forget it",
                forget,
                w,
                cx,
            );
            },
        ));
    }
    if !buttons.is_empty() {
        form.buttons(buttons);
    }

    form.section("How long they are kept");
    let label = "Days. With 0, transcripts are kept until somebody deletes them";
    form.line(view, Field::KeptDays, label, Ok(()));
    if form.is_changed(view) {
        form.save(view);
    } else {
        form.main("transcripts.save", "Save", true, save);
    }
}
