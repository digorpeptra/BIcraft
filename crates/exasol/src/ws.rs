//! The WebSocket protocol (RFC 6455) as Exasol's client API uses it: the opening handshake
//! (`GET /` with `Upgrade: websocket`, the server's `Sec-WebSocket-Accept` checked against the
//! key sent, §4.1), then messages in frames (§5): the client masks every frame it sends, the
//! server masks none; a message is one frame or a first frame and its continuations; a ping is
//! answered with a pong of the same payload, a pong (Exasol's heartbeat during a long statement)
//! is skipped, a close ends the connection.
//!
//! Everything the server sends is bounded: the handshake's answer ([`MAX_HANDSHAKE`]), each
//! message ([`read_message`]'s cap, over all its fragments), the control frames between two
//! messages ([`MAX_CONTROL`]). Frames with reserved bits, unknown opcodes, masked server frames,
//! fragmented or oversized control frames and text that is not UTF-8 are protocol errors. The
//! server side ([`read_frame`] with masked frames required, [`frame`] unmasked) serves the
//! tests' fake server.
//!
//! Role: parse connector

use std::io::{BufRead, Read, Write};

use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;

/// Longest handshake answer read (status line and headers).
pub const MAX_HANDSHAKE: usize = 16 << 10;
/// Most control frames (pings, pongs) read while waiting for one message.
pub const MAX_CONTROL: usize = 100_000;
/// The GUID RFC 6455 appends to the key (§1.3).
pub const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

pub mod op {
    pub const CONTINUATION: u8 = 0x0;
    pub const TEXT: u8 = 0x1;
    pub const BINARY: u8 = 0x2;
    pub const CLOSE: u8 = 0x8;
    pub const PING: u8 = 0x9;
    pub const PONG: u8 = 0xA;
}

/// A frame read from the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub fin: bool,
    pub opcode: u8,
    /// Unmasked.
    pub payload: Vec<u8>,
}

/// A whole message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    Text(String),
    Binary(Vec<u8>),
}

/// `Sec-WebSocket-Accept` for `key` (§4.2.2): base64 of the SHA-1 of the key and [`GUID`].
pub fn accept_of(key: &str) -> String {
    let d = aws_lc_rs::digest::digest(
        &aws_lc_rs::digest::SHA1_FOR_LEGACY_USE_ONLY,
        format!("{key}{GUID}").as_bytes(),
    );
    B64.encode(d.as_ref())
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut b = [0u8; N];
    SystemRandom::new()
        .fill(&mut b)
        .map_err(|_| "no random bytes from the system".to_string())?;
    Ok(b)
}

/// A fresh `Sec-WebSocket-Key`: base64 of 16 random bytes.
pub fn new_key() -> Result<String, String> {
    Ok(B64.encode(random::<16>()?))
}

/// The opening request for `host_header` (`host:port`) and `key`.
pub fn request(host_header: &str, key: &str) -> String {
    format!(
        "GET / HTTP/1.1\r\nHost: {host_header}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    )
}

/// Reads the head of an HTTP message (up to the empty line), at most [`MAX_HANDSHAKE`] bytes:
/// its lines without their ends.
pub fn read_head(r: &mut impl BufRead) -> Result<Vec<String>, String> {
    let mut lines = Vec::new();
    let mut total = 0usize;
    loop {
        let mut line = Vec::new();
        let n = r
            .by_ref()
            .take((MAX_HANDSHAKE.saturating_sub(total) + 1) as u64)
            .read_until(b'\n', &mut line)
            .map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("the connection closed during the WebSocket handshake".into());
        }
        total = total.saturating_add(n);
        if total > MAX_HANDSHAKE || line.last() != Some(&b'\n') {
            return Err("the WebSocket handshake's answer is too long".into());
        }
        let text = String::from_utf8_lossy(&line);
        let text = text.trim_end_matches(['\r', '\n']);
        if text.is_empty() {
            return Ok(lines);
        }
        lines.push(text.to_string());
    }
}

