//! TLS served by the server itself: the certificate and key from PEM files, verified client
//! certificates (optional, or required on every connection) checked against their CAs'
//! revocation lists, and the handshake on the connection's own thread under a deadline.
//! Role: serve http (server)
//!
//! rustls with the aws-lc-rs provider ([`install_crypto_provider`]), TLS 1.2 and 1.3. The handshake runs in [`TlsAcceptor::accept`],
//! which a connection handler calls on its own thread, never on the accept thread: a client that
//! stalls its handshake holds only its own connection, until the handshake deadline closes it.
//!
//! An acceptor made from files reads them again on [`TlsAcceptor::reload`]: when their contents
//! changed (a renewed certificate, a Secret update, a CA's new revocation list), new connections
//! get the new configuration,
//! while connections already open keep theirs; a bad new set keeps the previous configuration.
//!
//! With [`TlsAcceptor::require_client_certs`], [`TlsAcceptor::accept`] fails the handshake of a
//! client that presents no certificate; [`TlsAcceptor::accept_optional_client_cert`] keeps the
//! certificate optional, for a port whose callers present none (the probes on the metrics port).
//!
//! With [`TlsAcceptor::client_ocsp`], a client certificate is also checked by OCSP during the
//! handshake ([`crate::ocsp`]); reloads keep the check and its cache.

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, CertificateRevocationListDer, PrivateKeyDer};
use rustls::server::WebPkiClientVerifier;
use rustls::server::danger::ClientCertVerifier;
use rustls::{RootCertStore, ServerConfig, ServerConnection};

use crate::Conn;
use crate::ocsp::{Checker, OcspMode, OcspVerifier};

/// Installs aws-lc-rs, the one cryptography provider of the build, as the process default of
/// rustls, which the HTTPS clients (ureq) take; each program calls it once, at start.
pub fn install_crypto_provider() {
    // the only error is a default installed already, and no other provider is compiled in
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

/// How long a client gets to finish its TLS handshake unless [`TlsAcceptor::handshake_timeout`]
/// says otherwise.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// The largest PEM file read (a certificate chain, a key or a CA bundle).
const MAX_PEM_BYTES: u64 = 1 << 20;

/// The largest revocation list read: a busy CA's list outgrows a certificate file.
const MAX_CRL_BYTES: u64 = 16 << 20;

/// A TLS session shared by the handles of one connection ([`Conn::try_clone`]).
pub(crate) type Session = Arc<Mutex<ServerConnection>>;

/// The server side of TLS: its configuration and the handshake deadline. Clones share the
/// configuration, so a [`TlsAcceptor::reload`] on one applies to all.
#[derive(Clone)]
pub struct TlsAcceptor {
    config: Arc<RwLock<Configs>>,
    timeout: Duration,
    client_certs: bool,
    /// [`TlsAcceptor::require_client_certs`]: [`TlsAcceptor::accept`] uses `Configs::required`.
    require: bool,
    files: Option<Arc<Files>>,
    /// What the configurations were built from, to build them again with OCSP.
    source: Arc<Pems>,
    /// [`TlsAcceptor::client_ocsp`]: the OCSP check, its cache shared by reloads.
    ocsp: Option<Arc<Checker>>,
}

/// The configurations of one set of files: a client certificate optional (or not asked for),
/// and, with a client CA, the same one requiring it.
#[derive(Clone)]
struct Configs {
    optional: Arc<ServerConfig>,
    required: Option<Arc<ServerConfig>>,
}

/// The files an acceptor was made from, and the SHA-256 of what was last read from them.
struct Files {
    cert: PathBuf,
    key: PathBuf,
    client_ca: Option<PathBuf>,
    client_crls: Vec<PathBuf>,
    seen: Mutex<[u8; 32]>,
}

impl std::fmt::Debug for TlsAcceptor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TlsAcceptor")
            .field("timeout", &self.timeout)
            .field("client_certs", &self.client_certs)
            .field("require", &self.require)
            .field("ocsp", &self.ocsp.as_ref().map(|c| c.mode))
            .finish_non_exhaustive()
    }
}

