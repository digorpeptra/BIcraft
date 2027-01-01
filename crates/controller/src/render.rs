//! The objects the controller owns for one workspace, as server-side apply bodies: a
//! `Deployment` (one replica when awake, none when idle), a `Service`, a `NetworkPolicy` and a
//! `PersistentVolumeClaim`. The pod is the stage-1 chart's (`deploy/helm/bicraft`): same
//! security context, probes, sizing rules; `cargo xtask deploy check` keeps the two in step.

use serde_json::{Map, Value, json};

use crate::config::{
    AccessMode, Config, EDITOR_GROUP, EMAIL_HEADER, GROUPS_HEADER, KIND, MANAGER, OWNER_GROUP, READER_GROUP,
    Reclaim, SCOPE_HEADER, USER_HEADER, VERSION, pod_memory_mib,
};
use crate::spec::{Workspace, claim_name, object_name, read_name, recovery_claim_name};

/// Where `bicraft-cli serve` keeps its workspaces in the pod.
pub const ROOT: &str = "/srv/bicraft";
/// Where the recovery journals' volume is mounted (`--recovery-dir`; the server writes
/// `<dir>/<workspace>/`): outside [`ROOT`], so no file listing or download reaches them.
pub const RECOVERY_DIR: &str = "/var/lib/bicraft/recovery";
/// Where the embed tokens' secret is mounted (`<dir>/secret`, docs/dev/embedding.md), as in the
/// `bicraft` chart.
pub const EMBED_DIR: &str = "/etc/bicraft/embed";
/// Where the organization's authorities are mounted (`<dir>/ca.pem`), as in the `bicraft` chart.
pub const NETWORK_CA_DIR: &str = "/etc/bicraft/network-ca";

/// Where `pod.viewerLogins` keeps the viewer's logins: in the recovery volume, under a name no
/// workspace id can have.
pub const LOGINS_DIR: &str = "/var/lib/bicraft/recovery/.viewer-logins";

/// Which pods of a workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// The one that writes.
    Main,
    /// The read replicas (`spec.readReplicas`): `--read-only`, the volume mounted read-only.
    Read,
}

impl Part {
    /// The name of its Deployment, Service and NetworkPolicy.
    fn name(self, ws: &str) -> String {
        match self {
            Part::Main => object_name(ws),
            Part::Read => read_name(ws),
        }
    }
}

/// The labels of every object of workspace `ws`.
fn labels(cfg: &Config, ws: &str, part: Part) -> Value {
    json!({
        "app.kubernetes.io/name": "bicraft",
        "app.kubernetes.io/instance": part.name(ws),
        "app.kubernetes.io/component": "workspace",
        "app.kubernetes.io/managed-by": MANAGER,
        workspace_label(cfg): ws,
    })
}

/// The label naming the workspace (`<group>/workspace`).
pub fn workspace_label(cfg: &Config) -> String {
    format!("{}/workspace", cfg.crd_group)
}

/// The selector of the managed objects (all workspaces).
pub fn managed_selector() -> String {
    format!("app.kubernetes.io/managed-by={MANAGER}")
}

fn selector_labels(ws: &str, part: Part) -> Value {
    json!({
        "app.kubernetes.io/name": "bicraft",
        "app.kubernetes.io/instance": part.name(ws),
    })
}

fn owner(cfg: &Config, w: &Workspace) -> Value {
    // No blockOwnerDeletion: setting it needs rights on the owner's finalizers, which the
    // controller does not have (least privilege); the garbage collector deletes children anyway.
    json!([{
        "apiVersion": format!("{}/{VERSION}", cfg.crd_group),
        "kind": KIND,
        "name": w.name,
        "uid": w.uid,
        "controller": true,
    }])
}

fn metadata(cfg: &Config, w: &Workspace, part: Part, name: String, owned: bool) -> Value {
    let mut m = json!({
        "name": name,
        "namespace": cfg.namespace,
        "labels": labels(cfg, &w.name, part),
    });
    if owned && let Some(o) = m.as_object_mut() {
        o.insert("ownerReferences".into(), owner(cfg, w));
    }
    m
}

/// The `Host` names a workspace pod answers: its Service's names (the gateway rewrites `Host`).
pub fn service_hosts(cfg: &Config, ws: &str) -> Vec<String> {
    let svc = object_name(ws);
    let ns = &cfg.namespace;
    let mut out = Vec::new();
    for n in [
        svc.clone(),
        format!("{svc}.{ns}"),
        format!("{svc}.{ns}.svc"),
        format!("{svc}.{ns}.svc.cluster.local"),
    ] {
        out.push(format!("{n}:{}", cfg.port));
        out.push(n);
    }
    out
}

/// The `Host` the gateway sends upstream.
pub fn upstream_host(cfg: &Config, ws: &str) -> String {
    format!("{}.{}.svc:{}", object_name(ws), cfg.namespace, cfg.port)
}

fn env(name: &str, value: impl Into<String>) -> Value {
    json!({"name": name, "value": value.into()})
}

/// The Deployment of the workspace's own pod, with `replicas` 0 or 1. `trusted` are the addresses
/// the pod accepts the gateway's identity headers from.
pub fn deployment(cfg: &Config, w: &Workspace, replicas: u8, trusted: &[String]) -> Value {
    workload(cfg, w, Part::Main, u32::from(replicas), trusted)
}

/// The Deployment of the workspace's read replicas.
pub fn read_deployment(cfg: &Config, w: &Workspace, replicas: u32, trusted: &[String]) -> Value {
    workload(cfg, w, Part::Read, replicas, trusted)
}

