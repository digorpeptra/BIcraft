//! A minimal, non-validating XML event reader for the SpreadsheetML parts of
//! `.xlsx` files. No DTD processing and no external entities: only the five
//! predefined entities and numeric character references are expanded.

use std::borrow::Cow;

pub(crate) enum Event {
    /// Local name (namespace prefix dropped) and attributes (local names).
    Start(String, Vec<(String, String)>),
    End(String),
    Text(String),
}

/// The events of [`Lexer`]'s tokens, owned: a self-closing tag gives a start and an end event.
pub(crate) struct Reader<'a> {
    lex: Lexer<'a>,
    pending_end: Option<String>,
}

impl<'a> Reader<'a> {
    pub fn new(s: &'a str) -> Self {
        Self {
            lex: Lexer::new(s),
            pending_end: None,
        }
    }
}

/// A token of [`Lexer`], borrowed from the text.
pub(crate) enum Tok<'a> {
    /// A start tag: its local name, its attribute text (read with [`attr_of`]) and whether it
    /// closes itself.
    Start(&'a str, &'a str, bool),
    /// An end tag's local name.
    End(&'a str),
    /// Text, its entities not expanded ([`unescape`]).
    Text(&'a str),
    /// A CDATA section's text.
    CData(&'a str),
}

/// The tokens [`Reader`] makes its events of, read without allocating (a worksheet's cells).
pub(crate) struct Lexer<'a> {
    s: &'a str,
    pos: usize,
    /// The bytes before `s` in the text given (a byte order mark).
    offset: usize,
    /// `s` is the whole text (else the start of a longer one, [`span`]).
    eof: bool,
}

impl<'a> Lexer<'a> {
    pub fn new(s: &'a str) -> Self {
        let text = s.strip_prefix('\u{feff}').unwrap_or(s);
        Self {
            s: text,
            pos: 0,
            offset: s.len() - text.len(),
            eof: true,
        }
    }

    /// The tokens of `s`, a piece of a longer text from a token's start (no byte order mark
    /// dropped): unless `last`, a token that may go on past the piece is left in
    /// [`Lexer::rest`].
    pub fn piece(s: &'a str, last: bool) -> Self {
        Self {
            s,
            pos: 0,
            offset: 0,
            eof: last,
        }
    }

    /// The text not read yet.
    pub fn rest(&self) -> &'a str {
        self.s.get(self.pos..).unwrap_or("")
    }

    /// The place of [`Lexer::rest`] in the text [`Lexer::new`] was given.
    pub fn at(&self) -> usize {
        self.offset + self.pos
    }

    pub fn next_tok(&mut self) -> Option<Tok<'a>> {
        let sp = span(self.s, &mut self.pos, self.eof)?;
        Some(sp.tok(self.s))
    }
}

/// A worksheet cell written in the usual form ([`Lexer::plain_cell`]).
pub(crate) struct PlainCell<'a> {
    /// 0-based.
    pub row: usize,
    pub col: usize,
    /// The `s` attribute.
    pub style: Option<usize>,
    /// The `t` attribute.
    pub ctype: Option<&'a str>,
    /// The text of its `v` element, which is not empty and has no entity.
    pub val: &'a str,
}

/// The number that starts `b` (at most 9 digits, not starting with a 0) and its length.
fn index(b: &[u8]) -> Option<(usize, usize)> {
    let digits = b.iter().take(10).take_while(|c| c.is_ascii_digit());
    let (v, n) = digits.fold((0, 0), |(v, n), c| (v * 10 + usize::from(c - b'0'), n + 1));
    (n > 0 && n < 10 && b.first() != Some(&b'0')).then_some((v, n))
}

