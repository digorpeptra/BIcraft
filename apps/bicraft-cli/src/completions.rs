//! `bicraft-cli completions bash|zsh|fish|powershell`: a completion script for the shell, written
//! from the table of subcommands ([`crate::cli_spec`]).
//! Role: complete command text (cli)
//!
//! Every script holds the same lines, one per subcommand or action, and a small function of the
//! shell that reads them: the words typed choose the line, and the line gives the actions, the
//! options and each option's values. Anywhere else the shell completes file names.

use crate::cli_args::{choices, did_you_mean, options};
use crate::cli_spec::{SUBS, Sub};
use crate::{Failure, OK, usage};

const SHELLS: [&str; 4] = ["bash", "zsh", "fish", "powershell"];

pub(crate) fn completions(args: &[String]) -> Result<u8, Failure> {
    let [shell] = args else {
        return Err(usage(format!(
            "completions needs one shell: {}",
            SHELLS.join(", ")
        )));
    };
    let script = match shell.as_str() {
        "bash" => BASH,
        "zsh" => ZSH,
        "fish" => FISH,
        "powershell" | "pwsh" => POWERSHELL,
        other => {
            return Err(usage(format!(
                "completions: unknown shell `{other}`{} ({})",
                did_you_mean(other, SHELLS),
                SHELLS.join(", ")
            )));
        }
    };
    outln!("{}", script.replace("@TABLE@", table().trim_end()));
    Ok(OK)
}

/// The words that may follow each place, one place a line: `PLACE:WORDS`. A place is a
/// subcommand (`serve token`), or one and its option (`view --ui`, whose words are its values; an
/// option of any value has no words, so file names are completed).
fn table() -> String {
    let mut places: Vec<(String, Vec<String>)> = vec![(String::new(), Vec::new())];
    let mut add = |place: &str, words: Vec<String>| match places.iter_mut().find(|(p, _)| p == place) {
        Some((_, w)) => {
            for x in words {
                if !w.contains(&x) {
                    w.push(x);
                }
            }
        }
        None => places.push((place.to_string(), words)),
    };
    for s in SUBS {
        let mut before = String::new();
        for word in s.name.split(' ') {
            add(&before, vec![word.to_string()]);
            if !before.is_empty() {
                before.push(' ');
            }
            before.push_str(word);
        }
        add(s.name, words_of(s));
        for o in options(s).iter().filter(|o| o.shown && o.value.is_some()) {
            let values: Vec<String> = match (s.name, o.name()) {
                ("run", "--cmd") => command_ids(),
                _ => o.choices().iter().map(|c| c.to_string()).collect(),
            };
            for name in &o.names {
                add(&format!("{} {name}", s.name), values.clone());
            }
        }
    }
    places
        .iter()
        .map(|(p, w)| format!("{p}:{}\n", w.join(" ")))
        .collect()
}

/// The options of a subcommand, and its first argument when the help lists what it may be.
fn words_of(s: &Sub) -> Vec<String> {
    let mut words = match s.name {
        "describe" => command_ids(),
        "completions" => s
            .forms
            .iter()
            .flat_map(|f| choices(f))
            .map(str::to_string)
            .collect(),
        "help" => SUBS
            .iter()
            .filter_map(|s| s.name.split(' ').next())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    };
    words.dedup();
    if !s.raw {
        words.extend(
            options(s)
                .iter()
                .filter(|o| o.shown)
                .map(|o| o.name().to_string()),
        );
        words.push("--help".into());
    }
    words
}

/// The engine's command ids.
fn command_ids() -> Vec<String> {
    bicraft_engine::list_commands(None)
        .iter()
        .map(|c| c.id.to_string())
        .collect()
}

const BASH: &str = r#"# bash completion for bicraft-cli: source <(bicraft-cli completions bash)
_bicraft_cli_table='
@TABLE@
'
# the words of place $1; fails when the place is not in the table
_bicraft_cli_words() {
    local line
    while IFS= read -r line; do
        if [[ ${line%%:*} == "$1" && $line == *:* ]]; then
            printf '%s' "${line#*:}"
            return 0
        fi
    done <<< "$_bicraft_cli_table"
    return 1
}
_bicraft_cli() {
    local cur=${COMP_WORDS[COMP_CWORD]} prev=${COMP_WORDS[COMP_CWORD-1]}
    local place='' next words i
    for ((i = 1; i < COMP_CWORD; i++)); do
        next=${place:+$place }${COMP_WORDS[i]}
        [[ ${COMP_WORDS[i]} != -* ]] && _bicraft_cli_words "$next" > /dev/null || break
        place=$next
    done
    COMPREPLY=()
    if [[ $COMP_CWORD -gt 1 && $prev == -* ]] && words=$(_bicraft_cli_words "$place $prev"); then
        [[ -n $words ]] || { COMPREPLY=($(compgen -f -- "$cur")); return; }
    else
        words=$(_bicraft_cli_words "$place")
    fi
    COMPREPLY=($(compgen -W "$words" -- "$cur"))
    [[ -n $place && $cur != -* ]] && COMPREPLY+=($(compgen -f -- "$cur"))
}
complete -o filenames -o bashdefault -F _bicraft_cli bicraft-cli"#;

