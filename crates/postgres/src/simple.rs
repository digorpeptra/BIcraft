//! Statements that give the rows of one table one by one: `SELECT … FROM table [alias] [WHERE …]`, whatever wrote
//! them (the load's own filter, a view's definition, a query written by hand). Such a statement can be asked of a
//! part of the table's rows at a time ([`crate::parts`]).
//!
//! Role: parse sql query
//!
//! Only the shape is read here, by the lexical rules of the PostgreSQL documentation ("Lexical Structure"); what
//! the text does not settle (a name that is a view, a function that is not the same for two connections) is told
//! apart by the server. Anything not understood is no such statement: one connection reads it.

/// A piece of a statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A name or key word without quotes.
    Word,
    /// A name in double quotes.
    Quoted,
    Text,
    Number,
    Sign(u8),
}

#[derive(Debug, Clone, Copy)]
struct Token<'q> {
    kind: Kind,
    text: &'q str,
    at: usize,
}

impl Token<'_> {
    fn end(&self) -> usize {
        self.at.saturating_add(self.text.len())
    }

    fn is(&self, word: &str) -> bool {
        self.kind == Kind::Word && self.text.eq_ignore_ascii_case(word)
    }

    fn is_sign(&self, sign: u8) -> bool {
        self.kind == Kind::Sign(sign)
    }

    fn is_name(&self) -> bool {
        matches!(self.kind, Kind::Word | Kind::Quoted)
    }
}

/// The longest statement looked at.
const MAX_TEXT: usize = 1 << 20;
/// The deepest query in a query.
const MAX_DEPTH: usize = 8;

/// The pieces of `q` without its spaces and comments; `None`: something here is not read (texts with escapes or
/// between dollars, a parameter, a text that does not end).
fn tokens(q: &str) -> Option<Vec<Token<'_>>> {
    if q.len() > MAX_TEXT {
        return None;
    }
    let b = q.as_bytes();
    let at = |i: usize| b.get(i).copied();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80;
    let mut out = Vec::new();
    let mut i = 0usize;
    while let Some(c) = at(i) {
        let from = i;
        let kind = match c {
            _ if c.is_ascii_whitespace() => {
                i = i.saturating_add(1);
                continue;
            }
            b'-' if at(i.saturating_add(1)) == Some(b'-') => {
                while at(i).is_some_and(|c| c != b'\n') {
                    i = i.saturating_add(1);
                }
                continue;
            }
            b'/' if at(i.saturating_add(1)) == Some(b'*') => {
                let end = q.get(i.saturating_add(2)..)?.find("*/")?;
                let inside = q.get(i.saturating_add(2)..)?.get(..end)?;
                // (a comment in a comment)
                if inside.contains("/*") {
                    return None;
                }
                i = i.saturating_add(end).saturating_add(4);
                continue;
            }
            b'$' => return None,
            b'\'' | b'"' => {
                i = i.saturating_add(1);
                loop {
                    let c2 = at(i)?;
                    i = i.saturating_add(1);
                    if c2 == c {
                        if at(i) != Some(c) {
                            break;
                        }
                        i = i.saturating_add(1);
                    }
                }
                if c == b'"' { Kind::Quoted } else { Kind::Text }
            }
            _ if c.is_ascii_digit() => {
                while at(i).is_some_and(|c| word(c) || c == b'.') {
                    i = i.saturating_add(1);
                }
                Kind::Number
            }
            _ if word(c) => {
                while at(i).is_some_and(|c| word(c) || c == b'$') {
                    i = i.saturating_add(1);
                }
                // (`E'…'`, `U&'…'`, `B'…'`, `N'…'`)
                if matches!(at(i), Some(b'\''))
                    || (matches!(at(i), Some(b'&')) && i == from.saturating_add(1))
                {
                    return None;
                }
                Kind::Word
            }
            _ => {
                i = i.saturating_add(1);
                Kind::Sign(c)
            }
        };
        let text = q.get(from..i)?;
        out.push(Token { kind, text, at: from });
    }
    Some(out)
}

/// `SELECT … FROM table [alias] [WHERE …]`, cut at the table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Simple {
    /// The text before the table and after it (its alias, the condition).
    before: String,
    after: String,
    /// The table's name as it is written.
    pub(crate) table: String,
}

