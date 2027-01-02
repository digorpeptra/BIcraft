//! The formats of `model.document` (`model_doc.rs`): Markdown (one file, or a folder with an
//! index and a file per table), one self-contained HTML file (BIcraft's own styling in light
//! and dark, a table of contents, and a search box run by a few lines of inline script, so
//! nothing is fetched), and an XLSX workbook with a sheet per kind of object (written by
//! `export_data::workbook`). Every format writes the same objects in the same order; text is
//! escaped for its format and long texts are cut ([`MAX_TEXT`], [`XLSX_CELL`]).
//!
//! Role: export model html excel

use std::borrow::Cow;
use std::fmt::Write as _;

use crate::export_data::{col_letters, places, workbook, xml_escape};
use crate::model_doc::{Doc, MAX_TEXT, MAX_USAGES, TableDoc, XLSX_CELL};

/// Most rows of one sheet (the format's 1,048,576 less the header).
const SHEET_ROWS: usize = 1_048_575;

/// `s` with every end of line a line feed: a carriage return alone ends one too.
fn line_feeds(s: &str) -> Cow<'_, str> {
    if s.contains('\r') {
        Cow::Owned(s.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(s)
    }
}

/// `s` cut to `max` characters, saying how many were left out.
fn cut(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        None => s.to_string(),
        Some((at, _)) => {
            let left = s.chars().count().saturating_sub(max);
            format!("{}\n… ({left} more characters)", s.get(..at).unwrap_or_default())
        }
    }
}

fn yes(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

fn rows_text(t: &TableDoc) -> String {
    t.rows.map(|n| n.to_string()).unwrap_or_else(|| "unknown".into())
}

/// The code language of a partition source type.
fn lang(source_type: &str) -> &'static str {
    if crate::mquery::is_m(source_type) {
        "powerquery"
    } else if source_type.eq_ignore_ascii_case("calculated") {
        "dax"
    } else {
        ""
    }
}

/// The usages listed (at most [`MAX_USAGES`]) and how many are left out.
fn listed(used: &[String]) -> (&[String], usize) {
    let n = used.len().min(MAX_USAGES);
    (used.get(..n).unwrap_or_default(), used.len().saturating_sub(n))
}

// ---------------------------------------------------------------------------------------------
// Markdown
// ---------------------------------------------------------------------------------------------

/// Inline Markdown text: the characters that would start markup are escaped, lines joined.
fn md(s: &str) -> String {
    esc(s, true)
}

/// [`md`], with the characters that start a block escaped only when `block` (a paragraph, not a
/// table cell).
fn esc(s: &str, block: bool) -> String {
    let mut o = String::with_capacity(s.len());
    let text = cut(&line_feeds(s), MAX_TEXT);
    // four spaces or a tab before a paragraph make it code
    let text = if block { text.trim_start() } else { &text };
    for c in text.chars() {
        match c {
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '|' | '&' | '~' => {
                o.push('\\');
                o.push(c);
            }
            // a heading or a numbered list only where a line starts
            '#' | '+' | '-' | '=' if block && o.is_empty() => {
                o.push('\\');
                o.push(c);
            }
            '.' | ')' if block && !o.is_empty() && o.bytes().all(|b| b.is_ascii_digit()) => {
                o.push('\\');
                o.push(c);
            }
            '\n' => o.push(' '),
            c => o.push(c),
        }
    }
    o
}

/// A Markdown table cell (line breaks as `<br>`).
fn cell(s: &str) -> String {
    cut(&line_feeds(s), MAX_TEXT)
        .lines()
        .map(|l| esc(l, false))
        .collect::<Vec<_>>()
        .join("<br>")
}

/// A fenced code block that no backtick run inside `code` can close.
fn fence(out: &mut String, code: &str, lang: &str) {
    let code = cut(&line_feeds(code), MAX_TEXT);
    let mut run = 0usize;
    let mut longest = 0usize;
    for c in code.chars() {
        run = if c == '`' { run.saturating_add(1) } else { 0 };
        longest = longest.max(run);
    }
    let f = "`".repeat(longest.saturating_add(1).max(3));
    let _ = writeln!(out, "{f}{lang}\n{}\n{f}\n", code.trim_end_matches('\n'));
}

fn md_table(out: &mut String, head: &[&str], rows: &[Vec<String>]) {
    let _ = writeln!(out, "| {} |", head.join(" | "));
    let _ = writeln!(out, "|{}", "---|".repeat(head.len()));
    for r in rows {
        let cells: Vec<String> = r.iter().map(|c| cell(c)).collect();
        let _ = writeln!(out, "| {} |", cells.join(" | "));
    }
    out.push('\n');
}

fn md_used(out: &mut String, used: &[String], usage: bool) {
    if !usage {
        return;
    }
    if used.is_empty() {
        out.push_str("Used by: nothing found.\n\n");
        return;
    }
    let (shown, more) = listed(used);
    let _ = writeln!(out, "Used by ({}):\n", used.len());
    for u in shown {
        let _ = writeln!(out, "- {}", md(u));
    }
    if more > 0 {
        let _ = writeln!(out, "- … and {more} more");
    }
    out.push('\n');
}

