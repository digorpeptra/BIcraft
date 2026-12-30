//! What a redacted copy must not keep, and what its answer must say (G876, G877): secrets written in
//! every way a query can, the rows a project keeps twice, older versions beside the files, what a
//! database keeps of deleted rows, and the doubts. Every name and value is made up.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::redact::tests::{all_bytes, assert_clean, left_out, listed};
use crate::tempdir::TempDir;
use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn redact(path: &Path, out: &Path, data: bool) -> Value {
    run(
        &mut Session::new(),
        "file.redact",
        json!({"path": path, "out": out, "data": data, "overwrite": true}),
    )
}

/// The codes of what the answer lists as odd: not what any file has (rows, texts, pictures).
fn odd(r: &Value) -> Vec<&str> {
    let plain = [
        "rows",
        "numbers",
        "formula_text",
        "format_text",
        "report_text",
        "picture",
    ];
    let all = r["check"]["unchecked"].as_array().unwrap().iter();
    all.map(|x| x["code"].as_str().unwrap())
        .filter(|c| !plain.contains(c))
        .collect()
}

/// A model whose shared queries are `queries`, as a model.bim.
fn bim(dir: &Path, queries: &[(&str, &str)]) -> PathBuf {
    let expressions: Vec<Value> = queries
        .iter()
        .map(|(n, e)| json!({"name": n, "kind": "m", "expression": e}))
        .collect();
    let model = json!({"name": "M", "compatibilityLevel": 1567, "model": {
        "culture": "en-US",
        "tables": [{"name": "T", "columns": [{"name": "City", "dataType": "string", "sourceColumn": "City"}],
                    "partitions": [{"name": "T", "source": {"type": "m", "expression": "#table({\"City\"}, {{\"Oslo\"}})"}}]}],
        "expressions": expressions}});
    let path = dir.join("model.bim");
    std::fs::write(&path, serde_json::to_string_pretty(&model).unwrap()).unwrap();
    path
}

/// The queries of `queries` in each of the three kinds of file.
fn every_kind(dir: &Path, queries: &[(&str, &str)]) -> Vec<(PathBuf, PathBuf)> {
    let src = bim(dir, queries);
    let mut out = vec![(src.clone(), dir.join("red.bim"))];
    for (from, to) in [("a.pbix", "red.pbix"), ("p/Shop.pbip", "r/Red.pbip")] {
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": src}));
        std::fs::create_dir_all(dir.join("p")).unwrap();
        std::fs::create_dir_all(dir.join("r")).unwrap();
        run(&mut s, "file.save_as", json!({"path": dir.join(from)}));
        out.push((dir.join(from), dir.join(to)));
    }
    out
}

/// A PBIX of one table without a secret, `a.pbix`.
fn plain_pbix(dir: &Path) -> PathBuf {
    every_kind(dir, &[("One", "1")]).swap_remove(1).0
}

