//! `bicraft-cli serve`: the MCP Streamable HTTP endpoint (revision 2026-07-28), one workspace per
//! subfolder of `--root`, at `http://ADDR/w/<workspace>/mcp` (docs/server/web-deployment.md).
//!
//! Each workspace's session runs in server mode rooted at its folder (`docs/server/server-mode.md`):
//! tool paths are relative to the workspace and cannot leave it. Without authentication the
//! server listens on loopback only (127.0.0.1:7878 by default; any other address is refused).
//! With at least one authentication mode (OIDC bearer JWTs, a trusted header behind an auth
//! proxy, API tokens: docs/server/auth.md) and an ACL, every request is authenticated and any address
//! may be used. Network access (the Databricks connector of `model.refresh`) is off unless
//! `--allow-network` or `BICRAFT_SERVER_NETWORK=1` turns it on.
//!
//! Each workspace also has its files at `/w/<workspace>/files/` (upload, download, listing, a zipped
//! project's extraction, deletion; same authentication and ACL), the probes `/healthz` and `/readyz`
//! answer without authentication, and SIGTERM / SIGINT (Ctrl+C) drain the server gracefully:
//! new requests get 503, running ones get `--shutdown-grace` seconds (default 30), nothing is saved
//! implicitly. Exit code 0 when nothing was lost, 3 when requests were cancelled or sessions held
//! unsaved changes (docs/server/web-deployment.md, "Operating `bicraft-cli serve`").
//!
//! `--read-only` serves every workspace read-only: every caller is a reader, nothing is written
//! under the root, so several processes can serve the same folder (read replicas;
//! docs/server/server-mode.md, "Read-only servers").
//!
//! `bicraft-cli serve token create|hash` prints API tokens and their tokens-file entries.

use std::io::{Read as _, Write as _};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use bicraft_auth::{Access, AuthConfig, Authenticator, Cidr, Grant, IssuerConfig, ProxyConfig, tokens};
use bicraft_engine::ServerConfig;
use bicraft_env::proxy;
use bicraft_mcp::{
    ControlToken, DrainReport, HostPolicy, HttpConfig, HttpServer, LogFormat, RateLimit, ShutdownSignal,
    log_event,
};

use super::{Failure, OK, USAGE_ERROR, usage, value};
use crate::view_cmd::Ui;

/// Where `serve` listens unless `--listen` says otherwise.
const DEFAULT_LISTEN: &str = "127.0.0.1:7878";
/// How long running requests get to finish after SIGTERM unless `--shutdown-grace` says otherwise.
const DEFAULT_GRACE_SECS: u64 = 30;
/// Exit code of a shutdown that cancelled requests or discarded unsaved changes.
const SHUTDOWN_LOST: u8 = 3;
/// What a server that sizes itself leaves aside first (docs/dev/beyond-ram.md, "What a server holds beyond its limit").
const SERVER_BASE: u64 = 256 << 20;
/// The memory limit of a server whose system says nothing of its memory (Windows, macOS) and
/// that was given none (docs/server/server-mode.md, "Caps").
const FALLBACK_MEMORY_LIMIT: u64 = 4 << 30;
/// The longest DAX `timeout_ms` a server accepts without `--max-dax-timeout` (docs/server/server-mode.md,
/// "Caps").
const DEFAULT_MAX_DAX_TIMEOUT_SECS: u64 = 120;