/// The value of header `name` (any case) among `lines` (the first is the status line).
pub fn header<'a>(lines: &'a [String], name: &str) -> Option<&'a str> {
    lines.iter().skip(1).find_map(|l| {
        let (n, v) = l.split_once(':')?;
        n.trim().eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

/// Checks the server's answer to the opening request sent with `key` (§4.1, the client's
/// checks): status 101, `Upgrade: websocket`, `Connection: upgrade`, the right accept value.
pub fn check_answer(lines: &[String], key: &str) -> Result<(), String> {
    let status = lines.first().map(String::as_str).unwrap_or_default();
    let mut parts = status.split_whitespace();
    let (version, code) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    if !version.starts_with("HTTP/1.") || code != "101" {
        return Err(format!(
            "the server did not open a WebSocket connection (`{}`)",
            status.chars().take(80).collect::<String>()
        ));
    }
    if !header(lines, "Upgrade").is_some_and(|v| v.eq_ignore_ascii_case("websocket")) {
        return Err("the server's answer has no `Upgrade: websocket`".into());
    }
    if !header(lines, "Connection")
        .is_some_and(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case("upgrade")))
    {
        return Err("the server's answer has no `Connection: Upgrade`".into());
    }
    if header(lines, "Sec-WebSocket-Accept") != Some(accept_of(key).as_str()) {
        return Err("the server's Sec-WebSocket-Accept does not match the key sent".into());
    }
    if header(lines, "Sec-WebSocket-Extensions").is_some_and(|v| !v.is_empty()) {
        return Err("the server chose a WebSocket extension that was not asked for".into());
    }
    Ok(())
}

/// A frame: masked with `mask` (a client's), or not (a server's).
pub fn frame(opcode: u8, fin: bool, payload: &[u8], mask: Option<[u8; 4]>) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 14);
    out.push(if fin { 0x80 } else { 0 } | (opcode & 0x0F));
    let m = if mask.is_some() { 0x80 } else { 0 };
    let len = payload.len();
    if len < 126 {
        out.push(m | len as u8);
    } else if let Ok(l) = u16::try_from(len) {
        out.push(m | 126);
        out.extend_from_slice(&l.to_be_bytes());
    } else {
        out.push(m | 127);
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }
    match mask {
        Some(k) => {
            out.extend_from_slice(&k);
            out.extend(payload.iter().zip(k.iter().cycle()).map(|(b, k)| b ^ k));
        }
        None => out.extend_from_slice(payload),
    }
    out
}

/// A client frame, masked with a fresh random key.
pub fn client_frame(opcode: u8, payload: &[u8]) -> Result<Vec<u8>, String> {
    Ok(frame(opcode, true, payload, Some(random::<4>()?)))
}

fn read_exact(r: &mut impl Read, buf: &mut [u8]) -> Result<(), std::io::Error> {
    r.read_exact(buf)
}

/// Reads one frame of at most `max_payload` bytes. `masked`: whether the frames must be masked
/// (a server reading a client) or must not be (a client reading a server).
pub fn read_frame(r: &mut impl Read, max_payload: usize, masked: bool) -> Result<Frame, FrameError> {
    let mut head = [0u8; 2];
    read_exact(r, &mut head).map_err(FrameError::Io)?;
    let [b0, b1] = head;
    if b0 & 0x70 != 0 {
        return Err(FrameError::Protocol("a frame with reserved bits set".into()));
    }
    let (fin, opcode) = (b0 & 0x80 != 0, b0 & 0x0F);
    if !matches!(opcode, 0x0..=0x2 | 0x8..=0xA) {
        return Err(FrameError::Protocol(format!(
            "a frame of unknown opcode {opcode}"
        )));
    }
    if (b1 & 0x80 != 0) != masked {
        return Err(FrameError::Protocol(if masked {
            "an unmasked client frame".into()
        } else {
            "a masked server frame".into()
        }));
    }
    let len = match b1 & 0x7F {
        126 => {
            let mut l = [0u8; 2];
            read_exact(r, &mut l).map_err(FrameError::Io)?;
            u64::from(u16::from_be_bytes(l))
        }
        127 => {
            let mut l = [0u8; 8];
            read_exact(r, &mut l).map_err(FrameError::Io)?;
            u64::from_be_bytes(l)
        }
        n => u64::from(n),
    };
    let control = opcode >= 0x8;
    if control && (!fin || len > 125) {
        return Err(FrameError::Protocol(
            "a fragmented or oversized control frame".into(),
        ));
    }
    let len = usize::try_from(len)
        .ok()
        .filter(|l| *l <= max_payload)
        .ok_or(FrameError::TooLarge(len))?;
    let mut key = [0u8; 4];
    if masked {
        read_exact(r, &mut key).map_err(FrameError::Io)?;
    }
    let mut payload = vec![0u8; len];
    read_exact(r, &mut payload).map_err(FrameError::Io)?;
    if masked {
        for (b, k) in payload.iter_mut().zip(key.iter().cycle()) {
            *b ^= k;
        }
    }
    Ok(Frame { fin, opcode, payload })
}