/// One table's section, its heading at level `h` (2 or 3).
fn md_table_section(out: &mut String, t: &TableDoc, h: usize, anchor: &str, usage: bool) {
    let hh = "#".repeat(h);
    let sub = "#".repeat(h.saturating_add(1));
    let _ = writeln!(out, "<a id=\"{anchor}\"></a>\n\n{hh} Table {}\n", md(&t.name));
    if !t.description.is_empty() {
        let _ = writeln!(out, "{}\n", md(&t.description));
    }
    let mut props = vec![
        vec!["Kind".to_string(), t.kind.clone()],
        vec!["Storage mode".into(), t.storage_mode.clone()],
        vec!["Rows".into(), rows_text(t)],
        vec!["Hidden".into(), yes(t.hidden).into()],
    ];
    if !t.category.is_empty() {
        props.push(vec!["Data category".into(), t.category.clone()]);
    }
    md_table(out, &["Property", "Value"], &props);
    md_used(out, &t.used_by, usage);
    if !t.sources.is_empty() {
        let _ = writeln!(out, "{sub} Source\n");
        for s in &t.sources {
            let _ = writeln!(
                out,
                "Partition {} ({}, {}):\n",
                md(&s.name),
                md(&s.source_type),
                md(&s.mode)
            );
            match &s.text {
                Some(x) => fence(out, x, lang(&s.source_type)),
                None => out.push_str("(no text, or left out)\n\n"),
            }
        }
    }
    if !t.columns.is_empty() {
        let _ = writeln!(out, "{sub} Columns\n");
        let mut head = vec![
            "Column",
            "Kind",
            "Type",
            "Format",
            "Display folder",
            "Hidden",
            "Sort by",
            "Data category",
            "Description",
        ];
        if usage {
            head.push("Used by");
        }
        let rows: Vec<Vec<String>> = t
            .columns
            .iter()
            .map(|c| {
                let mut r = vec![
                    c.name.clone(),
                    c.kind.clone(),
                    c.data_type.clone(),
                    c.format.clone(),
                    c.folder.clone(),
                    yes(c.hidden).into(),
                    c.sort_by.clone(),
                    c.category.clone(),
                    c.description.clone(),
                ];
                if usage {
                    r.push(c.used_by.len().to_string());
                }
                r
            })
            .collect();
        md_table(out, &head, &rows);
        for c in t.columns.iter().filter(|c| !c.expression.is_empty()) {
            let _ = writeln!(out, "Column {} (calculated):\n", md(&c.name));
            fence(out, &c.expression, "dax");
        }
        if usage {
            for c in t.columns.iter().filter(|c| !c.used_by.is_empty()) {
                let _ = writeln!(out, "Column {}:", md(&c.name));
                md_used(out, &c.used_by, usage);
            }
        }
    }
    if !t.measures.is_empty() {
        let _ = writeln!(out, "{sub} Measures\n");
        for m in &t.measures {
            let _ = writeln!(out, "{sub}# Measure {}\n", md(&m.name));
            if !m.description.is_empty() {
                let _ = writeln!(out, "{}\n", md(&m.description));
            }
            md_table(
                out,
                &["Format string", "Display folder", "Hidden"],
                &[vec![m.format.clone(), m.folder.clone(), yes(m.hidden).into()]],
            );
            fence(out, &m.expression, "dax");
            if !m.format_expression.is_empty() {
                out.push_str("Dynamic format string:\n\n");
                fence(out, &m.format_expression, "dax");
            }
            md_used(out, &m.used_by, usage);
        }
    }
    if !t.hierarchies.is_empty() {
        let _ = writeln!(out, "{sub} Hierarchies\n");
        let rows: Vec<Vec<String>> = t
            .hierarchies
            .iter()
            .map(|x| {
                vec![
                    x.name.clone(),
                    x.levels.join(" › "),
                    x.folder.clone(),
                    yes(x.hidden).into(),
                    x.description.clone(),
                ]
            })
            .collect();
        md_table(
            out,
            &["Hierarchy", "Levels", "Display folder", "Hidden", "Description"],
            &rows,
        );
    }
    if let Some(g) = &t.calc_group {
        let _ = writeln!(out, "{sub} Calculation group\n");
        let _ = writeln!(out, "Precedence: {}\n", md(&g.precedence));
        if !g.description.is_empty() {
            let _ = writeln!(out, "{}\n", md(&g.description));
        }
        for i in &g.items {
            let _ = writeln!(out, "Item {} (ordinal {}):\n", md(&i.name), md(&i.ordinal));
            if !i.description.is_empty() {
                let _ = writeln!(out, "{}\n", md(&i.description));
            }
            fence(out, &i.expression, "dax");
            if !i.format_expression.is_empty() {
                out.push_str("Format string expression:\n\n");
                fence(out, &i.format_expression, "dax");
            }
        }
    }
}

/// The document's title: `Model documentation: <name>`, or without the colon when the model and
/// the file give no name.
fn title(d: &Doc) -> String {
    if d.name.is_empty() {
        "Model documentation".to_string()
    } else {
        format!("Model documentation: {}", d.name)
    }
}

fn md_head(out: &mut String, d: &Doc) {
    let _ = writeln!(out, "# {}\n", md(&title(d)));
    if !d.description.is_empty() {
        let _ = writeln!(out, "{}\n", md(&d.description));
    }
    out.push_str("Written by BIcraft from the open model.");
    for n in &d.notes {
        let _ = write!(out, " {}", md(n));
    }
    out.push_str("\n\n");
}

