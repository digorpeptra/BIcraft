//! Keycloak as `serve`'s issuer (`cargo xtask idp-check --keycloak DIR`): a realm made through its
//! admin REST API, then the sign-ins, the tokens and what the server answers to each.
//!
//! Role: test token (server)

use std::path::Path;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use bicraft_auth::signin::{self, DeviceFlow};
use bicraft_auth::tokens::random_hex;
use serde_json::{Value, json};

use super::Report;
use super::http::{self, Browser, Page, Tls};
use super::serve::{self, Server};

struct Keycloak {
    base: String,
    https: String,
    admin: String,
    password: String,
    secret: String,
}

fn mapper(name: &str, kind: &str, config: Value) -> Value {
    json!({"name": name, "protocol": "openid-connect", "protocolMapper": kind, "config": config})
}

fn audience(value: &str) -> Value {
    mapper(
        "audience",
        "oidc-audience-mapper",
        json!({"included.custom.audience": value, "access.token.claim": "true",
               "introspection.token.claim": "true"}),
    )
}

/// A signing key of the realm.
fn key(name: &str, provider: &str, priority: u32, config: Value) -> Value {
    let mut c = json!({"priority": [priority.to_string()]});
    if let (Some(c), Some(more)) = (c.as_object_mut(), config.as_object()) {
        c.extend(more.clone());
    }
    json!({"name": name, "providerId": provider, "config": c})
}

/// A public client signing its access tokens with `alg`, for password grants.
fn direct(id: &str, alg: &str, attributes: Value) -> Value {
    let mut a = json!({"access.token.signed.response.alg": alg});
    if let (Some(a), Some(more)) = (a.as_object_mut(), attributes.as_object()) {
        a.extend(more.clone());
    }
    json!({"clientId": id, "publicClient": true, "standardFlowEnabled": false,
           "directAccessGrantsEnabled": true, "attributes": a})
}

impl Keycloak {
    fn issuer(&self) -> String {
        format!("{}/realms/bi", self.base)
    }

    fn endpoint(&self, name: &str) -> String {
        format!("{}/protocol/openid-connect/{name}", self.issuer())
    }

    /// An admin API call; its answer when the status is a success.
    fn admin(&self, method: &str, path: &str, body: &Value) -> Result<Value, String> {
        let t = http::send(
            "POST",
            &format!("{}/realms/master/protocol/openid-connect/token", self.base),
            &[http::FORM],
            &http::form(&[
                ("grant_type", "password"),
                ("client_id", "admin-cli"),
                ("username", "admin"),
                ("password", &self.admin),
            ]),
            None,
        )?
        .json();
        let bearer = format!("Bearer {}", t["access_token"].as_str().ok_or("no admin token")?);
        let text = if body.is_null() {
            String::new()
        } else {
            body.to_string()
        };
        let r = http::send(
            method,
            &format!("{}/admin/realms{path}", self.base),
            &[("Authorization", &bearer), http::JSON],
            &text,
            None,
        )?;
        if (200..300).contains(&r.status) {
            Ok(r.json())
        } else {
            Err(format!(
                "Keycloak's admin API: {method} {path} answered {}",
                r.status
            ))
        }
    }

