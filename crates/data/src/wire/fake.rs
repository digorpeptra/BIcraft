//! What the scripted test servers of the wire-protocol SQL connectors share (feature
//! `fake-server`): the server side of TLS with a test certificate, and the listener on an
//! ephemeral port of 127.0.0.1 that serves each connection on a thread of its own. Each crate
//! keeps its protocol and its script; no real database server is involved.
//!
//! Role: serve connector (test)

use std::io;
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use rustls::ServerConfig;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};

fn other(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

/// The server configuration of the certificate chain `cert_pem` and its key `key_pem`: TLS 1.2
/// only when `tls12_only` (SQL Server negotiates TLS 1.2 inside TDS 7.x), else the safe default
/// versions.
pub fn server_config(cert_pem: &[u8], key_pem: &[u8], tls12_only: bool) -> io::Result<Arc<ServerConfig>> {
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(cert_pem)
        .collect::<Result<_, _>>()
        .map_err(|e| other(format!("{e:?}")))?;
    let key = PrivateKeyDer::from_pem_slice(key_pem).map_err(|e| other(format!("{e:?}")))?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = ServerConfig::builder_with_provider(provider);
    let builder = if tls12_only {
        builder.with_protocol_versions(&[&rustls::version::TLS12])
    } else {
        builder.with_safe_default_protocol_versions()
    };
    let c = builder
        .map_err(other)?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(other)?;
    Ok(Arc::new(c))
}

/// A running listener: its port, what its connections saw, and its thread (it stops with the
/// test process).
pub struct Listener<T> {
    pub port: u16,
    pub seen: Arc<Mutex<T>>,
    pub thread: JoinHandle<()>,
}

/// Listens on an ephemeral port of 127.0.0.1 and runs `serve` on each connection, on a thread
/// of its own, with a copy of `script`, the TLS configuration `tls` and the shared notes.
pub fn listen<S, T>(
    script: S,
    tls: Arc<ServerConfig>,
    serve: fn(TcpStream, &S, Arc<ServerConfig>, &Mutex<T>) -> io::Result<()>,
) -> io::Result<Listener<T>>
where
    S: Clone + Send + 'static,
    T: Default + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let seen = Arc::new(Mutex::new(T::default()));
    let s2 = Arc::clone(&seen);
    let thread = std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (script, tls, seen) = (script.clone(), Arc::clone(&tls), Arc::clone(&s2));
            std::thread::spawn(move || {
                let _ = serve(stream, &script, tls, &seen);
            });
        }
    });
    Ok(Listener { port, seen, thread })
}
