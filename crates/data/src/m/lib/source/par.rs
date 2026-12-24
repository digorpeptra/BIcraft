//! A worksheet walked on several threads (G137): the part is inflated on one thread and cut into
//! pieces of about [`PIECE`] bytes before a `<row` tag; each piece is walked on its own thread
//! into compact records of its rows and cells, and the records are given back in document order
//! ([`Walker::next`] over [`Src::Par`]). Only a sheet read to its end takes it (a whole read, or
//! the used range's scan): a read that stops early would walk pieces it never uses.
//!
//! A piece walked alone gives what the walk of the whole text gives when the walk of the text
//! before it ends between two tokens outside a cell, and the piece starts with a `row` tag that
//! numbers its row and has no cell end before its first cell start (nothing it reads then depends
//! on the walk before it). When that does not hold (a comment, a CDATA section or a tag cut by the
//! piece's end, rows without numbers, malformed cells), the piece is walked again on the reading
//! thread from where the walk before it stopped, so the records are always those of one walk of
//! the whole text.

#[cfg(test)]
use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, sync_channel};

use super::{SheetEv, Src, WalkState, Walker};
use crate::m::xml::{self, StreamError};

/// Text bytes a piece holds at least (but for the last); small in the tests, so that their
/// sheets are cut anywhere.
#[cfg(not(test))]
const PIECE: usize = 1 << 20;
#[cfg(test)]
const PIECE: usize = 1 << 11;
/// Pieces walked or waiting at a time (memory: a few times this many pieces).
const IN_FLIGHT: usize = 6;

/// A walked row or cell; the texts are ranges of the piece's [`Piece::arena`].
enum Rec {
    Row(usize),
    Cell {
        row: usize,
        col: usize,
        ctype: (usize, usize),
        style: usize,
        val: Option<(usize, usize)>,
        inline: (usize, usize),
    },
}

/// A piece of the sheet's text and its walk.
pub(super) struct Piece {
    /// The piece's text (kept for a walk again on the reading thread).
    text: String,
    first: bool,
    last: bool,
    arena: String,
    recs: Vec<Rec>,
    /// Starts as the walk of the whole text would be there after a clean end (see the module).
    fresh_start: bool,
    /// The walk's state at the end, and the text after its last whole token.
    end: WalkState,
    rest: String,
    /// The walk ended between two tokens, outside a cell.
    clean_end: bool,
}

/// Walks `text` (from `state`, or a fresh walk) into records.
fn walk(text: String, first: bool, last: bool, state: Option<WalkState>) -> Piece {
    let resumed = state.is_some();
    // a byte order mark starts the text of the first piece, which is a piece as the others: a
    // comment its end cuts is not finished there
    let body = if first {
        text.strip_prefix('\u{feff}').unwrap_or(&text)
    } else {
        &text
    };
    let lex = xml::Lexer::piece(body, last);
    let mut w = Walker::of(Src::Text(lex));
    if let Some(s) = state {
        w.st = s;
    }
    let mut arena = String::new();
    let mut recs = Vec::new();
    let mut fresh_start = first || resumed;
    let put = |arena: &mut String, s: &str| {
        let from = arena.len();
        arena.push_str(s);
        (from, arena.len())
    };
    loop {
        let rec = match w.next() {
            None => break,
            Some(SheetEv::Row(r)) => Rec::Row(r),
            Some(SheetEv::Cell(c)) => {
                let ctype = put(&mut arena, c.ctype);
                let val = c.val.map(|v| put(&mut arena, v));
                let inline = put(&mut arena, c.inline);
                Rec::Cell {
                    row: c.row,
                    col: c.col,
                    ctype,
                    style: c.style,
                    val,
                    inline,
                }
            }
        };
        // a fresh walk of a piece after the first starts with a numbered `row` tag
        if recs.is_empty() && !first && !resumed {
            fresh_start = matches!(rec, Rec::Row(_)) && w.st.numbered;
        }
        recs.push(rec);
    }
    // and reads no cell end before a cell start (the end would give the cell before the piece)
    if !first && !resumed && w.st.orphan_end {
        fresh_start = false;
    }
    // what is left: a token the piece's end may cut (text there is whole once the next piece's
    // `<` follows it, and read nothing outside a value)
    let (rest, done) = match &w.src {
        Src::Text(l) => (l.rest().to_string(), !l.rest().starts_with('<')),
        _ => (String::new(), false),
    };
    let end = w.st.clone();
    let clean_end = done && !end.in_cell && !end.in_v && !end.in_is_t;
    drop(w);
    Piece {
        text,
        first,
        last,
        arena,
        recs,
        fresh_start,
        end,
        rest,
        clean_end,
    }
}