/// Authentication settings from flags (the environment and the configuration file are merged in
/// [`auth_config`]).
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct AuthFlags {
    pub config: Option<PathBuf>,
    pub public_url: Option<String>,
    pub allow_hosts: Vec<String>,
    pub oidc_issuers: Vec<String>,
    pub oidc_audiences: Vec<String>,
    pub oidc_scopes: Vec<String>,
    pub api_tokens: Option<PathBuf>,
    pub trusted_proxies: Vec<String>,
    pub proxy_user_header: Option<String>,
    pub proxy_email_header: Option<String>,
    pub proxy_groups_header: Option<String>,
    /// `--proxy-cert-header`: the header naming the client certificate's thumbprint (empty: off).
    pub proxy_cert_header: Option<String>,
    /// `--require-bound-tokens`: OIDC access tokens must be certificate-bound (RFC 8705).
    pub require_bound_tokens: bool,
    pub grants: Vec<String>,
    /// `--reader-grant`: read-only grants (docs/server/auth.md "Roles").
    pub reader_grants: Vec<String>,
    /// `--owner-grant`: editors who also manage the workspace's browser logins.
    pub owner_grants: Vec<String>,
    /// `--embed-origin ORIGIN`, repeatable: the sites allowed to frame the embed page
    /// (docs/server/embedding.md).
    pub embed_origins: Vec<String>,
    /// `--embed-secret-file FILE`: the secret embed tokens are signed with.
    pub embed_secret_file: Option<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ServeOptions {
    pub listen: SocketAddr,
    pub root: PathBuf,
    pub allowed_origins: Vec<String>,
    pub max_body_bytes: Option<usize>,
    pub queue: Option<usize>,
    /// `--max-connections N`: open connections at most (default 128).
    pub max_connections: Option<usize>,
    /// `--max-connections-per-address N`: open connections per client address (default 32).
    /// Behind an ingress or the controller's gateway every request comes from the proxy, so this
    /// caps the whole server (docs/server/web-deployment.md, "Load tests").
    pub max_connections_per_address: Option<usize>,
    /// `--allow-network`; `false` leaves the decision to `BICRAFT_SERVER_NETWORK`.
    pub allow_network: bool,
    /// `--connect-near IP:PORT`: addresses of this machine or its link the connectors may reach.
    pub connect_near: Vec<SocketAddr>,
    /// `--proxy URL`, `--no-proxy LIST` and `--proxy-resolves` (docs/dev/proxy.md).
    pub proxy: Option<String>,
    pub no_proxy: Option<String>,
    pub proxy_resolves: bool,
    pub max_upload_bytes: Option<u64>,
    /// `--shutdown-grace` in seconds (`None`: [`DEFAULT_GRACE_SECS`]).
    pub grace_secs: Option<u64>,
    pub idle_timeout_secs: Option<u64>,
    pub ready_memory_percent: Option<u8>,
    /// `--drain-on-stdin-close`: closing standard input starts the drain, like SIGTERM.
    pub drain_on_stdin_close: bool,
    /// `--metrics-listen`: the Prometheus listener (`/metrics` only, no authentication).
    pub metrics_listen: Option<SocketAddr>,
    /// `--metrics-workspace-label`: per-workspace series.
    pub metrics_workspace_label: bool,
    /// `--metrics-tls`: the metrics listener speaks the server's TLS (needs `--tls-cert`,
    /// `--tls-key` and `--metrics-listen`).
    pub metrics_tls: bool,
    /// `--log-format` (`None`: `BICRAFT_LOG_FORMAT`, else text).
    pub log_format: Option<LogFormat>,
    /// `--no-viewer`: no live viewer at `/w/<id>/view/`.
    pub no_viewer: bool,
    /// `--ui html|egui`: the page the viewer's address opens (docs/dev/webui.md).
    pub ui: Ui,
    /// `--viewer-copies N`: read-only copies of saved files kept for readers (default 1).
    pub viewer_copies: Option<usize>,
    /// `--max-viewers N`: browser views kept per workspace (default 256).
    pub max_viewers: Option<usize>,
    /// `--font-dir DIR`, repeatable: fonts for the characters the browser app lacks.
    pub font_dirs: Vec<PathBuf>,
    /// `--max-concurrent-reads N`: read-only calls running at once on one workspace (default 4).
    pub max_concurrent_reads: Option<usize>,
    /// `--max-waiting-reads N`: reads waiting for one of those places at most (default 64).
    pub max_waiting_reads: Option<usize>,
    /// `--max-views-per-user N`: document views (browser tabs on their own file) one identity
    /// holds at once (default 8).
    pub max_views_per_user: Option<usize>,
    /// `--max-views N`: document views open on one workspace (default 32).
    pub max_views: Option<usize>,
    /// `--view-idle SECS`: an unused document view closes after this long (default 1800).
    pub view_idle_secs: Option<u64>,
    /// `--recovery-dir DIR`: editor sessions journal their unsaved edits there (`None`:
    /// `BICRAFT_RECOVERY_DIR`, else no journal; docs/dev/recovery.md).
    pub recovery_dir: Option<PathBuf>,
    /// `--allow-autosave`: the UI may save PBIP projects automatically.
    pub allow_autosave: bool,
    /// `--viewer-control`: the UI control channel relayed to the app pages.
    pub viewer_control: bool,
    /// `--viewer-control-file F`: where its token file goes (default `control-serve.json` next to
    /// the desktop's settings).
    pub viewer_control_file: Option<PathBuf>,
    /// `--local-offset OFFSET`: M's local clock (`DateTime.LocalNow()`): `±HH:MM`, minutes, `UTC`
    /// or `machine` (`None`: UTC, or the machine's zone when `TZ` is set; docs/formats/data-sources.md).
    pub local_offset: Option<String>,
    /// `--rate-limit PER_MINUTE[:BURST]`: requests per identity (docs/server/auth.md, "Rate limits").
    pub rate_limit: Option<RateLimit>,
    /// `--auth-failure-limit PER_MINUTE[:BURST]`: failed authentications per client address.
    pub auth_failure_limit: Option<RateLimit>,
    /// `--viewer-logins-dir DIR`: the viewer's browser logins kept across restarts.
    pub viewer_logins_dir: Option<PathBuf>,
    /// `--max-dax-timeout SECS`: the longest DAX `timeout_ms` (default 120 s).
    pub max_dax_timeout_secs: Option<u64>,
    /// `--max-batch N`: the most commands of one `batch` (default 500).
    pub max_batch: Option<usize>,
    /// `--max-command-time SECS`: how long a call may run (default 600 s).
    pub max_command_secs: Option<u64>,
    /// `--max-refresh-time SECS`: the same for a refresh (default 7200 s).
    pub max_refresh_secs: Option<u64>,
    /// `--workspace-quota SIZE`: the disk each workspace may take (default: what there is).
    pub workspace_quota: Option<u64>,
    /// `--memory-limit SIZE`: the process' memory limit (else `BICRAFT_MEMORY_LIMIT`, else a
    /// default from the system's memory).
    pub memory_limit: Option<u64>,
    /// `--tls-cert FILE` and `--tls-key FILE` (PEM, both or neither): TLS on the server's port.
    pub tls: Option<(PathBuf, PathBuf)>,
    /// `--tls-client-ca FILE` (PEM, with `--tls-cert`): client certificates asked for and verified.
    pub tls_client_ca: Option<PathBuf>,
    /// `--read-only`: every workspace served read-only, every caller as a reader, nothing written
    /// under the root (read replicas of one folder).
    pub read_only: bool,
    /// `--lang TAG`: the language of the words BIcraft writes in a report for a reader who gives none
    /// (docs/server/server-mode.md, "The reader's language").
    pub ui_language: Option<bicraft_engine::UiLanguage>,
    /// `--tls-client-crl FILE`, repeatable (PEM or DER, with `--tls-client-ca`): revocation
    /// lists a client certificate is checked against.
    pub tls_client_crls: Vec<PathBuf>,
    /// `--tls-client-ocsp MODE` (`off`, `prefer`, `require`; with `--tls-client-ca`): client
    /// certificates checked by OCSP too.
    pub tls_client_ocsp: bicraft_http::OcspMode,
    /// `--tls-require-client-cert` (with `--tls-client-ca`): a client presenting no certificate
    /// fails the handshake; the probes stay reachable on the metrics listener.
    pub tls_require_client_cert: bool,
    pub auth: AuthFlags,
}

pub(crate) fn parse(args: &[String]) -> Result<ServeOptions, Failure> {
    let mut listen: Option<String> = None;
    let mut root = None;
    let (mut allow_network, mut connect_near) = (false, Vec::new());
    let (mut proxy, mut no_proxy, mut proxy_resolves) = (None, None, false);
    let mut drain_on_stdin_close = false;
    let (mut metrics_listen, mut metrics_workspace_label, mut log_format) = (None, false, None);
    let mut allowed_origins = Vec::new();
    let (mut max_body_bytes, mut queue) = (None, None);
    let (mut max_connections, mut max_connections_per_address) = (None, None);
    let (mut no_viewer, mut viewer_copies, mut max_viewers) = (false, None, None);
    let mut ui = Ui::default();
    let mut max_concurrent_reads = None;
    let mut max_waiting_reads = None;
    let mut font_dirs = Vec::new();
    let (mut max_views_per_user, mut max_views, mut view_idle_secs) = (None, None, None);
    let (mut recovery_dir, mut allow_autosave) = (None, false);
    let (mut viewer_control, mut viewer_control_file) = (false, None);
    let mut local_offset = None;
    let (mut rate_limit, mut auth_failure_limit, mut viewer_logins_dir) = (None, None, None);
    let (mut max_dax_timeout_secs, mut max_batch, mut memory_limit) = (None, None, None);
    let (mut max_command_secs, mut max_refresh_secs, mut workspace_quota) = (None, None, None);
    let (mut tls_cert, mut tls_key, mut tls_client_ca, mut metrics_tls) = (None, None, None, false);
    let mut read_only = false;
    let mut ui_language = None;
    let mut tls_client_crls = Vec::new();
    let mut tls_require_client_cert = false;
    let mut tls_client_ocsp = bicraft_http::OcspMode::Off;
    let (mut max_upload_bytes, mut grace_secs, mut idle_timeout_secs, mut ready_memory_percent) =
        (None, None, None, None);
    let mut auth = AuthFlags::default();
    let number = |flag: &str, v: &str| -> Result<usize, Failure> {
        v.parse::<usize>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| usage(format!("{flag} needs a positive integer, not `{v}`")))
    };
    let rate = |flag: &str, v: &str| -> Result<RateLimit, Failure> {
        RateLimit::parse(v).map_err(|e| usage(format!("{flag} {e}")))
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let flag = a.as_str();
        match flag {
            "--listen" => listen = Some(value(&mut it, flag)?.to_string()),
            "--root" => root = Some(PathBuf::from(value(&mut it, flag)?)),
            "--allow-network" => allow_network = true,
            "--connect-near" => {
                let v = value(&mut it, flag)?;
                let near = v.parse::<SocketAddr>().ok().filter(|a| a.port() != 0);
                connect_near.push(near.ok_or_else(|| {
                    usage(format!(
                        "--connect-near needs IP:PORT (what the connectors may reach on this machine), not `{v}`"
                    ))
                })?);
            }
            "--proxy" => proxy = Some(value(&mut it, flag)?.to_string()),
            "--no-proxy" => no_proxy = Some(value(&mut it, flag)?.to_string()),
            "--proxy-resolves" => proxy_resolves = true,
            "--drain-on-stdin-close" => drain_on_stdin_close = true,
            "--metrics-listen" => {
                let v = value(&mut it, flag)?;
                metrics_listen = Some(v.parse::<SocketAddr>().map_err(|_| {
                    usage(format!(
                        "--metrics-listen needs IP:PORT (loopback or the pod address), not `{v}`"
                    ))
                })?);
            }
            "--metrics-workspace-label" => metrics_workspace_label = true,
            "--metrics-tls" => metrics_tls = true,
            "--log-format" => {
                let v = value(&mut it, flag)?;
                log_format = Some(LogFormat::parse(v).map_err(|e| usage(format!("--log-format: {e}")))?);
            }
            "--allow-origin" => allowed_origins.push(value(&mut it, flag)?.to_string()),
            "--max-body-bytes" => max_body_bytes = Some(number(a, value(&mut it, a)?)?),
            "--queue" => queue = Some(number(a, value(&mut it, a)?)?),
            "--max-connections" => max_connections = Some(number(a, value(&mut it, a)?)?),
            "--max-connections-per-address" => {
                max_connections_per_address = Some(number(a, value(&mut it, a)?)?);
            }
            "--no-viewer" => no_viewer = true,
            "--ui" => ui = Ui::parse(value(&mut it, a)?)?,
            "--viewer-control" => viewer_control = true,
            "--viewer-control-file" => viewer_control_file = Some(PathBuf::from(value(&mut it, a)?)),
            "--viewer-copies" => viewer_copies = Some(number(a, value(&mut it, a)?)?),
            "--font-dir" => font_dirs.push(PathBuf::from(value(&mut it, a)?)),
            "--max-viewers" => max_viewers = Some(number(a, value(&mut it, a)?)?),
            "--max-views-per-user" => max_views_per_user = Some(number(a, value(&mut it, a)?)?),
            "--max-views" => max_views = Some(number(a, value(&mut it, a)?)?),
            "--recovery-dir" => recovery_dir = Some(PathBuf::from(value(&mut it, a)?)),
            "--allow-autosave" => allow_autosave = true,
            "--read-only" => read_only = true,
            "--lang" => ui_language = Some(crate::view_cmd::parse_lang(value(&mut it, a)?)?),
            "--rate-limit" => rate_limit = Some(rate(a, value(&mut it, a)?)?),
            "--auth-failure-limit" => auth_failure_limit = Some(rate(a, value(&mut it, a)?)?),
            "--viewer-logins-dir" => viewer_logins_dir = Some(PathBuf::from(value(&mut it, a)?)),
            "--max-dax-timeout" => {
                let v = value(&mut it, a)?;
                max_dax_timeout_secs = Some(
                    v.parse::<u64>()
                        .ok()
                        .filter(|n| (1..=600).contains(n))
                        .ok_or_else(|| {
                            usage(format!("--max-dax-timeout needs seconds (1 to 600), not `{v}`"))
                        })?,
                );
            }
            "--max-batch" => max_batch = Some(number(a, value(&mut it, a)?)?),
            "--max-command-time" => max_command_secs = Some(call_time(a, value(&mut it, a)?)?),
            "--max-refresh-time" => max_refresh_secs = Some(call_time(a, value(&mut it, a)?)?),
            "--workspace-quota" => {
                let v = value(&mut it, a)?;
                workspace_quota = bicraft_mem::parse_bytes(v).map_err(|e| {
                    usage(format!(
                        "--workspace-quota needs a size such as 20G, or none: {e}"
                    ))
                })?;
            }
            "--tls-cert" => tls_cert = Some(PathBuf::from(value(&mut it, a)?)),
            "--tls-key" => tls_key = Some(PathBuf::from(value(&mut it, a)?)),
            "--tls-client-ca" => tls_client_ca = Some(PathBuf::from(value(&mut it, a)?)),
            "--tls-client-crl" => tls_client_crls.push(PathBuf::from(value(&mut it, a)?)),
            "--tls-require-client-cert" => tls_require_client_cert = true,
            "--tls-client-ocsp" => {
                tls_client_ocsp = bicraft_http::OcspMode::parse(value(&mut it, a)?)
                    .map_err(|e| usage(format!("--tls-client-ocsp {e}")))?;
            }
            "--memory-limit" => {
                let v = value(&mut it, a)?;
                memory_limit = Some(bicraft_mem::parse_bytes(v).ok().flatten().ok_or_else(|| {
                    usage(format!(
                        "--memory-limit needs a size such as 6G (a server always has one), not `{v}`"
                    ))
                })?);
            }
            "--local-offset" => {
                let v = value(&mut it, a)?;
                given_clock(v).map_err(|e| usage(format!("--local-offset {e}")))?;
                local_offset = Some(v.to_string());
            }
            "--view-idle" => {
                let v = value(&mut it, a)?;
                view_idle_secs = Some(u64::try_from(number(a, v)?).unwrap_or(u64::MAX));
            }
            "--max-concurrent-reads" => {
                let n: usize = number(a, value(&mut it, a)?)?;
                if n == 0 {
                    return Err(usage("--max-concurrent-reads must be at least 1".to_string()));
                }
                max_concurrent_reads = Some(n);
            }
            "--max-waiting-reads" => max_waiting_reads = Some(number(a, value(&mut it, a)?)?),
            "--max-upload-bytes" => {
                let v = value(&mut it, a)?;
                max_upload_bytes = Some(bicraft_mem::parse_bytes(v).ok().flatten().ok_or_else(|| {
                    usage(format!("--max-upload-bytes needs a size such as 4G, not `{v}`"))
                })?);
            }
            "--shutdown-grace" => {
                let v = value(&mut it, a)?;
                grace_secs = Some(v.parse::<u64>().ok().filter(|n| *n <= 86_400).ok_or_else(|| {
                    usage(format!("--shutdown-grace needs seconds (0 to 86400), not `{v}`"))
                })?);
            }
            "--idle-timeout" => {
                let v = value(&mut it, a)?;
                idle_timeout_secs = Some(u64::try_from(number(a, v)?).unwrap_or(u64::MAX));
            }
            "--ready-memory-percent" => {
                let v = value(&mut it, a)?;
                ready_memory_percent = Some(
                    v.parse::<u8>()
                        .ok()
                        .filter(|p| (1..=100).contains(p))
                        .ok_or_else(|| usage(format!("--ready-memory-percent needs 1 to 100, not `{v}`")))?,
                );
            }
            other => {
                if !auth_flag(other, &mut it, &mut auth)? {
                    return Err(usage(format!("serve: unexpected argument `{other}`")));
                }
            }
        }
    }
    let listen_text = listen.as_deref().unwrap_or(DEFAULT_LISTEN);
    let listen: SocketAddr = listen_text
        .parse()
        .map_err(|_| usage(format!("--listen needs IP:PORT, not `{listen_text}`")))?;
    let root = root.ok_or_else(|| usage("serve needs --root DIR (one workspace per subfolder)"))?;
    if viewer_control_file.is_some() && !viewer_control {
        return Err(usage("--viewer-control-file goes with --viewer-control"));
    }
    if ui != Ui::Default && no_viewer {
        return Err(usage("--ui chooses the viewer's page (drop --no-viewer)"));
    }
    if viewer_control && no_viewer {
        return Err(usage("--viewer-control needs the viewer (drop --no-viewer)"));
    }
    let tls = match (tls_cert, tls_key) {
        (Some(c), Some(k)) => Some((c, k)),
        (None, None) => None,
        _ => {
            return Err(usage(
                "--tls-cert and --tls-key go together (the certificate chain and its key)",
            ));
        }
    };
    if tls_client_ca.is_some() && tls.is_none() {
        return Err(usage("--tls-client-ca needs --tls-cert and --tls-key"));
    }
    if !tls_client_crls.is_empty() && tls_client_ca.is_none() {
        return Err(usage(
            "--tls-client-crl needs --tls-client-ca (the CA whose revoked client certificates it lists)",
        ));
    }
    if tls_require_client_cert && tls_client_ca.is_none() {
        return Err(usage(
            "--tls-require-client-cert needs --tls-client-ca (the CA a client's certificate must chain to)",
        ));
    }
    if tls_client_ocsp != bicraft_http::OcspMode::Off && tls_client_ca.is_none() {
        return Err(usage(
            "--tls-client-ocsp needs --tls-client-ca (the CA whose client certificates it checks)",
        ));
    }
    if metrics_tls && (tls.is_none() || metrics_listen.is_none()) {
        return Err(usage(
            "--metrics-tls needs --tls-cert, --tls-key and --metrics-listen",
        ));
    }
    if read_only {
        let refused = [
            (
                recovery_dir.is_some(),
                "--recovery-dir (a read-only server has no unsaved edits to journal)",
            ),
            (
                allow_autosave,
                "--allow-autosave (a read-only server never saves)",
            ),
            (
                viewer_control,
                "--viewer-control (it needs editor access, which a read-only server gives no one)",
            ),
        ];
        if let Some((_, what)) = refused.iter().find(|(given, _)| *given) {
            return Err(usage(format!("--read-only cannot go with {what}")));
        }
    }
    Ok(ServeOptions {
        listen,
        root,
        allowed_origins,
        max_body_bytes,
        queue,
        max_connections,
        max_connections_per_address,
        allow_network,
        connect_near,
        proxy,
        no_proxy,
        proxy_resolves,
        max_upload_bytes,
        grace_secs,
        idle_timeout_secs,
        ready_memory_percent,
        drain_on_stdin_close,
        metrics_listen,
        metrics_workspace_label,
        metrics_tls,
        log_format,
        no_viewer,
        ui,
        viewer_copies,
        max_viewers,
        font_dirs,
        max_concurrent_reads,
        max_waiting_reads,
        max_views_per_user,
        max_views,
        view_idle_secs,
        recovery_dir,
        allow_autosave,
        viewer_control,
        viewer_control_file,
        local_offset,
        rate_limit,
        auth_failure_limit,
        viewer_logins_dir,
        max_dax_timeout_secs,
        max_batch,
        max_command_secs,
        max_refresh_secs,
        workspace_quota,
        memory_limit,
        tls,
        tls_client_ca,
        read_only,
        ui_language,
        tls_client_crls,
        tls_require_client_cert,
        tls_client_ocsp,
        auth,
    })
}

