//! How deeply a TypeScript or JavaScript source nests, measured before swc reads it: the parser,
//! its passes and the code writer call themselves for each level of the syntax tree, so a deep
//! source would overflow the compiler thread's stack, which ends the process.
//!
//! Brackets are not the only way to nest: `!!!!a`, `a => a => a`, `if (a) if (a) b`, `a + b + c`
//! and `A<A<A<b>>>` make a level each time without one. So the scan counts, for each open bracket,
//! the tokens since the last place where the tree surely starts afresh (a `;`, a `,`, a new
//! statement); the sum over the open brackets is no less than the tree's depth there.
//!
//! The text is cut into strings, templates, comments, regular expressions and the rest, by the
//! rules of ECMA-262 §12. Where telling a division from a regular expression would take a parser,
//! the source is refused: a wrong guess would hide brackets from the count.
//!
//! Role: cap source-code

use crate::MAX_NESTING;

/// Deepest tree accepted, in tokens on the way to the deepest one.
pub(crate) const MAX_TREE: usize = 6_000;
/// Depth that costs nothing: ordinary code stays far under it.
const FREE_DEPTH: usize = 500;
/// The compiler's time grows with the square of a statement's depth; this bounds the sum of the
/// squares over a file's statements (past [`FREE_DEPTH`]).
const MAX_WORK: usize = 200_000_000;

/// An open bracket.
struct Open {
    /// `(`, `[`, `{`, `<`, or `$` for a template's `${`.
    by: u8,
    /// Tokens since the tree last started afresh inside it.
    tokens: usize,
    /// Opened by `if (`, `while (`, `for (` or `with (`: what follows its end is a statement.
    head: bool,
}

/// What the last token was, as far as the next one needs to know.
#[derive(Clone, Copy, PartialEq)]
enum Last<'a> {
    /// The start, an operator, an open bracket, a comma, a semicolon.
    Operator,
    Word(&'a str),
    /// A word after `.`: never a keyword.
    Member,
    /// A number, a string, a template, a regular expression, `]`.
    Value,
    /// `)`, and whether it ends the head of a statement.
    Paren(bool),
    Brace,
    /// `>`, or `!`, `++` and `--` after what may end an expression or not: before a `/`, only a
    /// parser can tell what they are.
    Unclear,
}

/// Words an expression follows.
const BEFORE_EXPRESSION: &[&str] = &[
    "return",
    "typeof",
    "case",
    "do",
    "else",
    "in",
    "instanceof",
    "void",
    "delete",
    "throw",
    "new",
    "extends",
    "default",
];
/// Words that may be a name or start what follows.
const EITHER: &[&str] = &[
    "of",
    "await",
    "yield",
    "async",
    "as",
    "is",
    "keyof",
    "infer",
    "unique",
    "readonly",
    "asserts",
    "satisfies",
    "get",
    "set",
    "static",
    "type",
    "declare",
    "abstract",
    "public",
    "private",
    "protected",
    "override",
    "accessor",
    "enum",
    "namespace",
    "module",
    "let",
    "const",
    "var",
    "class",
    "function",
    "import",
    "export",
    "interface",
    "implements",
    "if",
    "while",
    "for",
    "with",
    "switch",
    "catch",
    "try",
    "finally",
    "using",
    "out",
];
/// Words that carry on what is before them, even on a new line.
const GOES_ON: &[&str] = &[
    "else",
    "catch",
    "finally",
    "while",
    "as",
    "in",
    "of",
    "instanceof",
    "satisfies",
    "extends",
    "is",
    "implements",
    "from",
];

struct Scan<'a> {
    b: &'a [u8],
    text: &'a str,
    at: usize,
    open: Vec<Open>,
    /// How many of `open` are not `<`.
    brackets: usize,
    /// The tokens of all of `open`.
    depth: usize,
    /// The deepest since the tree last started afresh.
    peak: usize,
    work: usize,
    last: Last<'a>,
    /// A line ended since the last token.
    line: bool,
}

/// Refuses `text` when its syntax tree may be deeper than the compiler's stack allows, or when
/// only a parser could tell.
pub(crate) fn check(text: &str) -> Result<(), String> {
    let mut s = Scan {
        b: text.as_bytes(),
        text,
        at: 0,
        open: vec![Open {
            by: b'{',
            tokens: 0,
            head: false,
        }],
        brackets: 0,
        depth: 0,
        peak: 0,
        work: 0,
        last: Last::Operator,
        line: true,
    };
    if text.starts_with("#!") {
        s.skip_line();
    }
    while let Some(c) = s.peek(0) {
        s.token(c)?;
    }
    s.fresh()
}

