//! Fuzz smoke test: the Kubernetes objects the controller reads (a `BicraftWorkspace` a user
//! wrote, the Deployment the cluster reports) and its configuration must be reconciled or refused
//! with a reason, never a panic or a hang. Mirrors the `kube_objects` cargo-fuzz target
//! (docs/dev/checks.md, "The smoke tests").

#[path = "../../../testsupport/smoke.rs"]
mod smoke;

use std::sync::Arc;
use std::time::Instant;

use bicraft_controller::{Config, Controller, FakeKube, Kube, Resource, config};
use serde_json::{Value, json};

/// Three frames: a configuration (one of ours when it is refused), a workspace, and the
/// Deployment seen in the cluster (shared logic with the fuzz target).
fn exercise(ours: &Config, data: &[u8]) {
    let f = smoke::frames(data, 3);
    let text = |i: usize| String::from_utf8_lossy(f[i]);
    let cfg = Config::from_json(&text(0)).unwrap_or_else(|_| ours.clone());
    let _ = config::quantity_bytes(&text(0));
    let kube = Arc::new(FakeKube::new());
    let read = |i: usize| serde_json::from_str::<Value>(&text(i)).unwrap_or(Value::Null);
    for (r, v) in [(Resource::Workspace, read(1)), (Resource::Deployment, read(2))] {
        // a list, as the cluster answers with one, or one object
        let items = v.get("items").and_then(Value::as_array).cloned();
        for o in items.unwrap_or_else(|| vec![v]) {
            let _ = kube.create(r, &o);
        }
    }
    let ctl = Controller::new(cfg, kube.clone(), vec!["10.0.0.9/32".into()]);
    let now = Instant::now();
    let first = ctl.reconcile_all(now, 1_793_059_200);
    // what the controller wrote in the first pass is what it reads in the second
    if let (Ok(first), Ok(second)) = (first, ctl.reconcile_all(now, 1_793_059_200)) {
        assert_eq!(first.workspaces, second.workspaces);
        assert_eq!(second.applied, 0, "nothing changed since the first pass");
    }
}

fn ours() -> Value {
    json!({
        "image": "bicraft:test", "namespace": "bi", "defaultClass": "small",
        "classes": {
            "small": {"memoryLimitMiB": 448, "cpu": 1, "spillSize": "1Gi", "volumeSize": "1Gi", "maxVolumeSize": "5Gi"},
            "large": {"memoryLimitMiB": 8128, "cpu": 8, "memoryBudgetMiB": 4096, "aggregations": false,
                "spillSize": "20Gi", "volumeSize": "50Gi", "maxVolumeSize": "200Gi"}
        },
        "egressProfiles": {"databricks": {"cidrs": ["203.0.113.0/24"], "allowNetwork": true,
            "databricksSecret": {"name": "dbx", "key": "token"}}},
        "gatewayTrustedCidrs": ["10.244.0.5/32"],
        "publicUrl": "https://bi.example.com"
    })
}

#[test]
fn kube_objects() {
    let cfg = Config::from_json(&ours().to_string()).unwrap();
    let full = json!({"apiVersion": "bicraft.dev/v1alpha1", "kind": "BicraftWorkspace",
        "metadata": {"name": "sales", "uid": "u1", "generation": 3},
        "spec": {"sizeClass": "large", "volume": {"size": "20Gi", "storageClass": "fast", "reclaimPolicy": "Delete"},
            "idleTimeoutSeconds": 60, "grants": ["token:agent", "group:finance"], "readers": ["user:a@example.com"],
            "egress": ["databricks"], "suspend": false},
        "status": {"phase": "Running", "lastActivity": "2026-10-27T00:00:00Z"}});
    let bare = json!({"items": [{"metadata": {"name": "a"}}, {"metadata": {"name": "b"}, "spec": {"suspend": true}}],
        "metadata": {"continue": ""}});
    let deployment = json!({"metadata": {"name": "bws-sales", "labels": {"app.kubernetes.io/managed-by": "bicraft-controller"}},
        "spec": {"replicas": 1}, "status": {"readyReplicas": 1}});
    let seeds: Vec<Vec<u8>> = [
        (ours(), &full, &deployment),
        (Value::Null, &full, &deployment),
        (Value::Null, &bare, &Value::Null),
    ]
    .iter()
    .map(|(c, w, d)| {
        smoke::frame(&[
            c.to_string().as_bytes(),
            w.to_string().as_bytes(),
            d.to_string().as_bytes(),
        ])
    })
    .collect();
    let mut dict = smoke::JSON_DICT.to_vec();
    dict.extend_from_slice(&[
        &b"\"spec\""[..],
        b"\"metadata\"",
        b"\"items\"",
        b"\"replicas\"",
        b"99999999999Ti",
        b"9223372036854775807",
        b"\"suspend\":true",
        b"18446744073709551615",
    ]);
    smoke::run("kube_objects", &seeds, &dict, 10_000, |d| exercise(&cfg, d));
}
