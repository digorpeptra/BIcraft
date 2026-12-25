//! TLS of the wire-protocol SQL connectors (feature `tls`): rustls with aws-lc-rs, without an async
//! runtime or OpenSSL. The server certificate is checked against the bundled Mozilla roots
//! (`webpki-roots`), the system's and the organization's own ([`bicraft_env::authority`]) and the
//! connector's extra roots, for the host name of the server; trusting
//! any certificate skips that check (a self-signed certificate) while still checking the
//! handshake's signatures. Each connector names itself and its environment variables in the
//! errors through a [`Product`].
//!
//! Role: connect connector

use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

use bicraft_env::authority;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::WebPkiSupportedAlgorithms;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    CertificateError, ClientConfig, ClientConnection, DigitallySignedStruct, RootCertStore, SignatureScheme,
    StreamOwned,
};

use crate::connect::{ConnectError, ConnectErrorKind};

/// A connector as its TLS errors name it.
#[derive(Debug, Clone, Copy)]
pub struct Product {
    /// `MySQL`, `PostgreSQL`, `SQL Server`.
    pub name: &'static str,
    /// The prefix of its environment variables (`BICRAFT_MYSQL`): `{env}_CA_FILE` and
    /// `{env}_TRUST_SERVER_CERTIFICATE`.
    pub env: &'static str,
}

impl Product {
    /// A failed TLS connection, with the settings that accept a self-signed certificate.
    pub fn tls_error(&self, e: &rustls::Error) -> ConnectError {
        let (name, env) = (self.name, self.env);
        let own = authority::CA_FILE;
        if authority::self_signed(e) {
            return ConnectError::new(
                ConnectErrorKind::Network,
                format!(
                    "{name}: the TLS connection failed: the server signed its certificate itself. Get that \
                     certificate's file (PEM) from the server's administrator and name it in {env}_CA_FILE \
                     ({own} for every source), or add it to this system's trusted certificates; \
                     {env}_TRUST_SERVER_CERTIFICATE=1 connects without checking who the server is"
                ),
            );
        }
        ConnectError::new(
            ConnectErrorKind::Network,
            format!(
                "{name}: the TLS connection failed ({e}); a server with a self-signed certificate \
                 needs its CA ({env}_CA_FILE, or {own} for every source) or \
                 {env}_TRUST_SERVER_CERTIFICATE=1"
            ),
        )
    }

    /// The client configuration: the bundled roots and `extra_roots` (DER), or any certificate
    /// when `trust_any`.
    pub fn config(
        &self,
        extra_roots: &[Vec<u8>],
        trust_any: bool,
    ) -> Result<Arc<ClientConfig>, ConnectError> {
        if !trust_any {
            let mut own = RootCertStore::empty();
            for der in extra_roots {
                own.add(CertificateDer::from(der.clone())).map_err(|e| {
                    ConnectError::new(
                        ConnectErrorKind::Unsupported,
                        format!("{} CA certificate: {e}", self.name),
                    )
                })?;
            }
            return authority::client_config(extra_roots).map_err(|e| {
                ConnectError::new(ConnectErrorKind::Unsupported, format!("{}: {e}", self.name))
            });
        }
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = ClientConfig::builder_with_provider(Arc::clone(&provider))
            .with_safe_default_protocol_versions()
            .map_err(|e| self.tls_error(&e))?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(TrustAny(provider.signature_verification_algorithms)))
            .with_no_client_auth();
        Ok(Arc::new(config))
    }

    /// The configuration kept in `slot`, made at the first call ([`Product::config`]).
    pub fn cached_config(
        &self,
        slot: &Mutex<Option<Arc<ClientConfig>>>,
        extra_roots: &[Vec<u8>],
        trust_any: bool,
    ) -> Result<Arc<ClientConfig>, ConnectError> {
        let mut slot = match slot.lock() {
            Ok(s) => s,
            Err(p) => p.into_inner(),
        };
        if let Some(c) = slot.as_ref() {
            return Ok(Arc::clone(c));
        }
        let c = self.config(extra_roots, trust_any)?;
        *slot = Some(Arc::clone(&c));
        Ok(c)
    }

    /// The TLS handshake on the bare stream `tcp` (the protocol's request for encryption already
    /// answered), for the server `host`; at most 64 rounds.
    pub fn handshake<S: Read + Write>(
        &self,
        tcp: S,
        config: Arc<ClientConfig>,
        host: &str,
    ) -> Result<StreamOwned<ClientConnection, S>, ConnectError> {
        let name = ServerName::try_from(host.to_string()).map_err(|_| {
            ConnectError::new(
                ConnectErrorKind::Unsupported,
                format!("{}: `{host}` is not a host name", self.name),
            )
        })?;
        let conn = ClientConnection::new(config, name).map_err(|e| self.tls_error(&e))?;
        let mut stream = StreamOwned::new(conn, tcp);
        for _ in 0..64 {
            if !stream.conn.is_handshaking() {
                return Ok(stream);
            }
            stream.conn.complete_io(&mut stream.sock).map_err(|e| {
                match e.get_ref().and_then(|i| i.downcast_ref::<rustls::Error>()) {
                    Some(t) => self.tls_error(t),
                    None => super::io_error(self.name, &e),
                }
            })?;
        }
        Err(super::protocol(self.name, "the TLS handshake did not finish"))
    }
}

/// Accepts any certificate, still checking the handshake signatures with the provider's
/// algorithms, except under a certificate that cannot be read ([`unread`]).
#[derive(Debug)]
struct TrustAny(WebPkiSupportedAlgorithms);

/// The outcome of a signature check whose certificate the verifier cannot read is accepted: the
/// certificate SQL Server makes for itself is an X.509 version 1 one, which `webpki` refuses to
/// parse. No certificate is authenticated here, so a signature under one proves nothing about who
/// the server is. A signature that was checked and is wrong stays an error.
fn unread(
    r: Result<HandshakeSignatureValid, rustls::Error>,
) -> Result<HandshakeSignatureValid, rustls::Error> {
    match r {
        Err(rustls::Error::InvalidCertificate(
            CertificateError::Other(_) | CertificateError::BadEncoding,
        )) => Ok(HandshakeSignatureValid::assertion()),
        other => other,
    }
}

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
        unread(rustls::crypto::verify_tls12_signature(
            message, cert, dss, &self.0,
        ))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        unread(rustls::crypto::verify_tls13_signature(
            message, cert, dss, &self.0,
        ))
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_schemes()
    }
}

/// The certificates of a PEM text (`-----BEGIN CERTIFICATE-----` blocks).
pub fn pem_certificates(text: &[u8]) -> Result<Vec<Vec<u8>>, String> {
    use rustls::pki_types::pem::PemObject;
    let certs: Vec<Vec<u8>> = CertificateDer::pem_slice_iter(text)
        .map(|c| c.map(|c| c.as_ref().to_vec()))
        .collect::<Result<_, _>>()
        .map_err(|_| "not a PEM certificate file, or a damaged one".to_string())?;
    if certs.is_empty() {
        return Err("no certificate in the file".into());
    }
    Ok(certs)
}
