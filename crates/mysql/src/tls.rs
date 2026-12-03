//! TLS for the MySQL protocol (MySQL Source Code Documentation, *Connection Phase*,
//! `Protocol::SSLRequest`): the server advertises `CLIENT_SSL` in its handshake, the client sends
//! `SSLRequest`, and the TLS handshake then runs on the bare TCP stream, every later packet
//! travelling inside TLS records. BIcraft asks for TLS on every
//! connection and, unless the caller turned encryption off, never falls back to an unencrypted
//! one.
//!
//! The server certificate is checked against the bundled Mozilla roots (`webpki-roots`) and the
//! extra roots of [`Settings::extra_roots`](crate::Settings), for the host name of the server;
//! [`Settings::trust_server_certificate`](crate::Settings) skips that check (a self-signed
//! certificate) while still checking the handshake's signatures. The configuration is the SQL
//! Server and PostgreSQL connectors' (`crates/postgres/src/tls.rs`).

use std::sync::Arc;

use bicraft_data::connect::{ConnectError, ConnectErrorKind};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::WebPkiSupportedAlgorithms;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};

pub(crate) fn tls_error(e: &rustls::Error) -> ConnectError {
    ConnectError::new(
        ConnectErrorKind::Network,
        format!(
            "MySQL: the TLS connection failed ({e}); a server with a self-signed certificate \
             needs its CA (BICRAFT_MYSQL_CA_FILE) or BICRAFT_MYSQL_TRUST_SERVER_CERTIFICATE=1"
        ),
    )
}

/// Accepts any certificate, still checking the handshake signatures with the provider's
/// algorithms.
#[derive(Debug)]
struct TrustAny(WebPkiSupportedAlgorithms);

impl ServerCertVerifier for TrustAny {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_schemes()
    }
}

/// The client configuration of `settings`.
pub fn config(extra_roots: &[Vec<u8>], trust_any: bool) -> Result<Arc<ClientConfig>, ConnectError> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .map_err(|e| tls_error(&e))?;
    let config = if trust_any {
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(TrustAny(provider.signature_verification_algorithms)))
            .with_no_client_auth()
    } else {
        let mut roots = RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        for der in extra_roots {
            roots.add(CertificateDer::from(der.clone())).map_err(|e| {
                ConnectError::new(
                    ConnectErrorKind::Unsupported,
                    format!("MySQL CA certificate: {e}"),
                )
            })?;
        }
        builder.with_root_certificates(roots).with_no_client_auth()
    };
    Ok(Arc::new(config))
}

/// The certificates of a PEM text (`-----BEGIN CERTIFICATE-----` blocks).
pub fn pem_certificates(text: &[u8]) -> Result<Vec<Vec<u8>>, String> {
    use rustls::pki_types::pem::PemObject;
    let certs: Vec<Vec<u8>> = CertificateDer::pem_slice_iter(text)
        .map(|c| c.map(|c| c.as_ref().to_vec()))
        .collect::<Result<_, _>>()
        .map_err(|e| format!("not a PEM certificate file ({e:?})"))?;
    if certs.is_empty() {
        return Err("no certificate in the file".into());
    }
    Ok(certs)
}