/// The words that may follow the table of a query of its rows, or be no alias of it.
const AFTER: [&str; 26] = [
    "where",
    "group",
    "having",
    "order",
    "limit",
    "offset",
    "fetch",
    "for",
    "window",
    "union",
    "intersect",
    "except",
    "join",
    "inner",
    "left",
    "right",
    "full",
    "cross",
    "natural",
    "on",
    "using",
    "tablesample",
    "with",
    "returning",
    "into",
    "as",
];

impl Simple {
    /// `q` when it is such a statement: by its words alone, the server says the rest.
    pub(crate) fn of(q: &str) -> Option<Self> {
        Self::within(q, 0)
    }

    fn within(q: &str, depth: usize) -> Option<Self> {
        if depth > MAX_DEPTH {
            return None;
        }
        let mut tokens = tokens(q)?;
        // (one semicolon ends it)
        let end = match tokens.last() {
            Some(t) if t.is_sign(b';') => {
                let at = t.at;
                tokens.pop();
                at
            }
            _ => q.len(),
        };
        let first = tokens.first()?;
        let second = tokens.get(1)?;
        if !first.is("select") || second.is("distinct") || tokens.iter().any(|t| t.is_sign(b';')) {
            return None;
        }
        let mut open = 0usize;
        let mut from = None;
        for (i, t) in tokens.iter().enumerate() {
            match t.kind {
                Kind::Sign(b'(' | b'[') => open = open.saturating_add(1),
                Kind::Sign(b')' | b']') => open = open.checked_sub(1)?,
                _ if open > 0 => {}
                _ if t.is("from") => {
                    let before = i.checked_sub(1).and_then(|i| tokens.get(i));
                    // (`IS DISTINCT FROM`)
                    if before.is_some_and(|b| b.is("distinct")) {
                        continue;
                    }
                    if from.replace(i).is_some() {
                        return None;
                    }
                }
                _ => {}
            }
        }
        if open != 0 {
            return None;
        }
        let from = from?;
        let mut next = from.saturating_add(1);
        let source = tokens.get(next)?;
        let (table, start, stop) = if source.is_sign(b'(') {
            // a query in its place, which is one of rows too
            let (inside, close) = enclosed(&tokens, next)?;
            next = close.saturating_add(1);
            let inner = Self::within(q.get(source.end()..inside)?, depth.saturating_add(1))?;
            let after = q.get(tokens.get(next.checked_sub(1)?)?.end()..end)?;
            followed(&tokens, next, true)?;
            return Some(Simple {
                before: format!("{}{}", q.get(..source.end())?, inner.before),
                after: format!("{}\n){after}", inner.after),
                table: inner.table,
            });
        } else {
            if !source.is_name() || source.is("only") || source.is("lateral") || source.is("rows") {
                return None;
            }
            next = next.saturating_add(1);
            while tokens.get(next).is_some_and(|t| t.is_sign(b'.')) {
                if !tokens.get(next.saturating_add(1))?.is_name() {
                    return None;
                }
                next = next.saturating_add(2);
            }
            let last = tokens.get(next.checked_sub(1)?)?;
            (q.get(source.at..last.end())?, source.at, last)
        };
        let named = followed(&tokens, next, false)?;
        // its own name is what its columns may be asked by
        let own = if named {
            String::new()
        } else {
            format!(" AS {}", stop.text)
        };
        Some(Simple {
            before: q.get(..start)?.to_string(),
            after: format!("{own}{}", q.get(stop.end()..end)?),
            table: table.to_string(),
        })
    }

    /// The statement with `source` in the table's place.
    pub(crate) fn over(&self, source: &str) -> String {
        format!("{}{source}{}", self.before, self.after)
    }

    /// The statement whose table, a view, is defined by the query `inner`.
    pub(crate) fn through(&self, inner: &Simple) -> Simple {
        Simple {
            before: format!("{}(\n{}", self.before, inner.before),
            after: format!("{}\n){}", inner.after, self.after),
            table: inner.table.clone(),
        }
    }

