//! The programs `cargo xtask idp-check` runs: `bicraft-cli serve` under one configuration, the
//! providers, and what the checks ask the server.
//!
//! Role: serve workspace (test)

use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use bicraft_auth::signin::{Client, Endpoints};
use serde_json::{Value, json};

use super::http::{self, Browser, Page, Reply, Tls};
use crate::deploy::client::PROTOCOL;

/// A child process, killed with those it started when the checks end (`kc.sh` leaves its Java
/// process behind when it alone is killed).
pub struct Running(Child);

impl Running {
    fn spawn(command: &mut Command) -> std::io::Result<Running> {
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(command, 0);
        command.spawn().map(Running)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let id = self.0.id();
        let mut kill = if cfg!(windows) {
            let mut c = Command::new("taskkill");
            c.args(["/T", "/F", "/PID", &id.to_string()]);
            c
        } else {
            let mut c = Command::new("kill");
            c.args(["-KILL", "--", &format!("-{id}")]);
            c
        };
        let _ = kill.stdout(Stdio::null()).stderr(Stdio::null()).status();
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts a provider, its output in `log` (kept in the run's folder, never printed).
pub fn start(command: &mut Command, log: &Path) -> Result<Running, String> {
    let file = std::fs::File::create(log).map_err(|e| format!("{}: {e}", log.display()))?;
    let copy = file.try_clone().map_err(|e| e.to_string())?;
    let name = command.get_program().to_string_lossy().into_owned();
    Running::spawn(command.stdin(Stdio::null()).stdout(file).stderr(copy)).map_err(|e| format!("{name}: {e}"))
}

/// Waits until `url` answers 200.
pub fn wait_for(url: &str, secs: u64) -> Result<(), String> {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if http::send("GET", url, &[], "", None).is_ok_and(|r| r.status == 200) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err(format!("{url} did not answer within {secs} s"))
}

/// A loopback port free now.
pub fn free_port() -> Result<u16, String> {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .map_err(|e| e.to_string())
}

/// Whether a program answers on PATH.
pub fn installed(program: &str, arg: &str) -> bool {
    Command::new(program)
        .arg(arg)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// `bicraft-cli serve` with one empty workspace, `a`.
pub struct Server {
    _child: Running,
    /// `http://127.0.0.1:<port>`, or `https://`.
    pub base: String,
    pub tls: Option<Tls>,
}

impl Server {
    /// Starts it with the configuration `auth` and more flags; `clock` seconds ahead of the real
    /// clock when not 0 (through `faketime`).
    pub fn start(bin: &Path, dir: &Path, auth: &Value, flags: &[&str], clock: i64) -> Result<Server, String> {
        Self::start_trusting(bin, dir, auth, flags, clock, None)
    }

    /// [`Server::start`] with `BICRAFT_CA_FILE` naming `ca`.
    pub fn start_trusting(
        bin: &Path,
        dir: &Path,
        auth: &Value,
        flags: &[&str],
        clock: i64,
        ca: Option<&Path>,
    ) -> Result<Server, String> {
        let name = bicraft_auth::tokens::random_hex(8)?;
        let root = dir.join(format!("root-{name}"));
        std::fs::create_dir_all(root.join("a")).map_err(|e| e.to_string())?;
        let config = dir.join(format!("auth-{name}.json"));
        std::fs::write(&config, auth.to_string()).map_err(|e| e.to_string())?;
        let mut c = if clock == 0 {
            Command::new(bin)
        } else {
            let mut c = Command::new("faketime");
            c.args(["-f", &format!("{clock:+}s")]).arg(bin);
            c
        };
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("BICRAFT_") {
                c.env_remove(&k);
            }
        }
        if let Some(ca) = ca {
            c.env(bicraft_env::authority::CA_FILE, ca);
        }
        c.args(["serve", "--listen", "127.0.0.1:0", "--root"])
            .arg(&root)
            .arg("--auth-config")
            .arg(&config)
            .args(flags)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut child = Running::spawn(&mut c).map_err(|e| format!("bicraft-cli serve: {e}"))?;
        let err = child.0.stderr.take().ok_or("no standard error")?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        });
        let end = Instant::now() + Duration::from_secs(60);
        let mut said = Vec::new();
        while let Ok(line) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
            let base = line.split_whitespace().find_map(|w| {
                let w = w.trim_start_matches(['(', '`']);
                let at = w.find("://127.0.0.1:")? + 3;
                let host = w.get(at..)?.split(['/', ',', ';', '`', ')']).next()?;
                let port: u16 = host.rsplit(':').next()?.parse().ok()?;
                let scheme = if w.starts_with("https") { "https" } else { "http" };
                (line.contains("/w/")).then(|| format!("{scheme}://127.0.0.1:{port}"))
            });
            if let Some(base) = base {
                return Ok(Server {
                    _child: child,
                    base,
                    tls: None,
                });
            }
            said.push(line);
        }
        Err(format!("bicraft-cli serve did not start: {}", said.join(" | ")))
    }

