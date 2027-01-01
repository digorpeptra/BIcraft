//! `docs/agents/commands.md`, every engine command with its parameters: written by `cargo xtask commands-ui`,
//! checked by `cargo xtask docs`. The text is each command's own (`bicraft-cli describe ID`), read from
//! `crates/ui/src/registry_table.rs`, which a test keeps the same as the compiled registry.
//!
//! Role: write command

use std::path::Path;

const TABLE: &str = "crates/ui/src/registry_table.rs";
pub const DOC: &str = "docs/agents/commands.md";

/// What the commands of a group, named `GROUP.verb`, are about. One that is not here is headed by its name.
const GROUPS: &[(&str, &str)] = &[
    ("about", "About BIcraft"),
    ("bookmark", "Bookmarks"),
    ("button", "Buttons"),
    ("calculation_group", "Calculation groups"),
    ("calculation_item", "Items of a calculation group"),
    ("column", "Columns"),
    ("culture", "Languages of a model"),
    ("dax", "DAX: check, run, format"),
    ("daxq", "Saved DAX queries"),
    ("diagram", "The model's diagram"),
    ("edit", "Undo and redo"),
    ("env", "Test and production"),
    ("expression", "Shared M expressions"),
    ("file", "Files: open, save, convert, compare"),
    ("filter", "Filters"),
    ("function", "User-defined functions"),
    ("hierarchy", "Hierarchies"),
    ("icon", "Icons"),
    ("identity", "Visual identity"),
    ("image", "Images"),
    ("m", "Power Query's language, M"),
    ("macro", "Macros"),
    ("measure", "Measures"),
    ("model", "The model: read, check, refresh"),
    ("objects", "Objects of another file"),
    ("page", "Pages"),
    ("parameter", "Parameters"),
    ("partition", "Partitions"),
    ("perf", "Performance analyzer"),
    ("perspective", "Perspectives"),
    ("project", "Projects"),
    ("query", "Queries"),
    ("query_group", "Groups of queries"),
    ("rdl", "Paginated reports"),
    ("recovery", "Unsaved work"),
    ("relationship", "Relationships"),
    ("report", "Reports: read, check, draw, export"),
    ("report_measure", "Measures of a report"),
    ("role", "Roles"),
    ("session", "The session"),
    ("shape", "Shapes"),
    ("shape_map", "Shape maps"),
    ("slicer", "Slicers"),
    ("source", "Data sources: list, load, sign in"),
    ("sources", "Data sources of a file"),
    ("table", "Tables"),
    ("template", "Templates"),
    ("textbox", "Text boxes"),
    ("theme", "Themes"),
    ("tmdl", "TMDL scripts"),
    ("translation", "Translations of an object"),
    ("translations", "Translations, all at once"),
    ("view", "What the report shows"),
    ("visual", "Visuals"),
    ("zones", "Zones of a page"),
];

#[derive(Debug, Default, PartialEq)]
struct Entry {
    id: String,
    label: String,
    params: String,
    effect: String,
}

pub fn write(root: &Path) -> Result<(), String> {
    let text = render(&read(root)?);
    std::fs::write(root.join(DOC), text).map_err(|e| format!("{DOC}: {e}"))
}

/// Problems for `cargo xtask docs`: the page differs from what the registry gives.
pub fn check(root: &Path) -> Vec<String> {
    let want = match read(root) {
        Ok(entries) => render(&entries),
        Err(e) => return vec![e],
    };
    match std::fs::read_to_string(root.join(DOC)) {
        Ok(have) if have.replace("\r\n", "\n") == want => Vec::new(),
        Ok(_) => vec![format!("{DOC}: stale (run `cargo xtask commands-ui`)")],
        Err(e) => vec![format!("{DOC}: {e} (run `cargo xtask commands-ui`)")],
    }
}

fn read(root: &Path) -> Result<Vec<Entry>, String> {
    let text = std::fs::read_to_string(root.join(TABLE)).map_err(|e| format!("{TABLE}: {e}"))?;
    let entries = parse(&text);
    match entries.iter().find(|e| e.label.is_empty() || e.effect.is_empty()) {
        _ if entries.is_empty() => Err(format!("{TABLE}: no command found")),
        Some(e) => Err(format!("{TABLE}: `{}` cannot be read", e.id)),
        None => Ok(entries),
    }
}

/// Each `    Cmd {` … `    },` block, a field a line.
fn parse(text: &str) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for line in text.lines() {
        if line == "    Cmd {" {
            out.push(Entry::default());
            continue;
        }
        let (Some(e), Some((name, value))) = (
            out.last_mut(),
            line.strip_prefix("        ").and_then(|l| l.split_once(": ")),
        ) else {
            continue;
        };
        let value = value.trim_end_matches(',');
        match name {
            "id" => e.id = literal(value),
            "label" => e.label = literal(value),
            "params" => e.params = literal(value),
            "effect" => e.effect = value.trim_start_matches("Effect::").to_owned(),
            _ => {}
        }
    }
    out
}

