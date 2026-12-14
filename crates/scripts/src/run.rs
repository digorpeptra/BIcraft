//! One script run: a private temporary folder with the script, BIcraft's wrapper and the input
//! tables, the user's interpreter started on it with a deadline, the data frames read back, the
//! folder removed (`docs/formats/scripts.md`, *Running*).
//!
//! Role: evaluate function

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteRows, ScriptRun};

use crate::exchange;
use crate::{Language, Settings};

/// Most bytes of the interpreter's error output kept for the error message.
const MAX_STDERR: usize = 16 * 1024;
/// Most bytes of the interpreter's standard output read (and dropped).
const MAX_STDOUT: usize = 1 << 20;

/// A folder of its own under the system's temporary folder, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Result<Self, ConnectError> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let base = std::env::temp_dir();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let mut last = None;
        for _ in 0..16 {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = base.join(format!("bicraft-script-{}-{nanos}-{n}", std::process::id()));
            match builder().create(&dir) {
                Ok(()) => return Ok(TempDir(dir)),
                Err(e) => last = Some(e),
            }
        }
        Err(io_error("create a temporary folder", last))
    }
}

/// A folder builder that gives the folder to its owner only (on Unix; Windows folders under the
/// user's temporary folder inherit its owner-only access).
fn builder() -> std::fs::DirBuilder {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut b = std::fs::DirBuilder::new();
        b.mode(0o700);
        b
    }
    #[cfg(not(unix))]
    std::fs::DirBuilder::new()
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn io_error(what: &str, e: Option<std::io::Error>) -> ConnectError {
    let why = e.map_or_else(String::new, |e| format!(": {e}"));
    ConnectError::new(ConnectErrorKind::DataSource, format!("could not {what}{why}"))
}

fn write(path: &Path, text: &str) -> Result<(), ConnectError> {
    std::fs::write(path, text).map_err(|e| io_error(&format!("write {}", path.display()), Some(e)))
}

/// The interpreter to start: the one in `home`, else the one the PATH finds.
pub fn interpreter(language: Language, home: Option<&Path>) -> Result<PathBuf, ConnectError> {
    let Some(home) = home else {
        return Ok(PathBuf::from(match language {
            Language::Python if cfg!(windows) => "python",
            Language::Python => "python3",
            Language::R => "Rscript",
        }));
    };
    let exe = if cfg!(windows) { ".exe" } else { "" };
    let candidates: Vec<PathBuf> = match language {
        Language::Python => vec![
            home.join(format!("python{exe}")),
            home.join("bin").join(format!("python3{exe}")),
            home.join("bin").join(format!("python{exe}")),
        ],
        Language::R => vec![
            home.join("bin").join(format!("Rscript{exe}")),
            home.join("bin").join("x64").join(format!("Rscript{exe}")),
            home.join(format!("Rscript{exe}")),
        ],
    };
    candidates.into_iter().find(|p| p.is_file()).ok_or_else(|| {
        ConnectError::new(
            ConnectErrorKind::Unsupported,
            format!(
                "no {} interpreter in the {} home directory {}",
                language.label(),
                language.label(),
                home.display()
            ),
        )
    })
}

/// Reads `from` to its end on a thread of its own, keeping the first `cap` bytes.
fn drain(mut from: impl Read + Send + 'static, cap: usize) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut buf = [0u8; 8192];
        while let Ok(n) = from.read(&mut buf) {
            if n == 0 {
                break;
            }
            let room = cap.saturating_sub(kept.len()).min(n);
            kept.extend_from_slice(buf.get(..room).unwrap_or_default());
        }
        kept
    })
}

/// The tail of the interpreter's error output, trimmed.
fn message(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let text = text.trim();
    if text.is_empty() {
        "(no error output)".to_string()
    } else {
        text.to_string()
    }
}