const PLACES: &[(&str, &str)] = &[
    ("AfterLet", r#"[Password = let a = 1 in "kept-one-A1"]"#),
    (
        "InHeader",
        r#"[Headers = [Authorization = let b = 2 in "Bearer kept-two-B2"]]"#,
    ),
    ("ByStep", r#"let p = "kept-step-C3", o = [Password = p] in o"#),
    (
        "ByRecord",
        r#"let c = [a = [b = "kept-record-D4"]], o = [Password = c[a][b]] in o"#,
    ),
    (
        "ByCall",
        r#"let f = (p) => [Password = p], o = f("kept-call-E5") in o"#,
    ),
    (
        "ByResult",
        r#"let f = () => "kept-result-F6", o = [Password = f()] in o"#,
    ),
    (
        "ByDefault",
        r#"(optional p) => let q = if p = null then "kept-default-G7" else p in [Password = q]"#,
    ),
    ("Tried", r#"[Password = try Env otherwise "kept-tried-H8"]"#),
    (
        "Param",
        r#""kept-param-J9" meta [IsParameterQuery = true, Type = "Text", List = {"kept-list-K1", "kept-param-J9"}]"#,
    ),
    ("UsesParam", "let o = [Password = Param, User = Env] in o"),
    (
        "Env",
        r#""kept-env-L2" meta [IsParameterQuery = true, Type = "Text"]"#,
    ),
    ("Added", r#"Record.AddField([], "Password", "kept-added-M3")"#),
    ("Escaped", "[Password = \"kept#(002D)escaped-N4\"]"),
    (
        "Quoted",
        "let #\"the word\" = \"kept-quoted-P5\", o = [Password = #\"the word\"] in o",
    ),
    (
        "Commented",
        r#"let a = 1 /* o = [Password = let b = 1 in "kept-comment-Q6"] */ in a"#,
    ),
    (
        "Evaluated",
        r#"Expression.Evaluate("[Password = let z = 1 in ""kept-evaluated-R7""]")"#,
    ),
    (
        "Option",
        r##"Web.Contents("https://made.up.example", [Headers = [#"X-Mine" = "kept-header-S8"], Query = [code = "kept-query-T9", format = "json"]])"##,
    ),
    (
        "Server",
        r#"Sql.Database(if Env = "x" then "kept-server-U1" else "kept-server-V2", "db" & "kept-db-W3")"#,
    ),
    (
        "Built",
        r#"Odbc.DataSource("dsn=made;uid=" & "kept-uid-X4" & ";pwd=" & "kept-pwd-Y5")"#,
    ),
    ("Common", r#"[Password = "secret"]"#),
    (
        "InPieces",
        r#"let p = "kept-" & "piece-AA1", o = [Password = p] in o"#,
    ),
    (
        "Curried",
        r#"let f = (a) => (b) => [Password = b], o = f(1)("kept-curried-AB2") in o"#,
    ),
    ("AtOnce", r#"((p) => [Password = p])("kept-at-once-AC3")"#),
    (
        "ByField",
        r#"let f = (r) => [Password = r[x]], o = f([x = "kept-by-field-AD4"]) in o"#,
    ),
    (
        "ReadsText",
        r#"let c = Csv.Document("u,kept-csv-AE5"), o = [Password = c{0}[Column2]] in o"#,
    ),
    ("Kept7", r#""kept-shared-AF6""#),
    ("Shared", "[Password = #shared[Kept7]]"),
    ("Setting", r#"{[Name = "Password", Value = "kept-setting-AG7"]}"#),
    (
        "SettingRow",
        r##"#table({"Name", "Value"}, {{"Password", "kept-row-AH8"}})"##,
    ),
    (
        "LikeAName",
        r#"Record.AddField([], "Password", "kept-Password1")"#,
    ),
    (
        "Joined",
        r#"let s = "https://made.up.example?token=" & "kept-joined-AI9" in s"#,
    ),
    (
        "OtherWord",
        r#"[MotDePasse = "kept-mot-AJ1", #"Contraseña" = "kept-contra-AK2"]"#,
    ),
    (
        "Qualified",
        r#"[PasswordProd = "kept-prod-AL3", ApiKey2 = "kept-key2-AM4"]"#,
    ),
    (
        "UserInfo",
        r#""mongodb+srv://me:kept-mongo-AN5@cluster.made.up/db""#,
    ),
    (
        "InBraces",
        "1 // Driver={X};Server=kept-braces-host;Pwd={kept-braces;AO6}",
    ),
    ("Bearer", "1 // Authorization: Bearer kept-bearer-AP7"),
    ("Dollar", r#""password=$kept-dollar-AQ8""#),
    ("Spaced", r#""password = kept-spaced-AR9""#),
    ("Soap", r#""<s:Password>kept-soap-AS1</s:Password>""#),
];

/// A secret in each place a query can have it is gone from a model.bim, a PBIX and a project. On 0.15.1
/// the first, `kept-one-A1`, already stays in each.
#[test]
fn a_secret_goes_from_every_place_of_a_query() {
    let dir = TempDir::new("redact-leaks-places");
    let mut secrets: Vec<&str> = PLACES
        .iter()
        .flat_map(|(_, e)| e.split('"').filter(|p| p.contains("kept-")))
        .flat_map(|p| {
            p.split([' ', '>', '<', '$', ',', '=', '{', '}', ':', '@'])
                .filter(|w| w.starts_with("kept-"))
        })
        // (a piece too short to be told from another text)
        .filter(|p| *p != "kept-")
        .collect();
    secrets.push("kept-escaped-N4");
    for (src, out) in every_kind(&dir, PLACES) {
        let r = redact(&src, &out, false);
        let to = if out.extension().unwrap() == "pbip" {
            out.parent().unwrap()
        } else {
            &out
        };
        assert_clean(to, &secrets);
        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": out}));
        let m = back.model.as_ref().unwrap();
        assert_eq!(m.expressions.len(), PLACES.len());
        let kept = m.expressions.iter().filter(|e| e.expression != "null");
        assert!(
            kept.clone().all(|e| e.expression.starts_with("null meta [")),
            "{m:?}"
        );
        assert_eq!(left_out(&r, "queries") as usize, PLACES.len() + 1, "{r}");
        assert_eq!(odd(&r), [""; 0], "{}: {r}", src.display());
        assert_eq!(r["verified"], false, "{r}");
    }
}

/// What a search for secrets cannot follow is not followed: the queries are not in the copy. On 0.15.2 each of
/// these stayed in it, some with a word of warning.
#[test]
fn what_cannot_be_followed_is_gone() {
    let dir = TempDir::new("redact-leaks-doubts");
    let steps: String = (1..60).map(|i| format!("a{i} = a{}, ", i - 1)).collect();
    let far = format!("let a0 = \"made-up\", {steps} o = [Password = a59] in o");
    let comments = format!(
        "1 /* {}[Password = let b = 1 in \"made-up\"] */",
        "// ".repeat(30)
    );
    for query in [
        r##"let t = #table({"p"}, {{"made-up"}}), o = [Password = t{0}[p]] in o"##,
        "[Password = Text.From(48151623)]",
        r##"let t = #table({"s"}, {{"made-up"}}), o = Sql.Database(t{0}[s], "d") in o"##,
        r#"let x = 1 in Expression.Evaluate("[a = ""made-up""" & Text.From(x) & "]")"#,
        r#"Text.Length("made-up/Zm9vYmFyQmF6MTIzNDU2Nzg5MGFiY2Rl")"#,
        r#"let a = "made-up" "#,
        r#"List.Transform({"made-up"}, each [Password = _])"#,
        r#"List.Transform({[p = "made-up"]}, each [Password = [p]])"#,
        r#"List.Transform({"made-up"}, (x) => [Password = x])"#,
        r#"List.Transform({"made-up"}, each Sql.Database(_, "d"))"#,
        "let p = 48151623, o = [Password = Number.ToText(p)] in o",
        r#"let n = {"User", "Password"}, o = Record.FromList({"a", "made-up"}, n) in o"#,
        &far,
        &comments,
    ] {
        let src = bim(&dir, &[("Q", query)]);
        let out = dir.join("red.bim");
        let r = redact(&src, &out, false);
        assert_clean(&out, &["made-up", "48151623"]);
        assert_eq!(odd(&r), [""; 0], "{query}: {r}");
    }
}

/// DAX, descriptions and annotations hold secrets too; a short one goes where it is named.
#[test]
fn formulas_and_texts_are_searched_as_queries_are() {
    let dir = TempDir::new("redact-leaks-dax");
    let src = dir.join("model.bim");
    let model = json!({"name": "M", "compatibilityLevel": 1567, "model": {"tables": [{"name": "T",
        "description": "old: Sql.Database(\"kept-old-host\", \"x\"), password=q7z",
        "columns": [{"name": "City", "dataType": "string", "sourceColumn": "City"}],
        "measures": [{"name": "ApiKey", "expression": "\"kept-measure-key\""},
                     {"name": "M", "expression": "VAR apiToken = \"a\" & \"kept-var-token\" RETURN apiToken"},
                     {"name": "N", "expression": "CALCULATE(COUNTROWS(T), T[City] = \"Oslo\")"}],
        "partitions": [{"name": "T", "source": {"type": "m", "expression": "#table({\"City\"}, {{\"Oslo\"}})"}}]},
        {"name": "G", "columns": [{"name": "Name", "dataType": "string", "sourceColumn": "Name"}],
         "partitions": [{"name": "G", "source": {"type": "calculationGroup"}}],
         "calculationGroup": {"precedence": 1, "calculationItems": [
            {"name": "I", "expression": ["IF(SELECTEDVALUE(T[City]) = \"Oslo\",", "SELECTEDMEASURE())"]}]}}],
        "roles": [{"name": "R", "modelPermission": "read",
                   "tablePermissions": [{"name": "T", "filterExpression": "T[City] = \"Oslo\""}]}],
        "annotations": [{"name": "Kept", "value": "let o = [Password = let a = 1 in \"kept-annotation\"] in o"}]}});
    std::fs::write(&src, model.to_string()).unwrap();
    let out = dir.join("red.bim");
    redact(&src, &out, false);
    assert_clean(&out, &["kept-", "q7z"]);
    assert!(std::fs::read_to_string(&out).unwrap().contains("Oslo"));
    redact(&src, &out, true);
    assert_clean(&out, &["kept-", "q7z", "Oslo"]);
}

/// A project of one table read from a file, saved with its cache.
fn project(dir: &Path) -> (PathBuf, PathBuf, Session) {
    let csv = dir.join("people.csv");
    std::fs::write(&csv, "Name,Born\nAnna Gone,1901\nBert Stays,1902\n").unwrap();
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let m = format!(
        "let S = Csv.Document(File.Contents(\"{}\"), [Delimiter = \",\", Encoding = 65001]), \
         P = Table.PromoteHeaders(S), T = Table.TransformColumnTypes(P, {{{{\"Born\", Int64.Type}}}}) in T",
        csv.display()
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "People", "m": m, "data_root": dir}),
    );
    let still = r##"#table(type table [Name = text], {{"Never read again"}})"##;
    run(&mut s, "table.import", json!({"name": "Still", "m": still}));
    let pbix = dir.join("Shop.pbix");
    run(&mut s, "file.save_as", json!({"path": pbix, "data_root": dir}));
    let src = dir.join("src/Shop.pbip");
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    run(&mut s, "file.save_as", json!({"path": src}));
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": src, "data_root": dir}));
    (csv, src, s)
}

fn people(path: &Path) -> String {
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    let q = "EVALUATE SELECTCOLUMNS(People, \"n\", People[Name], \"b\", People[Born])";
    run(&mut s, "dax.evaluate", json!({"query": q}))["results"].to_string()
}

/// The copy of a project has the rows it shows, not those of its older cache. On 0.15.1 the row taken
/// out comes back, and with `data` its number.
#[test]
fn a_row_deleted_since_the_cache_does_not_come_back() {
    let dir = TempDir::new("redact-leaks-rows");
    let (csv, src, mut s) = project(&dir);
    std::fs::write(&csv, "Name,Born\nBert Stays,1902\nCleo New,1903\n").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    run(
        &mut s,
        "model.refresh",
        json!({"data_root": *dir, "tables": ["People"]}),
    );
    run(&mut s, "file.save", json!({}));
    assert!(!people(&src).contains("Anna"));
    for data in [false, true] {
        let out = dir.join(format!("red-{data}/Red.pbip"));
        std::fs::create_dir_all(out.parent().unwrap()).unwrap();
        let r = redact(&src, &out, data);
        assert_clean(out.parent().unwrap(), &["Anna Gone"]);
        let got = people(&out);
        assert!(
            got.contains("1902") && got.contains("1903") && !got.contains("1901"),
            "{got}\n{r}"
        );
        assert_eq!(got.contains("Cleo New"), !data, "{got}");
        // a table the refresh did not read has the cache's rows
        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": out}));
        assert_eq!(
            run(&mut back, "table.rows", json!({"table": "Still"}))["total_rows"],
            1
        );
    }
    // the query changed after the refresh: neither the newest rows nor the older ones are its
    let table = src
        .with_file_name("Shop.SemanticModel")
        .join("definition/tables/People.tmdl");
    let text = std::fs::read_to_string(&table).unwrap();
    std::fs::write(&table, text.replace("Encoding = 65001", "Encoding = 1252")).unwrap();
    let out = dir.join("changed/Red.pbip");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let r = redact(&src, &out, false);
    assert_clean(out.parent().unwrap(), &["Anna Gone", "Bert Stays"]);
    assert!(r["notes"].to_string().contains("without rows"), "{r}");
    // no cache: the rows of the refresh alone
    std::fs::write(&table, text).unwrap();
    std::fs::remove_file(src.with_file_name("Shop.SemanticModel").join(".pbi/cache.abf")).unwrap();
    let out = dir.join("alone/Red.pbip");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    redact(&src, &out, false);
    assert!(people(&out).contains("Cleo New"));
}

/// The copy has the rows the project keeps and reads no source for the others: a table whose file is
/// there but that no refresh read is written without rows, and named.
#[test]
fn no_source_is_read_for_the_copy() {
    let dir = TempDir::new("redact-leaks-source");
    let (csv, src, mut s) = project(&dir);
    run(
        &mut s,
        "model.refresh",
        json!({"data_root": *dir, "tables": ["People"]}),
    );
    run(&mut s, "file.save", json!({}));
    let late = dir.join("late.csv");
    std::fs::write(&late, "Name,Born\nDora Unread,1904\n").unwrap();
    let model = src.with_file_name("Shop.SemanticModel");
    let tables = model.join("definition/tables");
    let text = std::fs::read_to_string(tables.join("People.tmdl")).unwrap();
    let text: Vec<String> = text
        .lines()
        .filter(|l| !l.trim_start().starts_with("lineageTag"))
        .map(|l| {
            l.replace("People", "Late")
                .replace(&*csv.to_string_lossy(), &late.to_string_lossy())
        })
        .collect();
    std::fs::write(tables.join("Late.tmdl"), text.join("\n")).unwrap();
    std::fs::remove_file(model.join(".pbi/cache.abf")).unwrap();
    // it does have a row when it is read
    let mut own = Session::new();
    run(&mut own, "file.open", json!({"path": src, "data_root": *dir}));
    let count = |s: &mut Session| run(s, "table.rows", json!({"table": "Late"}))["total_rows"].clone();
    assert_eq!(count(&mut own), 1);

    let out = dir.join("red/Red.pbip");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    // asked from the session that has just read it
    let r = run(&mut own, "file.redact", json!({"path": src, "out": out}));
    assert_clean(out.parent().unwrap(), &["Dora Unread"]);
    let notes = r["notes"].to_string();
    assert!(notes.contains("without rows") && notes.contains("Late"), "{r}");
    assert!(people(&out).contains("Anna Gone"));
}

/// What is no file of the project stays behind, and is named; so does a script beside the model.
#[test]
fn older_versions_beside_the_files_are_left_out() {
    let dir = TempDir::new("redact-leaks-beside");
    let (_, src, _) = project(&dir);
    let model = src.with_file_name("Shop.SemanticModel");
    let old = r#"{"model": {"expressions": [{"expression": "[Password = let a = 1 in \"kept-beside\"]"}]}}"#;
    for f in [
        "before.bim",
        "definition/tables/People.tmdl.bak",
        "definition/old.json",
        ".old/x.json",
        "cache.abf.old",
    ] {
        let f = model.join(f);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, old).unwrap();
    }
    std::fs::create_dir_all(model.join("TMDLScripts")).unwrap();
    let script = "createOrReplace\n\texpression E = Sql.Database(\n\t\tif 1 = 1 then \"kept-script-host\" else \"\", \"d\", [Password = let a = 1 in \"kept-script-pw\"])\n";
    std::fs::write(model.join("TMDLScripts/a.tmdl"), script).unwrap();
    std::fs::write(model.join(".pbi/unappliedChanges.json"), old).unwrap();
    let out = dir.join("red/Red.pbip");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let r = redact(&src, &out, false);
    assert_clean(out.parent().unwrap(), &["kept-"]);
    // (a script tab is queries that nothing reads: it stays behind too)
    assert_eq!(r["removed_parts"].as_array().unwrap().len(), 6, "{r}");
    assert_eq!(left_out(&r, "parts"), 6, "{r}");
    assert_eq!(odd(&r), [""; 0], "{r}");
}

/// What the metadata database keeps of a deleted table goes from the copy.
#[test]
fn names_of_deleted_tables_are_not_kept() {
    let dir = TempDir::new("redact-leaks-deleted");
    let pbix = plain_pbix(&dir);
    let bytes = std::fs::read(&pbix).unwrap();
    let mut package = bicraft_opc::Package::read_bytes(&bytes).unwrap();
    let limits = bicraft_pbix::DataModelLimits::default();
    let part = package.get(bicraft_pbix::DATA_MODEL).unwrap().data.clone();
    // a deleted row as SQLite leaves it: bytes in the gap of a page, which no cell points to
    let (_, abf) = bicraft_pbix::read_data_model_keeping(&part, &limits).unwrap();
    let mut abf = abf.unwrap();
    let db = {
        let read = bicraft_abf::Abf::parse(&abf).unwrap();
        read.metadata_entry().unwrap().offset
    };
    let page = usize::from(u16::from_be_bytes([abf[db + 16], abf[db + 17]]));
    let ghost = b"Payroll-Ghost-Table";
    let gap = (1..60)
        .map(|n| db + n * page)
        .find(|at| {
            let word = |i: usize| usize::from(u16::from_be_bytes([abf[at + i], abf[at + i + 1]]));
            abf[*at] == 13 && word(5) > 8 + 2 * word(3) + 40
        })
        .unwrap();
    let cells = usize::from(u16::from_be_bytes([abf[gap + 3], abf[gap + 4]]));
    let at = gap + 8 + 2 * cells + 8;
    abf[at..at + ghost.len()].copy_from_slice(ghost);
    let packed = bicraft_xpress9::compress_datamodel(&abf, None).unwrap();
    package.put(bicraft_pbix::DATA_MODEL, packed, true);
    std::fs::write(&pbix, package.to_bytes().unwrap()).unwrap();
    let rows = |p: &Path| {
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": p}));
        run(&mut s, "table.rows", json!({"table": "T"})).to_string()
    };
    assert!(rows(&pbix).contains("Oslo"), "the model still reads");
    let holds = |p: &Path| {
        all_bytes(p)
            .iter()
            .any(|(_, b)| b.windows(ghost.len()).any(|w| w == ghost))
    };
    assert!(holds(&pbix));
    let out = dir.join("red.pbix");
    redact(&pbix, &out, false);
    assert!(!holds(&out));
    assert!(rows(&out).contains("Oslo"));
}

/// The other parts of a PBIX: queries kept beside the model stay behind, and a part that is not
/// known, or not what its name says, is named.
#[test]
fn the_other_parts_of_a_package_are_searched_or_named() {
    let dir = TempDir::new("redact-leaks-parts");
    let pbix = plain_pbix(&dir);
    let mut package = bicraft_opc::Package::read_bytes(&std::fs::read(&pbix).unwrap()).unwrap();
    let kept = json!({"queries": [{"name": "Q",
        "text": "let f = (p) => [Password = p], s = Sql.Database(\"kept-unapplied-host\", \"d\") in f(\"kept-unapplied\")"}]});
    package.put("UnappliedChanges", kept.to_string().into_bytes(), false);
    std::fs::write(&pbix, package.to_bytes().unwrap()).unwrap();
    let out = dir.join("red.pbix");
    let r = redact(&pbix, &out, false);
    assert_clean(&out, &["kept-unapplied"]);
    assert_eq!(odd(&r), [""; 0], "{r}");
    package.put("Odd.bin", vec![0, 1, 2], false);
    package.put("Report/odd.json", b"{\"a\": ".to_vec(), false);
    std::fs::write(&pbix, package.to_bytes().unwrap()).unwrap();
    let r = redact(&pbix, &out, false);
    for (code, place) in [("part_unknown", "Odd.bin"), ("part_unread", "Report/odd.json")] {
        assert!(listed(&r, code, place), "{r}");
    }
}

/// With `data`, the texts of a table read by the ranges of its refresh policy go too, and the answer says what
/// stays.
#[test]
fn the_texts_of_a_table_with_a_refresh_policy_are_replaced() {
    let dir = TempDir::new("redact-leaks-policy");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    for (name, date) in [("RangeStart", "2026, 1, 1"), ("RangeEnd", "2027, 1, 1")] {
        let e = format!("#datetime({date}, 0, 0, 0) meta [IsParameterQuery=true, Type=\"DateTime\"]");
        run(&mut s, "expression.add", json!({"name": name, "expression": e}));
    }
    let m = r##"let T = #table(type table [Who = text, Day = datetime, N = Int64.Type],
        {{"Ida Policy", #datetime(2026, 11, 3, 0, 0, 0), 4711}, {"Jon Policy", #datetime(2026, 12, 3, 0, 0, 0), 4712}}),
        R = Table.SelectRows(T, each [Day] >= RangeStart and [Day] < RangeEnd) in R"##;
    let partition = json!({"source_type": "m", "expression": m});
    run(
        &mut s,
        "table.add",
        json!({"name": "Visits", "partition": partition}),
    );
    for (name, t) in [("Who", "string"), ("Day", "dateTime"), ("N", "int64")] {
        let column = json!({"table": "Visits", "name": name, "data_type": t, "source_column": name});
        run(&mut s, "column.add", column);
    }
    let policy =
        json!({"table": "Visits", "store": {"n": 1, "unit": "year"}, "refresh": {"n": 2, "unit": "month"}});
    run(&mut s, "table.set_refresh_policy", policy);
    let pbix = dir.join("Shop.pbix");
    run(
        &mut s,
        "file.save_as",
        json!({"path": pbix, "empty_tables": true}),
    );
    let when = json!({"effective_date": "2026-12-20", "apply_refresh_policy": true});
    run(&mut s, "model.refresh", when);
    run(&mut s, "file.save", json!({}));
    assert!(
        all_bytes(&pbix)
            .iter()
            .any(|(_, b)| b.windows(10).any(|w| w == b"Ida Policy")
                || b.windows(20).any(|w| w
                    == "Ida Policy"
                        .encode_utf16()
                        .flat_map(u16::to_le_bytes)
                        .collect::<Vec<_>>()))
    );
    let out = dir.join("red.pbix");
    let r = redact(&pbix, &out, true);
    assert_clean(&out, &["Ida Policy", "Jon Policy"]);
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": out}));
    let rows = run(&mut back, "table.rows", json!({"table": "Visits"}));
    assert_eq!(rows["total_rows"], 2, "{rows}\n{r}");
    assert!(rows.to_string().contains("4711"), "numbers are kept: {rows}");
    assert!(r["notes"].to_string().contains("numbers, dates"), "{r}");
}

/// Files of every kind that hold no trap are redacted, with their data and without: none is refused, and
/// nothing odd is listed.
#[test]
fn ordinary_files_hold_nothing_odd() {
    let dir = TempDir::new("redact-leaks-ordinary");
    let root = Path::new(crate::ENGINE).join("tests");
    let mut files: Vec<PathBuf> = Vec::new();
    for folder in [
        "businesses",
        "everyday",
        "vectors/older-versions/0.9.0",
        "vectors/older-versions/0.14.0",
    ] {
        let mut stack = vec![root.join(folder)];
        while let Some(p) = stack.pop() {
            if p.is_dir() {
                stack.extend(std::fs::read_dir(p).unwrap().map(|e| e.unwrap().path()));
            } else if matches!(
                p.extension().and_then(|e| e.to_str()),
                Some("bim" | "pbix" | "pbit")
            ) {
                files.push(p);
            }
        }
    }
    files.push(root.join("../../../testsupport/rendertest/RenderTest.pbip"));
    assert!(files.len() > 15, "{files:?}");
    let mut said = Vec::new();
    for (i, f) in files.iter().enumerate() {
        for data in [false, true] {
            let ext = f.extension().unwrap().to_str().unwrap();
            let out = dir.join(format!("{i}-{data}/red.{ext}"));
            std::fs::create_dir_all(out.parent().unwrap()).unwrap();
            let p = json!({"path": f, "out": out, "data": data});
            match Session::new().execute("file.redact", &p) {
                Ok(r) if odd(&r).is_empty() => {}
                Ok(r) => said.push(format!("{} {data}: {:?}", f.display(), odd(&r))),
                Err(e) => said.push(format!("{} {data}: {e}", f.display())),
            }
        }
    }
    assert!(said.is_empty(), "{}", said.join("\n"));
}

/// The texts and comments of DAX, the settings of an annotation and long lists of addresses.
#[test]
fn what_formulas_and_annotations_keep_is_replaced() {
    let dir = TempDir::new("redact-leaks-texts");
    let src = dir.join("model.bim");
    let many: String = (0..400).map(|i| format!("a{i}@c{i}.example ")).collect();
    let measure = |i: usize, e: &str| json!({"name": format!("m{i}"), "expression": e});
    let formulas = [
        "1 // password=kept-dax-comment",
        "1 -- pwd=kept-dax-dashes",
        r#"IF(1 = 1, "x password=kept-dax-text")"#,
        r#"VAR x = "kept-dax-var" VAR token = x RETURN token"#,
        r#"VAR token = IF(1 = 1, "kept-dax-if") RETURN token"#,
        r#"COUNTROWS(ROW("Password", "kept-dax-row"))"#,
        // a comparison and what follows the variable are not its value
        r#"VAR token = IF(MAX(T[City]) = "Oslo", 1) RETURN "Total " & token"#,
    ];
    let mut measures: Vec<Value> = formulas.iter().enumerate().map(|(i, e)| measure(i, e)).collect();
    measures.push(json!({"name": "Api Key", "expression": ["VAR a =", "\"kept-dax-own\"", "RETURN a"]}));
    let state = json!({"list": [{"setting": "password", "value": "kept-setting"}], "me@kept-key.example": 1});
    let model = json!({"name": "M", "compatibilityLevel": 1567, "model": {
        "description": format!("{many} last@kept-many.example"),
        "tables": [{"name": "T",
            "columns": [{"name": "City", "dataType": "string", "sourceColumn": "City"}],
            "measures": measures,
            "annotations": [{"name": "State", "value": state.to_string()},
                            {"name": "Xml", "value": "<c><add key=\"Password\" value=\"kept-attribute\"/></c>"}],
            "partitions": [{"name": "T", "source": {"type": "m", "expression": "1"}}]}]}});
    std::fs::write(&src, model.to_string()).unwrap();
    let out = dir.join("red.bim");
    let r = redact(&src, &out, false);
    assert_clean(&out, &["kept-", "@c399"]);
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.contains("Oslo") && text.contains("Total "), "{text}");
    assert_eq!(odd(&r), [""; 0], "{r}");
}

/// A source or a password called as the files' own words does not stop the copy, and a password that a name
/// holds too is told.
#[test]
fn ordinary_words_do_not_stop_the_copy() {
    let dir = TempDir::new("redact-leaks-words");
    let queries = [
        ("Q", r#"Sql.Database("server", "data")"#),
        ("R", r#"Sql.Database("model", "Report", [Password = "table"])"#),
    ];
    for (src, out) in every_kind(&dir, &queries) {
        let r = redact(&src, &out, false);
        assert_eq!(odd(&r), [""; 0], "{r}");
    }
    let src = bim(&dir, &[("Q", r#"[Password = "City2027"]"#), ("City2027", "1")]);
    let r = redact(&src, &dir.join("red.bim"), false);
    assert!(listed(&r, "in_a_name", "credential"), "{r}");
}

/// The files of a project beside its model: names, pictures, scripts, a visual's state, names of properties.
#[test]
fn the_files_of_a_project_are_searched_or_named() {
    let dir = TempDir::new("redact-leaks-files");
    let (_, src, _) = project(&dir);
    let script = "// pwd=kept-line\ncreateOrReplace\n\n\tdataSource x\n\t\tconnectionString: Data Source=kept-host;Password=kept-pw\n\t\tpassword: kept-word\n\n\tref table T\n\t\tannotation Password = kept-annotation\n";
    let write = |rel: &str, bytes: &[u8]| {
        let f = src.with_file_name(rel);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, bytes).unwrap();
    };
    write("Shop.SemanticModel/TMDLScripts/a.tmdl", script.as_bytes());
    let theme = r#"{"name": "a", "visualStyles": {"https://kept-theme.example/x": {}}}"#;
    write(
        "Shop.Report/StaticResources/RegisteredResources/theme.json",
        theme.as_bytes(),
    );
    let out = dir.join("red/Red.pbip");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let r = redact(&src, &out, false);
    assert_clean(out.parent().unwrap(), &["kept-"]);
    assert_eq!(odd(&r), [""; 0], "{r}");
    // names and pictures are kept, and told
    let resources = "Shop.Report/StaticResources/RegisteredResources";
    write(&format!("{resources}/ana@made-up.example.png"), b"\x89PNG");
    write(
        &format!("{resources}/photo.png"),
        b"\x89PNG\0\0\0\x20tEXtAuthor\0by ana@made-up.example\0\x01",
    );
    let out = dir.join("told/Red.pbip");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let r = redact(&src, &out, false);
    let said = r["check"]["unchecked"].to_string();
    assert!(said.contains("picture_text") && said.contains("photo.png"), "{r}");
    assert!(said.contains("in_a_name"), "{r}");
}

/// A backup's log says the folder of the machine that made it, a user's name in it: it is not in the copy.
#[test]
fn the_folder_of_a_machine_is_not_kept() {
    let dir = TempDir::new("redact-leaks-folder");
    let pbix = plain_pbix(&dir);
    let mut package = bicraft_opc::Package::read_bytes(&std::fs::read(&pbix).unwrap()).unwrap();
    let limits = bicraft_pbix::DataModelLimits::default();
    let part = package.get(bicraft_pbix::DATA_MODEL).unwrap().data.clone();
    let (_, abf) = bicraft_pbix::read_data_model_keeping(&part, &limits).unwrap();
    let mut abf = abf.unwrap();
    // another folder of the same length
    let utf16 = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let (own, theirs) = (r"\\?\C:\bicraft\Data", r"\\?\C:\Users\kept-z");
    let mut n = 0;
    for (old, new) in [
        (own.as_bytes().to_vec(), theirs.as_bytes().to_vec()),
        (utf16(own), utf16(theirs)),
    ] {
        let mut at = 0;
        while let Some(i) = abf[at..].windows(old.len()).position(|w| w == old) {
            abf[at + i..at + i + old.len()].copy_from_slice(&new);
            at += i + old.len();
            n += 1;
        }
    }
    assert!(n > 3, "the log says it for each file");
    let packed = bicraft_xpress9::compress_datamodel(&abf, None).unwrap();
    package.put(bicraft_pbix::DATA_MODEL, packed, true);
    std::fs::write(&pbix, package.to_bytes().unwrap()).unwrap();
    let out = dir.join("red.pbix");
    let r = redact(&pbix, &out, false);
    assert_clean(&out, &["kept-z"]);
    assert_eq!(odd(&r), [""; 0], "{r}");
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": out}));
    let rows = run(&mut s, "table.rows", json!({"table": "T"})).to_string();
    assert!(rows.contains("Oslo"), "{rows}");
}
