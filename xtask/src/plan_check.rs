//! `cargo xtask plan-check [--check | --write] [--base REF]`: the planning documents agree with
//! each other. Not part of `cargo xtask ci` (the code gate): the lead runs it at each merge, and
//! CI runs it in its own job (`.github/workflows/plan-check.yml`, docs/dev/checks.md, "Planning documents").
//!
//! - **Gaps.** Each row of the open table of `docs/gaps.md` links to its own entry heading in
//!   `docs/gaps-open.md`, or to a note; no id twice in the table or among the entries; each entry
//!   of `gaps-open.md` has a row, unless its heading says it is done (`— done`, `— fixed`); no id
//!   twice in `docs/history/gaps-done.md`, unless the second heading says `reopened`; no open id
//!   has an entry there too, unless a heading says `reopened`.
//! - **Links.** Every relative link and `#anchor` of the tracked Markdown resolves: to a tracked
//!   file or folder, and to a heading (GitHub's slugs) or an HTML `id`/`name` of that file. A path
//!   `.gitattributes` leaves out of the public tree (`export-ignore`) is no target: the link would
//!   be broken there.
//! - **Counters.** The "Open gaps" row of ROADMAP.md's headline is generated from the table's
//!   priorities between `<!-- OPEN-GAPS -->` markers (`--write` rewrites it, the default checks
//!   it); the ranked table of `gaps.md` has as many rows as its "top N" heading says and as many
//!   "yes" rows as its text says.
//! - **Standing.** Each row of `docs/standing.md`'s "Scores by area" table scores 0 to 5 and
//!   cites only open gaps; an open gap whose area names a crate a row lists (its last column) is
//!   cited by such a row, so a score is reviewed when a gap it rests on opens or closes (G211).
//! - **Progress log.** When `docs/gaps.md` differs from the merge base with `main` (or `--base
//!   REF`), `docs/history/roadmap-log.md` has a new top line, dated no earlier than today (or
//!   than the last commit's day, when that is earlier: a rerun of an old commit's check).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::process::Command;

const GAPS: &str = "docs/gaps.md";
const GAPS_OPEN: &str = "docs/gaps-open.md";
const GAPS_DONE: &str = "docs/history/gaps-done.md";
const ROADMAP: &str = "ROADMAP.md";
const LOG: &str = "docs/history/roadmap-log.md";
const STANDING: &str = "docs/standing.md";
const OPEN_GAPS: (&str, &str) = ("<!-- OPEN-GAPS -->", "<!-- /OPEN-GAPS -->");
const PRIORITIES: [&str; 4] = ["P0", "P1", "P2", "P3"];
/// Markdown never checked: `plan/` (the maintainers' local notes) and the engine's byte copies of
/// root files (`crates/engine/about/`, links relative to the root; `cargo xtask docs` keeps them equal).
const SKIP: [&str; 2] = ["plan/", "crates/engine/about/"];

pub fn cmd(args: &[String]) -> Result<(), String> {
    let mut write = false;
    let mut base = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--write" => write = true,
            "--check" => write = false,
            "--base" => {
                base = Some(
                    it.next()
                        .ok_or("plan-check: --base needs a git reference")?
                        .clone(),
                )
            }
            other => {
                return Err(format!(
                    "plan-check: unknown argument `{other}` (usage: cargo xtask plan-check [--check|--write] [--base REF])"
                ));
            }
        }
    }
    let root = crate::root();
    let tracked = crate::conflicts::tracked(&root)?;
    let mut docs = BTreeMap::new();
    for f in tracked
        .iter()
        .filter(|f| f.ends_with(".md") && !SKIP.iter().any(|s| f.starts_with(s)))
    {
        if let Ok(text) = std::fs::read_to_string(root.join(f)) {
            docs.insert(f.clone(), text.replace("\r\n", "\n"));
        }
    }
    let doc = |p: &str| {
        docs.get(p)
            .map(String::as_str)
            .ok_or(format!("{p}: not found among the tracked files"))
    };
    let (gaps, open, done) = (doc(GAPS)?, doc(GAPS_OPEN)?, doc(GAPS_DONE)?);

    let mut problems = check_gaps(gaps, open, done);
    problems.extend(check_ranked(gaps));
    problems.extend(check_standing(gaps, doc(STANDING)?));
    let attributes = std::fs::read_to_string(root.join(".gitattributes")).unwrap_or_default();
    problems.extend(check_links(&docs, &tracked, &left_out(&attributes)));

    let roadmap = std::fs::read_to_string(root.join(ROADMAP)).map_err(|e| format!("{ROADMAP}: {e}"))?;
    let wanted = splice_inline(&roadmap, ROADMAP, OPEN_GAPS, &open_gaps_text(gaps));
    match wanted {
        Ok(w) if w == roadmap => {}
        Ok(w) if write => {
            std::fs::write(root.join(ROADMAP), w).map_err(|e| format!("{ROADMAP}: {e}"))?;
            eprintln!("plan-check: wrote the open-gap counts of {ROADMAP}");
        }
        Ok(_) => problems.push(format!(
            "{ROADMAP}: the open-gap counts differ from {GAPS} (run `cargo xtask plan-check --write`)"
        )),
        Err(e) => problems.push(e),
    }

    problems.extend(check_log_against_base(&root, base.as_deref(), doc(LOG)?));

    if problems.is_empty() {
        eprintln!(
            "plan-check: {} Markdown files; gaps rows and entries, links, counters and the progress log agree",
            docs.len()
        );
        return Ok(());
    }
    for p in &problems {
        eprintln!("{p}");
    }
    Err(format!("plan-check: {} problem(s)", problems.len()))
}