/// Why a frame or message could not be read.
#[derive(Debug)]
pub enum FrameError {
    Io(std::io::Error),
    Protocol(String),
    /// A frame or message longer than the cap (its length so far).
    TooLarge(u64),
    /// The other side closed the connection (its close code and reason).
    Closed(Option<u16>, String),
}

/// Reads the next data message of at most `max_bytes` (over all its fragments) on a client's
/// connection: pings are answered on `w`, pongs skipped, a close ends it.
pub fn read_message<S: Read + Write>(s: &mut S, max_bytes: usize) -> Result<Message, FrameError> {
    let mut data: Vec<u8> = Vec::new();
    let mut kind: Option<u8> = None;
    let mut controls = 0usize;
    loop {
        let room = max_bytes.saturating_sub(data.len());
        let f = match read_frame(s, room, false) {
            Err(FrameError::TooLarge(n)) => {
                return Err(FrameError::TooLarge((data.len() as u64).saturating_add(n)));
            }
            r => r?,
        };
        match f.opcode {
            op::PING | op::PONG | op::CLOSE => {
                controls += 1;
                if controls > MAX_CONTROL {
                    return Err(FrameError::Protocol(format!(
                        "more than {MAX_CONTROL} control frames without a message"
                    )));
                }
                if f.opcode == op::CLOSE {
                    let code = f
                        .payload
                        .get(..2)
                        .and_then(|c| <[u8; 2]>::try_from(c).ok())
                        .map(u16::from_be_bytes);
                    let reason = String::from_utf8_lossy(f.payload.get(2..).unwrap_or_default())
                        .chars()
                        .take(120)
                        .collect();
                    // answer the close, as the protocol asks; the connection ends either way
                    if let Ok(b) = client_frame(op::CLOSE, f.payload.get(..2).unwrap_or_default()) {
                        let _ = s.write_all(&b).and_then(|()| s.flush());
                    }
                    return Err(FrameError::Closed(code, reason));
                }
                if f.opcode == op::PING {
                    let pong = client_frame(op::PONG, &f.payload).map_err(FrameError::Protocol)?;
                    s.write_all(&pong)
                        .and_then(|()| s.flush())
                        .map_err(FrameError::Io)?;
                }
            }
            op::CONTINUATION => {
                if kind.is_none() {
                    return Err(FrameError::Protocol(
                        "a continuation frame without a message".into(),
                    ));
                }
                data.extend_from_slice(&f.payload);
                if f.fin {
                    return finish(kind, data);
                }
            }
            opcode => {
                if kind.is_some() {
                    return Err(FrameError::Protocol(
                        "a new message before the last one's final frame".into(),
                    ));
                }
                kind = Some(opcode);
                data = f.payload;
                if f.fin {
                    return finish(kind, data);
                }
            }
        }
    }
}

