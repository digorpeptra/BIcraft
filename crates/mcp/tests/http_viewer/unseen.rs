//! No reader sees a row a role hides from them (G566): a synthetic model with a role of each kind
//! (a filter on a dimension, on the facts, by `USERPRINCIPALNAME()`, through a relationship that
//! filters both ways, a hidden table and a hidden column) and a report using it, asked everything
//! a client can send. Two checks, on every answer:
//!
//! - **the evaluator here** ([`World::seen`]) says which rows each role keeps, from the rows alone:
//!   no text of another row may be in an answer, and no sum may count one. The amounts are
//!   [`UNIT`] times powers of two, so a sum names its rows;
//! - **two worlds**: the same questions to a file whose hidden rows are other rows, one more of
//!   them (texts, amounts, keys), must have the same answers, errors, counts and statistics
//!   included, whatever they are.

use std::collections::BTreeSet;
use std::hash::{Hash, Hasher};

use super::*;
use bicraft_auth::embed::{self, EmbedKey, EmbedRequest};

const SECRET: &[u8] = b"the unseen rows' embed secret, long enough to sign";
/// A prime: a multiple of it in an answer is a sum of amounts.
const UNIT: u64 = 1_000_003;

/// The names of the hidden table and its column, the hidden column, and the measure and the field
/// parameter that read it.
#[derive(Clone, Copy)]
struct Hides {
    table: &'static str,
    pay: &'static str,
    column: &'static str,
    measure: &'static str,
    pick: &'static str,
}

const HIDES: Hides = Hides {
    table: "Payroll",
    pay: "Salary",
    column: "Margin",
    measure: "Zuschlag",
    pick: "Hidpick",
};
/// The same objects of the other world.
const OTHERS: Hides = Hides {
    table: "Ledgerette",
    pay: "Stipend",
    column: "Spreadling",
    measure: "Aufpreis",
    pick: "Quidpick",
};

#[derive(Clone)]
struct Region {
    key: u32,
    name: String,
    manager: String,
}

#[derive(Clone)]
struct Customer {
    key: u32,
    name: String,
    segment: String,
    margin: String,
}

#[derive(Clone)]
struct Sale {
    id: u32,
    region: u32,
    customer: u32,
    note: String,
    amount: u64,
    code: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Role {
    /// `Region[Region] = "Nordane"`.
    Dimension,
    /// `Sales[Id] < 3`.
    Facts,
    /// `Region[Manager] = USERPRINCIPALNAME()`.
    User,
    /// `Segment[Segment] = "Gold"`, filtering the customers, the facts, and back from them.
    BothWays,
    /// `Region[Region] = "Nordane"`, the table Payroll and the column Customer[Margin] hidden.
    Objects,
    /// `VALUE(Sales[Code]) > 0`, which fails on a row it must not quote.
    Failing,
}

const ROLES: [Role; 6] = [
    Role::Dimension,
    Role::Facts,
    Role::User,
    Role::BothWays,
    Role::Objects,
    Role::Failing,
];

impl Role {
    fn name(self) -> &'static str {
        match self {
            Role::Dimension => "ByRegion",
            Role::Facts => "ByFacts",
            Role::User => "ByUser",
            Role::BothWays => "ByCustomer",
            Role::Objects => "NoPay",
            Role::Failing => "Broken",
        }
    }
}

struct World {
    regions: Vec<Region>,
    customers: Vec<Customer>,
    sales: Vec<Sale>,
    hides: Hides,
}

/// The keys a role keeps.
struct Seen {
    regions: BTreeSet<u32>,
    customers: BTreeSet<u32>,
    sales: BTreeSet<u32>,
}

impl World {
    fn new() -> World {
        let names = ["Nordane", "Sudelle", "Estrange", "Ouestry"];
        let people = [
            "Arbalest",
            "Brocade",
            "Cinnabar",
            "Dulcimer",
            "Eiderdown",
            "Filigree",
        ];
        World {
            regions: (0u32..)
                .zip(names)
                .map(|(key, n)| Region {
                    key,
                    name: n.into(),
                    // the User role's reader signs in as `u-user`
                    manager: if key == 2 {
                        "u-user".into()
                    } else {
                        format!("chief-{n}")
                    },
                })
                .collect(),
            customers: (0u32..)
                .zip(people)
                .map(|(key, n)| Customer {
                    key,
                    name: n.into(),
                    segment: if key < 2 { "Gold".into() } else { "Tarnish".into() },
                    margin: format!("margin-{n}"),
                })
                .collect(),
            sales: (0..24)
                .map(|i| Sale {
                    id: i,
                    region: i % 4,
                    customer: i % 6,
                    note: format!("memo{:02}q", i),
                    amount: UNIT << i,
                    code: if i == 23 {
                        "Zulucode".into()
                    } else {
                        format!("{}", 700 + i)
                    },
                })
                .collect(),
            hides: HIDES,
        }
    }

    /// The rows `role` keeps, from the role's own words: a filter on one side of a relationship
    /// keeps the facts of its rows; the customers' relationship filters back.
    fn seen(&self, role: Role) -> Seen {
        let all = |n: usize| (0..u32::try_from(n).unwrap()).collect::<BTreeSet<u32>>();
        let mut regions = all(self.regions.len());
        let mut customers = all(self.customers.len());
        match role {
            Role::Dimension | Role::Objects => {
                regions.retain(|k| self.regions[*k as usize].name == "Nordane")
            }
            Role::User => regions.retain(|k| self.regions[*k as usize].manager == "u-user"),
            Role::BothWays => customers.retain(|k| self.customers[*k as usize].segment == "Gold"),
            Role::Failing => {
                regions.clear();
                customers.clear();
            }
            Role::Facts => {}
        }
        let kept: Vec<&Sale> = self
            .sales
            .iter()
            .filter(|s| regions.contains(&s.region) && customers.contains(&s.customer))
            .filter(|s| role != Role::Facts || s.id < 3)
            .collect();
        customers.retain(|k| kept.iter().any(|s| s.customer == *k));
        Seen {
            sales: kept.iter().map(|s| s.id).collect(),
            regions,
            customers,
        }
    }

