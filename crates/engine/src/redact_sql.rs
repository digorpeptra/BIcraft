//! The names a native SQL text reads from (`file.redact`): the tables, schemas, databases and
//! servers after `FROM`, `JOIN`, `INTO`, `UPDATE` and `EXEC`, and the same names where they
//! qualify a column. No dialect is parsed: identifiers may be bare, `[…]`, `"…"` or `` `…` ``.
//!
//! Role: find token (vocabulary)

/// Longest SQL text searched; a longer one is left to the other searches.
const MAX_SQL: usize = 1 << 20;
/// Most parts of a name read (`server.database.schema.table`).
const MAX_PARTS: usize = 4;
/// Schemas every server has: their tables say nothing of whose they are.
const SYSTEM: &[&str] = &["sys", "information_schema", "pg_catalog"];

/// A name of an SQL text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SqlName {
    pub name: String,
    pub kind: &'static str,
    /// Its byte range, quotes included.
    pub span: (usize, usize),
    /// The marks around it (none for a bare word).
    pub quotes: Option<(char, char)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Name(Option<(char, char)>),
    Mark(char),
    /// A text or a comment: nothing to read as SQL.
    Other,
}

struct Token<'a> {
    tok: Tok,
    text: &'a str,
    span: (usize, usize),
}

impl Token<'_> {
    fn is(&self, word: &str) -> bool {
        self.tok == Tok::Name(None) && self.text.eq_ignore_ascii_case(word)
    }

    fn mark(&self, c: char) -> bool {
        self.tok == Tok::Mark(c)
    }
}

/// The end of a quoted run opened before `from`: the index after the closing `close`, a doubled
/// one being part of the text.
fn closed(sql: &str, from: usize, close: char) -> Option<usize> {
    let mut at = from;
    loop {
        let i = sql.get(at..)?.find(close)?;
        let end = at.checked_add(i)?.checked_add(close.len_utf8())?;
        if sql.get(end..)?.starts_with(close) {
            at = end.checked_add(close.len_utf8())?;
        } else {
            return Some(end);
        }
    }
}

/// The tokens of `sql`, and the byte ranges of its comments' texts.
fn tokens(sql: &str) -> (Vec<Token<'_>>, Vec<(usize, usize)>) {
    let mut out = Vec::new();
    let mut comments = Vec::new();
    let mut at = 0usize;
    while let Some(rest) = sql.get(at..).filter(|r| !r.is_empty()) {
        let Some(c) = rest.chars().next() else { break };
        let after = at.saturating_add(c.len_utf8());
        if c.is_whitespace() {
            at = after;
            continue;
        }
        if rest.starts_with("--") || rest.starts_with("/*") {
            let body = at.saturating_add(2);
            let mark = if c == '-' { "\n" } else { "*/" };
            let len = sql.get(body..).and_then(|r| r.find(mark));
            let end = len.map_or(sql.len(), |n| body.saturating_add(n));
            comments.push((body, end));
            at = end.saturating_add(if c == '-' { 0 } else { 2 }).min(sql.len());
            continue;
        }
        let quotes = match c {
            '\'' => Some(('\'', '\'')),
            '"' => Some(('"', '"')),
            '`' => Some(('`', '`')),
            '[' => Some(('[', ']')),
            _ => None,
        };
        let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '#' | '@');
        let (tok, end) = if let Some((open, close)) = quotes {
            // one that never closes is a mark by itself
            match closed(sql, after, close) {
                Some(end) if open == '\'' => (Tok::Other, end),
                Some(end) => (Tok::Name(Some((open, close))), end),
                None => (Tok::Mark(c), after),
            }
        } else if word(c) {
            let n = rest.find(|c| !word(c)).unwrap_or(rest.len());
            (Tok::Name(None), at.saturating_add(n))
        } else {
            (Tok::Mark(c), after)
        };
        let inner = match tok {
            Tok::Name(Some(_)) => sql.get(after..end.saturating_sub(1)),
            _ => sql.get(at..end),
        };
        out.push(Token {
            tok,
            text: inner.unwrap_or_default(),
            span: (at, end),
        });
        at = end;
    }
    (out, comments)
}