fn workload(cfg: &Config, w: &Workspace, part: Part, replicas: u32, trusted: &[String]) -> Value {
    // a read replica has nothing to journal, saves nothing, takes no control channel and issues or
    // revokes no embed token
    let main = part == Part::Main;
    let recovery = main && cfg.recovery.enabled;
    let c = &w.class;
    let pod_mem = if c.memory_limit_mib > 0 {
        pod_memory_mib(c.memory_limit_mib)
    } else {
        0
    };
    let p = &cfg.pod;
    let mut args: Vec<String> = vec![
        "--root".into(),
        ROOT.into(),
        "--listen".into(),
        format!("0.0.0.0:{}", cfg.port),
        "--shutdown-grace".into(),
        p.shutdown_grace_seconds.to_string(),
        "--max-upload-bytes".into(),
        p.max_upload_bytes.clone(),
        // One JSON line per request, without model data or user ids (docs/dev/web-deployment.md, "Logs and metrics").
        "--log-format".into(),
        "json".into(),
        "--proxy-user-header".into(),
        USER_HEADER.into(),
        "--proxy-email-header".into(),
        EMAIL_HEADER.into(),
        "--proxy-groups-header".into(),
        GROUPS_HEADER.into(),
    ];
    // the public origin browsers send (the viewer's CSRF check; the gateway rewrites `Host`)
    if !cfg.public_url.is_empty() && !p.allowed_origins.contains(&cfg.public_url) {
        args.push("--allow-origin".into());
        args.push(cfg.public_url.trim_end_matches('/').to_string());
    }
    for o in &p.allowed_origins {
        args.push("--allow-origin".into());
        args.push(o.clone());
    }
    // document views (browser tabs on their own file): the server's defaults unless set
    for (flag, n) in [
        ("--max-views-per-user", u64::from(p.max_views_per_user)),
        ("--max-views", u64::from(p.max_views)),
        ("--view-idle", p.view_idle_seconds),
    ] {
        if n > 0 {
            args.push(flag.into());
            args.push(n.to_string());
        }
    }
    if !main {
        args.push("--read-only".into());
    }
    if recovery {
        args.push("--recovery-dir".into());
        args.push(RECOVERY_DIR.into());
        if p.viewer_logins {
            args.push("--viewer-logins-dir".into());
            args.push(LOGINS_DIR.into());
        }
    }
    if let Some(q) = w.quota.filter(|_| main) {
        args.push("--workspace-quota".into());
        args.push(q.to_string());
    }
    if main && p.allow_autosave {
        args.push("--allow-autosave".into());
    }
    if main && p.viewer_control.is_some() {
        // agents reach it through the gateway, which forwards X-Bicraft-Control and the
        // /w/<id>/view/api/control routes as they are
        args.push("--viewer-control".into());
    }
    if !p.local_offset.is_empty() {
        args.push("--local-offset".into());
        args.push(p.local_offset.clone());
    }
    if !p.language.is_empty() {
        args.push("--lang".into());
        args.push(p.language.clone());
    }
    // embedding (docs/dev/embedding.md): the origins that may frame the embed page
    for o in &p.embed_origins {
        args.push("--embed-origin".into());
        args.push(o.clone());
    }
    // the pod's figures, on a port of their own that the gateway and the Service never route to
    if let Some(m) = &cfg.metrics {
        args.push("--metrics-listen".into());
        args.push(format!("0.0.0.0:{}", m.port));
    }
    args.extend(p.extra_args.iter().cloned());
    let network = w.egress.iter().any(|(_, e)| e.allow_network);
    let mut envs = vec![env("TMPDIR", "/tmp"), env("BICRAFT_SPILL_DIR", "/tmp")];
    if c.memory_limit_mib > 0 {
        envs.push(env("BICRAFT_MEMORY_LIMIT", format!("{}M", c.memory_limit_mib)));
    }
    if c.memory_budget_mib > 0 {
        envs.push(env("BICRAFT_MEMORY_BUDGET", format!("{}M", c.memory_budget_mib)));
    }
    envs.push(env("BICRAFT_SCAN_THREADS", c.cpu.to_string()));
    envs.push(env("BICRAFT_AGG_THREADS", (c.cpu / 4).max(1).to_string()));
    envs.push(env(
        "BICRAFT_AGGREGATIONS",
        if c.aggregations { "1" } else { "0" },
    ));
    envs.push(env("BICRAFT_SERVER_NETWORK", if network { "1" } else { "0" }));
    envs.push(env(
        "BICRAFT_ALLOWED_HOSTS",
        service_hosts(cfg, &w.name).join(","),
    ));
    envs.push(env("BICRAFT_TRUSTED_PROXIES", trusted.join(",")));
    // The gateway has already checked the workspace's grants and says which access it granted in
    // a group; only it can reach the pod (NetworkPolicy) and only its address may send the identity
    // headers. Readers get the read-only command set (docs/dev/auth.md "Roles").
    if main {
        envs.push(env(
            "BICRAFT_AUTH_GRANTS",
            format!("group:{EDITOR_GROUP}={}", w.name),
        ));
    }
    envs.push(env(
        "BICRAFT_AUTH_READER_GRANTS",
        format!("group:{READER_GROUP}={}", w.name),
    ));
    // Every reader comes with its model roles, or with the word that it has none. A variable, not
    // a flag: an older image ignores it (and is then sent no reader held by roles) instead of
    // failing to start.
    envs.push(env("BICRAFT_GATEWAY_SCOPE_HEADER", SCOPE_HEADER));
    if main && p.embed_secret.is_some() {
        // owners issue and revoke embed tokens: the gateway then names them in a group of their own
        envs.push(env(
            "BICRAFT_AUTH_OWNER_GRANTS",
            format!("group:{OWNER_GROUP}={}", w.name),
        ));
        // the signing secret, as a file (never in the environment)
        envs.push(env("BICRAFT_EMBED_SECRET_FILE", format!("{EMBED_DIR}/secret")));
    }
    if let Some(s) = w.egress.iter().find_map(|(_, e)| e.databricks_secret.as_ref()) {
        envs.push(json!({
            "name": "BICRAFT_DATABRICKS_TOKEN",
            "valueFrom": {"secretKeyRef": {"name": s.name, "key": s.key}},
        }));
    }
    if let Some(s) = p.viewer_control.as_ref().filter(|_| main) {
        envs.push(json!({
            "name": "BICRAFT_VIEWER_CONTROL_TOKEN",
            "valueFrom": {"secretKeyRef": {"name": s.name, "key": s.key}},
        }));
    }
    if p.network_ca.is_some() {
        envs.push(env("BICRAFT_CA_FILE", format!("{NETWORK_CA_DIR}/ca.pem")));
    }
    envs.extend(p.extra_env.iter().cloned());

    let mut requests = Map::new();
    let mut limits = Map::new();
    let cpu_request = if c.cpu_request.is_empty() {
        c.cpu.to_string()
    } else {
        c.cpu_request.clone()
    };
    requests.insert("cpu".into(), cpu_request.into());
    limits.insert("cpu".into(), c.cpu.to_string().into());
    if pod_mem > 0 {
        let req = if c.memory_request_mib > 0 {
            c.memory_request_mib
        } else {
            pod_mem
        };
        requests.insert("memory".into(), format!("{req}Mi").into());
        limits.insert("memory".into(), format!("{pod_mem}Mi").into());
    }
    let container_security = json!({
        "runAsNonRoot": true,
        "allowPrivilegeEscalation": false,
        "readOnlyRootFilesystem": true,
        "privileged": false,
        "capabilities": {"drop": ["ALL"]},
        "seccompProfile": {"type": "RuntimeDefault"},
    });
    let mut files = json!({"name": "workspace", "mountPath": format!("{ROOT}/{}", w.name)});
    if !main && let Some(m) = files.as_object_mut() {
        m.insert("readOnly".into(), json!(true));
    }
    let mut mounts = vec![files, json!({"name": "tmp", "mountPath": "/tmp"})];
    let mut volumes = vec![
        json!({"name": "workspace", "persistentVolumeClaim": {"claimName": claim_name(&w.name)}}),
        // Disk-backed (never the Memory medium): spill files must not count against the pod's
        // memory.
        json!({"name": "tmp", "emptyDir": {"sizeLimit": c.spill_size}}),
    ];
    if recovery {
        mounts.push(json!({"name": "recovery", "mountPath": RECOVERY_DIR}));
        volumes.push(json!({"name": "recovery",
                            "persistentVolumeClaim": {"claimName": recovery_claim_name(&w.name)}}));
    }
    if let Some(s) = p.embed_secret.as_ref().filter(|_| main) {
        mounts.push(json!({"name": "embed-secret", "mountPath": EMBED_DIR, "readOnly": true}));
        volumes.push(json!({"name": "embed-secret", "secret": {
            "secretName": s.name, "items": [{"key": s.key, "path": "secret"}],
        }}));
    }
    // the replicas too: their readers' queries go out the same way
    if let Some(a) = &p.network_ca {
        mounts.push(json!({"name": "network-ca", "mountPath": NETWORK_CA_DIR, "readOnly": true}));
        let items = json!([{"key": a.key, "path": "ca.pem"}]);
        volumes.push(if a.secret_name.is_empty() {
            json!({"name": "network-ca", "configMap": {"name": a.config_map_name, "items": items}})
        } else {
            json!({"name": "network-ca", "secret": {"secretName": a.secret_name, "items": items}})
        });
    }
    let mut ports = vec![json!({"name": "http", "containerPort": cfg.port, "protocol": "TCP"})];
    if let Some(m) = &cfg.metrics {
        ports.push(json!({"name": "metrics", "containerPort": m.port, "protocol": "TCP"}));
    }
    let container = json!({
        "name": "bicraft",
        "image": cfg.image,
        "imagePullPolicy": cfg.image_pull_policy,
        "args": args,
        "env": envs,
        "ports": ports,
        "livenessProbe": {
            "httpGet": {"path": "/healthz", "port": "http"},
            "initialDelaySeconds": 5, "periodSeconds": 10, "timeoutSeconds": 5, "failureThreshold": 6,
        },
        "readinessProbe": {
            "httpGet": {"path": "/readyz", "port": "http"},
            "periodSeconds": 2, "timeoutSeconds": 5, "failureThreshold": 2,
        },
        "resources": {"requests": requests, "limits": limits},
        "securityContext": container_security,
        "volumeMounts": mounts,
    });
    let mut pod_spec = json!({
        // BIcraft never talks to the Kubernetes API.
        "automountServiceAccountToken": false,
        // No <SERVICE>_PORT variables: a Service named bicraft would inject BICRAFT_* names.
        "enableServiceLinks": false,
        "terminationGracePeriodSeconds": p.shutdown_grace_seconds.saturating_add(5),
        "securityContext": {
            "runAsNonRoot": true,
            "runAsUser": p.run_as_user,
            "runAsGroup": p.run_as_group,
            "fsGroup": p.fs_group,
            "fsGroupChangePolicy": "OnRootMismatch",
            "seccompProfile": {"type": "RuntimeDefault"},
        },
        "containers": [container],
        "volumes": volumes,
    });
    if let Some(o) = pod_spec.as_object_mut() {
        if w.read_replicas > 0 && w.access_mode == AccessMode::ReadWriteOnce {
            // the volume goes to one node at a time: every pod of the workspace, the first one
            // wherever it can, the others beside it
            o.insert(
                "affinity".into(),
                json!({"podAffinity": {"requiredDuringSchedulingIgnoredDuringExecution": [{
                    "labelSelector": {"matchLabels": {workspace_label(cfg): w.name}},
                    "topologyKey": "kubernetes.io/hostname",
                }]}}),
            );
        }
        if !p.node_selector.is_empty() {
            o.insert("nodeSelector".into(), json!(p.node_selector));
        }
        if !p.tolerations.is_empty() {
            o.insert("tolerations".into(), json!(p.tolerations));
        }
        if !p.priority_class_name.is_empty() {
            o.insert("priorityClassName".into(), json!(p.priority_class_name));
        }
        if !p.image_pull_secrets.is_empty() {
            let secrets: Vec<Value> = p.image_pull_secrets.iter().map(|n| json!({"name": n})).collect();
            o.insert("imagePullSecrets".into(), Value::Array(secrets));
        }
    }
    let mut template_meta = json!({"labels": labels(cfg, &w.name, part)});
    let mut annotations = p.annotations.clone();
    if let Some(m) = cfg.metrics.as_ref().filter(|m| m.pod_annotations) {
        for (key, value) in [
            ("prometheus.io/scrape", "true".to_string()),
            ("prometheus.io/port", m.port.to_string()),
            ("prometheus.io/path", "/metrics".to_string()),
        ] {
            annotations.entry(key.into()).or_insert(value);
        }
    }
    if !annotations.is_empty()
        && let Some(o) = template_meta.as_object_mut()
    {
        o.insert("annotations".into(), json!(annotations));
    }
    json!({
        "apiVersion": "apps/v1",
        "kind": "Deployment",
        "metadata": metadata(cfg, w, part, part.name(&w.name), true),
        "spec": {
            // One session per workspace: never two writing pods on one volume.
            "replicas": replicas,
            "strategy": {"type": if main { "Recreate" } else { "RollingUpdate" }},
            "selector": {"matchLabels": selector_labels(&w.name, part)},
            "template": {"metadata": template_meta, "spec": pod_spec},
        },
    })
}

