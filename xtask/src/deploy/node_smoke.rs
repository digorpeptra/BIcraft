//! The part of `cargo xtask deploy controller-smoke` that needs several nodes (all but `--nodes 1`): a volume that pods of two
//! nodes write and read, and the loss of the node the leading controller is on, with many workspaces to take
//! over (docs/dev/kubernetes.md, "Two controllers").
//!
//! Role: test session http

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::json;

use super::controller_smoke::{Cluster, step, wait_until};
use super::kind::tool;

/// Where every node sees the folder they share.
const SHARED: &str = "/shared";
const CLASS: &str = "smoke-shared";
/// Workspaces the next leader finds.
const MANY: usize = 40;

/// The kind configuration of `nodes` nodes that share the folder `host`, the first the control plane.
pub(super) fn config(nodes: usize, host: &Path) -> String {
    let node =
        |role: &str| json!({"role": role, "extraMounts": [{"hostPath": host, "containerPath": SHARED}]});
    let mut all = vec![node("control-plane")];
    all.extend((1..nodes).map(|_| node("worker")));
    json!({"kind": "Cluster", "apiVersion": "kind.x-k8s.io/v1alpha4", "nodes": all}).to_string()
}

fn apply(c: &Cluster<'_>, dir: &Path, name: &str, items: Vec<serde_json::Value>) -> Result<(), String> {
    let file = dir.join(name);
    let list = json!({"apiVersion": "v1", "kind": "List", "items": items});
    std::fs::write(&file, list.to_string()).map_err(|e| e.to_string())?;
    (c.k)(&["apply", "-f", &file.to_string_lossy()]).map(|_| ())
}

/// `leader` gives the holder of the lease once it alone is Ready and is not the one given; `read` is a reader's
/// request through the Service, from another pod.
pub(super) fn nodes(
    c: &Cluster<'_>,
    leader: &dyn Fn(&str) -> Option<String>,
    read: &dyn Fn(&str, &str) -> Result<(), String>,
) -> Result<(), String> {
    let scratch = bicraft_env::scratch::Scratch::new("nodes-smoke").map_err(|e| e.to_string())?;
    let dir = scratch.path();
    let workspace = |name: &str, spec: serde_json::Value| {
        json!({"apiVersion": "bicraft.dev/v1alpha1", "kind": "BicraftWorkspace",
               "metadata": {"name": name}, "spec": spec})
    };

    // one volume, pods of several nodes
    let volumes = ["data", "recovery"].map(|n| {
        json!({"apiVersion": "v1", "kind": "PersistentVolume", "metadata": {"name": format!("smoke-{n}")},
               "spec": {"capacity": {"storage": "2Gi"}, "accessModes": ["ReadWriteMany", "ReadWriteOnce"],
                        "storageClassName": CLASS, "persistentVolumeReclaimPolicy": "Retain",
                        "hostPath": {"path": format!("{SHARED}/{n}"), "type": "Directory"}}})
    });
    let mut items = volumes.to_vec();
    items.push(workspace(
        "spread",
        json!({"grants": ["token:agent"], "readers": ["token:viewer"], "readReplicas": 2,
               "volume": {"accessMode": "ReadWriteMany", "storageClass": CLASS, "reclaimPolicy": "Delete"}}),
    ));
    apply(c, dir, "spread.json", items)?;
    read("spread-wake", "spread")?;
    let on = |of: &str| {
        (c.k_quiet)(&[
            "get",
            "pods",
            "-l",
            of,
            "-o",
            "jsonpath={range .items[?(@.status.phase==\"Running\")]}{.spec.nodeName}{\"\\n\"}{end}",
        ])
    };
    let (places, _) = wait_until(
        Duration::from_secs(150),
        "three pods on one shared volume",
        || on("bicraft.dev/workspace=spread").filter(|p| p.lines().count() == 3),
    )?;
    let mut places: Vec<&str> = places.lines().collect();
    places.sort_unstable();
    places.dedup();
    if places.len() < 2 {
        return Err(format!(
            "the pods of a ReadWriteMany workspace are all on {places:?}"
        ));
    }
    step(&format!(
        "a ReadWriteMany workspace: its pod and two replicas run on {} nodes, its reader served",
        places.len()
    ));

    // the node of the leader is cut off: its processes stop where they are, and come back later
    let many = (0..MANY).map(|i| {
        workspace(
            &format!("many-{i:02}"),
            json!({"grants": ["token:agent"], "readers": ["token:viewer"]}),
        )
    });
    apply(c, dir, "many.json", many.collect())?;
    wait_until(Duration::from_secs(120), "the many workspaces", || {
        (c.k_quiet)(&["get", "bws", "-o", "jsonpath={.items[*].status.phase}"])
            .filter(|p| p.split_whitespace().filter(|p| *p == "Idle").count() >= MANY)
    })?;
    let (first, _) = wait_until(Duration::from_secs(60), "a leading controller", || leader(""))?;
    let pod = first.split('_').next().unwrap_or_default();
    let node = (c.k)(&["get", "pod", pod, "-o", "jsonpath={.spec.nodeName}"])?;
    let node = node.trim().to_owned();
    if node.ends_with("control-plane") {
        return Err("the leader is on the control plane: give the cluster two workers".into());
    }
    let start = Instant::now();
    tool("docker", &["pause", &node])?;
    // (nothing new goes there: a pod of the test would wait for the node to be found missing)
    let lost = (c.k)(&["cordon", &node]).and_then(|_| {
        let holder = || {
            (c.k_quiet)(&["get", "lease", c.svc, "-o", "jsonpath={.spec.holderIdentity}"])
                .filter(|h| !h.is_empty() && *h != first)
        };
        let (next, _) = wait_until(
            Duration::from_secs(90),
            "the lease taken from a lost node",
            holder,
        )?;
        let leads = start.elapsed();
        read("node-lost", "many-07")?;
        Ok((next, leads, start.elapsed()))
    });
    let back = tool("docker", &["unpause", &node]).and((c.k)(&["uncordon", &node]));
    let (next, leads, served) = lost?;
    back?;
    // the one that led finds that it does no more, and ends: one leader, the same, and one that stands by
    wait_until(Duration::from_secs(120), "the deposed leader to stand by", || {
        leader("").filter(|h| *h == next).and_then(|_| {
            (c.k_quiet)(&[
                "get",
                "pod",
                pod,
                "-o",
                "jsonpath={.status.containerStatuses[0].restartCount}",
            ])
            .filter(|n| n.trim().parse::<u32>().is_ok_and(|n| n > 0))
        })
    })?;
    read("node-back", "many-08")?;
    step(&format!(
        "the leader's node lost: {next} holds the lease after {:.0} s and wakes one of {MANY} workspaces, answered after {:.0} s; \
         the node back, the former leader ended and stands by",
        leads.as_secs_f64(),
        served.as_secs_f64()
    ));
    Ok(())
}
