//! `bicraft-cli controller`: the workspace controller of a Kubernetes deployment (crate
//! `bicraft-controller`; docs/dev/kubernetes.md, "The controller"). It reconciles `BicraftWorkspace`
//! resources and serves the gateway: the admin API and every workspace's MCP endpoint and files,
//! with wake on request and idle scale to zero.
//!
//! Authentication is the one of `bicraft-cli serve` (same flags and `BICRAFT_*` variables, docs/dev/auth.md);
//! `--admin SUBJECT` (or `BICRAFT_CONTROLLER_ADMINS`, `;`-separated) names who may create and
//! delete workspaces. The configuration (classes, egress profiles, pod settings) is a JSON file:
//! `--config FILE` or `BICRAFT_CONTROLLER_CONFIG`.
//!
//! With `--lease NAME`, several controllers run and the one that holds this `Lease` acts, the others
//! standing by (docs/dev/kubernetes.md, "Two controllers").

use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bicraft_auth::acl::Acl;
use bicraft_auth::{Authenticator, Grant};
use bicraft_controller::leader::{self, Step};
use bicraft_controller::spec::read_name;
use bicraft_controller::{
    Config, Controller, Gateway, GatewayConfig, HttpKube, Kube, Leader, SignOuts, Upstream,
};
use bicraft_mcp::{HostPolicy, ShutdownSignal};

use super::serve_cmd::{AuthFlags, auth_config, auth_flag, env_var, host_policy};
use super::{Failure, OK, USAGE_ERROR, usage, value};

const DEFAULT_LISTEN: &str = "127.0.0.1:7979";
const DEFAULT_INTERVAL_SECS: u64 = 5;
const DEFAULT_GRACE_SECS: u64 = 30;
/// Exit code when connections were still open at the end of the grace period.
const SHUTDOWN_LOST: u8 = 3;
/// Exit code of a leader another controller has replaced: started again, it stands by.
const REPLACED: u8 = 4;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ControllerOptions {
    pub config: Option<PathBuf>,
    pub listen: Option<String>,
    pub kube_api: Option<String>,
    pub namespace: Option<String>,
    pub admins: Vec<String>,
    pub interval_secs: Option<u64>,
    pub grace_secs: Option<u64>,
    pub lease: Option<String>,
    /// `--sign-outs NAME`: the Secret that keeps the sessions ended at their provider.
    pub sign_outs: Option<String>,
    /// `--max-connections N`, `--max-connections-per-address N`: the gateway's open connections at most.
    pub max_connections: Option<usize>,
    pub max_connections_per_address: Option<usize>,
    /// `--metrics-listen IP:PORT`: the controller's figures for Prometheus.
    pub metrics_listen: Option<SocketAddr>,
    pub auth: AuthFlags,
}