impl TlsAcceptor {
    /// The acceptor of the certificate chain `cert` and its private key `key` (PEM files: the
    /// leaf first, then any intermediates; a PKCS#8, PKCS#1 or SEC1 key). With `client_ca` (a PEM
    /// bundle of CA certificates), clients are asked for a certificate, and one they present must
    /// chain to one of those CAs; a client may still present none. Each of `client_crls` (PEM
    /// or DER certificate revocation lists, only with `client_ca`) is checked against the
    /// client's chain with rustls' default policy: a certificate one of them revokes fails the
    /// handshake, and so does one no list covers; a list past its next update is still used.
    /// The error says which file is unreadable or wrong, or that the key does not match the
    /// certificate.
    pub fn from_pem_files(
        cert: &Path,
        key: &Path,
        client_ca: Option<&Path>,
        client_crls: &[PathBuf],
    ) -> Result<TlsAcceptor, String> {
        let files = Files {
            cert: cert.to_path_buf(),
            key: key.to_path_buf(),
            client_ca: client_ca.map(Path::to_path_buf),
            client_crls: client_crls.to_vec(),
            seen: Mutex::new([0; 32]),
        };
        let (pems, fingerprint) = files.read()?;
        let acceptor = files.parse(&pems, None)?;
        *files.seen.lock().unwrap_or_else(|e| e.into_inner()) = fingerprint;
        Ok(TlsAcceptor {
            files: Some(Arc::new(files)),
            ..acceptor
        })
    }

    /// Reads the files of [`TlsAcceptor::from_pem_files`] again and, when their contents
    /// changed, makes new connections use them: `Ok(true)`. `Ok(false)`: nothing changed since
    /// the last call, or the acceptor was not made from files. A changed set that is unreadable
    /// or wrong (the errors of `from_pem_files`) keeps the previous configuration and is
    /// reported once, not on every call while the files stay the same. Connections already open
    /// keep the configuration of their handshake. Whether clients are asked for a certificate, and
    /// whether one is required, stays as at the start.
    pub fn reload(&self) -> Result<bool, String> {
        let Some(files) = &self.files else {
            return Ok(false);
        };
        let read = files.read();
        let fingerprint = match &read {
            Ok((_, f)) => *f,
            Err(e) => sha256(&[format!("error: {e}").as_bytes()]),
        };
        {
            let mut seen = files.seen.lock().unwrap_or_else(|e| e.into_inner());
            if *seen == fingerprint {
                return Ok(false);
            }
            *seen = fingerprint;
        }
        let (pems, _) = read?;
        let fresh = files.parse(&pems, self.ocsp.as_ref())?;
        let configs = fresh.configs();
        *self.config.write().unwrap_or_else(|e| e.into_inner()) = configs;
        Ok(true)
    }

