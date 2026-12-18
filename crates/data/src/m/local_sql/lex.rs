//! The tokens of a SQL statement for the local SQL subset: words, quoted names, string and
//! number literals, operators; comments skipped (docs/formats/local-sql.md, *Syntax*).
//!
//! Role: parse sql

use super::{Dialect, SqlError, refused};

/// The longest statement read, in bytes.
pub const MAX_SQL_BYTES: usize = 1 << 20;
/// The most tokens in one statement.
pub const MAX_TOKENS: usize = 50_000;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Tok {
    /// An unquoted name or keyword, as written.
    Word(String),
    /// A quoted name (`"…"`; in SQLite also `[…]` and `` `…` ``).
    Quoted(String),
    /// A string literal (`'…'`).
    Str(String),
    /// A number literal, as written.
    Num(String),
    /// An operator or punctuation.
    Op(&'static str),
}

#[derive(Debug, Clone)]
pub(crate) struct Token {
    pub tok: Tok,
    /// Byte offsets of the token in the statement.
    pub start: usize,
    pub end: usize,
}

const OPS: &[&str] = &[
    "!~~*", "!~~", "~~*", "||", "<=", ">=", "<>", "!=", "==", "//", "::", "~~", "(", ")", ",", ".", ";", "*",
    "+", "-", "/", "%", "=", "<", ">",
];

pub(crate) fn tokens(sql: &str, dialect: Dialect) -> Result<Vec<Token>, SqlError> {
    if sql.len() > MAX_SQL_BYTES {
        return Err(SqlError(format!("a statement longer than {MAX_SQL_BYTES} bytes")));
    }
    let b = sql.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        if out.len() > MAX_TOKENS {
            return Err(SqlError(format!("a statement of more than {MAX_TOKENS} tokens")));
        }
        let start = i;
        match c {
            c if c.is_ascii_whitespace() => i += 1,
            b'-' if b.get(i + 1) == Some(&b'-') => {
                while b.get(i).is_some_and(|&c| c != b'\n') {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                let Some(end) = sql.get(i + 2..).and_then(|r| r.find("*/")) else {
                    return Err(SqlError("an unclosed comment".into()));
                };
                i += 2 + end + 2;
            }
            b'\'' => {
                let (text, next) = quoted(sql, i, '\'')?;
                out.push(Token {
                    tok: Tok::Str(text),
                    start,
                    end: next,
                });
                i = next;
            }
            b'"' => {
                let (text, next) = quoted(sql, i, '"')?;
                out.push(Token {
                    tok: Tok::Quoted(text),
                    start,
                    end: next,
                });
                i = next;
            }
            b'[' | b'`' if dialect == Dialect::Sqlite => {
                let close = if c == b'[' { ']' } else { '`' };
                let (text, next) = if close == ']' {
                    let Some(end) = sql.get(i + 1..).and_then(|r| r.find(']')) else {
                        return Err(SqlError("an unclosed [name]".into()));
                    };
                    (
                        sql.get(i + 1..i + 1 + end).unwrap_or_default().to_string(),
                        i + end + 2,
                    )
                } else {
                    quoted(sql, i, close)?
                };
                out.push(Token {
                    tok: Tok::Quoted(text),
                    start,
                    end: next,
                });
                i = next;
            }
            b'0'..=b'9' | b'.' if c != b'.' || b.get(i + 1).is_some_and(u8::is_ascii_digit) => {
                let next = number_end(b, i);
                if b.get(next)
                    .is_some_and(|&c| c.is_ascii_alphanumeric() || c == b'_')
                {
                    let word_end = (next..b.len())
                        .find(|&j| {
                            b.get(j)
                                .is_none_or(|c| !(c.is_ascii_alphanumeric() || *c == b'_'))
                        })
                        .unwrap_or(b.len());
                    return Err(refused_text(sql, start, word_end, "the number"));
                }
                let text = sql.get(i..next).unwrap_or_default().to_string();
                out.push(Token {
                    tok: Tok::Num(text),
                    start,
                    end: next,
                });
                i = next;
            }
            c if c.is_ascii_alphabetic() || c == b'_' || c >= 0x80 => {
                let mut j = i;
                while let Some(&d) = b.get(j) {
                    if d.is_ascii_alphanumeric() || d == b'_' || d >= 0x80 || (d == b'$' && j > i) {
                        j += 1;
                    } else {
                        break;
                    }
                }
                let word = sql.get(i..j).unwrap_or_default().to_string();
                out.push(Token {
                    tok: Tok::Word(word),
                    start,
                    end: j,
                });
                i = j;
            }
            _ => {
                let rest = sql.get(i..).unwrap_or_default();
                let Some(op) = OPS.iter().find(|op| rest.starts_with(**op)) else {
                    let ch = rest.chars().next().unwrap_or('?');
                    return Err(refused(format!("the character `{ch}`")));
                };
                let op_ok = match *op {
                    "//" => dialect == Dialect::Duckdb,
                    "::" | "~~" | "!~~" | "~~*" | "!~~*" => dialect == Dialect::Duckdb,
                    _ => true,
                };
                if !op_ok {
                    return Err(refused(format!("the operator `{op}`")));
                }
                i += op.len();
                out.push(Token {
                    tok: Tok::Op(op),
                    start,
                    end: i,
                });
            }
        }
    }
    Ok(out)
}

fn refused_text(sql: &str, a: usize, b: usize, what: &str) -> SqlError {
    refused(format!("{what} `{}`", sql.get(a..b).unwrap_or_default()))
}

/// A quoted string or name starting at `i` (the quote doubled inside), and the offset after it.
fn quoted(sql: &str, i: usize, q: char) -> Result<(String, usize), SqlError> {
    let mut text = String::new();
    let mut it = sql.get(i + 1..).unwrap_or_default().char_indices().peekable();
    while let Some((j, c)) = it.next() {
        if c == q {
            if it.peek().map(|&(_, d)| d) == Some(q) {
                it.next();
                text.push(q);
                continue;
            }
            return Ok((text, i + 1 + j + 1));
        }
        text.push(c);
    }
    Err(SqlError(if q == '\'' {
        "an unclosed string".into()
    } else {
        "an unclosed quoted name".into()
    }))
}

/// The end of a number literal starting at `i`: digits, a fraction, an exponent.
fn number_end(b: &[u8], mut i: usize) -> usize {
    let digits = |mut i: usize| {
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        i
    };
    i = digits(i);
    if b.get(i) == Some(&b'.') {
        i = digits(i + 1);
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(b.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        if b.get(j).is_some_and(u8::is_ascii_digit) {
            i = digits(j);
        }
    }
    i
}