const ZSH: &str = r#"#compdef bicraft-cli
# zsh completion for bicraft-cli: source <(bicraft-cli completions zsh), after compinit
_bicraft_cli() {
    local table='
@TABLE@
'
    local -A places
    local line place='' next prev=${words[CURRENT-1]}
    local -i i
    for line in ${(f)table}; do
        places[p${line%%:*}]=${line#*:}
    done
    for ((i = 2; i < CURRENT; i++)); do
        next=${place:+$place }${words[i]}
        [[ ${words[i]} != -* ]] && (( ${+places[p$next]} )) || break
        place=$next
    done
    if [[ $prev == -* ]] && (( ${+places[p$place $prev]} )); then
        [[ -n ${places[p$place $prev]} ]] || { _files; return; }
        compadd -- ${=places[p$place $prev]}
        return
    fi
    compadd -- ${=places[p$place]}
    [[ -n $place && $PREFIX != -* ]] && _files
}
if [[ $funcstack[1] == _bicraft_cli ]]; then
    _bicraft_cli "$@"
else
    compdef _bicraft_cli bicraft-cli
fi"#;

const FISH: &str = r#"# fish completion for bicraft-cli: bicraft-cli completions fish | source
set -g __bicraft_cli_table '
@TABLE@
'
# the words of place $argv[1], one a line; fails when the place is not in the table
function __bicraft_cli_words
    for line in (string split \n -- $__bicraft_cli_table)
        set -l parts (string split -m 1 : -- $line)
        if test (count $parts) -eq 2; and test "$parts[1]" = "$argv[1]"
            string split -n ' ' -- $parts[2]
            return 0
        end
    end
    return 1
end
function __bicraft_cli_complete
    set -l typed (commandline -opc)
    set -l cur (commandline -ct)
    set -l place ''
    for word in $typed[2..-1]
        set -l next (string trim -- "$place $word")
        string match -q -- '-*' $word; and break
        __bicraft_cli_words $next >/dev/null; or break
        set place $next
    end
    if test (count $typed) -gt 1; and string match -q -- '-*' $typed[-1]
        if set -l values (__bicraft_cli_words "$place $typed[-1]")
            if test -n "$values"
                printf '%s\n' $values
            else
                __fish_complete_path $cur
            end
            return
        end
    end
    __bicraft_cli_words $place
    if test -n "$place"; and not string match -q -- '-*' $cur
        __fish_complete_path $cur
    end
end
complete -c bicraft-cli -f -a '(__bicraft_cli_complete)'"#;

const POWERSHELL: &str = r#"# PowerShell completion for bicraft-cli:
# bicraft-cli completions powershell | Out-String | Invoke-Expression
Register-ArgumentCompleter -Native -CommandName 'bicraft-cli', 'bicraft-cli.exe' -ScriptBlock {
    param($wordToComplete, $commandAst, $cursorPosition)
    $places = @{}
    foreach ($line in (@'
@TABLE@
'@ -split "`r?`n")) {
        $name, $words = $line -split ':', 2
        $places[$name] = @($words -split ' ' | Where-Object { $_ })
    }
    $typed = @($commandAst.CommandElements | Select-Object -Skip 1 |
        Where-Object { $_.Extent.EndOffset -lt $cursorPosition } | ForEach-Object { $_.ToString() })
    $place = ''
    foreach ($word in $typed) {
        $next = "$place $word".Trim()
        if ($word.StartsWith('-') -or -not $places.ContainsKey($next)) { break }
        $place = $next
    }
    $found = $places[$place]
    $files = $place -and -not $wordToComplete.StartsWith('-')
    if ($typed.Count -gt 0 -and $places.ContainsKey("$place $($typed[-1])")) {
        $found = $places["$place $($typed[-1])"]
        $files = $false
    }
    # no result: PowerShell completes file names
    $found | Where-Object { $_ -like "$wordToComplete*" } | ForEach-Object {
        [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_)
    }
    if ($files) { [System.Management.Automation.CompletionCompleters]::CompleteFilename($wordToComplete) }
}"#;