    /// The configurations new connections get.
    fn configs(&self) -> Configs {
        self.config.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// [`TlsAcceptor::from_pem_files`] on the files' contents.
    pub fn from_pem(
        cert: &[u8],
        key: &[u8],
        client_ca: Option<&[u8]>,
        client_crls: &[&[u8]],
    ) -> Result<TlsAcceptor, PemError> {
        TlsAcceptor::build(cert, key, client_ca, client_crls, None)
    }

    /// [`TlsAcceptor::from_pem`], client certificates also checked by `ocsp`.
    fn build(
        cert: &[u8],
        key: &[u8],
        client_ca: Option<&[u8]>,
        client_crls: &[&[u8]],
        ocsp: Option<&Arc<Checker>>,
    ) -> Result<TlsAcceptor, PemError> {
        let source = Arc::new((
            cert.to_vec(),
            key.to_vec(),
            client_ca.map(<[u8]>::to_vec),
            client_crls.iter().map(|l| l.to_vec()).collect(),
        ));
        let chain: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(cert)
            .collect::<Result<_, _>>()
            .map_err(|_| PemError::Cert("not a PEM certificate chain, or a damaged one".to_string()))?;
        if chain.is_empty() {
            return Err(PemError::Cert("no certificate in the file".into()));
        }
        let key = PrivateKeyDer::from_pem_slice(key)
            .map_err(|_| PemError::Key("not a PEM private key, or a damaged one".to_string()))?;
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let builder = || {
            ServerConfig::builder_with_provider(Arc::clone(&provider))
                .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])
                .map_err(|e| PemError::Cert(e.to_string()))
        };
        // the client certificate verifiers: optional, and required (`None` without a client CA)
        let verifiers = match client_ca {
            None if !client_crls.is_empty() => {
                return Err(PemError::ClientCrl(
                    0,
                    "a revocation list needs a client CA".into(),
                ));
            }
            None => None,
            Some(pem) => {
                let mut roots = RootCertStore::empty();
                let mut ca_certs = Vec::new();
                for c in CertificateDer::pem_slice_iter(pem) {
                    let c = c.map_err(|_| {
                        PemError::ClientCa("not a PEM certificate bundle, or a damaged one".to_string())
                    })?;
                    ca_certs.push(c.clone());
                    roots
                        .add(c)
                        .map_err(|e| PemError::ClientCa(format!("not a usable CA certificate ({e})")))?;
                }
                if roots.is_empty() {
                    return Err(PemError::ClientCa("no CA certificate in the file".into()));
                }
                let roots = Arc::new(roots);
                let ca_certs = Arc::new(ca_certs);
                let lists = client_crls
                    .iter()
                    .enumerate()
                    .map(|(i, l)| parse_crl(l).map_err(|why| PemError::ClientCrl(i, why)))
                    .collect::<Result<Vec<_>, _>>()?;
                // `relaxed`: a certificate no list covers is let in (OCSP then gives its status)
                let verifier =
                    |crls: Vec<CertificateRevocationListDer<'static>>, required: bool, relaxed: bool| {
                        let b = WebPkiClientVerifier::builder_with_provider(
                            Arc::clone(&roots),
                            Arc::clone(&provider),
                        )
                        .with_crls(crls);
                        let b = if relaxed {
                            b.allow_unknown_revocation_status()
                        } else {
                            b
                        };
                        if required { b } else { b.allow_unauthenticated() }.build()
                    };
                let build = |required: bool, relaxed: bool| {
                    verifier(lists.concat(), required, relaxed).map_err(|e| {
                        // the list rustls could not read, found by trying each alone
                        match lists
                            .iter()
                            .position(|l| verifier(l.clone(), required, relaxed).is_err())
                        {
                            Some(i) => PemError::ClientCrl(i, format!("not a usable revocation list ({e})")),
                            None => PemError::ClientCa(e.to_string()),
                        }
                    })
                };
                let with_ocsp = |required: bool| -> Result<Arc<dyn ClientCertVerifier>, PemError> {
                    let full = build(required, false)?;
                    let Some(checker) = ocsp else {
                        return Ok(full);
                    };
                    let relaxed = if lists.is_empty() {
                        Arc::clone(&full)
                    } else {
                        build(required, true)?
                    };
                    Ok(Arc::new(OcspVerifier {
                        full,
                        relaxed,
                        checker: Arc::clone(checker),
                        roots: Arc::clone(&ca_certs),
                    }))
                };
                Some((with_ocsp(false)?, with_ocsp(true)?))
            }
        };
        let finish = |builder: rustls::ConfigBuilder<ServerConfig, rustls::server::WantsServerCert>| {
            let mut config =
                builder
                    .with_single_cert(chain.clone(), key.clone_key())
                    .map_err(|e| match e {
                        rustls::Error::InconsistentKeys(_) => {
                            PemError::Key("the private key does not match the certificate".into())
                        }
                        other => PemError::Key(other.to_string()),
                    })?;
            config.alpn_protocols = vec![b"http/1.1".to_vec()];
            Ok::<_, PemError>(Arc::new(config))
        };
        let configs = match verifiers {
            None => Configs {
                optional: finish(builder()?.with_no_client_auth())?,
                required: None,
            },
            Some((optional, required)) => Configs {
                optional: finish(builder()?.with_client_cert_verifier(optional))?,
                required: Some(finish(builder()?.with_client_cert_verifier(required))?),
            },
        };
        Ok(TlsAcceptor {
            config: Arc::new(RwLock::new(configs)),
            timeout: HANDSHAKE_TIMEOUT,
            client_certs: client_ca.is_some(),
            require: false,
            files: None,
            source,
            ocsp: ocsp.cloned(),
        })
    }

    /// The same acceptor checking client certificates by OCSP too ([`crate::ocsp`]):
    /// [`OcspMode::Prefer`] asks the responder a certificate names and lets the revocation lists
    /// decide when it gives no answer that counts; [`OcspMode::Require`] fails the handshake of
    /// a certificate whose status OCSP does not give. Reloads keep the check and its cache.
    /// [`OcspMode::Off`] changes nothing. The error: the acceptor has no client CA.
    pub fn client_ocsp(self, mode: OcspMode) -> Result<TlsAcceptor, String> {
        if mode == OcspMode::Off {
            return Ok(self);
        }
        if !self.client_certs {
            return Err("OCSP for client certificates needs a client CA".into());
        }
        self.with_checker(Arc::new(Checker::new(mode)))
    }

    /// The configurations built again from the same contents with the OCSP check `checker`.
    pub(crate) fn with_checker(mut self, checker: Arc<Checker>) -> Result<TlsAcceptor, String> {
        let (cert, key, ca, crls) = &*self.source;
        let crls: Vec<&[u8]> = crls.iter().map(Vec::as_slice).collect();
        let fresh =
            TlsAcceptor::build(cert, key, ca.as_deref(), &crls, Some(&checker)).map_err(|e| match e {
                PemError::Cert(why)
                | PemError::Key(why)
                | PemError::ClientCa(why)
                | PemError::ClientCrl(_, why) => why,
            })?;
        self.config = Arc::new(RwLock::new(fresh.configs()));
        self.ocsp = Some(checker);
        Ok(self)
    }

    /// The same acceptor requiring a client certificate on [`TlsAcceptor::accept`]: a client that
    /// presents none fails the handshake, as does one whose certificate the client CA did not
    /// sign or a revocation list revokes. Reloads keep it required. The error: the acceptor has
    /// no client CA.
    pub fn require_client_certs(mut self) -> Result<TlsAcceptor, String> {
        if !self.client_certs {
            return Err("requiring a client certificate needs a client CA".into());
        }
        self.require = true;
        Ok(self)
    }

    /// Whether [`TlsAcceptor::accept`] requires a client certificate.
    pub fn requires_client_certs(&self) -> bool {
        self.require
    }

    /// The same acceptor with another handshake deadline.
    #[must_use]
    pub fn handshake_timeout(mut self, timeout: Duration) -> TlsAcceptor {
        self.timeout = timeout;
        self
    }

    /// Whether clients are asked for a certificate.
    pub fn verifies_client_certs(&self) -> bool {
        self.client_certs
    }

    /// Runs the handshake on `tcp` (call it on the connection's own thread) within the deadline;
    /// the read and write timeouts it set stay until the caller sets its own. An error closes the
    /// connection: not TLS, a handshake that failed, or one that did not end in time.
    /// With [`TlsAcceptor::require_client_certs`], a client presenting no certificate fails it.
    pub fn accept(&self, tcp: TcpStream) -> io::Result<Conn> {
        let configs = self.configs();
        let config = match configs.required {
            Some(required) if self.require => required,
            _ => configs.optional,
        };
        self.handshake(config, tcp)
    }

    /// [`TlsAcceptor::accept`] with the client certificate optional even when
    /// [`TlsAcceptor::require_client_certs`] requires it there (a certificate presented is still
    /// verified): for a port whose callers present none, such as probes.
    pub fn accept_optional_client_cert(&self, tcp: TcpStream) -> io::Result<Conn> {
        self.handshake(self.configs().optional, tcp)
    }

    fn handshake(&self, config: Arc<ServerConfig>, mut tcp: TcpStream) -> io::Result<Conn> {
        let mut tls = ServerConnection::new(config).map_err(io::Error::other)?;
        let deadline = Instant::now()
            .checked_add(self.timeout)
            .unwrap_or_else(Instant::now);
        while tls.is_handshaking() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "TLS handshake timed out"));
            }
            tcp.set_read_timeout(Some(left))?;
            tcp.set_write_timeout(Some(left))?;
            while tls.wants_write() {
                tls.write_tls(&mut tcp)?;
            }
            if !tls.is_handshaking() {
                break;
            }
            if !tls.wants_read() {
                return Err(io::Error::other("TLS handshake stuck"));
            }
            if tls.read_tls(&mut tcp)? == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            process(&mut tls, &mut tcp)?;
        }
        while tls.wants_write() {
            tls.write_tls(&mut tcp)?;
        }
        Ok(Conn {
            tcp,
            tls: Some(Arc::new(Mutex::new(tls))),
            pace: crate::Pace::new(crate::Patience::default()),
        })
    }
}