    /// The realm: two people (ana edits, by a role; bob reads, by a group; both with the realm's
    /// default roles, which allow the offline access BIcraft's sign-in asks for), the clients, the
    /// client scope `bicraft` with the audience and groups mappers of docs/server/identity-providers.md,
    /// "Keycloak".
    fn realm(&self) -> Result<(), String> {
        let person = |name: &str, roles: Value, groups: Value| {
            json!({"username": name, "enabled": true, "email": format!("{name}@example.com"),
                   "emailVerified": true, "firstName": name, "lastName": "Test",
                   "credentials": [{"type": "password", "value": self.password}],
                   "realmRoles": roles, "groups": groups})
        };
        let mut other = direct("other", "RS256", json!({}));
        other["protocolMappers"] = json!([audience("someone-else")]);
        self.admin(
            "POST",
            "",
            &json!({
                "realm": "bi", "enabled": true, "accessTokenLifespan": 100,
                "roles": {"realm": [{"name": "bicraft-editor"}]},
                "groups": [{"name": "bi-team"}, {"name": "bi-viewers"}],
                "users": [person("ana", json!(["default-roles-bi", "bicraft-editor"]), json!(["/bi-team"])),
                          person("bob", json!(["default-roles-bi"]), json!(["/bi-viewers"]))],
                "components": {"org.keycloak.keys.KeyProvider": [
                    key("rsa-1", "rsa-generated", 100, json!({"algorithm": ["RS256"]})),
                    key("rsa-pss", "rsa-generated", 90, json!({"algorithm": ["PS256"]})),
                    key("ec", "ecdsa-generated", 90, json!({"ecdsaEllipticCurveKey": ["P-256"]})),
                    key("ec-384", "ecdsa-generated", 90, json!({"ecdsaEllipticCurveKey": ["P-384"]})),
                    key("ed", "eddsa-generated", 90, json!({"eddsaEllipticCurveKey": ["Ed25519"]})),
                    key("hmac", "hmac-generated", 90, json!({"algorithm": ["HS512"]})),
                    key("aes", "aes-generated", 90, json!({})),
                ]},
                "clients": [
                    {"clientId": "app", "publicClient": true, "standardFlowEnabled": true,
                     "directAccessGrantsEnabled": true, "redirectUris": ["http://localhost/"],
                     "attributes": {"pkce.code.challenge.method": "S256"}},
                {"clientId": "screenless", "publicClient": true, "standardFlowEnabled": false,
                 "attributes": {"oauth2.device.authorization.grant.enabled": "true"}},
                    direct("short", "RS256", json!({"access.token.lifespan": "2"})),
                    direct("light", "RS256", json!({"client.use.lightweight.access.token.enabled": "true"})),
                    direct("ps256", "PS256", json!({})), direct("es256", "ES256", json!({})),
                    direct("es384", "ES384", json!({})), direct("eddsa", "EdDSA", json!({})),
                    direct("noaud", "RS256", json!({})), other,
                    {"clientId": "bound", "publicClient": false, "secret": self.secret,
                     "standardFlowEnabled": false, "directAccessGrantsEnabled": true,
                     "attributes": {"tls.client.certificate.bound.access.tokens": "true"}},
                    {"clientId": "web", "publicClient": false, "secret": self.secret,
                     "standardFlowEnabled": true, "redirectUris": ["http://127.0.0.1/*"],
                     "attributes": {"pkce.code.challenge.method": "S256"}},
                    {"clientId": "bicraft", "publicClient": false, "secret": self.secret,
                     "standardFlowEnabled": false},
                ],
            }),
        )?;
        self.admin(
            "POST",
            "/bi/client-scopes",
            &json!({
                "name": "bicraft", "protocol": "openid-connect",
                "attributes": {"include.in.token.scope": "true"},
                "protocolMappers": [audience("bicraft"),
                    mapper("groups", "oidc-group-membership-mapper",
                           json!({"claim.name": "groups", "full.path": "false", "access.token.claim": "true",
                                  "id.token.claim": "true", "introspection.token.claim": "true"}))],
            }),
        )?;
        let scopes = self.admin("GET", "/bi/client-scopes", &Value::Null)?;
        let scope = id_of(&scopes, "name", "bicraft")?;
        let clients = self.admin("GET", "/bi/clients", &Value::Null)?;
        for c in [
            "app",
            "screenless",
            "short",
            "light",
            "ps256",
            "es256",
            "es384",
            "eddsa",
            "bound",
            "web",
        ] {
            let id = id_of(&clients, "clientId", c)?;
            self.admin(
                "PUT",
                &format!("/bi/clients/{id}/default-client-scopes/{scope}"),
                &Value::Null,
            )?;
        }
        Ok(())
    }

    /// A password grant: (access token, refresh token, ID token).
    fn direct(&self, client: &str, user: &str) -> Result<(String, String, String), String> {
        self.direct_at(&self.endpoint("token"), client, user, None)
    }

    fn direct_at(
        &self,
        url: &str,
        client: &str,
        user: &str,
        tls: Option<&Tls>,
    ) -> Result<(String, String, String), String> {
        let mut fields = vec![
            ("grant_type", "password"),
            ("client_id", client),
            ("username", user),
            ("password", self.password.as_str()),
            ("scope", "openid"),
        ];
        if client == "bound" {
            fields.push(("client_secret", &self.secret));
        }
        let r = http::send("POST", url, &[http::FORM], &http::form(&fields), tls)?;
        let o = r.json();
        let get = |k: &str| o[k].as_str().unwrap_or_default().to_owned();
        if r.status != 200 {
            return Err(format!(
                "Keycloak's token endpoint answered {} ({}) to client {client}",
                r.status,
                get("error")
            ));
        }
        Ok((get("access_token"), get("refresh_token"), get("id_token")))
    }

    /// Ends the session a refresh token belongs to: what the sign-out of an application does.
    fn sign_out(&self, client: &str, refresh: &str) -> Result<(), String> {
        let r = http::send(
            "POST",
            &self.endpoint("logout"),
            &[http::FORM],
            &http::form(&[("client_id", client), ("refresh_token", refresh)]),
            None,
        )?;
        if r.status == 204 {
            Ok(())
        } else {
            Err(format!("Keycloak's logout endpoint answered {}", r.status))
        }
    }

    /// Fills in Keycloak's sign-in page as `user`.
    fn log_in(&self, browser: &mut Browser, page: &Page, user: &str) -> Result<Page, String> {
        browser.submit(page, &[("username", user), ("password", &self.password)])
    }

