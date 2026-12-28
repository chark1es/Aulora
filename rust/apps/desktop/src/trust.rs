//! Whom to trust with TLS: whoever this computer trusts, with the certificates that its
//! person or their company added. macOS and Windows judge by themselves. On Linux nobody
//! does, so there `rustls` judges with the system's certificate authorities.
use aulora_account::{Refusal, net::Trust};
use rustls::{
    CertificateError, DigitallySignedStruct, Error, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{
        CryptoProvider, WebPkiSupportedAlgorithms, verify_tls12_signature, verify_tls13_signature,
    },
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use rustls_platform_verifier::Verifier;
use std::sync::{Arc, Mutex};

#[derive(Debug)]
pub struct SystemTrust {
    /// Nothing if the system has no certificate authorities. Then nobody is trusted.
    judge: Option<Verifier>,
    algorithms: WebPkiSupportedAlgorithms,
    /// Why the last certificate was refused. `rustls` would only pass on that it was.
    refused: Mutex<Option<Refusal>>,
}

impl SystemTrust {
    pub fn new(provider: &CryptoProvider) -> Self {
        Self {
            judge: Verifier::new(Arc::new(provider.clone())).ok(),
            algorithms: provider.signature_verification_algorithms,
            refused: Mutex::new(None),
        }
    }
}

impl Trust for SystemTrust {
    fn refused(&self) -> Option<Refusal> {
        self.refused.lock().ok()?.take()
    }
}

/// The systems name fewer reasons than there are. What they don't name is most often a
/// certificate that nobody here has signed for.
fn reason(error: &Error) -> Refusal {
    use CertificateError::*;
    let Error::InvalidCertificate(why) = error else {
        return Refusal::UnknownAuthority;
    };
    match why {
        Expired | ExpiredContext { .. } => Refusal::Expired,
        NotValidYet | NotValidYetContext { .. } => Refusal::NotYetValid,
        NotValidForName | NotValidForNameContext { .. } => Refusal::WrongName,
        Revoked => Refusal::Revoked,
        BadEncoding => Refusal::Unreadable,
        InvalidPurpose | InvalidPurposeContext { .. } | ApplicationVerificationFailure => {
            Refusal::NotAllowed
        }
        _ => Refusal::UnknownAuthority,
    }
}

impl ServerCertVerifier for SystemTrust {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        let verdict = match &self.judge {
            Some(judge) => {
                judge.verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now)
            }
            None => Err(Error::InvalidCertificate(CertificateError::UnknownIssuer)),
        };
        if let Err(error) = &verdict
            && let Ok(mut refused) = self.refused.lock()
        {
            *refused = Some(reason(error));
        }
        verdict
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever the system says to it, this is no certificate.
    #[test]
    fn nobody_is_trusted_without_a_certificate_and_the_reason_is_told_once() {
        let trust = SystemTrust::new(rustls::ClientConfig::builder().crypto_provider());
        let certificate = CertificateDer::from(vec![1, 2, 3]);
        let name = ServerName::try_from("chat.example.org").unwrap();
        let verdict = trust.verify_server_cert(&certificate, &[], &name, &[], UnixTime::now());
        assert!(verdict.is_err());
        assert!(trust.refused().is_some() && trust.refused().is_none());
        assert!(!trust.supported_verify_schemes().is_empty());
    }

    #[test]
    fn a_refused_certificate_says_what_someone_can_do() {
        for (why, refusal) in [
            (CertificateError::Expired, Refusal::Expired),
            (CertificateError::NotValidYet, Refusal::NotYetValid),
            (CertificateError::NotValidForName, Refusal::WrongName),
            (CertificateError::Revoked, Refusal::Revoked),
            (
                CertificateError::ApplicationVerificationFailure,
                Refusal::NotAllowed,
            ),
            (CertificateError::UnknownIssuer, Refusal::UnknownAuthority),
        ] {
            assert_eq!(reason(&Error::InvalidCertificate(why)), refusal);
        }
    }
}
