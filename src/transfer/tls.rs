//! FTPS certificate check: normal WebPKI verification (Mozilla roots,
//! host name), plus trust on first use for certificates that fail it
//! (self-signed, private CA). Such a certificate is accepted only when its
//! SHA-256 fingerprint equals the one pinned on the connection. Anything
//! else fails the handshake; the verifier remembers what it saw so the
//! caller can ask the user (no pin) or block (pin differs).
//!
//! [`PinMode::Strict`]: once a pin exists, only that certificate passes; even
//! another one that is CA-valid is refused.
//!
//! RDP uses the same verifier (`rdp::session`), always in lenient mode.

use std::sync::{Arc, Mutex};

use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme,
};
use sha2::{Digest, Sha256};

use crate::model::PinMode;

/// SHA-256 of the DER certificate as colon-separated upper-case hex, the
/// form `openssl x509 -fingerprint -sha256` and browsers show.
pub fn fingerprint(cert: &[u8]) -> String {
    let digest = Sha256::digest(cert);
    let mut out = String::with_capacity(digest.len() * 3);
    for (i, b) in digest.iter().enumerate() {
        if i > 0 {
            out.push(':');
        }
        out.push_str(&format!("{b:02X}"));
    }
    out
}

/// What the verifier saw on a rejected certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejected {
    pub fingerprint: String,
    /// Why WebPKI refused it (English, from rustls).
    pub reason: String,
}

/// The certificate check rustls calls during the handshake. One per
/// connection, because it keeps what that connection's server showed.
#[derive(Debug)]
pub struct PinningVerifier {
    /// The normal check against the CA roots.
    inner: Arc<WebPkiServerVerifier>,
    /// Fingerprint the user trusted for this connection, if any.
    pin: Option<String>,
    mode: PinMode,
    /// Set when a certificate is refused. The TLS error does not carry the
    /// fingerprint, so it is handed over here.
    rejected: Mutex<Option<Rejected>>,
}

impl PinningVerifier {
    /// The certificate of the last failed check, if any.
    pub fn rejected(&self) -> Option<Rejected> {
        self.rejected.lock().ok()?.clone()
    }

    /// Whether `fp` is the pinned fingerprint. Never true without a pin.
    fn pinned(&self, fp: &str) -> bool {
        self.pin
            .as_deref()
            .is_some_and(|p| p.eq_ignore_ascii_case(fp))
    }

    /// Remembers the refused certificate for [`Self::rejected`].
    fn reject(&self, fingerprint: String, reason: String) {
        if let Ok(mut slot) = self.rejected.lock() {
            *slot = Some(Rejected {
                fingerprint,
                reason,
            });
        }
    }
}

impl ServerCertVerifier for PinningVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        // Strict with a pin: the CA check is not asked at all.
        if self.mode == PinMode::Strict && self.pin.is_some() {
            let fp = fingerprint(end_entity.as_ref());
            if self.pinned(&fp) {
                return Ok(ServerCertVerified::assertion());
            }
            self.reject(fp, "certificate differs from the pinned one".into());
            return Err(rustls::Error::InvalidCertificate(
                CertificateError::ApplicationVerificationFailure,
            ));
        }
        // Lenient, or nothing pinned yet: a CA-valid certificate is fine, any
        // other only if it is the pinned one.
        match self.inner.verify_server_cert(
            end_entity,
            intermediates,
            server_name,
            ocsp_response,
            now,
        ) {
            Ok(v) => Ok(v),
            Err(e) => {
                let fp = fingerprint(end_entity.as_ref());
                if self.pinned(&fp) {
                    return Ok(ServerCertVerified::assertion());
                }
                self.reject(fp, e.to_string());
                Err(e)
            }
        }
    }

    // The handshake signature is always checked, pinned or not: it proves
    // the server holds the certificate's private key.
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

/// Mozilla's root store (`webpki-roots`), built on first FTPS connect.
pub fn default_roots() -> Arc<RootCertStore> {
    static ROOTS: std::sync::OnceLock<Arc<RootCertStore>> = std::sync::OnceLock::new();
    ROOTS
        .get_or_init(|| {
            Arc::new(RootCertStore {
                roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
            })
        })
        .clone()
}

/// Client config (ring, TLS 1.2 + 1.3) with a [`PinningVerifier`] over
/// `roots`, `pin` and `mode`. The verifier is returned too, to read what it rejected.
/// ring because aws-lc-rs needs NASM; its deprecation only notes the
/// missing post-quantum key exchange (same choice as the updater).
#[allow(deprecated)]
pub fn client_config(
    roots: Arc<RootCertStore>,
    pin: Option<String>,
    mode: PinMode,
) -> Result<(Arc<ClientConfig>, Arc<PinningVerifier>), rustls::Error> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let inner = WebPkiServerVerifier::builder_with_provider(roots, provider.clone())
        .build()
        .map_err(|e| rustls::Error::General(e.to_string()))?;
    let verifier = Arc::new(PinningVerifier {
        inner,
        pin,
        mode,
        rejected: Mutex::new(None),
    });
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(verifier.clone())
        .with_no_client_auth();
    Ok((Arc::new(config), verifier))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_format() {
        let fp = fingerprint(b"abc");
        assert_eq!(fp.len(), 32 * 3 - 1);
        assert!(fp.starts_with("BA:78:16:BF"), "{fp}");
    }
}