    /// `serve`'s configuration for this realm, the issuer's entry completed by `more`.
    fn config(&self, more: &Value) -> Value {
        let mut issuer = json!({"issuer": self.issuer(), "audiences": ["bicraft"],
                                "roles_claim": "realm_access.roles", "required_scopes": ["bicraft"]});
        if let (Some(i), Some(m)) = (issuer.as_object_mut(), more.as_object()) {
            i.extend(m.clone());
        }
        json!({"oidc": [issuer], "acl": [
            {"subject": "role:bicraft-editor", "workspaces": "*"},
            {"subject": "group:bi-viewers", "workspaces": "*", "access": "reader"}]})
    }

    fn introspection(&self, more: &Value) -> Value {
        let mut i = json!({"endpoint": self.endpoint("token/introspect"), "client_id": "bicraft",
                           "client_secret_file": "client.secret", "cache_secs": 0});
        if let (Some(i), Some(m)) = (i.as_object_mut(), more.as_object()) {
            i.extend(m.clone());
        }
        json!({"introspection": i})
    }
}

fn id_of(list: &Value, key: &str, name: &str) -> Result<String, String> {
    list.as_array()
        .into_iter()
        .flatten()
        .find(|o| o[key] == name)
        .and_then(|o| o["id"].as_str())
        .map(str::to_owned)
        .ok_or_else(|| format!("Keycloak has no {key} {name}"))
}

/// A CA, a server certificate for loopback and two client certificates, by `openssl`.
fn certificates(dir: &Path) -> Result<(), String> {
    let run = |args: &[&str]| -> Result<(), String> {
        let out = Command::new("openssl")
            .args(args)
            .current_dir(dir)
            .output()
            .map_err(|e| format!("openssl: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "openssl {}: {}",
                args.first().unwrap_or(&""),
                String::from_utf8_lossy(&out.stderr)
            ))
        }
    };
    let new_key = [
        "-newkey",
        "ec",
        "-pkeyopt",
        "ec_paramgen_curve:P-256",
        "-nodes",
        "-keyout",
    ];
    let mut ca = vec![
        "req",
        "-x509",
        "-days",
        "2",
        "-subj",
        "/CN=idp-check CA",
        "-out",
        "ca.pem",
    ];
    ca.extend(new_key);
    ca.push("ca.key");
    run(&ca)?;
    std::fs::write(
        dir.join("ext"),
        "subjectAltName=DNS:localhost,IP:127.0.0.1\nextendedKeyUsage=serverAuth,clientAuth\n",
    )
    .map_err(|e| e.to_string())?;
    for n in ["server", "one", "two"] {
        let (key, csr, pem, cn) = (
            format!("{n}.key"),
            format!("{n}.csr"),
            format!("{n}.pem"),
            format!("/CN={n}"),
        );
        let mut req = vec!["req", "-subj", &cn, "-out", &csr];
        req.extend(new_key);
        req.push(&key);
        run(&req)?;
        run(&[
            "x509",
            "-req",
            "-days",
            "2",
            "-in",
            &csr,
            "-CA",
            "ca.pem",
            "-CAkey",
            "ca.key",
            "-CAcreateserial",
            "-extfile",
            "ext",
            "-out",
            &pem,
        ])?;
    }
    Ok(())
}

pub fn check(
    r: &mut Report,
    home: &Path,
    bin: &Path,
    oauth2_proxy: Option<&Path>,
    dir: &Path,
) -> Result<(), String> {
    let launcher = home
        .join("bin")
        .join(if cfg!(windows) { "kc.bat" } else { "kc.sh" });
    if !launcher.exists() {
        return Err(format!(
            "{} is not a Keycloak release (no bin/kc.sh)",
            home.display()
        ));
    }
    let certs = serve::installed("openssl", "version");
    if certs {
        certificates(dir)?;
    }
    let (port, https) = (serve::free_port()?, serve::free_port()?);
    let k = Keycloak {
        base: format!("http://127.0.0.1:{port}"),
        https: format!("https://127.0.0.1:{https}"),
        admin: random_hex(24)?,
        password: random_hex(24)?,
        secret: random_hex(24)?,
    };
    std::fs::write(dir.join("client.secret"), &k.secret).map_err(|e| e.to_string())?;
    let mut c = Command::new(&launcher);
    c.args([
        "start-dev",
        "--db",
        "dev-mem",
        "--http-host",
        "127.0.0.1",
        "--http-port",
        &port.to_string(),
    ])
    .args(["--hostname", &k.base])
    .env("KC_BOOTSTRAP_ADMIN_USERNAME", "admin")
    .env("KC_BOOTSTRAP_ADMIN_PASSWORD", &k.admin);
    if certs {
        c.args([
            "--https-port",
            &https.to_string(),
            "--https-client-auth",
            "request",
        ])
        .arg("--https-certificate-file")
        .arg(dir.join("server.pem"))
        .arg("--https-certificate-key-file")
        .arg(dir.join("server.key"))
        .arg("--https-trust-store-file")
        .arg(dir.join("ca.pem"));
    }
    println!("starting Keycloak from {}", home.display());
    let _keycloak = serve::start(&mut c, &dir.join("keycloak.log"))?;
    serve::wait_for(&format!("{}/realms/master", k.base), 180)?;
    k.realm()?;

    let s = Server::start(bin, dir, &k.config(&k.introspection(&json!({}))), &[], 0)?;
    discovery(r, &k, &s)?;
    let ana = browser(r, &k, &s)?;
    device(r, &k, &s)?;
    viewer(r, &s, &ana)?;
    claims(r, &k, &s)?;
    sessions(r, &k, &s, bin, dir)?;
    signed_out(r, &k, bin, dir)?;
    opaque(r, &k, bin, dir)?;
    clocks(r, &k, bin, dir)?;
    if certs {
        own_authority(r, &k, bin, dir)?;
        bound(r, &k, bin, dir)?;
    } else {
        r.skip("Keycloak: certificate-bound tokens", "no openssl on PATH");
    }
    match oauth2_proxy {
        Some(p) => proxied(r, &k, bin, p, dir)?,
        None => r.skip("oauth2-proxy", "no --oauth2-proxy FILE"),
    }
    rotation(r, &k, &s)
}

