//! Reads the notation of [`crate::cli_spec`], checks a command line against it before the
//! subcommand runs (unknown, repeated, contradictory options, a missing value, with the closest
//! name when one was typed almost right) and prints the help.
//! Role: validate command parameter (cli)
//!
//! What a value means and how many files a subcommand takes stay the subcommand's to check. A
//! single dash is never judged here: `-1` is a DAX expression.

use bicraft_visuals::suggest;

use crate::cli_spec::{EXIT_CODES, SHARED, SUBS, Sub};
use crate::{Failure, usage};

/// Columns the help is wrapped at.
const WIDTH: usize = 100;

/// An option of a subcommand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Opt {
    /// `--out` first, then its other names (`-o`).
    pub names: Vec<&'static str>,
    /// What the help calls its value; `None`: it takes none.
    pub value: Option<&'static str>,
    pub many: bool,
    /// The groups of alternatives it is in, with its place in each: two options of one group
    /// at different places exclude each other.
    alts: Vec<(usize, usize)>,
    /// Shown by the help.
    pub shown: bool,
}

impl Opt {
    pub(crate) fn name(&self) -> &'static str {
        self.names.first().copied().unwrap_or_default()
    }

    /// The values it takes when the help lists them all (`html|egui`), for completion.
    pub(crate) fn choices(&self) -> Vec<&'static str> {
        self.value.map(choices).unwrap_or_default()
    }

    fn excludes(&self, other: &Opt) -> bool {
        self.alts
            .iter()
            .any(|(g, at)| other.alts.iter().any(|(h, there)| g == h && at != there))
    }
}

/// The words of `a|b|c` when each is a literal: lower-case letters, digits and dashes.
pub(crate) fn choices(value: &'static str) -> Vec<&'static str> {
    let literal = |w: &&str| {
        w.starts_with(|c: char| c.is_ascii_lowercase())
            && w.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    };
    let words: Vec<&str> = value.split('|').collect();
    if words.len() > 1 && words.iter().all(literal) {
        words
    } else {
        Vec::new()
    }
}

/// The words of the notation: `[`, `(`, `|`, `]`, `)`, `]...`, `)...` and everything else. A
/// bracket inside a word (`TABLE[COLUMN]`) belongs to it.
fn tokens(form: &'static str) -> Vec<&'static str> {
    let mut out = Vec::new();
    let mut rest = form.trim_start();
    while let Some(c) = rest.chars().next() {
        let len = match c {
            '[' | '(' => 1,
            ']' | ')' if rest.get(1..).is_some_and(|r| r.starts_with("...")) => 4,
            ']' | ')' => 1,
            _ => {
                let mut depth = 0usize;
                rest.char_indices()
                    .find(|&(_, c)| {
                        match c {
                            '[' | '(' => depth = depth.saturating_add(1),
                            ']' | ')' if depth == 0 => return true,
                            ']' | ')' => depth = depth.saturating_sub(1),
                            _ => {}
                        }
                        c == ' '
                    })
                    .map_or(rest.len(), |(i, _)| i)
            }
        };
        let (word, tail) = rest.split_at_checked(len).unwrap_or((rest, ""));
        out.push(word);
        rest = tail.trim_start();
    }
    out
}

/// A group being read: its number, the alternative reached, the options found in it.
type Open = (usize, usize, Vec<Opt>);

/// The options of one form, `groups` counting the groups of the forms before it.
fn read_form(form: &'static str, shown: bool, groups: &mut usize) -> Vec<Opt> {
    let mut open: Vec<Open> = vec![(0, 0, Vec::new())];
    let mut it = tokens(form).into_iter().peekable();
    while let Some(w) = it.next() {
        match w {
            "[" | "(" => {
                *groups = groups.saturating_add(1);
                open.push((*groups, 0, Vec::new()));
            }
            "|" => {
                if let Some(g) = open.last_mut() {
                    g.1 = g.1.saturating_add(1);
                }
            }
            "]" | ")" | "]..." | ")..." => {
                let Some((_, _, mut found)) = open.pop() else {
                    continue;
                };
                for o in &mut found {
                    o.many |= w.len() > 1;
                }
                if let Some(parent) = open.last_mut() {
                    parent.2.append(&mut found);
                }
            }
            w if w.starts_with('-') => {
                let word = w.trim_end_matches('!');
                let takes_value = word.len() == w.len()
                    && it
                        .peek()
                        .is_some_and(|n| !n.starts_with(['[', '(', '|', ']', ')', '-']));
                let value = if takes_value { it.next() } else { None };
                let alts: Vec<(usize, usize)> = open.iter().map(|(g, at, _)| (*g, *at)).collect();
                let (long, short): (Vec<&str>, Vec<&str>) =
                    word.split('|').partition(|n| n.starts_with("--"));
                *groups = groups.saturating_add(1);
                for (i, name) in long.iter().enumerate() {
                    let mut alts = alts.clone();
                    if long.len() > 1 {
                        alts.push((*groups, i));
                    }
                    let names = std::iter::once(*name).chain(short.iter().copied()).collect();
                    let o = Opt {
                        names,
                        value,
                        many: false,
                        alts,
                        shown,
                    };
                    if let Some(g) = open.last_mut() {
                        g.2.push(o);
                    }
                }
            }
            _ => {}
        }
    }
    open.into_iter().flat_map(|(_, _, found)| found).collect()
}

/// Every option `sub` takes.
pub(crate) fn options(sub: &Sub) -> Vec<Opt> {
    let mut groups = 0;
    let mut out: Vec<Opt> = Vec::new();
    let forms = sub.forms.iter().map(|f| (*f, true));
    for (form, shown) in forms.chain(std::iter::once((sub.hidden, false))) {
        for o in read_form(form, shown, &mut groups) {
            match out.iter_mut().find(|p| p.name() == o.name()) {
                // in two forms: what one excludes, the other may allow
                Some(p) => {
                    p.many |= o.many;
                    p.alts.clear();
                }
                None => out.push(o),
            }
        }
    }
    out
}

/// The subcommands `words` names: itself and its actions (`serve`, `serve token create`…).
fn family(words: &str) -> Vec<&'static Sub> {
    let under = |s: &&Sub| {
        s.name
            .strip_prefix(words)
            .is_some_and(|r| r.is_empty() || r.starts_with(' '))
    };
    SUBS.iter().filter(under).collect()
}

/// `; did you mean …?`, or nothing.
pub(crate) fn did_you_mean<'a>(word: &str, among: impl IntoIterator<Item = &'a str>) -> String {
    suggest(word, among)
        .map(|s| format!("; did you mean `{s}`?"))
        .unwrap_or_default()
}

