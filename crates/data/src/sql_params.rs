//! The parameters of a native query (`Value.NativeQuery(target, query, parameters)`) for the
//! connectors that send it as text: each parameter marker outside quotes and comments becomes the
//! dialect's placeholder, its value bound apart from the text ([`placeholders`], PostgreSQL), or
//! the connector's literal for its value ([`bind_markers`], MySQL).
//!
//! Role: write parameter sql

use crate::connect::Arg;

/// How a dialect's query text is read to find its markers ([`placeholders`], [`bind_markers`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lexis {
    /// `'…'` (`E'…'` with backslash escapes), `"…"` identifiers, `$tag$…$tag$`, `--` and nested
    /// `/* */` comments; positional markers `$1`, `$2`…
    Postgres,
    /// `'…'` and `"…"` with backslash escapes, `` `…` `` identifiers, `-- `, `#` and `/* */`
    /// comments; positional markers `?`, in order.
    MySql,
}

/// Most parameters of one query.
const MAX_PARAMETERS: usize = 10_000;

/// `query` with its parameters written in: with a record, each `@name` naming a field (ASCII case
/// ignored; other `@` names stay as written); with a list, the positional markers, each naming an
/// item (`$n` the n-th, `?` the next; MySQL wants as many `?` as items). Each value is the text
/// `literal` writes for it, in parentheses when it starts with a minus sign, so `x-@p` stays a
/// subtraction. A null or empty `parameters` leaves the query as written. Field names are
/// regular (a letter or `_`, then letters, digits, `_`), each given once.
pub fn bind_markers(
    query: &str,
    lexis: Lexis,
    parameters: &Arg,
    literal: &dyn Fn(&Arg) -> Result<String, String>,
) -> Result<String, String> {
    let Some((params, found)) = find(query, lexis, parameters)? else {
        return Ok(query.to_string());
    };
    let mut lits = Vec::with_capacity(params.len());
    for (label, v) in params {
        let l = literal(v).map_err(|e| format!("Value.NativeQuery: the parameter {label}: {e}"))?;
        lits.push(if l.starts_with('-') { format!("({l})") } else { l });
    }
    Ok(splice(query, &found, |m| {
        lits.get(m.param).cloned().unwrap_or_default()
    }))
}

/// A query whose markers became the dialect's placeholders, with the values to bind to them.
#[derive(Debug, Clone, PartialEq)]
pub struct Placeholders<T> {
    /// The query: PostgreSQL's `$1`, `$2`… numbered by each parameter's first marker; MySQL's
    /// `?`, one per marker.
    pub query: String,
    /// The value of each placeholder, in order: one per parameter the query names (PostgreSQL),
    /// one per marker (MySQL).
    pub values: Vec<T>,
}

/// `query` with the markers [`bind_markers`] finds turned into placeholders, so the values are
/// sent apart from the text: each parameter `encode`d (all of them, so a value that cannot be
/// sent is refused even when no marker names it), a parameter no marker names left out. A null
/// or empty `parameters` leaves the query as written, with no values.
pub fn placeholders<T: Clone>(
    query: &str,
    lexis: Lexis,
    parameters: &Arg,
    encode: &dyn Fn(&Arg) -> Result<T, String>,
) -> Result<Placeholders<T>, String> {
    let Some((params, found)) = find(query, lexis, parameters)? else {
        return Ok(Placeholders {
            query: query.to_string(),
            values: Vec::new(),
        });
    };
    let mut encoded = Vec::with_capacity(params.len());
    for (label, v) in params {
        encoded.push(encode(v).map_err(|e| format!("Value.NativeQuery: the parameter {label}: {e}"))?);
    }
    // a parameter's placeholder number (PostgreSQL), given at its first marker
    let mut number: Vec<Option<usize>> = vec![None; encoded.len()];
    let mut values = Vec::new();
    let query = splice(query, &found, |m| match lexis {
        Lexis::MySql => {
            values.extend(encoded.get(m.param).cloned());
            "?".to_string()
        }
        Lexis::Postgres => {
            let n = match number.get(m.param).copied().flatten() {
                Some(n) => n,
                None => {
                    values.extend(encoded.get(m.param).cloned());
                    if let Some(slot) = number.get_mut(m.param) {
                        *slot = Some(values.len());
                    }
                    values.len()
                }
            };
            format!("${n}")
        }
    });
    Ok(Placeholders { query, values })
}