/// What the reading thread sends: a piece being walked, or why the reading stopped.
type Sent = Result<Receiver<Piece>, StreamError>;

/// The records of a sheet walked on several threads, in document order.
pub(super) struct Par {
    rx: Receiver<Sent>,
    cur: Option<Piece>,
    i: usize,
    /// The walk's state after the previous piece, the text after its last whole token, and
    /// whether it ended clean.
    prev: Option<(WalkState, String, bool)>,
    done: bool,
    error: Option<StreamError>,
    /// Bytes read from the part, for the tests.
    #[cfg(test)]
    received: Arc<AtomicU64>,
}

impl Par {
    /// Reads `reader` (a worksheet's text, inflated as it is read) on another thread, cut into
    /// pieces each walked on its own thread.
    pub(super) fn spawn(reader: Box<dyn std::io::Read + Send>) -> Par {
        let (tx, rx) = sync_channel::<Sent>(IN_FLIGHT);
        #[cfg(test)]
        let received = Arc::new(AtomicU64::new(0));
        #[cfg(test)]
        let counted = Arc::clone(&received);
        let mut reader = reader;
        let spawned = std::thread::Builder::new()
            .name("bicraft-m-sheet".into())
            .spawn(move || {
                let mut buf = String::new();
                let mut pending = Vec::new();
                let mut first = true;
                // sends `text` to be walked on a new thread; false: the walk is no longer wanted
                let send = |text: String, first: bool, last: bool| -> bool {
                    let (ptx, prx) = sync_channel::<Piece>(1);
                    let walker = std::thread::Builder::new()
                        .name("bicraft-m-sheet-piece".into())
                        .spawn(move || {
                            let _ = ptx.send(walk(text, first, last, None));
                        });
                    match walker {
                        Ok(_) => tx.send(Ok(prx)).is_ok(),
                        Err(e) => {
                            let _ = tx.send(Err(StreamError::Read(format!(
                                "could not start a reader thread: {e}"
                            ))));
                            false
                        }
                    }
                };
                loop {
                    let mut chunk = vec![0u8; xml::CHUNK];
                    let n = match reader.read(&mut chunk) {
                        Ok(n) => n,
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(e) => {
                            let _ = tx.send(Err(StreamError::Read(e.to_string())));
                            return;
                        }
                    };
                    if n == 0 {
                        if !pending.is_empty() {
                            let _ = tx.send(Err(StreamError::NotText));
                            return;
                        }
                        send(buf, first, true);
                        return;
                    }
                    chunk.truncate(n);
                    #[cfg(test)]
                    counted.fetch_add(n as u64, Ordering::Relaxed);
                    if xml::join_utf8(&mut pending, chunk, &mut buf).is_err() {
                        let _ = tx.send(Err(StreamError::NotText));
                        return;
                    }
                    if buf.len() < PIECE {
                        continue;
                    }
                    // cut before the last `<row` (the first piece keeps its first bytes, a byte
                    // order mark)
                    let Some(cut) = buf.rfind("<row").filter(|c| *c > 0) else {
                        continue;
                    };
                    let tail = buf.split_off(cut);
                    let text = std::mem::replace(&mut buf, tail);
                    if !send(text, first, false) {
                        return;
                    }
                    first = false;
                }
            });
        let mut p = Par {
            rx,
            cur: None,
            i: 0,
            prev: None,
            done: false,
            error: None,
            #[cfg(test)]
            received,
        };
        if let Err(e) = spawned {
            p.error = Some(StreamError::Read(format!("could not start a reader thread: {e}")));
            p.done = true;
        }
        p
    }

