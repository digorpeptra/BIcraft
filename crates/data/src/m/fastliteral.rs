//! The fast path of a typed `#table` literal of plain values, as `table.import {csv}` writes one
//! (docs/formats/data-sources.md, *Fast reading of table literals*).
//!
//! Role: parse m-expression (fast-path)
//!
//! ```text
//! let
//!     Source = #table(type table [#"Day" = date, #"City" = text], {
//!         {#date(2024, 1, 31), "Lyon"},
//!         {null, "Lille"}
//!     })
//! in
//!     Source
//! ```
//!
//! The rows are read once from the text into columns: no token, expression or M value is made of a
//! cell. Taken are the types text, `Int64.Type`, number, `Currency.Type`, date, datetime and
//! logical, with literals of the column's own type and nulls; numbers and dates go through the
//! evaluator's own conversions. Anything else (another type, step or form, a value of another type,
//! a comment, a text or a table past a cap) gives `None`, and the evaluator reads the query, with
//! its answer or its error.

use super::ast::Expr;
use super::convert::make_date;
use super::csvrows::Column;
use super::eval::date_ticks;
use super::fastload::{Conv, chunk};
use super::lib::datetime::clock_ticks;
use super::parse_shared;
use super::value::{Facet, Kind, MType, Num, Value};
use crate::{CellValue, Chunk, DataType, Error, Limits, SourceOptions, Values};

/// The names a type is read by, which another query may take.
const TYPE_NAMES: [&str; 2] = ["Int64.Type", "Currency.Type"];
/// More than the evaluator's steps for a cell or a row: a literal near the step budget is left to
/// it.
const STEPS: u64 = 16;
/// The rows read between two looks at the cancel flag.
const LOOK_EVERY: usize = 4096;

/// The table of the literal `text`, its texts as distinct values and codes when `packed`; `None`
/// when the evaluator must read it. The error is the one of a shared query over a cap, which it
/// would report too.
pub(super) fn load(text: &str, opts: &SourceOptions, packed: bool) -> Option<Result<Chunk, Error>> {
    if opts.by_rows || opts.reuse.is_some() {
        return None;
    }
    if opts.shared.iter().any(|(n, _)| TYPE_NAMES.contains(&n.as_str())) {
        return None;
    }
    let table = read(text, opts, packed)?;
    for (name, text) in &opts.shared {
        let parsed: Result<Expr, Error> = parse_shared(name, text, &opts.limits);
        if let Err(e) = parsed {
            return Some(Err(e));
        }
    }
    Some(Ok(table))
}

fn read(text: &str, opts: &SourceOptions, packed: bool) -> Option<Chunk> {
    let limits = &opts.limits;
    let mut r = Reader { text, at: 0, limits };
    r.word("let")?;
    let step = r.name()?;
    r.expect(b'=')?;
    r.word("#table")?;
    r.expect(b'(')?;
    r.word("type")?;
    r.word("table")?;
    r.expect(b'[')?;
    let mut cols: Vec<Conv> = Vec::new();
    loop {
        let name = r.name()?;
        r.expect(b'=')?;
        let ty = r.column_type()?;
        if cols.len() >= limits.max_columns {
            return None;
        }
        cols.push(Conv::new(name, &ty, None)?);
        if !r.comma_or(b']')? {
            break;
        }
    }
    r.expect(b',')?;
    r.expect(b'{')?;
    let types: Vec<DataType> = cols.iter().map(|c| c.declared).collect::<Option<_>>()?;
    let mut values: Vec<Column> = types.iter().map(|t| Column::new(*t, packed)).collect();
    let row_steps = STEPS.saturating_mul(cols.len() as u64 + 1);
    let (mut rows, mut steps) = (0usize, 0u64);
    let mut more = !r.take(b'}');
    while more {
        r.expect(b'{')?;
        for (i, (column, ty)) in values.iter_mut().zip(&types).enumerate() {
            if i > 0 {
                r.expect(b',')?;
            }
            r.cell(column, *ty)?;
        }
        r.expect(b'}')?;
        rows += 1;
        steps = steps.saturating_add(row_steps);
        if rows > limits.max_rows || steps > limits.max_steps {
            return None;
        }
        if rows.is_multiple_of(LOOK_EVERY) && opts.cancel.as_ref().is_some_and(super::Cancel::is_raised) {
            return None;
        }
        more = r.comma_or(b'}')?;
    }
    r.expect(b')')?;
    r.word("in")?;
    if r.name()? != step || !r.done() {
        return None;
    }
    let values: Vec<Values> = values
        .into_iter()
        .map(|mut c| {
            c.finish();
            c.values
        })
        .collect();
    // two columns of one name are the evaluator's to refuse
    chunk(&cols, values).ok()
}