/// A marker of the query: its bytes and the parameter it names (a record's field or a list's
/// item, by position).
struct Marker {
    start: usize,
    end: usize,
    param: usize,
}

/// The parameters, each with the label errors name it by, and the query's markers.
type Found<'p> = (Vec<(String, &'p Arg)>, Vec<Marker>);

/// What [`Found`] holds; `None` when there are no parameters.
fn find<'p>(query: &str, lexis: Lexis, parameters: &'p Arg) -> Result<Option<Found<'p>>, String> {
    let (params, markers) = match parameters {
        Arg::Null => return Ok(None),
        Arg::Record(f) if f.is_empty() => return Ok(None),
        Arg::List(l) if l.is_empty() => return Ok(None),
        Arg::Record(fields) => {
            if fields.len() > MAX_PARAMETERS {
                return Err(format!(
                    "Value.NativeQuery: more than {MAX_PARAMETERS} parameters"
                ));
            }
            let mut named: Vec<String> = Vec::with_capacity(fields.len());
            for (name, _) in fields {
                let regular = name
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                    && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                if !regular {
                    return Err(format!(
                        "Value.NativeQuery: the parameter name `{name}` is not a regular name"
                    ));
                }
                let folded = name.to_ascii_lowercase();
                if named.contains(&folded) {
                    return Err(format!(
                        "Value.NativeQuery: the parameter `{name}` is given twice"
                    ));
                }
                named.push(folded);
            }
            let params = fields.iter().map(|(n, v)| (format!("`{n}`"), v)).collect();
            (params, Markers::Named(named))
        }
        Arg::List(items) => {
            if items.len() > MAX_PARAMETERS {
                return Err(format!(
                    "Value.NativeQuery: more than {MAX_PARAMETERS} parameters"
                ));
            }
            let params = items
                .iter()
                .enumerate()
                .map(|(i, v)| ((i + 1).to_string(), v))
                .collect();
            (params, Markers::Positional(items.len()))
        }
        _ => {
            return Err("Value.NativeQuery: the parameters are a record (`@name`) or a list".into());
        }
    };
    let mut s = Scan {
        b: query.as_bytes(),
        query,
        lexis,
        found: Vec::new(),
        next: 0,
    };
    s.run(&markers)?;
    if let (Lexis::MySql, Markers::Positional(count)) = (lexis, &markers)
        && s.next != *count
    {
        return Err(format!(
            "Value.NativeQuery: the query has {} `?` markers for {count} parameters",
            s.next
        ));
    }
    Ok(Some((params, s.found)))
}

/// `query` with each marker replaced by `with` it.
fn splice(query: &str, found: &[Marker], mut with: impl FnMut(&Marker) -> String) -> String {
    let mut out = String::with_capacity(query.len());
    let mut copied = 0;
    for m in found {
        out.push_str(query.get(copied..m.start).unwrap_or_default());
        out.push_str(&with(m));
        copied = m.end;
    }
    out.push_str(query.get(copied..).unwrap_or_default());
    out
}

/// The parameters markers name: the lower-case names of a record's fields, or a list's length.
enum Markers {
    Named(Vec<String>),
    Positional(usize),
}

/// A pass over the query, collecting its markers.
struct Scan<'q> {
    b: &'q [u8],
    query: &'q str,
    lexis: Lexis,
    found: Vec<Marker>,
    /// The `?` markers met so far (MySQL).
    next: usize,
}

/// A byte that continues an identifier (non-ASCII bytes are parts of letters).
fn ident_byte(c: u8, lexis: Lexis) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80 || (c == b'$' && lexis == Lexis::Postgres)
}

