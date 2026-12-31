//! The authorities every TLS client of BIcraft trusts, and the way its HTTP clients go: the bundled Mozilla
//! roots, the system's own certificate store, and the user's organization's in one PEM file named by
//! [`CA_FILE`] (docs/dev/auth.md, "An organization's own authority"; G434, G636). A company whose proxy opens
//! TLS, or whose servers have certificates of its own authority, needs them for the connectors, the
//! sign-ins and the clients of `serve`.
//!
//! Role: check connector
//!
//! It adds authorities where the bundled roots are used and never turns the check off. A client a
//! narrower setting confines to the authorities it names (an issuer's `ca_file`, a connector's own
//! `…_CA_FILE`) keeps to those. A file that is named but cannot be used is an error of every TLS
//! connection, never passed over. A server that signed its certificate itself is trusted when that very
//! certificate is named ([`Named`]).
//!
//! HTTP clients come from [`http_agent`] or [`agent_with`], which send their requests through the
//! network's proxy ([`crate::proxy`], [`route`]); the wire protocols take [`client_config`].
//! `apps/bicraft-cli/tests/own_authority.rs` lists every client of the workspace and fails on one made
//! another way.

mod route;
mod sign_in;
mod socks;

use std::io::Read as _;
use std::sync::{Arc, OnceLock};

use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::ParsedCertificate;
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, OtherError, RootCertStore, SignatureScheme,
};
use ureq::config::Config;
use ureq::unversioned::resolver::Resolver;
use ureq::unversioned::transport::{Connector, NextTimeout, Transport};

pub use route::{Lookup, Names};
pub use sign_in::{Ntlm, ntlm_challenge_is_sound, ntlm_offer};

/// The variable that names the PEM file of the organization's authorities.
pub const CA_FILE: &str = "BICRAFT_CA_FILE";
/// `0` leaves the system's certificate store out.
pub const SYSTEM_CERTIFICATES: &str = "BICRAFT_SYSTEM_CERTIFICATES";
/// Largest file read (bytes).
const MAX_FILE: u64 = 4 * 1024 * 1024;

/// The authorities of the system's store that can be read, looked up once: Windows' and macOS's for
/// servers; elsewhere OpenSSL's files, or those of `SSL_CERT_FILE` and `SSL_CERT_DIR`. One that cannot be
/// used is left out: the store is the system's, and holds what it likes.
fn system() -> &'static RootCertStore {
    static STORE: OnceLock<RootCertStore> = OnceLock::new();
    STORE.get_or_init(|| {
        let mut roots = RootCertStore::empty();
        let off = crate::var(SYSTEM_CERTIFICATES)
            .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "no"));
        if !off {
            roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
        }
        roots
    })
}

/// Whether [`CA_FILE`] can be used, for a server's start: `Ok(false)` when it is not set.
pub fn check() -> Result<bool, String> {
    let set = named()?.is_some();
    client_config(&[]).map(|_| set)
}

/// The configuration of a client that trusts the bundled roots, the system's authorities, those of
/// [`CA_FILE`] and `extra` (DER); `Err` when the file it names cannot be read, holds no certificate or
/// holds one that cannot be an authority.
pub fn client_config(extra: &[Vec<u8>]) -> Result<Arc<ClientConfig>, String> {
    let mut roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    roots.roots.extend(system().roots.iter().cloned());
    let mut own = named()?.unwrap_or_default();
    for der in &own {
        roots.add(der.clone()).map_err(|e| format!("{CA_FILE}: {e}"))?;
    }
    for der in extra {
        let der = CertificateDer::from(der.clone());
        roots.add(der.clone()).map_err(|e| e.to_string())?;
        own.push(der);
    }
    configured(roots, own)
}

/// The configuration of a client that trusts `only`.
fn narrow_config(only: Vec<CertificateDer<'static>>) -> Result<Arc<ClientConfig>, String> {
    let mut roots = RootCertStore::empty();
    for der in &only {
        roots.add(der.clone()).map_err(|e| e.to_string())?;
    }
    configured(roots, only)
}

fn configured(
    roots: RootCertStore,
    named: Vec<CertificateDer<'static>>,
) -> Result<Arc<ClientConfig>, String> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let inner = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), Arc::clone(&provider))
        .build()
        .map_err(|e| e.to_string())?;
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        // (the check itself is rustls's: `Named` adds one certificate, named by the user)
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Named { inner, named }))
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// rustls's check, and a word on the servers that signed their certificate themselves. Such a certificate
/// is often marked as an authority's (`openssl req -x509` marks it so), which rustls refuses of a server
/// even when it is trusted: it is accepted when the user named that very certificate, for the host it
/// names and while it is valid.
#[derive(Debug)]
struct Named {
    inner: Arc<WebPkiServerVerifier>,
    /// The certificates the user named.
    named: Vec<CertificateDer<'static>>,
}

