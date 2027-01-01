//! The rarer forms of `Csv.Document` read into columns: several delimiters, white space, fixed positions, a quote anywhere
//! in a field (`docs/formats/data-sources.md`, *Forms of Csv.Document, comparers and offsets*).
//!
//! Role: parse csv (fast-path)
//!
//! A field is a place in the text; only one put together from several parts (a quoted one) is copied. A text without
//! quotes, or whose line breaks always end a record, is cut at its lines and read on every thread. The records are those of
//! [`super::source`]'s own reader, which reads what is left aside here: a record too wide, a field too long.

use std::ops::Range;

use super::source::Part;
use crate::csvscan;

/// Where the fields of a record end.
pub(super) enum Ends {
    /// At any of these texts, the first of the list that is there.
    At(Vec<String>),
    /// At a run of white space.
    Space,
    /// Before the characters at these positions.
    Positions(Vec<usize>),
}

/// How the records are read.
pub(super) struct Form {
    pub ends: Ends,
    /// `QuoteStyle.Csv`: a line break inside quotes does not end a record.
    pub quotes_span_lines: bool,
    /// `CsvStyle.QuoteAlways`: a quote opens a quoted part anywhere in a field.
    pub quote_anywhere: bool,
    /// The longest field, in bytes.
    pub max_cell: usize,
}

/// A field: a place in the text, or its own text.
#[derive(Debug, PartialEq, Eq)]
enum Field {
    At(Range<usize>),
    Own(String),
}

impl Field {
    fn len(&self) -> usize {
        match self {
            Field::At(r) => r.len(),
            Field::Own(s) => s.len(),
        }
    }

    /// Adds the bytes `more` of `t`.
    fn add(&mut self, t: &str, more: Range<usize>) {
        match self {
            Field::At(r) if r.start == r.end => *r = more,
            Field::At(r) if r.end == more.start => r.end = more.end,
            Field::At(_) if more.start == more.end => {}
            Field::At(r) => {
                let mut own = t.get(r.clone()).unwrap_or_default().to_string();
                own.push_str(t.get(more).unwrap_or_default());
                *self = Field::Own(own);
            }
            Field::Own(s) => s.push_str(t.get(more).unwrap_or_default()),
        }
    }
}

/// The reader of a text's records.
struct Records<'t> {
    t: &'t str,
    at: usize,
    form: &'t Form,
    /// The bytes a field's plain text stops at.
    stops: [bool; 256],
}

/// What reading a record gave.
#[derive(Debug, PartialEq, Eq)]
enum Read {
    /// A record, ended by a line break or by the end of the text.
    Record {
        broken: bool,
    },
    End,
    /// A field is too long.
    Long,
}

fn is_space(c: char) -> bool {
    c.is_whitespace() && c != '\r' && c != '\n'
}

impl<'t> Records<'t> {
    fn new(t: &'t str, from: usize, form: &'t Form) -> Self {
        let mut stops = [false; 256];
        let mut stop = |b: u8| {
            if let Some(s) = stops.get_mut(usize::from(b)) {
                *s = true;
            }
        };
        b"\r\n".iter().copied().for_each(&mut stop);
        match &form.ends {
            Ends::At(ds) => ds.iter().filter_map(|d| d.bytes().next()).for_each(&mut stop),
            // white space of one byte, and the first bytes of the others
            Ends::Space => [b' ', b'\t', 0x0b, 0x0c, 0xc2, 0xe1, 0xe2, 0xe3]
                .into_iter()
                .for_each(&mut stop),
            Ends::Positions(_) => {}
        }
        if form.quote_anywhere {
            stop(b'"');
        }
        Self {
            t,
            at: from,
            form,
            stops,
        }
    }

