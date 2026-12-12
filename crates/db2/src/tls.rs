//! TLS for DRDA: a Db2 server listens for TLS connections on a port of its own (`SSL_SVCENAME`),
//! where the TLS handshake starts as soon as the TCP connection is open, before any DRDA
//! message. BIcraft connects only that way, so the password and the data never cross the
//! network in clear.
//!
//! The server certificate is checked against the bundled Mozilla roots (`webpki-roots`) and the
//! extra roots of [`Settings::extra_roots`](crate::Settings), for the host name of the server;
//! [`Settings::trust_server_certificate`](crate::Settings) skips that check (a self-signed
//! certificate) while still checking the handshake's signatures. The configuration and the
//! handshake are the wire connectors' shared ones ([`bicraft_data::wire::tls`]).
//!
//! Role: connect connector

use std::sync::Arc;

use bicraft_data::connect::ConnectError;
use bicraft_data::wire::tls::Product;
use rustls::ClientConfig;

pub use bicraft_data::wire::tls::pem_certificates;

/// The connector in TLS errors.
pub(crate) const TLS: Product = Product {
    name: crate::ddm::PRODUCT,
    env: "BICRAFT_DB2",
};

/// The client configuration of `settings`.
pub fn config(extra_roots: &[Vec<u8>], trust_any: bool) -> Result<Arc<ClientConfig>, ConnectError> {
    TLS.config(extra_roots, trust_any)
}