impl<'a> Scan<'a> {
    fn peek(&self, k: usize) -> Option<u8> {
        self.b.get(self.at.saturating_add(k)).copied()
    }

    fn line_number(&self) -> usize {
        let read = self.b.get(..self.at).unwrap_or(self.b);
        read.iter().filter(|c| **c == b'\n').count() + 1
    }

    fn refuse<T>(&self, why: &str) -> Result<T, String> {
        Err(format!("line {}: {why}", self.line_number()))
    }

    /// Whether a line ends at `at`: LF, CR, U+2028 or U+2029.
    fn line_end(&self, at: usize) -> bool {
        let rest = self.b.get(at..).unwrap_or(&[]);
        matches!(rest.first(), Some(b'\n' | b'\r'))
            || rest.starts_with(b"\xE2\x80\xA8")
            || rest.starts_with(b"\xE2\x80\xA9")
    }

    /// The bytes of the blank at the reading place (a space of any kind, a byte order mark).
    fn blank(&self) -> Option<usize> {
        let c = self.text.get(self.at..)?.chars().next()?;
        (c.is_whitespace() || c == '\u{feff}').then(|| c.len_utf8())
    }

    fn skip_line(&mut self) {
        while self.at < self.b.len() && !self.line_end(self.at) {
            self.at += 1;
        }
    }

    /// One token of the innermost bracket.
    fn count(&mut self) -> Result<(), String> {
        if let Some(o) = self.open.last_mut() {
            o.tokens += 1;
        }
        self.depth += 1;
        self.peak = self.peak.max(self.depth);
        if self.depth > MAX_TREE {
            return self.refuse("expressions or statements nested too deeply");
        }
        Ok(())
    }

    /// The tree starts afresh inside the innermost bracket; what it cost is counted.
    fn fresh(&mut self) -> Result<(), String> {
        let past = self.peak.saturating_sub(FREE_DEPTH);
        self.work = self.work.saturating_add(past.saturating_mul(past));
        if let Some(o) = self.open.last_mut() {
            self.depth = self.depth.saturating_sub(o.tokens);
            o.tokens = 0;
        }
        self.peak = self.depth;
        if self.work > MAX_WORK {
            return self.refuse("too many deeply nested statements");
        }
        Ok(())
    }

    /// A new statement: what `<` opened was a comparison, or a list of types that has ended.
    fn statement(&mut self) -> Result<(), String> {
        self.close_angles();
        self.fresh()
    }

    fn push(&mut self, by: u8, head: bool) -> Result<(), String> {
        self.count()?;
        self.open.push(Open { by, tokens: 0, head });
        if by != b'<' {
            self.brackets += 1;
            if self.brackets > MAX_NESTING {
                return Err(format!("brackets nested deeper than {MAX_NESTING} levels"));
            }
        }
        Ok(())
    }

    fn pop(&mut self) -> Option<Open> {
        // the file itself stays open
        if self.open.len() < 2 {
            return None;
        }
        let o = self.open.pop()?;
        self.depth = self.depth.saturating_sub(o.tokens);
        if o.by != b'<' {
            self.brackets = self.brackets.saturating_sub(1);
        }
        Some(o)
    }

    fn close_angles(&mut self) {
        while self.open.last().is_some_and(|o| o.by == b'<') {
            self.pop();
        }
    }

    /// Closes the bracket `with` ends; one that does not match is the parser's to refuse, before
    /// anything after it is read.
    fn close(&mut self, with: &[u8]) -> Result<Open, String> {
        self.close_angles();
        match self.open.last() {
            Some(o) if self.open.len() > 1 && with.contains(&o.by) => {}
            _ => return self.refuse("a closing bracket without its opening one"),
        }
        match self.pop() {
            Some(o) => Ok(o),
            None => self.refuse("a closing bracket without its opening one"),
        }
    }