/// The text of a Rust string literal.
fn literal(quoted: &str) -> String {
    let inner = quoted.strip_prefix('"').and_then(|t| t.strip_suffix('"'));
    let mut out = String::new();
    let mut chars = inner.unwrap_or_default().chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some(c) => out.push(c),
                None => {}
            },
            c => out.push(c),
        }
    }
    out
}

fn group(id: &str) -> &str {
    id.split('.').next().unwrap_or(id)
}

fn title(group: &str) -> &str {
    GROUPS.iter().find(|(g, _)| *g == group).map_or(group, |(_, t)| t)
}

fn render(entries: &[Entry]) -> String {
    let mut groups: Vec<&str> = Vec::new();
    for e in entries {
        if !groups.contains(&group(&e.id)) {
            groups.push(group(&e.id));
        }
    }
    let of = |g: &str| {
        entries
            .iter()
            .filter(move |e| group(&e.id) == g)
            .collect::<Vec<_>>()
    };
    let mut s = String::from(
        "# Every command and its parameters\n\n\
         <!-- Generated by `cargo xtask commands-ui` from the commands' own text in crates/engine/src/commands.rs; \
         `cargo xtask docs` fails when it is stale. Do not edit by hand. -->\n\n\
         A reference to look things up in. How to run a command is in [MCP server](mcp.md) and \
         [the command line](cli.md); where its button is, in [the buttons](commands-ui.md). The program holds the \
         same text: `bicraft-cli describe measure.add`, or the tool `list_commands` with a word to look for.\n\n\
         - A parameter with `?` may be left out. `a|b` is a choice, `[…]` a list, `{…}` an object.\n\
         - **Reads** changes nothing. **Changes** edits the open file in memory, or writes the file it names: a \
         reader of a server may not run it. **Opens** replaces the open file.\n\n\
         ## Contents\n\n| About | Commands |\n|---|---|\n",
    );
    for g in &groups {
        let links: Vec<String> = of(g)
            .iter()
            .map(|e| {
                let anchor = crate::plan_check::slug(&e.id);
                format!(
                    "[{}](#{anchor})",
                    e.id.split_once('.').map_or(e.id.as_str(), |(_, v)| v)
                )
            })
            .collect();
        s += &format!("| **{}** `{g}.` | {} |\n", title(g), links.join(", "));
    }
    for g in &groups {
        s += &format!("\n## {}\n", title(g));
        for e in of(g) {
            s += &entry(e);
        }
    }
    s
}

fn entry(e: &Entry) -> String {
    let effect = match e.effect.as_str() {
        "ReadOnly" => "Reads",
        "Opens" => "Opens",
        _ => "Changes",
    };
    let mut s = format!(
        "\n### {}\n\n**{effect}.** {}.\n",
        e.id,
        prose(e.label.trim_end_matches('.'))
    );
    let (members, rest) = split(&e.params);
    if !members.is_empty() {
        s.push('\n');
    }
    for m in &members {
        s += &member(m);
    }
    if members.is_empty() && rest.is_empty() {
        s += "\nNo parameter.\n";
    }
    for p in paragraphs(&rest) {
        s += &format!("\n{}\n", prose(&p));
    }
    s
}

/// The members of the object a command's text starts with, and what follows it. A text of another form is
/// left whole.
fn split(params: &str) -> (Vec<&str>, String) {
    let text = params.trim();
    let Some(close) = text.starts_with('{').then(|| closing(text)).flatten() else {
        return (Vec::new(), text.to_owned());
    };
    let inner = text.get(1..close).unwrap_or_default();
    let rest = text.get(close + 1..).unwrap_or_default();
    // "{…} or {…}": two forms, told as they are written
    if ["or {", "| {", "{"]
        .iter()
        .any(|f| rest.trim_start().starts_with(f))
    {
        return (Vec::new(), text.to_owned());
    }
    let rest = rest.trim_start_matches([':', '.', ',', ';']).trim();
    (pieces(inner), rest.to_owned())
}

