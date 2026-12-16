//! Certificate decisions for RDP. Same rule as FTPS (`transfer::tls`): a
//! certificate that passes the normal check (Mozilla roots, host name) is
//! used; any other is used only when its SHA-256 fingerprint equals the one
//! pinned on the connection. Without a pin the user is asked (trust on first
//! use); a different pin blocks until the user resets it in the editor.

use crate::transfer::tls::Rejected;

/// Why the TLS handshake refused the server certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CertProblem {
    /// Not trusted yet: show the fingerprint, pin it on "Trust".
    Unknown { fingerprint: String, reason: String },
    /// A pin exists and the server shows another certificate: blocked.
    Changed { pinned: String, presented: String },
}

impl CertProblem {
    /// What to do with a certificate the verifier refused. `pin` is the one
    /// that handshake was checked against, not a newer one from the editor.
    pub fn from_rejected(pin: Option<&str>, rejected: Rejected) -> Self {
        match pin {
            Some(p) if !p.eq_ignore_ascii_case(&rejected.fingerprint) => Self::Changed {
                pinned: p.to_string(),
                presented: rejected.fingerprint,
            },
            // No pin, or (cannot happen: the verifier accepts it) the same.
            _ => Self::Unknown {
                fingerprint: rejected.fingerprint,
                reason: rejected.reason,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rejected(fp: &str) -> Rejected {
        Rejected {
            fingerprint: fp.into(),
            reason: "invalid peer certificate: UnknownIssuer".into(),
        }
    }

    #[test]
    fn no_pin_asks_first() {
        assert_eq!(
            CertProblem::from_rejected(None, rejected("AA:BB")),
            CertProblem::Unknown {
                fingerprint: "AA:BB".into(),
                reason: "invalid peer certificate: UnknownIssuer".into(),
            }
        );
    }

    #[test]
    fn other_pin_blocks() {
        assert_eq!(
            CertProblem::from_rejected(Some("11:22"), rejected("AA:BB")),
            CertProblem::Changed {
                pinned: "11:22".into(),
                presented: "AA:BB".into(),
            }
        );
    }

    #[test]
    fn pin_compare_ignores_case() {
        // Same fingerprint in another case is not a change.
        assert!(matches!(
            CertProblem::from_rejected(Some("aa:bb"), rejected("AA:BB")),
            CertProblem::Unknown { .. }
        ));
    }
}