    /// The functions it calls by name, in lower case when they are not quoted; `None`: it says something that is
    /// not the same for two connections (the time, who asks).
    pub(crate) fn functions(&self) -> Option<Vec<String>> {
        let text = self.over("t");
        let tokens = tokens(&text)?;
        let mut out: Vec<String> = Vec::new();
        for (i, t) in tokens.iter().enumerate() {
            let lower = t.text.to_ascii_lowercase();
            match t.kind {
                Kind::Text if CLOCK_TEXTS.contains(&lower.trim_matches('\'').trim()) => return None,
                Kind::Word if CHANGES.contains(&lower.as_str()) => return None,
                Kind::Word | Kind::Quoted => {}
                _ => continue,
            }
            let called = tokens.get(i.saturating_add(1)).is_some_and(|n| n.is_sign(b'('));
            // (`t.*::text` calls none, and `schema.f(…)` its last name)
            if !called || (t.kind == Kind::Word && SYNTAX.contains(&lower.as_str())) {
                continue;
            }
            let name = match t.kind {
                Kind::Word => lower,
                _ => t.text.trim_matches('"').replace("\"\"", "\""),
            };
            if ["pg_", "txid_", "inet_", "current_"]
                .iter()
                .any(|p| name.starts_with(p))
                || ASKED.contains(&name.as_str())
            {
                return None;
            }
            if !out.contains(&name) {
                out.push(name);
            }
        }
        Some(out)
    }
}

/// Texts that are read as the time it is ("Date/Time Types", *Special Values*).
const CLOCK_TEXTS: [&str; 5] = ["now", "today", "tomorrow", "yesterday", "allballs"];
/// Words that stand for a value of the connection's own.
const CHANGES: [&str; 13] = [
    "current_date",
    "current_time",
    "current_timestamp",
    "localtime",
    "localtimestamp",
    "current_user",
    "session_user",
    "user",
    "system_user",
    "current_role",
    "current_schema",
    "current_catalog",
    "ctid",
];
/// Functions of the server's own that say the time or who asks and are declared stable.
const ASKED: [&str; 6] = [
    "now",
    "transaction_timestamp",
    "statement_timestamp",
    "age",
    "has_table_privilege",
    "version",
];
/// Words a parenthesis follows that call no function of the catalogue.
const SYNTAX: [&str; 40] = [
    "select",
    "where",
    "and",
    "or",
    "not",
    "in",
    "any",
    "all",
    "some",
    "as",
    "case",
    "when",
    "then",
    "else",
    "between",
    "like",
    "ilike",
    "is",
    "from",
    "coalesce",
    "nullif",
    "greatest",
    "least",
    "cast",
    "numeric",
    "decimal",
    "varchar",
    "char",
    "character",
    "varying",
    "bit",
    "timestamp",
    "time",
    "interval",
    "float",
    "row",
    "array",
    "end",
    "by",
    "similar",
];