// ---- Markdown helpers ----

/// The lines of `text` outside fenced code blocks, with their 1-based numbers.
pub fn prose_lines(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for (i, line) in text.lines().enumerate() {
        let t = line.trim_start();
        let run = |c: char| t.chars().take_while(|x| *x == c).count();
        let opener = [('`', run('`')), ('~', run('~'))]
            .into_iter()
            // a backtick fence's info string holds no backtick (else the line is a code span)
            .find(|(c, n)| *n >= 3 && !(*c == '`' && t.get(*n..).is_some_and(|r| r.contains('`'))));
        match (fence, opener) {
            (None, Some(f)) => fence = Some(f),
            (Some((c, n)), Some((c2, n2))) if c == c2 && n2 >= n && t.trim_end().len() == n2 => fence = None,
            (None, None) => out.push((i + 1, line)),
            _ => {}
        }
    }
    out
}

/// `line` with its inline code spans removed.
fn without_code(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars.get(i) == Some(&'`') {
            let n = chars
                .get(i..)
                .unwrap_or_default()
                .iter()
                .take_while(|c| **c == '`')
                .count();
            // the closing run of the same length
            let mut j = i + n;
            let mut close = None;
            while j < chars.len() {
                if chars.get(j) == Some(&'`') {
                    let m = chars
                        .get(j..)
                        .unwrap_or_default()
                        .iter()
                        .take_while(|c| **c == '`')
                        .count();
                    if m == n {
                        close = Some(j + m);
                        break;
                    }
                    j += m;
                } else {
                    j += 1;
                }
            }
            match close {
                Some(end) => i = end,
                None => {
                    out.extend(chars.get(i..i + n).unwrap_or_default());
                    i += n;
                }
            }
        } else {
            out.extend(chars.get(i));
            i += 1;
        }
    }
    out
}

/// The destinations of the inline links and link definitions of one line (code removed).
pub fn link_targets(line: &str) -> Vec<String> {
    let line = without_code(line);
    let mut out = Vec::new();
    let t = line.trim_start();
    if t.starts_with('[')
        && !t.starts_with("[^")
        && let Some(k) = t.find("]:")
        && let Some(dest) = t.get(k + 2..).and_then(|r| r.split_whitespace().next())
    {
        out.push(dest.trim_matches(['<', '>']).to_owned());
    }
    let mut rest = line.as_str();
    while let Some(k) = rest.find("](") {
        let after = rest.get(k + 2..).unwrap_or("");
        let after_trim = after.trim_start();
        let (dest, used) = if let Some(inner) = after_trim.strip_prefix('<') {
            let end = inner.find('>').unwrap_or(inner.len());
            (inner.get(..end).unwrap_or(""), 0)
        } else {
            let mut depth = 0usize;
            let mut end = after_trim.len();
            for (p, c) in after_trim.char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' if depth == 0 => {
                        end = p;
                        break;
                    }
                    ')' => depth -= 1,
                    c if c.is_whitespace() => {
                        end = p;
                        break;
                    }
                    _ => {}
                }
            }
            (after_trim.get(..end).unwrap_or(""), end)
        };
        if !dest.is_empty() {
            out.push(dest.to_owned());
        }
        rest = after.get(used.max(1)..).unwrap_or("");
    }
    out
}

/// GitHub's anchor of a heading's text: lower case, inline markup dropped, punctuation dropped,
/// spaces turned into `-`.
pub fn slug(heading: &str) -> String {
    let text = without_code_marks(heading);
    let mut out = String::new();
    for c in text.chars().flat_map(char::to_lowercase) {
        if c == ' ' {
            out.push('-');
        } else if c.is_alphanumeric() || c == '-' || c == '_' {
            out.push(c);
        }
    }
    out
}