fn finish(kind: Option<u8>, data: Vec<u8>) -> Result<Message, FrameError> {
    if kind == Some(op::TEXT) {
        String::from_utf8(data)
            .map(Message::Text)
            .map_err(|_| FrameError::Protocol("a text message that is not UTF-8".into()))
    } else {
        Ok(Message::Binary(data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stream that reads from `input` and records what is written.
    struct Duplex {
        input: std::io::Cursor<Vec<u8>>,
        written: Vec<u8>,
    }

    impl Read for Duplex {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.input.read(buf)
        }
    }

    impl Write for Duplex {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.written.extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn duplex(frames: &[Vec<u8>]) -> Duplex {
        Duplex {
            input: std::io::Cursor::new(frames.concat()),
            written: Vec::new(),
        }
    }

    #[test]
    fn the_accept_value_is_rfc_6455s_example() {
        // RFC 6455 §1.3's example key and accept value
        assert_eq!(
            accept_of("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn fragments_pings_and_lengths_assemble_one_message() {
        let big = vec![b'x'; 70_000];
        let mut d = duplex(&[
            frame(op::TEXT, false, b"he", None),
            frame(op::PING, true, b"hb", None),
            frame(op::PONG, true, b"", None),
            frame(op::CONTINUATION, true, b"llo", None),
            frame(op::BINARY, true, &big, None),
        ]);
        assert_eq!(
            read_message(&mut d, 1 << 20).unwrap(),
            Message::Text("hello".into())
        );
        // the ping was answered with a masked pong of its payload
        let pong = read_frame(&mut std::io::Cursor::new(d.written.clone()), 125, true).unwrap();
        assert_eq!((pong.opcode, pong.payload.as_slice()), (op::PONG, &b"hb"[..]));
        assert_eq!(read_message(&mut d, 1 << 20).unwrap(), Message::Binary(big));
    }

    #[test]
    fn hostile_frames_are_refused() {
        let check = |frames: Vec<Vec<u8>>, cap: usize| read_message(&mut duplex(&frames), cap).unwrap_err();
        assert!(matches!(
            check(vec![frame(op::TEXT, true, b"abc", Some([1, 2, 3, 4]))], 100),
            FrameError::Protocol(_)
        ));
        assert!(matches!(
            check(vec![frame(op::TEXT, true, &[0xFF, 0xFE], None)], 100),
            FrameError::Protocol(_)
        ));
        assert!(matches!(
            check(vec![frame(op::CONTINUATION, true, b"a", None)], 100),
            FrameError::Protocol(_)
        ));
        assert!(matches!(
            check(vec![frame(op::PING, false, b"a", None)], 100),
            FrameError::Protocol(_)
        ));
        assert!(matches!(
            check(vec![frame(0x3, true, b"a", None)], 100),
            FrameError::Protocol(_)
        ));
        assert!(matches!(
            check(vec![vec![0x81 | 0x40, 0]], 100),
            FrameError::Protocol(_)
        ));
        // a frame announcing 2^63 bytes is refused before any allocation
        let mut huge = vec![0x81, 127];
        huge.extend_from_slice(&(1u64 << 63).to_be_bytes());
        assert!(matches!(check(vec![huge], 1 << 20), FrameError::TooLarge(_)));
        // the cap holds over fragments
        let e = check(
            vec![
                frame(op::TEXT, false, &[b'a'; 60], None),
                frame(op::CONTINUATION, true, &[b'a'; 60], None),
            ],
            100,
        );
        assert!(matches!(e, FrameError::TooLarge(120)), "{e:?}");
        // endless pongs stop at the control-frame bound
        let pongs = vec![frame(op::PONG, true, b"", None); MAX_CONTROL + 1];
        assert!(matches!(check(pongs, 100), FrameError::Protocol(_)));
        let e = check(vec![frame(op::CLOSE, true, b"\x03\xe8bye", None)], 100);
        assert!(
            matches!(e, FrameError::Closed(Some(1000), ref r) if r == "bye"),
            "{e:?}"
        );
    }

    #[test]
    fn handshake_answers_are_checked() {
        let key = "dGhlIHNhbXBsZSBub25jZQ==";
        let ok = |accept: &str| {
            format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
                 Sec-WebSocket-Accept: {accept}\r\n\r\n"
            )
        };
        let lines = |t: &str| read_head(&mut std::io::Cursor::new(t.as_bytes().to_vec())).unwrap();
        assert!(check_answer(&lines(&ok(&accept_of(key))), key).is_ok());
        assert!(check_answer(&lines(&ok("wrong")), key).is_err());
        assert!(check_answer(&lines("HTTP/1.1 200 OK\r\n\r\n"), key).is_err());
        let endless = format!("HTTP/1.1 101 x\r\n{}", "X-A: b\r\n".repeat(4000));
        assert!(read_head(&mut std::io::Cursor::new(endless.into_bytes())).is_err());
        assert!(read_head(&mut std::io::Cursor::new(b"HTTP/1.1 101".to_vec())).is_err());
    }
}