impl<'a> Lexer<'a> {
    /// The cell `<c r="A1" s="1" t="s"><v>7</v></c>` (`s` or `t` or both left out) when the next
    /// tokens are just that, read whole; `None`, nothing read, for anything else.
    pub fn plain_cell(&mut self) -> Option<PlainCell<'a>> {
        let b = self.s.as_bytes().get(self.pos..)?;
        let r = b.strip_prefix(b"<c r=\"")?;
        let letters = r.iter().take(4).take_while(|c| c.is_ascii_uppercase());
        let (col, n) = letters.fold((0, 0), |(v, n), c| (v * 26 + usize::from(c - b'A') + 1, n + 1));
        if n == 0 || n > 3 {
            return None;
        }
        let (row, digits) = index(r.get(n..)?)?;
        let mut rest = r.get(n + digits..)?.strip_prefix(b"\"")?;
        let mut style = None;
        if let Some(s) = rest.strip_prefix(b" s=\"") {
            let (v, n) = match s {
                [b'0', b'"', ..] => (0, 1),
                _ => index(s)?,
            };
            style = Some(v);
            rest = s.get(n..)?.strip_prefix(b"\"")?;
        }
        let mut ctype = None;
        if let Some(t) = rest.strip_prefix(b" t=\"") {
            let n = t.iter().take(16).take_while(|c| c.is_ascii_alphabetic()).count();
            ctype = Some((b.len() - t.len(), n));
            rest = t.get(n..)?.strip_prefix(b"\"")?;
        }
        let val = rest.strip_prefix(b"><v>")?;
        let n = val.iter().position(|c| matches!(c, b'<' | b'&'))?;
        let end = val.get(n..)?.strip_prefix(b"</v></c>")?;
        if n == 0 {
            return None;
        }
        let at = |(from, len): (usize, usize)| self.s.get(self.pos + from..self.pos + from + len);
        let cell = PlainCell {
            row: row - 1,
            col: col - 1,
            style,
            ctype: match ctype {
                Some(t) => Some(at(t)?),
                None => None,
            },
            val: at((b.len() - val.len(), n))?,
        };
        self.pos += b.len() - end.len();
        Some(cell)
    }
}

/// Where a token of [`Lexer`] is in its text: its kind and the byte range of its content (a
/// tag's text between `<` and `>`).
#[derive(Clone, Copy)]
pub(crate) struct Span {
    kind: SpanKind,
    from: usize,
    to: usize,
}

#[derive(Clone, Copy)]
enum SpanKind {
    Text,
    CData,
    Tag,
}

impl Span {
    /// The token, borrowed from `s`, the text the span was found in.
    pub(crate) fn tok(self, s: &str) -> Tok<'_> {
        let body = s.get(self.from..self.to).unwrap_or("");
        match self.kind {
            SpanKind::Text => Tok::Text(body),
            SpanKind::CData => Tok::CData(body),
            SpanKind::Tag => {
                if let Some(name) = body.strip_prefix('/') {
                    return Tok::End(local(name.trim()));
                }
                let (tag, self_closing) = match body.strip_suffix('/') {
                    Some(t) => (t, true),
                    None => (body, false),
                };
                // the name ends at white space (ASCII bytes looked at first)
                let split = match tag
                    .bytes()
                    .position(|c| c >= 0x80 || matches!(c, b'\t'..=b'\r' | b' '))
                {
                    Some(p) if tag.as_bytes().get(p).is_some_and(|c| *c < 0x80) => p,
                    Some(_) => tag.find(char::is_whitespace).unwrap_or(tag.len()),
                    None => tag.len(),
                };
                let name = local(tag.get(..split).unwrap_or(""));
                Tok::Start(name, tag.get(split..).unwrap_or(""), self_closing)
            }
        }
    }
}

/// The next token of `s` from `*pos` (comments, processing instructions and declarations
/// skipped), and `*pos` moved past it. With `eof` false, `s` may be the start of a longer text:
/// a token that may go on past its end is not taken (`None`, `*pos` at its start), so the tokens
/// are those of the whole text whatever the pieces it arrives in ([`Stream`]).
pub(crate) fn span(s: &str, pos: &mut usize, eof: bool) -> Option<Span> {
    loop {
        let at = *pos;
        let rest = s.get(at..)?;
        let b = rest.as_bytes();
        match b.first() {
            None => return None,
            Some(b'<') => {}
            Some(_) => {
                let end = match rest.find('<') {
                    Some(e) => e,
                    None if eof => rest.len(),
                    None => return None,
                };
                *pos = at + end;
                return Some(Span {
                    kind: SpanKind::Text,
                    from: at,
                    to: at + end,
                });
            }
        }
        if matches!(b.get(1), Some(b'!' | b'?')) {
            if let Some(body) = rest.strip_prefix("<![CDATA[") {
                let end = match body.find("]]>") {
                    Some(e) => e,
                    None if eof => body.len(),
                    None => return None,
                };
                *pos = at + 9 + end + 3;
                return Some(Span {
                    kind: SpanKind::CData,
                    from: at + 9,
                    to: at + 9 + end,
                });
            }
            let end = if rest.starts_with("<!--") {
                rest.find("-->").map(|e| e + 3)
            } else {
                rest.find('>').map(|e| e + 1)
            };
            *pos = at
                + match end {
                    Some(e) => e,
                    None if eof => rest.len(),
                    None => return None,
                };
            continue;
        }
        let end = match rest.find('>') {
            Some(e) => e + 1,
            None if eof => rest.len(),
            None => return None,
        };
        *pos = at + end;
        return Some(Span {
            kind: SpanKind::Tag,
            from: (at + 1).min(at + end.saturating_sub(1)),
            to: at + end.saturating_sub(1),
        });
    }
}

