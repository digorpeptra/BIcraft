//! The completion scripts, asked by the shells that are installed. bash and zsh are always there
//! where it matters (Linux, macOS); a shell that is missing is said and skipped.

use std::path::Path;
use std::process::Command;

use super::{TempDir, run};

/// A line typed up to the cursor, words that must be offered, words that must not.
const TYPED: &[(&str, &[&str], &[&str])] = &[
    ("bicraft-cli conv", &["convert"], &["diff"]),
    (
        "bicraft-cli convert a b --o",
        &["--overwrite"],
        &["--strict", "--open"],
    ),
    (
        "bicraft-cli convert a b --format pbi",
        &["pbix", "pbip-tmdl"],
        &["bim", "--format"],
    ),
    (
        "bicraft-cli serve token e",
        &["embed", "embed-secret"],
        &["create"],
    ),
    (
        "bicraft-cli serve --tls-client-ocsp ",
        &["prefer", "require"],
        &["--root"],
    ),
    (
        "bicraft-cli describe measure.ad",
        &["measure.add"],
        &["file.open"],
    ),
    ("bicraft-cli completions ", &["zsh", "powershell"], &["convert"]),
    ("bicraft-cli inspect mod", &["model.bim"], &["other.bim"]),
    // a file may also be asked for before its first letter
    ("bicraft-cli inspect ", &["model.bim", "--help"], &["convert"]),
    (
        "bicraft-cli convert --data-root mod",
        &["model.bim"],
        &["--strict"],
    ),
];

fn check(shell: &str, ask: impl Fn(&Path, &str) -> Command) {
    if Command::new(shell).arg("--version").output().is_err() {
        eprintln!("{shell} is not installed: its completions are not checked");
        return;
    }
    let dir = TempDir::new("cli-completions");
    let r = run(&dir, &["completions", shell]);
    assert_eq!(r.code, 0, "{}", r.err);
    std::fs::write(dir.join("script"), &r.out).unwrap();
    for f in ["model.bim", "other.bim"] {
        std::fs::write(dir.join(f), "").unwrap();
    }
    for (line, offered, not) in TYPED {
        let o = ask(&dir, line).current_dir(&dir).output().unwrap();
        let text = String::from_utf8_lossy(&o.stdout).into_owned();
        // fish may add a description after a tab
        let got: Vec<&str> = text
            .lines()
            .filter_map(|l| l.split('\t').next())
            .map(str::trim)
            // PowerShell writes where a file is
            .map(|w| w.strip_prefix("./").or(w.strip_prefix(".\\")).unwrap_or(w))
            .collect();
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(
            offered.iter().all(|w| got.contains(w)),
            "{shell}: `{line}`: {got:?} {err}"
        );
        assert!(!not.iter().any(|w| got.contains(w)), "{shell}: `{line}`: {got:?}");
    }
}

#[cfg(unix)]
#[test]
fn bash() {
    check("bash", |_, line| {
        let mut c = Command::new("bash");
        // `read -a` cuts the line as the shell would; a trailing space starts an empty word
        c.args([
            "--norc",
            "-c",
            "source ./script; read -ra COMP_WORDS <<< \"$1\"; [[ $1 == *' ' ]] && COMP_WORDS+=(''); \
             COMP_CWORD=$((${#COMP_WORDS[@]} - 1)); _bicraft_cli; printf '%s\\n' \"${COMPREPLY[@]}\"",
            "bash",
            line,
        ]);
        c
    });
}

#[cfg(unix)]
#[test]
fn zsh() {
    check("zsh", |_, line| {
        let mut c = Command::new("zsh");
        // the completion system needs a terminal: its two answers are stood in for here
        c.args([
            "-f",
            "-c",
            "compdef() { :; }; compadd() { shift; print -l -- ${(M)@:#${PREFIX}*}; }; \
             _files() { print -l -- ${PREFIX}*(N); }; source ./script; \
             words=(${=1}); [[ $1 == *' ' ]] && words+=(''); CURRENT=$#words; PREFIX=${words[CURRENT]}; \
             _bicraft_cli",
            "zsh",
            line,
        ]);
        c
    });
}

#[test]
fn fish() {
    check("fish", |_, line| {
        let mut c = Command::new("fish");
        c.args([
            "--no-config",
            "-c",
            "source ./script; complete -C \"$argv[1]\"",
            line,
        ]);
        c
    });
}

/// PowerShell 7, on any system: its own completion is asked, as the Tab key does.
#[test]
fn powershell() {
    check("pwsh", |_, line| {
        let mut c = Command::new("pwsh");
        c.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &format!(
                "Get-Content ./script -Raw | Invoke-Expression; $l = '{line}'; \
                 [System.Management.Automation.CommandCompletion]::CompleteInput($l, $l.Length, $null)\
                 .CompletionMatches | ForEach-Object CompletionText"
            ),
        ]);
        c
    });
}