/// The most words at the start of `args` that begin a subcommand: `serve token` before any of its
/// actions, `inspect`.
pub(crate) fn reached(args: &[String]) -> Option<String> {
    (1..=args.len().min(3))
        .rev()
        .filter_map(|n| args.get(..n).map(|w| w.join(" ")))
        .find(|w| !family(w).is_empty())
}

/// What a command line asks before its subcommand runs.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Asked {
    Run,
    /// The help of this subcommand (or family).
    Help(String),
}

/// Checks `args` (without the program's name).
pub(crate) fn check(args: &[String]) -> Result<Asked, Failure> {
    let Some(first) = args.first() else {
        return Ok(Asked::Run);
    };
    let is_help = |a: &String| a == "--help" || a == "-h";
    let Some(words) = reached(args) else {
        return Ok(if is_help(first) {
            Asked::Help(String::new())
        } else {
            Asked::Run
        });
    };
    let rest = args.get(words.split(' ').count()..).unwrap_or_default();
    if words == "help" {
        return Ok(Asked::Run);
    }
    if rest.first().is_some_and(is_help) {
        // `sources --help` tells of `sources rebase` too
        return Ok(Asked::Help(words));
    }
    if let Some(sub) = SUBS.iter().find(|s| s.name == words) {
        let help = !sub.raw && check_options(sub, rest)?;
        return Ok(if help { Asked::Help(words) } else { Asked::Run });
    }
    let actions: Vec<&str> = family(&words)
        .iter()
        .filter_map(|s| s.name.get(words.len()..)?.trim_start().split(' ').next())
        .collect();
    Err(usage(match rest.first() {
        Some(a) => format!(
            "{words}: unknown action `{a}`{} ({})",
            did_you_mean(a, actions.iter().copied()),
            actions.join(", ")
        ),
        None => format!("{words} needs an action: {}", actions.join(", ")),
    }))
}

/// The error of an argument no subcommand is named by.
pub(crate) fn unknown_subcommand(word: &str) -> Failure {
    if bicraft_engine::find_command(word).is_some() {
        return usage(format!(
            "`{word}` is an engine command: bicraft-cli run --open PATH --cmd '{word}={{…}}'; its parameters: \
             bicraft-cli describe {word}"
        ));
    }
    let names = SUBS.iter().filter_map(|s| s.name.split(' ').next());
    usage(format!(
        "unknown subcommand `{word}`{} `bicraft-cli help` lists them",
        match did_you_mean(word, names) {
            s if s.is_empty() => ";".to_string(),
            s => s,
        }
    ))
}