/// The sections after the tables (relationships, roles, …), headings at level 2.
fn md_rest(out: &mut String, d: &Doc) {
    let _ = writeln!(out, "<a id=\"relationships\"></a>\n\n## Relationships\n");
    if d.relationships.is_empty() {
        out.push_str("None.\n\n");
    } else {
        let rows: Vec<Vec<String>> = d
            .relationships
            .iter()
            .map(|r| {
                vec![
                    r.from.clone(),
                    r.to.clone(),
                    r.cardinality.clone(),
                    r.direction.clone(),
                    yes(r.active).into(),
                    r.name.clone(),
                ]
            })
            .collect();
        md_table(
            out,
            &[
                "From",
                "To",
                "Cardinality",
                "Cross-filter direction",
                "Active",
                "Name",
            ],
            &rows,
        );
    }
    let _ = writeln!(out, "<a id=\"roles\"></a>\n\n## Roles\n");
    if d.roles.is_empty() {
        out.push_str("None.\n\n");
    }
    for r in &d.roles {
        let _ = writeln!(
            out,
            "### Role {}\n\nPermission: {} · members: {}\n",
            md(&r.name),
            md(&r.permission),
            r.members
        );
        if !r.description.is_empty() {
            let _ = writeln!(out, "{}\n", md(&r.description));
        }
        for (table, f) in &r.filters {
            let _ = writeln!(out, "Filter on {}:\n", md(table));
            fence(out, f, "dax");
        }
    }
    let _ = writeln!(out, "<a id=\"perspectives\"></a>\n\n## Perspectives\n");
    if d.perspectives.is_empty() {
        out.push_str("None.\n\n");
    }
    for p in &d.perspectives {
        let _ = writeln!(out, "### Perspective {}\n", md(&p.name));
        if !p.description.is_empty() {
            let _ = writeln!(out, "{}\n", md(&p.description));
        }
        let rows: Vec<Vec<String>> = p
            .members
            .iter()
            .map(|(t, k, n)| vec![t.clone(), k.clone(), n.clone()])
            .collect();
        md_table(out, &["Table", "Kind", "Member"], &rows);
    }
    let _ = writeln!(out, "<a id=\"translations\"></a>\n\n## Translations\n");
    if d.cultures.is_empty() {
        out.push_str("None.\n\n");
    } else {
        let rows: Vec<Vec<String>> = d
            .cultures
            .iter()
            .map(|(c, n)| vec![c.clone(), n.to_string()])
            .collect();
        md_table(out, &["Culture", "Translations"], &rows);
        let rows: Vec<Vec<String>> = d
            .translations
            .iter()
            .map(|t| {
                vec![
                    t.culture.clone(),
                    t.object.clone(),
                    t.property.clone(),
                    t.value.clone(),
                ]
            })
            .collect();
        if !rows.is_empty() {
            md_table(out, &["Culture", "Object", "Property", "Value"], &rows);
        }
    }
    let _ = writeln!(
        out,
        "<a id=\"queries\"></a>\n\n## Shared queries and parameters\n"
    );
    if d.expressions.is_empty() {
        out.push_str("None.\n\n");
    }
    for e in &d.expressions {
        let _ = writeln!(out, "### {} ({})\n", md(&e.name), md(&e.kind));
        if !e.description.is_empty() {
            let _ = writeln!(out, "{}\n", md(&e.description));
        }
        match &e.expression {
            Some(x) => fence(out, x, if e.kind == "m" { "powerquery" } else { "" }),
            None => out.push_str("(no text, or left out)\n\n"),
        }
        md_used(out, &e.used_by, d.usage);
    }
}

fn md_model(out: &mut String, d: &Doc) {
    let _ = writeln!(out, "<a id=\"model\"></a>\n\n## Model\n");
    let rows: Vec<Vec<String>> = d
        .properties
        .iter()
        .map(|(k, v)| vec![k.clone(), v.clone()])
        .collect();
    md_table(out, &["Property", "Value"], &rows);
}

fn md_tables_summary(out: &mut String, d: &Doc, link: &dyn Fn(usize) -> String) {
    let _ = writeln!(out, "<a id=\"tables\"></a>\n\n## Tables\n");
    let rows: Vec<Vec<String>> = d
        .tables
        .iter()
        .map(|t| {
            vec![
                t.name.clone(),
                t.kind.clone(),
                t.storage_mode.clone(),
                rows_text(t),
                t.columns.len().to_string(),
                t.measures.len().to_string(),
                t.description.clone(),
            ]
        })
        .collect();
    let _ = writeln!(
        out,
        "| Table | Kind | Storage mode | Rows | Columns | Measures | Description |"
    );
    out.push_str("|---|---|---|---|---|---|---|\n");
    for (i, r) in rows.iter().enumerate() {
        let mut cells: Vec<String> = r.iter().map(|c| cell(c)).collect();
        if let Some(first) = cells.first_mut() {
            *first = format!("[{first}]({})", link(i));
        }
        let _ = writeln!(out, "| {} |", cells.join(" | "));
    }
    out.push('\n');
}

fn table_anchor(i: usize) -> String {
    format!("table-{}", i.saturating_add(1))
}

/// The whole document as one Markdown file.
pub(crate) fn markdown(d: &Doc) -> String {
    let mut out = String::new();
    md_head(&mut out, d);
    out.push_str("## Contents\n\n- [Model](#model)\n- [Tables](#tables)\n");
    for (i, t) in d.tables.iter().enumerate() {
        let _ = writeln!(out, "  - [{}](#{})", md(&t.name), table_anchor(i));
    }
    out.push_str(
        "- [Relationships](#relationships)\n- [Roles](#roles)\n- [Perspectives](#perspectives)\n- [Translations](#translations)\n- [Shared queries and parameters](#queries)\n\n",
    );
    md_model(&mut out, d);
    md_tables_summary(&mut out, d, &|i| format!("#{}", table_anchor(i)));
    for (i, t) in d.tables.iter().enumerate() {
        md_table_section(&mut out, t, 3, &table_anchor(i), d.usage);
    }
    md_rest(&mut out, d);
    out
}