/// What an MCP client follows from the 401 to Keycloak's authorization endpoint.
fn discovery(r: &mut Report, k: &Keycloak, s: &Server) -> Result<(), String> {
    r.same("Keycloak: no token is refused", &s.verdict(""), "401");
    let refused = s.list("")?;
    let metadata = refused
        .header("www-authenticate")
        .and_then(|c| serve::attribute_of(c, "resource_metadata"))
        .unwrap_or_default();
    let doc = http::send("GET", &metadata, &[], "", None)?.json();
    let issuer = doc["authorization_servers"][0]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    r.same(
        "Keycloak: the challenge leads to the issuer",
        &issuer,
        &k.issuer(),
    );
    let path = issuer.strip_prefix(&k.base).unwrap_or_default();
    let server = http::send(
        "GET",
        &format!("{}/.well-known/oauth-authorization-server{path}", k.base),
        &[],
        "",
        None,
    )?
    .json();
    r.same(
        "Keycloak: the issuer's metadata (RFC 8414) names it, with PKCE S256",
        &format!(
            "{} {}",
            server["issuer"].as_str().unwrap_or_default(),
            server["code_challenge_methods_supported"]
                .to_string()
                .contains("S256")
        ),
        &format!("{issuer} true"),
    );
    Ok(())
}

/// The browser sign-in with PKCE, the refresh, the groups and roles; ana's access token.
fn browser(r: &mut Report, k: &Keycloak, s: &Server) -> Result<String, String> {
    let app = serve::client(&k.issuer(), "app", &["bicraft"])?;
    let mut ana = String::new();
    for (user, want) in [("ana", "editor"), ("bob", "reader")] {
        let t = serve::sign_in(&app, &mut Browser::default(), |b, p| k.log_in(b, &p, user))?;
        r.same(
            &format!("Keycloak: {user} signs in in the browser (PKCE), access by role or group"),
            &format!(
                "{} {}",
                t.account.clone().unwrap_or_default(),
                s.verdict(t.access.expose())
            ),
            &format!("{user} {want}"),
        );
        let refresh = t.refresh.ok_or("Keycloak gave no refresh token")?;
        let again = signin::refresh(&app, &refresh).map_err(|e| e.to_string())?;
        r.check(
            &format!("Keycloak: {user}'s refresh gives another access token, accepted alike"),
            again.access != t.access && s.verdict(again.access.expose()) == want,
            &s.verdict(again.access.expose()),
        );
        let last = again.refresh.unwrap_or(refresh);
        if user == "ana" {
            ana = again.access.expose().to_owned();
        } else {
            k.sign_out("app", last.expose())?;
            let e = signin::refresh(&app, &last).err();
            r.same(
                "Keycloak: a refresh after the sign-out",
                e.and_then(|e| e.code).as_deref().unwrap_or("accepted"),
                "invalid_grant",
            );
        }
    }
    Ok(ana)
}

/// The device code sign-in of the data sources, approved on Keycloak's pages. Its client does not
/// require PKCE: Keycloak then asks for a challenge with the device code too, which RFC 8628 has not.
fn device(r: &mut Report, k: &Keycloak, s: &Server) -> Result<(), String> {
    let app = serve::client(&k.issuer(), "screenless", &["bicraft"])?;
    let flow = DeviceFlow::start(&app).map_err(|e| e.to_string())?;
    let mut b = Browser::default();
    let page = b.go("GET", &flow.verification_uri, "")?;
    let page = b.submit(&page, &[("device_user_code", &flow.user_code)])?;
    let page = k.log_in(&mut b, &page, "ana")?;
    b.submit(&page, &[("accept", "Yes")])?;
    let t = flow
        .finish(
            &app,
            Instant::now() + Duration::from_secs(30),
            &AtomicBool::new(false),
        )
        .map_err(|e| e.to_string())?;
    r.same(
        "Keycloak: a device code sign-in",
        &s.verdict(t.access.expose()),
        "editor",
    );
    Ok(())
}