/// The text of a query, read from `at` on; every method gives `None` where the text is not what it
/// reads.
struct Reader<'t> {
    text: &'t str,
    at: usize,
    limits: &'t Limits,
}

impl<'t> Reader<'t> {
    fn rest(&self) -> &'t [u8] {
        self.text.as_bytes().get(self.at..).unwrap_or_default()
    }

    fn blanks(&mut self) {
        let blank = |c: &&u8| matches!(**c, b' ' | b'\n' | b'\r' | b'\t');
        self.at += self.rest().iter().take_while(blank).count();
    }

    fn done(&mut self) -> bool {
        self.blanks();
        self.rest().is_empty()
    }

    /// Whether `c` is next, which is then read.
    fn take(&mut self, c: u8) -> bool {
        self.blanks();
        let next = self.rest().first() == Some(&c);
        self.at += usize::from(next);
        next
    }

    fn expect(&mut self, c: u8) -> Option<()> {
        self.take(c).then_some(())
    }

    /// Reads a comma (`true`: another item follows) or the `end` of the list.
    fn comma_or(&mut self, end: u8) -> Option<bool> {
        if self.take(b',') {
            return Some(true);
        }
        self.expect(end).map(|()| false)
    }

    /// The bytes of a word: letters, digits, `_`, `.` and a leading `#`.
    fn any_word(&mut self) -> &'t str {
        self.blanks();
        let of_word = |(i, c): &(usize, &u8)| {
            c.is_ascii_alphanumeric() || matches!(**c, b'_' | b'.') || (*i == 0 && **c == b'#')
        };
        let n = self.rest().iter().enumerate().take_while(of_word).count();
        let word = self.text.get(self.at..self.at + n).unwrap_or_default();
        self.at += n;
        word
    }

    fn word(&mut self, want: &str) -> Option<()> {
        (self.any_word() == want).then_some(())
    }

    /// A quoted identifier, or a step named by letters only that is no keyword.
    fn name(&mut self) -> Option<String> {
        self.blanks();
        if self.rest().starts_with(b"#\"") {
            self.at += 1;
            let mut name = String::new();
            self.quoted(|t| name.push_str(t))?;
            return Some(name);
        }
        (self.any_word() == "Source").then(|| "Source".to_string())
    }

    fn column_type(&mut self) -> Option<MType> {
        Some(match self.any_word() {
            "text" => MType::prim(Kind::Text),
            "Int64.Type" => MType::facet(Kind::Number, Facet::Int64),
            "number" => MType::prim(Kind::Number),
            "Currency.Type" => MType::facet(Kind::Number, Facet::Currency),
            "date" => MType::prim(Kind::Date),
            "datetime" => MType::prim(Kind::DateTime),
            "logical" => MType::prim(Kind::Logical),
            _ => return None,
        })
    }

    /// A text between quotes, given to `f` piece by piece, its escapes read as the lexer reads
    /// them.
    fn quoted(&mut self, mut f: impl FnMut(&str)) -> Option<()> {
        self.expect(b'"')?;
        let mut len = 0usize;
        loop {
            let n = self.rest().iter().position(|c| matches!(c, b'"' | b'#'))?;
            let piece = self.text.get(self.at..self.at + n)?;
            self.at += n;
            len += n;
            if n > 0 {
                f(piece);
            }
            match self.rest() {
                [b'"', b'"', ..] => {
                    f("\"");
                    len += 1;
                    self.at += 2;
                }
                [b'#', b'(', escape @ ..] => {
                    let end = escape.iter().take(9).position(|c| *c == b')')?;
                    let c = escaped(escape.get(..end)?)?;
                    f(c.encode_utf8(&mut [0; 4]));
                    len += c.len_utf8();
                    self.at += end + 3;
                }
                [b'#', ..] => {
                    f("#");
                    len += 1;
                    self.at += 1;
                }
                _ => {
                    self.at += 1;
                    return (len <= self.limits.max_cell_bytes).then_some(());
                }
            }
        }
    }

    /// The digits of a number, which ends where they do.
    fn digits(&mut self) -> Option<&'t str> {
        let rest = self.rest();
        let whole = |from: usize| {
            let digits = rest.get(from..).unwrap_or_default();
            digits.iter().take_while(|c| c.is_ascii_digit()).count()
        };
        let mut n = whole(0);
        if n == 0 {
            return None;
        }
        if rest.get(n) == Some(&b'.') {
            let decimals = whole(n + 1);
            if decimals == 0 {
                return None;
            }
            n += 1 + decimals;
        }
        if matches!(rest.get(n), Some(b'e' | b'E')) {
            let sign = usize::from(matches!(rest.get(n + 1), Some(b'+' | b'-')));
            let power = whole(n + 1 + sign);
            if power == 0 {
                return None;
            }
            n += 1 + sign + power;
        }
        // the lexer's own bound on a number's text
        if n > 400 || !matches!(rest.get(n)?, b' ' | b'\n' | b'\r' | b'\t' | b',' | b'}' | b')') {
            return None;
        }
        let digits = self.text.get(self.at..self.at + n)?;
        self.at += n;
        Some(digits)
    }

    /// A number, negated when a `-` stands before it.
    fn number(&mut self) -> Option<Num> {
        let negative = self.take(b'-');
        let n = match self.rest().first()? {
            b'#' => match self.any_word() {
                "#nan" => Num::F(f64::NAN),
                "#infinity" => Num::F(f64::INFINITY),
                _ => return None,
            },
            _ => Num::parse(self.digits()?)?,
        };
        Some(if negative { n.neg() } else { n })
    }

    /// `(a, b, …)`: the arguments of a date or time.
    fn arguments<const N: usize>(&mut self) -> Option<[f64; N]> {
        self.expect(b'(')?;
        let mut out = [0f64; N];
        for (i, x) in out.iter_mut().enumerate() {
            if i > 0 {
                self.expect(b',')?;
            }
            *x = self.number()?.f();
        }
        self.expect(b')')?;
        Some(out)
    }

    /// The next cell, into a column of type `t`.
    fn cell(&mut self, column: &mut Column, t: DataType) -> Option<()> {
        self.blanks();
        let first = *self.rest().first()?;
        if t == DataType::String && first == b'"' {
            return self.text_cell(column);
        }
        if first == b'n' {
            self.word("null")?;
            column.push(CellValue::Null);
            return Some(());
        }
        let v = match t {
            DataType::Boolean => match self.any_word() {
                "true" => Value::Logical(true),
                "false" => Value::Logical(false),
                _ => return None,
            },
            DataType::DateTime => match self.any_word() {
                "#date" => Value::Date(day(self.arguments()?)?),
                "#datetime" => {
                    let [y, m, d, h, mi, s] = self.arguments()?;
                    let start = date_ticks(day([y, m, d])?).ok()?;
                    Value::DateTime(start.checked_add(clock_ticks(h, mi, s).ok()?)?)
                }
                _ => return None,
            },
            DataType::Int64 | DataType::Double | DataType::Decimal => Value::Number(self.number()?),
            _ => return None,
        };
        let cell = super::cell(&v, Some(t), false).ok()?;
        let strict = crate::value::Coercion {
            parse_text: false,
            format_text: false,
        };
        column.push(crate::value::coerce(cell, t, strict).ok()?);
        Some(())
    }

    fn text_cell(&mut self, column: &mut Column) -> Option<()> {
        // the usual text, without a quote or an escape in it: taken where it is
        let body = self.rest().get(1..)?;
        let n = body.iter().position(|c| matches!(c, b'"' | b'#'))?;
        if body.get(n) == Some(&b'"') && body.get(n + 1) != Some(&b'"') && n <= self.limits.max_cell_bytes {
            column.push_text(self.text.get(self.at + 1..self.at + 1 + n)?);
            self.at += n + 2;
            return Some(());
        }
        let mut text = String::new();
        self.quoted(|t| text.push_str(t))?;
        column.push_text(&text);
        Some(())
    }
}

/// The character `#(…)` stands for; `None` for several, or one the lexer refuses.
fn escaped(body: &[u8]) -> Option<char> {
    Some(match body {
        b"cr" => '\r',
        b"lf" => '\n',
        b"tab" => '\t',
        b"#" => '#',
        hex if matches!(hex.len(), 4 | 8) && hex.iter().all(u8::is_ascii_hexdigit) => {
            let hex = std::str::from_utf8(hex).ok()?;
            char::from_u32(u32::from_str_radix(hex, 16).ok()?)?
        }
        _ => return None,
    })
}

/// The day of `#date(y, m, d)`.
fn day(parts: [f64; 3]) -> Option<i64> {
    let [y, m, d] = parts.map(crate::value::int_from_f64);
    make_date(y?, m?, d?).ok()
}