/// Runs `script` with `inputs` and reads back the data frames it leaves.
pub fn run(
    language: Language,
    settings: &Settings,
    script: &str,
    inputs: &[(String, RemoteRows)],
    caps: &ScriptRun,
) -> Result<Vec<(String, RemoteRows)>, ConnectError> {
    let dir = TempDir::new()?;
    let (script_file, wrapper_file) = match language {
        Language::Python => ("script.py", "wrapper.py"),
        Language::R => ("script.R", "wrapper.R"),
    };
    write(&dir.0.join(script_file), script)?;
    write(&dir.0.join(wrapper_file), language.wrapper())?;
    let mut list = Vec::with_capacity(inputs.len());
    for (i, (name, rows)) in inputs.iter().enumerate() {
        let file = format!("in{i}.csv");
        write(&dir.0.join(&file), &exchange::write_table(rows)?)?;
        list.push(vec![name.clone(), file]);
    }
    write(&dir.0.join("inputs.csv"), &exchange::write_records(&list))?;
    let out = dir.0.join("out");
    std::fs::create_dir(&out).map_err(|e| io_error("create the output folder", Some(e)))?;

    let exe = interpreter(language, settings.home.as_deref())?;
    let mut cmd = Command::new(&exe);
    if language == Language::Python {
        cmd.arg("-B")
            .env("PYTHONIOENCODING", "utf-8")
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env("MPLBACKEND", "Agg");
    }
    cmd.arg(dir.0.join(wrapper_file))
        .arg(&dir.0)
        .current_dir(&dir.0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| {
        let how = if settings.home.is_some() {
            format!("the {} home directory set", language.label())
        } else {
            format!("`{}` on the PATH", exe.display())
        };
        ConnectError::new(
            ConnectErrorKind::Unsupported,
            format!(
                "could not start {} ({how}): {e}; install {} or set its home directory",
                language.label(),
                language.label()
            ),
        )
    })?;
    let stdout = child.stdout.take().map(|o| drain(o, MAX_STDOUT));
    let stderr = child.stderr.take().map(|e| drain(e, MAX_STDERR));
    let limit = caps.timeout.map_or(settings.timeout, |t| t.min(settings.timeout));
    let deadline = Instant::now().checked_add(limit);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if deadline.is_some_and(|d| Instant::now() >= d) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => return Err(io_error("wait for the interpreter", Some(e))),
        }
    };
    let _ = stdout.map(std::thread::JoinHandle::join);
    let stderr = stderr.and_then(|h| h.join().ok()).unwrap_or_default();
    let Some(status) = status else {
        return Err(ConnectError::new(
            ConnectErrorKind::Limit,
            format!(
                "the {} script ran longer than {} s and was stopped",
                language.label(),
                limit.as_secs_f64()
            ),
        ));
    };
    if !status.success() {
        return Err(ConnectError::new(
            ConnectErrorKind::DataSource,
            format!("The {} script failed: {}", language.label(), message(&stderr)),
        ));
    }

    let manifest = std::fs::read_to_string(out.join("frames.csv"))
        .map_err(|e| io_error("read the data frames the script left", Some(e)))?;
    let mut frames = Vec::new();
    let mut total: u64 = 0;
    for record in exchange::read_records(&manifest, caps.max_rows)? {
        let [name, file] = record.as_slice() else {
            return Err(io_error("read the list of data frames", None));
        };
        let ok = file
            .strip_suffix(".csv")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        if !ok {
            return Err(io_error(&format!("read the data frame file `{file}`"), None));
        }
        let path = out.join(file);
        let size = std::fs::metadata(&path)
            .map_err(|e| io_error(&format!("read the data frame `{name}`"), Some(e)))?
            .len();
        total = total.saturating_add(size);
        if total > caps.max_bytes as u64 {
            return Err(ConnectError::new(
                ConnectErrorKind::Limit,
                format!(
                    "the data frames of the script take more than {} bytes",
                    caps.max_bytes
                ),
            ));
        }
        let text = std::fs::read_to_string(&path)
            .map_err(|e| io_error(&format!("read the data frame `{name}`"), Some(e)))?;
        let rows = exchange::read_table(&text, caps.max_rows)
            .map_err(|e| ConnectError::new(e.kind, format!("the data frame `{name}`: {}", e.message)))?;
        frames.push((name.clone(), rows));
    }
    exchange::restore_types(&mut frames, inputs);
    Ok(frames)
}