    fn token(&mut self, c: u8) -> Result<(), String> {
        if self.line_end(self.at) {
            self.line = true;
            self.at += if c < 0x80 { 1 } else { 3 };
            return Ok(());
        }
        if let Some(blank) = self.blank() {
            self.at += blank;
            return Ok(());
        }
        // comments of old scripts, which swc skips to the end of the line
        let rest = self.b.get(self.at..).unwrap_or(&[]);
        if rest.starts_with(b"<!--") || (self.line && rest.starts_with(b"-->")) {
            return self.refuse("an HTML comment");
        }
        match (c, self.peek(1)) {
            (b'/', Some(b'/')) => {
                self.skip_line();
                return Ok(());
            }
            (b'/', Some(b'*')) => return self.comment(),
            _ => {}
        }
        if c.is_ascii_alphabetic() || matches!(c, b'_' | b'$' | b'\\' | b'#') || c >= 0x80 {
            return self.word();
        }
        if c.is_ascii_digit() || (c == b'.' && self.peek(1).is_some_and(|d| d.is_ascii_digit())) {
            return self.number();
        }
        let last = self.last;
        self.last = Last::Operator;
        match c {
            b'"' | b'\'' => self.string(c)?,
            b'`' => {
                self.at += 1;
                self.count()?;
                self.template()?;
            }
            b'/' => self.slash(last)?,
            b'(' => {
                let head = matches!(last, Last::Word("if" | "while" | "for" | "with"));
                self.at += 1;
                self.push(b'(', head)?;
            }
            b'[' | b'{' => {
                self.at += 1;
                self.push(c, false)?;
            }
            b')' => {
                let o = self.close(b"(")?;
                self.at += 1;
                self.count()?;
                self.last = Last::Paren(o.head);
            }
            b']' => {
                self.close(b"[")?;
                self.at += 1;
                self.count()?;
                self.last = Last::Value;
            }
            b'}' => {
                let o = self.close(b"{$")?;
                self.at += 1;
                self.count()?;
                if o.by == b'$' {
                    self.template()?;
                } else {
                    self.last = Last::Brace;
                }
            }
            b'<' => {
                self.at += 1;
                self.push(b'<', false)?;
            }
            b'>' => {
                self.at += 1;
                self.count()?;
                if self.open.last().is_some_and(|o| o.by == b'<') {
                    self.pop();
                }
                self.last = Last::Unclear;
            }
            b';' => {
                self.at += 1;
                // `if (a) b; else …` goes on: the word after it decides
                self.last = Last::Operator;
                if !self.next_is_else() {
                    self.statement()?;
                }
            }
            b',' => {
                self.at += 1;
                self.fresh()?;
            }
            b'=' if self.peek(1) == Some(b'>') => {
                self.at += 2;
                self.count()?;
            }
            b'!' if self.peek(1) != Some(b'=') => {
                self.at += 1;
                self.count()?;
                self.last = self.after_mark(last);
            }
            b'+' | b'-' if self.peek(1) == Some(c) => {
                self.at += 2;
                self.count()?;
                self.last = self.after_mark(last);
            }
            b'.' => {
                self.at += 1;
                self.count()?;
                // the word after a dot is a name (`a.if`), but not after `...`
                if self.peek(0) == Some(b'.') {
                    self.at += 2;
                } else {
                    self.last = Last::Member;
                }
            }
            _ => {
                self.at += 1;
                self.count()?;
            }
        }
        self.line = false;
        Ok(())
    }

