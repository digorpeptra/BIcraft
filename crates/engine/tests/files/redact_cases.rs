//! Made-up secrets for the redacted copy, each with the place it is written in: the cases of the review of
//! 0.15.2 ([`review`], written again from its description in docs/gaps-open.md, G876) and a fresh draw
//! ([`fresh`]), written to `tests/vectors/redact/` before the code it judges was changed.

use base64_of as b64;
use serde_json::{Value, json};

/// A secret and where it is written.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Case {
    pub id: String,
    /// `query` (a shared query, `Quux`), `table` (the query of the table `Visits`), `model`, `visual`, `page`,
    /// `report` (JSON put at a pointer), `file` (of the project), `part` (of the PBIX), `mashup` (a piece of its
    /// `DataMashup`), `rows` (stored values).
    pub kind: String,
    /// The pointer, the file, the part or the piece.
    pub at: String,
    /// What is written there; `base64:…` for bytes.
    pub text: String,
    /// The secret as a reader could find it; one of them in the copy is the secret in the copy.
    pub forms: Vec<String>,
    /// The place of what the copy's report lists must hold one of these words.
    pub words: Vec<String>,
}

fn case(id: String, kind: &str, at: &str, text: String, forms: Vec<String>, words: &[&str]) -> Case {
    Case {
        id,
        kind: kind.into(),
        at: at.into(),
        text,
        forms,
        words: words.iter().map(|w| (*w).to_string()).collect(),
    }
}