impl Scan<'_> {
    fn at(&self, i: usize) -> Option<u8> {
        self.b.get(i).copied()
    }

    /// Notes the marker at `start..end`, naming parameter `param`.
    fn mark(&mut self, start: usize, end: usize, param: usize) {
        self.found.push(Marker { start, end, param });
    }

    /// Whether the byte before `i` continues an identifier.
    fn after_ident(&self, i: usize) -> bool {
        i.checked_sub(1)
            .and_then(|p| self.at(p))
            .is_some_and(|c| ident_byte(c, self.lexis))
    }

    fn run(&mut self, markers: &Markers) -> Result<(), String> {
        let mut i = 0;
        while let Some(c) = self.at(i) {
            i = match c {
                b'\'' => {
                    let escapes = self.lexis == Lexis::MySql
                        || (i > 0 && matches!(self.at(i - 1), Some(b'E' | b'e')) && !self.after_ident(i - 1));
                    self.quoted(i, b'\'', escapes)
                }
                b'"' => self.quoted(i, b'"', self.lexis == Lexis::MySql),
                b'`' if self.lexis == Lexis::MySql => self.quoted(i, b'`', false),
                b'-' if self.at(i + 1) == Some(b'-')
                    && (self.lexis == Lexis::Postgres
                        || self
                            .at(i + 2)
                            .is_none_or(|c| c.is_ascii_whitespace() || c.is_ascii_control())) =>
                {
                    self.line_end(i)
                }
                b'#' if self.lexis == Lexis::MySql => self.line_end(i),
                b'/' if self.at(i + 1) == Some(b'*') => self.block_end(i),
                b'$' if self.lexis == Lexis::Postgres && !self.after_ident(i) => self.dollar(i, markers)?,
                b'?' if self.lexis == Lexis::MySql => {
                    if let Markers::Positional(count) = markers {
                        if self.next >= *count {
                            return Err(format!(
                                "Value.NativeQuery: the query has more `?` markers than the {count} parameters"
                            ));
                        }
                        self.mark(i, i + 1, self.next);
                        self.next += 1;
                    }
                    i + 1
                }
                b'@' if !self.after_ident(i) && i.checked_sub(1).and_then(|p| self.at(p)) != Some(b'@') => {
                    self.named(i, markers)
                }
                _ => i + 1,
            };
        }
        Ok(())
    }

    /// The end of a quoted text or name opened at `i`: the quote doubled inside, and with
    /// `escapes` a backslash taking the next byte. Unterminated: the end of the query.
    fn quoted(&self, i: usize, q: u8, escapes: bool) -> usize {
        let mut j = i + 1;
        while let Some(c) = self.at(j) {
            if escapes && c == b'\\' {
                j += 2;
            } else if c == q {
                if self.at(j + 1) == Some(q) {
                    j += 2;
                } else {
                    return j + 1;
                }
            } else {
                j += 1;
            }
        }
        self.b.len()
    }

    fn line_end(&self, i: usize) -> usize {
        self.b
            .get(i..)
            .and_then(|r| r.iter().position(|&c| c == b'\n'))
            .map_or(self.b.len(), |p| i + p + 1)
    }

    /// The end of a `/* */` comment opened at `i`; PostgreSQL's nest.
    fn block_end(&self, i: usize) -> usize {
        let mut depth = 0usize;
        let mut j = i;
        while j < self.b.len() {
            match (self.at(j), self.at(j + 1)) {
                (Some(b'/'), Some(b'*')) if depth == 0 || self.lexis == Lexis::Postgres => {
                    depth += 1;
                    j += 2;
                }
                (Some(b'*'), Some(b'/')) => {
                    depth = depth.saturating_sub(1);
                    j += 2;
                    if depth == 0 {
                        return j;
                    }
                }
                _ => j += 1,
            }
        }
        self.b.len()
    }

    /// At a PostgreSQL `$`: a positional marker `$n`, a dollar-quoted text `$tag$…$tag$`, or
    /// neither.
    fn dollar(&mut self, i: usize, markers: &Markers) -> Result<usize, String> {
        let digits = self
            .b
            .get(i + 1..)
            .map_or(0, |r| r.iter().take_while(|c| c.is_ascii_digit()).count());
        if digits > 0 {
            let end = i + 1 + digits;
            if let Markers::Positional(count) = markers {
                let n: usize = self
                    .query
                    .get(i + 1..end)
                    .and_then(|t| t.parse().ok())
                    .unwrap_or(usize::MAX);
                let Some(k) = n.checked_sub(1).filter(|k| k < count) else {
                    return Err(format!(
                        "Value.NativeQuery: the query's marker ${} has no parameter ({} given)",
                        self.query.get(i + 1..end).unwrap_or_default(),
                        count
                    ));
                };
                self.mark(i, end, k);
            }
            return Ok(end);
        }
        // a tag: empty, or a letter or `_` then letters, digits, `_`
        let tag_len = match self.at(i + 1) {
            Some(c) if c.is_ascii_alphabetic() || c == b'_' || c >= 0x80 => {
                self.b.get(i + 1..).map_or(0, |r| {
                    r.iter().take_while(|&&c| ident_byte(c, Lexis::MySql)).count()
                })
            }
            _ => 0,
        };
        if self.at(i + 1 + tag_len) != Some(b'$') {
            return Ok(i + 1);
        }
        let open = self.b.get(i..i + 2 + tag_len).unwrap_or_default();
        let body = i + 2 + tag_len;
        Ok(self
            .b
            .get(body..)
            .and_then(|r| r.windows(open.len()).position(|w| w == open))
            .map_or(self.b.len(), |p| body + p + open.len()))
    }

    /// At `@`: a named marker when the name is a field of the record.
    fn named(&mut self, i: usize, markers: &Markers) -> usize {
        let len = self.b.get(i + 1..).map_or(0, |r| {
            r.iter().take_while(|&&c| ident_byte(c, Lexis::MySql)).count()
        });
        let end = i + 1 + len;
        let starts = self
            .at(i + 1)
            .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_');
        if let (true, Markers::Named(named)) = (starts, markers)
            && let Some(name) = self.query.get(i + 1..end)
            && let Some(k) = named.iter().position(|n| name.eq_ignore_ascii_case(n))
        {
            self.mark(i, end, k);
        }
        end.max(i + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(a: &Arg) -> Result<String, String> {
        match a {
            Arg::Null => Ok("NULL".into()),
            Arg::Number(x) => Ok(format!("{x}")),
            Arg::Text(t) => Ok(format!("'{}'", t.replace('\'', "''"))),
            _ => Err("not supported".into()),
        }
    }

    fn rec(f: &[(&str, Arg)]) -> Arg {
        Arg::Record(f.iter().map(|(n, v)| (n.to_string(), v.clone())).collect())
    }

    #[test]
    fn named_markers_outside_quotes_and_comments_take_their_literals() {
        let p = rec(&[("id", Arg::Number(-2.0)), ("Who", Arg::Text("O'B".into()))]);
        let q = "select '@id', \"@id\", $$ @id $$, $t$ @who $t$ /* @id /* @id */ @id */ \
                 from t where id = @ID and x-@id > 0 and w = @who and a@id = @idx -- @id\nand v = @@id";
        assert_eq!(
            bind_markers(q, Lexis::Postgres, &p, &lit).unwrap(),
            "select '@id', \"@id\", $$ @id $$, $t$ @who $t$ /* @id /* @id */ @id */ \
             from t where id = (-2) and x-(-2) > 0 and w = 'O''B' and a@id = @idx -- @id\nand v = @@id"
        );
        let q = "select '\\'@id', `@id`, \"x\\\"@id\" # @id\n, @id -- @id\n, 1--@id";
        assert_eq!(
            bind_markers(q, Lexis::MySql, &p, &lit).unwrap(),
            "select '\\'@id', `@id`, \"x\\\"@id\" # @id\n, (-2) -- @id\n, 1--(-2)"
        );
        // PostgreSQL's standard strings keep a backslash; E strings escape with it
        assert_eq!(
            bind_markers("'\\' @id E'\\' @id'", Lexis::Postgres, &p, &lit).unwrap(),
            "'\\' (-2) E'\\' @id'"
        );
    }

    #[test]
    fn positional_markers_take_the_list_in_order() {
        let p = Arg::List(vec![Arg::Number(1.0), Arg::Text("a?".into())]);
        assert_eq!(
            bind_markers("select $2, $1, '$1', a$1, $2", Lexis::Postgres, &p, &lit).unwrap(),
            "select 'a?', 1, '$1', a$1, 'a?'"
        );
        assert!(bind_markers("select $3", Lexis::Postgres, &p, &lit).is_err());
        assert_eq!(
            bind_markers("select ?, '?', ?", Lexis::MySql, &p, &lit).unwrap(),
            "select 1, '?', 'a?'"
        );
        assert!(bind_markers("select ?", Lexis::MySql, &p, &lit).is_err());
        assert!(bind_markers("select ?, ?, ?", Lexis::MySql, &p, &lit).is_err());
    }

    #[test]
    fn markers_become_placeholders_with_their_values_in_order() {
        let same = |a: &Arg| -> Result<Arg, String> { lit(a).map(|_| a.clone()) };
        let who = Arg::Text("O'B\\ \"x\"".into());
        let p = rec(&[("id", Arg::Number(-2.0)), ("who", who.clone())]);
        let b = placeholders(
            "select @who, '@id', x-@id, @WHO -- @id",
            Lexis::Postgres,
            &p,
            &same,
        )
        .unwrap();
        assert_eq!(b.query, "select $1, '@id', x-$2, $1 -- @id");
        assert_eq!(b.values, [who.clone(), Arg::Number(-2.0)]);
        let b = placeholders("select @id + @id, `@who`", Lexis::MySql, &p, &same).unwrap();
        assert_eq!(b.query, "select ? + ?, `@who`");
        assert_eq!(b.values, [Arg::Number(-2.0), Arg::Number(-2.0)]);
        // positional markers renumbered by first use; an item no marker names is not bound
        let l = Arg::List(vec![Arg::Number(1.0), Arg::Text("a?".into()), Arg::Null]);
        let b = placeholders("select $2, $1, '$1', a$1, $2", Lexis::Postgres, &l, &same).unwrap();
        assert_eq!(b.query, "select $1, $2, '$1', a$1, $1");
        assert_eq!(b.values, [Arg::Text("a?".into()), Arg::Number(1.0)]);
        let b = placeholders("select ?, '?', ?, ?", Lexis::MySql, &l, &same).unwrap();
        assert_eq!(b.query, "select ?, '?', ?, ?");
        assert_eq!(b.values.len(), 3);
        // no parameters: the query as written; a value that cannot be sent is refused unused
        let b = placeholders("select $1", Lexis::Postgres, &Arg::Null, &same).unwrap();
        assert_eq!((b.query.as_str(), b.values.len()), ("select $1", 0));
        let bad = rec(&[("a", Arg::Logical(true))]);
        assert!(placeholders("select 1", Lexis::Postgres, &bad, &same).is_err());
    }

    #[test]
    fn bad_parameters_are_refused() {
        let q = "select @a";
        assert_eq!(bind_markers(q, Lexis::MySql, &Arg::Null, &lit).unwrap(), q);
        assert!(bind_markers(q, Lexis::MySql, &rec(&[("a b", Arg::Null)]), &lit).is_err());
        assert!(bind_markers(q, Lexis::MySql, &rec(&[("a", Arg::Null), ("A", Arg::Null)]), &lit).is_err());
        assert!(bind_markers(q, Lexis::MySql, &rec(&[("a", Arg::Logical(true))]), &lit).is_err());
        assert!(bind_markers(q, Lexis::MySql, &Arg::Text("x".into()), &lit).is_err());
        // unterminated quotes and comments, a lone `$` or `@`: no panic
        for q in ["'@a", "\"", "/* @a", "$x$ @a", "$", "@", "a$", "$1", "E'", "?"] {
            let _ = bind_markers(q, Lexis::Postgres, &rec(&[("a", Arg::Null)]), &lit);
            let _ = bind_markers(q, Lexis::MySql, &Arg::List(vec![Arg::Null]), &lit);
            let _ = placeholders(q, Lexis::Postgres, &Arg::List(vec![Arg::Null]), &lit);
            let _ = placeholders(q, Lexis::MySql, &rec(&[("a", Arg::Null)]), &lit);
        }
    }
}