    fn rest(&self) -> &'t str {
        self.t.get(self.at..).unwrap_or_default()
    }

    /// The bytes of the delimiter the text goes on with.
    fn delimiter(&self) -> Option<usize> {
        let rest = self.rest();
        match &self.form.ends {
            Ends::At(ds) => ds.iter().find(|d| rest.starts_with(d.as_str())).map(String::len),
            Ends::Space => {
                let n = rest.len() - rest.trim_start_matches(is_space).len();
                (n > 0).then_some(n)
            }
            Ends::Positions(_) => None,
        }
    }

    /// The quoted part whose quote is here, added to `field`.
    fn quoted(&mut self, field: &mut Field) {
        self.at += 1;
        loop {
            let rest = self.rest();
            let stop = if self.form.quotes_span_lines {
                rest.find('"')
            } else {
                rest.find(['"', '\r', '\n'])
            };
            let end = self.at + stop.unwrap_or(rest.len());
            field.add(self.t, self.at..end);
            self.at = end;
            if !self.rest().starts_with('"') {
                return;
            }
            self.at = end + 1;
            if !self.rest().starts_with('"') {
                return;
            }
            // (two quotes are one)
            field.add(self.t, self.at..self.at + 1);
            self.at += 1;
            if field.len() > self.form.max_cell {
                return;
            }
        }
    }

    /// Reads a record into `fields`.
    fn read(&mut self, fields: &mut Vec<Field>) -> Read {
        fields.clear();
        if self.at >= self.t.len() {
            return Read::End;
        }
        if let Ends::Positions(ps) = &self.form.ends {
            return self.fixed(ps, fields);
        }
        let mut field = Field::At(self.at..self.at);
        let mut starts = true;
        loop {
            let Some(b) = self.t.as_bytes().get(self.at).copied() else {
                if field.len() > self.form.max_cell {
                    return Read::Long;
                }
                fields.push(field);
                return Read::Record { broken: false };
            };
            if b == b'"' && (starts || self.form.quote_anywhere) {
                self.quoted(&mut field);
                starts = false;
                continue;
            }
            if let Some(n) = self.delimiter() {
                if field.len() > self.form.max_cell {
                    return Read::Long;
                }
                self.at += n;
                fields.push(std::mem::replace(&mut field, Field::At(self.at..self.at)));
                starts = true;
                continue;
            }
            if matches!(b, b'\r' | b'\n') {
                if field.len() > self.form.max_cell {
                    return Read::Long;
                }
                self.at += if self.rest().starts_with("\r\n") { 2 } else { 1 };
                fields.push(field);
                return Read::Record { broken: true };
            }
            // a character, then those up to one that may be another thing
            let from = self.at;
            let first = self.rest().chars().next().map_or(1, char::len_utf8);
            let plain = self.t.as_bytes().get(from + first..).unwrap_or_default();
            let stop = |b: &u8| self.stops.get(usize::from(*b)).copied().unwrap_or(true);
            self.at = from + first + plain.iter().position(stop).unwrap_or(plain.len());
            field.add(self.t, from..self.at);
            starts = false;
            if field.len() > self.form.max_cell {
                return Read::Long;
            }
        }
    }

    /// Reads a record of fixed positions: the quotes stay in the fields, a line break after an odd number of them being
    /// one of a field.
    fn fixed(&mut self, ps: &[usize], fields: &mut Vec<Field>) -> Read {
        let mut quoted = false;
        let from = self.at;
        let rest = self.rest();
        let end = rest.bytes().position(|b| {
            quoted ^= b == b'"' && self.form.quotes_span_lines;
            !quoted && matches!(b, b'\r' | b'\n')
        });
        let end = end.unwrap_or(rest.len());
        let line = self.t.get(from..from + end).unwrap_or_default();
        self.at = from + end;
        if self.at < self.t.len() {
            self.at += if self.rest().starts_with("\r\n") { 2 } else { 1 };
        }
        let ascii = line.is_ascii();
        let place = |p: usize| match ascii {
            true => p.min(line.len()),
            false => line.char_indices().nth(p).map_or(line.len(), |(at, _)| at),
        };
        for (i, p) in ps.iter().enumerate() {
            let start = place(*p);
            let end = ps.get(i + 1).map_or(line.len(), |next| place(*next)).max(start);
            if end - start > self.form.max_cell {
                return Read::Long;
            }
            fields.push(Field::At(from + start..from + end));
        }
        // (the reader of [`super::source`] counts the same steps for the last one)
        Read::Record { broken: true }
    }
}

/// How many fields the first record of `t` has.
pub(super) fn first_width(t: &str, form: &Form) -> usize {
    let mut fields = Vec::new();
    match Records::new(t, 0, form).read(&mut fields) {
        Read::Record { .. } => fields.len(),
        Read::End | Read::Long => 0,
    }
}

/// The records of `t` as `width` columns, part after part; `None`: a field is too long, or the text too large.
pub(super) fn parts(t: &str, form: &Form, width: usize) -> Option<Vec<Part>> {
    /// The smallest part worth a thread.
    const LEAST: usize = if cfg!(test) { 40 } else { 256 << 10 };
    let free = !form.quotes_span_lines || !t.as_bytes().contains(&b'"');
    let most = if free {
        csvscan::threads().saturating_mul(4)
    } else {
        1
    };
    let count = (t.len() / LEAST).clamp(1, most.max(1));
    // each part starts after a line feed: never within a record, nor between the two bytes of a line break
    let mut cuts = vec![0usize];
    for k in 1..count {
        let ideal = (t.len() / count)
            .saturating_mul(k)
            .max(cuts.last().copied().unwrap_or(0));
        let after = t.as_bytes().get(ideal..).unwrap_or_default();
        let Some(n) = after.iter().position(|b| *b == b'\n') else {
            break;
        };
        if ideal + n + 1 < t.len() {
            cuts.push(ideal + n + 1);
        }
    }
    cuts.dedup();
    let one = |k: usize| {
        let from = cuts.get(k).copied()?;
        let end = cuts.get(k + 1).copied().unwrap_or(t.len());
        part(t.get(..end)?, from, form, width)
    };
    let made = super::columns::on_pool(cuts.len(), one);
    made.into_iter().collect()
}

/// The records of `t` from `from` on.
fn part(t: &str, from: usize, form: &Form, width: usize) -> Option<Part> {
    let mut out = Part::new(width);
    let mut records = Records::new(t, from, form);
    let mut fields = Vec::new();
    loop {
        match records.read(&mut fields) {
            Read::End => return Some(out),
            Read::Long => return None,
            Read::Record { broken } => {
                let mut places = fields.iter();
                out.record(fields.len(), broken, |_| {
                    places.next().map(|f| match f {
                        Field::At(r) => Ok(r.clone()),
                        Field::Own(s) => Err(s.as_str()),
                    })
                })
                .then_some(())?;
            }
        }
    }
}