    pub(super) fn error(&self) -> Option<&StreamError> {
        self.error.as_ref()
    }

    pub(super) fn at_end(&self) -> bool {
        self.done && self.error.is_none()
    }

    #[cfg(test)]
    pub(super) fn received(&self) -> u64 {
        self.received.load(Ordering::Relaxed)
    }

    /// Takes the next piece; false at the end (or on an error).
    fn advance(&mut self) -> bool {
        if self.done {
            return false;
        }
        if let Some(prev) = self.cur.take() {
            if prev.last {
                self.done = true;
                return false;
            }
            self.prev = Some((prev.end, prev.rest, prev.clean_end));
        }
        let piece = match self.rx.recv() {
            Ok(Ok(rx)) => rx.recv(),
            Ok(Err(e)) => {
                self.error = Some(e);
                self.done = true;
                return false;
            }
            Err(_) => {
                self.error = Some(StreamError::Read("the reader thread stopped".into()));
                self.done = true;
                return false;
            }
        };
        let Ok(piece) = piece else {
            self.error = Some(StreamError::Read("a sheet walk stopped".into()));
            self.done = true;
            return false;
        };
        // the piece walked alone is not what the walk of the whole text gives there: walk it
        // again from where the previous one stopped
        let piece = match self.prev.take() {
            Some((state, mut text, clean)) if !(clean && piece.fresh_start) => {
                text.push_str(&piece.text);
                walk(text, piece.first, piece.last, Some(state))
            }
            _ => piece,
        };
        self.cur = Some(piece);
        self.i = 0;
        true
    }

