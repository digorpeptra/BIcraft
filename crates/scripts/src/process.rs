//! The interpreter of a script and the programs it started, stopped together; its output, read
//! without waiting for whoever still holds it (`docs/formats/scripts.md`, *Running*).
//!
//! Role: run function
//!
//! On Linux and macOS the interpreter leads a process group of its own, which its programs belong
//! to unless they leave it: the group is ended at once. A group of its own no longer hears the
//! Ctrl+C typed at BIcraft's, so a small shell waits beside it for BIcraft's end, however it
//! comes, and ends the group then. On Windows the interpreter is put in a job object, which holds every
//! program started from it, whoever started it, and which the system ends when BIcraft does; `taskkill /T`
//! also ends those below the interpreter, for one started before the job held it, or where a job is refused.

use std::io::{self, Read};
use std::process::{Child, ChildStderr, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// How long Windows' `taskkill` may take.
#[cfg(windows)]
const TASKKILL: Duration = Duration::from_secs(2);

/// A started interpreter, stopped with the programs it started when dropped before its end.
#[derive(Debug)]
pub(crate) struct Running {
    child: Child,
    ended: bool,
    #[cfg(unix)]
    guard: Option<Child>,
    #[cfg(windows)]
    job: Option<win32job::Job>,
}

impl Running {
    pub(crate) fn start(command: &mut Command) -> io::Result<Self> {
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(command, 0);
        let child = command.spawn()?;
        Ok(Self {
            #[cfg(unix)]
            guard: guard(child.id()),
            #[cfg(windows)]
            job: job(&child),
            child,
            ended: false,
        })
    }

    pub(crate) fn stdout(&mut self) -> Option<ChildStdout> {
        self.child.stdout.take()
    }

    pub(crate) fn stderr(&mut self) -> Option<ChildStderr> {
        self.child.stderr.take()
    }

    /// How the interpreter ended, once it has. The programs it left go on: it ended by itself.
    pub(crate) fn ended(&mut self) -> io::Result<Option<ExitStatus>> {
        let status = self.child.try_wait()?;
        self.ended |= status.is_some();
        #[cfg(windows)]
        if self.ended
            && let Some(job) = self.job.take()
        {
            // a job without this limit lets go of what it holds when it is closed
            let _ = job.set_extended_limit_info(&win32job::ExtendedLimitInfo::new());
        }
        Ok(status)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // before the group: it must not outlive the number it would end
        #[cfg(unix)]
        if let Some(mut g) = self.guard.take() {
            let _ = g.kill();
            let _ = g.wait();
        }
        if !self.ended {
            // (while the interpreter is not waited for, its number is nobody else's)
            end_tree(self.child.id());
            #[cfg(windows)]
            drop(self.job.take());
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Ends the process group `id` leads.
#[cfg(unix)]
fn end_tree(id: u32) {
    if let Some(group) = i32::try_from(id).ok().and_then(rustix::process::Pid::from_raw) {
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
    }
}

/// A job object that holds `child` and what it starts, and ends them all when it is closed, by us or by
/// the system once BIcraft is gone.
#[cfg(windows)]
fn job(child: &Child) -> Option<win32job::Job> {
    use std::os::windows::io::AsRawHandle as _;
    let mut limits = win32job::ExtendedLimitInfo::new();
    limits.limit_kill_on_job_close();
    let job = win32job::Job::create_with_limit_info(&limits).ok()?;
    job.assign_process(child.as_raw_handle() as isize).ok()?;
    Some(job)
}

/// Ends the process `id` and those below it.
#[cfg(windows)]
fn end_tree(id: u32) {
    // the system's own, never one of the folder BIcraft runs in
    let Some(root) = std::env::var_os("SystemRoot") else {
        return;
    };
    let exe = std::path::Path::new(&root).join("System32").join("taskkill.exe");
    let started = Command::new(exe)
        .args(["/T", "/F", "/PID", &id.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut kill) = started else { return };
    let until = std::time::Instant::now() + TASKKILL;
    while matches!(kill.try_wait(), Ok(None)) {
        if std::time::Instant::now() >= until {
            let _ = kill.kill();
            let _ = kill.wait();
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(not(any(unix, windows)))]
fn end_tree(_: u32) {}

/// A shell that ends the group of `id` once BIcraft is gone: nothing is written to its input,
/// which closes then.
#[cfg(unix)]
fn guard(id: u32) -> Option<Child> {
    let mut sh = Command::new("/bin/sh");
    std::os::unix::process::CommandExt::process_group(&mut sh, 0);
    sh.args(["-c", "read -r _; kill -s KILL -- \"-$1\"", "sh", &id.to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()
}

/// An output read to its end on a thread of its own, its first bytes kept.
pub(crate) struct Drained {
    kept: Arc<Mutex<Vec<u8>>>,
    end: Receiver<()>,
}

impl Drained {
    /// Reads `from`, keeping its first `cap` bytes.
    pub(crate) fn new(mut from: impl Read + Send + 'static, cap: usize) -> Self {
        let kept = Arc::new(Mutex::new(Vec::new()));
        let (at_end, end) = sync_channel::<()>(1);
        let to = Arc::clone(&kept);
        let read = move || {
            // (dropped at the end of the output: whoever waits is told)
            let _at_end = at_end;
            let mut buf = [0u8; 8192];
            while let Ok(n) = from.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut kept = to.lock().unwrap_or_else(PoisonError::into_inner);
                let room = cap.saturating_sub(kept.len()).min(n);
                kept.extend_from_slice(buf.get(..room).unwrap_or_default());
            }
        };
        // (without a thread the output closes unread, and the script writes to nobody)
        let _ = bicraft_env::threads::let_go(std::thread::Builder::new(), read);
        Self { kept, end }
    }

    /// What was read by the output's end, waited for no longer than `wait`.
    pub(crate) fn within(self, wait: Duration) -> Vec<u8> {
        let _ = self.end.recv_timeout(wait);
        std::mem::take(&mut *self.kept.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A script ends when BIcraft does, however that comes: the shell beside it reads the end of
    /// a pipe that BIcraft alone holds.
    #[test]
    fn a_script_ends_with_bicraft() {
        let mut running = Running::start(Command::new("sleep").arg("30")).unwrap();
        assert!(running.ended().unwrap().is_none());
        // what the system does with the pipes of a process that is gone
        drop(running.guard.as_mut().unwrap().stdin.take());
        let begun = std::time::Instant::now();
        while running.ended().unwrap().is_none() {
            assert!(begun.elapsed() < Duration::from_secs(10), "it runs on");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