pub fn service(cfg: &Config, w: &Workspace) -> Value {
    json!({
        "apiVersion": "v1",
        "kind": "Service",
        "metadata": metadata(cfg, w, Part::Main, object_name(&w.name), true),
        "spec": {
            "type": "ClusterIP",
            "selector": selector_labels(&w.name, Part::Main),
            "ports": [{"name": "http", "port": cfg.port, "targetPort": "http", "protocol": "TCP"}],
        },
    })
}

/// The read replicas' Service: headless, its name resolves to the addresses of the ready pods, among
/// which the gateway chooses.
pub fn read_service(cfg: &Config, w: &Workspace) -> Value {
    json!({
        "apiVersion": "v1",
        "kind": "Service",
        "metadata": metadata(cfg, w, Part::Read, read_name(&w.name), true),
        "spec": {
            "type": "ClusterIP",
            "clusterIP": "None",
            "selector": selector_labels(&w.name, Part::Read),
            "ports": [{"name": "http", "port": cfg.port, "targetPort": "http", "protocol": "TCP"}],
        },
    })
}

/// Ingress from the controller's pods only; egress DNS plus the workspace's egress profiles.
pub fn network_policy(cfg: &Config, w: &Workspace, part: Part) -> Value {
    let mut egress = vec![json!({
        "to": [{
            "namespaceSelector": cfg.dns_namespace_selector,
            "podSelector": cfg.dns_pod_selector,
        }],
        "ports": [{"port": 53, "protocol": "UDP"}, {"port": 53, "protocol": "TCP"}],
    })];
    for (_, e) in &w.egress {
        if e.cidrs.is_empty() {
            continue;
        }
        let to: Vec<Value> = e.cidrs.iter().map(|c| json!({"ipBlock": {"cidr": c}})).collect();
        let ports: Vec<Value> = e
            .ports
            .iter()
            .map(|p| json!({"port": p, "protocol": "TCP"}))
            .collect();
        egress.push(json!({"to": to, "ports": ports}));
    }
    let mut ingress = vec![json!({
        "from": [{"podSelector": {"matchLabels": cfg.controller_pod_labels}}],
        "ports": [{"port": "http", "protocol": "TCP"}],
    })];
    if let Some(m) = &cfg.metrics {
        let mut rule = json!({"ports": [{"port": "metrics", "protocol": "TCP"}]});
        // (without anybody named, any pod of the cluster: the chart of one workspace does the same)
        if !m.scrape_from.is_empty()
            && let Some(o) = rule.as_object_mut()
        {
            o.insert("from".into(), json!(m.scrape_from));
        }
        ingress.push(rule);
    }
    json!({
        "apiVersion": "networking.k8s.io/v1",
        "kind": "NetworkPolicy",
        "metadata": metadata(cfg, w, part, part.name(&w.name), true),
        "spec": {
            "podSelector": {"matchLabels": selector_labels(&w.name, part)},
            "policyTypes": ["Ingress", "Egress"],
            "ingress": ingress,
            "egress": egress,
        },
    })
}

