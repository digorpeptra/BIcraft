//! The synthetic files the documents' examples name (`Sales.pbip`, `old.pbix`, `model.bim`…),
//! built by `bicraft-cli` itself from a small shop model.
//!
//! Role: create project (cli)

use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};

use super::{Runner, copy, server};

/// The folder of the source files: what the examples give as `--data-root`.
const DATA: &str = "data";

/// The rows the `Sales` query reads.
fn sales() -> String {
    let mut csv = String::from("Date,ProductKey,Region,Qty,amt\n");
    for i in 0..48 {
        let (year, month, product) = (2025 + i / 24, 1 + i / 2 % 12, 1 + i % 4);
        let region = if i % 3 == 0 { "East" } else { "West" };
        csv += &format!(
            "{year}-{month:02}-01,{product},{region},{},{}\n",
            1 + i % 5,
            100 + i * 7
        );
    }
    csv
}

const SALES_M: &str = r#"let
    Source = Csv.Document(File.Contents("sales.csv"), [Delimiter = ",", Encoding = 65001]),
    Promoted = Table.PromoteHeaders(Source),
    Renamed = Table.RenameColumns(Promoted, {{"amt", "Amount"}}),
    Typed = Table.TransformColumnTypes(Renamed, {{"Date", type date}, {"ProductKey", Int64.Type}, {"Region", type text}, {"Qty", Int64.Type}, {"Amount", Int64.Type}}, "en-US")
in
    Typed"#;

/// The quality gate the examples of `bicraft-cli test` run.
const TESTS: &str = "version: 1\ndax:\n  - {name: Some sales, measure: Total, min: 1}\n";

/// The model and the report of every file.
fn steps() -> Value {
    let table = |name: &str, csv: String| json!({"command": "table.import", "params": {"name": name, "csv": csv, "culture": "en-US"}});
    let measure = |name: &str, dax: &str| json!({"command": "measure.add", "params": {"table": "Sales", "name": name, "expression": dax, "format_string": "#,0"}});
    let mut dates = String::from("Date,Year\n");
    for i in 0..24 {
        dates += &format!("{0}-{1:02}-01,{0}\n", 2025 + i / 12, 1 + i % 12);
    }
    let products = "ProductKey,Name,Category\n1,Chair,Home\n2,Lamp,Home\n3,Pen,Office\n4,Desk,Office\n";
    json!([
        {"command": "model.new", "params": {"name": "Sales"}},
        {"command": "table.import", "params": {"name": "Sales", "m": SALES_M, "data_root": DATA}},
        {"command": "column.add", "params": {"table": "Sales", "name": "Net", "expression": "Sales[Amount] - 20"}},
        table("Product", products.to_owned()),
        table("Date", dates),
        table("Region", "Name,Zone\nEast,1\nWest,2\n".to_owned()),
        {"command": "relationship.add", "params": {"from": "Sales[ProductKey]", "to": "Product[ProductKey]"}},
        {"command": "relationship.add", "params": {"from": "Sales[Date]", "to": "Date[Date]"}},
        {"command": "relationship.add", "params": {"from": "Sales[Region]", "to": "Region[Name]"}},
        {"command": "role.add", "params": {"name": "East"}},
        {"command": "role.set_filter", "params": {"role": "East", "table": "Region", "filter_expression": "Region[Name] = \"East\""}},
        measure("Total", "SUM(Sales[Amount])"),
        measure("Total Net", "SUM(Sales[Net])"),
        measure("Total Sales", "[Total]"),
        measure("Revenue", "[Total]"),
        measure("Cost", "[Total] * 0.6"),
        measure("Margin", "[Total] - [Cost]"),
        measure("Target", "[Total] * 1.1"),
        measure("Mean", "AVERAGE(Sales[Amount])"),
        {"command": "report.new", "params": {}},
        {"command": "page.add", "params": {"display_name": "Overview"}},
        {"command": "visual.add", "params": {"page": "Overview", "visual_type": "clusteredColumnChart",
            "x": 40, "y": 400, "width": 400, "height": 240,
            "fields": [{"role": "Category", "field": "Product[Category]"}, {"role": "Y", "field": "[Total Net]"}]}},
        {"command": "file.save_as", "params": {"path": "Sales.pbip"}},
    ])
}

/// What `HEAD` and the `new` files have changed: one of each kind of difference.
fn change() -> Value {
    let chart = |command: &str, more: Value| {
        let mut params = json!({"page": "Overview", "visual": {"$ref": "chart.pages.1.visuals.0.name"}});
        if let (Some(p), Value::Object(more)) = (params.as_object_mut(), more) {
            p.extend(more);
        }
        json!({"command": command, "params": params})
    };
    json!([
        {"command": "report.summary", "name": "chart"},
        {"command": "measure.set", "params": {"name": "Total", "expression": "SUMX(Sales, Sales[Amount])"}},
        {"command": "measure.rename", "params": {"name": "Mean", "new_name": "Average"}},
        chart("visual.set_position", json!({"y": 420})),
        chart("visual.bind", json!({"role": "Y", "field": "[Margin]"})),
        chart("visual.format", json!({"legend": {"show": false}})),
    ])
}

