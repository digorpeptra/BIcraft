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
//! certificate) while still checking the handshake's signatures. The configuration and the
//! handshake are the wire connectors' shared ones ([`bicraft_data::wire::tls`]).

use std::sync::Arc;

use bicraft_data::connect::ConnectError;
use bicraft_data::wire::tls::Product;
use rustls::ClientConfig;

pub use bicraft_data::wire::tls::pem_certificates;

/// The connector in TLS errors.
pub(crate) const TLS: Product = Product {
    name: crate::proto::PRODUCT,
    env: "BICRAFT_MYSQL",
};

/// The client configuration of `settings`.
pub fn config(extra_roots: &[Vec<u8>], trust_any: bool) -> Result<Arc<ClientConfig>, ConnectError> {
    TLS.config(extra_roots, trust_any)
}