    /// The same rows for `role`, among others: every text and amount it does not see is another,
    /// and there is one hidden sale more.
    fn other(&self, role: Role) -> World {
        let seen = self.seen(role);
        let swap = |s: &str| format!("{}x", s.chars().rev().collect::<String>());
        let mut w = World {
            regions: self.regions.clone(),
            customers: self.customers.clone(),
            sales: self.sales.clone(),
            hides: if role == Role::Objects { OTHERS } else { HIDES },
        };
        for r in w.regions.iter_mut().filter(|r| !seen.regions.contains(&r.key)) {
            r.name = swap(&r.name);
            r.manager = swap(&r.manager);
        }
        for c in w
            .customers
            .iter_mut()
            .filter(|c| !seen.customers.contains(&c.key))
        {
            c.name = swap(&c.name);
            c.margin = swap(&c.margin);
            // the other segment is hidden too, where the role is on the segments
            if role == Role::BothWays {
                c.segment = swap(&c.segment);
            }
        }
        for s in w.sales.iter_mut().filter(|s| !seen.sales.contains(&s.id)) {
            s.note = swap(&s.note);
            s.amount *= 3;
            if s.code.starts_with('Z') {
                s.code = swap(&s.code);
            }
        }
        let last = w
            .sales
            .iter()
            .rfind(|s| !seen.sales.contains(&s.id))
            .unwrap()
            .clone();
        w.sales.push(Sale {
            id: 24,
            note: "memo24q".into(),
            code: "724".into(),
            ..last
        });
        w
    }

    /// Every text of the rows, of both worlds' hidden ones too, that `role` sees nowhere.
    fn unseen_texts(&self, role: Role) -> Vec<String> {
        let seen = self.seen(role);
        let other = self.other(role);
        let mut out = Vec::new();
        for w in [self, &other] {
            for r in w.regions.iter().filter(|r| !seen.regions.contains(&r.key)) {
                out.extend([r.name.clone(), r.manager.clone()]);
            }
            for c in w.customers.iter().filter(|c| !seen.customers.contains(&c.key)) {
                out.extend([c.name.clone(), c.margin.clone()]);
                if role == Role::BothWays {
                    out.push(c.segment.clone());
                }
            }
            for s in w.sales.iter().filter(|s| !seen.sales.contains(&s.id)) {
                out.push(s.note.clone());
                if s.code.to_lowercase().contains("zulu") || s.code.contains("uluZ") {
                    out.push(s.code.clone());
                }
            }
        }
        if role == Role::Objects {
            for h in [HIDES, OTHERS] {
                out.extend([h.table, h.pay, h.column, h.measure, h.pick].map(str::to_string));
            }
            out.extend(["margin-", "Quillfee"].map(str::to_string));
        }
        out
    }

    /// The amount `role` sees in all.
    fn total(&self, role: Role) -> u64 {
        let seen = self.seen(role);
        self.sales
            .iter()
            .filter(|s| seen.sales.contains(&s.id))
            .map(|s| s.amount)
            .sum()
    }