/// The longest `--max-command-time` and `--max-refresh-time`: a day.
const LONGEST_CALL_SECS: u64 = 24 * 60 * 60;

fn call_time(flag: &str, v: &str) -> Result<u64, Failure> {
    v.parse()
        .ok()
        .filter(|n| (1..=LONGEST_CALL_SECS).contains(n))
        .ok_or_else(|| {
            usage(format!(
                "{flag} needs seconds (1 to {LONGEST_CALL_SECS}), not `{v}`"
            ))
        })
}

/// The process' memory limit in server mode, and where it comes from: `--memory-limit`, else
/// `BICRAFT_MEMORY_LIMIT`, else two thirds of what the system gives the process but for 256 MiB
/// (`system`: a container's limit or the machine's memory), else 4 GiB. A server always has
/// one (docs/server/server-mode.md, "Caps"); a variable saying `none` is refused.
pub(crate) fn memory_limit(
    flag: Option<u64>,
    env: Option<&str>,
    system: Option<u64>,
) -> Result<(u64, &'static str), String> {
    if let Some(b) = flag {
        return Ok((b, "--memory-limit"));
    }
    if let Some(v) = env.filter(|v| !v.trim().is_empty()) {
        return match bicraft_mem::parse_bytes(v) {
            Ok(Some(b)) => Ok((b, "BICRAFT_MEMORY_LIMIT")),
            Ok(None) => Err(format!(
                "BICRAFT_MEMORY_LIMIT `{v}`: a server always has a memory limit (give a size such as 6G)"
            )),
            Err(e) => Err(format!("BICRAFT_MEMORY_LIMIT {e}")),
        };
    }
    Ok(match system {
        Some(total) => (
            // (the margin of the Helm charts, the other way round; a small container keeps a third)
            (total.saturating_sub(SERVER_BASE) / 3)
                .saturating_mul(2)
                .max(total / 3),
            "two thirds of the system's memory but for 256 MiB",
        ),
        None => (
            FALLBACK_MEMORY_LIMIT,
            "the default (the system's memory is unknown)",
        ),
    })
}

/// M's local clock on a server: `--local-offset`, else the machine's zone when `TZ` is set (a
/// container's way to name its zone), else UTC, as in the Power BI service.
pub(crate) fn server_clock(
    flag: Option<&str>,
    env_var: &dyn Fn(&str) -> Option<String>,
) -> Result<bicraft_engine::LocalClock, String> {
    match flag {
        Some(v) => given_clock(v),
        None if env_var("TZ").is_some_and(|t| !t.trim().is_empty()) => {
            Ok(bicraft_engine::LocalClock::Zone(machine_offset()))
        }
        None => Ok(bicraft_engine::LocalClock::Utc),
    }
}

/// The clock `--local-offset` gives: an offset, a word, or the name of a time zone.
fn given_clock(text: &str) -> Result<bicraft_engine::LocalClock, String> {
    bicraft_engine::LocalClock::parse(text, Some(machine_offset())).or_else(|e| {
        let zone = bicraft_locale::calendar::zone_offsets(text).ok_or(e)?;
        Ok(bicraft_engine::LocalClock::Named(
            text.trim().to_string(),
            Arc::new(zone),
        ))
    })
}

/// The local clock as the start line says it; `known`: the machine's zone was found.
fn clock_text(clock: &bicraft_engine::LocalClock, known: bool) -> String {
    match clock {
        bicraft_engine::LocalClock::Zone(_) if !known => {
            "UTC, because the machine's time zone was not found: TZ names no zone there is. Give TZ \
             a name (Europe/Paris) or a rule (CET-1CEST,M3.5.0,M10.5.0/3), or use --local-offset"
                .into()
        }
        c => c.describe(),
    }
}

fn machine_offset() -> bicraft_engine::OffsetFn {
    Arc::new(bicraft_locale::calendar::machine_offset_minutes)
}

/// The authentication flags shared by `serve` and `controller`: `true` when `flag` was one of them
/// (its value is consumed from `it`).
pub(crate) fn auth_flag<'a>(
    flag: &str,
    it: &mut impl Iterator<Item = &'a String>,
    auth: &mut AuthFlags,
) -> Result<bool, Failure> {
    match flag {
        "--auth-config" => auth.config = Some(PathBuf::from(value(it, flag)?)),
        "--public-url" => auth.public_url = Some(value(it, flag)?.to_string()),
        "--allow-host" => auth.allow_hosts.push(value(it, flag)?.to_string()),
        "--oidc-issuer" => auth.oidc_issuers.push(value(it, flag)?.to_string()),
        "--oidc-audience" => auth.oidc_audiences.push(value(it, flag)?.to_string()),
        "--oidc-scope" => auth.oidc_scopes.push(value(it, flag)?.to_string()),
        "--api-tokens" => auth.api_tokens = Some(PathBuf::from(value(it, flag)?)),
        "--trusted-proxy" => auth.trusted_proxies.push(value(it, flag)?.to_string()),
        "--proxy-user-header" => auth.proxy_user_header = Some(value(it, flag)?.to_string()),
        "--proxy-email-header" => auth.proxy_email_header = Some(value(it, flag)?.to_string()),
        "--proxy-groups-header" => auth.proxy_groups_header = Some(value(it, flag)?.to_string()),
        "--proxy-cert-header" => auth.proxy_cert_header = Some(value(it, flag)?.to_string()),
        "--require-bound-tokens" => auth.require_bound_tokens = true,
        "--grant" => auth.grants.push(value(it, flag)?.to_string()),
        "--reader-grant" => auth.reader_grants.push(value(it, flag)?.to_string()),
        "--owner-grant" => auth.owner_grants.push(value(it, flag)?.to_string()),
        "--embed-origin" => auth.embed_origins.push(value(it, flag)?.to_string()),
        "--embed-secret-file" => auth.embed_secret_file = Some(PathBuf::from(value(it, flag)?)),
        _ => return Ok(false),
    }
    Ok(true)
}