/// Checks the options of `sub` in `args`; whether one asks for the help.
fn check_options(sub: &Sub, args: &[String]) -> Result<bool, Failure> {
    let opts = options(sub);
    let named = |a: &str| opts.iter().find(|o| o.names.contains(&a));
    let fail = |text: String| Err(usage(format!("{}: {text}", sub.name)));
    // what was given: the option and its value
    let mut given: Vec<(&Opt, Option<&str>)> = Vec::new();
    let mut it = args.iter().map(String::as_str);
    while let Some(a) = it.next() {
        if a == "--" {
            break;
        }
        if a == "--help" {
            return Ok(true);
        }
        let Some(o) = named(a) else {
            if !a.starts_with("--") {
                continue;
            }
            // the text after `=` may be a secret: never repeated
            let (name, joined) = a.split_once('=').map_or((a, false), |(n, _)| (n, true));
            return match named(name) {
                Some(o) if joined && o.value.is_some() => {
                    fail(format!("write `{name} VALUE`, with a space, not `{name}=VALUE`"))
                }
                Some(_) => fail(format!("{name} takes no value")),
                None => {
                    let shown = opts.iter().filter(|o| o.shown).map(Opt::name);
                    fail(format!("unknown option `{name}`{}", did_you_mean(name, shown)))
                }
            };
        };
        let value = match o.value {
            None => None,
            Some(what) => match it.next() {
                None => return fail(format!("{a} needs a value: {a} {what}")),
                Some(v) if v.starts_with("--") && named(v).is_some() => {
                    return fail(format!(
                        "{a} needs a value ({a} {what}), but the option {v} follows it"
                    ));
                }
                v => v,
            },
        };
        for (other, before) in &given {
            if other.name() == o.name() && !o.many && !sub.last_wins && *before != value {
                return fail(format!("{a} is given twice, with different values; give it once"));
            }
            if o.excludes(other) {
                return fail(format!(
                    "{} and {} exclude each other; give one",
                    other.name(),
                    o.name()
                ));
            }
        }
        given.push((o, value));
    }
    Ok(false)
}

/// `text` wrapped at [`WIDTH`], each line after the first (and the first too, with `all`)
/// indented; a piece in brackets stays on one line when it can.
fn wrap(first: &str, pieces: &[String], indent: usize) -> String {
    let mut out = String::from(first);
    let mut at = first.chars().count();
    let mut fresh = first.trim().is_empty();
    for p in pieces.iter().filter(|p| !p.is_empty()) {
        let len = p.chars().count();
        if !fresh && at.saturating_add(len).saturating_add(1) > WIDTH {
            out.push('\n');
            out.push_str(&" ".repeat(indent));
            at = indent;
            fresh = true;
        }
        if !fresh {
            out.push(' ');
            at = at.saturating_add(1);
        }
        out.push_str(p);
        at = at.saturating_add(len);
        fresh = false;
    }
    out
}