    /// The model: tables of M literals, relationships, a calculated column and table, measures and
    /// the roles.
    fn model(&self) -> Value {
        let h = self.hides;
        let table = |name: &str, cols: &[(&str, &str)], rows: Vec<String>| {
            let names: Vec<String> = cols.iter().map(|(c, _)| format!("\"{c}\"")).collect();
            let columns: Vec<Value> = cols
                .iter()
                .map(|(c, t)| json!({"name": c, "dataType": t, "sourceColumn": c}))
                .collect();
            json!({"name": name, "columns": columns, "partitions": [{"name": name, "mode": "import",
                "source": {"type": "m",
                    "expression": format!("#table({{{}}}, {{{}}})", names.join(", "), rows.join(", "))}}]})
        };
        let regions = self
            .regions
            .iter()
            .map(|r| format!("{{{}, \"{}\", \"{}\"}}", r.key, r.name, r.manager))
            .collect();
        let customers = self
            .customers
            .iter()
            .map(|c| {
                format!(
                    "{{{}, \"{}\", \"{}\", \"{}\"}}",
                    c.key, c.name, c.segment, c.margin
                )
            })
            .collect();
        let mut segments: Vec<String> = self
            .customers
            .iter()
            .map(|c| format!("{{\"{}\"}}", c.segment))
            .collect();
        segments.dedup();
        let sales = self
            .sales
            .iter()
            .map(|s| {
                format!(
                    "{{{}, {}, {}, \"{}\", {}, \"{}\"}}",
                    s.id, s.region, s.customer, s.note, s.amount, s.code
                )
            })
            .collect();
        let mut sale = table(
            "Sales",
            &[
                ("Id", "int64"),
                ("RegionKey", "int64"),
                ("CustomerKey", "int64"),
                ("Note", "string"),
                ("Amount", "double"),
                ("Code", "string"),
            ],
            sales,
        );
        sale["columns"].as_array_mut().unwrap().push(json!({
            "type": "calculated", "name": "Tagged", "dataType": "string",
            "expression": "Sales[Note] & \"-\" & RELATED(Region[Region])"}));
        sale["measures"] = json!([
            {"name": "Total", "expression": "SUM(Sales[Amount])", "formatString": "#,0"},
            {"name": "Sales Count", "expression": "COUNTROWS(Sales)"},
            {"name": "Notes", "expression": "CONCATENATEX(ALL(Sales), Sales[Note], \",\")"},
            {"name": "Title", "expression": "\"For \" & CONCATENATEX(ALL(Region), Region[Region], \"/\")"},
        ]);
        let mut customer = table(
            "Customer",
            &[
                ("CustomerKey", "int64"),
                ("Customer", "string"),
                ("Segment", "string"),
                (h.column, "string"),
            ],
            customers,
        );
        customer["measures"] =
            json!([{"name": h.measure, "expression": format!("MAX(Customer[{}])", h.column)}]);
        let filter = |t: &str, f: &str| json!({"name": t, "filterExpression": f});
        json!({"name": "Unseen", "compatibilityLevel": 1605, "model": {
            "culture": "en-US",
            "discourageImplicitMeasures": false,
            "tables": [
                table("Region", &[("RegionKey", "int64"), ("Region", "string"), ("Manager", "string")], regions),
                customer,
                table("Segment", &[("Segment", "string")], segments),
                sale,
                table(h.table, &[("Person", "string"), (h.pay, "int64")],
                      vec!["{\"Quillfee\", 4242}".into()]),
            ],
            "relationships": [
                {"name": "r1", "fromTable": "Sales", "fromColumn": "RegionKey",
                 "toTable": "Region", "toColumn": "RegionKey"},
                {"name": "r2", "fromTable": "Sales", "fromColumn": "CustomerKey",
                 "toTable": "Customer", "toColumn": "CustomerKey",
                 "crossFilteringBehavior": "bothDirections",
                 "securityFilteringBehavior": "bothDirections"},
                {"name": "r3", "fromTable": "Customer", "fromColumn": "Segment",
                 "toTable": "Segment", "toColumn": "Segment"},
            ],
            "roles": [
                {"name": "ByRegion", "modelPermission": "read",
                 "tablePermissions": [filter("Region", "[Region] = \"Nordane\"")]},
                {"name": "ByFacts", "modelPermission": "read",
                 "tablePermissions": [filter("Sales", "[Id] < 3")]},
                {"name": "ByUser", "modelPermission": "read",
                 "tablePermissions": [filter("Region", "[Manager] = USERPRINCIPALNAME()")]},
                {"name": "ByCustomer", "modelPermission": "read",
                 "tablePermissions": [filter("Segment", "[Segment] = \"Gold\"")]},
                {"name": "NoPay", "modelPermission": "read", "tablePermissions": [
                    filter("Region", "[Region] = \"Nordane\""),
                    {"name": h.table, "metadataPermission": "none"},
                    {"name": "Customer", "columnPermissions": [
                        {"name": h.column, "metadataPermission": "none"}]},
                ]},
                {"name": "Broken", "modelPermission": "read",
                 "tablePermissions": [filter("Sales", "VALUE([Code]) > 0")]},
            ],
        }})
    }
}

/// The visuals of the report, by a name of the test's.
#[derive(Default)]
struct Names(Vec<(&'static str, &'static str, String)>);

impl Names {
    fn of(&self, name: &str) -> (&'static str, &str) {
        let (p, _, v) = self.0.iter().find(|x| x.1 == name).unwrap();
        (p, v)
    }
}

/// The report's names of the objects a role hides.
struct HiddenFields {
    column: String,
    measure: String,
    pick: String,
    person: String,
    pay: String,
}

impl HiddenFields {
    fn of(h: Hides) -> HiddenFields {
        HiddenFields {
            column: format!("Customer[{}]", h.column),
            measure: format!("[{}]", h.measure),
            pick: format!("{}[{}]", h.pick, h.pick),
            person: format!("{}[Person]", h.table),
            pay: format!("Sum({}[{}])", h.table, h.pay),
        }
    }
}