/// A file-name-safe slug of a table name (ASCII letters and digits, dashes).
fn slug(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            o.push(c.to_ascii_lowercase());
        } else if !o.ends_with('-') && !o.is_empty() {
            o.push('-');
        }
        if o.len() >= 40 {
            break;
        }
    }
    let o = o.trim_end_matches('-').to_string();
    if o.is_empty() { "table".into() } else { o }
}

/// The document as a folder: `index.md` and `tables/NNN-name.md`, as (relative path, text).
pub(crate) fn markdown_folder(d: &Doc) -> Vec<(String, String)> {
    let files: Vec<String> = d
        .tables
        .iter()
        .enumerate()
        .map(|(i, t)| format!("tables/{:03}-{}.md", i.saturating_add(1), slug(&t.name)))
        .collect();
    let mut index = String::new();
    md_head(&mut index, d);
    md_model(&mut index, d);
    md_tables_summary(&mut index, d, &|i| files.get(i).cloned().unwrap_or_default());
    md_rest(&mut index, d);
    let mut out = vec![("index.md".to_string(), index)];
    for (i, t) in d.tables.iter().enumerate() {
        let mut page = format!("[{}](../index.md)\n\n", md(&title(d)));
        md_table_section(&mut page, t, 1, &table_anchor(i), d.usage);
        out.push((files.get(i).cloned().unwrap_or_default(), page));
    }
    out
}

// ---------------------------------------------------------------------------------------------
// HTML
// ---------------------------------------------------------------------------------------------

/// HTML text, escaped.
fn h(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in cut(&line_feeds(s), MAX_TEXT).chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            c => o.push(c),
        }
    }
    o
}

fn h_code(out: &mut String, code: &str, label: &str) {
    let _ = writeln!(
        out,
        "<pre tabindex=\"0\" role=\"region\" aria-label=\"{}\"><code>{}</code></pre>",
        h(label),
        h(code)
    );
}

fn h_table(out: &mut String, caption: &str, head: &[&str], rows: &[Vec<String>]) {
    let _ = write!(
        out,
        "<div class=\"scroll\"><table><caption>{}</caption><thead><tr>",
        h(caption)
    );
    for c in head {
        let _ = write!(out, "<th scope=\"col\">{}</th>", h(c));
    }
    out.push_str("</tr></thead><tbody>\n");
    for r in rows {
        out.push_str("<tr data-s>");
        for c in r {
            let _ = write!(out, "<td>{}</td>", h(c).replace('\n', "<br>"));
        }
        out.push_str("</tr>\n");
    }
    out.push_str("</tbody></table></div>\n");
}

fn h_used(out: &mut String, used: &[String], usage: bool) {
    if !usage {
        return;
    }
    if used.is_empty() {
        out.push_str("<p class=\"muted\">Used by: nothing found.</p>\n");
        return;
    }
    let (shown, more) = listed(used);
    let _ = write!(out, "<details><summary>Used by ({})</summary><ul>", used.len());
    for u in shown {
        let _ = write!(out, "<li>{}</li>", h(u));
    }
    if more > 0 {
        let _ = write!(out, "<li>… and {more} more</li>");
    }
    out.push_str("</ul></details>\n");
}