impl ServerCertVerifier for Named {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let e = match self
            .inner
            .verify_server_cert(end_entity, intermediates, server_name, ocsp, now)
        {
            Ok(ok) => return Ok(ok),
            Err(e) => e,
        };
        // (webpki checks the dates before it looks at who may sign, so they are right here)
        let as_authority = matches!(
            &e,
            rustls::Error::InvalidCertificate(CertificateError::Other(OtherError(why)))
                if matches!(why.downcast_ref(), Some(webpki::Error::CaUsedAsEndEntity))
        );
        if as_authority && self.named.iter().any(|c| c.as_ref() == end_entity.as_ref()) {
            let cert = ParsedCertificate::try_from(end_entity)?;
            rustls::client::verify_server_name(&cert, server_name)?;
            return Ok(ServerCertVerified::assertion());
        }
        let unknown = matches!(
            e,
            rustls::Error::InvalidCertificate(CertificateError::UnknownIssuer)
        );
        if (as_authority || unknown) && signed_by_itself(end_entity) {
            return Err(rustls::Error::InvalidCertificate(CertificateError::Other(
                OtherError(Arc::new(SelfSigned)),
            )));
        }
        Err(e)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

/// Whether the certificate names its own subject as its issuer (RFC 5280, 4.1: in `TBSCertificate`, the
/// optional version, the serial number, the algorithm, the issuer, the dates, the subject).
fn signed_by_itself(der: &[u8]) -> bool {
    let names = || {
        let (_, certificate, _) = element(der)?;
        let (_, tbs, _) = element(certificate)?;
        let (tag, _, after) = element(tbs)?;
        let mut rest = if tag == 0xa0 { element(after)?.2 } else { after };
        rest = element(rest)?.2;
        let (_, issuer, rest) = element(rest)?;
        let (_, subject, _) = element(element(rest)?.2)?;
        Some(issuer == subject)
    };
    names().unwrap_or(false)
}

/// The first DER element of `b`: its tag, its content and what follows it.
fn element(b: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, b) = b.split_first()?;
    let (&first, b) = b.split_first()?;
    let (len, b) = match first {
        0..=0x7f => (usize::from(first), b),
        0x81..=0x84 => {
            let (bytes, b) = b.split_at_checked(usize::from(first & 0x7f))?;
            let len = bytes.iter().fold(0u32, |n, b| (n << 8) | u32::from(*b));
            (usize::try_from(len).ok()?, b)
        }
        _ => return None,
    };
    let (content, rest) = b.split_at_checked(len)?;
    Some((tag, content, rest))
}

/// What the errors say of a server that signed its certificate itself.
pub const SELF_SIGNED: &str = "the server signed its certificate itself";

struct SelfSigned;

// (rustls writes the `Debug` form in its error's text)
impl std::fmt::Debug for SelfSigned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(SELF_SIGNED)
    }
}

impl std::fmt::Display for SelfSigned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(SELF_SIGNED)
    }
}

impl std::error::Error for SelfSigned {}

/// Whether `e` refuses a certificate its own server signed.
pub fn self_signed(e: &rustls::Error) -> bool {
    matches!(
        e,
        rustls::Error::InvalidCertificate(CertificateError::Other(OtherError(why))) if why.is::<SelfSigned>()
    )
}

/// The certificates of the file [`CA_FILE`] names; `None` when it is not set.
fn named() -> Result<Option<Vec<CertificateDer<'static>>>, String> {
    let Some(path) = crate::var_os(CA_FILE).filter(|p| !p.is_empty()) else {
        return Ok(None);
    };
    let say = |e: &dyn std::fmt::Display| format!("{CA_FILE}: {e}");
    let mut pem = Vec::new();
    std::fs::File::open(&path)
        .and_then(|f| f.take(MAX_FILE.saturating_add(1)).read_to_end(&mut pem))
        .map_err(|e| say(&e))?;
    if u64::try_from(pem.len()).unwrap_or(u64::MAX) > MAX_FILE {
        return Err(say(&"the file is larger than 4 MiB"));
    }
    let certs: Vec<_> = CertificateDer::pem_slice_iter(&pem)
        .collect::<Result<_, _>>()
        .map_err(|_| say(&"not a PEM certificate file"))?;
    if certs.is_empty() {
        return Err(say(&"no certificate in the file"));
    }
    Ok(Some(certs))
}

/// What to do about a server whose certificate no trusted authority signed (an authority of the same
/// name whose key changed gives a bad signature); `None` for another failure.
pub fn hint(e: &rustls::Error) -> Option<String> {
    if self_signed(e) {
        return Some(format!(
            "get that certificate's file (PEM) from the server's administrator and name it in {CA_FILE}, or \
             add it to this system's trusted certificates"
        ));
    }
    matches!(
        e,
        rustls::Error::InvalidCertificate(CertificateError::UnknownIssuer | CertificateError::BadSignature)
    )
    .then(|| {
        format!(
            "no authority BIcraft trusts signed this server's certificate; {CA_FILE} names the PEM file \
             of your organization's own authorities, for a proxy that opens TLS too"
        )
    })
}

/// An HTTP client with `config` that trusts the organization's authorities and goes through the network's
/// proxy.
pub fn http_agent(config: Config) -> ureq::Agent {
    let route = route::Route::of(&config, false);
    ureq::Agent::with_parts(config, route, Names::default())
}

/// [`http_agent`] that never goes through a proxy: the cluster a controller runs in.
pub fn direct_agent(config: Config) -> ureq::Agent {
    let route = route::Route::of(&config, true);
    ureq::Agent::with_parts(config, route, Lookup::default())
}

/// [`http_agent`] whose names `resolver` resolves and whose connections go through `last`. The resolver
/// gives no address of a host a proxy finds by itself ([`Names`] does so), or the addresses the proxy is
/// to be asked for.
pub fn agent_with(
    config: Config,
    resolver: impl Resolver,
    last: impl Connector<Box<dyn Transport>>,
) -> ureq::Agent {
    let route = route::Route::of(&config, false);
    ureq::Agent::with_parts(config, route.chain(last), resolver)
}

/// `timeout`, no longer than the time a server gives the command ([`crate::deadline`]); an error once that
/// time is over.
pub fn in_time(mut timeout: NextTimeout) -> Result<NextTimeout, ureq::Error> {
    crate::deadline::check()?;
    if let Some(left) = crate::deadline::left()
        && *timeout.after > left
    {
        timeout.after = left.into();
    }
    Ok(timeout)
}