/// Bytes a [`Stream`]'s reader thread reads at a time.
pub(crate) const CHUNK: usize = 1 << 16;
/// Chunks a [`Stream`]'s reader thread reads ahead of the tokens taken.
const AHEAD: usize = 8;

/// Appends the UTF-8 text of `chunk` to `out`, after `pending` (the start of a character cut
/// by the previous chunk's end); keeps in `pending` a character this chunk's end cuts. `Err`:
/// bytes that are not UTF-8.
pub(crate) fn join_utf8(pending: &mut Vec<u8>, chunk: Vec<u8>, out: &mut String) -> Result<(), ()> {
    let bytes = if pending.is_empty() {
        chunk
    } else {
        let mut b = std::mem::take(pending);
        b.extend_from_slice(&chunk);
        b
    };
    let valid = match std::str::from_utf8(&bytes) {
        Ok(_) => bytes.len(),
        // a character cut by the chunk's end: kept for the next piece
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        Err(_) => return Err(()),
    };
    let (text, rest) = bytes.split_at(valid.min(bytes.len()));
    out.push_str(std::str::from_utf8(text).map_err(|_| ())?);
    *pending = rest.to_vec();
    Ok(())
}

/// Why a [`Stream`]'s tokens ended before its text's end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StreamError {
    /// The text is not UTF-8.
    NotText,
    /// The stream could not be read (an I/O error, a part whose size or CRC-32 is wrong).
    Read(String),
    /// It holds more than is read of one sheet.
    TooLarge(&'static str),
}

/// What a [`Stream`]'s reader thread sends: bytes (empty at the end), or why it stopped.
type Piece = Result<Vec<u8>, String>;

/// [`Lexer`]'s tokens of a text read from a stream (a worksheet part inflated as it is read): a
/// thread reads the stream a chunk at a time, at most [`AHEAD`] chunks ahead, while the tokens
/// are taken, and stops when the [`Stream`] is dropped. The tokens are those [`Lexer`] gives of
/// the whole text. Text that is not UTF-8, or a read that fails, ends the tokens with
/// [`Stream::error`] set.
pub(crate) struct Stream {
    buf: String,
    pos: usize,
    /// Bytes read but not yet in `buf`: the start of a character cut by a chunk's end.
    pending: Vec<u8>,
    rx: std::sync::mpsc::Receiver<Piece>,
    eof: bool,
    started: bool,
    error: Option<StreamError>,
    /// Bytes received from the reader thread.
    received: u64,
}