/// Why PEM contents give no acceptor, by file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PemError {
    Cert(String),
    Key(String),
    ClientCa(String),
    /// The revocation list at this index of `client_crls`.
    ClientCrl(usize, String),
}

/// The contents of an acceptor's files: certificate chain, key, client CA bundle, revocation
/// lists.
type Pems = (Vec<u8>, Vec<u8>, Option<Vec<u8>>, Vec<Vec<u8>>);

impl Files {
    /// Each file read once, and the SHA-256 of what was read.
    fn read(&self) -> Result<(Pems, [u8; 32]), String> {
        let cert = read_pem(&self.cert)?;
        let key = read_pem(&self.key)?;
        let ca = self.client_ca.as_deref().map(read_pem).transpose()?;
        let crls = self
            .client_crls
            .iter()
            .map(|p| read_capped(p, MAX_CRL_BYTES))
            .collect::<Result<Vec<_>, _>>()?;
        let mut parts: Vec<&[u8]> = vec![&cert, &key, ca.as_deref().unwrap_or_default()];
        parts.extend(crls.iter().map(Vec::as_slice));
        let fingerprint = sha256(&parts);
        Ok(((cert, key, ca, crls), fingerprint))
    }

    /// The acceptor of the contents read (with the OCSP check `ocsp`), the error naming the file
    /// that is wrong.
    fn parse(
        &self,
        (cert, key, ca, crls): &Pems,
        ocsp: Option<&Arc<Checker>>,
    ) -> Result<TlsAcceptor, String> {
        let crls: Vec<&[u8]> = crls.iter().map(Vec::as_slice).collect();
        TlsAcceptor::build(cert, key, ca.as_deref(), &crls, ocsp).map_err(|e| match e {
            PemError::Cert(why) => format!("{}: {why}", self.cert.display()),
            PemError::Key(why) => format!("{}: {why}", self.key.display()),
            PemError::ClientCa(why) => format!(
                "{}: {why}",
                self.client_ca
                    .as_deref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            ),
            PemError::ClientCrl(i, why) => format!(
                "{}: {why}",
                self.client_crls
                    .get(i)
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            ),
        })
    }
}