/// The viewer opened from a one-time link made with an access token, then signed out.
fn viewer(r: &mut Report, s: &Server, token: &str) -> Result<(), String> {
    let (mut b, status) = s.viewer_login(token)?;
    r.same(
        "Keycloak: the viewer opens from a login link",
        &status.to_string(),
        "200",
    );
    let html = b.go("GET", &s.url("/w/a/view/?ui=html"), "")?;
    let meta = |name: &str| {
        let at = html.body.find(&format!("<meta name=\"{name}\""))?;
        http::attribute(html.body.get(at..)?.split('>').next()?, "content")
    };
    let (view, csrf) = (
        meta("bicraft-view-id").unwrap_or_default(),
        meta("bicraft-interact-token").unwrap_or_default(),
    );
    let out = http::send(
        "POST",
        &s.url(&format!("/w/a/view/api/logout?v={view}")),
        &[
            ("Cookie", &b.cookie_header()),
            ("X-Bicraft-Token", &csrf),
            ("Origin", &s.base),
            http::JSON,
        ],
        "{}",
        None,
    )?;
    let after = b.go("GET", &s.url("/w/a/view/"), "")?;
    r.same(
        "Keycloak: the viewer's sign-out ends its cookie",
        &format!("{} {} {}", out.status, out.json()["ended"], after.status),
        "200 1 401",
    );
    Ok(())
}

/// The algorithms Keycloak signs with, and the tokens that are not for this server.
fn claims(r: &mut Report, k: &Keycloak, s: &Server) -> Result<(), String> {
    for client in ["ps256", "es256", "es384", "eddsa"] {
        let (t, _, _) = k.direct(client, "ana")?;
        r.same(
            &format!("Keycloak: an access token signed {client}"),
            &s.verdict(&t),
            "editor",
        );
    }
    let refused = "401 token not issued for this resource";
    for (client, what) in [("other", "another audience"), ("noaud", "no audience mapper")] {
        let (t, _, _) = k.direct(client, "ana")?;
        r.same(&format!("Keycloak: a token with {what}"), &s.verdict(&t), refused);
    }
    let (_, refresh, id) = k.direct("app", "ana")?;
    r.same(
        "Keycloak: an ID token in place of an access token",
        &s.verdict(&id),
        refused,
    );
    r.same(
        "Keycloak: a refresh token in place of an access token",
        &s.verdict(&refresh),
        "401 signature algorithm not accepted",
    );
    Ok(())
}

/// Sessions ended at Keycloak, with and without asking it about each token.
fn sessions(r: &mut Report, k: &Keycloak, s: &Server, bin: &Path, dir: &Path) -> Result<(), String> {
    let asking = Server::start(
        bin,
        dir,
        &k.config(&k.introspection(&json!({"jwt": true}))),
        &[],
        0,
    )?;
    let (t, refresh, _) = k.direct("app", "ana")?;
    r.same(
        "Keycloak: a token introspected while its session lasts",
        &asking.verdict(&t),
        "editor",
    );
    let (light, _, _) = k.direct("light", "ana")?;
    r.same(
        "Keycloak: a lightweight token, introspected",
        &asking.verdict(&light),
        "editor",
    );
    r.same(
        "Keycloak: a lightweight token, not introspected",
        &s.verdict(&light),
        "401 token not issued for this resource",
    );
    k.sign_out("app", &refresh)?;
    r.same(
        "Keycloak: a token introspected after the sign-out",
        &asking.verdict(&t),
        "401 token not active",
    );
    r.same(
        "Keycloak: the same token without `jwt`, accepted until it expires",
        &s.verdict(&t),
        "editor",
    );
    Ok(())
}

