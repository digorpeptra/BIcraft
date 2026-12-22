//! TLS of Exasol's WebSocket connection (`wss://`): the TLS handshake starts as soon as the TCP
//! connection is open, before the WebSocket handshake, when the query asks for encryption
//! (`Exasol.Database(server, "Yes")`).
//!
//! The server certificate is checked against the bundled Mozilla roots and the extra roots of
//! [`Settings::extra_roots`](crate::Settings), for the host name; with
//! [`Settings::trust_server_certificate`](crate::Settings) it is not (still encrypted, the
//! handshake's signatures still checked). A host written with a fingerprint
//! (`host/<SHA-256>`, [`crate::server`]) accepts exactly the certificate whose DER bytes have that
//! SHA-256, whatever signed it ([`Fingerprint`]), as Exasol's drivers do for self-signed
//! certificates. The configuration and the handshake are the wire connectors' shared ones
//! ([`bicraft_data::wire::tls`]).
//!
//! Role: connect connector

use std::sync::Arc;

use bicraft_data::connect::ConnectError;
use bicraft_data::wire::tls::Product;
use rustls::ClientConfig;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::WebPkiSupportedAlgorithms;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};

pub use bicraft_data::wire::tls::pem_certificates;

/// The connector in TLS errors.
pub(crate) const TLS: Product = Product {
    name: crate::proto::PRODUCT,
    env: "BICRAFT_EXASOL",
};

/// The client configuration of the bundled and `extra_roots`, or any certificate.
pub fn config(extra_roots: &[Vec<u8>], trust_any: bool) -> Result<Arc<ClientConfig>, ConnectError> {
    TLS.config(extra_roots, trust_any)
}

/// The upper-case hexadecimal SHA-256 of a certificate's DER bytes.
pub fn fingerprint_of(der: &[u8]) -> String {
    aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, der)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect()
}

/// Accepts the one certificate of a fingerprint, still checking the handshake's signatures.
#[derive(Debug)]
pub struct Fingerprint {
    want: String,
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for Fingerprint {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if fingerprint_of(end_entity.as_ref()) == self.want {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General(
                "the server certificate does not have the fingerprint the server text gives".into(),
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

/// The client configuration that accepts only the certificate of `fingerprint` (upper-case
/// hexadecimal SHA-256).
pub fn pinned(fingerprint: &str) -> Result<Arc<ClientConfig>, ConnectError> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let algorithms = provider.signature_verification_algorithms;
    let builder = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| TLS.tls_error(&e))?;
    let verifier = Fingerprint {
        want: fingerprint.to_ascii_uppercase(),
        algorithms,
    };
    Ok(Arc::new(
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(verifier))
            .with_no_client_auth(),
    ))
}
