//! Starts `bicraft-cli` for one example: in a folder of synthetic files, with a home folder of its
//! own, no variable of the caller's `BICRAFT_*` and a time limit.
//!
//! Role: evaluate command (cli)

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(120);

pub struct Runner {
    pub bin: PathBuf,
    /// Stands for the user's folder: settings, agents' configuration files.
    pub home: PathBuf,
}

#[derive(Debug)]
pub struct Ran {
    /// `None`: it was still serving, and stopped by the check.
    pub code: Option<i32>,
    pub out: String,
    pub err: String,
}

impl Runner {
    pub fn command(&self, dir: &Path, args: &[&str]) -> Command {
        let mut c = Command::new(&self.bin);
        c.args(args).current_dir(dir).stdin(Stdio::null());
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("BICRAFT_") {
                c.env_remove(k);
            }
        }
        for k in [
            "HOME",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "BICRAFT_SETUP_HOME",
        ] {
            c.env(k, &self.home);
        }
        for (k, sub) in [
            ("XDG_CONFIG_HOME", ".config"),
            ("XDG_STATE_HOME", ".state"),
            ("XDG_CACHE_HOME", ".cache"),
            ("XDG_DATA_HOME", ".data"),
        ] {
            c.env(k, self.home.join(sub));
        }
        c
    }

    /// Runs it to its end, or for a command that serves until it says so (its address, or that it
    /// reads its standard input).
    pub fn run(&self, dir: &Path, args: &[&str], serves: bool) -> Result<Ran, String> {
        let mut child = self
            .command(dir, args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{}: {e}", self.bin.display()))?;
        let (tx, rx) = mpsc::channel();
        let readers = [
            child.stdout.take().map(|s| read(s, true, tx.clone())),
            child.stderr.take().map(|s| read(s, false, tx)),
        ];
        let (mut out, mut err) = (String::new(), String::new());
        let start = Instant::now();
        let mut serving = false;
        // both streams closed, or a server ready
        loop {
            match rx.recv_timeout(PATIENCE.saturating_sub(start.elapsed())) {
                Ok((stdout, line)) => {
                    serving = serves && (line.contains("http://") || line.contains("on stdio"));
                    let to = if stdout { &mut out } else { &mut err };
                    to.push_str(&line);
                    to.push('\n');
                    if serving {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    stop(&mut child);
                    return Err(format!("still running after {} s", PATIENCE.as_secs()));
                }
            }
        }
        if serving {
            stop(&mut child);
            return Ok(Ran { code: None, out, err });
        }
        let status = child.wait().map_err(|e| e.to_string())?;
        for r in readers.into_iter().flatten() {
            let _ = r.join();
        }
        Ok(Ran {
            code: Some(status.code().unwrap_or(-1)),
            out,
            err,
        })
    }

    /// Starts it until a line says `ready`, and leaves it running: the child, and what it said.
    pub fn serve(&self, dir: &Path, args: &[&str], ready: &str) -> Result<(Child, String), String> {
        let mut child = self
            .command(dir, args)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{}: {e}", self.bin.display()))?;
        let (tx, rx) = mpsc::channel();
        if let Some(s) = child.stderr.take() {
            read(s, false, tx);
        }
        let (mut said, start) = (String::new(), Instant::now());
        while let Ok((_, line)) = rx.recv_timeout(PATIENCE.saturating_sub(start.elapsed())) {
            said.push_str(&line);
            said.push('\n');
            if line.contains(ready) {
                // (its later lines are read, or it would wait for room to write them)
                std::thread::spawn(move || rx.iter().for_each(drop));
                return Ok((child, said));
            }
        }
        stop(&mut child);
        Err(format!("the server did not start: {}", said.trim()))
    }

    /// Runs it; its standard output, or its error when it does not exit with 0.
    pub fn ok(&self, dir: &Path, args: &[&str]) -> Result<String, String> {
        let r = self.run(dir, args, false)?;
        match r.code {
            Some(0) => Ok(r.out),
            _ => Err(format!("bicraft-cli {}: {}", args.join(" "), r.err.trim())),
        }
    }
}

/// Our own child, by its handle.
pub fn stop(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn read(
    s: impl std::io::Read + Send + 'static,
    stdout: bool,
    tx: mpsc::Sender<(bool, String)>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut s = BufReader::new(s);
        let mut line = Vec::new();
        while s.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            let text = String::from_utf8_lossy(&line).trim_end().to_owned();
            line.clear();
            if tx.send((stdout, text)).is_err() {
                break;
            }
        }
    })
}
