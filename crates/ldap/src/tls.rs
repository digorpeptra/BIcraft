//! TLS for LDAP: LDAPS, where the TLS handshake starts as soon as the TCP connection is open
//! (port 636), or StartTLS on the LDAP port (RFC 4511 section 4.14), where it starts after the
//! server accepted the extended operation. The password never crosses the network in clear.
//!
//! The server certificate is checked against the bundled Mozilla roots (`webpki-roots`) and the
//! extra roots of [`Settings::extra_roots`](crate::Settings), for the host name of the server;
//! [`Settings::trust_server_certificate`](crate::Settings) skips that check (a self-signed
//! certificate) while still checking the handshake's signatures. The configuration and the
//! handshake are the wire connectors' shared ones ([`bicraft_data::wire::tls`]).
//!
//! Role: connect connector

use bicraft_data::wire::tls::Product;

pub use bicraft_data::wire::tls::pem_certificates;

/// The connector in TLS errors.
pub(crate) const TLS: Product = Product {
    name: crate::PRODUCT,
    env: "BICRAFT_ACTIVEDIRECTORY",
};