pub(crate) fn parse(args: &[String]) -> Result<ControllerOptions, Failure> {
    let mut o = ControllerOptions::default();
    let secs = |flag: &str, v: &str, max: u64| -> Result<u64, Failure> {
        v.parse::<u64>()
            .ok()
            .filter(|n| *n <= max)
            .ok_or_else(|| usage(format!("{flag} needs seconds (0 to {max}), not `{v}`")))
    };
    let number = |flag: &str, v: &str| -> Result<usize, Failure> {
        v.parse::<usize>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| usage(format!("{flag} needs a positive number, not `{v}`")))
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let flag = a.as_str();
        match flag {
            "--config" => o.config = Some(PathBuf::from(value(&mut it, flag)?)),
            "--listen" => o.listen = Some(value(&mut it, flag)?.to_string()),
            "--kube-api" => o.kube_api = Some(value(&mut it, flag)?.to_string()),
            "--namespace" => o.namespace = Some(value(&mut it, flag)?.to_string()),
            "--admin" => o.admins.push(value(&mut it, flag)?.to_string()),
            "--interval" => {
                let v = secs(flag, value(&mut it, flag)?, 3600)?;
                if v == 0 {
                    return Err(usage("--interval needs at least 1 second"));
                }
                o.interval_secs = Some(v);
            }
            "--lease" => {
                let v = value(&mut it, flag)?;
                if !bicraft_controller::config::dns_subdomain(v) {
                    return Err(usage(format!(
                        "--lease needs the name of a Kubernetes Lease, not `{v}`"
                    )));
                }
                o.lease = Some(v.to_string());
            }
            "--sign-outs" => {
                let v = value(&mut it, flag)?;
                if !bicraft_controller::config::dns_subdomain(v) {
                    return Err(usage(format!(
                        "--sign-outs needs the name of a Kubernetes Secret, not `{v}`"
                    )));
                }
                o.sign_outs = Some(v.to_string());
            }
            "--metrics-listen" => {
                let v = value(&mut it, flag)?;
                let addr = v.parse::<SocketAddr>().map_err(|_| {
                    usage(format!(
                        "--metrics-listen needs IP:PORT (loopback or the pod address), not `{v}`"
                    ))
                })?;
                o.metrics_listen = Some(addr);
            }
            "--max-connections" => o.max_connections = Some(number(flag, value(&mut it, flag)?)?),
            "--max-connections-per-address" => {
                o.max_connections_per_address = Some(number(flag, value(&mut it, flag)?)?);
            }
            "--shutdown-grace" => o.grace_secs = Some(secs(flag, value(&mut it, flag)?, 86_400)?),
            other => {
                if !auth_flag(other, &mut it, &mut o.auth)? {
                    return Err(usage(format!("controller: unexpected argument `{other}`")));
                }
            }
        }
    }
    Ok(o)
}