/// The revocation lists of one file: PEM (`X509 CRL` sections, at least one) or one DER list.
/// rustls reads their contents when the verifier is built.
fn parse_crl(bytes: &[u8]) -> Result<Vec<CertificateRevocationListDer<'static>>, String> {
    if !bytes.windows(11).any(|w| w == b"-----BEGIN ") {
        return Ok(vec![CertificateRevocationListDer::from(bytes.to_vec())]);
    }
    let lists: Vec<_> = CertificateRevocationListDer::pem_slice_iter(bytes)
        .collect::<Result<_, _>>()
        .map_err(|_| "not a PEM revocation list, or a damaged one".to_string())?;
    if lists.is_empty() {
        return Err("no revocation list (X509 CRL) in the file".into());
    }
    Ok(lists)
}

/// The SHA-256 of `parts`, each preceded by its length.
pub(crate) fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut ctx = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256);
    for p in parts {
        ctx.update(&u64::try_from(p.len()).unwrap_or(u64::MAX).to_le_bytes());
        ctx.update(p);
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(ctx.finish().as_ref());
    out
}

fn read_pem(path: &Path) -> Result<Vec<u8>, String> {
    read_capped(path, MAX_PEM_BYTES)
}

/// The bytes of `path`, refused past `max` bytes.
fn read_capped(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(max.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max {
        return Err(format!("{}: larger than {} MiB", path.display(), max >> 20));
    }
    Ok(bytes)
}

pub(crate) fn lock(session: &Session) -> MutexGuard<'_, ServerConnection> {
    session.lock().unwrap_or_else(|e| e.into_inner())
}

