//! Android decides whom to trust: the system's certificate authorities, and those that
//! the person installed. `res/xml/network.xml` includes the second kind, which apps don't
//! trust unless they say so. The rest of TLS is `rustls`.

use std::{
    fmt,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    thread,
    time::Instant,
};

use aulora_account::{Refusal, net::Trust, thread::THREAD};
use jni::{Env, errors::Result, objects::JObjectArray};
use rustls::{
    CertificateError, DigitallySignedStruct, Error, SignatureScheme,
    client::{
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        verify_server_name,
    },
    crypto::{
        CryptoProvider, WebPkiSupportedAlgorithms, verify_tls12_signature, verify_tls13_signature,
    },
    pki_types::{CertificateDer, ServerName, UnixTime},
    server::ParsedCertificate,
};

use super::with_env;
use crate::android::*;

/// How many certificates were judged, how many microseconds that took in all, and how
/// many of them were judged on another thread than the network's.
static CHECKS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
/// How many certificates of LiveKit were judged. That happens on the engine's own threads, so it
/// isn't in the others.
static CALLS: AtomicU64 = AtomicU64::new(0);

/// The same, for `adb shell dumpsys activity`.
pub fn report() -> [(&'static str, u64); 4] {
    let [checks, micros, elsewhere] = &CHECKS;
    [
        ("cert_checks", checks.load(Relaxed)),
        ("cert_micros", micros.load(Relaxed)),
        ("cert_elsewhere", elsewhere.load(Relaxed)),
        ("cert_calls", CALLS.load(Relaxed)),
    ]
}

fn measured<T>(judge: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let verdict = judge();
    let elsewhere = thread::current().name() != Some(THREAD);
    let took = [1, start.elapsed().as_micros() as u64, elsewhere.into()];
    for (count, more) in CHECKS.iter().zip(took) {
        count.fetch_add(more, Relaxed);
    }
    verdict
}

pub struct AndroidTrust {
    algorithms: WebPkiSupportedAlgorithms,
    /// It judges LiveKit, and not the server.
    is_for_calls: bool,
    /// Why the last certificate was refused. `rustls` would only pass on that it was.
    refused: Mutex<Option<Refusal>>,
}

impl fmt::Debug for AndroidTrust {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AndroidTrust")
    }
}

impl AndroidTrust {
    pub fn new(provider: &CryptoProvider) -> Self {
        Self {
            algorithms: provider.signature_verification_algorithms,
            is_for_calls: false,
            refused: Mutex::new(None),
        }
    }

    /// The same judge for LiveKit. It is one of its own, so that a refusal there never passes for
    /// one of the server.
    #[cfg(all(feature = "calls", target_os = "android"))]
    pub fn for_calls(provider: &CryptoProvider) -> Self {
        Self {
            is_for_calls: true,
            ..Self::new(provider)
        }
    }
}

impl Trust for AndroidTrust {
    fn refused(&self) -> Option<Refusal> {
        self.refused.lock().ok()?.take()
    }
}

impl ServerCertVerifier for AndroidTrust {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> std::result::Result<ServerCertVerified, Error> {
        let judge = || judge(end_entity, intermediates, server_name);
        let verdict = if self.is_for_calls {
            CALLS.fetch_add(1, Relaxed);
            judge()
        } else {
            measured(judge)
        };
        let Err(refusal) = verdict else {
            return Ok(ServerCertVerified::assertion());
        };
        if let Ok(mut refused) = self.refused.lock() {
            *refused = Some(refusal);
        }
        Err(Error::InvalidCertificate(match refusal {
            Refusal::Expired => CertificateError::Expired,
            Refusal::NotYetValid => CertificateError::NotValidYet,
            Refusal::UnknownAuthority => CertificateError::UnknownIssuer,
            Refusal::WrongName => CertificateError::NotValidForName,
            Refusal::Revoked => CertificateError::Revoked,
            Refusal::NotAllowed => CertificateError::ApplicationVerificationFailure,
            Refusal::Unreadable => CertificateError::BadEncoding,
        }))
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

fn judge(
    end_entity: &CertificateDer<'_>,
    intermediates: &[CertificateDer<'_>],
    server_name: &ServerName<'_>,
) -> std::result::Result<(), Refusal> {
    let chain: Vec<&[u8]> = std::iter::once(end_entity)
        .chain(intermediates)
        .map(AsRef::as_ref)
        .collect();
    let host = server_name.to_str();
    // Without an answer from Android, nobody is trusted.
    with_env(|env| trusts(env, &chain, &host)).map_err(|thrown| classify(&thrown))?;
    // Android checks the chain, and leaves the name to whoever asks.
    let certificate = ParsedCertificate::try_from(end_entity).map_err(|_| Refusal::Unreadable)?;
    verify_server_name(&certificate, server_name).map_err(|_| Refusal::WrongName)
}

/// Throws if Android doesn't trust the chain for this host.
fn trusts(env: &mut Env, chain: &[&[u8]], host: &str) -> Result<()> {
    let kind = env.new_string("X.509")?;
    let factory = CertificateFactory::get_instance(env, &kind)?;
    let array = JObjectArray::<X509Certificate>::new(env, chain.len(), X509Certificate::null())?;
    for (index, der) in chain.iter().enumerate() {
        let bytes = env.byte_array_from_slice(der)?;
        let stream = ByteArrayInputStream::new(env, &bytes)?;
        let certificate = factory.generate_certificate(env, &stream)?;
        let certificate = env.cast_local::<X509Certificate>(certificate)?;
        array.set_element(env, index, &certificate)?;
    }
    let algorithm = TrustManagerFactory::get_default_algorithm(env)?;
    let factory = TrustManagerFactory::get_instance(env, &algorithm)?;
    // Without a store of its own it uses what the app's network configuration says.
    factory.init(env, KeyStore::null())?;
    let manager = factory.get_trust_managers(env)?.get_element(env, 0)?;
    let manager = env.cast_local::<X509TrustManager>(manager)?;
    let manager = X509TrustManagerExtensions::new(env, &manager)?;
    // The kind of key exchange, which TLS 1.3 no longer names. Android wants some text.
    let exchange = env.new_string("RSA")?;
    let host = env.new_string(host)?;
    manager.check_server_trusted(env, &array, &exchange, &host)?;
    Ok(())
}

fn classify(thrown: &[String]) -> Refusal {
    let find = |name: &str| thrown.iter().any(|class| class.ends_with(name));
    if find(".CertificateExpiredException") {
        Refusal::Expired
    } else if find(".CertificateNotYetValidException") {
        Refusal::NotYetValid
    } else if find(".CertificateRevokedException") {
        Refusal::Revoked
    } else if find(".CertPathValidatorException") || find(".CertPathBuilderException") {
        Refusal::UnknownAuthority
    } else {
        Refusal::Unreadable
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reason_is_what_a_person_can_act_on() {
        let classify = |names: &[&str]| {
            let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
            classify(&names)
        };
        let outer = "java.security.cert.CertificateException";
        let path = "java.security.cert.CertPathValidatorException";
        let expired = "java.security.cert.CertificateExpiredException";
        let early = "java.security.cert.CertificateNotYetValidException";
        assert_eq!(classify(&[outer, path]), Refusal::UnknownAuthority);
        assert_eq!(classify(&[outer, path, expired]), Refusal::Expired);
        assert_eq!(classify(&[outer, path, early]), Refusal::NotYetValid);
        assert_eq!(classify(&[outer]), Refusal::Unreadable);
        assert_eq!(classify(&[]), Refusal::Unreadable);
    }
}