/// The name starting at token `i`: its parts' tokens (a part left out, `db..table`, is `None`)
/// and the token after it.
fn chain(toks: &[Token<'_>], mut i: usize) -> (Vec<Option<usize>>, usize) {
    let mut parts = Vec::new();
    loop {
        match toks.get(i) {
            Some(t) if matches!(t.tok, Tok::Name(_)) => {
                parts.push(Some(i));
                i = i.saturating_add(1);
            }
            Some(t) if t.mark('.') && !parts.is_empty() => parts.push(None),
            _ => return (parts, i),
        }
        if !toks.get(i).is_some_and(|t| t.mark('.')) {
            return (parts, i);
        }
        i = i.saturating_add(1);
    }
}

/// The names (lower case) `sql` gives to its own queries (`WITH recent AS (…)`).
pub(crate) fn own_names(sql: &str) -> Vec<String> {
    if sql.len() > MAX_SQL {
        return Vec::new();
    }
    tokens(sql)
        .0
        .windows(3)
        .filter_map(|w| match w {
            [n, a, p] if matches!(n.tok, Tok::Name(_)) && a.is("as") && p.mark('(') => {
                Some(n.text.to_lowercase())
            }
            _ => None,
        })
        .collect()
}

/// The names `sql` reads from, in its order, but for `own`, its own queries ([`own_names`]).
pub(crate) fn names(sql: &str, own: &[String]) -> Vec<SqlName> {
    if sql.len() > MAX_SQL {
        return Vec::new();
    }
    let (toks, comments) = tokens(sql);
    let mut out = names_of(&toks, own);
    // a comment often keeps an older version of the query
    for (from, to) in comments {
        let Some(text) = sql.get(from..to) else { continue };
        for mut n in names_of(&tokens(text).0, own) {
            n.span = (n.span.0.saturating_add(from), n.span.1.saturating_add(from));
            out.push(n);
        }
    }
    out.sort_by_key(|n| n.span);
    out.dedup_by_key(|n| n.span);
    out
}

fn names_of(toks: &[Token<'_>], own: &[String]) -> Vec<SqlName> {
    let mut found: std::collections::BTreeMap<usize, &'static str> = std::collections::BTreeMap::new();
    // whether each open parenthesis holds a query: `EXTRACT(year FROM day)` reads no table
    let mut groups: Vec<bool> = Vec::new();
    let mut i = 0usize;
    while let Some(t) = toks.get(i) {
        let at = i;
        i = i.saturating_add(1);
        if t.mark('(') {
            groups.push(toks.get(i).is_some_and(|n| n.is("select") || n.is("with")));
            continue;
        }
        if t.mark(')') {
            groups.pop();
            continue;
        }
        let from = t.is("from");
        let reads = from
            || ["join", "into", "update", "exec", "execute"]
                .iter()
                .any(|w| t.is(w));
        let distinct = at
            .checked_sub(1)
            .and_then(|p| toks.get(p))
            .is_some_and(|p| p.is("distinct"));
        if !reads || (from && (distinct || groups.last() == Some(&false))) {
            continue;
        }
        loop {
            let (parts, next) = chain(toks, i);
            let read: Vec<Option<&Token<'_>>> = parts.iter().map(|p| p.and_then(|p| toks.get(p))).collect();
            let text = |k: usize| read.iter().rev().nth(k).copied().flatten().map_or("", |t| t.text);
            let call = toks.get(next).is_some_and(|t| t.mark('('));
            let skip = parts.is_empty()
                || parts.len() > MAX_PARTS
                || (parts.len() == 1 && (call || own.contains(&text(0).to_lowercase())))
                || text(0).starts_with(['#', '@'])
                || SYSTEM.iter().any(|s| text(1).eq_ignore_ascii_case(s))
                || ["select", "lateral", "unnest", "values"]
                    .iter()
                    .any(|w| text(0).eq_ignore_ascii_case(w));
            if !skip {
                let kinds = ["item", "schema", "database", "server"];
                for (p, kind) in parts.iter().rev().zip(kinds) {
                    if let Some(p) = p {
                        found.insert(*p, kind);
                    }
                }
            }
            i = next.max(i);
            // `FROM a x, b AS y`: the next of the list, after its other name
            let mut n = i;
            if toks.get(n).is_some_and(|t| t.is("as")) {
                n = n.saturating_add(1);
            }
            if toks.get(n).is_some_and(|t| matches!(t.tok, Tok::Name(_))) {
                n = n.saturating_add(1);
            }
            if !from || !toks.get(n).is_some_and(|t| t.mark(',')) {
                break;
            }
            i = n.saturating_add(1);
        }
    }
    // the same names where they qualify a column (`Orders.Id`)
    let known: std::collections::HashMap<String, &'static str> = found
        .iter()
        .filter_map(|(p, k)| Some((toks.get(*p)?.text.to_lowercase(), *k)))
        .collect();
    for (p, w) in toks.windows(2).enumerate() {
        if let [n, dot] = w
            && dot.mark('.')
            && matches!(n.tok, Tok::Name(_))
            && !found.contains_key(&p)
            && let Some(k) = known.get(&n.text.to_lowercase())
        {
            found.insert(p, k);
        }
    }
    found
        .into_iter()
        .filter_map(|(p, kind)| {
            let t = toks.get(p)?;
            let Tok::Name(quotes) = t.tok else { return None };
            Some(SqlName {
                name: t.text.to_string(),
                kind,
                span: t.span,
                quotes,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(sql: &str) -> Vec<(String, &'static str)> {
        names(sql, &own_names(sql))
            .into_iter()
            .map(|n| (n.name, n.kind))
            .collect()
    }

    #[test]
    fn names_by_their_place() {
        for (sql, expect) in [
            (
                "select o.Id, Orders.Day from [crm db].dbo.Orders o join \"Lines\" on 1=1",
                &[
                    ("Orders", "item"),
                    ("crm db", "database"),
                    ("dbo", "schema"),
                    ("Orders", "item"),
                    ("Lines", "item"),
                ][..],
            ),
            (
                "SELECT * FROM srv.db..T1 AS a, s2.T2 WHERE x = 'from hidden.Place'",
                &[
                    ("srv", "server"),
                    ("db", "database"),
                    ("T1", "item"),
                    ("s2", "schema"),
                    ("T2", "item"),
                ],
            ),
            // what reads no table: the text's own queries, functions, temporary tables, the system's
            (
                "with r as (select extract(year from day) from real_t) select * from r cross join #tmp join sys.tables on a is distinct from b",
                &[("real_t", "item")],
            ),
            (
                "select 1 -- was: don't use select * from old_schema.old_t\nfrom `p`.`t`",
                &[
                    ("old_schema", "schema"),
                    ("old_t", "item"),
                    ("p", "schema"),
                    ("t", "item"),
                ],
            ),
            ("exec dbo.usp_Load 1", &[("dbo", "schema"), ("usp_Load", "item")]),
            ("EVALUATE 'Sales'", &[]),
            ("select [open from", &[]),
        ] {
            let got = of(sql);
            let got: Vec<(&str, &str)> = got.iter().map(|(n, k)| (n.as_str(), *k)).collect();
            assert_eq!(got, expect, "{sql}");
        }
    }
}