fn h_table_section(out: &mut String, t: &TableDoc, anchor: &str, usage: bool) {
    let _ = writeln!(
        out,
        "<section class=\"table\" id=\"{anchor}\" data-s aria-labelledby=\"{anchor}-h\"><h3 id=\"{anchor}-h\">Table {}</h3>",
        h(&t.name)
    );
    if !t.description.is_empty() {
        let _ = writeln!(out, "<p>{}</p>", h(&t.description));
    }
    let _ = writeln!(
        out,
        "<p class=\"facts\"><span>Kind: {}</span> <span>Storage mode: {}</span> <span>Rows: {}</span> <span>Hidden: {}</span>{}</p>",
        h(&t.kind),
        h(&t.storage_mode),
        h(&rows_text(t)),
        yes(t.hidden),
        if t.category.is_empty() {
            String::new()
        } else {
            format!(" <span>Data category: {}</span>", h(&t.category))
        }
    );
    h_used(out, &t.used_by, usage);
    for s in &t.sources {
        let _ = writeln!(
            out,
            "<h4>Source: partition {} ({}, {})</h4>",
            h(&s.name),
            h(&s.source_type),
            h(&s.mode)
        );
        match &s.text {
            Some(x) => h_code(out, x, &format!("Source of partition {}", s.name)),
            None => out.push_str("<p class=\"muted\">No text, or left out.</p>\n"),
        }
    }
    if !t.columns.is_empty() {
        let mut head = vec![
            "Column",
            "Kind",
            "Type",
            "Format",
            "Display folder",
            "Hidden",
            "Sort by",
            "Data category",
            "Description",
            "Expression",
        ];
        if usage {
            head.push("Used by");
        }
        let rows: Vec<Vec<String>> = t
            .columns
            .iter()
            .map(|c| {
                let mut r = vec![
                    c.name.clone(),
                    c.kind.clone(),
                    c.data_type.clone(),
                    c.format.clone(),
                    c.folder.clone(),
                    yes(c.hidden).into(),
                    c.sort_by.clone(),
                    c.category.clone(),
                    c.description.clone(),
                    c.expression.clone(),
                ];
                if usage {
                    let (shown, more) = listed(&c.used_by);
                    let mut u = shown.join("\n");
                    if more > 0 {
                        let _ = write!(u, "\n… and {more} more");
                    }
                    r.push(u);
                }
                r
            })
            .collect();
        h_table(out, &format!("Columns of {}", t.name), &head, &rows);
    }
    for m in &t.measures {
        let _ = writeln!(
            out,
            "<div class=\"measure\" data-s><h4>Measure {}</h4>",
            h(&m.name)
        );
        if !m.description.is_empty() {
            let _ = writeln!(out, "<p>{}</p>", h(&m.description));
        }
        let _ = writeln!(
            out,
            "<p class=\"facts\"><span>Format string: {}</span> <span>Display folder: {}</span> <span>Hidden: {}</span></p>",
            h(&m.format),
            h(&m.folder),
            yes(m.hidden)
        );
        h_code(out, &m.expression, &format!("DAX of measure {}", m.name));
        if !m.format_expression.is_empty() {
            out.push_str("<p>Dynamic format string:</p>\n");
            h_code(
                out,
                &m.format_expression,
                &format!("Format string of measure {}", m.name),
            );
        }
        h_used(out, &m.used_by, usage);
        out.push_str("</div>\n");
    }
    if !t.hierarchies.is_empty() {
        let rows: Vec<Vec<String>> = t
            .hierarchies
            .iter()
            .map(|x| {
                vec![
                    x.name.clone(),
                    x.levels.join(" › "),
                    x.folder.clone(),
                    yes(x.hidden).into(),
                    x.description.clone(),
                ]
            })
            .collect();
        h_table(
            out,
            &format!("Hierarchies of {}", t.name),
            &["Hierarchy", "Levels", "Display folder", "Hidden", "Description"],
            &rows,
        );
    }
    if let Some(g) = &t.calc_group {
        let _ = writeln!(
            out,
            "<h4>Calculation group (precedence {})</h4>",
            h(&g.precedence)
        );
        if !g.description.is_empty() {
            let _ = writeln!(out, "<p>{}</p>", h(&g.description));
        }
        for i in &g.items {
            let _ = writeln!(
                out,
                "<div class=\"measure\" data-s><h5>Item {} (ordinal {})</h5>",
                h(&i.name),
                h(&i.ordinal)
            );
            if !i.description.is_empty() {
                let _ = writeln!(out, "<p>{}</p>", h(&i.description));
            }
            h_code(out, &i.expression, &format!("DAX of item {}", i.name));
            if !i.format_expression.is_empty() {
                h_code(
                    out,
                    &i.format_expression,
                    &format!("Format string of item {}", i.name),
                );
            }
            out.push_str("</div>\n");
        }
    }
    out.push_str("</section>\n");
}

/// BIcraft's own page style: colour tokens in light and dark, a contents column beside the
/// document that moves above it on narrow screens.
const STYLE: &str = r#":root{--bg:#ffffff;--fg:#1b1f24;--muted:#57606a;--line:#d0d7de;--panel:#f6f8fa;--accent:#0b5cad;--mark:#fff3c4}
@media (prefers-color-scheme: dark){:root{--bg:#16181c;--fg:#e6e8eb;--muted:#a3abb5;--line:#3a4048;--panel:#1f2329;--accent:#7cb7ff;--mark:#4a3f12}}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--fg);font:15px/1.5 system-ui,-apple-system,"Segoe UI",Roboto,sans-serif}
header{position:sticky;top:0;z-index:1;background:var(--bg);border-bottom:1px solid var(--line);padding:12px 16px}
header h1{font-size:20px;margin:0 0 8px}
header input{font:inherit;color:var(--fg);background:var(--panel);border:1px solid var(--muted);border-radius:6px;padding:6px 10px;width:min(420px,100%)}
header input:focus{outline:2px solid var(--accent);outline-offset:1px}
.layout{display:grid;grid-template-columns:260px minmax(0,1fr);gap:24px;padding:16px}
nav{position:sticky;top:96px;align-self:start;max-height:calc(100vh - 112px);overflow:auto;font-size:14px}
nav ul{list-style:none;margin:0;padding-left:12px}
nav>ul{padding-left:0}
a{color:var(--accent)}
a:focus-visible{outline:2px solid var(--accent)}
h2{border-bottom:1px solid var(--line);padding-bottom:4px;margin-top:32px}
section.table{border:1px solid var(--line);border-radius:8px;padding:4px 16px 12px;margin:16px 0}
.measure{border-left:3px solid var(--line);padding-left:12px;margin:12px 0}
.facts span{display:inline-block;background:var(--panel);border:1px solid var(--line);border-radius:4px;padding:0 6px;margin:2px 4px 2px 0}
.muted{color:var(--muted)}
.scroll{overflow-x:auto}
table{border-collapse:collapse;margin:8px 0;font-size:14px}
caption{text-align:left;font-weight:600;padding:4px 0}
th,td{border:1px solid var(--line);padding:4px 8px;text-align:left;vertical-align:top}
th{background:var(--panel)}
pre{background:var(--panel);border:1px solid var(--line);border-radius:6px;padding:8px 12px;overflow:auto;font:13px/1.45 ui-monospace,Consolas,monospace}
[hidden]{display:none!important}
@media (max-width:800px){.layout{grid-template-columns:1fr}nav{position:static;max-height:none}}"#;

/// The search: hides what does not contain the words typed, and says how many places match.
const SCRIPT: &str = r#"(function(){var q=document.getElementById('q'),st=document.getElementById('found');
function run(){var v=q.value.trim().toLowerCase(),n=0;
document.querySelectorAll('[data-s]').forEach(function(e){var hit=!v||e.textContent.toLowerCase().indexOf(v)>=0;e.hidden=!hit;if(hit&&v)n++;});
st.textContent=v?(n+' matching '+(n==1?'item':'items')):'';}
q.addEventListener('input',run);})();"#;