impl Stream {
    /// The tokens of what `reader` reads, read on another thread.
    pub(crate) fn spawn(reader: Box<dyn std::io::Read + Send>) -> Stream {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Piece>(AHEAD);
        let mut reader = reader;
        let spawned = std::thread::Builder::new()
            .name("bicraft-m-inflate".into())
            .spawn(move || {
                loop {
                    let mut chunk = vec![0u8; CHUNK];
                    let piece = match reader.read(&mut chunk) {
                        Ok(n) => {
                            chunk.truncate(n);
                            Ok(chunk)
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(e) => Err(e.to_string()),
                    };
                    let last = !matches!(&piece, Ok(c) if !c.is_empty());
                    // the receiver gone: the tokens are no longer wanted
                    if tx.send(piece).is_err() || last {
                        return;
                    }
                }
            });
        let mut s = Stream {
            buf: String::new(),
            pos: 0,
            pending: Vec::new(),
            rx,
            eof: false,
            started: false,
            error: None,
            received: 0,
        };
        if let Err(e) = spawned {
            s.fail(StreamError::Read(format!("could not start a reader thread: {e}")));
        }
        s
    }

    /// A stream that gives no token: `why` is its error.
    pub(crate) fn failed(why: String) -> Stream {
        let (_, rx) = std::sync::mpsc::sync_channel::<Piece>(0);
        let mut s = Stream {
            buf: String::new(),
            pos: 0,
            pending: Vec::new(),
            rx,
            eof: false,
            started: true,
            error: None,
            received: 0,
        };
        s.fail(StreamError::Read(why));
        s
    }

    fn fail(&mut self, why: StreamError) {
        self.error.get_or_insert(why);
        self.eof = true;
        self.buf.clear();
        self.pos = 0;
    }

    /// Why the tokens ended before the text's end, if they did.
    pub(crate) fn error(&self) -> Option<&StreamError> {
        self.error.as_ref()
    }

    /// Bytes read from the stream so far.
    #[cfg(test)]
    pub(crate) fn received(&self) -> u64 {
        self.received
    }

    /// Whether the whole text was read.
    pub(crate) fn at_end(&self) -> bool {
        self.eof && self.error.is_none()
    }

    /// Takes the next piece into `buf`; false at the end of the text.
    fn refill(&mut self) -> bool {
        if self.eof {
            return false;
        }
        if self.pos > 0 {
            self.buf.drain(..self.pos.min(self.buf.len()));
            self.pos = 0;
        }
        let chunk = match self.rx.recv() {
            Ok(Ok(c)) => c,
            Ok(Err(e)) => {
                self.fail(StreamError::Read(e));
                return false;
            }
            Err(_) => {
                self.fail(StreamError::Read("the reader thread stopped".into()));
                return false;
            }
        };
        if chunk.is_empty() {
            self.eof = true;
            if !self.pending.is_empty() {
                self.fail(StreamError::NotText);
                return false;
            }
            return true;
        }
        self.received = self.received.saturating_add(chunk.len() as u64);
        if join_utf8(&mut self.pending, chunk, &mut self.buf).is_err() {
            self.fail(StreamError::NotText);
            return false;
        }
        true
    }

    /// The next token, as [`Lexer::next_tok`] gives it of the whole text.
    pub(crate) fn next_tok(&mut self) -> Option<Tok<'_>> {
        if !self.started {
            // a byte order mark at the very start, as `Lexer::new` drops it
            while self.buf.len() < 3 && self.refill() {}
            if self.buf.starts_with('\u{feff}') {
                self.pos = '\u{feff}'.len_utf8();
            }
            self.started = true;
        }
        loop {
            if let Some(sp) = span(&self.buf, &mut self.pos, self.eof) {
                return Some(sp.tok(&self.buf));
            }
            if !self.refill() {
                // the end: what is left is taken as the whole text's last token
                if self.error.is_none() && self.eof {
                    let sp = span(&self.buf, &mut self.pos, true)?;
                    return Some(sp.tok(&self.buf));
                }
                return None;
            }
        }
    }
}

fn local(name: &str) -> &str {
    match name.rfind(':') {
        Some(i) => name.get(i + 1..).unwrap_or(""),
        None => name,
    }
}

pub(crate) fn unescape(s: &str) -> String {
    unescape_cow(s).into_owned()
}

/// [`unescape`], borrowing `s` when it has no entity.
pub(crate) fn unescape_cow(s: &str) -> Cow<'_, str> {
    if !s.contains('&') {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(rest.get(..i).unwrap_or(""));
        let after = rest.get(i + 1..).unwrap_or("");
        let Some(end) = after.find(';').filter(|&e| e <= 10) else {
            out.push('&');
            rest = after;
            continue;
        };
        let ent = after.get(..end).unwrap_or("");
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            e if e.starts_with("#x") || e.starts_with("#X") => {
                u32::from_str_radix(e.get(2..).unwrap_or(""), 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            e if e.starts_with('#') => e.get(1..).and_then(|d| d.parse().ok()).and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = after.get(end + 1..).unwrap_or("");
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// The attributes of a start tag's attribute text, in order: (local name, value, unescaped).
pub(crate) fn each_attr<'a>(s: &'a str, mut f: impl FnMut(&'a str, &'a str) -> bool) {
    each_attr_named(s, |n, v| f(local(n), v));
}

/// [`each_attr`], each name with its namespace prefix.
pub(crate) fn each_attr_named<'a>(s: &'a str, mut f: impl FnMut(&'a str, &'a str) -> bool) {
    let mut rest = s;
    loop {
        rest = rest.trim_start();
        let Some(eq) = rest.find('=') else { break };
        let name = rest.get(..eq).unwrap_or("").trim();
        let after = rest.get(eq + 1..).unwrap_or("").trim_start();
        let Some(q) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            break;
        };
        let body = after.get(1..).unwrap_or("");
        let Some(close) = body.find(q) else { break };
        if !f(name, body.get(..close).unwrap_or("")) {
            break;
        }
        rest = body.get(close + 1..).unwrap_or("");
    }
}

