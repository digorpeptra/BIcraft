//! The examples that need a server: `bicraft-cli serve …` started as the document writes it, on free ports of
//! this computer, and the `curl` lines that follow it, sent there with a token of their reader.
//!
//! Role: evaluate command (server)

use std::path::Path;
use std::process::{Child, Command};

use super::run::{Runner, stop};
use super::shell::{self, Word};

/// The files the examples give a server, which the fixture writes.
pub const TOKENS: &str = "tokens.json";
pub const SECRET: &str = "embed.secret";
/// The token of every reader the examples name, beside [`TOKENS`].
pub const TOKEN: &str = "token.txt";

/// The address a server has when the example gives none, and that of its figures.
const LISTENS: &str = "http://127.0.0.1:7878";
const COUNTS: &str = "http://127.0.0.1:9090";

pub struct Served {
    child: Child,
    address: String,
    metrics: Option<String>,
}

impl Drop for Served {
    fn drop(&mut self) {
        stop(&mut self.child);
    }
}

/// The arguments of a `bicraft-cli serve` line, its addresses made free ports of this computer. `Err`: what the
/// line needs that a check has not.
pub fn arguments(words: &[Word]) -> Result<Vec<String>, &'static str> {
    let mut out: Vec<String> = Vec::new();
    let mut it = words.iter().skip(1).map(|w| w.text.as_str());
    let mut listens = false;
    while let Some(w) = it.next() {
        match w {
            "--oidc-issuer" => return Err("an identity provider"),
            "--tls-cert" => return Err("a certificate"),
            "--listen" | "--metrics-listen" => {
                listens |= w == "--listen";
                it.next();
                out.extend([w.to_owned(), "127.0.0.1:0".to_owned()]);
            }
            _ if w.starts_with('/') => return Err("files of the machine"),
            _ => out.push(w.to_owned()),
        }
    }
    if !listens {
        out.extend(["--listen".to_owned(), "127.0.0.1:0".to_owned()]);
    }
    Ok(out)
}

/// Starts it in `dir`, until it has said its addresses.
pub fn start(run: &Runner, dir: &Path, args: &[String]) -> Result<Served, String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let counts = args.contains(&"--metrics-listen");
    let last = if counts {
        "metrics at http://"
    } else {
        "files at http://"
    };
    let (child, said) = run.serve(dir, &args, last)?;
    let found = |before: &str| -> Option<String> {
        let (_, rest) = said.split_once(before)?;
        let end = rest.find('/').unwrap_or(rest.len());
        Some(format!("http://{}", rest.get(..end)?))
    };
    let (address, metrics) = (found("files at http://"), found("metrics at http://"));
    let served = Served {
        child,
        address: address.unwrap_or_default(),
        metrics,
    };
    match served.address.is_empty() {
        true => Err(format!("the server says no address: {said}")),
        false => Ok(served),
    }
}

/// What a `curl` line writes under itself or after it: `# ok`, `# {"url": …}`.
pub fn answer(text: &str, under: Option<&str>) -> Option<String> {
    let after = text.rsplit_once(" # ").map(|(_, a)| a.trim());
    // a sentence says what it is, not what it prints
    let one = after.filter(|a| !a.contains(' '));
    let json = under
        .and_then(|u| u.trim().strip_prefix("# "))
        .filter(|u| u.starts_with('{'));
    json.or(one).map(str::to_owned)
}

impl Served {
    /// Sends a `curl` line to this server; what it answers.
    pub fn ask(&self, dir: &Path, text: &str) -> Result<String, String> {
        let token = std::fs::read_to_string(dir.join(TOKEN)).map_err(|e| format!("{TOKEN}: {e}"))?;
        let here = |w: &Word| {
            let w = w
                .text
                .replace(LISTENS, &self.address)
                .replace("$TOKEN", token.trim());
            match &self.metrics {
                Some(m) => w.replace(COUNTS, m),
                None => w,
            }
        };
        let line = shell::parse(text)?;
        let args: Vec<String> = line.words.iter().skip(1).map(here).collect();
        let out = Command::new("curl")
            .args([
                "--silent",
                "--show-error",
                "--fail-with-body",
                "--max-time",
                "60",
                "--noproxy",
                "*",
            ])
            .args(&args)
            .current_dir(dir)
            .output()
            .map_err(|e| format!("curl: {e}"))?;
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        match out.status.success() {
            true => Ok(said),
            false => Err(format!("{}{said}", String::from_utf8_lossy(&out.stderr))),
        }
    }
}

/// Whether the line is sent to a server of this computer.
pub fn is_here(text: &str) -> bool {
    text.contains(LISTENS) || text.contains(COUNTS)
}