/// A heading's text as GitHub renders it: backticks, emphasis stars, HTML tags and link
/// destinations dropped (`[text](url)` keeps `text`).
pub fn without_code_marks(heading: &str) -> String {
    let mut s = String::new();
    let mut rest = heading;
    while let Some(k) = rest.find("](") {
        s.push_str(rest.get(..k).unwrap_or(""));
        let after = rest.get(k + 2..).unwrap_or("");
        rest = after.find(')').and_then(|e| after.get(e + 1..)).unwrap_or("");
    }
    s.push_str(rest);
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            '`' | '*' | '[' | ']' => {}
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

/// The headings of `text`: (line, text, anchor), duplicates suffixed `-1`, `-2` as GitHub does.
pub fn headings(text: &str) -> Vec<(usize, String, String)> {
    let lines = prose_lines(text);
    let mut raw: Vec<(usize, String)> = Vec::new();
    let mut prev: Option<(usize, &str)> = None;
    for &(n, line) in &lines {
        let indent = line.len() - line.trim_start().len();
        let t = line.trim();
        let hashes = t.chars().take_while(|c| *c == '#').count();
        if indent <= 3
            && (1..=6).contains(&hashes)
            && t.get(hashes..)
                .is_some_and(|r| r.is_empty() || r.starts_with(' '))
        {
            let body = t.get(hashes..).unwrap_or("").trim();
            let body = body.trim_end_matches('#').trim_end();
            raw.push((n, body.to_owned()));
            prev = None;
            continue;
        }
        let underline = !t.is_empty()
            && indent <= 3
            && ((t.chars().all(|c| c == '=')) || (t.len() >= 3 && t.chars().all(|c| c == '-')));
        if underline
            && let Some((pn, p)) = prev
            && pn + 1 == n
        {
            raw.push((pn, p.trim().to_owned()));
            prev = None;
            continue;
        }
        let paragraph = !t.is_empty()
            && !t.starts_with('|')
            && !t.starts_with("- ")
            && !t.starts_with("* ")
            && !t.starts_with('>')
            && !t.starts_with('<')
            && indent <= 3;
        prev = paragraph.then_some((n, line));
    }
    let mut seen: HashMap<String, usize> = HashMap::new();
    raw.into_iter()
        .map(|(n, body)| {
            let base = slug(&body);
            let k = seen.entry(base.clone()).or_insert(0);
            let anchor = if *k == 0 {
                base.clone()
            } else {
                format!("{base}-{k}")
            };
            *k += 1;
            (n, body, anchor)
        })
        .collect()
}

/// Every anchor of a Markdown file: its headings and its HTML `id="…"` / `name="…"`.
fn anchors(text: &str) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = headings(text).into_iter().map(|(_, _, a)| a).collect();
    for (_, line) in prose_lines(text) {
        for attr in ["id=\"", "name=\""] {
            let mut rest = line;
            while let Some(k) = rest.find(attr) {
                let after = rest.get(k + attr.len()..).unwrap_or("");
                if let Some(e) = after.find('"') {
                    out.insert(after.get(..e).unwrap_or("").to_lowercase());
                }
                rest = after;
            }
        }
    }
    out
}