/// Writes the files into `dir`, a git repository whose `HEAD` changes a measure of `main`.
pub fn write(run: &Runner, dir: &Path) -> Result<(), String> {
    let file =
        |name: &str, text: &str| std::fs::write(dir.join(name), text).map_err(|e| format!("{name}: {e}"));
    let cli = |args: &[&str]| run.ok(dir, args).map(|_| ());
    let git = |args: &[&str]| git(run, dir, args);
    for d in [DATA, "reports", "Sales", "path/to"] {
        std::fs::create_dir_all(dir.join(d)).map_err(|e| format!("{d}: {e}"))?;
    }
    file("data/sales.csv", &sales())?;
    file("build.json", &steps().to_string())?;
    cli(&["run", "--file", "build.json"])?;
    file("bicraft.tests.yaml", TESTS)?;
    let step = json!([{"command": "page.add", "params": {"display_name": "Details"}}]);
    for f in ["commands.json", "spec-steps.json"] {
        file(f, &step.to_string())?;
    }
    cli(&["render", "Sales.pbip", "--page", "Overview", "--out", "logo.png"])?;
    // the project where other examples look for it
    for (to, name) in [("Sales", "Sales.pbip"), ("path/to", "Project.pbip")] {
        let to = dir.join(to);
        for part in ["Sales.SemanticModel", "Sales.Report"] {
            copy(&dir.join(part), &to.join(part))?;
        }
        for (from, name) in [("Sales.pbip", name), ("bicraft.tests.yaml", "bicraft.tests.yaml")] {
            std::fs::copy(dir.join(from), to.join(name)).map_err(|e| format!("{name}: {e}"))?;
        }
    }
    // three versions of one file, for `merge`
    let table = std::fs::read_to_string(dir.join("Sales.SemanticModel/definition/tables/Region.tmdl"))
        .map_err(|e| format!("Region.tmdl: {e}"))?;
    file("a.tmdl", &table)?;
    file("b.tmdl", &format!("/// The two regions\n{table}"))?;
    file("c.tmdl", &table)?;
    git(&["init", "--quiet", "--initial-branch=main"])?;
    git(&["add", "--all"])?;
    git(&["commit", "--quiet", "--message", "A shop"])?;
    for old in [
        "Sales.pbix",
        "old.pbix",
        "a.pbix",
        "base.pbix",
        "theirs.pbix",
        "Sales.pbit",
        "old.pbit",
        "model.bim",
    ] {
        cli(&["convert", "Sales.pbip", old, "--data-root", DATA])?;
    }
    served(run, dir)?;
    file("change.json", &change().to_string())?;
    for project in ["Sales.pbip", "Sales/Sales.pbip"] {
        cli(&["run", "--open", project, "--file", "change.json", "--save"])?;
    }
    for new in ["new.pbix", "b.pbix", "mine.pbix", "new.pbit"] {
        cli(&["convert", "Sales.pbip", new, "--data-root", DATA])?;
    }
    git(&["checkout", "--quiet", "-b", "change"])?;
    git(&["commit", "--quiet", "--all", "--message", "Another total"])?;
    git(&["branch", "feature"])?;
    let theme = r##"theme.set={"theme": {"name": "Corporate", "dataColors": ["#1F6FB2"]}}"##;
    let template = r#"file.save_as={"path": "Template.pbip"}"#;
    cli(&["run", "--open", "Sales.pbip", "--cmd", theme, "--cmd", template])
}

/// What the examples of a server read: its workspaces under `reports`, the readers' tokens, an embed secret.
fn served(run: &Runner, dir: &Path) -> Result<(), String> {
    let file =
        |name: &str, text: &str| std::fs::write(dir.join(name), text).map_err(|e| format!("{name}: {e}"));
    for (workspace, name) in [
        ("shop", "Shop.pbix"),
        ("sales", "Sales.pbix"),
        ("stock", "Stock.pbix"),
    ] {
        let to = dir.join("reports").join(workspace);
        std::fs::create_dir_all(&to).map_err(|e| format!("{workspace}: {e}"))?;
        std::fs::copy(dir.join("Sales.pbix"), to.join(name)).map_err(|e| format!("{name}: {e}"))?;
    }
    let (mut entries, mut token) = (Vec::new(), String::new());
    for name in ["agent", "portal", "ci", "ana"] {
        let said = run.ok(dir, &["serve", "token", "create", "--name", name])?;
        let after = |key: &str| said.lines().find_map(|l| l.strip_prefix(key)).map(str::trim);
        let entry = after("entry:").ok_or("serve token create: no entry")?;
        entries.push(serde_json::from_str::<Value>(entry).map_err(|e| e.to_string())?);
        token = after("token:").ok_or("serve token create: no token")?.to_owned();
    }
    file(server::TOKENS, &json!({"tokens": entries}).to_string())?;
    file(server::TOKEN, &token)?;
    let secret = run.ok(dir, &["serve", "token", "embed-secret"])?;
    file(server::SECRET, secret.trim())
}

fn git(run: &Runner, dir: &Path, args: &[&str]) -> Result<(), String> {
    let out = Command::new("git")
        .args(["-c", "user.name=doc-commands", "-c", "user.email=doc@example.com"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(args)
        .current_dir(dir)
        // no setting of the person who runs the check
        .env("HOME", &run.home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_DIR")
        .output()
        .map_err(|e| format!("git: {e}"))?;
    match out.status.success() {
        true => Ok(()),
        false => Err(format!("git: {}", String::from_utf8_lossy(&out.stderr).trim())),
    }
}
