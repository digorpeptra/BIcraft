//! The command lines of the documents, split into words the way a POSIX shell does, without a
//! shell: the same reading on Windows, Linux and macOS, and nothing but `bicraft-cli` is started.
//!
//! Role: parse text (cli)

/// One word of a command line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word {
    pub text: String,
    /// Whether some of it was in quotes: `'[Total]'` is a value, `[--flag]` a synopsis.
    pub quoted: bool,
}

/// A command line: its words and where its output goes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub words: Vec<Word>,
    /// `> FILE`.
    pub stdout: Option<String>,
    /// `|| true`: any exit code is fine.
    pub any_exit: bool,
}

/// Whether a quote is still open at the end of `text`, so the command goes on on the next line.
pub fn open_quote(text: &str) -> bool {
    split(text).1
}

/// The words of `text`, up to a comment. `Err` for a pipe, `&&` or `;`: the document should show
/// one command a line.
pub fn parse(text: &str) -> Result<Line, String> {
    let (words, open) = split(text);
    if open {
        return Err("a quote is not closed".into());
    }
    let mut line = Line::default();
    let mut it = words.into_iter();
    while let Some(w) = it.next() {
        if w.quoted {
            line.words.push(w);
            continue;
        }
        match w.text.as_str() {
            ">" => {
                line.stdout = Some(it.next().ok_or("`>` without a file")?.text);
            }
            "||" if it.clone().next().is_some_and(|n| n.text == "true") => {
                it.next();
                line.any_exit = true;
            }
            "|" | "||" | "&&" | ";" | "&" => {
                return Err(format!("`{}`: one command a line", w.text));
            }
            _ => line.words.push(w),
        }
    }
    Ok(line)
}

/// The words, and whether a quote stays open.
fn split(text: &str) -> (Vec<Word>, bool) {
    let mut words = Vec::new();
    let mut cur: Option<Word> = None;
    let mut quote: Option<char> = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) if c == q => quote = None,
            Some('"') if c == '\\' && matches!(chars.peek(), Some('"' | '\\' | '$' | '`')) => {
                push(&mut cur, chars.next().unwrap_or(c));
            }
            Some(_) => push(&mut cur, c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                cur.get_or_insert(EMPTY).quoted = true;
            }
            None if c.is_whitespace() => words.extend(cur.take()),
            None if c == '#' && cur.is_none() => break,
            None => push(&mut cur, c),
        }
    }
    words.extend(cur);
    (words, quote.is_some())
}

const EMPTY: Word = Word {
    text: String::new(),
    quoted: false,
};

fn push(cur: &mut Option<Word>, c: char) {
    cur.get_or_insert(EMPTY).text.push(c);
}
