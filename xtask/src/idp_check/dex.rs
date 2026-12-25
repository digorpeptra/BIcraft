//! Dex as `serve`'s issuer (`cargo xtask idp-check --dex FILE`): its mock connector signs one
//! person in without a password page, and its signing keys rotate by themselves.
//!
//! Role: test token (server)

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use bicraft_auth::signin;
use bicraft_auth::tokens::random_hex;
use serde_json::json;

use super::Report;
use super::http::Browser;
use super::keycloak::kid;
use super::serve::{self, Server};

/// How long Dex signs with one key here (it looks whether to change it every half minute or so).
const KEY_SECS: u64 = 15;

pub fn check(r: &mut Report, dex: &Path, bin: &Path, dir: &Path) -> Result<(), String> {
    let port = serve::free_port()?;
    let issuer = format!("http://127.0.0.1:{port}/dex");
    let secret = random_hex(24)?;
    // JSON is YAML
    let config = json!({
        "issuer": issuer, "storage": {"type": "memory"}, "web": {"http": format!("127.0.0.1:{port}")},
        "oauth2": {"skipApprovalScreen": true},
        "expiry": {"signingKeys": format!("{KEY_SECS}s"), "idTokens": "60s"},
        "connectors": [{"type": "mockCallback", "id": "mock", "name": "Mock"}],
        "staticClients": [
            {"id": "app", "name": "app", "public": true},
            {"id": "bicraft", "name": "BIcraft", "secret": secret, "trustedPeers": ["app"]}],
    });
    let file = dir.join("dex.json");
    std::fs::write(&file, config.to_string()).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("dex.secret"), &secret).map_err(|e| e.to_string())?;
    let mut c = Command::new(dex);
    c.arg("serve").arg(&file);
    let _dex = serve::start(&mut c, &dir.join("dex.log"))?;
    serve::wait_for(&format!("{issuer}/.well-known/openid-configuration"), 30)?;

    let auth = |jwt: bool| {
        let mut i = json!({"issuer": issuer, "audiences": ["bicraft"]});
        if jwt {
            i["introspection"] = json!({"endpoint": format!("{issuer}/token/introspect"), "jwt": true,
                "client_id": "bicraft", "client_secret_file": "dex.secret", "cache_secs": 0});
        }
        json!({"oidc": [i], "acl": [{"subject": "group:authors", "workspaces": "*"}]})
    };
    let s = Server::start(bin, dir, &auth(false), &[], 0)?;
    let scopes = ["email", "groups", "audience:server:client_id:bicraft"];
    let app = serve::client(&issuer, "app", &scopes)?;
    let t = serve::sign_in(&app, &mut Browser::default(), |_, p| Ok(p))?;
    r.same(
        "Dex: a browser sign-in (PKCE), access by group",
        &s.verdict(t.access.expose()),
        "editor",
    );
    let asking = Server::start(bin, dir, &auth(true), &[], 0)?;
    r.same(
        "Dex: the token introspected",
        &asking.verdict(t.access.expose()),
        "editor",
    );
    let refresh = t.refresh.ok_or("Dex gave no refresh token")?;
    let again = signin::refresh(&app, &refresh).map_err(|e| e.to_string())?;
    r.same("Dex: a refresh", &s.verdict(again.access.expose()), "editor");

    let mut last = again;
    let end = Instant::now() + Duration::from_secs(90);
    while kid(last.access.expose()) == kid(t.access.expose()) && Instant::now() < end {
        std::thread::sleep(Duration::from_secs(5));
        let refresh = last.refresh.ok_or("Dex gave no next refresh token")?;
        last = signin::refresh(&app, &refresh).map_err(|e| e.to_string())?;
    }
    r.check(
        "Dex: a token signed with the next key",
        kid(last.access.expose()) != kid(t.access.expose()) && s.verdict(last.access.expose()) == "editor",
        &s.verdict(last.access.expose()),
    );

    // last: Dex keeps one refresh token for a person and a client, so this sign-in ends the first
    let alone = serve::client(&issuer, "app", &["email", "groups"])?;
    let other = serve::sign_in(&alone, &mut Browser::default(), |_, p| Ok(p))?;
    r.same(
        "Dex: a token without the server's audience",
        &s.verdict(other.access.expose()),
        "401 token not issued for this resource",
    );
    Ok(())
}