/// The volume: owned by the workspace (deleted with it) only with `reclaimPolicy: Delete`.
pub fn claim(cfg: &Config, w: &Workspace) -> Value {
    let mut spec = json!({
        "accessModes": [w.access_mode.as_str()],
        "resources": {"requests": {"storage": w.volume_size}},
    });
    if !w.storage_class.is_empty()
        && let Some(o) = spec.as_object_mut()
    {
        o.insert("storageClassName".into(), json!(w.storage_class));
    }
    json!({
        "apiVersion": "v1",
        "kind": "PersistentVolumeClaim",
        "metadata": metadata(cfg, w, Part::Main, claim_name(&w.name), w.reclaim == Reclaim::Delete),
        "spec": spec,
    })
}

/// The recovery journals' volume (`None` when the configuration turns auto-recovery off): small,
/// on the workspace's storage class unless the configuration names one, kept or deleted with the
/// workspace as its files are.
pub fn recovery_claim(cfg: &Config, w: &Workspace) -> Option<Value> {
    let r = &cfg.recovery;
    if !r.enabled {
        return None;
    }
    let mut spec = json!({
        "accessModes": ["ReadWriteOnce"],
        "resources": {"requests": {"storage": r.volume_size}},
    });
    let class = if r.storage_class.is_empty() {
        &w.storage_class
    } else {
        &r.storage_class
    };
    if !class.is_empty()
        && let Some(o) = spec.as_object_mut()
    {
        o.insert("storageClassName".into(), json!(class));
    }
    Some(json!({
        "apiVersion": "v1",
        "kind": "PersistentVolumeClaim",
        "metadata": metadata(cfg, w, Part::Main, recovery_claim_name(&w.name), w.reclaim == Reclaim::Delete),
        "spec": spec,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::tests::sample;
    use crate::spec::{WorkspaceSpec, resolve};

    fn ws(spec: WorkspaceSpec) -> Workspace {
        resolve(&sample(), "sales", "uid-1", 1, &spec).unwrap()
    }

    fn env_of<'a>(d: &'a Value, name: &str) -> Option<&'a Value> {
        d.pointer("/spec/template/spec/containers/0/env")?
            .as_array()?
            .iter()
            .find(|e| e["name"] == name)
    }

    #[test]
    fn the_pod_keeps_the_stage_1_invariants() {
        let cfg = sample();
        let d = deployment(&cfg, &ws(WorkspaceSpec::default()), 1, &["10.0.0.7/32".into()]);
        let c = &d["spec"]["template"]["spec"]["containers"][0];
        assert_eq!(d["spec"]["replicas"], 1);
        assert_eq!(d["spec"]["strategy"]["type"], "Recreate");
        assert_eq!(c["resources"]["limits"]["memory"], "928Mi");
        assert_eq!(c["securityContext"]["readOnlyRootFilesystem"], true);
        assert_eq!(c["securityContext"]["capabilities"]["drop"][0], "ALL");
        assert_eq!(
            d["spec"]["template"]["spec"]["securityContext"]["runAsUser"],
            65532
        );
        assert_eq!(
            d["spec"]["template"]["spec"]["automountServiceAccountToken"],
            false
        );
        assert_eq!(c["volumeMounts"][0]["mountPath"], "/srv/bicraft/sales");
        assert!(
            d["spec"]["template"]["spec"]["volumes"][1]["emptyDir"]
                .get("medium")
                .is_none()
        );
        assert_eq!(env_of(&d, "BICRAFT_MEMORY_LIMIT").unwrap()["value"], "448M");
        assert_eq!(env_of(&d, "BICRAFT_SCAN_THREADS").unwrap()["value"], "1");
        assert_eq!(
            env_of(&d, "BICRAFT_AUTH_GRANTS").unwrap()["value"],
            "group:bicraft-gateway-editor=sales"
        );
        assert_eq!(
            env_of(&d, "BICRAFT_AUTH_READER_GRANTS").unwrap()["value"],
            "group:bicraft-gateway-reader=sales"
        );
        assert_eq!(
            env_of(&d, "BICRAFT_TRUSTED_PROXIES").unwrap()["value"],
            "10.0.0.7/32"
        );
        assert_eq!(
            env_of(&d, "BICRAFT_GATEWAY_SCOPE_HEADER").unwrap()["value"],
            SCOPE_HEADER
        );
        assert_eq!(env_of(&d, "BICRAFT_SERVER_NETWORK").unwrap()["value"], "0");
        assert!(env_of(&d, "BICRAFT_DATABRICKS_TOKEN").is_none());
        let hosts = env_of(&d, "BICRAFT_ALLOWED_HOSTS").unwrap()["value"]
            .as_str()
            .unwrap();
        assert!(hosts.contains("bws-sales.bi.svc:7878"));
        assert_eq!(d["metadata"]["ownerReferences"][0]["uid"], "uid-1");
        assert_eq!(
            d["metadata"]["ownerReferences"][0]["apiVersion"],
            "bicraft.dev/v1alpha1"
        );
        let args: Vec<&str> = c["args"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(args.windows(2).any(|w| w == ["--proxy-user-header", USER_HEADER]));
        assert!(args.windows(2).any(|w| w == ["--log-format", "json"]));
        assert_eq!(d["spec"]["template"]["spec"]["terminationGracePeriodSeconds"], 35);
    }

    #[test]
    fn the_public_origin_is_an_allowed_origin_of_the_pod() {
        // the viewer's CSRF check compares Origin with it: the gateway rewrites Host
        let mut cfg = sample();
        cfg.public_url = "https://bi.example.com/".into();
        let d = deployment(&cfg, &ws(WorkspaceSpec::default()), 1, &[]);
        let args: Vec<&str> = d["spec"]["template"]["spec"]["containers"][0]["args"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(
            args.windows(2)
                .any(|w| w == ["--allow-origin", "https://bi.example.com"])
        );
    }

    /// The figures have a port of their own, which the Service does not route to and only the scrapers named may
    /// reach; without the setting nothing listens there.
    #[test]
    fn the_figures_of_a_pod_are_on_a_port_of_their_own() {
        let w = ws(WorkspaceSpec::default());
        let mut cfg = sample();
        let without = deployment(&cfg, &w, 1, &[]).to_string();
        assert!(!without.contains("metrics") && !without.contains("prometheus"));
        let from = json!({"namespaceSelector": {"matchLabels": {"name": "monitoring"}}});
        cfg.metrics = Some(crate::config::PodMetrics {
            port: 9090,
            pod_annotations: true,
            scrape_from: vec![from.clone()],
        });
        for (d, part) in [
            (deployment(&cfg, &w, 1, &[]), Part::Main),
            (read_deployment(&cfg, &w, 1, &[]), Part::Read),
        ] {
            let args = d["spec"]["template"]["spec"]["containers"][0]["args"].to_string();
            assert!(args.contains(r#""--metrics-listen","0.0.0.0:9090""#), "{args}");
            let notes = &d["spec"]["template"]["metadata"]["annotations"];
            assert_eq!(notes["prometheus.io/port"], "9090");
            let rules = network_policy(&cfg, &w, part)["spec"]["ingress"].clone();
            let rules = rules.as_array().unwrap();
            let of = |port: &str| {
                let all = rules.iter().filter(|r| r["ports"][0]["port"] == port);
                all.map(|r| r["from"].clone()).collect::<Vec<_>>()
            };
            assert_eq!(of("metrics"), [json!([from])]);
            assert_eq!(of("http").len(), 1);
            assert!(of("http")[0].to_string().contains("bicraft-controller"));
        }
        assert!(!service(&cfg, &w).to_string().contains("metrics"));
    }

    #[test]
    fn egress_profiles_open_the_network() {
        let cfg = sample();
        let w = ws(WorkspaceSpec {
            egress: vec!["databricks".into()],
            size_class: Some("large".into()),
            ..WorkspaceSpec::default()
        });
        let d = deployment(&cfg, &w, 0, &[]);
        assert_eq!(d["spec"]["replicas"], 0);
        assert_eq!(env_of(&d, "BICRAFT_SERVER_NETWORK").unwrap()["value"], "1");
        assert_eq!(
            env_of(&d, "BICRAFT_DATABRICKS_TOKEN").unwrap()["valueFrom"]["secretKeyRef"]["name"],
            "dbx"
        );
        assert_eq!(env_of(&d, "BICRAFT_AGG_THREADS").unwrap()["value"], "2");
        assert_eq!(env_of(&d, "BICRAFT_AGGREGATIONS").unwrap()["value"], "0");
        let np = network_policy(&cfg, &w, Part::Main);
        assert_eq!(
            np["spec"]["egress"][1]["to"][0]["ipBlock"]["cidr"],
            "203.0.113.0/24"
        );
        assert_eq!(
            np["spec"]["ingress"][0]["from"][0]["podSelector"]["matchLabels"]["app.kubernetes.io/name"],
            "bicraft-controller"
        );
    }

    fn args_of(d: &Value) -> Vec<String> {
        d["spec"]["template"]["spec"]["containers"][0]["args"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn the_least_quota_reaches_the_pod_that_writes() {
        let asked = |admin: &str, own: Option<&str>| {
            let mut cfg = sample();
            cfg.pod.workspace_quota = admin.into();
            let mut spec = WorkspaceSpec::default();
            spec.volume.quota = own.map(str::to_string);
            let w = resolve(&cfg, "sales", "u", 1, &spec).unwrap();
            let args = args_of(&deployment(&cfg, &w, 1, &[]));
            let at = args.iter().position(|a| a == "--workspace-quota")?;
            args.get(at + 1).cloned()
        };
        let half = (512u64 << 20).to_string();
        assert_eq!(asked("", None), None);
        assert_eq!(asked("", Some("512Mi")).as_ref(), Some(&half));
        assert_eq!(asked("512Mi", Some("1Gi")).as_ref(), Some(&half));
        assert_eq!(asked("8Gi", Some("512Mi")).as_ref(), Some(&half));
    }

    #[test]
    fn recovery_views_and_the_control_channel_reach_the_pod() {
        // the defaults: journals on a volume of their own, outside the workspace's files; the
        // server's own view caps; no control channel, no autosave, UTC
        let cfg = sample();
        let w = ws(WorkspaceSpec::default());
        let d = deployment(&cfg, &w, 1, &[]);
        let args = args_of(&d);
        assert!(args.windows(2).any(|a| a == ["--recovery-dir", RECOVERY_DIR]));
        assert!(!RECOVERY_DIR.starts_with(ROOT));
        for flag in [
            "--max-views-per-user",
            "--max-views",
            "--view-idle",
            "--viewer-control",
            "--allow-autosave",
            "--local-offset",
            "--lang",
        ] {
            assert!(!args.iter().any(|a| a == flag), "{flag}");
        }
        assert!(env_of(&d, "BICRAFT_VIEWER_CONTROL_TOKEN").is_none());
        let pod = &d["spec"]["template"]["spec"];
        assert_eq!(pod["containers"][0]["volumeMounts"][2]["mountPath"], RECOVERY_DIR);
        assert_eq!(
            pod["volumes"][2]["persistentVolumeClaim"]["claimName"],
            "bws-sales-recovery"
        );
        let rc = recovery_claim(&cfg, &w).unwrap();
        assert_eq!(rc["metadata"]["name"], "bws-sales-recovery");
        assert_eq!(rc["spec"]["resources"]["requests"]["storage"], "1Gi");
        assert!(
            rc["metadata"].get("ownerReferences").is_none(),
            "kept like the files"
        );

        // everything set
        let mut cfg = sample();
        cfg.pod.max_views_per_user = 4;
        cfg.pod.max_views = 16;
        cfg.pod.view_idle_seconds = 600;
        cfg.pod.allow_autosave = true;
        cfg.pod.local_offset = "+02:00".into();
        cfg.pod.language = "fr-FR".into();
        cfg.pod.viewer_control = Some(crate::config::SecretKey {
            name: "ctl".into(),
            key: "token".into(),
        });
        let d = deployment(&cfg, &w, 1, &[]);
        let args = args_of(&d);
        for pair in [
            ["--max-views-per-user", "4"],
            ["--max-views", "16"],
            ["--view-idle", "600"],
            ["--local-offset", "+02:00"],
            ["--lang", "fr-FR"],
        ] {
            assert!(args.windows(2).any(|a| a == pair), "{pair:?}");
        }
        assert!(args.iter().any(|a| a == "--viewer-control"));
        assert!(args.iter().any(|a| a == "--allow-autosave"));
        assert_eq!(
            env_of(&d, "BICRAFT_VIEWER_CONTROL_TOKEN").unwrap()["valueFrom"]["secretKeyRef"],
            json!({"name": "ctl", "key": "token"})
        );

        // off: no claim, no flag, no mount
        cfg.recovery.enabled = false;
        let d = deployment(&cfg, &w, 1, &[]);
        assert!(!args_of(&d).iter().any(|a| a == "--recovery-dir"));
        assert_eq!(
            d["spec"]["template"]["spec"]["volumes"].as_array().unwrap().len(),
            2
        );
        assert!(recovery_claim(&cfg, &w).is_none());
    }

    /// Behind a proxy that opens TLS, a workspace's queries need the organization's authority as much as
    /// the controller's sign-ins do, its read replicas' included.
    #[test]
    fn every_pod_of_a_workspace_has_the_organizations_authorities() {
        let w = ws(WorkspaceSpec {
            read_replicas: Some(1),
            ..WorkspaceSpec::default()
        });
        let pods = |cfg: &Config| [deployment(cfg, &w, 1, &[]), read_deployment(cfg, &w, 1, &[])];
        for d in pods(&sample()) {
            assert!(env_of(&d, "BICRAFT_CA_FILE").is_none());
            assert!(!d.to_string().contains("network-ca"));
        }
        for (kind, name, field) in [
            ("configMap", "configMapName", "name"),
            ("secret", "secretName", "secretName"),
        ] {
            let mut cfg = sample();
            let a = json!({name: "company-ca", "key": "root.crt"});
            cfg.pod.network_ca = Some(serde_json::from_value(a).unwrap());
            for d in pods(&cfg) {
                let file = env_of(&d, "BICRAFT_CA_FILE").unwrap()["value"].to_string();
                let pod = &d["spec"]["template"]["spec"];
                let named = |list: &Value| -> Value {
                    let list = list.as_array().unwrap();
                    list.iter().find(|v| v["name"] == "network-ca").unwrap().clone()
                };
                let mount = named(&pod["containers"][0]["volumeMounts"]);
                let source = named(&pod["volumes"])[kind].clone();
                assert_eq!(source[field], "company-ca");
                assert_eq!(source["items"][0]["key"], "root.crt");
                assert_eq!(
                    file.trim_matches('"'),
                    format!(
                        "{}/{}",
                        mount["mountPath"].as_str().unwrap(),
                        source["items"][0]["path"].as_str().unwrap()
                    )
                );
            }
        }
    }

    #[test]
    fn a_read_replica_can_change_nothing() {
        let mut cfg = sample();
        let key = |name: &str| {
            Some(crate::config::SecretKey {
                name: name.into(),
                key: "k".into(),
            })
        };
        cfg.pod.allow_autosave = true;
        cfg.pod.viewer_logins = true;
        cfg.pod.viewer_control = key("ctl");
        cfg.pod.embed_secret = key("embed");
        let w = ws(WorkspaceSpec {
            read_replicas: Some(3),
            ..WorkspaceSpec::default()
        });
        let main = deployment(&cfg, &w, 1, &[]);
        let read = read_deployment(&cfg, &w, 3, &[]);
        assert_eq!(read["spec"]["replicas"], 3);
        assert!(args_of(&read).contains(&"--read-only".to_string()));
        assert!(!args_of(&main).contains(&"--read-only".to_string()));
        for flag in [
            "--recovery-dir",
            "--viewer-logins-dir",
            "--allow-autosave",
            "--viewer-control",
        ] {
            assert!(args_of(&main).iter().any(|a| a == flag), "{flag}");
            assert!(!args_of(&read).iter().any(|a| a == flag), "{flag}");
        }
        for name in [
            "BICRAFT_AUTH_GRANTS",
            "BICRAFT_AUTH_OWNER_GRANTS",
            "BICRAFT_EMBED_SECRET_FILE",
            "BICRAFT_VIEWER_CONTROL_TOKEN",
        ] {
            assert!(env_of(&main, name).is_some(), "{name}");
            assert!(env_of(&read, name).is_none(), "{name}");
        }
        for name in ["BICRAFT_AUTH_READER_GRANTS", "BICRAFT_GATEWAY_SCOPE_HEADER"] {
            assert_eq!(env_of(&read, name), env_of(&main, name), "{name}");
        }
        // of the workspace's volumes, its files alone, mounted read-only
        let pod = &read["spec"]["template"]["spec"];
        let claims: Vec<&Value> = pod["volumes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.pointer("/persistentVolumeClaim/claimName"))
            .collect();
        assert_eq!(claims, ["bws-sales-data"]);
        assert_eq!(pod["containers"][0]["volumeMounts"][0]["readOnly"], true);
        // neither Service nor Deployment takes the other's pods
        let labels = |d: &Value| d["spec"]["template"]["metadata"]["labels"].clone();
        let takes = |selector: &Value, pod: &Value| {
            let l = labels(pod);
            selector.as_object().unwrap().iter().all(|(k, v)| l[k] == *v)
        };
        for (selector, mine, other) in [
            (&service(&cfg, &w)["spec"]["selector"], &main, &read),
            (&read_service(&cfg, &w)["spec"]["selector"], &read, &main),
            (&main["spec"]["selector"]["matchLabels"], &main, &read),
            (&read["spec"]["selector"]["matchLabels"], &read, &main),
            (
                &network_policy(&cfg, &w, Part::Read)["spec"]["podSelector"]["matchLabels"],
                &read,
                &main,
            ),
        ] {
            assert!(takes(selector, mine) && !takes(selector, other), "{selector}");
        }
        // on one node with a volume of one node, wherever they fit with a shared one, and nothing
        // new for a workspace without replicas
        let near = |d: &Value| {
            let term =
                "/spec/template/spec/affinity/podAffinity/requiredDuringSchedulingIgnoredDuringExecution/0";
            d.pointer(term).cloned()
        };
        for d in [&main, &read] {
            let t = near(d).unwrap();
            assert_eq!(t["topologyKey"], "kubernetes.io/hostname");
            for pod in [&main, &read] {
                assert!(takes(&t["labelSelector"]["matchLabels"], pod));
            }
        }
        let mut spec = WorkspaceSpec {
            read_replicas: Some(3),
            ..WorkspaceSpec::default()
        };
        spec.volume.access_mode = Some(AccessMode::ReadWriteMany);
        let shared = ws(spec);
        assert!(near(&deployment(&cfg, &shared, 1, &[])).is_none());
        assert!(near(&read_deployment(&cfg, &shared, 3, &[])).is_none());
        assert_eq!(
            claim(&cfg, &shared)["spec"]["accessModes"],
            json!(["ReadWriteMany"])
        );
        assert!(near(&deployment(&cfg, &ws(WorkspaceSpec::default()), 1, &[])).is_none());
    }

    #[test]
    fn the_viewers_logins_go_to_the_recovery_volume() {
        let mut cfg = sample();
        let w = ws(WorkspaceSpec::default());
        assert!(
            !args_of(&deployment(&cfg, &w, 1, &[]))
                .iter()
                .any(|a| a == "--viewer-logins-dir")
        );
        cfg.pod.viewer_logins = true;
        cfg.check().unwrap();
        let args = args_of(&deployment(&cfg, &w, 1, &[]));
        assert!(args.windows(2).any(|a| a == ["--viewer-logins-dir", LOGINS_DIR]));
        // on the mounted volume, in no workspace's folder
        let inside = LOGINS_DIR.strip_prefix(&format!("{RECOVERY_DIR}/")).unwrap();
        assert!(!crate::spec::valid_name(inside));
        cfg.recovery.enabled = false;
        assert!(cfg.check().unwrap_err().contains("recovery"));
    }

    #[test]
    fn workspace_pods_take_the_embed_settings() {
        // off by default: no origin, no secret, owners are editors on the pod
        let mut cfg = sample();
        let w = ws(WorkspaceSpec::default());
        let d = deployment(&cfg, &w, 1, &[]);
        assert!(!args_of(&d).iter().any(|a| a == "--embed-origin"));
        assert!(env_of(&d, "BICRAFT_EMBED_SECRET_FILE").is_none());
        assert!(env_of(&d, "BICRAFT_AUTH_OWNER_GRANTS").is_none());
        let pod = &d["spec"]["template"]["spec"];
        assert!(
            !pod["volumes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["name"] == "embed-secret")
        );

        cfg.pod.embed_origins = vec!["https://a.example.com".into(), "https://b.example.com".into()];
        cfg.pod.embed_secret = Some(crate::config::SecretKey {
            name: "bi-embed".into(),
            key: "signing".into(),
        });
        let d = deployment(&cfg, &w, 1, &[]);
        let args = args_of(&d);
        for o in ["https://a.example.com", "https://b.example.com"] {
            assert!(args.windows(2).any(|a| a == ["--embed-origin", o]), "{o}");
        }
        // the secret is a file of a read-only mount, never an environment value
        let file = env_of(&d, "BICRAFT_EMBED_SECRET_FILE").unwrap()["value"]
            .as_str()
            .unwrap()
            .to_string();
        let pod = &d["spec"]["template"]["spec"];
        let mount = pod["containers"][0]["volumeMounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"] == "embed-secret")
            .unwrap();
        assert_eq!(mount["readOnly"], true);
        assert!(file.starts_with(mount["mountPath"].as_str().unwrap()));
        let volume = pod["volumes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["name"] == "embed-secret")
            .unwrap();
        assert_eq!(volume["secret"]["secretName"], "bi-embed");
        assert_eq!(volume["secret"]["items"][0]["key"], "signing");
        assert!(file.ends_with(volume["secret"]["items"][0]["path"].as_str().unwrap()));
        assert!(!d.to_string().contains("secretKeyRef\":{\"key\":\"signing\""));
        // owners reach the pod as owners: they issue and revoke the tokens
        assert_eq!(
            env_of(&d, "BICRAFT_AUTH_OWNER_GRANTS").unwrap()["value"],
            format!("group:{OWNER_GROUP}=sales")
        );
    }

    #[test]
    fn the_claim_is_owned_only_when_deleted_with_the_workspace() {
        let cfg = sample();
        let kept = claim(&cfg, &ws(WorkspaceSpec::default()));
        assert!(kept["metadata"].get("ownerReferences").is_none());
        assert_eq!(kept["metadata"]["name"], "bws-sales-data");
        let mut spec = WorkspaceSpec::default();
        spec.volume.reclaim_policy = Some(Reclaim::Delete);
        spec.volume.size = Some("3Gi".into());
        let gone = claim(&cfg, &ws(spec));
        assert_eq!(gone["metadata"]["ownerReferences"][0]["kind"], "BicraftWorkspace");
        assert_eq!(gone["spec"]["resources"]["requests"]["storage"], "3Gi");
    }
}
