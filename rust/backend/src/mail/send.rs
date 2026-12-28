use super::{
    Letter, mime,
    settings::{Config, Relay},
};
use crate::{Request, State};
use aulora_api::identity::Tls as Encryption;
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Tokio1Executor,
    address::Envelope,
    transport::smtp::{
        authentication::Credentials,
        client::{Tls, TlsParameters},
        extension::ClientId,
    },
};
use std::time::Duration;

/// For one step of the conversation, and for all of it.
const STEP: Duration = Duration::from_secs(15);
const WHOLE: Duration = Duration::from_secs(45);

/// Why a letter wasn't accepted. The relay's own words stay out of it, because
/// they can repeat the recipient or the username.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Undelivered {
    Letter,
    Connection,
    Encryption,
    SignIn,
    Refused,
    Later,
    Held,
}

impl Undelivered {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::Letter => "The mail couldn't be written. Check the sender address.",
            Self::Connection => "The mail relay couldn't be reached. Check the host and port.",
            Self::Encryption => {
                "The mail relay offers no encrypted connection with a valid certificate."
            }
            Self::SignIn => "The mail relay refused the username or password.",
            Self::Refused => "The mail relay refused the sender or the recipient.",
            Self::Later => "The mail relay can't take mail right now.",
            Self::Held => "This is a restored copy, so it sends no mail until it goes live.",
        }
    }
}

/// Returns once the relay has accepted the letter.
pub(super) async fn deliver(
    state: &State,
    config: &Config,
    letter: &Letter,
    id: &str,
) -> Result<(), Undelivered> {
    if state.held().is_some() {
        return Err(Undelivered::Held);
    }
    let host = state.settings().origin.split_once("://");
    let host = host.map_or("localhost", |(_, host)| {
        host.split(':').next().unwrap_or(host)
    });
    let to: lettre::Address = letter.to.parse().map_err(|_| Undelivered::Letter)?;
    match &config.relay {
        Relay::Smtp {
            host: relay,
            port,
            tls,
            credentials,
        } => {
            let from = config.sender.address.parse();
            let from = from.map_err(|_| Undelivered::Letter)?;
            let envelope = Envelope::new(Some(from), vec![to]).map_err(|_| Undelivered::Letter)?;
            let message = mime::message(letter, &config.sender, id, host, state.now());
            let transport = connect(relay, *port, tls, credentials.as_ref(), host)?;
            match tokio::time::timeout(WHOLE, transport.send_raw(&envelope, message.as_bytes()))
                .await
            {
                Ok(Ok(_)) => Ok(()),
                Ok(Err(e)) => Err(reason(&e)),
                Err(_) => Err(Undelivered::Connection),
            }
        }
        Relay::Resend { key } => {
            let body = serde_json::json!({
                "from": config.sender.header(),
                "to": letter.to,
                "subject": letter.subject,
                "text": letter.text,
                "html": letter.html(),
            });
            let mut request = Request::post(
                "https://api.resend.com/emails",
                "application/json",
                body.to_string(),
            )
            .header("authorization", format!("Bearer {key}"))
            // A second try of the same letter is sent only once.
            .header("idempotency-key", id);
            request.timeout = WHOLE;
            match state.outbound().send(request).await {
                Ok(reply) if reply.ok() => Ok(()),
                Ok(reply) => Err(match reply.status {
                    401 | 403 => Undelivered::SignIn,
                    400..=499 if reply.status != 429 => Undelivered::Refused,
                    _ => Undelivered::Later,
                }),
                Err(_) => Err(Undelivered::Connection),
            }
        }
    }
}

fn connect(
    relay: &str,
    port: u16,
    tls: &Encryption,
    credentials: Option<&(String, String)>,
    host: &str,
) -> Result<AsyncSmtpTransport<Tokio1Executor>, Undelivered> {
    let parameters = || TlsParameters::new(relay.into()).map_err(|_| Undelivered::Encryption);
    let tls = match tls {
        Encryption::Implicit => Tls::Wrapper(parameters()?),
        Encryption::Starttls => Tls::Required(parameters()?),
        Encryption::None => Tls::None,
    };
    let mut transport = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(relay)
        .port(port)
        .tls(tls)
        .hello_name(ClientId::Domain(host.into()))
        .timeout(Some(STEP));
    if let Some((user, password)) = credentials {
        transport = transport.credentials(Credentials::new(user.clone(), password.clone()));
    }
    Ok(transport.build::<Tokio1Executor>())
}

/// Connects as for a letter and sends none. Without `sign_in` the relay only
/// greets, because some take frequent sign-ins for an attack. Resend has no
/// such question.
pub(super) async fn reach(config: &Config, sign_in: bool) -> Result<(), Undelivered> {
    let Relay::Smtp {
        host,
        port,
        tls,
        credentials,
    } = &config.relay
    else {
        return Ok(());
    };
    let credentials = credentials.as_ref().filter(|_| sign_in);
    let transport = connect(host, *port, tls, credentials, "localhost")?;
    match tokio::time::timeout(WHOLE, transport.test_connection()).await {
        Ok(Ok(true)) => Ok(()),
        Ok(Ok(false)) => Err(Undelivered::Later),
        Ok(Err(e)) => Err(reason(&e)),
        Err(_) => Err(Undelivered::Connection),
    }
}

fn reason(e: &lettre::transport::smtp::Error) -> Undelivered {
    if e.is_tls() {
        return Undelivered::Encryption;
    }
    match e.status().map(u16::from) {
        Some(530 | 534 | 535 | 538) => Undelivered::SignIn,
        Some(500..=599) => Undelivered::Refused,
        Some(_) => Undelivered::Later,
        // The client itself gives up when STARTTLS is required and missing.
        None if e.is_client() => Undelivered::Encryption,
        None => Undelivered::Connection,
    }
}