/// The subjects of `--admin` and `BICRAFT_CONTROLLER_ADMINS`.
fn admins(o: &ControllerOptions, env: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let mut v: Vec<String> = env("BICRAFT_CONTROLLER_ADMINS")
        .map(|s| {
            s.split([';', '\n', '\r'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    v.extend(o.admins.iter().cloned());
    v
}

/// Where workspace pods accept the gateway's identity headers from: the configured ranges, else
/// this pod's own address (`POD_IP`, from the downward API).
fn trusted_cidrs(cfg: &Config, pod_ip: Option<String>) -> Result<Vec<String>, String> {
    if !cfg.gateway_trusted_cidrs.is_empty() {
        return Ok(cfg.gateway_trusted_cidrs.clone());
    }
    let ip: IpAddr = pod_ip
        .as_deref()
        .and_then(|s| s.trim().parse().ok())
        .ok_or("set POD_IP (the downward API's status.podIP) or gatewayTrustedCidrs in the configuration")?;
    Ok(vec![match ip {
        IpAddr::V4(_) => format!("{ip}/32"),
        IpAddr::V6(_) => format!("{ip}/128"),
    }])
}

/// This process's name in the lease: its pod's, and random digits so that no two are ever the same.
fn lease_identity(env: &dyn Fn(&str) -> Option<String>) -> Result<String, String> {
    let pod = ["POD_NAME", "HOSTNAME"]
        .iter()
        .find_map(|k| env(k).filter(|v| !v.trim().is_empty()))
        .unwrap_or_else(|| "controller".into());
    Ok(format!("{}_{}", pod.trim(), bicraft_auth::tokens::random_hex(8)?))
}

/// What a controller among several needs besides its lease: addresses the workspace pods trust that
/// a take-over does not change.
fn lease_check(cfg: &Config) -> Result<(), String> {
    if cfg.gateway_trusted_cidrs.is_empty() {
        return Err(
            "--lease needs gatewayTrustedCidrs in the configuration (the controller pods' addresses): trusting \
             one pod's own address, every take-over would restart the awake workspaces"
                .into(),
        );
    }
    Ok(())
}

pub(crate) fn controller(args: &[String]) -> Result<u8, Failure> {
    let o = parse(args)?;
    let fail = |e: String| (USAGE_ERROR, format!("controller: {e}"));
    let config_path = o
        .config
        .clone()
        .or_else(|| {
            env_var("BICRAFT_CONTROLLER_CONFIG")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        })
        .ok_or_else(|| usage("controller needs --config FILE (or BICRAFT_CONTROLLER_CONFIG)"))?;
    let mut cfg = Config::from_file(&config_path).map_err(fail)?;
    if let Some(ns) = &o.namespace {
        cfg.namespace.clone_from(ns);
    }
    let kube: HttpKube = match &o.kube_api {
        Some(url) => HttpKube::with_url(url, &cfg.crd_group, &cfg.namespace),
        None => HttpKube::in_cluster(&cfg.crd_group, &cfg.namespace),
    }
    .map_err(fail)?;
    // a call given up in time never outlives the lease it was made under
    let kube = if o.lease.is_some() {
        kube.with_timeout(leader::CALL)
    } else {
        kube
    };
    cfg.namespace = kube.namespace().to_string();
    cfg.check().map_err(fail)?;

    let admin_subjects = admins(&o, &env_var);
    let mut admin_grants = Vec::new();
    for s in &admin_subjects {
        admin_grants.push(Grant::parse_text(&format!("{s}=*")).map_err(|e| fail(format!("--admin: {e}")))?);
    }
    let mut auth_cfg = auth_config(&o.auth, &env_var).map_err(fail)?.ok_or_else(|| {
        usage(
            "controller: configure authentication (--api-tokens, --oidc-issuer, --trusted-proxy or \
                 --auth-config; docs/server/auth.md)",
        )
    })?;
    auth_cfg.acl.grants.extend(admin_grants.iter().cloned());
    let auth = Arc::new(Authenticator::new(auth_cfg).map_err(fail)?);
    let hosts = match host_policy(&o.auth, &env_var, auth.public_url()) {
        HostPolicy::Loopback => Vec::new(),
        HostPolicy::Names(n) => n,
    };
    let listen_text = o.listen.as_deref().unwrap_or(DEFAULT_LISTEN);
    let listen: SocketAddr = listen_text
        .parse()
        .map_err(|_| usage(format!("--listen needs IP:PORT, not `{listen_text}`")))?;
    if !listen.ip().is_loopback() && hosts.is_empty() {
        return Err(usage(
            "controller: a non-loopback --listen needs --public-url or --allow-host (the Host names answered)",
        ));
    }
    if o.lease.is_some() {
        lease_check(&cfg).map_err(fail)?;
    }
    let trusted = trusted_cidrs(&cfg, std::env::var("POD_IP").ok()).map_err(fail)?;
    if admin_subjects.is_empty() {
        errln!(
            "bicraft controller: warning: no --admin: nobody can create or delete workspaces through the API \
             (BicraftWorkspace resources still can be, with kubectl)"
        );
    }

    let namespace = cfg.namespace.clone();
    let port = cfg.port;
    let allowed_origins = cfg.pod.allowed_origins.clone();
    let kube: Arc<dyn Kube> = Arc::new(kube);
    let grace = Duration::from_secs(o.grace_secs.unwrap_or(DEFAULT_GRACE_SECS));
    let leader = match &o.lease {
        Some(name) => {
            let me = lease_identity(&env_var).map_err(fail)?;
            Some(Leader::new(
                Arc::clone(&kube),
                &namespace,
                name,
                &me,
                Arc::new(Instant::now),
            ))
        }
        None => None,
    };
    let ctl = match &leader {
        Some(l) => Controller::elected(
            cfg,
            kube,
            trusted.clone(),
            Arc::clone(l),
            grace.saturating_add(leader::LEASE),
        ),
        None => Controller::new(cfg, kube, trusted.clone()),
    };
    let ns = namespace.clone();
    let upstream: Upstream = Arc::new(move |ws: &str| format!("bws-{ws}.{ns}.svc:{port}"));
    let mut gw_cfg = GatewayConfig::new(Arc::clone(&auth), Acl { grants: admin_grants }, upstream);
    gw_cfg.read_upstream = Arc::new(move |ws: &str| {
        format!("{}.{namespace}.svc:{port}", read_name(ws))
            .to_socket_addrs()
            .map(Iterator::collect)
            .unwrap_or_default()
    });
    gw_cfg.hosts = hosts;
    gw_cfg.allowed_origins = allowed_origins;
    if let Some(n) = o.max_connections {
        gw_cfg.max_connections = n;
    }
    if let Some(n) = o.max_connections_per_address {
        gw_cfg.max_per_ip = Some(n);
    }
    gw_cfg.metrics_listen = o.metrics_listen;
    gw_cfg.sign_outs = o.sign_outs.as_deref().map(|name| SignOuts::new(ctl.kube(), name));

    let stop = Arc::new(AtomicBool::new(false));
    let interval = Duration::from_secs(o.interval_secs.unwrap_or(DEFAULT_INTERVAL_SECS));
    let loop_ctl = Arc::clone(&ctl);
    let loop_stop = Arc::clone(&stop);
    let reconciler = std::thread::Builder::new()
        .name("bicraft-reconcile".into())
        .spawn(move || loop_ctl.run(interval, &loop_stop))
        .map_err(|e| fail(format!("reconciler thread: {e}")))?;
    let gateway =
        Gateway::start(listen, Arc::clone(&ctl), gw_cfg).map_err(|e| fail(format!("{listen}: {e}")))?;
    errln!(
        "bicraft {}: workspace controller for namespace {} (resources {}/{}), gateway on {} ({}; admins: {}; \
         workspace pods trust identity headers from {})",
        env!("CARGO_PKG_VERSION"),
        ctl.cfg.namespace,
        ctl.cfg.crd_group,
        bicraft_controller::config::VERSION,
        gateway.addr(),
        auth.summary(),
        admin_subjects.len(),
        trusted.join(", ")
    );

    if let Some(m) = gateway.metrics_addr() {
        errln!(
            "bicraft controller: metrics at http://{m}/metrics (Prometheus text format; no authentication on that \
             port, and no name in the figures)"
        );
    }

    let signal = ShutdownSignal::new();
    let handler_signal = Arc::clone(&signal);
    if let Err(e) = ctrlc::set_handler(move || {
        if handler_signal.is_raised() {
            std::process::exit(130);
        }
        handler_signal.raise();
    }) {
        errln!("bicraft controller: warning: no signal handler ({e})");
    }
    let replaced = Arc::new(AtomicBool::new(false));
    let elector = match &leader {
        Some(l) => {
            errln!(
                "bicraft controller: one of several: {} for the lease {}",
                l.identity(),
                o.lease.as_deref().unwrap_or_default()
            );
            let (l, ctl, stop) = (Arc::clone(l), Arc::clone(&ctl), Arc::clone(&stop));
            let (signal, replaced) = (Arc::clone(&signal), Arc::clone(&replaced));
            let t = std::thread::Builder::new()
                .name("bicraft-lease".into())
                .spawn(move || {
                    l.run(&stop, &|step| match step {
                        Step::Leading => {
                            errln!("bicraft controller: leading");
                            ctl.kick();
                        }
                        Step::Standby => errln!("bicraft controller: standing by: another one leads"),
                        Step::Cut(e) => errln!("bicraft controller: the lease cannot be renewed: {e}"),
                        Step::Deposed => {
                            errln!("bicraft controller: another one leads now: stopping");
                            replaced.store(true, Ordering::SeqCst);
                            signal.raise();
                        }
                    });
                })
                .map_err(|e| fail(format!("lease thread: {e}")))?;
            Some(t)
        }
        None => None,
    };
    signal.wait();
    errln!(
        "bicraft controller: shutting down: no new connections, {} s for the open ones",
        grace.as_secs()
    );
    stop.store(true, Ordering::SeqCst);
    ctl.kick();
    // the lease first: the one standing by serves new requests while the open ones end here
    if let (Some(l), Some(t)) = (&leader, elector) {
        let _ = t.join();
        if l.release() {
            errln!("bicraft controller: lease given back");
        }
    }
    let clean = gateway.stop(grace);
    let _ = reconciler.join();
    errln!(
        "bicraft controller: stopped ({})",
        if replaced.load(Ordering::SeqCst) {
            "replaced by another controller: exit 4"
        } else if clean {
            "exit 0"
        } else {
            "connections cut: exit 3"
        }
    );
    Ok(if replaced.load(Ordering::SeqCst) {
        REPLACED
    } else if clean {
        OK
    } else {
        SHUTDOWN_LOST
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const CONFIG: &str = r#"{"image": "i", "namespace": "bi", "defaultClass": "s", "classes": {"s": {"memoryLimitMiB": 448,
        "cpu": 1, "spillSize": "1Gi", "volumeSize": "1Gi", "maxVolumeSize": "1Gi"}}}"#;

    /// One HTTP request over a socket: the status and the body.
    fn http(addr: SocketAddr, method: &str, path: &str, headers: &str, body: &str) -> (u16, String) {
        use std::io::{Read, Write};
        let mut s = std::net::TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        write!(
            s,
            "{method} {path} HTTP/1.1\r\n{headers}Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        let status = out.get(9..12).and_then(|c| c.parse().ok()).unwrap_or(0);
        (
            status,
            out.split_once("\r\n\r\n")
                .map(|(_, b)| b.to_string())
                .unwrap_or_default(),
        )
    }

    /// A tool call on workspace `sales` with the credentials or identity of `who`.
    fn tool(addr: SocketAddr, who: &str, name: &str, arguments: &Value) -> (u16, String) {
        let v = bicraft_mcp::http::HTTP_PROTOCOL_VERSION;
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": name, "arguments": arguments, "_meta": {
                "io.modelcontextprotocol/protocolVersion": v,
                "io.modelcontextprotocol/clientCapabilities": {}}}});
        let headers = format!(
            "{who}Content-Type: application/json\r\nAccept: application/json\r\nMCP-Protocol-Version: {v}\r\n\
             Mcp-Method: tools/call\r\nMcp-Name: {name}\r\n"
        );
        http(addr, "POST", "/w/sales/mcp", &headers, &body.to_string())
    }

    /// The total of the model's rows `who` sees.
    fn total(addr: SocketAddr, who: &str) -> f64 {
        let query = json!({"query": "EVALUATE ROW(\"v\", [Total])"});
        let (s, b) = tool(addr, who, "evaluate_dax_query", &query);
        assert_eq!(s, 200, "{b}");
        let v: Value = serde_json::from_str(&b).unwrap();
        v["result"]["structuredContent"]["results"][0]["rows"][0]["[v]"]
            .as_f64()
            .unwrap_or_else(|| panic!("{b}"))
    }

    /// The gateway in front of real workspace servers, each started with the arguments and
    /// variables the controller gives its pod: a group's readers see their part of the model, as on
    /// `bicraft-cli serve`; a server that ignores the scope variable (an older image) gets none of
    /// them, and opens nothing to one that reaches it anyway.
    #[test]
    fn readers_behind_the_gateway_see_their_model_roles() {
        use bicraft_auth::tokens;
        use bicraft_controller::{FakeKube, Resource, config, render, spec};
        let dir = crate::tempdir::TempDir::new("ctl-roles");
        std::fs::create_dir_all(dir.join("sales")).unwrap();
        let cfg = Config::from_json(CONFIG).unwrap();
        let object = json!({"metadata": {"name": "sales"}, "spec": {"grants": ["token:ed"], "readers": ["token:all"]}});
        let trusted = ["127.0.0.1/32".to_string()];
        let pod = |reads_scope: bool| {
            let w = spec::resolve(&cfg, "sales", "u", 1, &spec::WorkspaceSpec::default()).unwrap();
            let d = render::deployment(&cfg, &w, 1, &trusted);
            let c = &d["spec"]["template"]["spec"]["containers"][0];
            let list: Vec<String> = c["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| a.as_str().unwrap().to_string())
                .collect();
            let envs = c["env"].clone();
            let env = move |k: &str| -> Option<String> {
                let e = envs.as_array()?.iter().find(|e| e["name"] == k)?;
                (reads_scope || k != "BICRAFT_GATEWAY_SCOPE_HEADER")
                    .then(|| e["value"].as_str().map(str::to_string))?
            };
            let o = super::super::serve_cmd::parse(&list).unwrap();
            let auth = Authenticator::new(auth_config(&o.auth, &env).unwrap().unwrap()).unwrap();
            let http = bicraft_mcp::HttpConfig {
                hosts: host_policy(&o.auth, &env, None),
                auth: Some(Arc::new(auth)),
                ..bicraft_mcp::HttpConfig::default()
            };
            bicraft_mcp::HttpServer::start("127.0.0.1:0".parse().unwrap(), dir.to_path_buf(), http).unwrap()
        };
        let (new, old) = (pod(true), pod(false));
        let current = Arc::new(std::sync::Mutex::new(new.addr()));

        let mut auth = bicraft_auth::AuthConfig::default();
        let mut bearer = std::collections::BTreeMap::new();
        for (name, group) in [
            ("ed", "bi"),
            ("all", "x"),
            ("w", "west"),
            ("e", "east"),
            ("m", "me"),
            ("t", "t7"),
        ] {
            let t = tokens::generate().unwrap();
            let entry = tokens::entry_json(name, &tokens::hash_token(&t).unwrap(), &[], &[group.to_string()]);
            auth.add_tokens(tokens::parse(&json!([entry])).unwrap()).unwrap();
            bearer.insert(name, format!("Host: localhost\r\nAuthorization: Bearer {t}\r\n"));
        }
        for g in [
            "group:west=sales:West",
            "group:east=*:East",
            "group:me=sales:Mine",
        ] {
            auth.acl
                .grants
                .push(Grant::parse_text_as(g, bicraft_auth::Access::Reader).unwrap());
        }
        auth.acl.grants.push(
            Grant::parse_json(
                &json!({"subject": "group:t7", "workspaces": ["sales"], "access": "reader",
                                      "model_roles": ["Tenant"], "custom_data": "East"}),
            )
            .unwrap(),
        );
        let kube = Arc::new(FakeKube::new());
        kube.create(Resource::Workspace, &object).unwrap();
        let ctl = Controller::new(cfg.clone(), kube, trusted.to_vec());
        ctl.reconcile_all(std::time::Instant::now(), 0).unwrap();
        let at = Arc::clone(&current);
        let upstream: Upstream = Arc::new(move |_: &str| at.lock().unwrap().to_string());
        let gw = Gateway::start(
            "127.0.0.1:0".parse().unwrap(),
            ctl,
            GatewayConfig::new(
                Arc::new(Authenticator::new(auth).unwrap()),
                Acl::default(),
                upstream,
            ),
        )
        .unwrap();
        let a = gw.addr();

        let rows = r##"#table({"Region", "Amount", "Who"}, {{"East", 100, "m"}, {"East", 50, "x"}, {"West", 12, "m"}})"##;
        let mut steps = vec![
            ("model.new", json!({"name": "Sales"})),
            (
                "table.add",
                json!({"name": "Sales", "partition": {"source_type": "m", "expression": rows}}),
            ),
            (
                "column.add",
                json!({"table": "Sales", "name": "Region", "data_type": "string"}),
            ),
            (
                "column.add",
                json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
            ),
            (
                "column.add",
                json!({"table": "Sales", "name": "Who", "data_type": "string"}),
            ),
            (
                "measure.add",
                json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
            ),
        ];
        for (role, filter) in [
            ("West", "[Region] = \"West\""),
            ("East", "[Region] = \"East\""),
            ("Mine", "[Who] = USERPRINCIPALNAME()"),
            ("Tenant", "[Region] = CUSTOMDATA()"),
        ] {
            steps.push(("role.add", json!({"name": role})));
            steps.push((
                "role.set_filter",
                json!({"role": role, "table": "Sales", "filter_expression": filter}),
            ));
        }
        steps.push(("file.save_as", json!({"path": "sales.pbip"})));
        for (command, params) in steps {
            let run = json!({"command": command, "params": params});
            let (s, b) = tool(a, &bearer["ed"], "run_command", &run);
            assert!(s == 200 && b.contains("\"isError\":false"), "{command}: {b}");
        }

        // `m` is the token's name, as on `bicraft-cli serve`, not the gateway's label for it
        let seen = |who: &str| total(a, &bearer[who]);
        let expected = [
            ("ed", 162.0),
            ("all", 162.0),
            ("w", 12.0),
            ("e", 150.0),
            ("m", 112.0),
            ("t", 150.0),
        ];
        for (who, sum) in expected {
            assert_eq!(seen(who), sum, "{who}");
        }
        assert_eq!(http(a, "GET", "/w/sales/files/", &bearer["w"], "").0, 403);

        // the pod is an older version's: readers without roles as before, the others not at all
        *current.lock().unwrap() = old.addr();
        let query = json!({"query": "EVALUATE ROW(\"v\", [Total])"});
        for who in ["w", "e", "m", "t"] {
            let (s, b) = tool(a, &bearer[who], "evaluate_dax_query", &query);
            assert_eq!(s, 503, "{b}");
            assert!(b.contains("model roles"), "{b}");
        }
        assert_eq!(http(a, "GET", "/w/sales/files/", &bearer["all"], "").0, 200);
        // the headers the gateway sends for `w`, had the pod changed after it was asked
        let scope = bicraft_auth::GatewayScope {
            workspace: "sales".into(),
            roles: vec!["West".into()],
            user: "w".into(),
            custom_data: None,
        };
        let sent = format!(
            "Host: {}\r\n{}: token:w\r\n{}: west\r\n{}: {}\r\n",
            render::upstream_host(&cfg, "sales"),
            config::USER_HEADER,
            config::GROUPS_HEADER,
            config::SCOPE_HEADER,
            scope.encode().unwrap(),
        );
        assert_eq!(total(new.addr(), &sent), 12.0);
        assert_eq!(tool(old.addr(), &sent, "evaluate_dax_query", &query).0, 404);
        assert_eq!(http(old.addr(), "GET", "/w/sales/files/", &sent, "").0, 404);
        *current.lock().unwrap() = new.addr();
        assert_eq!(seen("w"), 12.0);

        drop((gw, new, old));
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn flags() {
        let o = parse(&args(&[
            "--config",
            "c.json",
            "--listen",
            "0.0.0.0:7878",
            "--admin",
            "token:admin",
            "--api-tokens",
            "t.json",
            "--interval",
            "2",
        ]))
        .unwrap();
        assert_eq!(o.config, Some(PathBuf::from("c.json")));
        assert_eq!(o.admins, ["token:admin"]);
        assert_eq!(o.auth.api_tokens, Some(PathBuf::from("t.json")));
        assert_eq!(o.interval_secs, Some(2));
        assert!(parse(&args(&["--interval", "0"])).is_err());
        assert_eq!(o.lease, None);
        let l = parse(&args(&["--lease", "bi-ctl"])).unwrap();
        assert_eq!(l.lease.as_deref(), Some("bi-ctl"));
        assert!(parse(&args(&["--lease", "Not a name"])).is_err());
        let l = parse(&args(&[
            "--sign-outs",
            "bi-ended",
            "--max-connections-per-address",
            "400",
        ]))
        .unwrap();
        assert_eq!(l.sign_outs.as_deref(), Some("bi-ended"));
        assert_eq!(
            (l.max_connections, l.max_connections_per_address),
            (None, Some(400))
        );
        assert!(parse(&args(&["--metrics-listen", "9090"])).is_err());
        let m = parse(&args(&["--metrics-listen", "0.0.0.0:9090"])).unwrap();
        assert_eq!(m.metrics_listen.map(|a| a.port()), Some(9090));
        assert!(
            parse(&args(&["--sign-outs", "a/b"])).is_err()
                && parse(&args(&["--max-connections", "0"])).is_err()
        );
        assert!(parse(&args(&["--bogus"])).is_err());
        assert!(parse(&args(&["--admin"])).is_err());
        let env = |k: &str| (k == "BICRAFT_CONTROLLER_ADMINS").then(|| "group:ops; token:ci".to_string());
        assert_eq!(admins(&o, &env), ["group:ops", "token:ci", "token:admin"]);
    }

    #[test]
    fn trusted_addresses() {
        let cfg = Config::from_json(
            r#"{"image": "i", "defaultClass": "s", "classes": {"s": {"memoryLimitMiB": 448, "cpu": 1,
               "spillSize": "1Gi", "volumeSize": "1Gi", "maxVolumeSize": "1Gi"}}}"#,
        )
        .unwrap();
        assert_eq!(
            trusted_cidrs(&cfg, Some("10.244.0.7".into())).unwrap(),
            ["10.244.0.7/32"]
        );
        assert_eq!(
            trusted_cidrs(&cfg, Some("fd00::7".into())).unwrap(),
            ["fd00::7/128"]
        );
        assert!(trusted_cidrs(&cfg, None).is_err());
        let mut c2 = cfg.clone();
        c2.gateway_trusted_cidrs = vec!["10.0.0.0/8".into()];
        assert_eq!(trusted_cidrs(&c2, None).unwrap(), ["10.0.0.0/8"]);
        // among several, a pod's own address would change at each take-over
        assert!(lease_check(&cfg).unwrap_err().contains("gatewayTrustedCidrs"));
        assert!(lease_check(&c2).is_ok());
    }

    /// The arguments the controller gives a read replica start a read-only server, with every pod
    /// option on.
    #[test]
    fn serve_takes_a_read_replicas_arguments() {
        use bicraft_controller::{config::SecretKey, render, spec};
        let mut cfg = Config::from_json(CONFIG).unwrap();
        cfg.pod.allow_autosave = true;
        cfg.metrics = Some(bicraft_controller::config::PodMetrics {
            port: 9090,
            pod_annotations: true,
            scrape_from: Vec::new(),
        });
        cfg.pod.viewer_logins = true;
        cfg.pod.viewer_control = Some(SecretKey {
            name: "ctl".into(),
            key: "token".into(),
        });
        cfg.pod.embed_origins = vec!["https://portal.example.com".into()];
        cfg.pod.view_idle_seconds = 600;
        let w = spec::resolve(&cfg, "sales", "u", 1, &spec::WorkspaceSpec::default()).unwrap();
        let serve = |d: Value| {
            let list: Vec<String> =
                serde_json::from_value(d["spec"]["template"]["spec"]["containers"][0]["args"].clone())
                    .unwrap();
            super::super::serve_cmd::parse(&list).unwrap()
        };
        assert!(serve(render::read_deployment(&cfg, &w, 1, &[])).read_only);
        let main = serve(render::deployment(&cfg, &w, 1, &[]));
        assert!(!main.read_only);
        assert_eq!(main.viewer_logins_dir, Some(PathBuf::from(render::LOGINS_DIR)));
    }
}