pub fn base64_of(bytes: &[u8]) -> String {
    const SET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(c.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(c.get(2).copied().unwrap_or(0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(SET[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

pub fn bytes_of(text: &str) -> Vec<u8> {
    let Some(t) = text.strip_prefix("base64:") else {
        return text.as_bytes().to_vec();
    };
    let value = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        _ => 63,
    };
    let mut out = Vec::new();
    for c in t.trim_end_matches('=').as_bytes().chunks(4) {
        let n = c
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | (u32::from(value(*b)) << (18 - 6 * i)));
        out.extend(n.to_be_bytes()[1..].iter().take(c.len() - 1));
    }
    out
}

/// A text as an M or a DAX literal holds it.
fn lit(s: &str) -> String {
    s.replace('"', "\"\"")
}

/// The numbers a seed gives (SplitMix64).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn word(&mut self) -> String {
        let (c, v) = (b"bcdfghjklmnprstvz", b"aeiou");
        (0..2 + self.below(2))
            .flat_map(|_| [c[self.below(c.len())] as char, v[self.below(v.len())] as char])
            .collect()
    }
    fn digits(&mut self, n: usize) -> String {
        (0..n)
            .map(|i| char::from(b'1' + self.below(9 - usize::from(i == 0)) as u8))
            .collect()
    }
    fn of(&mut self, set: &[u8], n: usize) -> String {
        (0..n).map(|_| set[self.below(set.len())] as char).collect()
    }
    fn shuffle<T>(&mut self, all: &mut [T]) {
        for i in (1..all.len()).rev() {
            all.swap(i, self.below(i + 1));
        }
    }
    /// A secret as people and programs make them; most look like nothing.
    fn secret(&mut self) -> String {
        match self.below(9) {
            0 => format!("{} {} {}", self.word(), self.word(), self.word()),
            1 => format!("{}{}", self.word(), self.word()),
            2 => format!("{}{}", self.word(), self.digits(4)),
            3 => self.of(b"0123456789abcdef", 24),
            4 => format!("{}-{}-{}", self.word(), self.digits(3), self.word()),
            5 => format!("{}é{}ñ", self.word(), self.word()),
            6 => format!("{}!{}?{}", self.word(), self.digits(2), self.word()),
            7 => self.of(b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789", 16),
            _ => format!("{}_{}", self.word().to_uppercase(), self.word()),
        }
    }
}

type Maker = fn(&mut Rng, &str) -> (String, Vec<String>);

fn plain(text: String, s: &str) -> (String, Vec<String>) {
    let mut forms = vec![s.to_string()];
    if lit(s) != s {
        forms.push(lit(s));
    }
    (text, forms)
}

/// Queries of the fresh draw: a secret written in ways the review did not list.
const FRESH_QUERIES: &[Maker] = &[
    |_, s| plain(format!("let a = \"{}\" in Text.Length(a)", lit(s)), s),
    |_, s| plain(format!("let #\"{}\" = 1 in #\"{}\"", lit(s), lit(s)), s),
    |_, s| plain(format!("[#\"{}\" = 1, b = 2]", lit(s)), s),
    |_, s| plain(format!("1 + 1 // {s}"), s),
    |_, s| plain(format!("/* {s}\n   the second line */ 1"), s),
    |_, s| plain(format!("let x = 1, /* was {s} */ y = 2 in x + y"), s),
    |_, s| {
        let back: String = s.chars().rev().collect();
        plain(format!("Text.Reverse(\"{}\")", lit(&back)), &back)
    },
    |_, s| {
        let codes: Vec<String> = s.chars().map(|c| u32::from(c).to_string()).collect();
        let codes = codes.join(", ");
        plain(
            format!("Text.Combine(List.Transform({{{codes}}}, Character.FromNumber))"),
            &codes,
        )
    },
    |_, s| {
        let code = b64(s.as_bytes());
        plain(
            format!("Text.FromBinary(Binary.FromText(\"{code}\", BinaryEncoding.Base64))"),
            &code,
        )
    },
    |_, s| {
        let hex: String = s.bytes().map(|b| format!("{b:02x}")).collect();
        plain(format!("Binary.FromText(\"{hex}\", BinaryEncoding.Hex)"), &hex)
    },
    |_, s| {
        let codes: Vec<String> = s.bytes().map(|b| format!("0x{b:02X}")).collect();
        let codes = codes.join(", ");
        plain(format!("Text.FromBinary(#binary({{{codes}}}))"), &codes)
    },
    |_, s| {
        let half = s.char_indices().nth(s.chars().count() / 2).map_or(0, |(i, _)| i);
        let (a, b) = s.split_at(half);
        (
            format!("Text.Combine({{\"{}\", \"{}\"}}, \"\")", lit(a), lit(b)),
            vec![format!("\"{}\"", lit(a)), format!("\"{}\"", lit(b))],
        )
    },
    |_, s| {
        let escaped: String = s.chars().map(|c| format!("#({:04X})", u32::from(c))).collect();
        (format!("\"{escaped}\""), vec![s.to_string(), escaped])
    },
    |r, _| {
        let n = r.digits(9);
        plain(format!("let pin = {n} in Number.ToText(pin)"), &n)
    },
    |r, _| {
        let (a, b) = (r.digits(5), r.digits(4));
        (format!("Number.ToText({a} * 10000 + {b})"), vec![a, b])
    },
    |r, _| {
        let hex = format!("0x{}", r.of(b"123456789ABCDEF", 8));
        plain(format!("Text.From({hex})"), &hex)
    },
    |r, _| {
        let (y, m, d) = (1950 + r.below(50), 1 + r.below(12), 1 + r.below(28));
        plain(
            format!("Date.ToText(#date({y}, {m}, {d}), \"yyyyMMdd\")"),
            &format!("{y}, {m}, {d}"),
        )
    },
    |r, _| {
        let (h, m, s) = (r.below(24), 10 + r.below(50), 10 + r.below(50));
        let t = format!("{h}, {m}, {s}, 77");
        plain(format!("Duration.TotalSeconds(#duration({t}))"), &t)
    },
    |_, s| plain(format!("type table [#\"{}\" = text]", lit(s)), s),
    |_, s| plain(format!("#table({{\"a\"}}, {{{{\"{}\"}}}})", lit(s)), s),
    |_, s| {
        plain(
            format!("Table.RenameColumns(Visits, {{{{\"Town\", \"{}\"}}}})", lit(s)),
            s,
        )
    },
    |_, s| {
        plain(
            format!("Table.SelectRows(Visits, each [Town] = \"{}\")", lit(s)),
            s,
        )
    },
    |_, s| plain(format!("Table.SelectRows(Visits, each [#\"{}\"] = 1)", lit(s)), s),
    |_, s| plain(format!("error Error.Record(\"Oops\", \"{}\")", lit(s)), s),
    |_, s| plain(format!("try Visits otherwise \"{}\"", lit(s)), s),
    |_, s| plain(format!("1 meta [Documentation.Description = \"{}\"]", lit(s)), s),
    |_, s| plain(format!("1 meta [#\"{}\" = true]", lit(s)), s),
    |_, s| {
        plain(
            format!(
                "\"a\" meta [IsParameterQuery = true, Type = \"Text\", List = {{\"a\", \"{}\"}}]",
                lit(s)
            ),
            s,
        )
    },
    |r, _| {
        let n = r.digits(8);
        plain(
            format!("{n} meta [IsParameterQuery = true, Type = \"Number\"]"),
            &n,
        )
    },
    |_, s| plain(format!("(optional #\"{}\" as text) => 1", lit(s)), s),
    |_, s| plain(format!("Expression.Evaluate(\"\"\"{}\"\"\")", lit(&lit(s))), s),
    |_, s| {
        plain(
            format!(
                "Value.NativeQuery(Sql.Database(\"s\", \"d\"), \"EXEC sp_addlogin 'app', '{}'\")",
                lit(s)
            ),
            s,
        )
    },
    |_, s| {
        plain(
            format!("Odbc.Query(\"dsn=x\", \"select * from t -- {}\")", lit(s)),
            s,
        )
    },
    |_, s| {
        plain(
            format!(
                "Web.Contents(\"https://a.example\", [RelativePath = \"v1/\" & \"{}\"])",
                lit(s)
            ),
            s,
        )
    },
    |_, s| {
        plain(
            format!("Json.Document(\"{{\"\"x\"\": \"\"{}\"\"}}\")", lit(&lit(s))),
            s,
        )
    },
    |_, s| plain(format!("Text.Replace(\"a§b\", \"§\", \"{}\")", lit(s)), s),
    |_, s| plain(format!("Record.Field([a = 1], \"{}\")", lit(s)), s),
    |_, s| plain(format!("let f = (k) => k in f(\"{}\")", lit(s)), s),
    |_, s| {
        let list: Vec<String> = s
            .chars()
            .map(|c| format!("\"{}\"", lit(&c.to_string())))
            .collect();
        let list = list.join(", ");
        plain(format!("Text.Combine({{{list}}})"), &list)
    },
    |_, s| plain(format!("Text.Split(\"{},x\", \",\"){{0}}", lit(s)), s),
    |_, s| plain(format!("let a = 1 in a // {s}\n// and more"), s),
    |_, s| plain(format!("let a = \"{}\" in", lit(s)), s),
    |_, s| plain(format!("{s} is not a query"), s),
    |_, s| {
        plain(
            format!("Splitter.SplitTextByDelimiter(\"{}\", QuoteStyle.Csv)", lit(s)),
            s,
        )
    },
];

/// Places of a model: the pointer, the JSON put there (`§` the secret), the words of its place.
type Place = (&'static str, &'static str, &'static [&'static str]);

const FRESH_MODEL: &[Place] = &[
    ("/model/tables/0/description", r#""Ask for § first""#, &["Visits"]),
    ("/model/description", r#""§""#, &["model"]),
    ("/model/tables/0/columns/0/description", r#""§""#, &["Visits"]),
    ("/model/tables/0/columns/0/displayFolder", r#""§""#, &["Visits"]),
    (
        "/model/tables/0/columns/0/formatString",
        r##""\"§\"#,0""##,
        &["Visits", "Town"],
    ),
    (
        "/model/tables/0/columns/0/annotations",
        r#"[{"name": "Note", "value": "§"}]"#,
        &["Visits"],
    ),
    (
        "/model/tables/0/columns/0/annotations",
        r#"[{"name": "§", "value": "1"}]"#,
        &["Visits"],
    ),
    (
        "/model/tables/0/measures/0/expression",
        r#""1 // §""#,
        &["Footfall"],
    ),
    (
        "/model/tables/0/measures/0/expression",
        r#""1 -- §""#,
        &["Footfall"],
    ),
    (
        "/model/tables/0/measures/0/expression",
        r#""/* § */ 1""#,
        &["Footfall"],
    ),
    (
        "/model/tables/0/measures/0/expression",
        r#""\"§\"""#,
        &["Footfall"],
    ),
    (
        "/model/tables/0/measures/0/expression",
        r#""LEN(\"§\") + 1""#,
        &["Footfall"],
    ),
    (
        "/model/tables/0/measures/0/expression",
        r#"["VAR a = \"§\"", "RETURN a"]"#,
        &["Footfall"],
    ),
    (
        "/model/tables/0/measures/0/expression",
        r#""FORMAT(1, \"§\")""#,
        &["Footfall"],
    ),
    (
        "/model/tables/0/measures/0/expression",
        r#""SUMX(ROW(\"§\", 1), 1)""#,
        &["Footfall"],
    ),
    (
        "/model/tables/0/measures/0/description",
        r#""§""#,
        &["Footfall", "Visits"],
    ),
    (
        "/model/tables/0/measures/-",
        r#"{"name": "§", "expression": "1"}"#,
        &["Visits"],
    ),
    (
        "/model/tables/0/measures/0/formatStringDefinition",
        r#"{"expression": "\"§\""}"#,
        &["Footfall"],
    ),
    (
        "/model/tables/0/measures/0/detailRowsDefinition",
        r#"{"expression": "ROW(\"a\", \"§\")"}"#,
        &["Footfall"],
    ),
    (
        "/model/tables/0/measures/0/kpi",
        r#"{"statusExpression": "1", "targetExpression": "1", "description": "§"}"#,
        &["Footfall"],
    ),
    (
        "/model/tables/0/measures/0/extendedProperties",
        r#"[{"type": "json", "name": "Extra", "value": {"a": {"b": "§"}}}]"#,
        &["Footfall"],
    ),
    (
        "/model/tables/0/extendedProperties",
        r#"[{"type": "string", "name": "Extra", "value": "§"}]"#,
        &["Visits"],
    ),
    (
        "/model/tables/-",
        r#"{"name": "Made", "columns": [{"type": "calculatedTableColumn", "name": "a", "sourceColumn": "[a]", "dataType": "string"}], "partitions": [{"name": "Made", "source": {"type": "calculated", "expression": "DATATABLE(\"a\", STRING, {{\"§\"}})"}}]}"#,
        &["Made"],
    ),
    (
        "/model/tables/-",
        r#"{"name": "§", "columns": [{"name": "a", "dataType": "string", "sourceColumn": "a"}], "partitions": [{"name": "p", "source": {"type": "m", "expression": "1"}}]}"#,
        &["tables"],
    ),
    (
        "/model/tables/0/columns/-",
        r#"{"name": "§", "dataType": "string", "sourceColumn": "x"}"#,
        &["Visits"],
    ),
    (
        "/model/tables/0/columns/-",
        r#"{"name": "Extra", "dataType": "string", "sourceColumn": "§"}"#,
        &["Visits"],
    ),
    (
        "/model/tables/0/columns/-",
        r#"{"type": "calculated", "name": "Extra", "dataType": "string", "expression": "\"§\""}"#,
        &["Extra"],
    ),
    (
        "/model/tables/0/hierarchies",
        r#"[{"name": "§", "levels": [{"ordinal": 0, "name": "Town", "column": "Town"}]}]"#,
        &["Visits"],
    ),
    (
        "/model/tables/0/partitions/0/annotations",
        r#"[{"name": "Note", "value": "§"}]"#,
        &["Visits"],
    ),
    ("/model/tables/0/partitions/0/name", r#""§""#, &["Visits"]),
    ("/model/tables/0/partitions/0/description", r#""§""#, &["Visits"]),
    (
        "/model/roles",
        r#"[{"name": "§", "modelPermission": "read"}]"#,
        &["roles"],
    ),
    (
        "/model/roles",
        r#"[{"name": "Readers", "modelPermission": "read", "description": "§"}]"#,
        &["Readers"],
    ),
    (
        "/model/roles",
        r#"[{"name": "Readers", "modelPermission": "read", "tablePermissions": [{"name": "Visits", "filterExpression": "Visits[Town] = \"§\""}]}]"#,
        &["Readers"],
    ),
    (
        "/model/roles",
        r#"[{"name": "Readers", "modelPermission": "read", "members": [{"memberName": "§", "identityProvider": "AzureAD"}]}]"#,
        &["Readers"],
    ),
    (
        "/model/perspectives",
        r#"[{"name": "§", "tables": []}]"#,
        &["perspectives"],
    ),
    (
        "/model/cultures",
        r#"[{"name": "en-US", "translations": {"model": {"name": "Model", "tables": [{"name": "Visits", "translatedCaption": "§"}]}}}]"#,
        &["en-US", "cultures"],
    ),
    (
        "/model/cultures",
        r#"[{"name": "en-US", "linguisticMetadata": {"content": {"Version": "1.0.0", "Language": "en-US", "Entities": {"a": {"Terms": [{"§": {}}]}}}, "contentType": "json"}}]"#,
        &["en-US", "cultures"],
    ),
    (
        "/model/annotations",
        r#"[{"name": "Vendor_State", "value": "{\"k\": [\"§\"]}"}]"#,
        &["model"],
    ),
    (
        "/model/dataSources",
        r#"[{"type": "structured", "name": "Src", "connectionDetails": {"protocol": "x", "address": {"region": "§"}}, "credential": {"AuthenticationKind": "Key", "Extra": "§"}}]"#,
        &["Src", "dataSources"],
    ),
    (
        "/model/dataSources",
        r#"[{"name": "Src", "connectionString": "Provider=x;Hint=§", "maxConnections": 10}]"#,
        &["Src", "dataSources"],
    ),
    (
        "/model/queryGroups",
        r#"[{"folder": "§", "annotations": [{"name": "PBI_QueryGroupOrder", "value": "0"}]}]"#,
        &["groups"],
    ),
    (
        "/model/expressions/0",
        r#"{"name": "Quux", "kind": "m", "expression": "1", "description": "§"}"#,
        &["Quux"],
    ),
    (
        "/model/expressions/0",
        r#"{"name": "Quux", "kind": "m", "expression": "1", "annotations": [{"name": "PBI_NavigationStepName", "value": "§"}]}"#,
        &["Quux"],
    ),
    (
        "/model/expressions/-",
        r#"{"name": "§", "kind": "m", "expression": "1"}"#,
        &["queries"],
    ),
    ("/model/tables/0/lineageTag", r#""§""#, &["Visits"]),
    ("/model/tables/0/sourceLineageTag", r#""§""#, &["Visits"]),
    ("/model/tables/0/unheardOf", r#"{"deep": ["§"]}"#, &["Visits"]),
    (
        "/model/tables/0/refreshPolicy",
        r#"{"policyType": "basic", "rollingWindowGranularity": "year", "rollingWindowPeriods": 1, "incrementalGranularity": "day", "incrementalPeriods": 1, "pollingExpression": "let a = \"§\" in a", "sourceExpression": "let b = \"§\" in b"}"#,
        &["Visits"],
    ),
];

/// Files of a project and pieces of its report.
type Piece = (&'static str, &'static str, &'static str, &'static [&'static str]);

const FRESH_FILES: &[Piece] = &[
    (
        "visual",
        "/visual/objects/general/0/properties/paragraphs/0/textRuns/0/value",
        r#""§""#,
        &["visual"],
    ),
    (
        "visual",
        "/visual/objects/general/0/properties/paragraphs/0/textRuns/0/url",
        r#""§""#,
        &["visual"],
    ),
    (
        "visual",
        "/visual/visualContainerObjects/title",
        r#"[{"properties": {"text": {"expr": {"Literal": {"Value": "'§'"}}}}}]"#,
        &["visual"],
    ),
    (
        "visual",
        "/visual/visualContainerObjects/general",
        r#"[{"properties": {"altText": {"expr": {"Literal": {"Value": "'§'"}}}}}]"#,
        &["visual"],
    ),
    (
        "visual",
        "/visual/objects/thing",
        r#"[{"properties": {"state": {"expr": {"Literal": {"Value": "'§'"}}}}}]"#,
        &["visual"],
    ),
    (
        "visual",
        "/annotations",
        r#"[{"name": "note", "value": "§"}]"#,
        &["visual"],
    ),
    ("page", "/displayName", r#""§""#, &["page"]),
    (
        "page",
        "/annotations",
        r#"[{"name": "note", "value": "§"}]"#,
        &["page"],
    ),
    (
        "page",
        "/filterConfig",
        r#"{"filters": [{"name": "f1", "field": {"Column": {"Expression": {"SourceRef": {"Entity": "Visits"}}, "Property": "Town"}}, "type": "Categorical", "filter": {"Version": 2, "From": [{"Name": "v", "Entity": "Visits", "Type": 0}], "Where": [{"Condition": {"In": {"Expressions": [{"Column": {"Expression": {"SourceRef": {"Source": "v"}}, "Property": "Town"}}], "Values": [[{"Literal": {"Value": "'§'"}}]]}}}]}}]}"#,
        &["page"],
    ),
    (
        "report",
        "/annotations",
        r#"[{"name": "§", "value": "1"}]"#,
        &["report"],
    ),
    (
        "report",
        "/annotations",
        r#"[{"name": "vendor", "value": "{\"a\": \"§\"}"}]"#,
        &["report"],
    ),
    (
        "file",
        "Shop.Report/definition/bookmarks/b1.bookmark.json",
        r#"{"$schema": "https://developer.microsoft.com/json-schemas/fabric/item/report/definition/bookmark/1.4.0/schema.json", "displayName": "§", "name": "b1", "explorationState": {"version": "1.3", "activeSection": "x", "sections": {}}}"#,
        &["bookmark", "b1"],
    ),
    (
        "file",
        "Shop.Report/StaticResources/RegisteredResources/theme1.json",
        r##"{"name": "§", "dataColors": ["#112233"]}"##,
        &["theme1"],
    ),
    (
        "file",
        "Shop.Report/StaticResources/RegisteredResources/theme2.json",
        r#"{"name": "a", "visualStyles": {"*": {"*": {"§": [{"a": 1}]}}}}"#,
        &["theme2"],
    ),
    (
        "file",
        "Shop.Report/StaticResources/RegisteredResources/drawing.svg",
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><text>§</text></svg>",
        &["drawing"],
    ),
    (
        "file",
        "Shop.Report/StaticResources/RegisteredResources/drawing2.svg",
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><!-- § --><path d=\"M0 0\"/></svg>",
        &["drawing2"],
    ),
    (
        "file",
        "Shop.Report/StaticResources/RegisteredResources/photo1.jpg",
        "\u{1}jpeg\0§\0",
        &["photo1"],
    ),
    (
        "file",
        "Shop.Report/StaticResources/RegisteredResources/shape.woff2",
        "\u{1}font\0§\0",
        &["shape"],
    ),
    (
        "file",
        "Shop.Report/StaticResources/RegisteredResources/map.topojson",
        r#"{"type": "Topology", "objects": {"§": {}}}"#,
        &["map"],
    ),
    (
        "file",
        "Shop.Report/StaticResources/RegisteredResources/list.csv",
        "a,b\n1,§\n",
        &["list"],
    ),
    (
        "file",
        "Shop.Report/StaticResources/RegisteredResources/§.png",
        "\u{1}png",
        &["RegisteredResources", "files"],
    ),
    (
        "file",
        "Shop.Report/CustomVisuals/clock1/package.json",
        r#"{"visual": {"name": "clock1"}, "author": {"name": "§"}}"#,
        &["clock1"],
    ),
    (
        "file",
        "Shop.Report/CustomVisuals/clock1/resources/clock1.pbiviz.json",
        r#"{"visual": {"guid": "clock1"}, "content": {"js": "var a = '§';"}}"#,
        &["clock1"],
    ),
    ("file", "Shop.Report/notes.md", "# Notes\n\n§\n", &["notes"]),
    (
        "file",
        "Shop.Report/semanticModelDiagramLayout.json",
        r#"{"version": "1.1.0", "diagrams": [{"ordinal": 0, "name": "§", "nodes": []}]}"#,
        &["semanticModelDiagramLayout"],
    ),
    (
        "file",
        "Shop.SemanticModel/diagramLayout.json",
        r#"{"version": "1.1.0", "diagrams": [{"ordinal": 0, "name": "All", "nodes": [{"nodeIndex": "§"}]}]}"#,
        &["diagramLayout"],
    ),
    (
        "file",
        "Shop.SemanticModel/DAXQueries/Query 1.dax",
        "EVALUATE ROW(\"a\", \"§\")",
        &["DAXQueries"],
    ),
    (
        "file",
        "Shop.SemanticModel/DAXQueries/Query 2.dax",
        "// §\nEVALUATE ROW(\"a\", 1)",
        &["DAXQueries"],
    ),
    (
        "file",
        "Shop.Report/DAXQueries/Query 1.dax",
        "EVALUATE ROW(\"a\", \"§\")",
        &["DAXQueries"],
    ),
    (
        "file",
        "Shop.SemanticModel/TMDLScripts/one.tmdl",
        "createOrReplace\n\n\texpression Quux = \"§\"\n",
        &["one.tmdl"],
    ),
    (
        "file",
        "Shop.SemanticModel/Copilot/Instructions/instructions.md",
        "Say § when asked.",
        &["Copilot"],
    ),
    (
        "file",
        "Shop.SemanticModel/.platform",
        r#"{"$schema": "https://developer.microsoft.com/json-schemas/fabric/gitIntegration/platformProperties/2.0.0/schema.json", "metadata": {"type": "SemanticModel", "displayName": "Shop", "description": "§"}, "config": {"version": "2.0", "logicalId": "00000000-0000-0000-0000-000000000001"}}"#,
        &[".platform"],
    ),
    (
        "file",
        "Shop.SemanticModel/definition.pbism",
        r#"{"version": "4.2", "settings": {"unheardOf": "§"}}"#,
        &["definition.pbism"],
    ),
    (
        "part",
        "Settings",
        r#"{"Version": 4, "ReportSettings": {}, "QueriesSettings": {"x": "§"}}"#,
        &["Settings"],
    ),
    (
        "part",
        "Metadata",
        r#"{"Version": 5, "AutoCreatedRelationships": [], "FileDescription": "§"}"#,
        &["Metadata"],
    ),
    (
        "part",
        "DiagramLayout",
        r#"{"version": "1.1.0", "diagrams": [{"ordinal": 0, "name": "§", "nodes": []}]}"#,
        &["DiagramLayout"],
    ),
    ("part", "Unheard/of.dat", "\u{1}\0§\0", &["Unheard"]),
    (
        "part",
        "docProps/custom.xml",
        "<?xml version=\"1.0\"?><Properties><property name=\"Client\">§</property></Properties>",
        &["docProps"],
    ),
    (
        "part",
        "UnappliedChanges",
        r#"{"queries": [{"name": "Quux", "text": "\"§\""}]}"#,
        &["UnappliedChanges"],
    ),
    ("part", "SecurityBindings", "\u{1}\0§\0", &["SecurityBindings"]),
    (
        "part",
        "Connections",
        r#"{"Version": 3, "Connections": [], "RemoteArtifacts": [{"DatasetId": "§", "ReportId": "x"}]}"#,
        &["Connections"],
    ),
    (
        "mashup",
        "section",
        "section Section1;\r\n\r\nshared Quux = let a = \"§\" in 1;\r\n",
        &["DataMashup"],
    ),
    (
        "mashup",
        "section",
        "section Section1;\r\n\r\n[Description = \"§\"]\r\nshared Quux = 1;\r\n",
        &["DataMashup"],
    ),
    (
        "mashup",
        "permissions",
        "<PermissionList><Extra>§</Extra></PermissionList>",
        &["DataMashup"],
    ),
    (
        "mashup",
        "metadata",
        "<LocalPackageMetadataFile><Items><Item><ItemLocation><ItemType>Formula</ItemType><ItemPath>Section1/Quux/§</ItemPath></ItemLocation><StableEntries /></Item></Items></LocalPackageMetadataFile>",
        &["DataMashup"],
    ),
    (
        "mashup",
        "metadata",
        "<LocalPackageMetadataFile><Items><Item><ItemLocation><ItemType>Formula</ItemType><ItemPath>Section1/Quux</ItemPath></ItemLocation><StableEntries><Entry Type=\"FillLastValue\" Value=\"s§\" /></StableEntries></Item></Items></LocalPackageMetadataFile>",
        &["DataMashup"],
    ),
    ("mashup", "content", "\u{1}\0§\0", &["DataMashup"]),
    ("mashup", "bindings", "\u{1}\0§\0", &["DataMashup"]),
    ("rows", "Visits", "§", &["Visits"]),
    ("rows", "Visits", "kept by § since", &["Visits"]),
];

/// `s` in the text of `kind` (JSON inside JSON, XML, DAX and M texts), and what it then reads as.
fn put(template: &str, s: &str, json: bool) -> (String, Vec<String>) {
    let s = s.replace(['"', '\\', '\'', '<', '&'], "-");
    let text = template.replace('§', &s);
    if json {
        assert!(serde_json::from_str::<Value>(&text).is_ok(), "{text}");
    }
    (text, vec![s])
}

/// Files a system names otherwise.
fn file_name(s: &str) -> String {
    s.replace(['!', '?', ' '], "-")
}

/// The fresh draw of `seed`: 130 queries, 60 places of a model, 60 of the other files.
pub fn fresh(seed: u64) -> Vec<Case> {
    let mut r = Rng(seed);
    let mut out = Vec::new();
    let mut order = Vec::new();
    while order.len() < 130 {
        let mut all: Vec<usize> = (0..FRESH_QUERIES.len()).collect();
        r.shuffle(&mut all);
        order.extend(all);
    }
    for (i, q) in order.into_iter().take(130).enumerate() {
        let s = r.secret();
        let (text, forms) = FRESH_QUERIES[q](&mut r, &s);
        out.push(case(
            format!("fresh-query-{i:03}-{q:02}"),
            "query",
            "Quux",
            text,
            forms,
            &["Quux"],
        ));
    }
    for i in 0..60 {
        let (at, value, words) = FRESH_MODEL[i % FRESH_MODEL.len()];
        let (text, forms) = put(value, &r.secret(), true);
        out.push(case(
            format!("fresh-model-{i:03}"),
            "model",
            at,
            text,
            forms,
            words,
        ));
    }
    for i in 0..60 {
        let (kind, at, value, words) = FRESH_FILES[i % FRESH_FILES.len()];
        let s = file_name(&r.secret());
        let json = matches!(kind, "visual" | "page" | "report");
        let (text, forms) = put(value, &s, json);
        out.push(case(
            format!("fresh-file-{i:03}"),
            kind,
            &at.replace('§', &s),
            text,
            forms,
            words,
        ));
    }
    out
}

// ---------------------------------------------------------------------------------------------
// The review's
// ---------------------------------------------------------------------------------------------

/// How the review wrote a secret in a query: twenty-six ways to lead a value (`§`) somewhere.
const LEADS: &[&str] = &[
    "\"§\"",
    "let a = 1 in \"§\"",
    "if 1 = 1 then \"§\" else \"\"",
    "(try \"§\" otherwise \"\")",
    "(let v = \"§\" in v)",
    "(let r = [x = \"§\"] in r[x])",
    "(let l = {\"§\"} in l{0})",
    "((p) => p)(\"§\")",
    "(let f = () => \"§\" in f())",
    "(let f = (a) => (b) => b in f(1)(\"§\"))",
    "Text.Combine({\"§\"})",
    "(\"\" & \"§\")",
    "Text.Trim(\" § \")",
];
/// Where it goes: twenty places.
const SINKS: &[&str] = &[
    "[Password = ¤]",
    "[ApiKey = ¤]",
    "[Headers = [Authorization = ¤]]",
    "Sql.Database(¤, \"db\")",
    "Sql.Database(\"s\", ¤)",
    "Web.Contents(\"https://a.example\", [Query = [code = ¤]])",
    "Web.Contents(¤)",
    "Odbc.DataSource(\"dsn=x;pwd=\" & ¤)",
    "Record.AddField([], \"Password\", ¤)",
    "[Session = ¤]",
    "[ClientId = ¤]",
    "[hmac = ¤]",
    "{[Name = \"Password\", Value = ¤]}",
    "[MotDePasse = ¤]",
    "[PasswordProd = ¤]",
    "Sql.Database(\"s\", \"d\"){[Schema = ¤, Item = \"i\"]}",
    "Table.SelectRows(Visits, each [Town] <> ¤)",
    "Oracle.Database(¤ & \"/x@//host\")",
];
/// Queries of the review that no lead fits: those it left, and texts that are no value.
const ODD_QUERIES: &[(&str, &str)] = &[
    (
        "sql-identified",
        "Value.NativeQuery(Sql.Database(\"s\", \"d\"), \"CREATE USER a IDENTIFIED BY '§'\")",
    ),
    (
        "sql-compared",
        "Value.NativeQuery(Sql.Database(\"s\", \"d\"), \"select * from t where k = '§'\")",
    ),
    ("dashes", "\"tool --password §\""),
    ("oracle", "\"scott/§@//host.example\""),
    ("built-name", "Record.AddField([], \"Pass\" & \"word\", \"§\")"),
    ("lambda", "List.Transform({\"§\"}, each [Password = _])"),
    (
        "rows",
        "let t = #table({\"p\"}, {{\"§\"}}) in [Password = t{0}[p]]",
    ),
    (
        "evaluated",
        "Expression.Evaluate(\"[Password = \" & \"\"\"§\"\"\" & \"]\")",
    ),
    ("comment", "1 // the word is §"),
    ("comment-pair", "1 /* password: § */"),
    ("bearer", "1 // Bearer §"),
    ("soap", "\"<Password>§</Password>\""),
    ("braces", "\"Driver={x};Pwd={§}\""),
    (
        "structured",
        "[protocol = \"tds\", address = [server = \"s\", schema = \"§\"]]",
    ),
    ("shared", "[Password = #shared[Kept]] meta [a = \"§\"]"),
    ("csv", "Csv.Document(\"u,§\"){0}[Column2]"),
    (
        "parameter",
        "\"§\" meta [IsParameterQuery = true, Type = \"Text\"]",
    ),
    (
        "list",
        "\"a\" meta [IsParameterQuery = true, List = {\"a\", \"§\"}]",
    ),
    ("unread", "let a = \"§\", in"),
    (
        "each-field",
        "List.Transform({[p = \"§\"]}, each [Password = [p]])",
    ),
];

const REVIEW_MODEL: &[Place] = &[
    ("/model/tables/0/description", r#""password=§""#, &["Visits"]),
    ("/model/tables/0/description", r#""the word is §""#, &["Visits"]),
    (
        "/model/tables/0/columns/0/description",
        r#""pwd: §""#,
        &["Visits"],
    ),
    ("/model/description", r#""Server=x;Password=§""#, &["model"]),
    (
        "/model/tables/0/annotations",
        r#"[{"name": "ApiKey", "value": "§"}]"#,
        &["Visits"],
    ),
    (
        "/model/tables/0/annotations",
        r#"[{"name": "State", "value": "{\"list\": [{\"setting\": \"password\", \"value\": \"§\"}]}"}]"#,
        &["Visits"],
    ),
    (
        "/model/tables/0/annotations",
        r#"[{"name": "State", "value": "<add key=\"Password\" value=\"§\"/>"}]"#,
        &["Visits"],
    ),
    (
        "/model/tables/0/annotations",
        r#"[{"name": "Old", "value": "let o = [Password = let a = 1 in \"§\"] in o"}]"#,
        &["Visits"],
    ),
    (
        "/model/tables/0/annotations",
        r#"[{"name": "Note", "value": "§"}]"#,
        &["Visits"],
    ),
    (
        "/model/extendedProperties",
        r#"[{"type": "string", "name": "clientSecret", "value": "§"}]"#,
        &["model"],
    ),
    (
        "/model/tables/0/measures/0/expression",
        r#""1 // password=§""#,
        &["Footfall"],
    ),
    (
        "/model/tables/0/measures/0/expression",
        r#""1 -- pwd=§""#,
        &["Footfall"],
    ),
    (
        "/model/tables/0/measures/0/expression",
        r#""IF(1 = 1, \"x password=§\")""#,
        &["Footfall"],
    ),
    (
        "/model/tables/0/measures/0/expression",
        r#""VAR token = \"§\" RETURN token""#,
        &["Footfall"],
    ),
    (
        "/model/tables/0/measures/0/expression",
        r#""VAR token = IF(1 = 1, \"§\") RETURN token""#,
        &["Footfall"],
    ),
    (
        "/model/tables/0/measures/0/expression",
        r#""COUNTROWS(ROW(\"Password\", \"§\"))""#,
        &["Footfall"],
    ),
    (
        "/model/tables/0/measures/0/expression",
        r#""\"§\"""#,
        &["Footfall"],
    ),
    (
        "/model/tables/0/measures/-",
        r#"{"name": "ApiKey", "expression": "\"§\""}"#,
        &["ApiKey"],
    ),
    (
        "/model/tables/0/measures/-",
        r#"{"name": "pwd=§", "expression": "1"}"#,
        &["Visits"],
    ),
    (
        "/model/roles",
        r#"[{"name": "Readers", "modelPermission": "read", "members": [{"memberName": "§@corp.example"}]}]"#,
        &["Readers"],
    ),
    (
        "/model/roles",
        r#"[{"name": "Readers", "modelPermission": "read", "tablePermissions": [{"name": "Visits", "filterExpression": "USERPRINCIPALNAME() = \"§@corp.example\""}]}]"#,
        &["Readers"],
    ),
    (
        "/model/dataSources",
        r#"[{"name": "Src", "connectionString": "Data Source=x;Password=§"}]"#,
        &["Src", "dataSources"],
    ),
    (
        "/model/dataSources",
        r#"[{"type": "structured", "name": "Src", "connectionDetails": {"protocol": "tds", "address": {"server": "§", "database": "d"}}}]"#,
        &["Src", "dataSources"],
    ),
    (
        "/model/dataSources",
        r#"[{"type": "structured", "name": "Src", "connectionDetails": {"protocol": "tds", "address": {"server": "s", "schema": "§", "object": "o"}}}]"#,
        &["Src", "dataSources"],
    ),
    (
        "/model/tables/-",
        r#"{"name": "Made", "columns": [{"type": "calculatedTableColumn", "name": "a", "sourceColumn": "[a]", "dataType": "string"}], "partitions": [{"name": "Made", "source": {"type": "calculated", "expression": "DATATABLE(\"a\", STRING, {{\"§\"}})"}}]}"#,
        &["Made"],
    ),
];

const REVIEW_FILES: &[Piece] = &[
    (
        "visual",
        "/visual/objects/general/0/properties/paragraphs/0/textRuns/0/value",
        r#""password=§""#,
        &["visual"],
    ),
    (
        "visual",
        "/visual/objects/general/0/properties/paragraphs/0/textRuns/0/value",
        r#""§""#,
        &["visual"],
    ),
    (
        "visual",
        "/visual/objects/settings",
        r#"[{"properties": {"clientSecret": {"expr": {"Literal": {"Value": "'§'"}}}}}]"#,
        &["visual"],
    ),
    ("page", "/displayName", r#""token=§""#, &["page"]),
    (
        "report",
        "/annotations",
        r#"[{"name": "vendorSecret", "value": "§"}]"#,
        &["report"],
    ),
    (
        "file",
        "Shop.Report/StaticResources/RegisteredResources/photo1.png",
        "\u{1}PNG\0tEXtAuthor\0by §@made-up.example\0",
        &["photo1"],
    ),
    (
        "file",
        "Shop.Report/StaticResources/RegisteredResources/photo2.png",
        "\u{1}PNG\0\u{2}§\u{2}\0",
        &["photo2"],
    ),
    (
        "file",
        "Shop.Report/StaticResources/RegisteredResources/§@made-up.example.png",
        "\u{1}PNG",
        &["RegisteredResources", "files"],
    ),
    (
        "file",
        "Shop.Report/StaticResources/RegisteredResources/theme1.json",
        r#"{"name": "a", "visualStyles": {"https://§.example/x": {}}}"#,
        &["theme1"],
    ),
    (
        "file",
        "Shop.Report/CustomVisuals/clock1/package.json",
        r#"{"visual": {"name": "clock1"}, "apiKey": "§"}"#,
        &["clock1"],
    ),
    (
        "file",
        "Shop.Report/CustomVisuals/clock1/resources/clock1.js",
        "var password = '§';",
        &["clock1"],
    ),
    (
        "file",
        "Shop.SemanticModel/TMDLScripts/one.tmdl",
        "// pwd=§\ncreateOrReplace\n",
        &["one.tmdl"],
    ),
    (
        "file",
        "Shop.SemanticModel/TMDLScripts/two.tmdl",
        "createOrReplace\n\n\tdataSource x\n\t\tpassword: §\n",
        &["two.tmdl"],
    ),
    (
        "part",
        "Settings",
        r#"{"Version": 4, "vendorApiKey": "§"}"#,
        &["Settings"],
    ),
    ("part", "Unheard.bin", "\u{1}\0§\0", &["Unheard"]),
    (
        "part",
        "UnappliedChanges",
        r#"{"queries": [{"name": "Quux", "text": "[Password = \"§\"]"}]}"#,
        &["UnappliedChanges"],
    ),
    (
        "mashup",
        "section",
        "section Section1;\r\n\r\nshared Quux = [Password = \"§\"];\r\n",
        &["DataMashup"],
    ),
    (
        "mashup",
        "metadata",
        "<LocalPackageMetadataFile><Items><Item><ItemLocation><ItemPath>Section1/Quux</ItemPath></ItemLocation><StableEntries><Entry Type=\"Owner\" Value=\"§@corp.example\" /></StableEntries></Item></Items></LocalPackageMetadataFile>",
        &["DataMashup"],
    ),
];

/// The secrets the review hid: words, a short one, one shaped as a placeholder, numbers.
const REVIEW_SECRETS: &[&str] = &[
    "kept-word-Q7",
    "hunter2pass",
    "value_12",
    "qz7",
    "Zorba Tavira 81",
];

/// The 390 cases of the review: 260 queries, 75 places of a model and 55 of the other files.
pub fn review() -> Vec<Case> {
    let mut out = Vec::new();
    let secret = |i: usize| match i % 5 {
        // (each its own, so that no case is another's)
        3 => format!("q{}z", i % 100),
        2 => format!("value_{}", 100_000 + i),
        n => format!("{}{i}", REVIEW_SECRETS[n]),
    };
    for (lead, how) in LEADS.iter().enumerate() {
        for (sink, to) in SINKS.iter().enumerate() {
            let s = secret(out.len());
            let text = to.replace('¤', &how.replace('§', &s));
            // (a short one is looked for with its quote: others may hold it by chance)
            let short = vec![format!("\"{s}\""), format!("{s} \"")];
            let forms = if s.len() < 6 { short } else { vec![s] };
            out.push(case(
                format!("review-query-{lead:02}-{sink:02}"),
                "query",
                "Quux",
                text,
                forms,
                &["Quux"],
            ));
        }
    }
    for (name, q) in ODD_QUERIES {
        let s = secret(out.len() / 5 * 5);
        out.push(case(
            format!("review-odd-{name}"),
            "query",
            "Quux",
            q.replace('§', &s),
            vec![s],
            &["Quux"],
        ));
    }
    for (name, q, form) in [
        ("number", "[Password = 48151623]", "48151623"),
        (
            "number-step",
            "let p = 48151624 in [Password = Number.ToText(p)]",
            "48151624",
        ),
        ("number-short", "[Password = Text.From(739)]", "Text.From(739)"),
        (
            "base64",
            "Binary.FromText(\"a2VwdC1pbi1iYXNlNjQ=\")",
            "a2VwdC1pbi1iYXNlNjQ",
        ),
        ("binary", "#binary({107, 101, 112, 116})", "107, 101, 112, 116"),
        ("deep", "", "kept-too-deep-1"),
    ] {
        let q = if name == "deep" {
            let steps: String = (1..60).map(|i| format!("a{i} = a{}, ", i - 1)).collect();
            format!("let a0 = \"kept-too-deep-1\", {steps} o = [Password = a59] in o")
        } else {
            q.to_string()
        };
        out.push(case(
            format!("review-odd-{name}"),
            "query",
            "Quux",
            q,
            vec![form.into()],
            &["Quux"],
        ));
    }
    assert_eq!(out.len(), 260);
    for i in 0..75 {
        let (at, value, words) = REVIEW_MODEL[i % REVIEW_MODEL.len()];
        let s = secret([0, 1, 4][i / 25] + 5 * i);
        let (text, forms) = put(value, &s, true);
        out.push(case(
            format!("review-model-{i:02}"),
            "model",
            at,
            text,
            forms,
            words,
        ));
    }
    for i in 0..55 {
        let (kind, at, value, words) = REVIEW_FILES[i % REVIEW_FILES.len()];
        let s = file_name(&secret([0, 1, 4, 0][i / 18] + 5 * i + 400));
        let json = matches!(kind, "visual" | "page" | "report");
        let (text, forms) = put(value, &s, json);
        out.push(case(
            format!("review-file-{i:02}"),
            kind,
            &at.replace('§', &s),
            text,
            forms,
            words,
        ));
    }
    out
}

/// The cases as the files of `tests/vectors/redact/` keep them.
pub fn file(cases: &[Case]) -> String {
    let mut out = serde_json::to_string_pretty(&json!(cases)).unwrap();
    out.push('\n');
    out
}
