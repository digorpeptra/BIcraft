use super::extract::{Item, What, items};
use super::*;

const DOC: &str = r#"# Guide

Run `bicraft-cli test --format
json`, or `measure.add {table, name, force?: bool}`, not `{"a": 1}`.

| Command | Params |
|---|---|
| `page.add` | `{display_name, kind?: a \| b}`: a page |

```sh
bicraft-cli run --open Sales.pbip \
  --cmd 'measure.add={"table": "Sales",
    "name": "M"}' > out.json   # a comment
echo bicraft-cli is not run
```

```sh needs-server
BICRAFT_TOKEN=x bicraft-cli serve --root /srv
```

```text
$ bicraft-cli unused Sales.pbip
{"unused": []}
```

```json
{"command": "page.add", "params": {"display_name": "P"}}
```

<!-- output of: bicraft-cli diff a b --json -->
```json
{"identical": true}
```
"#;

fn at<'a>(items: &'a [Item], start: &str) -> &'a Item {
    let line = DOC.lines().position(|l| l.contains(start)).map(|l| l + 1);
    items
        .iter()
        .find(|i| Some(i.line) == line)
        .unwrap_or_else(|| panic!("nothing found at `{start}`: {items:?}"))
}

#[test]
fn a_document_gives_its_commands_calls_and_outputs() {
    let all = items(DOC);
    assert_eq!(all.len(), 8, "{all:?}");
    let call = |id: &str, params: &[(&str, Option<&str>)]| What::Call {
        id: id.into(),
        params: params
            .iter()
            .map(|(k, v)| ((*k).into(), v.map(Into::into)))
            .collect(),
    };
    // a span over two lines, and two on one line: found by what they are
    assert!(
        all.iter()
            .any(|i| i.what == What::CliMention("bicraft-cli test --format json".into()))
    );
    assert_eq!(
        at(&all, "json`, or").what,
        call(
            "measure.add",
            &[("table", None), ("name", None), ("force", Some("bool"))]
        )
    );
    assert_eq!(
        at(&all, "| `page.add`").what,
        call("page.add", &[("display_name", None), ("kind", Some("a"))])
    );
    let What::Cli { text, output: None } = &at(&all, "--open Sales.pbip").what else {
        panic!("{all:?}")
    };
    let line = shell::parse(text).unwrap();
    assert_eq!(line.stdout.as_deref(), Some("out.json"));
    let last = &line.words.last().unwrap().text;
    let params: Value = serde_json::from_str(last.split_once('=').unwrap().1).unwrap();
    assert_eq!(params["name"], "M");
    assert_eq!(at(&all, "BICRAFT_TOKEN").needs.as_deref(), Some("server"));
    for (start, cmd) in [("$ bicraft", "unused"), ("{\"identical\"", "diff")] {
        let What::Cli {
            text,
            output: Some(o),
        } = &at(&all, start).what
        else {
            panic!("{all:?}")
        };
        assert!(text.contains(cmd) && o.contains('{'), "{text}: {o}");
    }
    assert!(matches!(at(&all, "{\"command\"").what, What::Steps(_)));
}

#[test]
fn a_server_is_started_on_ports_of_its_own_and_asked_what_the_page_asks() {
    let args = |l: &str| server::arguments(&shell::parse(l).unwrap().words);
    let free = args("bicraft-cli serve --root reports --listen 0.0.0.0:7878").unwrap();
    assert_eq!(free, ["serve", "--root", "reports", "--listen", "127.0.0.1:0"]);
    // without an address it would take the one people use
    assert!(
        args("bicraft-cli serve --root reports")
            .unwrap()
            .contains(&"127.0.0.1:0".to_owned())
    );
    assert!(args("bicraft-cli serve --root /srv").is_err());
    let page = "```sh needs-server\ncurl http://127.0.0.1:7878/readyz    # ok\ncurl -X POST \\\n  http://127.0.0.1:7878/login\n\
                # {\"url\": \"…\"}\ncurl https://bi.example.com/x   # the files\n```";
    let asked: Vec<(bool, Option<String>)> = items(page)
        .into_iter()
        .filter_map(|i| match i.what {
            What::Curl { text, answer } => Some((server::is_here(&text), answer)),
            _ => None,
        })
        .collect();
    let url = Some("{\"url\": \"…\"}".to_owned());
    assert_eq!(asked, [(true, Some("ok".into())), (true, url), (false, None)]);
}

#[test]
fn a_form_is_told_from_a_call() {
    let form = |l: &str| synopsis(&shell::parse(l).unwrap().words);
    for l in [
        "bicraft-cli test [PATH]",
        "bicraft-cli diff --git REV1 Sales.pbip",
        "bicraft-cli view <file>",
        "bicraft-cli serve ... --listen 1",
    ] {
        assert!(form(l), "{l}");
    }
    for l in [
        "bicraft-cli diff --git main HEAD Sales.pbip",
        "bicraft-cli dax-query Sales.pbix \"EVALUATE {[Total]}\"",
        "bicraft-cli run --cmd 'a.b={\"c\": [1]}'",
    ] {
        assert!(!form(l), "{l}");
    }
}

#[test]
fn an_output_that_lost_a_member_or_a_line_is_seen() {
    let real = r#"{"counts": {"tables": 3}, "path": "x: \"y\""}"#;
    assert!(missing(r#"{"counts": {"tables": …, …}}"#, real).is_empty());
    assert_eq!(missing(r#"{"counts": {"columns": 2}}"#, real), ["\"columns\""]);
    assert_eq!(missing("added     page A\nsaved x", "added page B\n"), ["saved"]);
}

#[test]
fn the_options_of_the_help_go_to_their_command() {
    let help = "usage: bicraft-cli SUBCOMMAND\n\n  bicraft-cli run [--open PATH]\n      [--save]\n      NAME [--in F]\n      \
                As --file says.\n      Example: bicraft-cli run --all\n  bicraft-cli serve token create --name N\n\n  \
                --shared: told apart\n\nExit codes: --x";
    let got = help_options(help);
    let of = |i: usize| got[i].1.iter().map(String::as_str).collect::<Vec<_>>();
    assert_eq!(
        (got[0].0.join(" "), of(0)),
        ("run".into(), vec!["--in", "--open", "--save"])
    );
    assert_eq!(
        (got[1].0.join(" "), of(1)),
        ("serve token create".into(), vec!["--name"])
    );
}

#[test]
fn an_option_of_the_server_without_its_row_is_seen() {
    let help = "  bicraft-cli serve --root DIR [--queue N]\n  bicraft-cli serve token create --name N\n";
    let page = "Give --queue here.\n\n| `--root DIR` | needed |\n";
    assert_eq!(missing_settings(help, page), ["--queue"]);
}

#[test]
fn a_button_the_interface_does_not_have_is_seen() {
    let phrases = ["Home", "Get data", "Browse"].map(str::to_owned).into();
    let page =
        "Click **Home › Get\ndata**, then **Browse…**.\n\n```sh\nx **Not read**\n```\n\n**Home › Fetch**";
    assert_eq!(guide::unknown(page, &phrases), [(8, "Fetch".to_owned())]);
}