/// The viewer's logins and a sign-out at Keycloak, which tells the server (back-channel logout).
fn signed_out(r: &mut Report, k: &Keycloak, bin: &Path, dir: &Path) -> Result<(), String> {
    let s = Server::start(
        bin,
        dir,
        &k.config(&json!({"backchannel_logout_clients": ["app"]})),
        &[],
        0,
    )?;
    let clients = k.admin("GET", "/bi/clients", &Value::Null)?;
    let id = id_of(&clients, "clientId", "app")?;
    let mut app = k.admin("GET", &format!("/bi/clients/{id}"), &Value::Null)?;
    app["attributes"]["backchannel.logout.url"] = json!(s.url("/oidc/backchannel-logout"));
    app["attributes"]["backchannel.logout.session.required"] = json!("true");
    k.admin("PUT", &format!("/bi/clients/{id}"), &app)?;
    let (one, refresh, _) = k.direct("app", "ana")?;
    let (two, _, _) = k.direct("app", "ana")?;
    let ((mut first, a), (mut second, b)) = (s.viewer_login(&one)?, s.viewer_login(&two)?);
    let open = |b: &mut Browser| b.go("GET", &s.url("/w/a/view/"), "").map(|p| p.status);
    k.sign_out("app", &refresh)?;
    // Keycloak tells the server before it answers; a short wait costs nothing
    std::thread::sleep(Duration::from_millis(500));
    r.same(
        "Keycloak: its sign-out ends the viewer login of that session, not the person's other",
        &format!("{a} {b} {} {}", open(&mut first)?, open(&mut second)?),
        "200 200 401 200",
    );
    r.same(
        "Keycloak: the access token of the session signed out, before it expires",
        &s.verdict(&one),
        "401 token not active",
    );
    let users = k.admin("GET", "/bi/users?username=ana", &Value::Null)?;
    let ana = id_of(&users, "username", "ana")?;
    k.admin("POST", &format!("/bi/users/{ana}/logout"), &json!({}))?;
    std::thread::sleep(Duration::from_millis(500));
    r.same(
        "Keycloak: an administrator's sign-out of the person ends the other one",
        &open(&mut second)?.to_string(),
        "401",
    );
    app["attributes"]["backchannel.logout.url"] = json!("");
    k.admin("PUT", &format!("/bi/clients/{id}"), &app)?;
    Ok(())
}

/// Opaque access tokens. Keycloak issues none, so a gateway of the check's own stands before it, as
/// one that keeps the JWTs to itself does: it hands out handles, and answers their introspection
/// with what Keycloak answers for the token behind.
fn opaque(r: &mut Report, k: &Keycloak, bin: &Path, dir: &Path) -> Result<(), String> {
    let (t, refresh, _) = k.direct("app", "ana")?;
    let handle = random_hex(24)?;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let at = listener.local_addr().map_err(|e| e.to_string())?;
    let (behind, known) = (k.endpoint("token/introspect"), (handle.clone(), t));
    std::thread::spawn(move || {
        for tcp in listener.incoming().flatten() {
            let _ = gateway(tcp, &behind, &known);
        }
    });
    let mut introspection = k.introspection(&json!({}));
    introspection["introspection"]["endpoint"] = json!(format!("http://{at}/introspect"));
    let s = Server::start(bin, dir, &k.config(&introspection), &[], 0)?;
    r.same(
        "Keycloak behind a gateway: an opaque token, by Keycloak's introspection",
        &s.verdict(&handle),
        "editor",
    );
    r.same(
        "Keycloak behind a gateway: an opaque token nobody issued",
        &s.verdict(&random_hex(24)?),
        "401 token not active",
    );
    k.sign_out("app", &refresh)?;
    r.same(
        "Keycloak behind a gateway: the opaque token after the sign-out",
        &s.verdict(&handle),
        "401 token not active",
    );
    Ok(())
}

/// One introspection request at the gateway: the handle replaced by its token, the rest passed on.
fn gateway(mut tcp: std::net::TcpStream, behind: &str, known: &(String, String)) -> std::io::Result<()> {
    use std::io::{BufRead, Read, Write};
    let mut from = std::io::BufReader::new(tcp.try_clone()?);
    let (mut length, mut basic) = (0usize, String::new());
    loop {
        let mut line = String::new();
        if from.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        let (name, value) = line.split_once(':').unwrap_or_default();
        match name.to_ascii_lowercase().as_str() {
            "content-length" => length = value.trim().parse().unwrap_or(0),
            "authorization" => value.trim().clone_into(&mut basic),
            _ => {}
        }
    }
    let mut body = vec![0; length.min(64 * 1024)];
    from.read_exact(&mut body)?;
    let body = String::from_utf8_lossy(&body).replace(&known.0, &known.1);
    let answer = http::send(
        "POST",
        behind,
        &[http::FORM, ("Authorization", &basic)],
        &body,
        None,
    )
    .map_err(std::io::Error::other)?;
    write!(
        tcp,
        "HTTP/1.1 {} Answer\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{}",
        answer.status,
        answer.body.len(),
        answer.body
    )
}

/// Keycloak over HTTPS with a certificate of the run's own authority, named by `BICRAFT_CA_FILE`:
/// its keys and its introspection.
fn own_authority(r: &mut Report, k: &Keycloak, bin: &Path, dir: &Path) -> Result<(), String> {
    let over_tls = |name: &str| k.endpoint(name).replace(&k.base, &k.https);
    let mut more = k.introspection(&json!({"jwt": true}));
    more["introspection"]["endpoint"] = json!(over_tls("token/introspect"));
    let asks = k.config(&more);
    more["introspection"] = Value::Null;
    if let Some(o) = more.as_object_mut() {
        o.remove("introspection");
        o.insert("jwks_uri".into(), json!(over_tls("certs")));
    }
    let keys = k.config(&more);
    let ca = dir.join("ca.pem");
    let (t, _, _) = k.direct("app", "ana")?;
    for (what, config, refused) in [
        ("keys", &keys, "401 issuer keys unavailable"),
        ("introspection", &asks, "401 token introspection failed"),
    ] {
        for (how, ca, want) in [
            ("its authority named", Some(ca.as_path()), "editor"),
            ("its authority not named", None, refused),
        ] {
            let s = Server::start_trusting(bin, dir, config, &[], 0, ca)?;
            r.same(
                &format!("Keycloak over HTTPS: its {what}, {how}"),
                &s.verdict(&t),
                want,
            );
        }
    }
    Ok(())
}