    /// A browser signed in to the viewer by a login link made with `token`; the status of its page.
    pub fn viewer_login(&self, token: &str) -> Result<(Browser, u16), String> {
        let bearer = format!("Bearer {token}");
        let link = http::send(
            "POST",
            &self.url("/w/a/view/login"),
            &[("Authorization", &bearer)],
            "",
            None,
        )?;
        let mut b = Browser::default();
        let page = b.go("GET", link.json()["url"].as_str().ok_or("no login link")?, "")?;
        Ok((b, page.status))
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// `tools/list` on workspace `a` with a bearer token (empty: none).
    pub fn list(&self, token: &str) -> Result<Reply, String> {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {"_meta": {
            "io.modelcontextprotocol/protocolVersion": PROTOCOL,
            "io.modelcontextprotocol/clientCapabilities": {}}}})
        .to_string();
        let bearer = format!("Bearer {token}");
        let mut headers = vec![
            http::JSON,
            ("Accept", "application/json"),
            ("MCP-Protocol-Version", PROTOCOL),
            ("Mcp-Method", "tools/list"),
        ];
        if !token.is_empty() {
            headers.push(("Authorization", &bearer));
        }
        http::send("POST", &self.url("/w/a/mcp"), &headers, &body, self.tls.as_ref())
    }

    /// What the server makes of a token: `editor` or `reader` (whether `save` is offered), else
    /// the status and the challenge's description.
    pub fn verdict(&self, token: &str) -> String {
        let r = match self.list(token) {
            Ok(r) => r,
            Err(e) => return e,
        };
        if r.status == 200 {
            let saves = r
                .json()
                .pointer("/result/tools")
                .and_then(Value::as_array)
                .is_some_and(|t| {
                    t.iter()
                        .any(|t| t.get("name").and_then(Value::as_str) == Some("save"))
                });
            return if saves { "editor" } else { "reader" }.into();
        }
        let challenge = r.header("www-authenticate").unwrap_or_default();
        let why = attribute_of(challenge, "error_description");
        format!("{} {}", r.status, why.unwrap_or_default())
            .trim_end()
            .to_owned()
    }
}

/// `name="…"` in a challenge.
pub fn attribute_of(challenge: &str, name: &str) -> Option<String> {
    let at = challenge.find(&format!("{name}=\""))? + name.len() + 2;
    Some(challenge.get(at..)?.split('"').next()?.to_owned())
}

/// The public client `id` of a provider, from its discovery document, as BIcraft's own sign-in
/// uses it.
pub fn client(issuer: &str, id: &str, scopes: &[&str]) -> Result<Client, String> {
    let doc = http::send(
        "GET",
        &format!("{issuer}/.well-known/openid-configuration"),
        &[],
        "",
        None,
    )?
    .json();
    let at = |k: &str| doc.get(k).and_then(Value::as_str).map(str::to_owned);
    Client::new(
        Endpoints {
            authorize: at("authorization_endpoint").ok_or("no authorization endpoint")?,
            token: at("token_endpoint").ok_or("no token endpoint")?,
            device: at("device_authorization_endpoint"),
        },
        id,
        scopes.iter().map(|s| (*s).to_owned()).collect(),
    )
}

/// A sign-in in the browser with BIcraft's client: `user` walks the provider's pages from the
/// authorization URL to the one BIcraft shows at the end.
pub fn sign_in(
    client: &Client,
    browser: &mut Browser,
    user: impl FnOnce(&mut Browser, Page) -> Result<Page, String> + Send,
) -> Result<bicraft_auth::signin::Tokens, String> {
    let flow = bicraft_auth::signin::BrowserFlow::start(client).map_err(|e| e.to_string())?;
    let url = flow.authorize_url.clone();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        let cancel = &cancel;
        let walk = s.spawn(move || {
            let r = browser.go("GET", &url, "").and_then(|p| user(browser, p));
            if !r.as_ref().is_ok_and(|p| p.body.contains("BIcraft")) {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            r
        });
        let tokens = flow.finish(client, Instant::now() + Duration::from_secs(60), cancel);
        let page = walk.join().map_err(|_| "the browser stopped")??;
        tokens.map_err(|e| format!("{e} (the browser stopped on a page answering {})", page.status))
    })
}