/// The whole document as one HTML file that loads nothing else.
pub(crate) fn html(d: &Doc) -> String {
    let mut out = String::new();
    let title = title(d);
    let _ = writeln!(
        out,
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<meta name=\"color-scheme\" content=\"light dark\">\n<title>{}</title>\n<style>\n{STYLE}\n</style>\n</head>\n<body>",
        h(&title)
    );
    let _ = writeln!(
        out,
        "<header><h1>{}</h1><label for=\"q\">Search </label><input id=\"q\" type=\"search\" autocomplete=\"off\" placeholder=\"Table, column, measure, DAX…\"> <span id=\"found\" class=\"muted\" role=\"status\" aria-live=\"polite\"></span></header>",
        h(&title)
    );
    out.push_str("<div class=\"layout\">\n<nav aria-label=\"Contents\"><ul><li><a href=\"#model\">Model</a></li><li><a href=\"#tables\">Tables</a><ul>");
    for (i, t) in d.tables.iter().enumerate() {
        let _ = write!(
            out,
            "<li><a href=\"#{}\">{}</a></li>",
            table_anchor(i),
            h(&t.name)
        );
    }
    out.push_str("</ul></li><li><a href=\"#relationships\">Relationships</a></li><li><a href=\"#roles\">Roles</a></li><li><a href=\"#perspectives\">Perspectives</a></li><li><a href=\"#translations\">Translations</a></li><li><a href=\"#queries\">Shared queries and parameters</a></li></ul></nav>\n<main>\n");
    if !d.description.is_empty() {
        let _ = writeln!(out, "<p>{}</p>", h(&d.description));
    }
    out.push_str("<p class=\"muted\">Written by BIcraft from the open model.");
    for n in &d.notes {
        let _ = write!(out, " {}", h(n));
    }
    out.push_str("</p>\n<h2 id=\"model\">Model</h2>\n");
    let props: Vec<Vec<String>> = d
        .properties
        .iter()
        .map(|(k, v)| vec![k.clone(), v.clone()])
        .collect();
    h_table(&mut out, "Model properties", &["Property", "Value"], &props);
    out.push_str("<h2 id=\"tables\">Tables</h2>\n");
    let rows: Vec<Vec<String>> = d
        .tables
        .iter()
        .map(|t| {
            vec![
                t.name.clone(),
                t.kind.clone(),
                t.storage_mode.clone(),
                rows_text(t),
                t.columns.len().to_string(),
                t.measures.len().to_string(),
            ]
        })
        .collect();
    h_table(
        &mut out,
        "Tables",
        &["Table", "Kind", "Storage mode", "Rows", "Columns", "Measures"],
        &rows,
    );
    for (i, t) in d.tables.iter().enumerate() {
        h_table_section(&mut out, t, &table_anchor(i), d.usage);
    }
    out.push_str("<h2 id=\"relationships\">Relationships</h2>\n");
    let rows: Vec<Vec<String>> = d
        .relationships
        .iter()
        .map(|r| {
            vec![
                r.from.clone(),
                r.to.clone(),
                r.cardinality.clone(),
                r.direction.clone(),
                yes(r.active).into(),
                r.name.clone(),
            ]
        })
        .collect();
    h_table(
        &mut out,
        "Relationships",
        &[
            "From",
            "To",
            "Cardinality",
            "Cross-filter direction",
            "Active",
            "Name",
        ],
        &rows,
    );
    out.push_str("<h2 id=\"roles\">Roles</h2>\n");
    for r in &d.roles {
        let _ = writeln!(
            out,
            "<div class=\"measure\" data-s><h3>Role {}</h3><p class=\"facts\"><span>Permission: {}</span> <span>Members: {}</span></p>",
            h(&r.name),
            h(&r.permission),
            r.members
        );
        if !r.description.is_empty() {
            let _ = writeln!(out, "<p>{}</p>", h(&r.description));
        }
        for (table, f) in &r.filters {
            let _ = writeln!(out, "<p>Filter on {}:</p>", h(table));
            h_code(&mut out, f, &format!("Row filter on {table}"));
        }
        out.push_str("</div>\n");
    }
    out.push_str("<h2 id=\"perspectives\">Perspectives</h2>\n");
    for p in &d.perspectives {
        let rows: Vec<Vec<String>> = p
            .members
            .iter()
            .map(|(t, k, n)| vec![t.clone(), k.clone(), n.clone()])
            .collect();
        let _ = writeln!(out, "<div data-s><h3>Perspective {}</h3>", h(&p.name));
        if !p.description.is_empty() {
            let _ = writeln!(out, "<p>{}</p>", h(&p.description));
        }
        h_table(
            &mut out,
            &format!("Members of {}", p.name),
            &["Table", "Kind", "Member"],
            &rows,
        );
        out.push_str("</div>\n");
    }
    out.push_str("<h2 id=\"translations\">Translations</h2>\n");
    let rows: Vec<Vec<String>> = d
        .translations
        .iter()
        .map(|t| {
            vec![
                t.culture.clone(),
                t.object.clone(),
                t.property.clone(),
                t.value.clone(),
            ]
        })
        .collect();
    h_table(
        &mut out,
        "Translations",
        &["Culture", "Object", "Property", "Value"],
        &rows,
    );
    out.push_str("<h2 id=\"queries\">Shared queries and parameters</h2>\n");
    for e in &d.expressions {
        let _ = writeln!(
            out,
            "<div class=\"measure\" data-s><h3>{} ({})</h3>",
            h(&e.name),
            h(&e.kind)
        );
        if !e.description.is_empty() {
            let _ = writeln!(out, "<p>{}</p>", h(&e.description));
        }
        match &e.expression {
            Some(x) => h_code(&mut out, x, &format!("Expression {}", e.name)),
            None => out.push_str("<p class=\"muted\">No text, or left out.</p>\n"),
        }
        h_used(&mut out, &e.used_by, d.usage);
        out.push_str("</div>\n");
    }
    let _ = writeln!(
        out,
        "</main>\n</div>\n<script>\n{SCRIPT}\n</script>\n</body>\n</html>"
    );
    out
}

