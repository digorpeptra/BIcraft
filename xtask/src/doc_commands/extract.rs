//! What a document says to run: the `bicraft-cli` lines and the MCP calls of its fenced blocks,
//! and the commands named in its text with their parameters.
//!
//! Role: parse text (cli, mcp)

use serde_json::Value;

use super::{server, shell};

/// The word of a fence's info string that keeps a block from being run (a reader sees only the
/// block): `needs-server`, `needs-database`, `needs-app`, `needs-files`. Its commands and options
/// are still checked against `bicraft-cli`.
const NEEDS: &str = "needs-";

/// The HTML comment before a fence that says which command prints the block.
const OUTPUT_OF: &str = "<!-- output of: ";

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// A `bicraft-cli` line of a fenced block, with the output shown under it (`$ bicraft-cli …`).
    Cli { text: String, output: Option<String> },
    /// A `curl` line of a block that needs a server, with the answer written beside it or under it.
    Curl { text: String, answer: Option<String> },
    /// The JSON of a tool call or of engine steps, in a fenced block (`null`: it does not parse).
    Steps(Value),
    /// `bicraft-cli …` in the text.
    CliMention(String),
    /// `id {params}` in the text: a command or a tool, and its parameters.
    Call { id: String, params: Vec<Param> },
}

/// A parameter's name, and its value when the text gives one word for it (`kind: "web"`).
pub type Param = (String, Option<String>);

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// From 1.
    pub line: usize,
    pub what: What,
    /// What the example needs that a check has not (`needs-server` gives `server`).
    pub needs: Option<String>,
}

pub fn items(doc: &str) -> Vec<Item> {
    let lines: Vec<&str> = doc.lines().collect();
    let mut out = Vec::new();
    let mut text = Vec::new(); // the prose, blank where a block was
    let mut at = 0;
    while let Some(l) = lines.get(at) {
        let Some(info) = l.trim_start().strip_prefix("```").filter(|i| !i.contains('`')) else {
            text.push(*l);
            at += 1;
            continue;
        };
        let first = at + 1;
        let len = lines
            .iter()
            .skip(first)
            .take_while(|l| !l.trim_start().starts_with("```"))
            .count();
        let body = lines.get(first..first + len).unwrap_or_default();
        let from = at
            .checked_sub(1)
            .and_then(|p| lines.get(p))
            .and_then(|l| l.trim().strip_prefix(OUTPUT_OF))
            .and_then(|l| l.strip_suffix("-->"));
        block(info, from, first, body, &mut out);
        let end = (first + len + 1).min(lines.len());
        text.extend(std::iter::repeat_n("", end - at));
        at = end;
    }
    prose(&text, &mut out);
    out.sort_by_key(|i| i.line);
    out
}

fn block(info: &str, output_of: Option<&str>, first: usize, body: &[&str], out: &mut Vec<Item>) {
    let mut info = info.split_whitespace();
    let lang = info.next().unwrap_or_default();
    let needs = info.find_map(|w| w.strip_prefix(NEEDS)).map(str::to_owned);
    if let Some(cmd) = output_of {
        out.push(Item {
            line: first + 1,
            what: What::Cli {
                text: cmd.trim().to_owned(),
                output: Some(body.join("\n")),
            },
            needs,
        });
        return;
    }
    if lang == "json" {
        let body = body.join("\n");
        let v = serde_json::from_str::<Value>(&body).unwrap_or_default();
        let written = ["\"command\":", "\"params\":"].iter().all(|k| body.contains(k));
        if steps(&v).is_some_and(|s| !s.is_empty()) || v.is_null() && written {
            out.push(Item {
                line: first + 1,
                what: What::Steps(v),
                needs,
            });
        }
        return;
    }
    let mut at = 0;
    while let Some(l) = body.get(at) {
        let line = first + at + 1;
        at += 1;
        let asks = needs.as_deref() == Some("server") && l.starts_with("curl ");
        let Some(start) = command_of(l).or(asks.then_some(*l)) else {
            continue;
        };
        let mut text = start.to_owned();
        while let Some(next) = body.get(at) {
            if let Some(t) = text.strip_suffix('\\') {
                text = format!("{t} {}", next.trim_start());
            } else if shell::open_quote(&text) {
                text = format!("{text}\n{next}");
            } else {
                break;
            }
            at += 1;
        }
        if asks {
            let answer = server::answer(&text, body.get(at).copied());
            out.push(Item {
                line,
                what: What::Curl { text, answer },
                needs: needs.clone(),
            });
            continue;
        }
        let mut output = None;
        if l.trim_start().starts_with("$ ") {
            let n = body
                .iter()
                .skip(at)
                .take_while(|l| !l.trim_start().starts_with("$ "))
                .count();
            let shown = body.get(at..at + n).unwrap_or_default().join("\n");
            output = (!shown.trim().is_empty()).then_some(shown);
            at += n;
        }
        out.push(Item {
            line,
            what: What::Cli { text, output },
            needs: needs.clone(),
        });
    }
}