/// Expired tokens, and a server whose clock is off.
fn clocks(r: &mut Report, k: &Keycloak, bin: &Path, dir: &Path) -> Result<(), String> {
    let strict = Server::start(bin, dir, &k.config(&json!({"leeway_secs": 0})), &[], 0)?;
    let (t, _, _) = k.direct("short", "ana")?;
    r.same("Keycloak: a token of 2 s, at once", &strict.verdict(&t), "editor");
    std::thread::sleep(Duration::from_secs(3));
    r.same(
        "Keycloak: a token of 2 s, 3 s later",
        &strict.verdict(&t),
        "401 token expired",
    );
    if !serve::installed("faketime", "--version") {
        r.skip("Keycloak: a clock off by minutes", "no faketime on PATH");
        return Ok(());
    }
    for (clock, leeway, want) in [
        (30, 60, "editor"),
        (-30, 60, "editor"),
        (180, 60, "401 token expired"),
        (-180, 60, "401 token issued in the future"),
        (180, 300, "editor"),
        (-180, 300, "editor"),
    ] {
        let s = Server::start(bin, dir, &k.config(&json!({"leeway_secs": leeway})), &[], clock)?;
        let (t, _, _) = k.direct("app", "ana")?;
        r.same(
            &format!("Keycloak: the server's clock {clock:+} s, leeway {leeway} s"),
            &s.verdict(&t),
            want,
        );
    }
    Ok(())
}

/// Tokens bound to a client certificate, on the server's own TLS.
fn bound(r: &mut Report, k: &Keycloak, bin: &Path, dir: &Path) -> Result<(), String> {
    let file = |n: &str| std::fs::read(dir.join(n)).map_err(|e| format!("{n}: {e}"));
    let ca = file("ca.pem")?;
    let with = |n: &str| {
        Tls::new(
            &ca,
            Some((&file(&format!("{n}.pem"))?, &file(&format!("{n}.key"))?)),
        )
    };
    let (one, two, none) = (with("one")?, with("two")?, Tls::new(&ca, None)?);
    let url = k.endpoint("token").replace(&k.base, &k.https);
    let (t, _, _) = k.direct_at(&url, "bound", "ana", Some(&one))?;
    let path = |n: &str| dir.join(n).to_string_lossy().into_owned();
    let (cert, key, roots) = (path("server.pem"), path("server.key"), path("ca.pem"));
    let flags = ["--tls-cert", &cert, "--tls-key", &key, "--tls-client-ca", &roots];
    for (how, more) in [
        ("", json!({})),
        (", introspected", k.introspection(&json!({"jwt": true}))),
    ] {
        let mut s = Server::start(bin, dir, &k.config(&more), &flags, 0)?;
        for (tls, whose, want) in [
            (&one, "its certificate", "editor"),
            (
                &two,
                "another certificate",
                "401 token bound to another client certificate",
            ),
            (&none, "no certificate", "401 token needs a client certificate"),
        ] {
            s.tls = Some(tls.clone());
            r.same(
                &format!("Keycloak: a bound token with {whose}{how}"),
                &s.verdict(&t),
                want,
            );
        }
    }
    Ok(())
}

