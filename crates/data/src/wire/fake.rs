//! What the scripted test servers of the wire-protocol SQL connectors share (feature
//! `fake-server`): the server side of TLS with a test certificate, and the listener on an
//! ephemeral port of 127.0.0.1 that serves each connection on a thread of its own, and a proxy
//! that turns a server slow ([`drip_proxy`]). Each crate keeps its protocol and its script; no
//! real database server is involved.
//!
//! Role: serve connector (test)

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use rustls::ServerConfig;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::sign::{CertifiedKey, SingleCertAndKey};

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
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    // not `with_single_cert`, which refuses a version 1 certificate
    let key = provider.key_provider.load_private_key(key).map_err(other)?;
    let chain = SingleCertAndKey::from(CertifiedKey::new(certs, key));
    let builder = ServerConfig::builder_with_provider(provider);
    let builder = if tls12_only {
        builder.with_protocol_versions(&[&rustls::version::TLS12])
    } else {
        builder.with_safe_default_protocol_versions()
    };
    let c = builder
        .map_err(other)?
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(chain));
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
            // a reply written in several parts would otherwise wait for the client's delayed
            // acknowledgement (40 ms on Linux) before its last one
            let _ = stream.set_nodelay(true);
            let (script, tls, seen) = (script.clone(), Arc::clone(&tls), Arc::clone(&s2));
            let _ = bicraft_env::threads::let_go(std::thread::Builder::new(), move || {
                let _ = serve(stream, &script, tls, &seen);
            });
        }
    });
    Ok(Listener { port, seen, thread })
}

/// Runs `work` as a command that is cancelled `after` it began, with how long it went on from then.
pub fn cancelled_after<T>(after: Duration, work: impl FnOnce() -> T) -> (T, Duration) {
    let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let raised = Arc::clone(&flag);
    let _ends = bicraft_env::deadline::stop_with(vec![flag]);
    let begun = std::time::Instant::now();
    let raises = std::thread::spawn(move || {
        std::thread::sleep(after);
        raised.store(true, Ordering::SeqCst);
    });
    let made = work();
    let on = begun.elapsed().saturating_sub(after);
    let _ = raises.join();
    (made, on)
}

/// A proxy on an ephemeral port of 127.0.0.1 in front of the server on `upstream_port`, for the
/// tests of a client's statement deadline: it passes each connection's bytes on both ways, and
/// once the client has sent more than `after` bytes (a statement padded past what the sign-in
/// sends), it passes the server's bytes on one at a time, `gap` apart, until either side closes.
/// TLS goes through it untouched. Returns its port.
pub fn drip_proxy(upstream_port: u16, after: usize, gap: Duration) -> io::Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let Ok(server) = TcpStream::connect(("127.0.0.1", upstream_port)) else {
                continue;
            };
            let sent = Arc::new(AtomicUsize::new(0));
            let (Ok(mut c_in), Ok(mut s_out)) = (client.try_clone(), server.try_clone()) else {
                continue;
            };
            let counted = Arc::clone(&sent);
            let _ = bicraft_env::threads::let_go(std::thread::Builder::new(), move || {
                let mut buf = [0u8; 16 << 10];
                while let Ok(n @ 1..) = c_in.read(&mut buf) {
                    counted.fetch_add(n, Ordering::SeqCst);
                    if buf.get(..n).is_none_or(|b| s_out.write_all(b).is_err()) {
                        break;
                    }
                }
                let _ = s_out.shutdown(Shutdown::Both);
            });
            let (mut s_in, mut c_out) = (server, client);
            let _ = bicraft_env::threads::let_go(std::thread::Builder::new(), move || {
                let mut buf = [0u8; 16 << 10];
                'copy: while let Ok(n @ 1..) = s_in.read(&mut buf) {
                    let Some(bytes) = buf.get(..n) else { break };
                    if sent.load(Ordering::SeqCst) <= after {
                        if c_out.write_all(bytes).is_err() {
                            break;
                        }
                        continue;
                    }
                    for b in bytes {
                        std::thread::sleep(gap);
                        if c_out.write_all(std::slice::from_ref(b)).is_err() {
                            break 'copy;
                        }
                    }
                }
                let _ = c_out.shutdown(Shutdown::Both);
            });
        }
    });
    Ok(port)
}
