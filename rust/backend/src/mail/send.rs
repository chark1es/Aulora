use super::{
    Letter, mime,
    settings::{Config, Relay},
};
use crate::{Reply, Request, State};
use aulora_api::identity::Tls as Encryption;
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Tokio1Executor,
    address::Envelope,
    transport::smtp::{
        authentication::{Credentials, DEFAULT_MECHANISMS},
        client::{AsyncSmtpConnection, Tls, TlsParameters},
        commands::Mail,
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
    Sender,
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
            Self::Sender => "The mail relay refuses the sender address.",
            Self::Later => "The mail relay can't take mail right now.",
            Self::Held => "This server is a copy or a rehearsal, so it sends no mail on purpose.",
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
    let host = own_name(state);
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
                Ok(reply) if reply.ok() || taken_before(&reply) => Ok(()),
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

/// Resend took an earlier try, whose answer got lost. That one said another number of minutes, so
/// it doesn't count as the same letter there.
fn taken_before(reply: &Reply) -> bool {
    let body = || serde_json::from_slice::<serde_json::Value>(&reply.body);
    reply.status == 409 && body().is_ok_and(|body| body["name"] == "invalid_idempotent_request")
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

/// What a look at the relay has shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Seen {
    /// It answers, and needs no sign-in.
    Answers,
    /// It answers. The sign-in wasn't tried this time.
    Greets,
    SignedIn,
    /// Resend has no question that sends nothing, so nobody was asked.
    Unasked,
}

/// Connects as for a letter, names the sender and stops there, so nothing is sent.
/// Without `sign_in` a relay that wants one only greets, because some take frequent
/// sign-ins for an attack.
pub(super) async fn reach(config: &Config, host: &str, sign_in: bool) -> Result<Seen, Undelivered> {
    let Relay::Smtp {
        host: relay,
        port,
        tls,
        credentials,
    } = &config.relay
    else {
        return Ok(Seen::Unasked);
    };
    let parameters = || TlsParameters::new(relay.clone()).map_err(|_| Undelivered::Encryption);
    let (at_once, later) = match tls {
        Encryption::Implicit => (Some(parameters()?), None),
        Encryption::Starttls => (None, Some(parameters()?)),
        Encryption::None => (None, None),
    };
    // Under the same name as a letter, because some relays refuse others.
    let name = ClientId::Domain(host.into());
    let look = async {
        let address = (relay.as_str(), *port);
        let connected =
            AsyncSmtpConnection::connect_tokio1(address, Some(STEP), &name, at_once, None);
        let mut open = connected.await.map_err(|e| reason(&e))?;
        if let Some(parameters) = later {
            let secured = open.starttls(parameters, &name).await;
            secured.map_err(|e| reason(&e))?;
        }
        let seen = match credentials {
            None => Seen::Answers,
            Some(_) if !sign_in => Seen::Greets,
            Some((user, password)) => {
                let credentials = Credentials::new(user.clone(), password.clone());
                let signed_in = open.auth(DEFAULT_MECHANISMS, &credentials).await;
                // The client itself fails if the relay offers no way to sign in.
                signed_in.map_err(|e| match reason(&e) {
                    Undelivered::Encryption => Undelivered::SignIn,
                    other => other,
                })?;
                Seen::SignedIn
            }
        };
        if seen != Seen::Greets {
            // One that takes the sign-in can still refuse whom the letters are from.
            let from = config.sender.address.parse();
            let from = from.map_err(|_| Undelivered::Letter)?;
            let named = open.command(Mail::new(Some(from), Vec::new())).await;
            named.map_err(|e| match reason(&e) {
                Undelivered::Refused => Undelivered::Sender,
                other => other,
            })?;
        }
        let ready = open.test_connected().await;
        // However it says goodbye, the relay works. Letters don't care either.
        open.abort().await;
        if ready {
            Ok(seen)
        } else {
            Err(Undelivered::Later)
        }
    };
    let looked = tokio::time::timeout(WHOLE, look).await;
    looked.unwrap_or(Err(Undelivered::Connection))
}

/// Our name, as relays hear it.
pub(super) fn own_name(state: &State) -> &str {
    let host = state.settings().origin.split_once("://");
    host.map_or("localhost", |(_, host)| {
        host.split(':').next().unwrap_or(host)
    })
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

#[cfg(test)]
mod tests {
    use super::super::mime::Sender;
    use super::*;
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::TcpListener,
    };

    /// Greets everybody and answers so to a sender. It wants to hear nothing else.
    async fn relay(answer: &'static str) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(stream);
            stream.write_all(b"220 relay\r\n").await.unwrap();
            let mut line = String::new();
            while stream.read_line(&mut line).await.is_ok_and(|read| read > 0) {
                let reply = match line.get(..4) {
                    Some("MAIL") => answer,
                    Some("RCPT" | "DATA") => panic!("it would send something"),
                    _ => "250 ok",
                };
                let sent = stream.write_all(format!("{reply}\r\n").as_bytes()).await;
                if sent.is_err() {
                    return;
                }
                line.clear();
            }
        });
        port
    }

    #[test]
    fn a_letter_that_resend_took_before_is_sent() {
        let reply = |status, name: &str| Reply {
            status,
            location: None,
            body: serde_json::json!({"name": name}).to_string().into_bytes(),
        };
        assert!(taken_before(&reply(409, "invalid_idempotent_request")));
        // Another try is still under way, so nobody knows yet.
        assert!(!taken_before(&reply(409, "concurrent_idempotent_requests")));
        assert!(!taken_before(&reply(422, "invalid_idempotent_request")));
    }

    #[tokio::test]
    async fn a_look_at_the_relay_names_the_sender_and_sends_nothing() {
        for (answer, seen) in [
            ("250 ok", Ok(Seen::Answers)),
            ("550 not yours", Err(Undelivered::Sender)),
            ("530 sign in first", Err(Undelivered::SignIn)),
            ("451 later", Err(Undelivered::Later)),
        ] {
            let config = Config {
                sender: Sender::parse("Aulora <aulora@team.example>").unwrap(),
                relay: Relay::Smtp {
                    host: "127.0.0.1".into(),
                    port: relay(answer).await,
                    tls: Encryption::None,
                    credentials: None,
                },
                revision: None,
            };
            assert_eq!(reach(&config, "team.example", true).await, seen, "{answer}");
        }
    }
}