/// oauth2-proxy in front of the server: the trusted identity header, page to sign-out.
fn proxied(r: &mut Report, k: &Keycloak, bin: &Path, proxy: &Path, dir: &Path) -> Result<(), String> {
    let port = serve::free_port()?;
    let front = format!("http://127.0.0.1:{port}");
    let auth = json!({"public_url": front, "proxy": {"trusted": ["127.0.0.0/8"]},
        "acl": [{"subject": "group:bi-team", "workspaces": "*"},
                {"subject": "group:bi-viewers", "workspaces": "*", "access": "reader"}]});
    let s = Server::start(bin, dir, &auth, &[], 0)?;
    let mut c = Command::new(proxy);
    c.args([
        "--provider",
        "oidc",
        "--client-id",
        "web",
        "--code-challenge-method",
        "S256",
    ])
    .args(["--oidc-issuer-url", &k.issuer(), "--upstream", &s.base])
    .args(["--http-address", &format!("127.0.0.1:{port}")])
    .args(["--redirect-url", &format!("{front}/oauth2/callback")])
    .args([
        "--email-domain",
        "*",
        "--cookie-secure=false",
        "--skip-provider-button",
    ])
    // without it Keycloak's own session goes on, and the next page signs the person in again
    .arg("--backend-logout-url")
    .arg(format!("{}?id_token_hint={{id_token}}", k.endpoint("logout")))
    .env("OAUTH2_PROXY_CLIENT_SECRET", &k.secret)
    .env("OAUTH2_PROXY_COOKIE_SECRET", random_hex(16)?);
    let _proxy = serve::start(&mut c, &dir.join("oauth2-proxy.log"))?;
    serve::wait_for(&format!("{front}/ping"), 30)?;
    for (user, role) in [("ana", "editor"), ("bob", "reader")] {
        let mut b = Browser::default();
        let page = b.go("GET", &format!("{front}/w/a/view/?ui=html"), "")?;
        let page = k.log_in(&mut b, &page, user)?;
        let view = page
            .body
            .find("<meta name=\"bicraft-view-id\"")
            .and_then(|at| http::attribute(page.body.get(at..)?.split('>').next()?, "content"));
        let state = b.go(
            "GET",
            &format!("{front}/w/a/view/api/state?v={}", view.unwrap_or_default()),
            "",
        )?;
        let access = serde_json::from_str::<Value>(&state.body)
            .ok()
            .and_then(|v| v.pointer("/view/role").and_then(Value::as_str).map(str::to_owned));
        r.same(
            &format!("oauth2-proxy: {user} signs in and opens the viewer"),
            &format!("{} {}", page.status, access.unwrap_or_default()),
            &format!("200 {role}"),
        );
        b.go("GET", &format!("{front}/oauth2/sign_out"), "")?;
        let after = b.go("GET", &format!("{front}/w/a/view/?ui=html"), "")?;
        r.check(
            &format!("oauth2-proxy: {user} after the sign-out gets Keycloak's sign-in page"),
            after.body.contains("kc-form-login"),
            &format!(
                "{} at {}, titled {:?}",
                after.status,
                after.url.split('?').next().unwrap_or_default(),
                after
                    .body
                    .split("<title>")
                    .nth(1)
                    .and_then(|t| t.split('<').next())
            ),
        );
    }
    let host = format!("127.0.0.1:{port}");
    let direct = http::send("GET", &s.url("/w/a/view/"), &[("Host", &host)], "", None)?;
    r.same(
        "oauth2-proxy: the server asked without the proxy's header",
        &direct.status.to_string(),
        "401",
    );
    Ok(())
}

/// Keycloak's keys changed while the server runs.
fn rotation(r: &mut Report, k: &Keycloak, s: &Server) -> Result<(), String> {
    let add = |name: &str, priority: u32| {
        let mut new = key(name, "rsa-generated", priority, json!({"algorithm": ["RS256"]}));
        new["providerType"] = json!("org.keycloak.keys.KeyProvider");
        k.admin("POST", "/bi/components", &new)
    };
    let (old, _, _) = k.direct("app", "ana")?;
    r.same("Keycloak: before the key rotation", &s.verdict(&old), "editor");
    add("rsa-2", 200)?;
    let (t, _, _) = k.direct("app", "ana")?;
    r.check(
        "Keycloak: a token signed with the new key",
        kid(&t) != kid(&old) && s.verdict(&t) == "editor",
        &s.verdict(&t),
    );
    r.same(
        "Keycloak: a token signed with the previous key, still published",
        &s.verdict(&old),
        "editor",
    );
    // a second rotation at once, the first key withdrawn: seen when the keys may be fetched again
    add("rsa-3", 300)?;
    let keys = k.admin(
        "GET",
        "/bi/components?type=org.keycloak.keys.KeyProvider",
        &Value::Null,
    )?;
    k.admin(
        "DELETE",
        &format!("/bi/components/{}", id_of(&keys, "name", "rsa-1")?),
        &Value::Null,
    )?;
    let (t, _, _) = k.direct("app", "ana")?;
    r.same(
        "Keycloak: a second new key within jwks_min_refetch_secs",
        &s.verdict(&t),
        "401 unknown signing key",
    );
    let end = Instant::now() + Duration::from_secs(40);
    while s.verdict(&t) != "editor" && Instant::now() < end {
        std::thread::sleep(Duration::from_secs(2));
    }
    r.same(
        "Keycloak: the same token after jwks_min_refetch_secs",
        &s.verdict(&t),
        "editor",
    );
    r.same(
        "Keycloak: a token signed with the withdrawn key",
        &s.verdict(&old),
        "401 unknown signing key",
    );
    Ok(())
}

/// The key a token names in its header.
pub fn kid(token: &str) -> Option<String> {
    let header = bicraft_auth::b64::decode(token.split('.').next()?)?;
    let header: Value = serde_json::from_slice(&header).ok()?;
    header["kid"].as_str().map(str::to_owned)
}