    /// The next record as an event.
    pub(super) fn next(&mut self) -> Option<SheetEv<'_>> {
        loop {
            if self.cur.as_ref().is_some_and(|p| self.i < p.recs.len()) {
                break;
            }
            if !self.advance() {
                return None;
            }
        }
        let p = self.cur.as_ref()?;
        let rec = p.recs.get(self.i)?;
        self.i += 1;
        let at = |(a, b): (usize, usize)| p.arena.get(a..b).unwrap_or("");
        Some(match rec {
            Rec::Row(r) => SheetEv::Row(*r),
            Rec::Cell {
                row,
                col,
                ctype,
                style,
                val,
                inline,
            } => SheetEv::Cell(super::CellRef {
                row: *row,
                col: *col,
                ctype: at(*ctype),
                style: *style,
                val: val.map(at),
                inline: at(*inline),
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(mut w: Walker<'_>) -> Vec<String> {
        let mut out = Vec::new();
        while let Some(ev) = w.next() {
            out.push(match ev {
                SheetEv::Row(r) => format!("row {r}"),
                SheetEv::Cell(c) => format!(
                    "cell {} {} {} {} {:?} {}",
                    c.row, c.col, c.ctype, c.style, c.val, c.inline
                ),
            });
        }
        assert!(w.error().is_none(), "{:?}", w.error());
        out
    }

    /// The walk on several threads gives the events of one walk of the whole text, whatever
    /// its pieces' cuts fall on: a `<row` in a comment or a CDATA section, rows without
    /// numbers, a cell end before any cell start, text between the rows (G137).
    #[test]
    fn a_sheet_walked_in_pieces_gives_the_events_of_one_walk() {
        let parts = [
            "<row r=\"{r}\"><c r=\"A{r}\" s=\"1\"><v>{r}</v></c><c t=\"inlineStr\"><is><t>é{r}</t></is></c></row>",
            "<row><c><v>7</v></c></row>",
            "<!-- <row r=\"1\"><c><v>9</v></c></row> -->",
            "<row r=\"{r}\"><c t=\"s\"><v><![CDATA[1<row r=\"2\">]]></v></c></row>",
            "<row r=\"{r}\"></c><c r=\"B{r}\"/></row>",
            "\n  <row r=\"{r}\">\n    <c r=\"C{r}\" t=\"str\"><v>a &amp; b</v></c>\n  </row>\n",
            "<row r=\"{r}\"><c r=\"D{r}\"><v>1</v>",
            "</c></row>",
        ];
        let mut rng = 0x1234_5678_9abc_def1u64;
        // the last rounds hold only the forms with a `<row` that is no tag, which the first cut
        // then falls in (G277)
        for round in 0..12 {
            let parts = match round {
                0..6 => &parts[..],
                6..9 => &parts[2..3],
                _ => &parts[3..4],
            };
            let mut text = String::from("\u{feff}<worksheet><sheetData>");
            for r in 1..3000 {
                rng ^= rng << 13;
                rng ^= rng >> 7;
                rng ^= rng << 17;
                let p = parts[(rng % parts.len() as u64) as usize];
                text.push_str(&p.replace("{r}", &r.to_string()));
            }
            text.push_str("</sheetData></worksheet>");
            let whole = events(Walker::new(&text));
            let reader = std::io::Cursor::new(text.clone().into_bytes());
            let par = events(Walker::par(Box::new(reader)));
            assert_eq!(par.len(), whole.len());
            assert!(par == whole);
        }
    }

    /// A cell of the usual form, read whole, gives the event its tokens give one by one, and leaves
    /// the walk where they do, whatever is written before and after it.
    #[test]
    fn cells_read_whole_are_those_of_their_tokens() {
        let parts = [
            "<row r=\"{r}\">",
            "<row>",
            "</row>",
            "\n text ",
            "<c r=\"A{r}\"><v>{r}</v></c>",
            "<c r=\"AB{r}\" s=\"0\"><v>-1.5</v></c>",
            "<c r=\"XFD{r}\" s=\"12\" t=\"s\"><v>3</v></c>",
            "<c r=\"C{r}\" t=\"str\"><v>é b</v></c>",
            // a little off the usual form
            "<c r=\"D{r}\" t=\"str\"><v>a &amp; b</v></c>",
            "<c r=\"E{r}\" t=\"n\" s=\"1\"><v>9</v></c>",
            "<c r=\"F{r}\" t=\"\"><v>9</v><v>1</v></c>",
            "<c r=\"B0\"><v>5</v></c>",
            "<c r=\"C01\" s=\"01\"><v>5</v></c>",
            "<c r=\"b7\"><v>5</v></c>",
            "<c r=\"ABCD1\"><v>5</v></c>",
            "<c r=\"A1234567890\"><v>5</v></c>",
            "<c r=\"7\"><v>5</v></c>",
            "<c r=\"G{r}\"><v></v></c>",
            "<c r=\"G{r}\" t=\"e\"/>",
            "<c><v>4</v></c>",
            "<c>5</c>",
            "<c>",
            "</c>",
            "<v>",
            "</v>",
            "<t>",
            "</t>",
        ];
        let mut rng = 0x1234_5678_9abc_def1u64;
        let mut text = String::new();
        for r in 1..60_000 {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            text.push_str(&parts[(rng % parts.len() as u64) as usize].replace("{r}", &r.to_string()));
        }
        let whole = events(Walker::new(&text));
        // a walk of a stream takes the tokens one by one
        let reader = Box::new(std::io::Cursor::new(text.into_bytes()));
        let tokens = events(Walker::stream(xml::Stream::spawn(reader)));
        for (i, (a, b)) in whole.iter().zip(&tokens).enumerate() {
            assert_eq!(a, b, "event {i}");
        }
        assert_eq!(whole.len(), tokens.len());
    }
}
