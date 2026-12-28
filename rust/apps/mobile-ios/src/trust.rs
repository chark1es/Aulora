//! iOS decides whom to trust: its own certificate authorities, and those that somebody
//! installed on the phone and switched on for websites. The rest of TLS is `rustls`.
use std::fmt;
use std::ptr::{NonNull, null_mut};
use std::sync::Mutex;

use aulora_account::{Refusal, net::Trust};
use objc2_core_foundation::{CFArray, CFData, CFError, CFIndex, CFRetained, CFString};
use objc2_security::{
    SecCertificate, SecPolicy, SecTrust, errSecCertificateExpired, errSecCertificateNotValidYet,
    errSecCertificatePolicyNotAllowed, errSecCertificateRevoked,
    errSecCertificateValidityPeriodTooLong, errSecCreateChainFailed, errSecHostNameMismatch,
    errSecInvalidDigestAlgorithm, errSecInvalidExtendedKeyUsage, errSecNotTrusted, errSecSuccess,
    errSecTrustSettingDeny, errSecUnsupportedKeySize,
};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{
    CryptoProvider, WebPkiSupportedAlgorithms, verify_tls12_signature, verify_tls13_signature,
};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, DigitallySignedStruct, Error, SignatureScheme};

pub struct AppleTrust {
    algorithms: WebPkiSupportedAlgorithms,
    /// Why the last certificate was refused. `rustls` would only pass on that it was.
    refused: Mutex<Option<Refusal>>,
}

impl fmt::Debug for AppleTrust {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AppleTrust")
    }
}

impl AppleTrust {
    pub fn new(provider: &CryptoProvider) -> Self {
        Self {
            algorithms: provider.signature_verification_algorithms,
            refused: Mutex::new(None),
        }
    }
}

impl Trust for AppleTrust {
    fn refused(&self) -> Option<Refusal> {
        self.refused.lock().ok()?.take()
    }
}

impl ServerCertVerifier for AppleTrust {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        let chain: Vec<&[u8]> = std::iter::once(end_entity)
            .chain(intermediates)
            .map(AsRef::as_ref)
            .collect();
        let Err(refusal) = judge(&chain, &server_name.to_str(), ocsp_response) else {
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

/// Asks iOS about the chain, the name and the dates, by the same rules as for every other
/// app. Whatever goes wrong on the way is a refusal.
fn judge(chain: &[&[u8]], host: &str, ocsp_response: &[u8]) -> Result<(), Refusal> {
    let read = |der: &&[u8]| {
        // SAFETY: the default allocator, and data that is there.
        unsafe { SecCertificate::with_data(None, &CFData::from_bytes(der)) }
    };
    let certificates: Option<Vec<CFRetained<SecCertificate>>> = chain.iter().map(read).collect();
    let certificates = certificates.ok_or(Refusal::Unreadable)?;
    let certificates = CFArray::from_retained_objects(&certificates);
    // SAFETY: a policy for a server with this name, or this address.
    let policy = unsafe { SecPolicy::new_ssl(true, Some(&CFString::from_str(host))) };
    let mut trust: *mut SecTrust = null_mut();
    // SAFETY: an array of certificates and a policy, as it expects, and `trust` outlives the
    // call.
    let status = unsafe {
        SecTrust::create_with_certificates(&certificates, Some(&policy), NonNull::from(&mut trust))
    };
    let trust = NonNull::new(trust).filter(|_| status == errSecSuccess);
    let trust = trust.ok_or(Refusal::Unreadable)?;
    // SAFETY: the call returns an object that belongs to the caller.
    let trust = unsafe { CFRetained::from_raw(trust) };
    // It would wait for other servers, and hold up every connection meanwhile. So a server
    // has to send its whole chain, as for browsers.
    // SAFETY: a valid trust object, which only this thread uses. The same goes for the next.
    let status = unsafe { trust.set_network_fetch_allowed(false) };
    if status != errSecSuccess {
        return Err(Refusal::Unreadable);
    }
    if !ocsp_response.is_empty() {
        let response = CFData::from_bytes(ocsp_response);
        // A response that iOS can't use is as good as none.
        // SAFETY: as above, with the data that it expects.
        let _ = unsafe { trust.set_ocsp_response(Some(&response)) };
    }
    let mut error: *mut CFError = null_mut();
    // SAFETY: `error` outlives the call.
    if unsafe { trust.evaluate_with_error(&mut error) } {
        return Ok(());
    }
    // SAFETY: an error that is there belongs to the caller.
    let error = NonNull::new(error).map(|error| unsafe { CFRetained::from_raw(error) });
    Err(error.map_or(Refusal::Unreadable, |error| reason(error.code())))
}

// They are Apple's names. One that isn't imported would be a new variable that takes every code.
#[allow(non_upper_case_globals, reason = "Apple names its constants like that")]
fn reason(code: CFIndex) -> Refusal {
    match i32::try_from(code) {
        Ok(errSecCertificateExpired) => Refusal::Expired,
        Ok(errSecCertificateNotValidYet) => Refusal::NotYetValid,
        Ok(errSecCertificateRevoked) => Refusal::Revoked,
        Ok(errSecHostNameMismatch) => Refusal::WrongName,
        Ok(
            errSecCertificateValidityPeriodTooLong
            | errSecCertificatePolicyNotAllowed
            | errSecInvalidDigestAlgorithm
            | errSecInvalidExtendedKeyUsage
            | errSecUnsupportedKeySize,
        ) => Refusal::NotAllowed,
        Ok(errSecCreateChainFailed | errSecNotTrusted | errSecTrustSettingDeny) => {
            Refusal::UnknownAuthority
        }
        _ => Refusal::Unreadable,
    }
}
