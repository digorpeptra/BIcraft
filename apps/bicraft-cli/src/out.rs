//! Standard output: a reader that goes away (`| head`) ends the writing quietly, any other error is
//! said and ends the process.
//! Role: write text (cli)

use std::fmt::Arguments;
use std::io::{ErrorKind, Write as _};
use std::sync::atomic::{AtomicBool, Ordering};

/// Nobody reads any more: the rest is dropped, and the exit code stays the subcommand's.
static CLOSED: AtomicBool = AtomicBool::new(false);

/// Writes a line.
pub(crate) fn line(args: Arguments<'_>) {
    write(format!("{args}\n").as_bytes());
}

/// Writes bytes as they are.
pub(crate) fn write(bytes: &[u8]) {
    if CLOSED.load(Ordering::Relaxed) {
        return;
    }
    let mut out = std::io::stdout().lock();
    match out.write_all(bytes).and_then(|()| out.flush()) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::BrokenPipe => CLOSED.store(true, Ordering::Relaxed),
        Err(e) => {
            errln!("bicraft: can't write to stdout: {e}");
            std::process::exit(2);
        }
    }
}