    /// What a `!`, a `++` or a `--` is, `last` being what is before it: the end of the expression it
    /// follows on the same line (`a!`, `i++`), else the start of the one it is before (`!a`).
    fn after_mark(&self, last: Last<'a>) -> Last<'a> {
        match last {
            Last::Operator | Last::Paren(true) => Last::Operator,
            Last::Word(w) if BEFORE_EXPRESSION.contains(&w) => Last::Operator,
            Last::Word(w) if EITHER.contains(&w) => Last::Unclear,
            Last::Value | Last::Paren(false) | Last::Word(_) => {
                if self.line {
                    Last::Operator
                } else {
                    Last::Value
                }
            }
            Last::Member | Last::Brace | Last::Unclear => Last::Unclear,
        }
    }

    /// Whether the next word, past blanks and comments, is `else`.
    fn next_is_else(&self) -> bool {
        let mut rest = self.text.get(self.at..).unwrap_or("");
        loop {
            rest = rest.trim_start();
            if let Some(r) = rest.strip_prefix("/*") {
                rest = r.split_once("*/").map_or("", |(_, r)| r);
            } else if let Some(r) = rest.strip_prefix("//") {
                rest = r
                    .split_once(['\n', '\r', '\u{2028}', '\u{2029}'])
                    .map_or("", |(_, r)| r);
            } else {
                return rest.starts_with("else");
            }
        }
    }

    fn comment(&mut self) -> Result<(), String> {
        let from = self.at.saturating_add(2);
        let rest = self.b.get(from..).unwrap_or(&[]);
        let Some(len) = rest.windows(2).position(|w| w == b"*/") else {
            return self.refuse("a comment that does not end");
        };
        let body = rest.get(..len).unwrap_or(&[]);
        self.line |= (0..body.len()).any(|i| self.line_end(from + i));
        self.at = from + len + 2;
        Ok(())
    }

    fn word(&mut self) -> Result<(), String> {
        let start = self.at;
        // `\u{…}` in a name is taken with its braces
        while let Some(c) = self.peek(0) {
            if c == b'\\' && self.peek(1) == Some(b'u') && self.peek(2) == Some(b'{') {
                while self.peek(0).is_some_and(|c| c != b'}') {
                    self.at += 1;
                }
                self.at += 1;
            } else if (c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$' | b'\\' | b'#') || c >= 0x80)
                && self.blank().is_none()
            {
                self.at += 1;
            } else {
                break;
            }
        }
        let word = self.text.get(start..self.at).unwrap_or("");
        let after = self.last;
        if after != Last::Member && !GOES_ON.contains(&word) {
            let ends = match after {
                Last::Brace => true,
                Last::Value | Last::Paren(false) => self.line,
                Last::Word(w) => self.line && !BEFORE_EXPRESSION.contains(&w) && !EITHER.contains(&w),
                _ => false,
            };
            if ends {
                self.statement()?;
            }
        }
        self.count()?;
        self.last = if after == Last::Member {
            Last::Value
        } else if word == "await" && after == Last::Word("for") {
            // `for await (` heads a statement, `await (` does not
            after
        } else {
            Last::Word(word)
        };
        self.line = false;
        Ok(())
    }

    fn number(&mut self) -> Result<(), String> {
        while self
            .peek(0)
            .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_'))
        {
            self.at += 1;
        }
        self.last = Last::Value;
        self.line = false;
        self.count()
    }

    fn string(&mut self, quote: u8) -> Result<(), String> {
        self.at += 1;
        loop {
            match self.peek(0) {
                None | Some(b'\n' | b'\r') => return self.refuse("a string that does not end"),
                Some(b'\\') => {
                    // CR LF after a backslash is one line end
                    let crlf = self.peek(1) == Some(b'\r') && self.peek(2) == Some(b'\n');
                    self.at += if crlf { 3 } else { 2 };
                }
                Some(c) => {
                    self.at += 1;
                    if c == quote {
                        break;
                    }
                }
            }
        }
        self.last = Last::Value;
        self.count()
    }

    /// The text of a template, up to its end or its next `${`.
    fn template(&mut self) -> Result<(), String> {
        loop {
            match (self.peek(0), self.peek(1)) {
                (None, _) => return self.refuse("a template that does not end"),
                (Some(b'\\'), _) => self.at += 2,
                (Some(b'`'), _) => {
                    self.at += 1;
                    self.last = Last::Value;
                    return Ok(());
                }
                (Some(b'$'), Some(b'{')) => {
                    self.at += 2;
                    self.last = Last::Operator;
                    return self.push(b'$', false);
                }
                _ => self.at += 1,
            }
        }
    }

    /// A division or a regular expression, by what is before it.
    fn slash(&mut self, last: Last<'a>) -> Result<(), String> {
        let expression = match last {
            Last::Operator => true,
            Last::Value | Last::Paren(false) => false,
            Last::Paren(true) => true,
            Last::Word(w) if BEFORE_EXPRESSION.contains(&w) => true,
            Last::Word(w) if !EITHER.contains(&w) => false,
            Last::Word(_) | Last::Member | Last::Brace | Last::Unclear => {
                return self.refuse(
                    "a `/` here may divide or start a regular expression: put the expression in parentheses",
                );
            }
        };
        self.at += 1;
        self.count()?;
        if !expression {
            return Ok(());
        }
        let mut class = false;
        loop {
            if self.at >= self.b.len() || self.line_end(self.at) {
                return self.refuse("a regular expression that does not end");
            }
            match self.peek(0) {
                Some(b'\\') => self.at += 1,
                Some(b'[') => class = true,
                Some(b']') => class = false,
                Some(b'/') if !class => break,
                _ => {}
            }
            self.at += 1;
        }
        self.at += 1;
        while self.peek(0).is_some_and(|c| c.is_ascii_alphanumeric()) {
            self.at += 1;
        }
        self.last = Last::Value;
        Ok(())
    }
}