/// A list from an environment variable: items separated by commas or white space.
fn env_list(env: &dyn Fn(&str) -> Option<String>, name: &str) -> Vec<String> {
    env(name)
        .map(|v| {
            v.split([',', ' ', '\t', '\n', '\r'])
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The authentication configuration: the file (`--auth-config` or `BICRAFT_AUTH_CONFIG`), then
/// the `BICRAFT_*` variables, then the flags (lists add up; the public URL of a flag wins over
/// the variable, which wins over the file). `None` when nothing is configured.
pub(crate) fn auth_config(
    flags: &AuthFlags,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<Option<AuthConfig>, String> {
    let mut c = AuthConfig::default();
    let file = flags.config.clone().or_else(|| {
        env("BICRAFT_AUTH_CONFIG")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    });
    if let Some(f) = &file {
        c = AuthConfig::from_file(f)?;
    }
    if let Some(u) = flags
        .public_url
        .clone()
        .or_else(|| env("BICRAFT_PUBLIC_URL").filter(|v| !v.is_empty()))
    {
        c.public_url = Some(u);
    }
    let mut issuers = env_list(env, "BICRAFT_OIDC_ISSUERS");
    issuers.extend(flags.oidc_issuers.iter().cloned());
    let mut audiences = env_list(env, "BICRAFT_OIDC_AUDIENCES");
    audiences.extend(flags.oidc_audiences.iter().cloned());
    let mut scopes = env_list(env, "BICRAFT_OIDC_SCOPES");
    scopes.extend(flags.oidc_scopes.iter().cloned());
    if issuers.is_empty() && (!audiences.is_empty() || !scopes.is_empty()) {
        return Err("--oidc-audience and --oidc-scope apply to --oidc-issuer issuers: none given".into());
    }
    for i in issuers {
        let mut ic = IssuerConfig::new(i);
        ic.audiences.clone_from(&audiences);
        ic.required_scopes.clone_from(&scopes);
        c.issuers.push(ic);
    }
    let tokens_file = flags.api_tokens.clone().or_else(|| {
        env("BICRAFT_API_TOKENS_FILE")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    });
    if let Some(f) = tokens_file {
        c.add_tokens_file(&f)?;
    }
    let mut proxies = env_list(env, "BICRAFT_TRUSTED_PROXIES");
    proxies.extend(flags.trusted_proxies.iter().cloned());
    if !proxies.is_empty() {
        let trusted = proxies
            .iter()
            .map(|p| Cidr::parse(p))
            .collect::<Result<Vec<_>, _>>()?;
        let p = c.proxy.get_or_insert_with(|| ProxyConfig::new(Vec::new()));
        p.trusted.extend(trusted);
    }
    let header_flags = [
        &flags.proxy_user_header,
        &flags.proxy_email_header,
        &flags.proxy_groups_header,
        &flags.proxy_cert_header,
    ];
    if header_flags.iter().any(|h| h.is_some()) {
        let p = c
            .proxy
            .as_mut()
            .ok_or("--proxy-*-header needs --trusted-proxy (or a proxy section in the config file)")?;
        if let Some(h) = &flags.proxy_user_header {
            p.user_header.clone_from(h);
        }
        if let Some(h) = &flags.proxy_email_header {
            p.email_header = Some(h.clone()).filter(|h| !h.is_empty());
        }
        if let Some(h) = &flags.proxy_groups_header {
            p.groups_header = Some(h.clone()).filter(|h| !h.is_empty());
        }
        if let Some(h) = &flags.proxy_cert_header {
            p.cert_header = Some(h.clone()).filter(|h| !h.is_empty());
        }
    }
    // set by the workspace controller on its pods (docs/server/kubernetes.md, "The gateway")
    if let Some(h) = env("BICRAFT_GATEWAY_SCOPE_HEADER").filter(|h| !h.is_empty()) {
        c.proxy
            .as_mut()
            .ok_or("BICRAFT_GATEWAY_SCOPE_HEADER needs --trusted-proxy (the gateway's address)")?
            .scope_header = Some(h);
    }
    c.require_bound_tokens |= flags.require_bound_tokens;
    // editor grants, then reader grants (docs/server/auth.md "Roles": the highest matching access wins,
    // so the order does not matter)
    for (var, from_flags, access) in [
        ("BICRAFT_AUTH_GRANTS", &flags.grants, Access::Editor),
        ("BICRAFT_AUTH_READER_GRANTS", &flags.reader_grants, Access::Reader),
        ("BICRAFT_AUTH_OWNER_GRANTS", &flags.owner_grants, Access::Owner),
    ] {
        let mut grants: Vec<String> = env(var)
            .map(|v| {
                v.split([';', ' ', '\t', '\n', '\r'])
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        grants.extend(from_flags.iter().cloned());
        for g in grants {
            c.acl.grants.push(Grant::parse_text_as(&g, access)?);
        }
    }
    // embedding (docs/server/embedding.md): the framing origins and the embed tokens' secret
    let mut origins = env_list(env, "BICRAFT_EMBED_ORIGINS");
    origins.extend(flags.embed_origins.iter().cloned());
    for o in origins {
        let o = bicraft_auth::check_embed_origin(&o)?;
        if !c.embed_origins.contains(&o) {
            c.embed_origins.push(o);
        }
    }
    let secret = flags.embed_secret_file.clone().or_else(|| {
        env("BICRAFT_EMBED_SECRET_FILE")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    });
    if let Some(f) = secret {
        c.embed_key = Some(bicraft_auth::embed::EmbedKey::from_file(&f)?);
    }
    if (!c.embed_origins.is_empty() || c.embed_key.is_some()) && !c.any_mode() {
        return Err(
            "--embed-origin and --embed-secret-file need an authentication mode (docs/server/embedding.md: an owner issues the embed tokens)"
                .into(),
        );
    }
    if !c.any_mode() && c.acl.grants.is_empty() && file.is_none() {
        if c.public_url.is_some() {
            return Err("--public-url / BICRAFT_PUBLIC_URL needs an authentication mode".into());
        }
        return Ok(None);
    }
    Ok(Some(c))
}

/// The `Host` values the server answers: `--allow-host` / `BICRAFT_ALLOWED_HOSTS`, and the
/// public URL's host with and without its default port. Loopback names when none is given.
pub(crate) fn host_policy(
    flags: &AuthFlags,
    env: &dyn Fn(&str) -> Option<String>,
    public: Option<&str>,
) -> HostPolicy {
    let mut names = env_list(env, "BICRAFT_ALLOWED_HOSTS");
    names.extend(flags.allow_hosts.iter().cloned());
    if let Some(u) = public
        && let Some((scheme, authority)) = u.split_once("://")
    {
        let default_port = if scheme.eq_ignore_ascii_case("https") {
            "443"
        } else {
            "80"
        };
        names.push(authority.to_string());
        match authority.rsplit_once(':') {
            Some((host, port)) if !authority.ends_with(']') => {
                if port == default_port {
                    names.push(host.to_string());
                }
            }
            _ => names.push(format!("{authority}:{default_port}")),
        }
    }
    if names.is_empty() {
        HostPolicy::Loopback
    } else {
        HostPolicy::Names(names)
    }
}

pub(crate) fn env_var(name: &str) -> Option<String> {
    bicraft_env::var(name).ok()
}

/// The proxy of the server's requests: `--proxy`, else the variables. A command line is read by every user
/// of the machine, so the sign-in comes from the variables alone.
fn proxy_settings(o: &ServeOptions, env: &dyn Fn(&str) -> Option<String>) -> Result<proxy::Settings, String> {
    let mut set = match (&o.proxy, &o.no_proxy) {
        (None, Some(_)) => return Err("--no-proxy goes with --proxy (else NO_PROXY is read)".into()),
        (None, None) => proxy::Settings::from_vars(env)?,
        (Some(p), except) if p.trim().eq_ignore_ascii_case("none") => {
            proxy::Settings::new(None, except.as_deref().unwrap_or_default())
        }
        (Some(p), except) => {
            let mut named = proxy::Proxy::parse(p, "--proxy")?;
            if named.login.is_some() {
                return Err(format!(
                    "--proxy takes no user name nor password, which the machine's other users would read: \
                     set {} and {}",
                    proxy::USER,
                    proxy::PASSWORD
                ));
            }
            named.login = proxy::login_from(env)?;
            proxy::Settings::new(Some(named), except.as_deref().unwrap_or_default())
        }
    };
    set.resolves = o.proxy_resolves;
    Ok(set)
}

/// The line of a server's start that names its proxy, without the sign-in.
fn proxy_text(set: &proxy::Settings) -> Option<String> {
    let named: Vec<String> = set
        .proxies()
        .iter()
        .map(|p| {
            let signed = if p.login.is_some() { ", signed in" } else { "" };
            format!("{} ({}{signed})", p.at(), p.setting)
        })
        .collect();
    (!named.is_empty()).then(|| {
        format!(
            "bicraft serve: web requests go through the proxy {}",
            named.join(", ")
        )
    })
}

pub(crate) fn serve(args: &[String]) -> Result<u8, Failure> {
    if args.first().map(String::as_str) == Some("token") {
        return token(args.get(1..).unwrap_or_default());
    }
    let o = parse(args)?;
    let from_env = ServerConfig::network_from_env().map_err(|e| (USAGE_ERROR, format!("serve: {e}")))?;
    let allow_network = o.allow_network || from_env;
    if !allow_network && !o.connect_near.is_empty() {
        return Err(usage(
            "serve: --connect-near is for the connectors, which need --allow-network",
        ));
    }
    bicraft_env::authority::check().map_err(|e| usage(format!("serve: {e}")))?;
    let proxy_line = {
        let set = proxy_settings(&o, &env_var).map_err(|e| usage(format!("serve: {e}")))?;
        let line = proxy_text(&set);
        proxy::set(Some(set));
        line
    };
    // the TLS files first: a server never starts on an unreadable or mismatched certificate
    let tls = match &o.tls {
        Some((cert, key)) => Some(
            bicraft_http::TlsAcceptor::from_pem_files(
                cert,
                key,
                o.tls_client_ca.as_deref(),
                &o.tls_client_crls,
            )
            .and_then(|t| {
                if o.tls_require_client_cert {
                    t.require_client_certs()
                } else {
                    Ok(t)
                }
            })
            .and_then(|t| t.client_ocsp(o.tls_client_ocsp))
            .map_err(|e| usage(format!("serve: TLS: {e}")))?,
        ),
        None => None,
    };
    let mut auth_cfg = auth_config(&o.auth, &env_var).map_err(|e| (USAGE_ERROR, format!("serve: {e}")))?;
    if let Some(c) = &mut auth_cfg {
        c.tls_client_certs = o.tls_client_ca.is_some();
    }
    let auth = match auth_cfg {
        Some(c) => Some(Arc::new(
            Authenticator::new(c).map_err(|e| (USAGE_ERROR, format!("serve: {e}")))?,
        )),
        None => None,
    };
    let hosts = host_policy(&o.auth, &env_var, auth.as_ref().and_then(|a| a.public_url()));
    if !o.listen.ip().is_loopback() {
        if auth.is_none() {
            return Err(usage(format!(
                "serve: --listen {} is not a loopback address: configure authentication first \
                 (--oidc-issuer, --api-tokens, --trusted-proxy or --auth-config, plus --grant or --reader-grant; \
                 docs/server/auth.md)",
                o.listen.ip()
            )));
        }
        if hosts == HostPolicy::Loopback {
            return Err(usage(
                "serve: a non-loopback --listen needs --public-url or --allow-host (the Host names \
                 the server answers)",
            ));
        }
    }
    // a server always has a memory limit (docs/server/server-mode.md, "Caps")
    let (memory, memory_source) = memory_limit(
        o.memory_limit,
        env_var("BICRAFT_MEMORY_LIMIT").as_deref(),
        bicraft_mem::system_memory_bytes(),
    )
    .map_err(|e| usage(format!("serve: {e}")))?;
    bicraft_mem::set_limit(Some(usize::try_from(memory).unwrap_or(usize::MAX)));
    crate::keep_little();
    if let Some(d) = &o.viewer_logins_dir {
        logins_dir_check(d, &o.root).map_err(|e| usage(format!("serve: --viewer-logins-dir {e}")))?;
    }
    let mut config = HttpConfig {
        allowed_origins: o.allowed_origins,
        allow_network,
        connect_near: o.connect_near,
        hosts,
        auth: auth.clone(),
        rate_limit: o.rate_limit,
        auth_failure_limit: o.auth_failure_limit,
        logins_dir: o.viewer_logins_dir.clone(),
        tls,
        ..HttpConfig::default()
    };
    config.max_dax_timeout_ms = o
        .max_dax_timeout_secs
        .unwrap_or(DEFAULT_MAX_DAX_TIMEOUT_SECS)
        .saturating_mul(1000);
    if let Some(n) = o.max_batch {
        config.max_batch_steps = n;
    }
    if let Some(s) = o.max_command_secs {
        config.max_command_time = Duration::from_secs(s);
    }
    if let Some(s) = o.max_refresh_secs {
        config.max_refresh_time = Duration::from_secs(s);
    }
    config.workspace_quota = o.workspace_quota;
    let caps_line = format!(
        "bicraft serve: memory limit {} ({memory_source}); DAX queries {} s at most; batches of {} commands at most; calls {} s at most, refreshes {} s; storage of a workspace {}{}",
        bicraft_mem::size_text(usize::try_from(memory).unwrap_or(usize::MAX)),
        config.max_dax_timeout_ms / 1000,
        config.max_batch_steps,
        config.max_command_time.as_secs(),
        config.max_refresh_time.as_secs(),
        config.workspace_quota.map_or_else(
            || "not limited (--workspace-quota)".to_string(),
            |q| format!(
                "{} at most",
                bicraft_mem::size_text(usize::try_from(q).unwrap_or(usize::MAX))
            ),
        ),
        match (&config.rate_limit, &config.auth_failure_limit) {
            (None, None) => String::new(),
            (r, f) => format!(
                "; rate limits:{}{}",
                r.map(|r| format!(" {} requests/min per identity (burst {})", r.per_minute, r.burst))
                    .unwrap_or_default(),
                f.map(|f| format!(" {} failed sign-ins/min per address", f.per_minute))
                    .unwrap_or_default()
            ),
        }
    );
    if let Some(n) = o.max_body_bytes {
        config.max_body_bytes = n;
    }
    if let Some(n) = o.queue {
        config.queue_per_workspace = n;
    }
    if let Some(n) = o.max_connections {
        config.max_connections = n;
    }
    if let Some(n) = o.max_connections_per_address {
        config.max_connections_per_ip = Some(n);
    }
    if let Some(n) = o.max_upload_bytes {
        config.max_upload_bytes = n;
    }
    config.idle_timeout = o.idle_timeout_secs.map(Duration::from_secs);
    config.ready_memory_percent = o.ready_memory_percent;
    config.metrics_listen = o.metrics_listen;
    config.metrics_workspace_label = o.metrics_workspace_label;
    config.metrics_tls = o.metrics_tls;
    config.viewer = !o.no_viewer;
    let (html, ui_note) = o.ui.html(bicraft_view::webui::available())?;
    config.viewer_html = html;
    config.ui_language = o.ui_language;
    config.faces = crate::view_cmd::faces(o.font_dirs);
    if let Some(n) = o.viewer_copies {
        config.viewer_copies = n;
    }
    if let Some(n) = o.max_viewers {
        config.max_viewers = n;
    }
    if let Some(n) = o.max_concurrent_reads {
        config.max_concurrent_reads = n;
    }
    if let Some(n) = o.max_waiting_reads {
        config.max_waiting_reads = n;
    }
    if let Some(n) = o.max_views_per_user {
        config.max_views_per_user = n;
    }
    if let Some(n) = o.max_views {
        config.max_views_per_workspace = n;
    }
    if let Some(s) = o.view_idle_secs {
        config.view_idle = Duration::from_secs(s);
    }
    config.recovery_dir = o.recovery_dir.or_else(|| {
        env_var(bicraft_engine::RECOVERY_DIR_ENV)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    });
    if o.read_only && config.recovery_dir.is_some() {
        return Err(usage(format!(
            "serve: --read-only keeps no recovery journal: unset {}",
            bicraft_engine::RECOVERY_DIR_ENV
        )));
    }
    config.allow_autosave = o.allow_autosave;
    config.read_only = o.read_only;
    let clock = server_clock(o.local_offset.as_deref(), &env_var)
        .map_err(|e| usage(format!("serve: --local-offset {e}")))?;
    let clock_line = clock_text(&clock, bicraft_locale::calendar::machine_zone_is_known());
    bicraft_engine::set_local_clock(clock);
    // the UI control channel (docs/server/web-deployment.md): the operator's token
    // (BICRAFT_VIEWER_CONTROL_TOKEN), else a new one written, never printed, to an owner-only file
    let mut control_file = None;
    if o.viewer_control {
        if !bicraft_view::webui::available() {
            return Err(usage(
                "--viewer-control: this bicraft was built without the browser app that takes the requests (docs/dev/webui.md)",
            ));
        }
        let given = env_var("BICRAFT_VIEWER_CONTROL_TOKEN").filter(|t| !t.trim().is_empty());
        let token = match &given {
            Some(t) => ControlToken::new(t)
                .map_err(|e| usage(format!("serve: BICRAFT_VIEWER_CONTROL_TOKEN: {e}")))?,
            None => ControlToken::random().map_err(|e| (USAGE_ERROR, format!("serve: {e}")))?,
        };
        let file = match (&o.viewer_control_file, given.is_some()) {
            (Some(f), _) => Some(f.clone()),
            (None, false) => Some(
                crate::ui_cmd::default_file(crate::ui_cmd::Kind::Serve).ok_or_else(|| {
                    usage("--viewer-control: no place for the token file: give --viewer-control-file")
                })?,
            ),
            (None, true) => None,
        };
        control_file = file.map(|f| (f, token.clone()));
        config.viewer_control = Some(token);
    }
    let format = match o.log_format {
        Some(f) => f,
        None => match env_var("BICRAFT_LOG_FORMAT").filter(|v| !v.is_empty()) {
            Some(v) => LogFormat::parse(&v).map_err(|e| usage(format!("serve: BICRAFT_LOG_FORMAT: {e}")))?,
            None => LogFormat::Text,
        },
    };
    config.log_format = format;
    let grace = Duration::from_secs(o.grace_secs.unwrap_or(DEFAULT_GRACE_SECS));
    if let Some(a) = &auth {
        for (issuer, why) in a.prefetch() {
            say(
                format,
                "warn",
                "auth",
                &format!(
                    "bicraft serve: warning: the keys of OIDC issuer {issuer} cannot be fetched now (retried on use): {why}"
                ),
            );
        }
    }
    // SIGTERM / SIGINT / SIGHUP and Ctrl+C / Ctrl+Break start the drain; a second one ends the
    // process at once (a person at a terminal who does not want to wait)
    let signal = ShutdownSignal::new();
    let handler_signal = Arc::clone(&signal);
    if let Err(e) = ctrlc::set_handler(move || {
        if handler_signal.is_raised() {
            stderr_line("bicraft serve: second signal: exiting without waiting");
            std::process::exit(130);
        }
        handler_signal.raise();
    }) {
        say(
            format,
            "warn",
            "start",
            &format!("bicraft serve: warning: no signal handler ({e}): the server cannot drain gracefully"),
        );
    }
    let server =
        HttpServer::start(o.listen, &o.root, config).map_err(|e| (USAGE_ERROR, format!("serve: {e}")))?;
    let mut posture = match &auth {
        Some(a) => format!("authentication: {}", a.summary()),
        None => "loopback only, no authentication".into(),
    };
    match &o.tls {
        Some(_) if o.tls_require_client_cert => {
            posture.push_str("; TLS, a client certificate required and verified")
        }
        Some(_) if o.tls_client_ca.is_some() => posture.push_str("; TLS, client certificates verified"),
        Some(_) => posture.push_str("; TLS"),
        None => {}
    }
    match o.tls_client_ocsp {
        bicraft_http::OcspMode::Prefer => posture.push_str(", checked by OCSP when they name a responder"),
        bicraft_http::OcspMode::Require => posture.push_str(", their status required from OCSP"),
        bicraft_http::OcspMode::Off => {}
    }
    let line = format!(
        "bicraft {}: MCP Streamable HTTP (2026-07-28) on {} for the workspaces in {} ({posture}; \
         tool paths confined to each workspace; network access {})",
        env!("CARGO_PKG_VERSION"),
        server.url("<workspace>"),
        o.root.display(),
        if allow_network { "on" } else { "off" }
    );
    say(format, "info", "start", &line);
    let line = format!(
        "bicraft serve: files at {}, probes /healthz and /readyz{}; SIGTERM or Ctrl+C{} drains (grace {} s)",
        server.files_url("<workspace>"),
        match server.metrics_addr() {
            // the MCP port requires a client certificate, which probes do not present
            Some(m) if o.tls_require_client_cert =>
                format!(" (without a client certificate on the metrics listener {m} only)"),
            _ if o.tls_require_client_cert => " (with a client certificate only: no metrics listener)".into(),
            _ => String::new(),
        },
        if o.drain_on_stdin_close {
            " or the end of standard input"
        } else {
            ""
        },
        grace.as_secs()
    );
    say(format, "info", "start", &line);
    say(format, "info", "start", &caps_line);
    if let Some(line) = &proxy_line {
        say(format, "info", "start", line);
    }
    if o.read_only {
        say(
            format,
            "info",
            "start",
            "bicraft serve: read-only: every caller, editors and owners too, is served as a reader of the \
             saved files; nothing is written under the root (no save, upload, deletion, recovery journal \
             or autosave), so other read-only servers may serve the same folder",
        );
    }
    if let Some(a) = &auth
        && (a.embed_key().is_some() || !a.embed_origins().is_empty())
    {
        // counts only: never the secret
        say(
            format,
            "info",
            "start",
            &format!(
                "bicraft serve: embedding: the embed page /w/<id>/view/embed/ may be framed by {} origin(s); embed tokens {}",
                a.embed_origins().len(),
                if a.embed_key().is_some() { "on" } else { "off" }
            ),
        );
    }
    if let Some(d) = &o.viewer_logins_dir {
        say(
            format,
            "info",
            "start",
            &format!(
                "bicraft serve: viewer logins, embed token lists and readers' kept views stay across restarts in {} (owner-only)",
                d.display()
            ),
        );
    }
    if clock_line != "UTC" {
        say(
            format,
            "info",
            "start",
            &format!("bicraft serve: Power Query's local clock (DateTime.LocalNow) is {clock_line}"),
        );
    }
    if !o.no_viewer {
        say(
            format,
            "info",
            "start",
            &format!(
                "bicraft serve: live viewer at {} (private views; readers see saved files; never writes the project)",
                server.view_page_url("<workspace>")
            ),
        );
        if let Some(note) = ui_note {
            say(format, "info", "start", &format!("bicraft serve: {note}"));
        }
    }
    if let Some((file, token)) = &control_file {
        let base = o
            .auth
            .public_url
            .clone()
            .map(|u| u.trim_end_matches('/').to_string())
            .unwrap_or_else(|| {
                let scheme = if o.tls.is_some() { "https" } else { "http" };
                format!("{scheme}://{}", server.addr())
            });
        let body = serde_json::json!({"kind": "serve", "url": base, "token": token.reveal(),
                                      "pid": std::process::id()});
        let text = serde_json::to_string_pretty(&body).unwrap_or_default();
        bicraft_http::write_owner_only(file, text.as_bytes()).map_err(|e| {
            (
                USAGE_ERROR,
                format!("--viewer-control-file {}: {e}", file.display()),
            )
        })?;
    }
    if o.viewer_control {
        let place = match &control_file {
            Some((f, _)) => format!("token in {}", f.display()),
            None => "token from BICRAFT_VIEWER_CONTROL_TOKEN".to_string(),
        };
        say(
            format,
            "info",
            "start",
            &format!(
                "bicraft serve: UI control channel relayed to the app pages at {}api/control (editors and the control token; {place})",
                server.view_url("<workspace>")
            ),
        );
    }
    if let Some(m) = server.metrics_addr() {
        say(
            format,
            "info",
            "start",
            &format!(
                "bicraft serve: metrics at {}://{m}/metrics (Prometheus text format; no authentication on that port; \
                 also the probes /healthz and /readyz)",
                if o.metrics_tls { "https" } else { "http" }
            ),
        );
    }
    // For supervisors that cannot send a signal (Windows has no SIGTERM: services, test
    // harnesses): with `--drain-on-stdin-close`, the end of standard input starts the same drain.
    if o.drain_on_stdin_close {
        let stdin_signal = Arc::clone(&signal);
        let stdin = bicraft_env::threads::let_go(std::thread::Builder::new(), move || {
            let mut buf = [0u8; 4096];
            let mut stdin = std::io::stdin().lock();
            while matches!(stdin.read(&mut buf), Ok(n) if n > 0) {}
            stdin_signal.raise();
        });
        if let Err(e) = stdin {
            say(
                format,
                "warn",
                "start",
                &format!(
                    "bicraft serve: warning: the end of standard input is not watched ({e}): it starts no drain"
                ),
            );
        }
    }
    signal.wait();
    say(
        format,
        "info",
        "drain",
        &format!(
            "bicraft serve: shutting down: new requests get 503, running ones have {} s to finish; \
             nothing is saved",
            grace.as_secs()
        ),
    );
    let report = server.drain(grace);
    if let Some((file, _)) = &control_file {
        let _ = std::fs::remove_file(file);
    }
    say(
        format,
        if report.clean() { "info" } else { "warn" },
        "drain",
        &format!("bicraft serve: {}", drain_summary(&report)),
    );
    Ok(if report.clean() { OK } else { SHUTDOWN_LOST })
}

/// The viewer's logins folder must not be inside the workspace root (the file routes would serve
/// it): created when missing, then compared with the root, both canonical.
fn logins_dir_check(dir: &std::path::Path, root: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let d = std::fs::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if let Ok(r) = std::fs::canonicalize(root)
        && d.starts_with(&r)
    {
        return Err(format!(
            "{}: inside the workspace root; keep the logins elsewhere",
            dir.display()
        ));
    }
    Ok(())
}

/// One line on standard error, ignoring a write error: a server whose log pipe was closed (a
/// supervisor gone, a test that stopped reading) keeps serving instead of panicking in `errln!`.
fn stderr_line(line: &str) {
    let _ = writeln!(std::io::stderr().lock(), "{line}");
}

/// A server event: the human line as it is in the text format, a JSON line (without the
/// `bicraft serve: ` prefix) in the JSON format.
fn say(format: LogFormat, level: &str, event: &str, line: &str) {
    match format {
        LogFormat::Text => stderr_line(line),
        LogFormat::Json => {
            let message = line.strip_prefix("bicraft serve: ").unwrap_or(line);
            log_event(LogFormat::Json, None, level, event, message);
        }
    }
}

/// One line about a drain (workspace ids are the operator's folder names, never file names).
fn drain_summary(r: &DrainReport) -> String {
    let mut s = if r.finished_in_grace {
        "every request finished".to_string()
    } else {
        format!(
            "grace period over: {} tool call(s) cancelled, {} request(s) abandoned",
            r.cancelled, r.abandoned
        )
    };
    s.push_str(&format!("; {} workspace session(s) closed", r.closed));
    if !r.unsaved.is_empty() {
        s.push_str(&format!(
            "; unsaved changes discarded (not saved) in: {}",
            r.unsaved.join(", ")
        ));
    }
    if r.temp_removed > 0 {
        s.push_str(&format!("; {} upload temp folder(s) removed", r.temp_removed));
    }
    s.push_str(if r.clean() { "; exit 0" } else { "; exit 3" });
    s
}

/// The arguments of `serve token embed --secret-file F --workspace W --file PATH [--ttl SECS]
/// [--role R]... [--user U] [--custom-data TEXT] [--allow-export pdf|data]...
/// [--lang TAG]`: the secret's file and the token's contents.
fn embed_request(args: &[String]) -> Result<(PathBuf, bicraft_auth::embed::EmbedRequest), Failure> {
    let (mut secret, mut workspace, mut file, mut ttl, mut user) = (None, None, None, None, None);
    let (mut custom_data, mut lang) = (None, None);
    let mut roles = Vec::new();
    let mut exports = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let flag = a.as_str();
        match flag {
            "--secret-file" => secret = Some(PathBuf::from(value(&mut it, flag)?)),
            "--workspace" => workspace = Some(value(&mut it, flag)?.to_string()),
            "--file" => file = Some(value(&mut it, flag)?.to_string()),
            "--ttl" => {
                let v = value(&mut it, flag)?;
                ttl = Some(
                    v.parse::<u64>()
                        .map_err(|_| usage(format!("--ttl needs seconds, not `{v}`")))?,
                );
            }
            "--role" => roles.push(value(&mut it, flag)?.to_string()),
            "--user" => user = Some(value(&mut it, flag)?.to_string()),
            "--custom-data" => custom_data = Some(value(&mut it, flag)?.to_string()),
            "--lang" => {
                lang = Some(
                    crate::view_cmd::parse_lang(value(&mut it, flag)?)?
                        .tag()
                        .to_string(),
                );
            }
            "--allow-export" => exports.push(value(&mut it, flag)?),
            other => return Err(usage(format!("serve token embed: unexpected argument `{other}`"))),
        }
    }
    let need = |what: &str| usage(format!("serve token embed needs {what}"));
    let exports = bicraft_auth::embed::Exports::from_names(exports)
        .ok_or_else(|| usage("--allow-export takes `pdf` or `data`"))?;
    let request = bicraft_auth::embed::EmbedRequest {
        workspace: workspace.ok_or_else(|| need("--workspace ID"))?,
        file: file.ok_or_else(|| need("--file PATH (workspace-relative)"))?,
        roles,
        user,
        custom_data,
        exports,
        lang,
        ttl_secs: ttl.unwrap_or(bicraft_auth::embed::DEFAULT_TTL_SECS),
    };
    let secret = secret
        .or_else(|| std::env::var_os("BICRAFT_EMBED_SECRET_FILE").map(PathBuf::from))
        .ok_or_else(|| need("--secret-file FILE (or BICRAFT_EMBED_SECRET_FILE)"))?;
    bicraft_auth::embed::check_request(&request).map_err(|e| usage(format!("serve token embed: {e}")))?;
    Ok((secret, request))
}

/// `bicraft-cli serve token create --name N [--role R]... [--group G]...` and
/// `bicraft-cli serve token hash --name N` (the token on stdin).
fn token(args: &[String]) -> Result<u8, Failure> {
    let (sub, rest) = match args.split_first() {
        Some((s, r)) => (s.as_str(), r),
        None => {
            return Err(usage(
                "serve token needs `create`, `hash`, `embed` or `embed-secret`",
            ));
        }
    };
    match sub {
        "embed" => {
            let (secret, request) = embed_request(rest)?;
            let key = bicraft_auth::embed::EmbedKey::from_file(&secret)
                .map_err(|e| (USAGE_ERROR, format!("serve token embed: {e}")))?;
            let issued = bicraft_auth::embed::issue(&key, &request)
                .map_err(|e| (USAGE_ERROR, format!("serve token embed: {e}")))?;
            // printed once on stdout, stored nowhere
            outln!("{}", issued.token);
            errln!(
                "An embed token for {} in workspace {}, id {}, valid until {} (Unix time): put it in the \
                 embed page's URL fragment (#token=…), never in its query; an owner revokes it by its id \
                 (docs/server/embedding.md).",
                request.file,
                request.workspace,
                issued.id,
                issued.expires_at
            );
            return Ok(OK);
        }
        "embed-secret" => {
            if let Some(other) = rest.first() {
                return Err(usage(format!(
                    "serve token embed-secret: unexpected argument `{other}`"
                )));
            }
            let s = bicraft_auth::embed::EmbedKey::generate_secret()
                .map_err(|e| (1, format!("serve token: {e}")))?;
            outln!("{s}");
            errln!(
                "Write it to a file readable by the server only and pass --embed-secret-file FILE; a new \
                 secret ends every embed token signed with the old one."
            );
            return Ok(OK);
        }
        _ => {}
    }
    let mut name = None;
    let (mut roles, mut groups) = (Vec::new(), Vec::new());
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--name" => name = Some(value(&mut it, "--name")?.to_string()),
            "--role" => roles.push(value(&mut it, "--role")?.to_string()),
            "--group" => groups.push(value(&mut it, "--group")?.to_string()),
            other => return Err(usage(format!("serve token: unexpected argument `{other}`"))),
        }
    }
    let name =
        name.ok_or_else(|| usage("serve token needs --name NAME (the identity in the ACL: token:NAME)"))?;
    let (secret, hash) = match sub {
        "create" => {
            let t = tokens::generate().map_err(|e| (1, format!("serve token: {e}")))?;
            let h = tokens::hash_token(&t).map_err(|e| (1, format!("serve token: {e}")))?;
            (Some(t), h)
        }
        "hash" => {
            let mut input = String::new();
            std::io::stdin()
                .take(4096)
                .read_to_string(&mut input)
                .map_err(|e| (1, format!("serve token hash: {e}")))?;
            let h = tokens::hash_token(input.trim())
                .map_err(|e| (USAGE_ERROR, format!("serve token hash: {e}")))?;
            (None, h)
        }
        other => {
            return Err(usage(format!(
                "serve token: unknown action `{other}` (create, hash)"
            )));
        }
    };
    let entry = tokens::entry_json(&name, &hash, &roles, &groups);
    if let Some(t) = secret {
        // printed once on stdout, stored nowhere
        outln!("token: {t}");
        errln!("Give the token to the agent (Authorization: Bearer <token>); it is shown only once.");
    }
    outln!("entry: {entry}");
    errln!(
        "Add the entry to the \"tokens\" list of the tokens file (--api-tokens FILE or BICRAFT_API_TOKENS_FILE)."
    );
    Ok(OK)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_string()).collect()
    }

    fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = pairs.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect();
        move |k| m.get(k).cloned()
    }

    #[test]
    fn operations_flags() {
        let o = parse(&args(&[
            "--root",
            "r",
            "--max-upload-bytes",
            "2G",
            "--shutdown-grace",
            "0",
            "--idle-timeout",
            "600",
            "--ready-memory-percent",
            "90",
            "--drain-on-stdin-close",
        ]))
        .unwrap();
        assert_eq!(o.max_upload_bytes, Some(2 << 30));
        assert_eq!(o.grace_secs, Some(0));
        assert_eq!(o.idle_timeout_secs, Some(600));
        assert_eq!(o.ready_memory_percent, Some(90));
        assert!(o.drain_on_stdin_close);
        let o = parse(&args(&[
            "--root",
            "r",
            "--max-views-per-user",
            "3",
            "--max-views",
            "12",
            "--view-idle",
            "60",
        ]))
        .unwrap();
        assert_eq!(
            (o.max_views_per_user, o.max_views, o.view_idle_secs),
            (Some(3), Some(12), Some(60))
        );
        for flag in ["--max-views-per-user", "--max-views", "--view-idle"] {
            assert!(parse(&args(&["--root", "r", flag, "0"])).is_err(), "{flag}");
        }
        let o = parse(&args(&[
            "--root",
            "r",
            "--recovery-dir",
            "rec",
            "--allow-autosave",
        ]))
        .unwrap();
        assert_eq!(o.recovery_dir, Some(PathBuf::from("rec")));
        assert!(o.allow_autosave);
        let o = parse(&args(&["--root", "r"])).unwrap();
        assert_eq!((o.recovery_dir, o.allow_autosave), (None, false));
        assert!(parse(&args(&["--root", "r", "--recovery-dir"])).is_err());
        // M's local clock: UTC unless --local-offset, or TZ, says otherwise
        assert_eq!(parse(&args(&["--root", "r"])).unwrap().local_offset, None);
        let o = parse(&args(&["--root", "r", "--local-offset", "+02:00"])).unwrap();
        assert_eq!(o.local_offset.as_deref(), Some("+02:00"));
        assert!(parse(&args(&["--root", "r", "--local-offset", "machine"])).is_ok());
        let zone = server_clock(Some("Europe/Paris"), &|_| None).unwrap();
        assert_eq!(zone.describe(), "the time zone Europe/Paris");
        // 15 January and 15 July 2026
        assert_eq!(zone.offset_at(1_768_478_400_000), 60);
        assert_eq!(zone.offset_at(1_784_116_800_000), 120);
        for bad in ["Europe/Nowhere", "+15:00", ""] {
            assert!(
                parse(&args(&["--root", "r", "--local-offset", bad])).is_err(),
                "{bad}"
            );
        }
        let no_env = |_: &str| None;
        let tz = |n: &str| (n == "TZ").then(|| "CET-1CEST,M3.5.0,M10.5.0/3".to_string());
        let at = |c: bicraft_engine::LocalClock| c.offset_at(0);
        assert_eq!(server_clock(None, &no_env).map(at), Ok(0));
        assert_eq!(server_clock(Some("-05:30"), &tz).map(at), Ok(-330));
        assert!(matches!(
            server_clock(None, &tz),
            Ok(bicraft_engine::LocalClock::Zone(_))
        ));
        assert!(matches!(
            server_clock(Some("utc"), &tz),
            Ok(bicraft_engine::LocalClock::Utc)
        ));
        assert!(!parse(&args(&["--root", "r"])).unwrap().drain_on_stdin_close);
        let o = parse(&args(&[
            "--root",
            "r",
            "--metrics-listen",
            "127.0.0.1:9090",
            "--metrics-workspace-label",
            "--log-format",
            "json",
        ]))
        .unwrap();
        assert_eq!(o.metrics_listen, Some("127.0.0.1:9090".parse().unwrap()));
        assert!(o.metrics_workspace_label);
        assert_eq!(o.log_format, Some(LogFormat::Json));
        let o = parse(&args(&["--root", "r"])).unwrap();
        assert_eq!(
            (o.metrics_listen, o.metrics_workspace_label, o.log_format),
            (None, false, None)
        );
        for (flag, v) in [("--metrics-listen", "9090"), ("--log-format", "xml")] {
            assert!(parse(&args(&["--root", "r", flag, v])).is_err(), "{flag} {v}");
        }
        // --metrics-tls reuses the server's certificate on the metrics port: both are needed
        let tls = ["--tls-cert", "c.pem", "--tls-key", "k.pem"];
        let metrics = ["--metrics-listen", "127.0.0.1:9090"];
        let with = |extra: &[&[&str]]| {
            let mut a = vec!["--root", "r", "--metrics-tls"];
            for e in extra {
                a.extend_from_slice(e);
            }
            parse(&args(&a))
        };
        assert!(with(&[&tls, &metrics]).unwrap().metrics_tls);
        assert!(with(&[&tls]).is_err());
        assert!(with(&[&metrics]).is_err());
        assert!(!parse(&args(&["--root", "r"])).unwrap().metrics_tls);
        // revocation lists belong to a client CA: refused without one
        let crl = ["--tls-client-crl", "a.crl", "--tls-client-crl", "b.crl"];
        let ca = ["--tls-client-ca", "ca.pem"];
        let o = parse(&args(&[&["--root", "r"][..], &tls, &ca, &crl].concat())).unwrap();
        assert_eq!(
            o.tls_client_crls,
            [PathBuf::from("a.crl"), PathBuf::from("b.crl")]
        );
        let e = parse(&args(&[&["--root", "r"][..], &tls, &crl].concat())).unwrap_err();
        assert!(e.1.contains("--tls-client-ca"), "{}", e.1);
        // a required client certificate needs the CA it must chain to
        let req = ["--tls-require-client-cert"];
        let o = parse(&args(&[&["--root", "r"][..], &tls, &ca, &req].concat())).unwrap();
        assert!(o.tls_require_client_cert);
        assert!(
            !parse(&args(&[&["--root", "r"][..], &tls, &ca].concat()))
                .unwrap()
                .tls_require_client_cert
        );
        for alone in [
            &[&["--root", "r"][..], &tls, &req].concat(),
            &[&["--root", "r"][..], &req].concat(),
        ] {
            let e = parse(&args(alone)).unwrap_err();
            assert!(
                e.1.contains("--tls-require-client-cert needs --tls-client-ca"),
                "{}",
                e.1
            );
        }
        // OCSP checks the client CA's certificates: a mode, and a client CA
        let base = [&["--root", "r"][..], &tls, &ca].concat();
        assert_eq!(
            parse(&args(&base)).unwrap().tls_client_ocsp,
            bicraft_http::OcspMode::Off
        );
        for (mode, want) in [
            ("off", bicraft_http::OcspMode::Off),
            ("prefer", bicraft_http::OcspMode::Prefer),
            ("require", bicraft_http::OcspMode::Require),
        ] {
            let o = parse(&args(&[&base[..], &["--tls-client-ocsp", mode]].concat())).unwrap();
            assert_eq!(o.tls_client_ocsp, want);
        }
        let e = parse(&args(&[&base[..], &["--tls-client-ocsp", "always"]].concat())).unwrap_err();
        assert!(
            e.1.contains("--tls-client-ocsp needs off, prefer or require"),
            "{}",
            e.1
        );
        let e = parse(&args(
            &[&["--root", "r"][..], &tls, &["--tls-client-ocsp", "require"]].concat(),
        ))
        .unwrap_err();
        assert!(e.1.contains("--tls-client-ocsp needs --tls-client-ca"), "{}", e.1);
        for (flag, v) in [
            ("--max-upload-bytes", "lots"),
            ("--max-upload-bytes", "0"),
            ("--shutdown-grace", "-1"),
            ("--shutdown-grace", "999999"),
            ("--idle-timeout", "0"),
            ("--ready-memory-percent", "0"),
            ("--ready-memory-percent", "101"),
        ] {
            assert!(parse(&args(&["--root", "r", flag, v])).is_err(), "{flag} {v}");
        }
        let r = DrainReport {
            finished_in_grace: false,
            cancelled: 1,
            unsaved: vec!["sales".into()],
            ..DrainReport::default()
        };
        let s = drain_summary(&r);
        assert!(
            s.contains("1 tool call(s) cancelled") && s.contains("sales") && s.ends_with("exit 3"),
            "{s}"
        );
        // a zone of which the machine has no file is UTC, and said so
        let zone = server_clock(None, &tz).unwrap();
        assert!(clock_text(&zone, false).starts_with("UTC, because"));
        assert_eq!(clock_text(&zone, true), zone.describe());
    }

    #[test]
    fn the_language_of_the_reports_is_a_flag() {
        let lang = |v: &str| parse(&args(&["--root", "r", "--lang", v])).map(|o| o.ui_language);
        assert_eq!(lang("fr").unwrap().unwrap().tag(), "fr");
        assert!(lang("no such tag").unwrap_err().1.contains("--lang"));
        assert_eq!(parse(&args(&["--root", "r"])).unwrap().ui_language, None);
    }

    #[test]
    fn read_only_refuses_what_writes() {
        assert!(parse(&args(&["--root", "r", "--read-only"])).unwrap().read_only);
        assert!(!parse(&args(&["--root", "r"])).unwrap().read_only);
        for flags in [
            vec!["--recovery-dir", "rec"],
            vec!["--allow-autosave"],
            vec!["--viewer-control"],
        ] {
            let mut a = vec!["--root", "r", "--read-only"];
            a.extend(flags.iter().copied());
            let e = parse(&args(&a)).unwrap_err();
            assert!(e.1.contains("--read-only") && e.1.contains(flags[0]), "{}", e.1);
        }
    }

    #[test]
    fn connection_caps_are_flags() {
        let o = parse(&args(&[
            "--root",
            "r",
            "--max-connections",
            "512",
            "--max-connections-per-address",
            "256",
        ]))
        .unwrap();
        assert_eq!(
            (o.max_connections, o.max_connections_per_address),
            (Some(512), Some(256))
        );
        let o = parse(&args(&["--root", "r"])).unwrap();
        assert_eq!((o.max_connections, o.max_connections_per_address), (None, None));
        for flag in ["--max-connections", "--max-connections-per-address"] {
            assert!(parse(&args(&["--root", "r", flag, "0"])).is_err(), "{flag}");
        }
    }

    #[test]
    fn serve_needs_a_root() {
        let e = parse(&args(&["--listen", "127.0.0.1:0"])).unwrap_err();
        assert!(e.1.contains("--root"), "{}", e.1);
        let e = parse(&args(&["--root", "r", "--queue", "0"])).unwrap_err();
        assert!(e.1.contains("positive"), "{}", e.1);
        // the pre-sandbox flag is gone: the sandbox is always on
        let e = parse(&args(&["--root", "r", "--insecure-local-only"])).unwrap_err();
        assert!(e.1.contains("unexpected argument"), "{}", e.1);
        let o = parse(&args(&[
            "--root",
            "r",
            "--listen",
            "[::1]:0",
            "--allow-origin",
            "https://a.example",
            "--max-body-bytes",
            "1024",
            "--allow-network",
        ]))
        .unwrap();
        assert_eq!(o.listen, "[::1]:0".parse().unwrap());
        assert_eq!(o.allowed_origins, ["https://a.example"]);
        assert_eq!(o.max_body_bytes, Some(1024));
        assert!(o.allow_network);
        let o = parse(&args(&["--root", "r", "--connect-near", "127.0.0.1:5432"])).unwrap();
        assert_eq!(o.connect_near, ["127.0.0.1:5432".parse().unwrap()]);
        // a name could lead anywhere, and a port is one service
        for v in ["localhost:5432", "127.0.0.1", "127.0.0.1:0"] {
            let e = parse(&args(&["--root", "r", "--connect-near", v])).unwrap_err();
            assert!(e.1.contains("IP:PORT"), "{}", e.1);
        }
        let o = parse(&args(&["--root", "r"])).unwrap();
        assert_eq!(o.listen, DEFAULT_LISTEN.parse().unwrap());
        assert!(!o.allow_network);
        // a non-loopback address parses: `serve` refuses it unless authentication is configured
        let o = parse(&args(&["--root", "r", "--listen", "0.0.0.0:80"])).unwrap();
        assert!(!o.listen.ip().is_loopback());
    }

    #[test]
    fn auth_from_flags_and_environment() {
        let none = env_of(&[]);
        assert!(auth_config(&AuthFlags::default(), &none).unwrap().is_none());
        let o = parse(&args(&[
            "--root",
            "r",
            "--oidc-issuer",
            "https://login.example.com/t/v2.0",
            "--oidc-audience",
            "api://bicraft",
            "--oidc-scope",
            "bicraft.use",
            "--trusted-proxy",
            "10.0.0.0/8",
            "--proxy-user-header",
            "Remote-User",
            "--proxy-cert-header",
            "X-Ssl-Client-S256",
            "--require-bound-tokens",
            "--grant",
            "group:bi=*",
            "--reader-grant",
            "group:viewers=sales,hr",
            "--public-url",
            "https://bi.example.com",
        ]))
        .unwrap();
        let env = env_of(&[
            ("BICRAFT_OIDC_ISSUERS", "https://accounts.google.com"),
            ("BICRAFT_AUTH_GRANTS", "email:ana@example.com=sales;token:ci=*"),
            (
                "BICRAFT_AUTH_READER_GRANTS",
                "token:dash=*;group:west=sales:West,North%20West",
            ),
            ("BICRAFT_TRUSTED_PROXIES", "192.168.0.0/16, ::1"),
        ]);
        let c = auth_config(&o.auth, &env).unwrap().unwrap();
        assert_eq!(c.issuers.len(), 2);
        assert!(c.issuers.iter().all(|i| i.audiences == ["api://bicraft"]));
        assert!(c.issuers.iter().all(|i| i.required_scopes == ["bicraft.use"]));
        let p = c.proxy.as_ref().unwrap();
        assert_eq!(p.trusted.len(), 3);
        assert_eq!(p.user_header, "Remote-User");
        assert_eq!(p.cert_header.as_deref(), Some("X-Ssl-Client-S256"));
        assert!(c.require_bound_tokens);
        assert_eq!(c.acl.grants.len(), 6);
        let readers: Vec<String> = c
            .acl
            .grants
            .iter()
            .filter(|g| g.access == Access::Reader)
            .map(|g| format!("{:?}", g.subject))
            .collect();
        assert_eq!(
            readers,
            ["Token(\"dash\")", "Group(\"west\")", "Group(\"viewers\")"]
        );
        let roles: Vec<&str> = c
            .acl
            .grants
            .iter()
            .flat_map(|g| &g.model_roles)
            .map(String::as_str)
            .collect();
        assert_eq!(roles, ["West", "North West"]);
        assert_eq!(c.public_url.as_deref(), Some("https://bi.example.com"));
        Authenticator::new(c).unwrap();
        // errors: header without proxy, audience without issuer, bad grant, bad CIDR, URL alone
        for (flags, why) in [
            (vec!["--proxy-user-header", "X"], "--trusted-proxy"),
            (vec!["--oidc-audience", "a"], "--oidc-issuer"),
            (vec!["--grant", "nobody"], "SUBJECT=WORKSPACES"),
            (vec!["--reader-grant", "nobody"], "SUBJECT=WORKSPACES"),
            (vec!["--reader-grant", "group:west=sales:"], "role name"),
            (vec!["--grant", "group:west=sales:West"], "reader grant"),
            (vec!["--trusted-proxy", "10.0.0.0/99"], "CIDR"),
            (vec!["--public-url", "https://x.example"], "authentication mode"),
        ] {
            let mut a = vec!["--root", "r"];
            a.extend(flags);
            let o = parse(&args(&a)).unwrap();
            let e = auth_config(&o.auth, &none).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
    }

    #[test]
    fn embedding_settings_from_flags_and_environment() {
        let dir = crate::tempdir::TempDir::new("embed-check");
        let (good, short) = (dir.join("good.secret"), dir.join("short.secret"));
        std::fs::write(&good, format!("{}\n", "ab".repeat(32))).unwrap();
        std::fs::write(&short, "too short").unwrap();
        let mode = ["--root", "r", "--trusted-proxy", "10.0.0.0/8"];
        let with = |extra: &[&str]| {
            let mut a = mode.to_vec();
            a.extend(extra);
            parse(&args(&a)).unwrap()
        };
        // origins from the flags and the variable, checked, lowercased and listed once; the
        // secret from the variable
        let o = with(&["--embed-origin", "https://Intranet.example.com/"]);
        let vars = [
            (
                "BICRAFT_EMBED_ORIGINS",
                "https://intranet.example.com, http://localhost:8080",
            ),
            ("BICRAFT_EMBED_SECRET_FILE", good.to_str().unwrap()),
        ];
        let env = env_of(&vars);
        let c = auth_config(&o.auth, &env).unwrap().unwrap();
        assert_eq!(
            c.embed_origins,
            ["https://intranet.example.com", "http://localhost:8080"]
        );
        assert!(c.embed_key.is_some());
        // refused: a wildcard, a path, a secret too short, embedding without an authentication mode
        let none = env_of(&[]);
        for (extra, why) in [
            (vec!["--embed-origin", "*"], "embed origin"),
            (vec!["--embed-origin", "https://*.example.com"], "embed origin"),
            (
                vec!["--embed-origin", "https://a.example.com/app"],
                "embed origin",
            ),
            (vec!["--embed-secret-file", short.to_str().unwrap()], "32"),
        ] {
            let e = auth_config(&with(&extra).auth, &none).unwrap_err();
            assert!(e.contains(why), "{extra:?}: {e}");
        }
        let alone = parse(&args(&["--root", "r", "--embed-origin", "https://a.example.com"])).unwrap();
        let e = auth_config(&alone.auth, &none).unwrap_err();
        assert!(e.contains("authentication mode"), "{e}");
        // `serve token embed`: the token's contents, checked before anything is signed
        let secret = good.to_str().unwrap();
        let (file, r) = embed_request(&args(&[
            "--secret-file",
            secret,
            "--workspace",
            "sales",
            "--file",
            "reports/sales.pbip",
            "--role",
            "East",
            "--user",
            "ana@example.com",
            "--custom-data",
            "tenant-7",
            "--allow-export",
            "data",
        ]))
        .unwrap();
        assert_eq!(file, good);
        assert_eq!(
            (r.workspace.as_str(), r.file.as_str()),
            ("sales", "reports/sales.pbip")
        );
        assert_eq!(r.ttl_secs, bicraft_auth::embed::DEFAULT_TTL_SECS);
        assert_eq!(r.custom_data.as_deref(), Some("tenant-7"));
        assert!(r.exports.data && !r.exports.pdf);
        let all = [
            "--secret-file",
            secret,
            "--workspace",
            "w",
            "--file",
            "a.pbip",
            "--allow-export",
            "all",
        ];
        assert!(embed_request(&args(&all)).is_err(), "an unknown export");
        let in_language = |tag: &str| {
            let mut a = args(&all[..6]);
            a.extend(args(&["--lang", tag]));
            embed_request(&a).map(|(_, r)| r.lang)
        };
        assert_eq!(in_language("ja_jp").unwrap().as_deref(), Some("ja-JP"));
        assert!(in_language("no such tag").is_err());
        for bad in [
            vec!["--secret-file", secret, "--file", "a.pbip"],
            vec![
                "--secret-file",
                secret,
                "--workspace",
                "w",
                "--file",
                "a.pbip",
                "--ttl",
                "999999",
            ],
            vec!["--secret-file", secret, "--workspace", "w", "--file", "../a.pbip"],
            vec![
                "--secret-file",
                secret,
                "--workspace",
                "w",
                "--file",
                "a.pbip",
                "--user",
                "u",
            ],
        ] {
            assert!(embed_request(&args(&bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn server_caps_and_limits() {
        // a server always has a memory limit: the flag, the variable, the system's, a default
        let gib = 1u64 << 30;
        assert_eq!(
            memory_limit(Some(2 * gib), Some("8G"), Some(16 * gib)).unwrap().0,
            2 * gib
        );
        assert_eq!(memory_limit(None, Some("8G"), Some(16 * gib)).unwrap().0, 8 * gib);
        // (sized by itself, it holds in its container with the margin of the charts, whatever its size)
        for container in [gib, 4 * gib, 16 * gib] {
            let limit = memory_limit(None, None, Some(container)).unwrap().0;
            assert!(
                limit + limit / 2 + SERVER_BASE <= container && limit > container / 4,
                "{limit}"
            );
        }
        assert_eq!(
            memory_limit(None, Some(" "), None).unwrap().0,
            FALLBACK_MEMORY_LIMIT
        );
        for off in ["none", "unlimited", "0", "lots"] {
            assert!(memory_limit(None, Some(off), Some(16 * gib)).is_err(), "{off}");
        }
        assert!(parse(&args(&["--root", "r", "--memory-limit", "none"])).is_err());
        let o = parse(&args(&[
            "--root",
            "r",
            "--memory-limit",
            "6G",
            "--max-dax-timeout",
            "45",
            "--max-batch",
            "50",
            "--max-command-time",
            "90",
            "--max-refresh-time",
            "7200",
            "--workspace-quota",
            "20G",
            "--rate-limit",
            "600:60",
            "--auth-failure-limit",
            "20",
            "--viewer-logins-dir",
            "logins",
            "--owner-grant",
            "group:leads=*",
        ]))
        .unwrap();
        assert_eq!(o.memory_limit, Some(6 * gib));
        assert_eq!((o.max_dax_timeout_secs, o.max_batch), (Some(45), Some(50)));
        assert_eq!((o.max_command_secs, o.max_refresh_secs), (Some(90), Some(7200)));
        assert_eq!(o.workspace_quota, Some(20 * gib));
        assert_eq!(
            o.rate_limit,
            Some(RateLimit {
                per_minute: 600,
                burst: 60
            })
        );
        assert_eq!(o.auth_failure_limit.map(|r| r.burst), Some(20));
        assert_eq!(o.viewer_logins_dir, Some(PathBuf::from("logins")));
        for (flag, v) in [
            ("--max-dax-timeout", "0"),
            ("--max-dax-timeout", "601"),
            ("--max-batch", "0"),
            ("--max-command-time", "0"),
            ("--max-refresh-time", "forever"),
            ("--workspace-quota", "lots"),
            ("--rate-limit", "fast"),
        ] {
            assert!(parse(&args(&["--root", "r", flag, v])).is_err(), "{flag} {v}");
        }
        // owner grants from the flag and the variable
        let env = env_of(&[
            ("BICRAFT_AUTH_OWNER_GRANTS", "email:ana@example.com=sales"),
            ("BICRAFT_API_TOKENS_FILE", ""),
        ]);
        let mut flags = o.auth;
        flags.trusted_proxies.push("10.0.0.0/8".into());
        let c = auth_config(&flags, &env).unwrap().unwrap();
        assert_eq!(
            c.acl.grants.iter().filter(|g| g.access == Access::Owner).count(),
            2
        );
        // the logins never go inside the workspace root
        let root = crate::tempdir::TempDir::new("logins-check");
        std::fs::create_dir_all(root.join("ws")).unwrap();
        assert!(logins_dir_check(&root.join("ws/.logins"), &root).is_err());
        assert!(logins_dir_check(&root.join(".logins"), &root).is_err());
        let outside = crate::tempdir::TempDir::new("logins-out");
        assert!(logins_dir_check(&outside, &root).is_ok());
    }

    #[test]
    fn hosts_from_the_public_url() {
        let none = env_of(&[]);
        let f = AuthFlags::default();
        assert_eq!(host_policy(&f, &none, None), HostPolicy::Loopback);
        assert_eq!(
            host_policy(&f, &none, Some("https://bi.example.com")),
            HostPolicy::Names(vec!["bi.example.com".into(), "bi.example.com:443".into()])
        );
        assert_eq!(
            host_policy(&f, &none, Some("https://bi.example.com:443")),
            HostPolicy::Names(vec!["bi.example.com:443".into(), "bi.example.com".into()])
        );
        assert_eq!(
            host_policy(&f, &none, Some("http://bi.internal:8080")),
            HostPolicy::Names(vec!["bi.internal:8080".into()])
        );
        assert_eq!(
            host_policy(&f, &none, Some("https://[2001:db8::1]")),
            HostPolicy::Names(vec!["[2001:db8::1]".into(), "[2001:db8::1]:443".into()])
        );
        let f = AuthFlags {
            allow_hosts: vec!["bicraft.svc".into()],
            ..AuthFlags::default()
        };
        let env = env_of(&[("BICRAFT_ALLOWED_HOSTS", "a.example,b.example")]);
        assert_eq!(
            host_policy(&f, &env, None),
            HostPolicy::Names(vec!["a.example".into(), "b.example".into(), "bicraft.svc".into()])
        );
    }
}