/// A form cut where a line may end: at the spaces outside brackets.
fn pieces(form: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut depth = 0usize;
    for c in form.chars().filter(|c| *c != '!') {
        match c {
            '[' | '(' => depth = depth.saturating_add(1),
            ']' | ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if c == ' ' && depth == 0 {
            out.push(String::new());
        } else if let Some(last) = out.last_mut() {
            last.push(c);
        }
    }
    out
}

/// The help of one subcommand: its forms, its note, its example.
fn describe(sub: &Sub, out: &mut String) {
    for form in sub.forms {
        let first = format!("  bicraft-cli {}", sub.name);
        out.push_str(&wrap(&first, &pieces(form), 6));
        out.push('\n');
    }
    let words: Vec<String> = sub.note.split(' ').map(str::to_string).collect();
    out.push_str(&wrap("      ", &words, 6));
    out.push_str(&format!("\n      Example: {}\n", sub.example));
}

/// The help: of `words` (a subcommand or the start of several), or of everything.
pub(crate) fn help(words: &str) -> String {
    let subs = if words.is_empty() {
        SUBS.iter().collect()
    } else {
        family(words)
    };
    let mut out = String::new();
    if words == "setup" || words.starts_with("setup ") {
        out.push_str(crate::setup::USAGE);
        for s in subs {
            out.push_str(&format!("\nExample: {}", s.example));
        }
        return out;
    }
    out.push_str("usage: bicraft-cli SUBCOMMAND [ARGUMENTS]\n\n");
    for s in subs {
        describe(s, &mut out);
    }
    if words.is_empty() {
        out.push_str(&format!("\n{SHARED}\n"));
    }
    out.push_str(&format!("\n{EXIT_CODES}"));
    out
}

/// `bicraft-cli help [SUBCOMMAND]`.
pub(crate) fn help_command(args: &[String]) -> Result<String, Failure> {
    let words = args.join(" ");
    if words.is_empty() || !family(&words).is_empty() {
        return Ok(help(&words));
    }
    Err(unknown_subcommand(
        args.first().map(String::as_str).unwrap_or_default(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(line: &str) -> Result<Asked, String> {
        let args: Vec<String> = line.split(' ').map(str::to_string).collect();
        check(&args).map_err(|(_, m)| m)
    }

    /// Every option the parsers match is in the table, else the check would refuse it before the
    /// parser sees it.
    #[test]
    fn the_table_has_every_option_the_parsers_match() {
        let mut known: Vec<&str> = SUBS.iter().flat_map(options).flat_map(|o| o.names).collect();
        known.extend(["--help", "-h", "--version", "-V", "--"]);
        let sources = [
            include_str!("main.rs"),
            include_str!("diff_cmd.rs"),
            include_str!("merge_cmd.rs"),
            include_str!("import_cmd.rs"),
            include_str!("env_cmd.rs"),
            include_str!("test_cmd.rs"),
            include_str!("refresh_cmd.rs"),
            include_str!("render_cmd.rs"),
            include_str!("serve_cmd.rs"),
            include_str!("controller_cmd.rs"),
            include_str!("ui_cmd.rs"),
            include_str!("view_cmd.rs"),
            include_str!("setup/mod.rs"),
        ];
        let mut seen = 0;
        for line in sources
            .iter()
            .flat_map(|s| s.split("#[cfg(test)]\nmod tests").next())
            .flat_map(str::lines)
        {
            // a match arm (`"--x" | "-y" => …`, `("new", "--x") => …`) or a row of a table of flags
            let line = line.trim();
            let head = line.split("=>").next().unwrap_or_default();
            let arm = (line.contains("=>") && line.starts_with(['"', '('])) || line.starts_with("(\"--");
            for word in head
                .split('"')
                .skip(1)
                .step_by(2)
                .filter(|w| arm && w.starts_with('-') && w.len() > 1)
            {
                seen += 1;
                assert!(known.contains(&word), "`{word}` is not in cli_spec.rs: {line}");
            }
        }
        assert!(seen > 150, "the scan found the match arms: {seen}");
    }

    #[test]
    fn names_what_is_wrong() {
        for (line, words) in [
            ("convert a b --overwite", &["--overwite", "`--overwrite`"][..]),
            ("convert a b --format=bim", &["--format VALUE"]),
            ("convert a b --strict=yes", &["--strict takes no value"]),
            ("convert a b --format", &["--format needs a value"]),
            (
                "convert a b --format --strict",
                &["--format needs a value", "--strict"],
            ),
            ("convert a b --format bim --format pbix", &["--format", "twice"]),
            ("diff a b --json --markdown", &["--json", "--markdown", "exclude"]),
            (
                "unused a --remove --dry-run --save",
                &["--dry-run", "--save", "exclude"],
            ),
            (
                "serve --root d --no-viewer --ui egui",
                &["--no-viewer", "--ui", "exclude"],
            ),
            ("visual biuld d", &["`biuld`", "`build`"]),
            ("serve token creat", &["`creat`", "`create`"]),
            ("env", &["apply, check"]),
        ] {
            let e = asked(line).unwrap_err();
            assert!(words.iter().all(|w| e.contains(w)), "{line}: {e}");
        }
    }

    /// The text after `=` of an option that takes none this way may be a secret.
    #[test]
    fn never_repeats_a_joined_value() {
        for line in [
            "refresh a --token=hunter2",
            "refresh a --pasword=hunter2",
            "convert a --format=hunter2",
        ] {
            assert!(!asked(line).unwrap_err().contains("hunter2"), "{line}");
        }
    }

    #[test]
    fn lets_what_worked_through() {
        for line in [
            "convert a b --strict --strict --format bim --format bim",
            "serve --root a --root b --max-views 4 --max-views 8",
            "diff --git --json HEAD a",
            "diff --git HEAD~1 HEAD a --model-only",
            "validate-dax -1",
            "validate-dax -- --1",
            "merge-driver --a -h --b --c",
            "refresh a --token",
            "run --cmd-file a --cmd-file b --cmd x --file c",
            "setup doctor --config-root d --json",
            "sources PATH",
            "render a -o b",
        ] {
            assert_eq!(asked(line), Ok(Asked::Run), "{line}");
        }
        assert_eq!(asked("convert a --help"), Ok(Asked::Help("convert".into())));
        assert_eq!(asked("serve token --help"), Ok(Asked::Help("serve token".into())));
    }

    #[test]
    fn help_lines_stay_narrow() {
        for l in help("").lines().filter(|l| !l.contains("Example:")) {
            // one bracketed piece may be longer than a line
            assert!(l.chars().count() <= WIDTH + 20, "{l}");
        }
        assert!(
            !help("diff").contains('!'),
            "the marks of the check are not printed"
        );
    }
}