/// Where the parenthesis `open` ends: the place in the text, and that of its token.
fn enclosed(tokens: &[Token<'_>], open: usize) -> Option<(usize, usize)> {
    let mut depth = 0usize;
    for (i, t) in tokens.iter().enumerate().skip(open) {
        match t.kind {
            Kind::Sign(b'(' | b'[') => depth = depth.saturating_add(1),
            Kind::Sign(b')' | b']') => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some((t.at, i));
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether what follows the source of rows at `next` names it; `None`: it is more than a name and a condition.
fn followed(tokens: &[Token<'_>], mut next: usize, query: bool) -> Option<bool> {
    let mut named = false;
    if tokens.get(next).is_some_and(|t| t.is("as")) {
        next = next.saturating_add(1);
        if !tokens.get(next)?.is_name() {
            return None;
        }
    }
    if let Some(t) = tokens.get(next)
        && t.is_name()
        && !(t.kind == Kind::Word && AFTER.contains(&t.text.to_ascii_lowercase().as_str()))
    {
        named = true;
        next = next.saturating_add(1);
        // (names for its columns)
        if tokens.get(next).is_some_and(|t| t.is_sign(b'(')) {
            next = enclosed(tokens, next)?.1.saturating_add(1);
        }
    }
    if query && !named {
        return None;
    }
    match tokens.get(next) {
        None => return Some(named),
        Some(t) if t.is("where") => {}
        Some(_) => return None,
    }
    let mut depth = 0usize;
    for t in tokens.iter().skip(next.saturating_add(1)) {
        match t.kind {
            Kind::Sign(b'(' | b'[') => depth = depth.saturating_add(1),
            Kind::Sign(b')' | b']') => depth = depth.checked_sub(1)?,
            Kind::Word if depth == 0 && ENDS.contains(&t.text.to_ascii_lowercase().as_str()) => return None,
            _ => {}
        }
    }
    Some(named)
}

/// What may come after a condition, of a query that does not give its table's rows one by one.
const ENDS: [&str; 11] = [
    "group",
    "having",
    "order",
    "limit",
    "offset",
    "fetch",
    "for",
    "window",
    "union",
    "intersect",
    "except",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn over(q: &str) -> Option<String> {
        Simple::of(q).map(|s| s.over("<>"))
    }

    /// The table of a statement of rows is found whatever stands around it, and keeps the name its columns are asked by.
    #[test]
    fn the_table_of_a_statement_of_rows_is_found() {
        for (q, want) in [
            ("SELECT * FROM t", "SELECT * FROM <> AS t"),
            (
                "select a, b from s.\"T x\" as u where a > 1;",
                "select a, b from <> as u where a > 1",
            ),
            (
                "SELECT \"from\", 'from t' FROM \"S\".\"t\"\nWHERE b",
                "SELECT \"from\", 'from t' FROM <> AS \"t\"\nWHERE b",
            ),
            (
                "SELECT extract(year FROM d) y FROM t x(d) WHERE d IS DISTINCT FROM 1 -- from u",
                "SELECT extract(year FROM d) y FROM <> x(d) WHERE d IS DISTINCT FROM 1 -- from u",
            ),
            (
                "SELECT a FROM (\nSELECT * FROM t WHERE c -- the end\n) AS \"_\" WHERE a = 2",
                "SELECT a FROM (\nSELECT * FROM <> AS t WHERE c -- the end\n\n) AS \"_\" WHERE a = 2",
            ),
        ] {
            assert_eq!(over(q).as_deref(), Some(want), "{q}");
        }
    }

    /// A statement whose rows are not those of one table, each by itself, is left to one connection, and so is one that
    /// is not understood.
    #[test]
    fn other_statements_are_left() {
        for q in [
            "SELECT DISTINCT a FROM t",
            "SELECT a FROM t, u",
            "SELECT a FROM t JOIN u ON true",
            "SELECT a FROM t x LEFT JOIN u ON true",
            "SELECT a FROM t UNION ALL SELECT a FROM u",
            "SELECT count(*) FROM t WHERE a GROUP BY b",
            "SELECT a FROM t ORDER BY a",
            "SELECT a FROM t WHERE b LIMIT 5",
            "SELECT a FROM t LIMIT 0",
            "SELECT a FROM t FOR UPDATE",
            "SELECT a FROM t TABLESAMPLE SYSTEM (1)",
            "SELECT a FROM ONLY t",
            "SELECT a FROM t *",
            "SELECT a FROM f(1)",
            "SELECT a FROM (SELECT a FROM t LIMIT 5) x",
            "SELECT a FROM (t JOIN u ON true) x",
            "WITH t AS (SELECT 1) SELECT * FROM t",
            "SELECT a FROM t; DROP TABLE t",
            "SELECT $1 FROM t",
            "SELECT E'\\'' FROM t",
            "SELECT 'a FROM t",
            "SELECT 1",
            "VALUES (1)",
            "",
        ] {
            assert_eq!(over(q), None, "{q}");
        }
    }

    #[test]
    fn what_two_connections_may_not_agree_on_is_told() {
        let of = |q: &str| Simple::of(q).unwrap().functions();
        assert_eq!(
            of("SELECT Lower(a), \"F\"(b), (a), coalesce(a, round(b)) FROM t").unwrap(),
            ["lower", "F", "round"]
        );
        for q in [
            "SELECT now() FROM t",
            "SELECT a FROM t WHERE d < CURRENT_DATE",
            "SELECT a FROM t WHERE d < 'today'::date",
            "SELECT pg_backend_pid() FROM t",
            "SELECT ctid FROM t",
        ] {
            assert_eq!(of(q), None, "{q}");
        }
        let view = Simple::of("SELECT a FROM v AS w").unwrap();
        let through = view.through(&Simple::of("SELECT now() AS a FROM t").unwrap());
        assert_eq!(
            through.over("t"),
            "SELECT a FROM (\nSELECT now() AS a FROM t AS t\n) AS w"
        );
        assert_eq!(through.functions(), None);
    }
}