/// The command of a block's line, without its prompt, a workflow's `run:` or the variables set
/// before it.
fn command_of(line: &str) -> Option<&str> {
    let l = line.trim_start();
    let l = l.strip_prefix("$ ").or(l.strip_prefix("run: ")).unwrap_or(l);
    let cmd = l.starts_with("bicraft-cli").then_some(l).or_else(|| {
        let at = l.find(" bicraft-cli ")?;
        let (vars, cmd) = l.split_at(at + 1);
        vars.split_whitespace()
            .all(|w| w.split_once('=').is_some_and(|(n, _)| n.starts_with("BICRAFT_")))
            .then_some(cmd)
    })?;
    matches!(cmd.as_bytes().get("bicraft-cli".len()), None | Some(b' ')).then_some(cmd)
}

/// The steps of a call written in JSON: `{command, params}`, `{commands: […]}` or
/// `{tool: "batch", commands: […]}`.
pub fn steps(v: &Value) -> Option<Vec<(String, Value)>> {
    let step = |v: &Value| {
        // a log's line has a `command` too
        let only = |k: &String| ["command", "params", "name"].contains(&k.as_str());
        if !v.as_object()?.keys().all(only) {
            return None;
        }
        let id = v.get("command")?.as_str()?;
        let params = v.get("params").cloned().unwrap_or_else(|| serde_json::json!({}));
        params
            .is_object()
            .then(|| (id.to_owned(), params))
            .filter(|(id, _)| id.contains('.'))
    };
    match v.get("commands") {
        Some(Value::Array(a)) => a.iter().map(step).collect(),
        Some(_) => None,
        None => step(v).map(|s| vec![s]),
    }
}

/// The code spans of the text. A span may go over a line's end, not over a blank line.
fn prose(text: &[&str], out: &mut Vec<Item>) {
    let mut at = 0;
    while at < text.len() {
        let len = text.iter().skip(at).take_while(|l| !l.trim().is_empty()).count();
        let para = text.get(at..at + len).unwrap_or_default();
        spans(at + 1, &para.join("\n"), out);
        at += len + 1;
    }
}

fn spans(first: usize, para: &str, out: &mut Vec<Item>) {
    let mut line = first;
    let mut parts = para.split('`');
    line += lines_in(parts.next().unwrap_or_default());
    let mut previous: Option<String> = None;
    while let Some(code) = parts.next() {
        let after = parts.next().unwrap_or_default();
        let code_line = line;
        line += lines_in(code) + lines_in(after);
        let code = code.split_whitespace().collect::<Vec<_>>().join(" ");
        // a table's cell writes `\|` for `|`
        let code = code.replace("\\|", "|");
        let mut push = |what| {
            out.push(Item {
                line: code_line,
                what,
                needs: None,
            });
        };
        if code.starts_with("bicraft-cli ") {
            push(What::CliMention(code.clone()));
        } else if let Some((id, params)) = code.split_once('{')
            && name(id.trim_end())
        {
            push(What::Call {
                id: id.trim_end().to_owned(),
                params: members(params),
            });
        } else if code.starts_with('{')
            && let Some(id) = previous.take()
        {
            // a table's row: | `id` | `{params}`: … |
            push(What::Call {
                id,
                params: members(code.get(1..).unwrap_or_default()),
            });
        }
        previous = (after.trim() == "|" && name(&code) && code.contains('.')).then_some(code);
    }
}

fn lines_in(s: &str) -> usize {
    s.matches('\n').count()
}

/// Whether `s` is written as a command (`visual.add`) or a tool (`add_visual`).
fn name(s: &str) -> bool {
    s.contains(['.', '_'])
        && s.split('.').count() <= 2
        && s.split('.').all(|p| {
            p.starts_with(|c: char| c.is_ascii_lowercase())
                && p.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        })
}

/// The outer members of `a, b?: type, c: {d}, "e": 1}`: the text after a `{`, up to
/// its `}`.
pub fn members(text: &str) -> Vec<Param> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut quoted = false;
    let mut member = String::new();
    for c in text.chars() {
        if c == '"' {
            quoted = !quoted;
        }
        if !quoted {
            match c {
                '{' | '[' | '(' => depth += 1,
                '}' | ']' | ')' if depth == 0 => break,
                '}' | ']' | ')' => depth -= 1,
                ',' | ';' if depth == 0 => {
                    out.extend(param(&member));
                    member.clear();
                    continue;
                }
                _ => {}
            }
        }
        member.push(c);
    }
    out.extend(param(&member));
    out
}

/// The name a member starts with: `name?: string` gives `name`; prose gives nothing.
fn param(member: &str) -> Option<Param> {
    let word = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
    let m = member.trim().trim_start_matches('"');
    let (name, rest) = m.split_at(m.find(|c| !word(c)).unwrap_or(m.len()));
    let rest = rest.trim_start_matches(['"', '?']).trim_start();
    if name.is_empty() || !(rest.is_empty() || rest.starts_with([':', '(', '='])) {
        return None;
    }
    // of `a | b`, the first
    let value = rest
        .strip_prefix(':')
        .map(|v| v.split('|').next().unwrap_or(v).trim());
    let value = value.map(|v| v.trim_matches('"'));
    let value = value.filter(|v| !v.is_empty() && v.chars().all(word));
    Some((name.to_owned(), value.map(str::to_owned)))
}