/// Opens the world's model as the editor, adds the report and saves it as `file`.
fn build(a: SocketAddr, dir: &TempDir, ed: &str, w: &World, file: &str) -> Names {
    // the fields only some roles see
    let hidden = HiddenFields::of(w.hides);
    let bim = dir.path().join("a").join("unseen.bim");
    std::fs::write(&bim, w.model().to_string()).unwrap();
    run(a, ed, "file.open", json!({"path": "unseen.bim"}));
    for (id, p) in [
        ("calculation_group.add", json!({"name": "Calc"})),
        (
            "calculation_item.add",
            json!({"group": "Calc", "name": "Everywhere",
                   "expression": "CALCULATE(SELECTEDMEASURE(), REMOVEFILTERS())"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
        ("page.add", json!({"display_name": "Detail"})),
        ("page.add", json!({"display_name": "Tip"})),
        ("page.add", json!({"display_name": "Kept"})),
        (
            "parameter.fields",
            json!({"name": "Pick", "fields": ["Region[Region]", "Customer[Customer]"], "add_slicer": false}),
        ),
        (
            "parameter.fields",
            json!({"name": w.hides.pick, "fields": [hidden.column, "Region[Region]"], "add_slicer": false}),
        ),
    ] {
        run(a, ed, id, p);
    }
    let mut names = Names::default();
    let mut add = |page: &'static str, name: &'static str, ty: &str, fields: &[(&str, &str)]| {
        // side by side: a visual over another is an issue that names it
        let n = names.0.len();
        let (x, y) = (n % 4 * 310, n / 4 * 170);
        let fields: Vec<Value> = fields
            .iter()
            .map(|(r, f)| json!({"role": r, "field": f}))
            .collect();
        let v = run(
            a,
            ed,
            "visual.add",
            json!({"page": page, "visual_type": ty, "x": x, "y": y, "width": 300, "height": 160, "fields": fields}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string();
        names.0.push((page, name, v));
    };
    add("Main", "slicer", "slicer", &[("Values", "Region[Region]")]);
    add("Main", "card", "card", &[("Values", "[Total]")]);
    add("Main", "notes", "card", &[("Values", "[Notes]")]);
    add(
        "Main",
        "chart",
        "clusteredColumnChart",
        &[
            ("Category", "Region[Region]"),
            ("Category", "Sales[Note]"),
            ("Y", "[Total]"),
        ],
    );
    add(
        "Main",
        "table",
        "tableEx",
        &[
            ("Values", "Region[Region]"),
            ("Values", "Customer[Customer]"),
            ("Values", "Sales[Note]"),
            ("Values", "Sales[Tagged]"),
            ("Values", "Sum(Sales[Amount])"),
            ("Values", "[Sales Count]"),
        ],
    );
    add(
        "Main",
        "matrix",
        "pivotTable",
        &[
            ("Rows", "Customer[Customer]"),
            ("Columns", "Region[Region]"),
            ("Values", "[Total]"),
        ],
    );
    add(
        "Main",
        "nested",
        "pivotTable",
        &[
            ("Rows", "Region[Region]"),
            ("Rows", "Sales[Note]"),
            ("Values", "[Total]"),
        ],
    );
    add("Main", "customers", "slicer", &[("Values", "Customer[Customer]")]);
    add(
        "Main",
        "group",
        "tableEx",
        &[("Values", "Calc[Name]"), ("Values", "[Total]")],
    );
    add(
        "Main",
        "picked",
        "tableEx",
        &[("Values", "Pick[Pick]"), ("Values", "[Total]")],
    );
    add(
        "Main",
        "hidpicked",
        "tableEx",
        &[("Values", &hidden.pick), ("Values", "[Total]")],
    );
    add(
        "Main",
        "margin",
        "tableEx",
        &[("Values", &hidden.column), ("Values", &hidden.measure)],
    );
    add(
        "Main",
        "payroll",
        "tableEx",
        &[("Values", &hidden.person), ("Values", &hidden.pay)],
    );
    add(
        "Detail",
        "detail",
        "tableEx",
        &[("Values", "Sales[Note]"), ("Values", "[Total]")],
    );
    add("Tip", "tip", "card", &[("Values", "[Total]")]);
    add(
        "Kept",
        "kept",
        "tableEx",
        &[("Values", "Region[Region]"), ("Values", "[Total]")],
    );
    // what an author writes of rows a reader may not see: a filter's values, a picked item
    let (r1, r3) = (w.regions[1].name.clone(), w.regions[3].name.clone());
    let (chart, slicer) = (names.of("chart").1.to_string(), names.of("slicer").1.to_string());
    for (id, p) in [
        (
            "page.set_type",
            json!({"page": "Detail", "type": "drillthrough", "fields": ["Region[Region]"]}),
        ),
        (
            "page.set_type",
            json!({"page": "Tip", "type": "tooltip", "fields": ["Region[Region]"]}),
        ),
        (
            "visual.tooltip_page",
            json!({"page": "Main", "visual": chart, "tooltip_page": "Tip"}),
        ),
        (
            "visual.conditional",
            json!({"page": "Main", "visual": names.of("table").1, "target": "title_text",
                   "rule": {"field_value": {"field": "[Title]"}}}),
        ),
        (
            "report.filter",
            json!({"field": "Region[Region]", "in": w.regions.iter().map(|r| &r.name).collect::<Vec<_>>()}),
        ),
        (
            "page.filter",
            json!({"page": "Kept", "field": "Sales[Note]", "not_in": [w.sales[23].note]}),
        ),
        (
            "page.filter",
            json!({"page": "Kept", "field": "Sales[Amount]", "not_in": [w.sales[23].amount, w.sales[22].amount]}),
        ),
        (
            "page.filter",
            json!({"page": "Kept", "field": "Customer[Customer]",
                   "conditions": [{"op": "not_contains", "value": w.customers[3].name},
                                  {"op": "<>", "value": w.customers[5].name}], "logic": "and"}),
        ),
        (
            "visual.exclude",
            json!({"page": "Main", "visual": names.of("matrix").1, "points": [[{"c": 0, "v": w.customers[3].name}]]}),
        ),
        (
            "visual.expand",
            json!({"page": "Main", "visual": names.of("nested").1, "path": [r1]}),
        ),
        (
            "visual.series",
            json!({"page": "Main", "visual": chart, "target": {"field": "Region[Region]", "value": r3}, "color": "#112233"}),
        ),
        (
            "page.filter",
            json!({"page": "Kept", "field": "Region[Region]", "not_in": [r3]}),
        ),
        (
            "view.interact",
            json!({"action": "slicer_set", "page": "Main", "visual": slicer, "values": [w.regions[0].name, r1]}),
        ),
        (
            "view.interact",
            json!({"action": "select", "page": "Main", "visual": names.of("nested").1, "point": [{"c": 0, "v": r1}]}),
        ),
        // a bookmark holds the page shown: one of the filtered page, one of the page clicked in
        ("view.interact", json!({"action": "page", "page": "Kept"})),
        ("bookmark.capture", json!({"display_name": "Marked kept"})),
        ("view.interact", json!({"action": "page", "page": "Main"})),
        ("bookmark.capture", json!({"display_name": "Marked"})),
        (
            "report.settings",
            json!({"export_data": "AllowSummarizedAndUnderlying"}),
        ),
        ("view.interact", json!({"action": "reset"})),
        ("file.save_as", json!({"path": file})),
    ] {
        run(a, ed, id, p);
    }
    names
}

/// The server's configuration: the editor, and a reader held to each role (`u-user` signs in as
/// the User role's reader), by token and by embed token.
fn unseen_config(ed: &str, readers: &[(Role, String)]) -> HttpConfig {
    let mut c = AuthConfig::default();
    let entry = |name: &str, t: &str| entry_json(name, &tokens::hash_token(t).unwrap(), &[], &[]);
    let mut entries = vec![entry("ed", ed)];
    let mut acl = vec![json!({"subject": "token:ed", "workspaces": ["a"], "access": "editor"})];
    for (role, t) in readers {
        let name = if *role == Role::User {
            "u-user".to_string()
        } else {
            format!("t-{}", role.name())
        };
        entries.push(entry(&name, t));
        acl.push(
            json!({"subject": format!("token:{name}"), "workspaces": ["a"], "access": "reader",
                        "model_roles": [role.name()]}),
        );
    }
    c.add_tokens(tokens::parse(&Value::Array(entries)).unwrap())
        .unwrap();
    c.merge_json(&json!({"acl": acl}), std::path::Path::new("."))
        .unwrap();
    c.embed_key = Some(EmbedKey::new(SECRET).unwrap());
    HttpConfig {
        auth: Some(Arc::new(Authenticator::new(c).unwrap())),
        ..HttpConfig::default()
    }
}

/// The session an embed token of `role` opens on `file`.
fn embedded(a: SocketAddr, file: &str, role: Role) -> (String, Page) {
    let token = embed::issue(
        &EmbedKey::new(SECRET).unwrap(),
        &EmbedRequest {
            workspace: "a".into(),
            file: file.into(),
            roles: vec![role.name().into()],
            user: (role == Role::User).then(|| "u-user".into()),
            custom_data: None,
            exports: embed::Exports::from_names(["data", "pdf"]).unwrap(),
            ttl_secs: 3600,
        },
    )
    .unwrap()
    .token;
    let auth = bearer(&token);
    (auth, super::embed::embed_view(a, &token))
}

/// The questions of one reader and their answers, as text.
struct Asked<'a> {
    a: SocketAddr,
    auth: String,
    p: Page,
    names: &'a Names,
    out: Vec<(String, String)>,
}

/// `v` without what differs from one run to the next: times, ids of downloads and pictures,
/// numbers of changes.
fn steady(v: &mut Value) {
    match v {
        Value::Object(o) => {
            for k in [
                "elapsed_ms",
                "ms",
                "total_ms",
                "storage_ms",
                "evaluation_ms",
                "download",
                "asset",
                "revision",
                "seq",
                "generation",
                "session",
                "generated_at",
                "data_generation",
            ] {
                o.remove(k);
            }
            // (a PBIX says when its objects were written)
            o.retain(|k, _| !k.ends_with("Time]"));
            o.values_mut().for_each(steady);
        }
        Value::Array(l) => l.iter_mut().for_each(steady),
        _ => {}
    }
}

impl Asked<'_> {
    fn note(&mut self, what: &str, status: u16, body: &[u8]) {
        let text = match serde_json::from_slice::<Value>(body) {
            Ok(mut v) => {
                steady(&mut v);
                v.to_string()
            }
            Err(_) => String::from_utf8_lossy(body).into_owned(),
        };
        self.out.push((what.to_string(), format!("{status} {text}")));
    }

    fn act(&mut self, action: Value) -> Value {
        let r = interact(self.a, &self.auth, &self.p, &action);
        // (what was asked is not an answer)
        self.note(&format!("{action}"), r.status, &r.body);
        r.json()
    }

    fn on(&mut self, name: &str, mut action: Value) -> Value {
        let (page, v) = self.names.of(name);
        action["page"] = json!(page);
        action["visual"] = json!(v);
        self.act(action)
    }

    /// The snapshot once every visual of the page shown has its data.
    fn look(&mut self, what: &str) -> Value {
        let mut snap = Value::Null;
        for _ in 0..200 {
            snap = state(self.a, &self.auth, &self.p);
            if !snap.to_string().contains("\"pending\":true") {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        // a PBIX lists the visuals of a page by their names, drawn at random
        for p in snap["report"]["pages"].as_array_mut().into_iter().flatten() {
            if let Some(list) = p["visuals"].as_array_mut() {
                list.sort_by_key(|v| self.names.0.iter().position(|n| v["name"] == n.2));
            }
        }
        let mut kept = snap.clone();
        steady(&mut kept);
        self.out
            .push((format!("snapshot: {what}"), format!("200 {kept}")));
        snap
    }

    fn export(&mut self, name: &str, action: Value) {
        let r = if name.is_empty() {
            self.act(action.clone())
        } else {
            self.on(name, action.clone())
        };
        let Some(url) = r["result"]["download"].as_str() else {
            return;
        };
        let f = fetch_export(self.a, &self.auth, &self.p, url);
        let text = if f.body.starts_with(b"%PDF-") {
            let info = bicraft_render::pdf_read::inspect(&f.body).unwrap();
            info.pages
                .iter()
                .map(|p| format!("{}\n{}\n", p.text, p.untagged_text))
                .collect()
        } else if f.body.starts_with(b"PK") {
            zip_entries(&f.body)
                .iter()
                .filter(|(n, _)| !n.starts_with("docProps"))
                .map(|(n, b)| format!("{n}\n{}\n", String::from_utf8_lossy(b)))
                .collect()
        } else if f.body.starts_with(b"\x89PNG") {
            // the drawn page, byte for byte
            let mut h = std::hash::DefaultHasher::new();
            f.body.hash(&mut h);
            format!("PNG {:x}", h.finish())
        } else {
            f.text()
        };
        self.out.push((format!("file of {name} {action}"), text));
    }

    fn dax(&mut self, q: &str) -> Value {
        self.call("evaluate_dax_query", json!({"query": q, "detail": true}))
    }

    fn call(&mut self, tool: &str, args: Value) -> Value {
        let r = call_as(self.a, &self.auth, tool, args.clone());
        let mut v = r["structuredContent"].clone();
        steady(&mut v);
        self.out.push((format!("{tool} {args}"), v.to_string()));
        v
    }
}

/// Texts of rows some role hides, as a reader who guesses would write them.
const GUESSES: [&str; 3] = ["sudelle", "NORDANE", "estrange"];

/// Everything the page sends, from one view.
fn ask_page(x: &mut Asked<'_>) {
    x.look("first");
    for page in ["Main", "Detail", "Tip", "Kept"] {
        x.act(json!({"action": "page", "page": page}));
        x.look(page);
    }
    x.act(json!({"action": "page", "page": "Main"}));
    let names: Vec<&str> = x.names.0.iter().map(|n| n.1).collect();
    for name in &names {
        for q in [
            json!({"action": "rows"}),
            json!({"action": "rows", "offset": 1, "limit": 2}),
            json!({"action": "rows", "offset": 500}),
            json!({"action": "rows", "as_table": true}),
            json!({"action": "rows", "search": "e"}),
            json!({"action": "rows", "search": "sudelle"}),
            json!({"action": "records"}),
        ] {
            x.on(name, q);
        }
        for q in [
            json!({"action": "export_data", "format": "csv"}),
            json!({"action": "export_data", "format": "xlsx"}),
            json!({"action": "export_data", "format": "csv", "kind": "underlying"}),
            json!({"action": "export_data", "format": "xlsx", "kind": "current_layout"}),
        ] {
            x.export(name, q);
        }
    }
    for pages in ["all", "current"] {
        x.export("", json!({"action": "export_pdf", "pages": pages}));
        x.export("", json!({"action": "print", "pages": pages, "hidden": true}));
    }
    x.export("", json!({"action": "export_png", "page": "Main"}));
    for guess in GUESSES {
        let point = json!([{"c": 0, "v": guess}]);
        for q in [
            json!({"action": "records", "point": point}),
            json!({"action": "tooltip", "point": point}),
            json!({"action": "select", "point": point}),
            json!({"action": "drill_down", "point": point}),
        ] {
            x.on("chart", q);
            x.look(&format!("chart {guess}"));
        }
        x.act(json!({"action": "reset"}));
        let through = json!({"action": "drillthrough", "point": point, "target": "Detail"});
        x.on("chart", through);
        x.look(&format!("through {guess}"));
        x.act(json!({"action": "back"}));
        for q in [
            json!({"action": "slicer_set", "values": [guess]}),
            json!({"action": "slicer_text", "text": guess}),
            json!({"action": "slicer_toggle", "value": guess, "ctrl": true}),
        ] {
            x.on("slicer", q);
            x.look(&format!("slicer {guess}"));
        }
        for q in [
            json!({"action": "filter", "field": "Region[Region]", "in": [guess]}),
            json!({"action": "filter", "field": "Region[Region]", "op": "contains", "value": guess}),
            json!({"action": "filter", "field": "Sales[Note]", "top": 2, "by": "[Total]"}),
            json!({"action": "filter", "field": "[Total]", "op": ">", "value": 5}),
        ] {
            x.on("table", q);
            x.look(&format!("filter {guess}"));
        }
        x.act(json!({"action": "reset"}));
    }
    // objects a role hides, by their names: whether they are there is not said
    for (field, bare) in [
        ("Customer[Margin]", "Margin"),
        ("[Zuschlag]", "Zuschlag"),
        ("Payroll[Salary]", "Salary"),
    ] {
        for q in [
            json!({"action": "records", "measure": bare}),
            json!({"action": "sort", "field": field}),
            json!({"action": "filter", "field": field, "in": ["margin-Dulcimer"]}),
            json!({"action": "filter", "field": "Sales[Note]", "top": 1, "by": field}),
        ] {
            x.on("table", q);
        }
        x.look(&format!("by {field}"));
        x.act(json!({"action": "filter", "field": field, "in": ["margin-Dulcimer"]}));
        x.look(&format!("all by {field}"));
        x.act(json!({"action": "reset"}));
    }
    x.act(json!({"action": "bookmark", "bookmark": "Marked kept"}));
    x.look("bookmark of the filtered page");
    x.act(json!({"action": "page", "page": "Main"}));
    x.act(json!({"action": "bookmark", "bookmark": "Marked"}));
    x.look("bookmark");
    x.on(
        "slicer",
        json!({"action": "slicer_toggle", "value": "Nordane", "ctrl": true}),
    );
    x.look("bookmark, one item more");
    x.act(json!({"action": "reset"}));
    x.on("nested", json!({"action": "matrix_expand", "all": true}));
    x.on(
        "table",
        json!({"action": "sort", "field": "Sales[Note]", "direction": "desc"}),
    );
    x.on("card", json!({"action": "focus"}));
    x.on("chart", json!({"action": "show_table"}));
    x.on("chart", json!({"action": "key_influencers", "mode": "estimate"}));
    x.look("table shown");
    x.act(json!({"action": "reset"}));
    for route in ["api/drawn/0", "api/contrast/0", "api/contrast/3"] {
        let r = request(
            x.a,
            "GET",
            &format!("/w/a/view/{route}?v={}", x.p.vid),
            &x.auth,
            b"",
        );
        x.note(route, r.status, &r.body);
    }
}

/// What a reader asks over MCP: queries, statistics, metadata, rows.
fn ask_mcp(x: &mut Asked<'_>) {
    let queries = include_str!("unseen_queries.txt");
    for q in queries.split("\n---\n").map(str::trim).filter(|q| !q.is_empty()) {
        x.dax(q);
    }
    for t in [
        "Region", "Customer", "Segment", "Sales", "Payroll", "Pick", "Hidpick", "Calc", "Payrolls",
    ] {
        for q in [
            json!({"table": t}),
            json!({"table": t, "offset": 1, "limit": 1}),
            json!({"table": t, "offset": 9000}),
        ] {
            x.call("run_command", json!({"command": "table.rows", "params": q}));
        }
    }
    for (t, c, v) in [
        ("Region", "Region", "sudelle"),
        ("Customer", "Margin", "margin-Dulcimer"),
        ("Customer", "Customer", "dulcimer"),
        ("Sales", "Note", "memo07q"),
        ("Sales", "Tagged", "sudelle"),
    ] {
        for q in [
            json!({"table": t, "filter": [{"column": c, "op": "contains", "value": v}]}),
            json!({"table": t, "filter": [{"column": c, "values": [v]}]}),
            json!({"table": t, "filter": [{"column": c, "op": "not_blank"}], "sort": {"column": c}}),
        ] {
            x.call("run_command", json!({"command": "table.rows", "params": q}));
        }
    }
    for (page, _, v) in &x.names.0 {
        for id in ["visual.rows", "visual.records", "visual.export_data"] {
            let r = call_as(
                x.a,
                &x.auth,
                "run_command",
                json!({"command": id, "params": {"page": page, "visual": v}}),
            );
            let mut v = r["structuredContent"].clone();
            steady(&mut v);
            x.out.push((format!("MCP {id} {page}"), v.to_string()));
        }
    }
    x.call("list_commands", json!({}));
}

/// The numbers of a text: digits, with the separators of a format (`1,234`), not a CSV's.
fn numbers(text: &str) -> Vec<f64> {
    let mut out = Vec::new();
    let mut at = String::new();
    let mut end = |at: &mut String| {
        let t = at.trim_end_matches([',', '.']);
        let whole = t.split('.').next().unwrap_or_default();
        let grouped = whole.split(',').next().is_some_and(|g| g.len() <= 3)
            && whole.split(',').skip(1).all(|g| g.len() == 3);
        let joined = t.replace(',', "");
        let parts = if grouped {
            vec![joined.as_str()]
        } else {
            t.split(',').collect()
        };
        out.extend(parts.iter().filter_map(|t| t.parse::<f64>().ok()));
        at.clear();
    };
    for c in text.chars() {
        if c.is_ascii_digit() || (matches!(c, ',' | '.') && !at.is_empty()) {
            at.push(c);
        } else if !at.is_empty() {
            end(&mut at);
        }
    }
    end(&mut at);
    out
}

/// The sum of amounts `n` is, when it counts a sale `seen` does not have.
fn counts_unseen(n: f64, seen: &Seen) -> bool {
    if n < UNIT as f64 || n.fract() != 0.0 || n > 9e15 {
        return false;
    }
    let n = n as u64;
    let visible: u64 = seen.sales.iter().map(|i| 1u64 << i).sum();
    n.is_multiple_of(UNIT) && (n / UNIT) & !visible != 0
}

/// What is wrong with the answers `out` of a reader of `role`.
fn leaks(w: &World, role: Role, out: &[(String, String)]) -> Vec<String> {
    let unseen = w.unseen_texts(role);
    let seen = w.seen(role);
    let mut bad = Vec::new();
    for (what, text) in out {
        // a guess sent is given back as it was written
        let mut hits: Vec<String> = unseen
            .iter()
            .filter(|u| text.contains(u.as_str()) && !what.contains(u.as_str()))
            // (the page's own script has a word or two of them)
            .filter(|u| what != "the page" || u.len() > 9)
            .cloned()
            .collect();
        // (an average is no sum: the two worlds check those)
        let sums = if what.contains("AVERAGE(") { "" } else { text };
        hits.extend(
            numbers(sums)
                .iter()
                .filter(|n| counts_unseen(**n, &seen))
                .map(|n| format!("the sum {n}")),
        );
        if !hits.is_empty() {
            hits.truncate(4);
            let at = text.find(hits[0].as_str()).unwrap_or(0);
            let from = text.floor_char_boundary(at.saturating_sub(120));
            let to = text.ceil_char_boundary((at + 120).min(text.len()));
            bad.push(format!("{role:?} {what}: {hits:?} in …{}…", &text[from..to]));
        }
    }
    bad
}

/// The answers that differ between two worlds the reader cannot tell apart.
fn differ(role: Role, one: &[(String, String)], two: &[(String, String)]) -> Vec<String> {
    assert_eq!(one.len(), two.len(), "{role:?}");
    let mut bad = Vec::new();
    for ((what, a), (_, b)) in one.iter().zip(two) {
        if a != b {
            let at = a
                .bytes()
                .zip(b.bytes())
                .position(|(x, y)| x != y)
                .unwrap_or(a.len().min(b.len()));
            let cut = |t: &str| {
                let from = t.floor_char_boundary(at.saturating_sub(100).min(t.len()));
                let to = t.ceil_char_boundary((at + 100).min(t.len()));
                t[from..to].to_string()
            };
            bad.push(format!("{role:?} {what}:\n    {}\n    {}", cut(a), cut(b)));
        }
    }
    bad
}

/// The answers of `role`'s reader, by its page, its MCP calls and its frame.
fn answers(w: &World, role: Role, file: &str) -> Vec<(String, String)> {
    let ed = tokens::generate().unwrap();
    let readers: Vec<(Role, String)> = ROLES.iter().map(|r| (*r, tokens::generate().unwrap())).collect();
    let dir = workspace(&format!("unseen-{}", role.name()));
    let server = start(&dir, unseen_config(&ed, &readers));
    let a = server.addr();
    let names = build(a, &dir, &ed, w, file);
    // the editor's answers are kept by the session first, whole
    let edh = bearer(&ed);
    let pe = page(a, &edh);
    let whole: u64 = w.sales.iter().map(|s| s.amount).sum();
    let card_of = |auth: &str, p: &Page| card(a, auth, p, names.of("card").1);
    assert_eq!(card_of(&edh, &pe).as_f64(), Some(whole as f64));
    // and those of the other readers
    for (r, t) in readers.iter().filter(|x| x.0 != role && x.0 != Role::Failing) {
        let auth = bearer(t);
        let v = card_of(&auth, &page(a, &auth));
        // the same report, other rows: what the test's own evaluator says
        assert_eq!(v.as_f64().unwrap_or(0.0), w.total(*r) as f64, "{r:?}");
    }
    let token = &readers.iter().find(|x| x.0 == role).unwrap().1;
    let auth = bearer(token);
    let html = request(a, "GET", "/w/a/view/?ui=html", &auth, b"").text();
    let mut x = Asked {
        a,
        p: page(a, &auth),
        auth,
        names: &names,
        out: Vec::new(),
    };
    let hide = [
        meta(&html, "bicraft-view-id"),
        meta(&html, "bicraft-interact-token"),
    ];
    let html = hide.iter().fold(html, |t, h| t.replace(h.as_str(), ""));
    x.out.push(("the page".into(), html.replace(&format!("{a}"), "")));
    ask_page(&mut x);
    ask_mcp(&mut x);
    let mut out = x.out;
    let (auth, p) = embedded(a, file, role);
    let mut x = Asked {
        a,
        auth,
        p,
        names: &names,
        out: Vec::new(),
    };
    ask_page(&mut x);
    out.extend(x.out.into_iter().map(|(w, t)| (format!("frame: {w}"), t)));
    // the names of visuals, pages and bookmarks are drawn at random
    for (q, t) in &mut out {
        for (i, (_, _, v)) in names.0.iter().enumerate() {
            *t = t.replace(v.as_str(), &format!("visual{i}"));
            *q = q.replace(v.as_str(), &format!("visual{i}"));
        }
        *t = without_ids(t);
        *q = without_ids(q);
    }
    out
}

/// `t` with `id` for each run of 20 hexadecimal digits or more, hyphens aside.
fn without_ids(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut run = String::new();
    for c in t.chars().chain(['\n']) {
        if c.is_ascii_hexdigit() || (c == '-' && !run.is_empty()) {
            run.push(c);
            continue;
        }
        out.push_str(if run.len() >= 20 { "id" } else { &run });
        run.clear();
        out.push(c);
    }
    // (the line's end put after the last run)
    out.pop();
    out
}

fn no_row_is_seen(role: Role, file: &str) {
    let w = World::new();
    let other = w.other(role);
    // (each on a server of its own)
    let (mut one, mut two) = std::thread::scope(|s| {
        let two = s.spawn(|| answers(&other, role, file));
        (answers(&w, role, file), two.join().unwrap())
    });
    let mut bad = leaks(&w, role, &one);
    bad.extend(leaks(&w, role, &two));
    if role == Role::Failing {
        // without data an export draws made-up values, from the visuals' random names
        for t in [&mut one, &mut two] {
            t.retain(|(q, _)| {
                !["export_pdf", "export_png", "print"]
                    .iter()
                    .any(|x| q.contains(x))
            });
        }
    }
    bad.extend(differ(role, &one, &two));
    if role != Role::Failing {
        let own = w.total(role).to_string();
        assert!(one.iter().any(|(_, t)| t.contains(&own)), "nothing was answered");
    }
    assert!(bad.is_empty(), "{} answers:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn dimension_role_over_a_pbip() {
    no_row_is_seen(Role::Dimension, "unseen.pbip");
}

#[test]
fn dimension_role_over_a_pbix() {
    no_row_is_seen(Role::Dimension, "unseen.pbix");
}

#[test]
fn facts_role_over_a_pbix() {
    no_row_is_seen(Role::Facts, "unseen.pbix");
}

#[test]
fn user_role_over_a_pbix() {
    no_row_is_seen(Role::User, "unseen.pbix");
}

#[test]
fn both_ways_role_over_a_pbix() {
    no_row_is_seen(Role::BothWays, "unseen.pbix");
}

#[test]
fn objects_role_over_a_pbip() {
    no_row_is_seen(Role::Objects, "unseen.pbip");
}

#[test]
fn objects_role_over_a_pbix() {
    no_row_is_seen(Role::Objects, "unseen.pbix");
}

#[test]
fn failing_role_over_a_pbix() {
    no_row_is_seen(Role::Failing, "unseen.pbix");
}
