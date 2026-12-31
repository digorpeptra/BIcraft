//! `cargo xtask idp-check`: BIcraft's sign-in against real identity providers run as black boxes
//! on loopback (docs/server/auth.md, "Checked against real providers"). Not part of `cargo xtask ci`.
//!
//! Role: test token (server)
//!
//! The providers are programs the caller has: `--keycloak DIR` (an unpacked Keycloak release, with
//! Java on PATH), `--dex FILE` (the `dex` binary), `--oauth2-proxy FILE` (checked in front of
//! Keycloak). One that is not named is skipped with a note; nothing is downloaded. Accounts,
//! passwords and client secrets are made for the run by the system's random generator, kept in an
//! owner-only temporary folder or a child's environment, and never printed: a failed check names
//! what was asked and the status it got, not a token.
//!
//! The clients are BIcraft's own: `bicraft_auth::signin` signs in, refreshes and polls the device
//! code; `bicraft-cli serve` is the server under test. They are linked only with the `idp`
//! feature, so the command re-runs itself as `cargo run -p xtask --features idp -- idp-check …`.

#[cfg(feature = "idp")]
mod dex;
#[cfg(feature = "idp")]
mod http;
#[cfg(feature = "idp")]
mod keycloak;
#[cfg(feature = "idp")]
mod serve;

use std::path::PathBuf;

const USAGE: &str = "\
usage: cargo xtask idp-check [--keycloak DIR] [--dex FILE] [--oauth2-proxy FILE] [--bin BICRAFT]

  --keycloak DIR       an unpacked Keycloak release (Java 21 on PATH); the certificate-bound
                       tokens also need `openssl`, the clock checks `faketime`
  --dex FILE           the dex binary
  --oauth2-proxy FILE  the oauth2-proxy binary, put in front of `serve` with Keycloak
  --bin BICRAFT        the bicraft-cli to check (default: built from this tree)

A provider that is not named is skipped with a note.
";

#[derive(Debug, Default)]
#[cfg_attr(not(feature = "idp"), allow(dead_code))]
struct Opts {
    keycloak: Option<PathBuf>,
    dex: Option<PathBuf>,
    oauth2_proxy: Option<PathBuf>,
    bin: Option<PathBuf>,
}

fn parse(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let slot = match a.as_str() {
            "--keycloak" => &mut o.keycloak,
            "--dex" => &mut o.dex,
            "--oauth2-proxy" => &mut o.oauth2_proxy,
            "--bin" => &mut o.bin,
            "-h" | "--help" => return Err(USAGE.to_owned()),
            other => return Err(format!("idp-check: unknown argument `{other}`\n\n{USAGE}")),
        };
        let path = PathBuf::from(it.next().ok_or_else(|| format!("{a} needs a path\n\n{USAGE}"))?);
        if !path.exists() {
            return Err(format!("{a}: {} does not exist", path.display()));
        }
        *slot = Some(std::path::absolute(&path).map_err(|e| format!("{}: {e}", path.display()))?);
    }
    if o.oauth2_proxy.is_some() && o.keycloak.is_none() {
        return Err(format!("--oauth2-proxy needs --keycloak\n\n{USAGE}"));
    }
    Ok(o)
}

pub fn cmd(args: &[String]) -> Result<(), String> {
    let o = parse(args)?;
    if o.keycloak.is_none() && o.dex.is_none() {
        println!("idp-check: skipped, no provider named (--keycloak DIR, --dex FILE; docs/server/auth.md)");
        return Ok(());
    }
    #[cfg(feature = "idp")]
    {
        run(&o)
    }
    #[cfg(not(feature = "idp"))]
    {
        let mut c = crate::cargo();
        c.args([
            "run",
            "--quiet",
            "-p",
            "xtask",
            "--features",
            "idp",
            "--",
            "idp-check",
        ]);
        c.args(args);
        crate::run(c, "cargo run -p xtask --features idp -- idp-check")
    }
}

/// What the checks found: one line each as they run, the failures again at the end.
#[cfg(feature = "idp")]
#[derive(Default)]
struct Report {
    passed: usize,
    failed: Vec<String>,
    skipped: Vec<String>,
}

#[cfg(feature = "idp")]
impl Report {
    fn check(&mut self, what: &str, ok: bool, got: &str) {
        if ok {
            self.passed += 1;
            println!("ok       {what}");
        } else {
            println!("FAILED   {what}: got {got}");
            self.failed.push(what.to_owned());
        }
    }

    /// `got` is exactly `want`.
    fn same(&mut self, what: &str, got: &str, want: &str) {
        self.check(what, got == want, &format!("`{got}`, expected `{want}`"));
    }

    fn skip(&mut self, what: &str, why: &str) {
        println!("skipped  {what}: {why}");
        self.skipped.push(what.to_owned());
    }
}

#[cfg(feature = "idp")]
fn run(o: &Opts) -> Result<(), String> {
    bicraft_http::install_crypto_provider();
    let bin = match &o.bin {
        Some(b) => b.clone(),
        None => {
            crate::run_cargo(&["build", "--quiet", "-p", "bicraft-cli"])?;
            let me = std::env::current_exe().map_err(|e| e.to_string())?;
            me.with_file_name(format!("bicraft-cli{}", std::env::consts::EXE_SUFFIX))
        }
    };
    let scratch = bicraft_env::scratch::Scratch::new("idp-check").map_err(|e| e.to_string())?;
    let mut r = Report::default();
    match &o.keycloak {
        Some(home) => keycloak::check(&mut r, home, &bin, o.oauth2_proxy.as_deref(), &scratch)?,
        None => r.skip("Keycloak", "no --keycloak DIR"),
    }
    match &o.dex {
        Some(dex) => dex::check(&mut r, dex, &bin, &scratch)?,
        None => r.skip("Dex", "no --dex FILE"),
    }
    println!(
        "idp-check: {} passed, {} failed, {} skipped",
        r.passed,
        r.failed.len(),
        r.skipped.len()
    );
    if r.failed.is_empty() {
        Ok(())
    } else {
        Err(format!("idp-check failed:\n  {}", r.failed.join("\n  ")))
    }
}