// ---------------------------------------------------------------------------------------------
// XLSX
// ---------------------------------------------------------------------------------------------

/// `s` as a cell holds it: cut by what a cell counts, UTF-16 units, of which an emoji takes two.
fn cell_text(s: &str) -> String {
    let mut units = 0usize;
    let whole = s.chars().take_while(|c| {
        units = units.saturating_add(c.len_utf16());
        units <= XLSX_CELL
    });
    cut(s, whole.count())
}

/// The `cols` of a sheet: each as wide as its longest line, within bounds.
fn widths(head: &[&str], rows: &[Vec<String>]) -> String {
    let mut out = String::from("<cols>");
    for (i, h) in head.iter().enumerate() {
        let texts = rows.iter().take(SHEET_ROWS).filter_map(|r| r.get(i));
        let n = texts.map(|t| places(t)).max().unwrap_or(0).max(places(h));
        let (at, width) = (i.saturating_add(1), n.clamp(8, 60).saturating_add(2));
        let _ = write!(
            out,
            "<col min=\"{at}\" max=\"{at}\" width=\"{width}\" customWidth=\"1\"/>"
        );
    }
    out.push_str("</cols>");
    if head.is_empty() { String::new() } else { out }
}

/// A worksheet: a bold, frozen header row, then the rows as inline strings.
fn sheet(head: &[&str], rows: &[Vec<String>]) -> String {
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetViews><sheetView workbookViewId=\"0\"><pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/></sheetView></sheetViews>",
    );
    s.push_str(&widths(head, rows));
    s.push_str("<sheetData>");
    let put = |s: &mut String, at: &str, text: &str, style: &str| {
        if !text.is_empty() {
            let _ = write!(
                s,
                "<c r=\"{at}\" t=\"inlineStr\"{style}><is><t xml:space=\"preserve\">{}</t></is></c>",
                xml_escape(&cell_text(text))
            );
        }
    };
    s.push_str("<row r=\"1\">");
    for (i, c) in head.iter().enumerate() {
        put(&mut s, &format!("{}1", col_letters(i)), c, " s=\"3\"");
    }
    s.push_str("</row>");
    for (n, r) in rows.iter().take(SHEET_ROWS).enumerate() {
        let rn = n.saturating_add(2);
        let _ = write!(s, "<row r=\"{rn}\">");
        for (i, c) in r.iter().enumerate() {
            put(&mut s, &format!("{}{rn}", col_letters(i)), c, "");
        }
        s.push_str("</row>");
    }
    s.push_str("</sheetData></worksheet>");
    s
}

fn used_cell(used: &[String]) -> String {
    let (shown, more) = listed(used);
    let mut u = shown.join("\n");
    if more > 0 {
        let _ = write!(u, "\n… and {more} more");
    }
    u
}

