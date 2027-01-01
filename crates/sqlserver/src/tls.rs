//! TLS for TDS 7.x ([MS-TDS] 2.2.6.5, 3.2.5.2): after `PRELOGIN`, the TLS handshake travels in
//! the payload of `PRELOGIN` packets; once it is done, every TDS packet is sent inside TLS
//! records on the bare TCP stream. BIcraft always asks for encryption (`ENCRYPT_ON`) and never
//! falls back to an unencrypted connection.
//!
//! The server certificate is checked against the bundled Mozilla roots (`webpki-roots`) and the
//! extra roots of [`Settings::extra_roots`](crate::Settings), for the host name of the server;
//! [`Settings::trust_server_certificate`](crate::Settings) skips that check (a self-signed
//! certificate) while still checking the handshake's signatures. The configuration is the wire
//! connectors' shared one ([`bicraft_data::wire::tls`]).

use std::io::{Read, Write};
use std::sync::Arc;

use bicraft_data::connect::{ConnectError, ConnectErrorKind};
use bicraft_data::wire::tls::Product;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection};

pub use bicraft_data::wire::tls::pem_certificates;

use crate::packet::{self, PRELOGIN, REPLY};
use crate::wire::{io_error, protocol, stopped};

/// The connector in TLS errors.
pub(crate) const TLS: Product = Product {
    name: crate::wire::PRODUCT,
    env: "BICRAFT_SQLSERVER",
};

fn tls_error(e: &rustls::Error) -> ConnectError {
    TLS.tls_error(e)
}

/// The client configuration of `settings`.
pub fn config(extra_roots: &[Vec<u8>], trust_any: bool) -> Result<Arc<ClientConfig>, ConnectError> {
    TLS.config(extra_roots, trust_any)
}

/// The TLS handshake inside `PRELOGIN` packets; then the stream is TLS.
pub fn handshake<S: Read + Write>(
    tcp: &mut S,
    config: Arc<ClientConfig>,
    host: &str,
) -> Result<ClientConnection, ConnectError> {
    let name = ServerName::try_from(host.to_string()).map_err(|_| {
        ConnectError::new(
            ConnectErrorKind::Unsupported,
            format!("`{host}` is not a host name"),
        )
    })?;
    let mut conn = ClientConnection::new(config, name).map_err(|e| tls_error(&e))?;
    for _ in 0..64 {
        if conn.wants_write() {
            let mut out = Vec::new();
            while conn.wants_write() {
                conn.write_tls(&mut out).map_err(|e| io_error(&e))?;
            }
            packet::write_message(tcp, PRELOGIN, &out, 4096).map_err(|e| io_error(&e))?;
            continue;
        }
        if !conn.is_handshaking() {
            return Ok(conn);
        }
        let mut msg = Vec::new();
        packet::Message::new(tcp, &[PRELOGIN, REPLY], 1 << 20)
            .read_to_end(&mut msg)
            .map_err(|e| io_error(&e))?;
        if msg.is_empty() {
            return Err(protocol("the server sent an empty TLS handshake message"));
        }
        let mut rd = msg.as_slice();
        while !rd.is_empty() {
            conn.read_tls(&mut rd).map_err(|e| io_error(&e))?;
            conn.process_new_packets().map_err(|e| tls_error(&e))?;
        }
    }
    Err(stopped("the TLS handshake did not finish"))
}
