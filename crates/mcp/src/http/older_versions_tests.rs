//! What the servers of the released versions kept in `--viewer-logins-dir`
//! (`crates/engine/tests/vectors/older-versions/<version>/server`) is read: people stay signed
//! in, a revoked embed token stays refused, a reader finds the report as they left it.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::embedlists::EmbedLists;
use super::keptviews::{self, KeptViews};
use super::logins;
use crate::tempdir::TempDir;

/// The older server's file with its times, long past, put an hour from now (or now, for `at`,
/// when something was kept).
fn renewed(v: &mut Value) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                match k.as_str() {
                    "expires" | "idle_until" | "until" => *x = json!(now + 3600),
                    "at" => *x = json!(now),
                    _ => renewed(x),
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(renewed),
        _ => {}
    }
}

/// Copies `from` to `to`, the times renewed.
fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let (from, to) = (e.path(), to.join(e.file_name()));
        if from.is_dir() {
            copy(&from, &to);
        } else {
            let mut v: Value = serde_json::from_slice(&std::fs::read(from).unwrap()).unwrap();
            renewed(&mut v);
            std::fs::write(to, v.to_string()).unwrap();
        }
    }
}

#[test]
fn what_older_servers_kept_is_read() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/tests/vectors/older-versions");
    let mut servers: Vec<PathBuf> = std::fs::read_dir(root)
        .unwrap()
        .flatten()
        .map(|e| e.path().join("server"))
        .filter(|p| p.is_dir())
        .collect();
    servers.sort();
    assert!(!servers.is_empty());
    for server in servers {
        let what = server.display();
        let dir = TempDir::new("older-server");
        copy(&server, &dir);
        let read = |file: &str| -> Option<Value> {
            serde_json::from_slice(&std::fs::read(dir.join(file)).ok()?).ok()
        };

        let (kept, error) = logins::Logins::restore(Some(dir.to_path_buf()));
        assert!(error.is_none(), "{what}: {error:?}");
        assert_eq!(kept.sessions.len(), 1, "{what}");
        let login = kept.sessions.values().next().unwrap();
        assert_eq!(login.workspace, "sales", "{what}");
        assert!(login.credential.is_some(), "{what}");

        // the lists of embed tokens came after the logins (0.10.0, 0.14.0)
        let (lists, warnings) = EmbedLists::restore(Some(dir.to_path_buf()));
        assert!(warnings.is_empty(), "{what}: {warnings:?}");
        if let Some(v) = read("embed-revoked.json") {
            let id = v["revoked"][0]["id"].as_str().unwrap();
            assert!(lists.is_revoked("sales", id), "{what}");
        }
        if let Some(v) = read("embed-issued.json") {
            let (issued, complete, _) = lists.list("sales");
            assert!(complete, "{what}");
            assert_eq!(json!(issued[0].id), v["issued"][0]["tokens"][0]["id"], "{what}");
        }

        let views = KeptViews::restore(Some(&dir));
        for e in std::fs::read_dir(dir.join("viewer-kept"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let key = keptviews::key_of(&e.path()).unwrap();
            assert!(views.get(&key).unwrap()["page"].is_string(), "{what}");
        }
    }
}