/// Processes the records read; on a TLS error, sends the alert rustls queued and fails.
fn process(tls: &mut ServerConnection, tcp: &mut TcpStream) -> io::Result<rustls::IoState> {
    tls.process_new_packets().map_err(|e| {
        let _ = tls.write_tls(tcp);
        io::Error::new(io::ErrorKind::InvalidData, e)
    })
}

/// Reads decrypted bytes: `Ok(0)` once the client sent its `close_notify` (or closed the
/// connection after one), an error when it closed without one.
/// The socket's read timeout bounds the whole call, not each read of the socket: a record sent a
/// byte at a time would otherwise outlast every deadline.
pub(crate) fn read(tls: &mut ServerConnection, tcp: &mut TcpStream, buf: &mut [u8]) -> io::Result<usize> {
    let deadline = tcp.read_timeout()?.and_then(|t| Instant::now().checked_add(t));
    let mut waited = false;
    loop {
        match tls.reader().read(buf) {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            r => return r,
        }
        if let Some(deadline) = deadline.filter(|_| waited) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            tcp.set_read_timeout(Some(left))?;
        }
        waited = true;
        let n = tls.read_tls(tcp)?;
        process(tls, tcp)?;
        // answers rustls owes the client (a key update), sent before reading on
        while tls.wants_write() {
            tls.write_tls(tcp)?;
        }
        if n == 0 {
            return match tls.reader().read(buf) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => Err(io::ErrorKind::UnexpectedEof.into()),
                r => r,
            };
        }
    }
}

/// Encrypts `buf` and sends it.
pub(crate) fn write(tls: &mut ServerConnection, tcp: &mut impl Write, buf: &[u8]) -> io::Result<usize> {
    let n = tls.writer().write(buf)?;
    while tls.wants_write() {
        tls.write_tls(tcp)?;
    }
    Ok(n)
}

pub(crate) fn flush(tls: &mut ServerConnection, tcp: &mut impl Write) -> io::Result<()> {
    tls.writer().flush()?;
    while tls.wants_write() {
        tls.write_tls(tcp)?;
    }
    tcp.flush()
}

/// Sends `close_notify` (the end of what the server writes); errors are the caller's to ignore.
pub(crate) fn close_notify(tls: &mut ServerConnection, mut tcp: &TcpStream) -> io::Result<()> {
    tls.send_close_notify();
    while tls.wants_write() {
        tls.write_tls(&mut tcp)?;
    }
    Ok(())
}

/// Whether the client closed, checked within `wait`: the socket's end, or bytes waiting that are
/// its `close_notify` or not TLS. Waiting application data stays buffered for the next read.
pub(crate) fn peer_closed(session: &Session, tcp: &TcpStream, wait: Duration) -> bool {
    if tcp
        .set_read_timeout(Some(wait.max(Duration::from_millis(1))))
        .is_err()
    {
        return true;
    }
    let mut probe = [0u8; 1];
    match tcp.peek(&mut probe) {
        Ok(0) => return true,
        Ok(_) => {}
        Err(e) => {
            return !matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
            );
        }
    }
    // bytes are waiting: the read below does not block
    let mut tls = lock(session);
    let mut reader = tcp;
    match tls.read_tls(&mut reader) {
        Ok(0) => true,
        Ok(_) => tls
            .process_new_packets()
            .map_or(true, |state| state.peer_has_closed()),
        Err(e) => !matches!(
            e.kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
        ),
    }
}

/// The client certificate the handshake verified (the leaf's DER bytes), if any.
pub(crate) fn client_certificate(session: &Session) -> Option<Vec<u8>> {
    lock(session)
        .peer_certificates()
        .and_then(|c| c.first())
        .map(|c| c.as_ref().to_vec())
}
