//! The screens of adding a workspace, and what their buttons mean.

use aulora_account::{Act, Enter, Problem};
use aulora_api_client::sign_in::{NewOwner, Step};

use super::{
    refusal,
    view::{Action, Button, Kind, Shape, Typed, View},
};

const ADDRESS: &str = "Enter the address of your workspace’s server.";

/// What a button means at the step where someone is. Nothing if it has no meaning there.
pub fn meaning<'a>(enter: &Enter, action: &'a Action, typed: &'a Typed) -> Option<Act<'a>> {
    let get = |kind| typed.get(kind);
    Some(match action {
        Action::Continue => match enter.rules().map(|rules| rules.step()) {
            None => Act::Address(get(Kind::Address)),
            Some(Step::Ways) => Act::Password {
                email: get(Kind::Email),
                password: get(Kind::Password),
            },
            Some(Step::Register) => Act::Register {
                name: get(Kind::Name),
                email: get(Kind::Email),
                password: get(Kind::NewPassword),
            },
            Some(Step::Claim) => Act::Claim(NewOwner {
                token: get(Kind::SetupToken),
                workspace: get(Kind::Workspace),
                name: get(Kind::Name),
                email: get(Kind::Email),
                password: get(Kind::NewPassword),
            }),
            Some(Step::Verify { .. } | Step::Factor) => Act::Code(get(Kind::Code)),
            Some(Step::Forgot) => Act::Forgot(get(Kind::Email)),
            Some(_) => return None,
        },
        Action::Retry => Act::Retry,
        Action::Resend => Act::Resend,
        Action::Register => Act::ShowRegister,
        Action::Forgot => Act::ShowForgot,
        Action::Provider(id) => Act::Provider(id),
        _ => return None,
    })
}

fn said(problem: &Problem, authority: &'static str) -> String {
    match problem {
        Problem::Refused(why) => refusal(*why, authority).to_owned(),
        Problem::OldApp | Problem::Said(_) => problem.message().to_owned(),
    }
}

/// `goes_back` says whether there is anything behind the first step.
pub fn view(enter: &Enter, goes_back: bool, authority: &'static str) -> View {
    let busy = enter.is_busy();
    let status = if busy {
        Some("One moment…".into())
    } else {
        enter.problem().map(|problem| said(&problem, authority))
    };
    let Some(rules) = enter.rules() else {
        return View {
            shape: Shape {
                title: "Add a workspace".into(),
                text: Some(ADDRESS.into()),
                fields: vec![Kind::Address],
                buttons: vec![Button::main(Action::Continue, "Continue")],
                goes_back,
                is_list: false,
                spot: None,
                ..Shape::default()
            },
            status,
            busy,
            rows: vec![],
        };
    };
    let methods = rules.methods();
    let mut fields = vec![];
    let mut buttons = vec![];
    let mut text = None;
    let title = match rules.step() {
        Step::Asking => {
            if !rules.is_busy() {
                buttons.push(Button::main(Action::Retry, "Try again"));
            }
            "Sign in"
        }
        Step::Ways => {
            if methods.is_some_and(|methods| methods.local) {
                fields = vec![Kind::Email, Kind::Password];
                buttons.push(Button::main(Action::Continue, "Sign in"));
            }
            for provider in methods.into_iter().flat_map(|methods| &methods.providers) {
                let label = format!("Continue with {}", provider.name);
                buttons.push(Button::other(Action::Provider(provider.id.clone()), label));
            }
            if methods.is_some_and(|methods| methods.local) {
                buttons.push(Button::other(Action::Forgot, "Forgot your password?"));
            }
            if methods.is_some_and(|methods| methods.register) {
                buttons.push(Button::other(Action::Register, "Create an account"));
            }
            if buttons.is_empty() {
                text = Some("This server has no way to sign in. Ask its operator.".into());
            }
            "Sign in"
        }
        Step::Claim => {
            let from = "Nobody owns this server yet. You’ll be its first owner, and can invite \
                everyone else afterwards. Its installer has printed the setup token.";
            text = Some(from.into());
            fields = vec![
                Kind::SetupToken,
                Kind::Workspace,
                Kind::Name,
                Kind::Email,
                Kind::NewPassword,
            ];
            buttons.push(Button::main(Action::Continue, "Set up"));
            "Set up this server"
        }
        Step::Register => {
            fields = vec![Kind::Name, Kind::Email, Kind::NewPassword];
            buttons.push(Button::main(Action::Continue, "Create account"));
            "Create an account"
        }
        Step::Verify { email } => {
            text = Some(format!("Enter the code that was mailed to {email}."));
            fields = vec![Kind::Code];
            buttons.push(Button::main(Action::Continue, "Confirm"));
            buttons.push(Button::other(Action::Resend, "Send it again"));
            "Confirm your address"
        }
        Step::Factor => {
            let from = "Enter the code from your authenticator app, or a backup code.";
            text = Some(from.into());
            fields = vec![Kind::Code];
            buttons.push(Button::main(Action::Continue, "Continue"));
            "Second step"
        }
        Step::Forgot => {
            text = Some("You’ll get a link to choose a new password.".into());
            fields = vec![Kind::Email];
            buttons.push(Button::main(Action::Continue, "Send the link"));
            "Forgot your password?"
        }
        Step::LinkSent { email } => {
            text = Some(format!(
                "If {email} has an account, a link is on its way. Choose a new password \
                 there, and then sign in here."
            ));
            buttons.push(Button::main(Action::Back, "Back to sign-in"));
            "Check your mail"
        }
        Step::Browser => {
            text = Some("Go on in your browser. It leads back here.".into());
            buttons.push(Button::other(Action::Back, "Cancel"));
            "Sign in"
        }
        Step::Done => "Sign in",
    };
    let host = rules.origin().as_str();
    let host = host.split_once("://").map_or(host, |(_, host)| host);
    let text = match text {
        Some(text) => format!("{host}\n\n{text}"),
        None => host.to_owned(),
    };
    View {
        shape: Shape {
            title: title.into(),
            text: Some(text),
            fields,
            buttons,
            goes_back: true,
            is_list: false,
            spot: None,
            ..Shape::default()
        },
        status,
        busy,
        rows: vec![],
    }
}
