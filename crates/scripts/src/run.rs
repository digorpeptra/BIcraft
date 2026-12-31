//! One script run: a private temporary folder with the script, BIcraft's wrapper and the input
//! tables, the user's interpreter started on it with a deadline, the data frames read back, the
//! folder removed (`docs/formats/scripts.md`, *Running*). A command starts a script once
//! ([`Runs`]), and one that is stopped is stopped with the programs it started
//! ([`crate::process`]).
//!
//! Role: evaluate function

use std::hash::{DefaultHasher, Hasher};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteRows, ScriptRun};

use bicraft_env::scratch::Scratch;

use crate::exchange;
use crate::process::{Drained, Running};
use crate::{Language, Settings};

/// Most bytes of the interpreter's error output kept for the error message.
const MAX_STDERR: usize = 16 * 1024;
/// Most bytes of the interpreter's standard output read (and dropped).
const MAX_STDOUT: usize = 1 << 20;
/// How often a running script is looked at.
const LOOK_EVERY: Duration = Duration::from_millis(10);
/// How long the end of a failed script's error output is waited for: a program it left may hold
/// the output open for as long as it runs.
const LAST_WORDS: Duration = Duration::from_millis(500);

/// The scripts one command ran, each with what it left, so that the evaluations of a command
/// (the rows, then the rows with their nested values named, the reasons of an error) start a
/// script once: it may write files or call a service. A script that failed or was stopped is
/// not started again either. Two scripts are the same run when their language, their text and
/// their input tables are.
#[derive(Debug, Default)]
pub struct Runs(Mutex<Vec<Arc<Run>>>);

/// The language, the script and the input tables, as two hashes of them.
type Key = (Language, u64, u64);

#[derive(Debug)]
struct Run {
    key: Key,
    /// The folder with what the script left, or why it left nothing. Whoever asks for a script
    /// that runs waits for it here.
    left: OnceLock<Result<Scratch, ConnectError>>,
}

impl Runs {
    /// The run of `key`, started by whoever asks for it first.
    fn of(&self, key: Key) -> Arc<Run> {
        let mut runs = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(run) = runs.iter().find(|r| r.key == key) {
            return Arc::clone(run);
        }
        let run = Arc::new(Run {
            key,
            left: OnceLock::new(),
        });
        runs.push(Arc::clone(&run));
        run
    }
}

/// Two hashes of the texts a run depends on.
struct Asked(DefaultHasher, DefaultHasher);

impl Asked {
    fn new() -> Self {
        let mut second = DefaultHasher::new();
        second.write_u8(1);
        Asked(DefaultHasher::new(), second)
    }

    fn text(&mut self, t: &str) {
        for h in [&mut self.0, &mut self.1] {
            h.write_usize(t.len());
            h.write(t.as_bytes());
        }
    }

    fn key(&self, language: Language) -> Key {
        (language, self.0.finish(), self.1.finish())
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

/// Runs `script` with `inputs`, unless `runs` holds that run already, and reads back the data
/// frames it leaves.
pub fn run(
    runs: &Runs,
    language: Language,
    settings: &Settings,
    script: &str,
    inputs: &[(String, RemoteRows)],
    caps: &ScriptRun,
) -> Result<Vec<(String, RemoteRows)>, ConnectError> {
    let dir = Scratch::new("script").map_err(|e| io_error("create a temporary folder", Some(e)))?;
    let (script_file, wrapper_file) = match language {
        Language::Python => ("script.py", "wrapper.py"),
        Language::R => ("script.R", "wrapper.R"),
    };
    let mut asked = Asked::new();
    asked.text(script);
    write(&dir.join(script_file), script)?;
    write(&dir.join(wrapper_file), language.wrapper())?;
    let mut list = Vec::with_capacity(inputs.len());
    for (i, (name, rows)) in inputs.iter().enumerate() {
        let file = format!("in{i}.csv");
        let text = exchange::write_table(rows)?;
        asked.text(name);
        asked.text(&text);
        write(&dir.join(&file), &text)?;
        list.push(vec![name.clone(), file]);
    }
    write(&dir.join("inputs.csv"), &exchange::write_records(&list))?;
    let run = runs.of(asked.key(language));
    let left = run
        .left
        .get_or_init(|| start(language, settings, &dir.join(wrapper_file), &dir, caps).map(|()| dir));
    match left {
        Ok(dir) => read(dir, inputs, caps),
        Err(e) => Err(e.clone()),
    }
}

/// Starts the interpreter on the folder `dir` and waits for its end, the run's limit or the end
/// of the command it is for, whichever comes first.
fn start(
    language: Language,
    settings: &Settings,
    wrapper: &Path,
    dir: &Path,
    caps: &ScriptRun,
) -> Result<(), ConnectError> {
    std::fs::create_dir(dir.join("out")).map_err(|e| io_error("create the output folder", Some(e)))?;
    let exe = interpreter(language, settings.home.as_deref())?;
    let mut cmd = Command::new(&exe);
    if language == Language::Python {
        cmd.arg("-B")
            .env("PYTHONIOENCODING", "utf-8")
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env("MPLBACKEND", "Agg");
    }
    cmd.arg(wrapper)
        .arg(dir)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut running = Running::start(&mut cmd).map_err(|e| {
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
    // read to their end, whoever holds them, and never waited for: a program the script left
    // may write there for as long as it runs
    let _ = running.stdout().map(|o| Drained::new(o, MAX_STDOUT));
    let stderr = running.stderr().map(|e| Drained::new(e, MAX_STDERR));
    let limit = caps.timeout.map_or(settings.timeout, |t| t.min(settings.timeout));
    let deadline = Instant::now().checked_add(limit);
    let status = loop {
        match running.ended() {
            Ok(Some(s)) => break s,
            // (dropping `running` stops the script and what it started)
            Ok(None) if bicraft_env::deadline::passed() => {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("the {} script was stopped with its command", language.label()),
                ));
            }
            Ok(None) if deadline.is_some_and(|d| Instant::now() >= d) => {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!(
                        "the {} script ran longer than {} s and was stopped",
                        language.label(),
                        limit.as_secs_f64()
                    ),
                ));
            }
            Ok(None) => std::thread::sleep(LOOK_EVERY),
            Err(e) => return Err(io_error("wait for the interpreter", Some(e))),
        }
    };
    if !status.success() {
        let said = stderr.map(|e| e.within(LAST_WORDS)).unwrap_or_default();
        return Err(ConnectError::new(
            ConnectErrorKind::DataSource,
            format!("The {} script failed: {}", language.label(), message(&said)),
        ));
    }
    Ok(())
}

/// The data frames a script left in its folder `dir`.
fn read(
    dir: &Path,
    inputs: &[(String, RemoteRows)],
    caps: &ScriptRun,
) -> Result<Vec<(String, RemoteRows)>, ConnectError> {
    let out = dir.join("out");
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