/// Where the bracket `text` opens with is closed.
fn closing(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, c) in text.char_indices() {
        match c {
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// `text` cut at the commas outside its brackets.
fn pieces(text: &str) -> Vec<&str> {
    let (mut out, mut depth, mut from) = (Vec::new(), 0usize, 0);
    for (at, c) in text.char_indices() {
        match c {
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(text.get(from..at).unwrap_or_default().trim());
                from = at + 1;
            }
            _ => {}
        }
    }
    out.push(text.get(from..).unwrap_or_default().trim());
    out.retain(|p| !p.is_empty());
    out
}

/// ``- `name?: type`: what it is``.
fn member(m: &str) -> String {
    let mut depth = 0usize;
    let told = m.char_indices().find_map(|(at, c)| {
        let open = c == '(' && depth == 0 && at > 0;
        match c {
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        open.then_some(at)
    });
    let (name, told) = m.split_at(told.unwrap_or(m.len()));
    let name = name.trim();
    let whole = closing(told).is_some_and(|c| c + 1 == told.len());
    let told = match whole {
        true => told.get(1..told.len() - 1).unwrap_or(told),
        false => told,
    };
    // a name that holds code of its own cannot be put in code
    let name = if name.contains('`') {
        prose(name)
    } else {
        format!("`{name}`")
    };
    match told.is_empty() {
        true => format!("- {name}\n"),
        false => format!("- {name}: {}\n", prose(told)),
    }
}

/// What follows the parameters, cut where the text turns to what is returned or to another kind.
fn paragraphs(text: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut depth = 0usize;
    for (at, c) in text.char_indices() {
        match c {
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => depth = depth.saturating_sub(1),
            ' ' if depth == 0 && text.get(..at).is_some_and(|t| t.ends_with('.')) => {
                let next = text.get(at + 1..).unwrap_or_default();
                if ["Returns ", "returns ", "kind "]
                    .iter()
                    .any(|w| next.starts_with(w))
                {
                    out.push(String::new());
                    continue;
                }
            }
            _ => {}
        }
        if let Some(p) = out.last_mut() {
            p.push(c);
        }
    }
    out.retain(|p| !p.is_empty());
    out
}

/// `text` as Markdown that shows it as it is written, without the plan's numbers.
fn prose(text: &str) -> String {
    let mut out = String::new();
    let mut code = false;
    let mut last = ' ';
    for c in without_numbers(text).chars() {
        match c {
            '`' => code = !code,
            '*' | '<' | '\\' if !code => out.push('\\'),
            // not a link
            '(' if !code && last == ']' => out.push('\\'),
            _ => {}
        }
        out.push(if c == '\n' { ' ' } else { c });
        last = c;
    }
    out
}

/// `text` without the numbers of gaps and roadmap items: "(G335)", "(M11.36)".
fn without_numbers(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('(') {
        let (before, from) = rest.split_at(at);
        let inner = from.find(')').and_then(|end| from.get(1..end));
        let number = |w: &str| {
            let digits = w.strip_prefix(['G', 'M']).unwrap_or_default();
            digits.starts_with(|c: char| c.is_ascii_digit())
                && digits.chars().all(|c| c.is_ascii_digit() || c == '.')
        };
        match inner {
            Some(i) if i.split([',', ' ']).filter(|w| !w.is_empty()).all(number) && !i.is_empty() => {
                out += before.trim_end();
                rest = from.get(i.len() + 2..).unwrap_or_default();
            }
            _ => {
                out += before;
                out.push('(');
                rest = from.get(1..).unwrap_or_default();
            }
        }
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = r#"pub static COMMANDS: &[Cmd] = &[
    Cmd {
        id: "measure.add",
        label: "Add a measure",
        params: "{table, name?: string (its \"name\", (kept) as it is), kind?: a|b, props?: {x, y}}: adds it (G12). kind b {z}: other. Returns [a](b) and 1 < 2",
        effect: Effect::Mutating,
    },
    Cmd {
        id: "file.inspect",
        label: "Describe the open file",
        params: "{}",
        effect: Effect::ReadOnly,
    },
    Cmd {
        id: "table.set",
        label: "Set it",
        params: "as measure.add",
        effect: Effect::Mutating,
    },
];
"#;

    #[test]
    fn a_command_is_told_a_parameter_a_line() {
        let page = render(&parse(TEXT));
        for line in [
            "| **Measures** `measure.` | [add](#measureadd) |",
            "### measure.add",
            "- `table`",
            "- `name?: string`: its \"name\", (kept) as it is",
            "- `kind?: a|b`",
            "- `props?: {x, y}`",
            "adds it.",
            "kind b {z}: other.",
            "Returns [a]\\(b) and 1 \\< 2",
            "**Reads.** Describe the open file.",
            "No parameter.",
            "as measure.add",
        ] {
            assert!(page.lines().any(|l| l == line), "{line}\n{page}");
        }
    }

    #[test]
    fn a_text_that_does_not_close_is_kept_whole() {
        assert_eq!(split("{a, b (c"), (Vec::new(), "{a, b (c".to_owned()));
        assert_eq!(split("{a} or {b}").1, "{a} or {b}");
    }
}