/// `%XX` escapes decoded (invalid ones kept as written).
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |j: usize| b.get(j).and_then(|c| (*c as char).to_digit(16));
        match (b.get(i), hex(i + 1), hex(i + 2)) {
            (Some(b'%'), Some(h), Some(l)) => {
                out.push(u8::try_from(h * 16 + l).unwrap_or(b'%'));
                i += 3;
            }
            (Some(c), _, _) => {
                out.push(*c);
                i += 1;
            }
            (None, _, _) => break,
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `target` resolved against the folder of `from` (both relative to the repository root), or
/// `None` when it climbs above the root.
pub fn resolve(from: &str, target: &str) -> Option<String> {
    let mut parts: Vec<&str> = if target.starts_with('/') {
        Vec::new()
    } else {
        from.split('/').collect()
    };
    if !target.starts_with('/') {
        parts.pop();
    }
    for p in target.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    Some(parts.join("/"))
}

// ---- Links ----

/// The paths `.gitattributes` leaves out of `git archive`, which makes the public tree: the
/// patterns anchored at the root, without their `/`, that are marked `export-ignore`.
fn left_out(attributes: &str) -> Vec<String> {
    attributes
        .lines()
        .filter_map(|l| {
            let mut words = l.split_whitespace();
            let path = words.next()?.strip_prefix('/')?;
            words
                .any(|w| w == "export-ignore")
                .then(|| path.trim_end_matches('/').to_owned())
        })
        .collect()
}

/// Whether `path` is one of `folders` or below one.
fn within(path: &str, folders: &[String]) -> bool {
    folders.iter().any(|f| {
        path.strip_prefix(f.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

/// Broken relative links and anchors of `docs` (path → text), as `file:line: …`. `tracked` is
/// every tracked file of the repository, `left_out` the paths that are not in the public tree: a
/// document that is there cannot link to them.
fn check_links(docs: &BTreeMap<String, String>, tracked: &[String], left_out: &[String]) -> Vec<String> {
    let files: BTreeSet<&str> = tracked.iter().map(String::as_str).collect();
    let mut dirs: BTreeSet<String> = BTreeSet::from([String::new()]);
    for f in tracked {
        let mut p = f.as_str();
        while let Some(k) = p.rfind('/') {
            p = p.get(..k).unwrap_or("");
            dirs.insert(p.to_owned());
        }
    }
    let mut cache: HashMap<&str, BTreeSet<String>> = HashMap::new();
    let mut out = Vec::new();
    for (file, text) in docs {
        for (n, line) in prose_lines(text) {
            for target in link_targets(line) {
                if target.contains("://")
                    || ["mailto:", "tel:", "data:"].iter().any(|s| target.starts_with(s))
                {
                    continue;
                }
                let (path, frag) = match target.split_once('#') {
                    Some((p, f)) => (p, Some(f)),
                    None => (target.as_str(), None),
                };
                let path = percent_decode(path.split('?').next().unwrap_or(""));
                let resolved = if path.is_empty() {
                    Some(file.clone())
                } else {
                    resolve(file, &path)
                };
                let Some(resolved) = resolved else {
                    out.push(format!(
                        "{file}:{n}: broken link `{target}` (above the repository root)"
                    ));
                    continue;
                };
                let resolved = resolved.trim_end_matches('/').to_owned();
                if within(&resolved, left_out) && !within(file, left_out) {
                    out.push(format!(
                        "{file}:{n}: link `{target}` to a path left out of the public tree (.gitattributes): name it in code instead"
                    ));
                    continue;
                }
                let Some(key) = files.get(resolved.as_str()).copied() else {
                    if !dirs.contains(&resolved) {
                        out.push(format!(
                            "{file}:{n}: broken link `{target}` (no tracked file `{resolved}`)"
                        ));
                    }
                    continue;
                };
                let Some(frag) = frag.filter(|f| !f.is_empty()) else {
                    continue;
                };
                if !key.ends_with(".md") {
                    continue;
                }
                let Some(target_text) = docs.get(key) else {
                    continue;
                };
                let set = cache.entry(key).or_insert_with(|| anchors(target_text));
                if !set.contains(&percent_decode(frag).to_lowercase()) {
                    out.push(format!(
                        "{file}:{n}: broken anchor `{target}` (no heading `#{frag}` in {key})"
                    ));
                }
            }
        }
    }
    out
}

// ---- Gaps ----

/// A gap id (`G12`) at the start of `s`.
fn gap_id(s: &str) -> Option<&str> {
    let digits = s
        .strip_prefix('G')?
        .chars()
        .take_while(char::is_ascii_digit)
        .count();
    (digits > 0).then(|| s.get(..1 + digits)).flatten()
}

/// Every gap id (`G12`) in `s` that starts a word.
fn gap_ids(s: &str) -> Vec<&str> {
    s.char_indices()
        .filter(|(i, c)| {
            *c == 'G'
                && s.get(..*i)
                    .and_then(|b| b.chars().next_back())
                    .is_none_or(|p| !p.is_alphanumeric())
        })
        .filter_map(|(i, _)| s.get(i..).and_then(gap_id))
        .collect()
}

/// The standing table against the open gaps (module docs, "Standing").
fn check_standing(gaps: &str, standing: &str) -> Vec<String> {
    let mut problems = Vec::new();
    // open gap → the crates its area names (`opensearch (and Elasticsearch)` → `opensearch`)
    let open: BTreeMap<&str, Vec<&str>> = section_rows(gaps, "Open gaps")
        .into_iter()
        .filter_map(|(_, l)| {
            let c = cells(l);
            let id = c.first().and_then(|s| gap_id(s))?;
            let area = c.get(2).copied().unwrap_or("");
            let crates = area
                .split(',')
                .map(|a| a.split(" (").next().unwrap_or("").trim())
                .filter(|a| !a.is_empty())
                .collect();
            Some((id, crates))
        })
        .collect();
    // area → (line, cited gaps, crates)
    let mut rows = Vec::new();
    for (line, l) in section_rows(standing, "Scores by area") {
        let c = cells(l);
        let area = c.first().copied().unwrap_or("");
        if !c
            .get(1)
            .and_then(|s| s.parse::<u8>().ok())
            .is_some_and(|s| s <= 5)
        {
            problems.push(format!("{STANDING}:{line}: `{area}` needs a score from 0 to 5"));
        }
        let cited = c.get(3).map(|s| gap_ids(s)).unwrap_or_default();
        for id in &cited {
            if !open.contains_key(id) {
                problems.push(format!(
                    "{STANDING}:{line}: `{area}` cites {id}, which is not an open gap of {GAPS}: \
                     review the score and drop it"
                ));
            }
        }
        let crates: BTreeSet<&str> = c
            .get(4)
            .map(|s| {
                s.split(',')
                    .map(|x| x.trim().trim_matches('`'))
                    .filter(|x| !x.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        rows.push((area, cited, crates));
    }
    for (id, crates) in &open {
        for krate in crates {
            let claiming: Vec<_> = rows.iter().filter(|r| r.2.contains(krate)).collect();
            if !claiming.is_empty() && !claiming.iter().any(|r| r.1.contains(id)) {
                let areas: Vec<_> = claiming.iter().map(|r| format!("`{}`", r.0)).collect();
                problems.push(format!(
                    "{STANDING}: {id} is open and names `{krate}`, but {} does not cite it: review \
                     the score and add it",
                    areas.join(" or ")
                ));
            }
        }
    }
    problems
}

/// The cells of a table row (`| a | b |`), trimmed.
fn cells(line: &str) -> Vec<&str> {
    let t = line.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    t.split('|').map(str::trim).collect()
}

/// The table rows of the `## <title…>` section of `text` (header and separator left out).
fn section_rows<'a>(text: &'a str, title: &str) -> Vec<(usize, &'a str)> {
    let mut inside = false;
    let mut rows = Vec::new();
    for (n, line) in prose_lines(text) {
        if let Some(h) = line.strip_prefix("## ") {
            inside = h.starts_with(title);
            continue;
        }
        if inside && line.trim_start().starts_with('|') {
            rows.push((n, line));
        }
    }
    // the first row is the header, the second the separator
    rows.into_iter().skip(2).collect()
}

struct Row<'a> {
    line: usize,
    id: &'a str,
    priority: &'a str,
    links: Vec<String>,
}

fn open_rows(gaps: &str) -> Vec<Row<'_>> {
    section_rows(gaps, "Open gaps")
        .into_iter()
        .map(|(line, l)| {
            let c = cells(l);
            Row {
                line,
                id: c.first().and_then(|s| gap_id(s)).unwrap_or(""),
                priority: c.get(1).copied().unwrap_or(""),
                links: c.last().map(|s| link_targets(s)).unwrap_or_default(),
            }
        })
        .collect()
}

/// The gap entries of a file: (id, line, heading, anchor).
fn entries(text: &str) -> Vec<(String, usize, String, String)> {
    let lines: BTreeMap<usize, &str> = prose_lines(text).into_iter().collect();
    headings(text)
        .into_iter()
        .filter(|(n, _, _)| lines.get(n).is_some_and(|l| l.starts_with("### ")))
        .filter_map(|(n, body, anchor)| {
            let id = gap_id(&body)?;
            body.get(id.len()..)?
                .starts_with('.')
                .then(|| (id.to_owned(), n, body.clone(), anchor))
        })
        .collect()
}

fn marked_done(heading: &str) -> bool {
    let h = heading.to_lowercase();
    h.contains("— done") || h.contains("— fixed")
}

/// Disagreements between the open table of `gaps.md`, the entries of `gaps-open.md` and the
/// closed entries of `gaps-done.md`.
fn check_gaps(gaps: &str, open: &str, done: &str) -> Vec<String> {
    let mut out = Vec::new();
    let rows = open_rows(gaps);
    let open_entries = entries(open);
    let closed = entries(done);
    let mut ids: BTreeMap<&str, usize> = BTreeMap::new();
    for r in &rows {
        if r.id.is_empty() {
            out.push(format!("{GAPS}:{}: an open-gap row without a gap id", r.line));
            continue;
        }
        if let Some(first) = ids.insert(r.id, r.line) {
            out.push(format!(
                "{GAPS}:{}: {} appears twice in the table (also line {first})",
                r.line, r.id
            ));
        }
        if !PRIORITIES.contains(&r.priority) {
            out.push(format!(
                "{GAPS}:{}: {} has priority `{}` (expected P0 to P3)",
                r.line, r.id, r.priority
            ));
        }
        if r.links.is_empty() {
            out.push(format!("{GAPS}:{}: {} links to no entry or note", r.line, r.id));
        }
        for l in &r.links {
            let Some(anchor) = l.strip_prefix("gaps-open.md#") else {
                if l.starts_with("gaps-open.md") {
                    out.push(format!(
                        "{GAPS}:{}: {} links to {GAPS_OPEN} without an entry anchor",
                        r.line, r.id
                    ));
                }
                continue;
            };
            match open_entries.iter().find(|e| e.3 == anchor.to_lowercase()) {
                None => out.push(format!(
                    "{GAPS}:{}: {} links to `#{anchor}`, which is no entry heading of {GAPS_OPEN}",
                    r.line, r.id
                )),
                Some(e) if e.0 != r.id => out.push(format!(
                    "{GAPS}:{}: {} links to the entry of {} ({GAPS_OPEN}:{})",
                    r.line, r.id, e.0, e.1
                )),
                Some(_) => {}
            }
        }
    }
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for (id, n, heading, _) in &open_entries {
        if let Some(first) = seen.insert(id, *n) {
            out.push(format!(
                "{GAPS_OPEN}:{n}: a second entry for {id} (also line {first})"
            ));
        }
        if !ids.contains_key(id.as_str()) && !marked_done(heading) {
            out.push(format!(
                "{GAPS_OPEN}:{n}: {id} has an entry but no row in {GAPS} (add the row, or move the entry to {GAPS_DONE} if it is closed)"
            ));
        }
    }
    let mut once: BTreeMap<&str, usize> = BTreeMap::new();
    for (id, n, heading, _) in &closed {
        // a merge that keeps both sides of a list of entries writes one of them twice
        if let Some(first) = once.insert(id, *n)
            && !heading.to_lowercase().contains("reopened")
        {
            out.push(format!(
                "{GAPS_DONE}:{n}: a second entry for {id} (also line {first})"
            ));
        }
        let open_heading = open_entries.iter().find(|e| &e.0 == id).map(|e| e.2.as_str());
        let is_open = ids.contains_key(id.as_str()) || open_heading.is_some();
        let reopened = heading.to_lowercase().contains("reopened")
            || open_heading.is_some_and(|h| h.to_lowercase().contains("reopened"));
        if is_open && !reopened {
            out.push(format!(
                "{GAPS_DONE}:{n}: {id} is closed here and open in {GAPS} or {GAPS_OPEN} (say `reopened` in a heading, or drop one)"
            ));
        }
    }
    out
}

// ---- Counters ----

/// The open gaps by priority, as ROADMAP.md's headline writes them.
fn open_gaps_text(gaps: &str) -> String {
    let rows = open_rows(gaps);
    let count = |p: &str| rows.iter().filter(|r| r.priority == p).count();
    let by: Vec<String> = PRIORITIES.iter().map(|p| format!("{p} {}", count(p))).collect();
    format!("**{}**: {}", rows.len(), by.join(", "))
}

/// `text` with what lies between the two markers (on one line or not) replaced by `content`.
fn splice_inline(
    text: &str,
    file: &str,
    (start, end): (&str, &str),
    content: &str,
) -> Result<String, String> {
    let (Some(a), Some(b)) = (text.find(start), text.find(end)) else {
        return Err(format!("{file}: needs the markers `{start}` and `{end}`"));
    };
    if b < a {
        return Err(format!("{file}: `{end}` comes before `{start}`"));
    }
    let head = text.get(..a + start.len()).unwrap_or("");
    let tail = text.get(b..).unwrap_or("");
    Ok(format!("{head}{content}{tail}"))
}

const NUMBER_WORDS: [&str; 21] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
    "twenty",
];

fn number(word: &str) -> Option<usize> {
    word.parse()
        .ok()
        .or_else(|| NUMBER_WORDS.iter().position(|w| w.eq_ignore_ascii_case(word)))
}

/// The ranked table of `gaps.md` against its heading ("the top N") and its "yes" count.
fn check_ranked(gaps: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some((hn, heading)) = prose_lines(gaps)
        .into_iter()
        .find(|(_, l)| l.starts_with("## Ranked"))
    else {
        return out;
    };
    let rows = section_rows(gaps, "Ranked");
    if let Some(n) = heading.split_whitespace().last().and_then(number)
        && n != rows.len()
    {
        out.push(format!(
            "{GAPS}:{hn}: the heading says {n}, the ranked table has {} rows",
            rows.len()
        ));
    }
    let header = prose_lines(gaps)
        .into_iter()
        .skip_while(|(n, _)| *n <= hn)
        .find(|(_, l)| l.trim_start().starts_with('|'));
    let col = header.and_then(|(_, h)| cells(h).iter().position(|c| *c == "Next release"));
    let Some(col) = col else {
        return out;
    };
    let yes = rows
        .iter()
        .filter(|(_, l)| cells(l).get(col).is_some_and(|c| *c == "yes"))
        .count();
    for (n, line) in prose_lines(gaps).into_iter().skip_while(|(n, _)| *n <= hn) {
        if line.starts_with("## ") {
            break;
        }
        let Some(k) = line.find(" \"yes\" row") else {
            continue;
        };
        let said = line
            .get(..k)
            .and_then(|s| s.split_whitespace().last())
            .and_then(number);
        if let Some(said) = said.filter(|s| *s != yes) {
            out.push(format!(
                "{GAPS}:{n}: the text says {said} \"yes\" rows, the table has {yes}"
            ));
        }
    }
    out
}

// ---- Progress log ----

/// The first entry line of the progress log (`- YYYY-MM-DD: …`).
fn top_entry(log: &str) -> Option<&str> {
    log.lines().find(|l| l.starts_with("- "))
}

/// Whether a changed `gaps.md` came with a new, dated top line in the progress log.
/// `threshold` is the earliest date (`YYYY-MM-DD`) the new line may have.
fn check_log(gaps_changed: bool, log: &str, base_log: &str, threshold: &str) -> Vec<String> {
    if !gaps_changed {
        return Vec::new();
    }
    let Some(top) = top_entry(log) else {
        return vec![format!("{LOG}: no entry line (`- YYYY-MM-DD: …`)")];
    };
    if base_log.lines().any(|l| l == top) {
        return vec![format!(
            "{GAPS} changed but {LOG} has no new line at its top (add `- {threshold}: …` above the others)"
        )];
    }
    let date = top.get(2..12).unwrap_or("");
    let valid = date.len() == 10
        && date.char_indices().all(|(i, c)| {
            if i == 4 || i == 7 {
                c == '-'
            } else {
                c.is_ascii_digit()
            }
        });
    if !valid {
        return vec![format!("{LOG}: the top line does not start with `- YYYY-MM-DD:`")];
    }
    if date < threshold {
        return vec![format!("{LOG}: the top line is dated {date}, before {threshold}")];
    }
    Vec::new()
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|e| format!("git {}: {e}", args.join(" ")))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// Today's date in UTC, `YYYY-MM-DD` (the progress log's days are the maintainers' Paris days,
/// which never start before UTC's).
fn today() -> Option<String> {
    let secs = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs(),
    )
    .ok()?;
    let (y, m, d) = bicraft_locale::calendar::civil_from_days(secs.div_euclid(86_400));
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

fn check_log_against_base(root: &Path, base: Option<&str>, log: &str) -> Vec<String> {
    let base = match base {
        Some(b) => git(root, &["merge-base", "HEAD", b]),
        None => git(root, &["merge-base", "HEAD", "main"])
            .or_else(|_| git(root, &["merge-base", "HEAD", "origin/main"])),
    };
    let base = match base {
        Ok(b) => b.trim().to_owned(),
        Err(e) => {
            return vec![format!(
                "{LOG}: no merge base to compare with ({e}; pass --base REF)"
            )];
        }
    };
    let changed = match git(root, &["diff", "--name-only", &base, "--", GAPS]) {
        Ok(c) => !c.trim().is_empty(),
        Err(e) => return vec![e],
    };
    if !changed {
        return Vec::new();
    }
    let base_log = git(root, &["show", &format!("{base}:{LOG}")]).unwrap_or_default();
    let head_day = git(root, &["log", "-1", "--format=%cs", "HEAD"]).unwrap_or_default();
    let head_day = head_day.trim();
    let today = today().unwrap_or_default();
    // the earlier of today and the last commit's day, so that a later rerun of a commit's check
    // still passes
    let threshold = if !head_day.is_empty() && head_day < today.as_str() {
        head_day.to_owned()
    } else {
        today
    };
    check_log(true, log, &base_log.replace("\r\n", "\n"), &threshold)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAPS_SAMPLE: &str = "\
# Known gaps

## Ranked: the top 2

| # | Gap | Category | Next release | Hours | Doc |
|---|---|---|:-:|---|---|
| 1 | [G1](gaps-open.md#g1-one-thing) | A | yes | 1 | x |
| 2 | [G2](gaps-open.md#g2-other--mostly-fixed) | B | | 1 | x |

Together: the one \"yes\" row.

## Open gaps

| # | Priority | Area | Left | Entry |
|---|---|---|---|---|
| G1 | P1 | a | left | [entry](gaps-open.md#g1-one-thing) |
| G2 | P3 | b | left | [entry](gaps-open.md#g2-other--mostly-fixed) |
| G3 | P3 | c | left | [note.md](note.md) |
";

    const OPEN_SAMPLE: &str = "\
# Open entries

### G1. One thing

text

### G2. `Other` — mostly fixed

text
";

    const DONE_SAMPLE: &str = "# Closed\n\n### G9. Old — fixed\n";

    #[test]
    fn agreeing_gap_files_pass() {
        assert!(check_gaps(GAPS_SAMPLE, OPEN_SAMPLE, DONE_SAMPLE).is_empty());
        assert!(check_ranked(GAPS_SAMPLE).is_empty());
    }

    #[test]
    fn a_duplicate_id_fails() {
        let g = format!("{GAPS_SAMPLE}| G2 | P2 | b | again | [n](note.md) |\n");
        let p = check_gaps(&g, OPEN_SAMPLE, DONE_SAMPLE);
        assert!(p.iter().any(|p| p.contains("G2 appears twice")), "{p:?}");
        let twice = "### G7. Closed\n\n### G7. Closed\n";
        let p = check_gaps(GAPS_SAMPLE, OPEN_SAMPLE, twice);
        assert!(p.iter().any(|p| p.contains("a second entry for G7")), "{p:?}");
    }

    #[test]
    fn a_row_without_an_entry_fails() {
        let g = GAPS_SAMPLE.replace("#g1-one-thing) |\n", "#g1-gone) |\n");
        let p = check_gaps(&g, OPEN_SAMPLE, DONE_SAMPLE);
        assert!(p.iter().any(|p| p.contains("G1 links to `#g1-gone`")), "{p:?}");
        let g = GAPS_SAMPLE.replace("| [note.md](note.md) |", "| none |");
        let p = check_gaps(&g, OPEN_SAMPLE, DONE_SAMPLE);
        assert!(p.iter().any(|p| p.contains("G3 links to no entry")), "{p:?}");
        let g = GAPS_SAMPLE.replace(
            "| G1 | P1 | a | left | [entry](gaps-open.md#g1-one-thing) |",
            "| G1 | P1 | a | left | [entry](gaps-open.md#g2-other--mostly-fixed) |",
        );
        let p = check_gaps(&g, OPEN_SAMPLE, DONE_SAMPLE);
        assert!(p.iter().any(|p| p.contains("links to the entry of G2")), "{p:?}");
    }

    #[test]
    fn an_entry_without_a_row_fails_unless_done() {
        let o = format!("{OPEN_SAMPLE}\n### G4. Forgotten\n");
        let p = check_gaps(GAPS_SAMPLE, &o, DONE_SAMPLE);
        assert!(
            p.iter().any(|p| p.contains("G4 has an entry but no row")),
            "{p:?}"
        );
        let o = format!("{OPEN_SAMPLE}\n### G4. Kept — done\n");
        assert!(check_gaps(GAPS_SAMPLE, &o, DONE_SAMPLE).is_empty());
    }

    #[test]
    fn open_and_closed_at_once_fails_unless_reopened() {
        let p = check_gaps(GAPS_SAMPLE, OPEN_SAMPLE, "### G3. Third — fixed\n");
        assert!(p.iter().any(|p| p.contains("G3 is closed here")), "{p:?}");
        assert!(check_gaps(GAPS_SAMPLE, OPEN_SAMPLE, "### G3. Third — fixed, reopened\n").is_empty());
    }

    #[test]
    fn github_slugs() {
        assert_eq!(
            slug("G16. `metadata.sqlitedb` objects — mostly fixed"),
            "g16-metadatasqlitedb-objects--mostly-fixed"
        );
        assert_eq!(
            slug("M11: One UI, every command has its button ✅"),
            "m11-one-ui-every-command-has-its-button-"
        );
        assert_eq!(
            slug("Top 20 missing features, as a [proposed](x.md) order"),
            "top-20-missing-features-as-a-proposed-order"
        );
        assert_eq!(slug("snake_case and Ünïcode"), "snake_case-and-ünïcode");
        let a = anchors(
            "# A\n## Same\n## Same\nTitle\n=====\n```\n# not\n```\n    ```` = ```x``` ```` a code span\n## After\n<a id=\"X1\"></a>\n",
        );
        let want: BTreeSet<String> = ["a", "after", "same", "same-1", "title", "x1"]
            .map(String::from)
            .into();
        assert_eq!(a, want);
    }

    fn docs(files: &[(&str, &str)]) -> (BTreeMap<String, String>, Vec<String>) {
        let map = files
            .iter()
            .map(|(p, t)| (p.to_string(), t.to_string()))
            .collect();
        (map, files.iter().map(|(p, _)| p.to_string()).collect())
    }

    #[test]
    fn a_broken_anchor_or_file_is_reported_with_its_line() {
        let (d, t) = docs(&[
            (
                "README.md",
                "# Top\n\nSee [a](docs/a.md#part-two), [b](docs/a.md#part-three),\n[c](docs/missing.md) and [d](#top).\n",
            ),
            (
                "docs/a.md",
                "# A\n\n## Part two\n\nBack to [the top](../README.md#top), [src](../src) and `[x](nowhere.md)`.\n",
            ),
            ("src/lib.rs", ""),
        ]);
        let p = check_links(&d, &t, &[]);
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(
            p[0].starts_with("README.md:3: broken anchor `docs/a.md#part-three`"),
            "{p:?}"
        );
        assert!(
            p[1].starts_with("README.md:4: broken link `docs/missing.md`"),
            "{p:?}"
        );
    }

    #[test]
    fn a_link_to_what_the_public_tree_leaves_out_is_reported() {
        let (d, t) = docs(&[
            (
                "docs/a.md",
                "[x](../oracles/x.md), `oracles/x.md`, [y](../oracles-public/y.md)\n",
            ),
            ("oracles/x.md", "[its neighbour](z.md)\n"),
            ("oracles/z.md", ""),
            ("oracles-public/y.md", ""),
        ]);
        let out = left_out("*.png binary\n# /docs export-ignore\n/oracles export-ignore\n/docs text\n");
        let p = check_links(&d, &t, &out);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].starts_with("docs/a.md:1: link `../oracles/x.md`"), "{p:?}");
    }

    #[test]
    fn links_skip_code_and_urls() {
        assert_eq!(
            link_targets("[a](b.md) `[c](d.md)` [e](https://x.y/(z)) [f](<g h.md>)"),
            ["b.md", "https://x.y/(z)", "g h.md"]
        );
        assert_eq!(link_targets("[ref]: ../x.md \"title\""), ["../x.md"]);
        assert_eq!(
            resolve("docs/a.md", "../ROADMAP.md").as_deref(),
            Some("ROADMAP.md")
        );
        assert_eq!(resolve("a.md", "../x.md"), None);
    }

    fn standing(rows: &str) -> String {
        format!(
            "# Standing\n\n## Scores by area\n\n| Area | Score | Missing | Gaps | Crates |\n|---|:-:|---|---|---|\n{rows}"
        )
    }

    #[test]
    fn the_standing_table_follows_the_open_gaps() {
        // G1 names `a`, G2 `b`, G3 `c` (GAPS_SAMPLE)
        let good = standing("| Files | 4 | x | [G1](gaps-open.md), G2 | `a`, `b` |\n| Other | 3 | x | | |\n");
        assert_eq!(check_standing(GAPS_SAMPLE, &good), Vec::<String>::new());
        // a cited gap that closed (G9 is not open), and a score out of range
        let closed = standing("| Files | 6 | x | G1, G2, G9 | `a`, `b` |\n");
        let p = check_standing(GAPS_SAMPLE, &closed);
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(
            p.iter().any(|m| m.contains("G9")) && p.iter().any(|m| m.contains("0 to 5")),
            "{p:?}"
        );
        // a new open gap naming a listed crate that no row listing it cites
        let missing = standing("| Files | 4 | x | G1 | `a` |\n| Model | 4 | x | | `c` |\n");
        let p = check_standing(GAPS_SAMPLE, &missing);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(
            p.iter().all(|m| m.contains("G3") && m.contains("`Model`")),
            "{p:?}"
        );
        // ids are read as words only
        assert_eq!(gap_ids("G1, [G22](x), XG3, G"), ["G1", "G22"]);
    }

    #[test]
    fn a_stale_counter_is_rewritten() {
        let roadmap = "| Open gaps | <!-- OPEN-GAPS -->**9**: P0 0<!-- /OPEN-GAPS --> | measured |\n";
        let new = splice_inline(roadmap, ROADMAP, OPEN_GAPS, &open_gaps_text(GAPS_SAMPLE)).unwrap();
        assert_ne!(new, roadmap);
        assert!(
            new.contains("<!-- OPEN-GAPS -->**3**: P0 0, P1 1, P2 0, P3 2<!-- /OPEN-GAPS -->"),
            "{new}"
        );
        let again = splice_inline(&new, ROADMAP, OPEN_GAPS, &open_gaps_text(GAPS_SAMPLE)).unwrap();
        assert_eq!(again, new);
        assert!(splice_inline("no markers", ROADMAP, OPEN_GAPS, "x").is_err());
    }

    #[test]
    fn a_stale_ranking_count_fails() {
        let g = GAPS_SAMPLE.replace("the top 2", "the top 15");
        assert!(check_ranked(&g).iter().any(|p| p.contains("says 15")));
        let g = GAPS_SAMPLE.replace("the one \"yes\"", "the seven \"yes\"");
        assert!(
            check_ranked(&g)
                .iter()
                .any(|p| p.contains("7 \"yes\" rows, the table has 1"))
        );
    }

    #[test]
    fn a_gaps_change_needs_a_new_dated_log_line() {
        let base = "# Log\n- 2026-12-01: old\n";
        let new = "# Log\n- 2026-12-02: new\n- 2026-12-01: old\n";
        assert!(check_log(true, new, base, "2026-12-02").is_empty());
        assert!(check_log(false, base, base, "2026-12-02").is_empty());
        assert!(check_log(true, base, base, "2026-12-02")[0].contains("no new line"));
        let p = check_log(
            true,
            "# Log\n- 2026-11-30: late\n- 2026-12-01: old\n",
            base,
            "2026-12-02",
        );
        assert!(p[0].contains("before 2026-12-02"), "{p:?}");
        assert!(check_log(true, "# Log\n- today: x\n", base, "2026-12-02")[0].contains("YYYY"));
    }
}
