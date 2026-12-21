//! The base protocol's framing over a byte stream: header lines (`Content-Length: N`), a blank
//! line, then N bytes of JSON. Hostile input is skipped, never trusted: header lines and bodies
//! are capped, a message without a usable length is dropped, and the stream ends only at its end.
//! Role: parse json (cli)

use std::io::{self, BufRead, Read, Write};

use serde_json::Value;

/// Largest body read; a longer one is read past and dropped.
pub const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;
/// Longest header line kept; the rest of a longer one is read past.
const MAX_HEADER_LINE: usize = 8 * 1024;

/// One message read from the stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// The body, read whole.
    Body(Vec<u8>),
    /// A message that could not be read, and why; the stream goes on after it.
    Skipped(String),
}

/// Reads one line, at most [`MAX_HEADER_LINE`] bytes of it kept; `None` at the end of the input.
fn header_line(r: &mut impl BufRead) -> io::Result<Option<(Vec<u8>, bool)>> {
    let mut line = Vec::new();
    let n = r
        .by_ref()
        .take(u64::try_from(MAX_HEADER_LINE).unwrap_or(u64::MAX))
        .read_until(b'\n', &mut line)?;
    if n == 0 {
        return Ok(None);
    }
    let mut long = false;
    if !line.ends_with(b"\n") && line.len() >= MAX_HEADER_LINE {
        // read past the rest of an overlong line, keeping nothing
        long = true;
        loop {
            let mut rest = Vec::new();
            let k = r
                .by_ref()
                .take(u64::try_from(MAX_HEADER_LINE).unwrap_or(u64::MAX))
                .read_until(b'\n', &mut rest)?;
            if k == 0 || rest.ends_with(b"\n") {
                break;
            }
        }
    }
    Ok(Some((line, long)))
}

/// Reads past `n` bytes; whether the input held them all.
fn skip(r: &mut impl Read, n: usize) -> io::Result<bool> {
    let want = u64::try_from(n).unwrap_or(u64::MAX);
    let got = io::copy(&mut r.take(want), &mut io::sink())?;
    Ok(got == want)
}

/// Reads the next message: `Ok(None)` at the end of the input (also inside a message).
pub fn read_message(r: &mut impl BufRead) -> io::Result<Option<Frame>> {
    let mut length: Option<usize> = None;
    let mut bad: Option<String> = None;
    let mut seen = false;
    loop {
        let Some((line, long)) = header_line(r)? else {
            return Ok(None);
        };
        if long {
            seen = true;
            bad.get_or_insert_with(|| format!("a header line is longer than {MAX_HEADER_LINE} bytes"));
            continue;
        }
        let text = String::from_utf8_lossy(&line);
        let text = text.trim_end_matches(['\r', '\n']);
        if text.is_empty() {
            if seen {
                break;
            }
            // blank lines between messages
            continue;
        }
        seen = true;
        match text.split_once(':') {
            Some((name, value)) if name.trim().eq_ignore_ascii_case("content-length") => {
                match value.trim().parse::<usize>() {
                    Ok(n) => length = Some(n),
                    Err(_) => {
                        bad.get_or_insert_with(|| {
                            format!("`Content-Length` is not a number: {:?}", value.trim())
                        });
                    }
                }
            }
            // `Content-Type` and any other header: nothing to do
            Some(_) => {}
            None => {
                bad.get_or_insert_with(|| "a header line has no `:`".to_string());
            }
        }
    }
    let Some(n) = length else {
        return Ok(Some(Frame::Skipped(
            bad.unwrap_or_else(|| "a message without `Content-Length`".to_string()),
        )));
    };
    if let Some(why) = bad {
        return Ok(skip(r, n)?.then_some(Frame::Skipped(why)));
    }
    if n > MAX_BODY_BYTES {
        return Ok(skip(r, n)?
            .then(|| Frame::Skipped(format!("a body of {n} bytes, over the {MAX_BODY_BYTES} read"))));
    }
    let mut body = Vec::new();
    r.take(u64::try_from(n).unwrap_or(u64::MAX))
        .read_to_end(&mut body)?;
    if body.len() < n {
        return Ok(None);
    }
    Ok(Some(Frame::Body(body)))
}

/// Writes one message with its header and flushes it.
pub fn write_message(w: &mut impl Write, message: &Value) -> io::Result<()> {
    let body = serde_json::to_string(message).map_err(io::Error::other)?;
    write!(w, "Content-Length: {}\r\n\r\n{body}", body.len())?;
    w.flush()
}