/// The document as a workbook: Model, Tables, Columns, Measures, Relationships, Hierarchies,
/// Roles, Calculation groups, Perspectives, Translations, Queries.
pub(crate) fn xlsx(d: &Doc) -> Result<Vec<u8>, String> {
    let mut model: Vec<Vec<String>> = Vec::new();
    if !d.name.is_empty() {
        model.push(vec!["Name".into(), d.name.clone()]);
    }
    if !d.description.is_empty() {
        model.push(vec!["Description".into(), d.description.clone()]);
    }
    model.extend(d.properties.iter().map(|(k, v)| vec![k.clone(), v.clone()]));
    for n in &d.notes {
        model.push(vec!["Note".into(), n.clone()]);
    }
    let usage = |used: &[String]| if d.usage { used_cell(used) } else { String::new() };
    let mut tables = Vec::new();
    let mut columns = Vec::new();
    let mut measures = Vec::new();
    let mut hierarchies = Vec::new();
    let mut items = Vec::new();
    for t in &d.tables {
        let source = t
            .sources
            .iter()
            .filter_map(|s| s.text.clone())
            .collect::<Vec<_>>()
            .join("\n\n");
        let types = t
            .sources
            .iter()
            .map(|s| s.source_type.clone())
            .collect::<Vec<_>>()
            .join(", ");
        tables.push(vec![
            t.name.clone(),
            t.kind.clone(),
            t.storage_mode.clone(),
            rows_text(t),
            yes(t.hidden).into(),
            t.category.clone(),
            t.description.clone(),
            types,
            source,
            usage(&t.used_by),
        ]);
        for c in &t.columns {
            columns.push(vec![
                t.name.clone(),
                c.name.clone(),
                c.kind.clone(),
                c.data_type.clone(),
                c.format.clone(),
                c.folder.clone(),
                yes(c.hidden).into(),
                c.sort_by.clone(),
                c.category.clone(),
                c.description.clone(),
                c.expression.clone(),
                usage(&c.used_by),
            ]);
        }
        for m in &t.measures {
            measures.push(vec![
                t.name.clone(),
                m.name.clone(),
                m.expression.clone(),
                m.format.clone(),
                m.format_expression.clone(),
                m.folder.clone(),
                yes(m.hidden).into(),
                m.description.clone(),
                usage(&m.used_by),
            ]);
        }
        for x in &t.hierarchies {
            hierarchies.push(vec![
                t.name.clone(),
                x.name.clone(),
                x.levels.join(" › "),
                x.folder.clone(),
                yes(x.hidden).into(),
                x.description.clone(),
            ]);
        }
        if let Some(g) = &t.calc_group {
            for i in &g.items {
                items.push(vec![
                    t.name.clone(),
                    g.precedence.clone(),
                    i.name.clone(),
                    i.ordinal.clone(),
                    i.expression.clone(),
                    i.format_expression.clone(),
                    i.description.clone(),
                ]);
            }
        }
    }
    let relationships: Vec<Vec<String>> = d
        .relationships
        .iter()
        .map(|r| {
            vec![
                r.from.clone(),
                r.to.clone(),
                r.cardinality.clone(),
                r.direction.clone(),
                yes(r.active).into(),
                r.name.clone(),
            ]
        })
        .collect();
    let mut roles = Vec::new();
    for r in &d.roles {
        if r.filters.is_empty() {
            roles.push(vec![
                r.name.clone(),
                r.permission.clone(),
                r.members.to_string(),
                String::new(),
                String::new(),
                r.description.clone(),
            ]);
        }
        for (t, f) in &r.filters {
            roles.push(vec![
                r.name.clone(),
                r.permission.clone(),
                r.members.to_string(),
                t.clone(),
                f.clone(),
                r.description.clone(),
            ]);
        }
    }
    let perspectives: Vec<Vec<String>> = d
        .perspectives
        .iter()
        .flat_map(|p| {
            p.members
                .iter()
                .map(|(t, k, n)| vec![p.name.clone(), t.clone(), k.clone(), n.clone()])
        })
        .collect();
    let translations: Vec<Vec<String>> = d
        .translations
        .iter()
        .map(|t| {
            vec![
                t.culture.clone(),
                t.object.clone(),
                t.property.clone(),
                t.value.clone(),
            ]
        })
        .collect();
    let queries: Vec<Vec<String>> = d
        .expressions
        .iter()
        .map(|e| {
            vec![
                e.name.clone(),
                e.kind.clone(),
                e.expression.clone().unwrap_or_default(),
                e.description.clone(),
                usage(&e.used_by),
            ]
        })
        .collect();
    let sheets = vec![
        ("Model", sheet(&["Property", "Value"], &model)),
        (
            "Tables",
            sheet(
                &[
                    "Table",
                    "Kind",
                    "Storage mode",
                    "Rows",
                    "Hidden",
                    "Data category",
                    "Description",
                    "Source type",
                    "Source",
                    "Used by",
                ],
                &tables,
            ),
        ),
        (
            "Columns",
            sheet(
                &[
                    "Table",
                    "Column",
                    "Kind",
                    "Data type",
                    "Format",
                    "Display folder",
                    "Hidden",
                    "Sort by",
                    "Data category",
                    "Description",
                    "Expression",
                    "Used by",
                ],
                &columns,
            ),
        ),
        (
            "Measures",
            sheet(
                &[
                    "Table",
                    "Measure",
                    "Expression",
                    "Format string",
                    "Dynamic format string",
                    "Display folder",
                    "Hidden",
                    "Description",
                    "Used by",
                ],
                &measures,
            ),
        ),
        (
            "Relationships",
            sheet(
                &[
                    "From",
                    "To",
                    "Cardinality",
                    "Cross-filter direction",
                    "Active",
                    "Name",
                ],
                &relationships,
            ),
        ),
        (
            "Hierarchies",
            sheet(
                &[
                    "Table",
                    "Hierarchy",
                    "Levels",
                    "Display folder",
                    "Hidden",
                    "Description",
                ],
                &hierarchies,
            ),
        ),
        (
            "Roles",
            sheet(
                &[
                    "Role",
                    "Permission",
                    "Members",
                    "Table",
                    "Row filter",
                    "Description",
                ],
                &roles,
            ),
        ),
        (
            "Calculation groups",
            sheet(
                &[
                    "Table",
                    "Precedence",
                    "Item",
                    "Ordinal",
                    "Expression",
                    "Format string expression",
                    "Description",
                ],
                &items,
            ),
        ),
        (
            "Perspectives",
            sheet(&["Perspective", "Table", "Kind", "Member"], &perspectives),
        ),
        (
            "Translations",
            sheet(&["Culture", "Object", "Property", "Value"], &translations),
        ),
        (
            "Queries",
            sheet(
                &["Name", "Kind", "Expression", "Description", "Used by"],
                &queries,
            ),
        ),
    ];
    workbook(sheets, &[])
}