fn attrs(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    each_attr(s, |n, v| {
        out.push((n.to_string(), unescape(v)));
        true
    });
    out
}

impl Iterator for Reader<'_> {
    type Item = Event;

    fn next(&mut self) -> Option<Event> {
        if let Some(n) = self.pending_end.take() {
            return Some(Event::End(n));
        }
        Some(match self.lex.next_tok()? {
            Tok::Text(t) => Event::Text(unescape(t)),
            Tok::CData(t) => Event::Text(t.to_string()),
            Tok::End(n) => Event::End(n.to_string()),
            Tok::Start(n, a, self_closing) => {
                if self_closing {
                    self.pending_end = Some(n.to_string());
                }
                Event::Start(n.to_string(), attrs(a))
            }
        })
    }
}

pub(crate) fn attr<'a>(a: &'a [(String, String)], name: &str) -> Option<&'a str> {
    a.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
}

/// The value of the first attribute named `name` (a local name) in a start tag's attribute
/// text, as [`attr`] reads it from the [`Reader`]'s event.
pub(crate) fn attr_of<'a>(s: &'a str, name: &str) -> Option<Cow<'a, str>> {
    let mut found = None;
    each_attr(s, |n, v| {
        if n == name {
            found = Some(unescape_cow(v));
            false
        } else {
            true
        }
    });
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A reader that gives its bytes a few at a time, cutting tags, entities, CDATA sections,
    /// comments and multi-byte characters anywhere.
    struct Dribble {
        bytes: Vec<u8>,
        at: usize,
        seed: u64,
    }

    impl std::io::Read for Dribble {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.seed ^= self.seed << 13;
            self.seed ^= self.seed >> 7;
            self.seed ^= self.seed << 17;
            let n = (1 + (self.seed % 9) as usize)
                .min(buf.len())
                .min(self.bytes.len() - self.at);
            buf[..n].copy_from_slice(&self.bytes[self.at..self.at + n]);
            self.at += n;
            Ok(n)
        }
    }

    fn owned(t: Tok<'_>) -> String {
        match t {
            Tok::Start(n, a, c) => format!("S[{n}][{a}][{c}]"),
            Tok::End(n) => format!("E[{n}]"),
            Tok::Text(t) => format!("T[{t}]"),
            Tok::CData(t) => format!("C[{t}]"),
        }
    }

    /// The tokens of a text read in pieces are those of the whole text (G137).
    #[test]
    fn a_text_read_in_pieces_gives_the_tokens_of_the_whole_text() {
        let texts = [
            "\u{feff}<?xml version=\"1.0\"?><x:a b=\"1\" c='é&amp;'><!-- c > d --><v>12</v><t>a &lt; b — ü</t><![CDATA[ <row> ]]><e/></x:a>",
            "<a><!-- unfinished",
            "<a><![CDATA[ unfinished",
            "<a b=\"1\"",
            "text only, ünïcode",
            "<!x><?p?><!-->--><a>\u{feff}</a><",
            "",
            "\u{feff}",
        ];
        for (i, text) in texts.iter().enumerate() {
            let mut whole = Vec::new();
            let mut l = Lexer::new(text);
            while let Some(t) = l.next_tok() {
                whole.push(owned(t));
            }
            for seed in 1..20u64 {
                let r = Dribble {
                    bytes: text.as_bytes().to_vec(),
                    at: 0,
                    seed: seed * 7919 + i as u64,
                };
                let mut s = Stream::spawn(Box::new(r));
                let mut got = Vec::new();
                while let Some(t) = s.next_tok() {
                    got.push(owned(t));
                }
                assert!(s.error().is_none(), "{text:?}: {:?}", s.error());
                assert!(s.at_end());
                assert_eq!(got, whole, "{text:?} seed {seed}");
                assert_eq!(s.received(), text.len() as u64);
            }
        }
        // bytes that are not UTF-8: an error, not tokens of other text
        let r = Dribble {
            bytes: b"<a>\xff</a>".to_vec(),
            at: 0,
            seed: 3,
        };
        let mut s = Stream::spawn(Box::new(r));
        while s.next_tok().is_some() {}
        assert_eq!(s.error(), Some(&StreamError::NotText));
        let r = Dribble {
            bytes: b"<a>\xc3".to_vec(),
            at: 0,
            seed: 3,
        };
        let mut s = Stream::spawn(Box::new(r));
        while s.next_tok().is_some() {}
        assert_eq!(s.error(), Some(&StreamError::NotText));
    }
}
