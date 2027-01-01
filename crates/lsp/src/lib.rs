//! L6 language server for the text files of a Power BI project (`bicraft-cli lsp`): the Language
//! Server Protocol over a byte stream (stdio), for `.tmdl` files of a `*.SemanticModel/definition/`
//! folder, `.dax` query and expression files and `.m` / `.pq` Power Query files. It publishes
//! diagnostics and answers completion, hover, signature help, go to definition, references, rename,
//! document symbols, quick fixes and formatting from the checks the app runs on the same text,
//! against the model of the project around each file with the editor's unsaved TMDL or
//! `model.bim` buffers in place, and reads it again when its files change outside the editor. It reads only that
//! project's model folder (the opened files come from the client), writes no file (a rename or a
//! quick fix is an edit the editor applies), opens no network connection, and never panics on what
//! it reads. How each answer is found: `docs/dev/lsp.md`.
//! Role: serve dax-expression m-expression tmdl (cli)
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

mod actions;
mod bim;
mod embedded;
mod features;
mod frame;
mod function_params;
mod functions;
mod outline;
mod position;
mod project;
mod refs;
mod rename;
mod server;

use std::io::{self, BufRead, Write};

pub use frame::{Frame, MAX_BODY_BYTES, read_message, write_message};
pub use project::model_arg;
pub use server::{Options, Server, path_uri, uri_path};

/// Runs a server over `input` and `output` until the client sends `exit` or the input ends.
/// Returns whether the session ended cleanly (`shutdown` then `exit`). A message that cannot be
/// read is skipped with a line on `log`; one that is not JSON gets the protocol's parse error. A
/// TMDL file that cannot be formatted gets no edit and its reason goes to `log`.
pub fn serve(
    input: impl BufRead,
    mut output: impl Write,
    options: Options,
    log: &mut impl Write,
) -> io::Result<bool> {
    let mut input = input;
    let mut server = Server::new(options);
    while let Some(frame) = read_message(&mut input)? {
        match frame {
            Frame::Skipped(why) => {
                // the log is best effort: a closed stderr never stops the server
                let _ = writeln!(log, "bicraft-lsp: message skipped: {why}");
            }
            Frame::Body(body) => {
                for m in server.handle(&body) {
                    write_message(&mut output, &m)?;
                }
                for line in server.take_log() {
                    let _ = writeln!(log, "bicraft-lsp: {line}");
                }
            }
        }
        if let Some(clean) = server.exited() {
            return Ok(clean);
        }
    }
    Ok(false)
}
