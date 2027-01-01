//! Generated semantic models for the round-trip tests: every object and property
//! `bicraft_model::SemanticModel` holds, typed or in `extra`, with the names and texts of
//! `gen_values.rs`, every enumeration value, properties absent or empty, and objects BIcraft does
//! not know. The property names and shapes are TMSL's, as `docs/formats/tmdl.md` ("Property
//! order") and `docs/formats/metadata-sqlitedb.md` list them. Included with `gen_values.rs` (see
//! there); needs `bicraft-model`.
#![allow(dead_code)]

use bicraft_model::{
    Annotation, Column, DataType, Measure, NamedExpression, Partition, Properties, Relationship, Role,
    SemanticModel, Table, TablePermission,
};
use serde_json::{Value, json};

use super::gen_values::{
    self, Rng, exact_name, expression, fresh_name, json_value, name, number, tag, text, unknown_key,
};

/// What a generated model may hold.
#[derive(Debug, Clone, Copy)]
pub struct Shape {
    /// Properties and objects BIcraft does not know.
    pub unknown: bool,
    /// What only JSON can say: keys that are no TMDL keyword, expressions as arrays of lines,
    /// the objects TMDL has no syntax for (`docs/formats/tmdl.md`, "TMSL only").
    pub json: bool,
    /// Only what the `DataModel` of a PBIX built from scratch holds: references that resolve, names
    /// unique for Power BI, no Power BI service object
    /// (`docs/formats/metadata-sqlitedb.md`, `datamodel-fresh.md`).
    pub stored: bool,
}

/// Everything TMSL holds.
pub const TMSL: Shape = Shape {
    unknown: true,
    json: true,
    stored: false,
};
/// Everything TMDL has a form for.
pub const TMDL: Shape = Shape {
    unknown: true,
    json: false,
    stored: false,
};
/// Everything a new `DataModel` holds.
pub const STORED: Shape = Shape {
    unknown: false,
    json: false,
    stored: true,
};

/// The types a stored column has.
pub const STORED_TYPES: &[DataType] = &[
    DataType::String,
    DataType::Int64,
    DataType::Double,
    DataType::Decimal,
    DataType::DateTime,
    DataType::Boolean,
];

pub const DATA_TYPES: &[DataType] = &[
    DataType::Unknown,
    DataType::String,
    DataType::Int64,
    DataType::Double,
    DataType::Decimal,
    DataType::DateTime,
    DataType::Boolean,
    DataType::Binary,
    DataType::Variant,
];

/// The kind of value a property takes.
#[derive(Clone, Copy)]
enum V {
    Bool,
    Int,
    Num,
    Text,
    Tag,
    Expr,
    Of(&'static [&'static str]),
}

type Props = &'static [(&'static str, V)];

const MODES: &[&str] = &["import", "directQuery", "default", "push", "dual", "directLake"];
const DATA_VIEWS: &[&str] = &["full", "sample", "default"];
const INDEXING: &[&str] = &["auto", "explicit", "full", "default"];
const DIRECTIONS: &[&str] = &["oneDirection", "bothDirections", "automatic"];
const GRANULARITIES: &[&str] = &["day", "month", "quarter", "year"];
const PERMISSIONS: &[&str] = &["default", "none", "read"];
const TIME_UNITS: &[&str] = &[
    "year",
    "semester",
    "semesterOfYear",
    "quarter",
    "quarterOfYear",
    "quarterOfSemester",
    "month",
    "monthOfYear",
    "monthOfSemester",
    "monthOfQuarter",
    "week",
    "weekOfYear",
    "weekOfSemester",
    "weekOfQuarter",
    "weekOfMonth",
    "date",
    "dayOfYear",
    "dayOfSemester",
    "dayOfQuarter",
    "dayOfMonth",
    "dayOfWeek",
];

const DATABASE: Props = &[
    ("description", V::Text),
    ("id", V::Tag),
    ("language", V::Int),
    ("storageLocation", V::Text),
    ("readWriteMode", V::Of(&["readWrite", "readOnly"])),
];
const MODEL: Props = &[
    ("storageLocation", V::Text),
    ("defaultMode", V::Of(MODES)),
    ("defaultDataView", V::Of(DATA_VIEWS)),
    ("collation", V::Text),
    (
        "defaultPowerBIDataSourceVersion",
        V::Of(&["powerBI_V1", "powerBI_V2", "powerBI_V3"]),
    ),
    ("forceUniqueNames", V::Bool),
    ("discourageImplicitMeasures", V::Bool),
    ("discourageReportMeasures", V::Bool),
    (
        "dataSourceVariablesOverrideBehavior",
        V::Of(&["disallow", "allow"]),
    ),
    ("dataSourceDefaultMaxConnections", V::Int),
    ("sourceQueryCulture", V::Of(&["en-US", "fr-FR", "ar-SA", ""])),
    ("mAttributes", V::Text),
    ("discourageCompositeModels", V::Bool),
    ("disableAutoExists", V::Int),
    ("maxParallelismPerRefresh", V::Int),
    ("maxParallelismPerQuery", V::Int),
    (
        "directLakeBehavior",
        V::Of(&["automatic", "directLakeOnly", "directQueryOnly"]),
    ),
    (
        "valueFilterBehavior",
        V::Of(&["automatic", "independent", "coalesced"]),
    ),
    (
        "selectionExpressionBehavior",
        V::Of(&["automatic", "visual", "nonVisual"]),
    ),
    (
        "metadataAccessPolicy",
        V::Of(&["inherited", "basic", "calculationDefinitions"]),
    ),
    ("defaultDirectLakeIndexingBehavior", V::Of(INDEXING)),
];
const DATA_ACCESS: Props = &[
    ("fastCombine", V::Bool),
    ("legacyRedirects", V::Bool),
    ("returnErrorValuesAsNull", V::Bool),
];
const AGGREGATION_OPTIONS: Props = &[
    ("queryCoverage", V::Num),
    ("detailTableMinRows", V::Int),
    ("aggregationTableMaxRows", V::Int),
    ("aggregationTableSizeLimit", V::Int),
];
const TABLE: Props = &[
    ("showAsVariationsOnly", V::Bool),
    ("isPrivate", V::Bool),
    ("alternateSourcePrecedence", V::Int),
    ("excludeFromModelRefresh", V::Bool),
    ("sourceLineageTag", V::Tag),
    ("systemManaged", V::Bool),
    ("excludeFromAutomaticAggregations", V::Bool),
    ("directLakeIndexingBehavior", V::Of(INDEXING)),
    ("dataCategory", V::Of(&["Time", "", "Products"])),
];
const COLUMN: Props = &[
    ("isDataTypeInferred", V::Bool),
    ("isUnique", V::Bool),
    ("isKey", V::Bool),
    ("isNullable", V::Bool),
    ("isAvailableInMdx", V::Bool),
    ("keepUniqueRows", V::Bool),
    ("displayOrdinal", V::Int),
    ("sourceProviderType", V::Text),
    ("encodingHint", V::Of(&["default", "hash", "value"])),
    ("sourceLineageTag", V::Tag),
    ("stringIndexingBehavior", V::Of(&["auto", "explicit"])),
    ("fullTextIndexingBehavior", V::Of(&["auto", "explicit"])),
    ("alignment", V::Of(&["default", "left", "right", "center"])),
    ("tableDetailPosition", V::Int),
    ("isDefaultLabel", V::Bool),
    ("isDefaultImage", V::Bool),
    ("isNameInferred", V::Bool),
    ("expressionContext", V::Of(&["default", "userContext"])),
];
const MEASURE: Props = &[
    ("isSimpleMeasure", V::Bool),
    ("sourceLineageTag", V::Tag),
    ("dataCategory", V::Of(&["WebUrl", "ImageUrl", ""])),
];
const KPI: Props = &[
    ("description", V::Text),
    ("targetDescription", V::Text),
    ("targetExpression", V::Expr),
    ("targetFormatString", V::Text),
    ("statusGraphic", V::Text),
    ("statusDescription", V::Text),
    ("statusExpression", V::Expr),
    ("trendGraphic", V::Text),
    ("trendDescription", V::Text),
    ("trendExpression", V::Expr),
];
const HIERARCHY: Props = &[
    ("description", V::Text),
    ("isHidden", V::Bool),
    ("displayFolder", V::Text),
    ("hideMembers", V::Of(&["default", "hideBlankMembers"])),
    ("lineageTag", V::Tag),
    ("sourceLineageTag", V::Tag),
];
const TAGS: Props = &[
    ("description", V::Text),
    ("lineageTag", V::Tag),
    ("sourceLineageTag", V::Tag),
];
const REFRESH_POLICY: Props = &[
    ("mode", V::Of(&["import", "hybrid"])),
    ("rollingWindowGranularity", V::Of(GRANULARITIES)),
    ("rollingWindowPeriods", V::Int),
    ("incrementalGranularity", V::Of(GRANULARITIES)),
    ("incrementalPeriods", V::Int),
    ("incrementalPeriodsOffset", V::Int),
    ("pollingExpression", V::Expr),
    ("sourceExpression", V::Expr),
];
const PARTITION: Props = &[("description", V::Text), ("dataView", V::Of(DATA_VIEWS))];
const RELATIONSHIP: Props = &[
    ("joinOnDateBehavior", V::Of(&["dateAndTime", "datePartOnly"])),
    ("relyOnReferentialIntegrity", V::Bool),
    (
        "securityFilteringBehavior",
        V::Of(&["oneDirection", "bothDirections", "none"]),
    ),
];
const EXPRESSION: Props = &[
    ("mAttributes", V::Text),
    ("sourceLineageTag", V::Tag),
    ("remoteParameterName", V::Text),
];
const FUNCTION: Props = &[
    ("description", V::Text),
    ("isHidden", V::Bool),
    ("lineageTag", V::Tag),
    ("sourceLineageTag", V::Tag),
];
const DATA_SOURCE: Props = &[
    ("description", V::Text),
    (
        "impersonationMode",
        V::Of(&[
            "default",
            "impersonateAccount",
            "impersonateAnonymous",
            "impersonateCurrentUser",
            "impersonateServiceAccount",
            "impersonateUnattendedAccount",
        ]),
    ),
    ("connectionString", V::Text),
    ("account", V::Text),
    ("password", V::Text),
    ("isolation", V::Of(&["readCommitted", "snapshot"])),
    ("timeout", V::Int),
    ("provider", V::Text),
    ("maxConnections", V::Int),
    ("contextExpression", V::Expr),
];
const TRANSLATED: Props = &[
    ("translatedCaption", V::Text),
    ("translatedDescription", V::Text),
    ("translatedDisplayFolder", V::Text),
];

/// The names of a generated table, for the objects that point at them.
struct Names {
    table: String,
    columns: Vec<String>,
    measures: Vec<String>,
    hierarchies: Vec<String>,
}

struct Gen<'r> {
    rng: &'r mut Rng,
    shape: Shape,
}

/// The model of `seed`.
pub fn model(seed: u64, shape: Shape) -> SemanticModel {
    let mut rng = Rng::new(seed);
    Gen { rng: &mut rng, shape }.model()
}

/// Runs `check` on `cases` generated models ([`gen_values::run`]).
pub fn run(cases: u64, shape: Shape, check: impl Fn(&SemanticModel) -> Result<(), String> + Sync) {
    gen_values::run(
        cases,
        |seed| model(seed, shape),
        check,
        |m| serde_json::to_value(m).unwrap(),
        |v| serde_json::from_value(v.clone()).ok(),
    );
}

/// `Ok` when the models are equal, else the first difference.
pub fn same(before: &SemanticModel, after: &SemanticModel) -> Result<(), String> {
    if before == after {
        return Ok(());
    }
    let json = |m| serde_json::to_value(m).unwrap();
    let difference = gen_values::first_difference(&json(before), &json(after));
    Err(difference.unwrap_or_else(|| "the models are not equal".into()))
}

/// The model as TMDL can hold it (docs/formats/tmdl.md, "Expressions"): line breaks are the
/// file's, and a text with a line that is only ``` loses the blank lines and spaces at its end.
pub fn as_tmdl(model: &SemanticModel) -> SemanticModel {
    fn walk(v: &mut Value) {
        match v {
            Value::String(s) => {
                if s.contains('\r') {
                    let lines: Vec<&str> = s
                        .split('\n')
                        // (a carriage return alone ends a line for Microsoft's reader)
                        .flat_map(|l| l.trim_end_matches('\r').split('\r'))
                        .collect();
                    *s = lines.join("\n");
                }
                if s.split('\n').any(|l| l.trim() == "```") {
                    s.truncate(s.trim_end().len());
                }
            }
            Value::Array(a) => a.iter_mut().for_each(walk),
            Value::Object(o) => o.values_mut().for_each(walk),
            _ => {}
        }
    }
    let mut v = serde_json::to_value(model).unwrap();
    walk(&mut v);
    serde_json::from_value(v).unwrap()
}

impl Gen<'_> {
    /// The name of an object whose collection holds names that differ only by letter case, except in
    /// Power BI's own store.
    fn other_name(&mut self, used: &mut Vec<String>) -> String {
        if self.shape.stored {
            self.fresh_name(used)
        } else {
            exact_name(self.rng, used)
        }
    }

    /// [`fresh_name`], and in the store never a blank one.
    fn fresh_name(&mut self, used: &mut Vec<String>) -> String {
        loop {
            let n = fresh_name(self.rng, used);
            if !self.shape.stored || !n.trim().is_empty() {
                return n;
            }
        }
    }

    /// The store finds a renamed object by its tag, so there each object has its own.
    fn tag(&mut self) -> String {
        if self.shape.stored {
            return format!("{:016x}-{:016x}", self.rng.next(), self.rng.next());
        }
        tag(self.rng)
    }

    fn value(&mut self, v: V) -> Value {
        match v {
            V::Bool => Value::Bool(self.rng.one_in(2)),
            V::Int => json!(*self.rng.pick(&[-1i64, 0, 1, 3, 1_000_000, i64::MAX])),
            V::Num => number(self.rng),
            V::Text => Value::String(text(self.rng)),
            V::Tag => Value::String(self.tag()),
            V::Expr => self.expr(),
            V::Of(items) => Value::String((*self.rng.pick(items)).to_string()),
        }
    }

    /// An expression as TMSL holds it: one text, or its lines.
    fn expr(&mut self) -> Value {
        let e = expression(self.rng);
        if self.shape.json && e.contains('\n') && self.rng.one_in(2) {
            return e.split('\n').map(Value::from).collect();
        }
        Value::String(e)
    }

    /// Sets each property once in three, and now and then one BIcraft does not know.
    fn fill(&mut self, o: &mut Properties, props: Props) {
        for (key, v) in props {
            if self.rng.one_in(3) {
                let v = self.value(*v);
                o.insert((*key).into(), v);
            }
        }
        self.unknown(o);
    }

    fn unknown(&mut self, o: &mut Properties) {
        if self.shape.unknown && self.rng.one_in(6) {
            let k = unknown_key(self.rng, self.shape.json);
            let v = json_value(self.rng, 0, self.shape.json);
            o.entry(k).or_insert(v);
        }
    }

    fn maybe<T>(&mut self, make: impl FnOnce(&mut Self) -> T) -> Option<T> {
        self.rng.one_in(2).then(|| make(self))
    }

    fn maybe_text(&mut self) -> Option<String> {
        self.maybe(|g| text(g.rng))
    }

    fn maybe_tag(&mut self) -> Option<String> {
        self.maybe(Self::tag)
    }

    fn annotations(&mut self) -> Vec<Annotation> {
        if !self.rng.one_in(3) {
            return Vec::new();
        }
        let mut used = Vec::new();
        (0..1 + self.rng.below(3))
            .map(|_| Annotation {
                name: self.other_name(&mut used),
                value: text(self.rng),
            })
            .collect()
    }

    /// Annotations, extended and changed properties of an object kept as JSON.
    /// `false` written out, which stays next to a typed flag that says the same.
    fn explicit_default(&mut self, o: &mut Properties, key: &str, default: bool) {
        if self.rng.one_in(8) {
            o.insert(key.into(), json!(default));
        }
    }

    fn attached(&mut self, o: &mut Properties, annotations: bool) {
        if annotations {
            let list = self.annotations();
            if !list.is_empty() {
                let list = list.iter().map(|a| json!({"name": a.name, "value": a.value}));
                o.insert("annotations".into(), list.collect());
            }
        }
        if self.rng.one_in(6) {
            let mut used = Vec::new();
            let list = (0..1 + self.rng.below(2)).map(|_| self.extended_property(&mut used));
            o.insert("extendedProperties".into(), list.collect());
        }
        if self.rng.one_in(6) {
            o.insert(
                "changedProperties".into(),
                json!([{"property": "Name"}, {"property": "IsHidden"}]),
            );
        }
    }

    fn extended_property(&mut self, used: &mut Vec<String>) -> Value {
        let n = self.fresh_name(used);
        if self.rng.one_in(2) {
            let value = text(self.rng);
            // TMDL tells a text from JSON by what it looks like
            let json = !self.shape.json && value.starts_with(['{', '[']);
            return json!({"name": n, "value": if json { "" } else { &value }});
        }
        let value =
            json!({"version": 3, "kind": text(self.rng), "items": [1, null, {"a b": {}}], "none": []});
        json!({"name": n, "type": "json", "value": value})
    }

    fn definition(&mut self) -> Value {
        json!({"expression": self.expr()})
    }

    fn model(&mut self) -> SemanticModel {
        let mut tables = Vec::new();
        let mut used = Vec::new();
        let least = usize::from(self.shape.stored);
        for i in 0..least + self.rng.below(4) {
            let table = self.fresh_name(&mut used);
            // columns, measures and hierarchies of a table share one name space
            let mut members = Vec::new();
            // the store finds a measure by its name in the whole model
            if self.shape.stored {
                members.extend(
                    tables
                        .iter()
                        .flat_map(|t: &Names| t.measures.iter().map(|m| m.to_lowercase())),
                );
            }
            let mut list = |g: &mut Self, least: usize, max: usize| -> Vec<String> {
                (0..least + g.rng.below(max))
                    .map(|_| g.fresh_name(&mut members))
                    .collect()
            };
            // the store's calculation group table has its two columns and nothing else
            let group = self.shape.stored && i == 2;
            tables.push(Names {
                table,
                columns: if group {
                    list(self, 2, 1)
                } else {
                    list(self, least, 5)
                },
                measures: list(self, 0, if group { 1 } else { 4 }),
                hierarchies: list(self, 0, if group { 1 } else { 3 }),
            });
        }
        let mut m = SemanticModel {
            name: if self.rng.one_in(4) {
                String::new()
            } else {
                name(self.rng)
            },
            compatibility_level: self.maybe(|g| *g.rng.pick(&[1200, 1567, 1606, 1_000_000])),
            culture: self.maybe(|g| (*g.rng.pick(&["en-US", "fr-FR", "he-IL", ""])).to_string()),
            description: self.maybe_text(),
            annotations: self.annotations(),
            ..SemanticModel::default()
        };
        if !self.shape.stored {
            self.fill(&mut m.database_extra, DATABASE);
        }
        self.fill(&mut m.extra, MODEL);
        if self.rng.one_in(4) {
            // `Model` is the name TMDL leaves out
            m.extra
                .insert("name".into(), json!(format!("{} model", name(self.rng))));
        }
        for (key, props) in [
            ("dataAccessOptions", DATA_ACCESS),
            ("automaticAggregationOptions", AGGREGATION_OPTIONS),
        ] {
            if self.rng.one_in(4) {
                let mut o = Properties::new();
                self.fill(&mut o, props);
                m.extra.insert(key.into(), Value::Object(o));
            }
        }
        if let Some((t, n)) = self.member(&tables, |t| &t.measures)
            && !self.shape.stored
        {
            m.extra
                .insert("defaultMeasure".into(), json!({"table": t, "measure": n}));
        }
        let mut attached = Properties::new();
        self.attached(&mut attached, false);
        m.extra.extend(attached);
        let groups = self.query_groups();
        let expressions: Vec<String> = {
            let mut used = Vec::new();
            (0..self.rng.below(3))
                .map(|_| self.other_name(&mut used))
                .collect()
        };
        for e in &expressions {
            let e = self.named_expression(e, &expressions, &groups, &tables);
            m.expressions.push(e);
        }
        for (i, t) in tables.iter().enumerate() {
            let table = self.table(i, t, &tables, &groups, &expressions);
            m.tables.push(table);
        }
        self.relationships(&mut m, &tables);
        self.roles(&mut m, &tables);
        self.collections(&mut m, &tables, &groups);
        m
    }

    fn member(&mut self, tables: &[Names], of: fn(&Names) -> &Vec<String>) -> Option<(String, String)> {
        let all: Vec<(&String, &String)> = tables
            .iter()
            .flat_map(|t| of(t).iter().map(move |n| (&t.table, n)))
            .collect();
        (!all.is_empty() && self.rng.one_in(3)).then(|| {
            let (t, n) = *self.rng.pick(&all);
            (t.clone(), n.clone())
        })
    }

    fn query_groups(&mut self) -> Vec<String> {
        let mut used = Vec::new();
        (0..self.rng.below(3))
            .map(|_| self.other_name(&mut used))
            .collect()
    }

    fn named_expression(
        &mut self,
        n: &str,
        all: &[String],
        groups: &[String],
        tables: &[Names],
    ) -> NamedExpression {
        let mut e = NamedExpression {
            name: n.into(),
            kind: "m".into(),
            expression: expression(self.rng),
            description: self.maybe_text(),
            lineage_tag: self.maybe_tag(),
            annotations: self.annotations(),
            extra: Properties::new(),
        };
        self.fill(&mut e.extra, EXPRESSION);
        self.attached(&mut e.extra, false);
        if let Some(g) = groups.first() {
            e.extra.insert("queryGroup".into(), json!(g));
        }
        let source = self.rng.pick(all).clone();
        if self.rng.one_in(4) && (!self.shape.stored || source != n) {
            e.extra.insert("expressionSource".into(), json!(source));
        }
        if let Some((t, c)) = self.member(tables, |t| &t.columns)
            && !self.shape.stored
        {
            e.extra
                .insert("parameterValuesColumn".into(), json!({"table": t, "column": c}));
        }
        e
    }

    fn table(
        &mut self,
        index: usize,
        names: &Names,
        all: &[Names],
        groups: &[String],
        expressions: &[String],
    ) -> Table {
        let mut t = Table {
            name: names.table.clone(),
            description: self.maybe_text(),
            lineage_tag: self.maybe_tag(),
            is_hidden: self.rng.one_in(3),
            annotations: self.annotations(),
            ..Table::default()
        };
        self.fill(&mut t.extra, TABLE);
        if !t.is_hidden {
            self.explicit_default(&mut t.extra, "isHidden", false);
        }
        self.attached(&mut t.extra, false);
        let calculated = index == 1;
        let group = index == 2;
        for c in &names.columns {
            let column = self.column(c, names, all, calculated);
            t.columns.push(column);
        }
        for m in &names.measures {
            let measure = self.measure(m);
            t.measures.push(measure);
        }
        if !names.hierarchies.is_empty() {
            let list = names.hierarchies.iter().map(|h| self.hierarchy(h, names));
            t.extra.insert("hierarchies".into(), list.collect());
        }
        if self.rng.one_in(4) && !self.shape.stored {
            let d = self.definition();
            t.extra.insert("defaultDetailRowsDefinition".into(), d);
        }
        if group && self.shape.stored {
            for (c, (data_type, source)) in t
                .columns
                .iter_mut()
                .zip([(DataType::String, "Name"), (DataType::Int64, "Ordinal")])
            {
                c.data_type = data_type;
                c.expression = None;
                c.extra.shift_remove("isDataTypeInferred");
                c.source_column = Some(source.into());
            }
        }
        if group {
            let g = self.calculation_group();
            t.extra.insert("calculationGroup".into(), g);
            t.partitions.push(Partition {
                name: "Partition".into(),
                mode: Some("import".into()),
                source_type: "calculationGroup".into(),
                ..Partition::default()
            });
            return t;
        }
        if self.rng.one_in(4) {
            let mut o = Properties::new();
            o.insert("policyType".into(), json!("basic"));
            self.fill(&mut o, REFRESH_POLICY);
            if self.shape.stored {
                for (key, v) in REFRESH_POLICY
                    .iter()
                    .filter(|(k, _)| k.ends_with("larity") || k.ends_with("Periods"))
                {
                    let v = self.value(*v);
                    o.insert((*key).into(), v);
                }
            }
            t.extra.insert("refreshPolicy".into(), Value::Object(o));
        }
        if self.rng.one_in(4) {
            let c = self.calendar(names);
            t.extra.insert("calendars".into(), json!([c]));
        }
        if self.shape.json && self.rng.one_in(6) {
            t.extra.insert(
                "sets".into(),
                json!([{"name": "S", "expression": "{1}", "isDynamic": true}]),
            );
        }
        if self.rng.one_in(6) {
            t.extra.insert("excludedArtifacts".into(), excluded());
        }
        let mut used = Vec::new();
        let count = if self.shape.stored {
            1
        } else {
            1 + self.rng.below(3)
        };
        for _ in 0..count {
            let n = self.fresh_name(&mut used);
            let p = self.partition(n, calculated, groups, expressions);
            t.partitions.push(p);
        }
        t
    }

    fn column(&mut self, n: &str, names: &Names, all: &[Names], calculated_table: bool) -> Column {
        let mut c = Column {
            name: n.into(),
            data_type: *self.rng.pick(if self.shape.stored {
                STORED_TYPES
            } else {
                DATA_TYPES
            }),
            format_string: self.maybe_text(),
            display_folder: self.maybe_text(),
            summarize_by: self.maybe(|g| {
                (*g.rng.pick(&[
                    "default",
                    "none",
                    "sum",
                    "min",
                    "max",
                    "count",
                    "average",
                    "distinctCount",
                ]))
                .to_string()
            }),
            sort_by_column: self.maybe(|g| g.rng.pick(&names.columns).clone()),
            data_category: self.maybe_text(),
            description: self.maybe_text(),
            lineage_tag: self.maybe_tag(),
            is_hidden: self.rng.one_in(3),
            annotations: self.annotations(),
            ..Column::default()
        };
        self.fill(&mut c.extra, COLUMN);
        if !c.is_hidden {
            self.explicit_default(&mut c.extra, "isHidden", false);
        }
        self.attached(&mut c.extra, false);
        match self.rng.below(4) {
            0 => c.expression = Some(expression(self.rng)),
            1 => {}
            _ => c.source_column = Some(text(self.rng)),
        }
        if calculated_table && c.expression.is_none() {
            c.extra.insert("type".into(), json!("calculatedTableColumn"));
        }
        if self.shape.json && self.rng.one_in(8) && c.expression.is_none() && !calculated_table {
            c.extra.insert("type".into(), json!("rowNumber"));
        }
        if self.shape.stored {
            self.stored_column(&mut c, names, calculated_table);
        }
        if self.rng.one_in(6) {
            let list = names.columns.iter().map(|c| json!({"groupingColumn": c}));
            c.extra.insert(
                "relatedColumnDetails".into(),
                json!({"groupByColumns": list.collect::<Vec<_>>()}),
            );
        }
        if self.rng.one_in(6) {
            let summarization = *self.rng.pick(&["groupBy", "sum", "count", "min", "max"]);
            let mut o = Properties::new();
            o.insert("summarization".into(), json!(summarization));
            match self.member(all, |t| &t.columns) {
                Some((t, c)) => o.insert("baseColumn".into(), json!({"table": t, "column": c})),
                None => o.insert("baseTable".into(), json!(names.table)),
            };
            c.extra.insert("alternateOf".into(), Value::Object(o));
        }
        if self.rng.one_in(6) {
            let mut o = Properties::new();
            o.insert("name".into(), json!(name(self.rng)));
            o.insert("description".into(), json!(text(self.rng)));
            o.insert("isDefault".into(), json!(self.rng.one_in(2)));
            if !self.shape.stored {
                o.insert("relationship".into(), json!(name(self.rng)));
            }
            if let Some((t, h)) = self.member(all, |t| &t.hierarchies) {
                o.insert("defaultHierarchy".into(), json!({"table": t, "hierarchy": h}));
            }
            self.attached(&mut o, true);
            c.extra
                .insert("variations".into(), Value::Array(vec![Value::Object(o)]));
        }
        c
    }

    /// Leaves out what the store does not hold of a column (`metadata-sqlitedb.md`, "Not mapped"),
    /// or what contradicts another of its properties.
    fn stored_column(&mut self, c: &mut Column, names: &Names, calculated_table: bool) {
        for key in [
            "expressionContext",
            "stringIndexingBehavior",
            "fullTextIndexingBehavior",
        ] {
            c.extra.shift_remove(key);
        }
        if c.expression.is_none() && !calculated_table {
            c.extra.shift_remove("isDataTypeInferred");
        }
        if c.expression.is_some() || !calculated_table {
            c.extra.shift_remove("isNameInferred");
        }
        if !names.hierarchies.is_empty() {
            // the columns of their levels
            c.extra.shift_remove("isAvailableInMdx");
        }
        // one key per table, and an order that does not go round
        let at = names.columns.iter().position(|n| *n == c.name).unwrap_or(0);
        if at > 0 {
            c.extra.shift_remove("isKey");
        }
        c.sort_by_column = names
            .columns
            .iter()
            .skip(at + 1)
            .find(|_| self.rng.one_in(2))
            .cloned();
    }

    fn measure(&mut self, n: &str) -> Measure {
        let mut m = Measure {
            name: n.into(),
            expression: expression(self.rng),
            format_string: self.maybe_text(),
            display_folder: self.maybe_text(),
            description: self.maybe_text(),
            lineage_tag: self.maybe_tag(),
            is_hidden: self.rng.one_in(3),
            annotations: self.annotations(),
            extra: Properties::new(),
        };
        self.fill(&mut m.extra, MEASURE);
        if !m.is_hidden {
            self.explicit_default(&mut m.extra, "isHidden", false);
        }
        self.attached(&mut m.extra, false);
        if self.rng.one_in(4) {
            let mut k = Properties::new();
            self.fill(&mut k, KPI);
            self.attached(&mut k, true);
            if k.is_empty() {
                k.insert("statusExpression".into(), json!("1"));
            }
            m.extra.insert("kpi".into(), Value::Object(k));
        }
        for key in ["detailRowsDefinition", "formatStringDefinition"] {
            if self.rng.one_in(5) {
                let d = self.definition();
                m.extra.insert(key.into(), d);
            }
        }
        m
    }

    fn hierarchy(&mut self, n: &str, names: &Names) -> Value {
        let mut h = Properties::new();
        h.insert("name".into(), json!(n));
        self.fill(&mut h, HIERARCHY);
        self.attached(&mut h, true);
        let mut used = Vec::new();
        let mut levels = Vec::new();
        for (i, c) in names.columns.iter().enumerate() {
            let mut l = Properties::new();
            l.insert("name".into(), json!(self.fresh_name(&mut used)));
            l.insert("ordinal".into(), json!(i));
            l.insert("column".into(), json!(c));
            self.fill(&mut l, TAGS);
            self.attached(&mut l, true);
            levels.push(Value::Object(l));
        }
        if !levels.is_empty() {
            h.insert("levels".into(), Value::Array(levels));
        }
        Value::Object(h)
    }

    fn calculation_group(&mut self) -> Value {
        let mut g = Properties::new();
        g.insert("precedence".into(), json!(self.rng.below(9)));
        if self.rng.one_in(2) {
            g.insert("description".into(), json!(text(self.rng)));
        }
        for key in ["multipleOrEmptySelectionExpression", "noSelectionExpression"] {
            if self.rng.one_in(3) {
                let mut o = Properties::new();
                o.insert("expression".into(), self.expr());
                if self.rng.one_in(2) {
                    o.insert("description".into(), json!(text(self.rng)));
                }
                if self.rng.one_in(2) {
                    let d = self.definition();
                    o.insert("formatStringDefinition".into(), d);
                }
                g.insert(key.into(), Value::Object(o));
            }
        }
        let mut used = Vec::new();
        let mut items = Vec::new();
        for i in 0..1 + self.rng.below(3) {
            let mut o = Properties::new();
            o.insert("name".into(), json!(self.fresh_name(&mut used)));
            o.insert("ordinal".into(), json!(i));
            o.insert("expression".into(), self.expr());
            if self.rng.one_in(2) {
                o.insert("description".into(), json!(text(self.rng)));
            }
            if self.rng.one_in(2) {
                let d = self.definition();
                o.insert("formatStringDefinition".into(), d);
            }
            self.unknown(&mut o);
            items.push(Value::Object(o));
        }
        g.insert("calculationItems".into(), Value::Array(items));
        self.attached(&mut g, true);
        Value::Object(g)
    }

    fn calendar(&mut self, names: &Names) -> Value {
        let mut c = Properties::new();
        c.insert("name".into(), json!(name(self.rng)));
        self.fill(&mut c, TAGS);
        let mut groups = Vec::new();
        if let Some(first) = names.columns.first() {
            for _ in 0..1 + self.rng.below(3) {
                let unit = *self.rng.pick(TIME_UNITS);
                let mut g = json!({"timeUnit": unit, "primaryColumn": first});
                let others = names.columns.get(1..).unwrap_or_default();
                if !others.is_empty() {
                    g["associatedColumns"] = json!(others);
                }
                groups.push(g);
            }
            groups.push(json!({"columns": names.columns}));
        }
        if !groups.is_empty() {
            c.insert("calendarColumnGroups".into(), Value::Array(groups));
        }
        Value::Object(c)
    }

    fn partition(
        &mut self,
        n: String,
        calculated: bool,
        groups: &[String],
        expressions: &[String],
    ) -> Partition {
        let mut p = Partition {
            name: n,
            mode: self.maybe(|g| (*g.rng.pick(MODES)).to_string()),
            ..Partition::default()
        };
        self.fill(&mut p.extra, PARTITION);
        self.attached(&mut p.extra, true);
        if let Some(g) = groups.last() {
            p.extra.insert("queryGroup".into(), json!(g));
        }
        if self.rng.one_in(5) {
            let d = json!({"expression": self.expr(), "description": text(self.rng)});
            p.extra.insert("dataCoverageDefinition".into(), d);
        }
        if calculated {
            p.source_type = "calculated".into();
            p.expression = Some(expression(self.rng));
            return p;
        }
        let s = &mut p.source_extra;
        match self.rng.below(if self.shape.stored { 1 } else { 7 }) {
            0..=2 => {
                p.source_type = "m".into();
                p.expression = Some(expression(self.rng));
            }
            3 => {
                p.source_type = "query".into();
                s.insert("query".into(), json!(expression(self.rng)));
                s.insert("dataSource".into(), json!(name(self.rng)));
            }
            4 => {
                p.source_type = "entity".into();
                s.insert("entityName".into(), json!(text(self.rng)));
                s.insert("schemaName".into(), json!(text(self.rng)));
                if let Some(e) = expressions.first() {
                    s.insert("expressionSource".into(), json!(e));
                }
            }
            5 => {
                p.source_type = "policyRange".into();
                s.insert("start".into(), json!("2024-01-01T00:00:00"));
                s.insert("end".into(), json!("2025-01-01T00:00:00"));
                s.insert("granularity".into(), json!(*self.rng.pick(GRANULARITIES)));
                s.insert("refreshBookmark".into(), json!(text(self.rng)));
            }
            _ => p.source_type = (*self.rng.pick(&["none", "inferred", "parquet"])).into(),
        }
        if self.rng.one_in(3) {
            self.unknown(&mut p.source_extra);
        }
        p
    }

    fn relationships(&mut self, m: &mut SemanticModel, tables: &[Names]) {
        let mut used = Vec::new();
        for _ in 0..self.rng.below(3) {
            let (Some((from_table, from_column)), Some((to_table, to_column))) = (
                self.member(tables, |t| &t.columns),
                self.member(tables, |t| &t.columns),
            ) else {
                continue;
            };
            if self.shape.stored && !stored_ends(m, (&from_table, &from_column), (&to_table, &to_column)) {
                continue;
            }
            let mut r = Relationship {
                name: if self.rng.one_in(2) {
                    self.tag().replace(char::is_control, "")
                } else {
                    self.fresh_name(&mut used)
                },
                from_table,
                from_column,
                to_table,
                to_column,
                is_active: !self.rng.one_in(3),
                cross_filtering_behavior: self.maybe(|g| (*g.rng.pick(DIRECTIONS)).to_string()),
                from_cardinality: self.maybe(|g| (*g.rng.pick(&["one", "many", "none"])).to_string()),
                to_cardinality: self.maybe(|g| (*g.rng.pick(&["one", "many", "none"])).to_string()),
                annotations: self.annotations(),
                extra: Properties::new(),
            };
            if self.shape.stored {
                // many to one, one to one, many to many
                let kinds = [(None, None), (Some("one"), None), (None, Some("many"))];
                let (from, to) = *self.rng.pick(&kinds);
                r.from_cardinality = from.map(str::to_string);
                r.to_cardinality = to.map(str::to_string);
            }
            self.fill(&mut r.extra, RELATIONSHIP);
            if r.is_active {
                self.explicit_default(&mut r.extra, "isActive", true);
            }
            self.attached(&mut r.extra, false);
            m.relationships.push(r);
        }
    }

    fn roles(&mut self, m: &mut SemanticModel, tables: &[Names]) {
        let mut used = Vec::new();
        for _ in 0..self.rng.below(3) {
            let mut r = Role {
                name: self.other_name(&mut used),
                model_permission: self.maybe(|g| {
                    (*g.rng
                        .pick(&["none", "read", "readRefresh", "refresh", "administrator"]))
                    .to_string()
                }),
                annotations: self.annotations(),
                ..Role::default()
            };
            if self.rng.one_in(3) {
                r.extra.insert("description".into(), json!(text(self.rng)));
            }
            self.unknown(&mut r.extra);
            self.attached(&mut r.extra, false);
            for t in tables {
                if self.rng.one_in(2) {
                    let p = self.table_permission(t);
                    r.table_permissions.push(p);
                }
            }
            if self.rng.one_in(2) {
                let list = (0..1 + self.rng.below(3)).map(|_| self.role_member());
                r.extra.insert("members".into(), list.collect());
            }
            m.roles.push(r);
        }
    }

    fn table_permission(&mut self, t: &Names) -> TablePermission {
        let mut p = TablePermission {
            table: t.table.clone(),
            filter_expression: self.maybe(|g| expression(g.rng)),
            extra: Properties::new(),
        };
        if self.rng.one_in(3) {
            p.extra
                .insert("metadataPermission".into(), json!(*self.rng.pick(PERMISSIONS)));
        }
        if self.rng.one_in(3) && !t.columns.is_empty() {
            let list = t.columns.iter().map(|c| {
                let mut o = Properties::new();
                o.insert("name".into(), json!(c));
                o.insert("metadataPermission".into(), json!(*self.rng.pick(PERMISSIONS)));
                self.attached(&mut o, true);
                Value::Object(o)
            });
            p.extra.insert("columnPermissions".into(), list.collect());
        }
        self.attached(&mut p.extra, true);
        p
    }

    fn role_member(&mut self) -> Value {
        let mut o = Properties::new();
        o.insert(
            "memberName".into(),
            json!(format!("user{}@example.com", self.rng.below(99))),
        );
        if (self.shape.json || self.shape.stored) && self.rng.one_in(3) {
            o.insert("memberId".into(), json!(self.tag()));
        }
        if self.rng.one_in(3) {
            return Value::Object(o);
        }
        o.insert(
            "identityProvider".into(),
            json!(*self.rng.pick(&["AzureAD", "Other"])),
        );
        if let Some(t) = self.maybe(|g| *g.rng.pick(&["user", "group"])) {
            o.insert("memberType".into(), json!(t));
        }
        Value::Object(o)
    }

    fn collections(&mut self, m: &mut SemanticModel, tables: &[Names], groups: &[String]) {
        if !groups.is_empty() {
            let list = groups.iter().map(|g| {
                let mut o = Properties::new();
                o.insert("folder".into(), json!(g));
                if self.rng.one_in(2) {
                    o.insert("description".into(), json!(text(self.rng)));
                }
                self.attached(&mut o, true);
                Value::Object(o)
            });
            m.extra.insert("queryGroups".into(), list.collect());
        }
        if self.rng.one_in(3) && !self.shape.stored {
            let list = (0..1 + self.rng.below(2)).map(|i| self.data_source(i));
            m.extra.insert("dataSources".into(), list.collect());
        }
        if self.rng.one_in(3) {
            let mut used = Vec::new();
            let list = (0..1 + self.rng.below(2)).map(|_| {
                let mut o = Properties::new();
                o.insert("name".into(), json!(self.fresh_name(&mut used)));
                o.insert("expression".into(), self.expr());
                self.fill(&mut o, FUNCTION);
                self.attached(&mut o, true);
                Value::Object(o)
            });
            m.extra.insert("functions".into(), list.collect());
        }
        if self.rng.one_in(3) {
            let mut used = Vec::new();
            let list = (0..1 + self.rng.below(2)).map(|_| self.perspective(tables, &mut used));
            m.extra.insert("perspectives".into(), list.collect());
        }
        if self.rng.one_in(3) {
            let list = ["en-US", "fr-FR", "he-IL"]
                .iter()
                .take(1 + self.rng.below(3))
                .map(|c| self.culture(c, tables));
            let mut list: Value = list.collect();
            if let (true, Some(n)) = (self.shape.stored, m.extra.get("name")) {
                for c in list.as_array_mut().into_iter().flatten() {
                    if let Some(t) = c.pointer_mut("/translations/model/name") {
                        t.clone_from(n);
                    }
                }
            }
            m.extra.insert("cultures".into(), list);
        }
        if self.rng.one_in(6) {
            m.extra.insert("excludedArtifacts".into(), excluded());
        }
        if self.rng.one_in(6) {
            m.extra.insert(
                "bindingInfoCollection".into(),
                json!([{"name": name(self.rng), "type": "dataBindingHint", "connectionId": self.tag()}]),
            );
        }
        if self.rng.one_in(6) {
            m.extra.insert(
                "analyticsAIMetadata".into(),
                json!([{"name": name(self.rng), "measureAnalysisDefinition": {"measures": [1, "a"]}}]),
            );
        }
    }

    fn data_source(&mut self, index: usize) -> Value {
        let mut o = Properties::new();
        o.insert("name".into(), json!(format!("{} {index}", name(self.rng))));
        if self.rng.one_in(2) {
            self.fill(&mut o, DATA_SOURCE);
            return Value::Object(o);
        }
        o.insert("type".into(), json!("structured"));
        o.insert(
            "connectionDetails".into(),
            json!({"protocol": "tds", "address": {"server": text(self.rng), "database": "db"}}),
        );
        if self.rng.one_in(2) {
            o.insert("options".into(), json!({"timeout": 30, "a b": [1], "none": {}}));
        }
        if self.rng.one_in(2) {
            o.insert(
                "credential".into(),
                json!({
                    "AuthenticationKind": "UsernamePassword",
                    "PrivacySetting": "Organizational",
                    "Username": "reader",
                    "EncryptConnection": self.rng.one_in(2),
                    "kind": "SQL",
                }),
            );
        }
        self.attached(&mut o, true);
        Value::Object(o)
    }

    fn perspective(&mut self, tables: &[Names], used: &mut Vec<String>) -> Value {
        let mut p = Properties::new();
        p.insert("name".into(), json!(self.other_name(used)));
        if self.rng.one_in(2) {
            p.insert("description".into(), json!(text(self.rng)));
        }
        let mut list = Vec::new();
        for t in tables {
            let mut o = Properties::new();
            o.insert("name".into(), json!(t.table));
            if self.rng.one_in(2) {
                o.insert("includeAll".into(), json!(self.rng.one_in(2)));
            }
            for (key, names) in [
                ("columns", &t.columns),
                ("measures", &t.measures),
                ("hierarchies", &t.hierarchies),
            ] {
                if !names.is_empty() {
                    o.insert(key.into(), names.iter().map(|n| json!({"name": n})).collect());
                }
            }
            self.attached(&mut o, true);
            list.push(Value::Object(o));
        }
        if !list.is_empty() {
            p.insert("tables".into(), Value::Array(list));
        }
        self.attached(&mut p, true);
        Value::Object(p)
    }

    fn culture(&mut self, culture: &str, tables: &[Names]) -> Value {
        let mut c = Properties::new();
        c.insert("name".into(), json!(culture));
        match self.rng.below(3) {
            0 => {}
            1 => {
                c.insert(
                    "linguisticMetadata".into(),
                    json!({
                        "content": {"Version": "1.0.0", "Language": culture, "Entities": {"a b": {"State": "Generated", "Terms": []}}},
                        "contentType": "json",
                    }),
                );
            }
            _ => {
                c.insert(
                    "linguisticMetadata".into(),
                    json!({"content": "<L xmlns=\"x\">\n  <a/>\n</L>", "contentType": "xml"}),
                );
            }
        }
        let named = |g: &mut Self, names: &[String]| -> Vec<Value> {
            names
                .iter()
                .map(|n| {
                    let mut o = Properties::new();
                    o.insert("name".into(), json!(n));
                    g.translated(&mut o);
                    Value::Object(o)
                })
                .collect()
        };
        let mut model = Properties::new();
        model.insert("name".into(), json!("Model"));
        self.translated(&mut model);
        let mut list = Vec::new();
        for t in tables {
            let mut o = Properties::new();
            o.insert("name".into(), json!(t.table));
            self.translated(&mut o);
            for (key, names) in [
                ("columns", &t.columns),
                ("measures", &t.measures),
                ("hierarchies", &t.hierarchies),
            ] {
                if !names.is_empty() {
                    let items = named(self, names);
                    o.insert(key.into(), Value::Array(items));
                }
            }
            list.push(Value::Object(o));
        }
        if !list.is_empty() {
            model.insert("tables".into(), Value::Array(list));
        }
        c.insert("translations".into(), json!({"model": model}));
        self.attached(&mut c, true);
        Value::Object(c)
    }

    fn translated(&mut self, o: &mut Properties) {
        for (key, v) in TRANSLATED {
            if self.rng.one_in(3) {
                let v = self.value(*v);
                o.insert((*key).into(), v);
            }
        }
    }
}

/// Whether the store takes a relationship between two columns next to those `m` has: two tables that
/// none joins yet, and columns of one type that hold their own values.
fn stored_ends(m: &SemanticModel, from: (&str, &str), to: (&str, &str)) -> bool {
    let column = |(t, c): (&str, &str)| {
        let t = m.tables.iter().find(|x| x.name == t)?;
        let plain = !t.extra.contains_key("calculationGroup");
        t.columns.iter().find(|x| x.name == c).filter(|_| plain)
    };
    let joined = m.relationships.iter().any(|r| {
        let ends = [r.from_table.as_str(), r.to_table.as_str()];
        ends.contains(&from.0) && ends.contains(&to.0)
    });
    match (column(from), column(to)) {
        (Some(a), Some(b)) => {
            let key = a.data_type == b.data_type && a.data_type != DataType::Boolean;
            from.0 != to.0 && !joined && key
        }
        _ => false,
    }
}

/// Values TOM leaves out of TMSL because they are the property's default, and the store with it.
const DEFAULTS: &[(&str, &str)] = &[
    ("defaultMode", "import"),
    ("defaultDataView", "full"),
    ("dataView", "default"),
    ("defaultPowerBIDataSourceVersion", "powerBI_V1"),
    ("dataSourceVariablesOverrideBehavior", "disallow"),
    ("directLakeBehavior", "automatic"),
    ("valueFilterBehavior", "automatic"),
    ("selectionExpressionBehavior", "automatic"),
    ("metadataAccessPolicy", "inherited"),
    ("defaultDirectLakeIndexingBehavior", "auto"),
    ("directLakeIndexingBehavior", "default"),
    ("alignment", "default"),
    ("encodingHint", "default"),
    ("summarize_by", "default"),
    ("cross_filtering_behavior", "oneDirection"),
    ("from_cardinality", "many"),
    ("to_cardinality", "one"),
    ("joinOnDateBehavior", "dateAndTime"),
    ("securityFilteringBehavior", "oneDirection"),
    ("hideMembers", "default"),
    ("metadataPermission", "default"),
    ("summarization", "groupBy"),
    ("contentType", "xml"),
];
const DEFAULT_NUMBERS: &[(&str, i64)] = &[
    ("displayOrdinal", 0),
    ("tableDetailPosition", -1),
    ("alternateSourcePrecedence", 0),
    ("precedence", 0),
    ("incrementalPeriodsOffset", 0),
    ("disableAutoExists", -1),
    ("maxParallelismPerRefresh", -1),
    ("maxParallelismPerQuery", 0),
    ("dataSourceDefaultMaxConnections", 10),
];

/// Gives the tables, columns and measures of `model` without a lineage tag the one `stored` has: a
/// `DataModel` holds none without.
pub fn with_tags_of(mut model: SemanticModel, stored: &SemanticModel) -> SemanticModel {
    fn take(tag: &mut Option<String>, from: &Option<String>) {
        if tag.is_none() {
            tag.clone_from(from);
        }
    }
    for (t, s) in model.tables.iter_mut().zip(&stored.tables) {
        take(&mut t.lineage_tag, &s.lineage_tag);
        for (c, s) in t.columns.iter_mut().zip(&s.columns) {
            take(&mut c.lineage_tag, &s.lineage_tag);
        }
        for (m, s) in t.measures.iter_mut().zip(&s.measures) {
            take(&mut m.lineage_tag, &s.lineage_tag);
        }
    }
    model
}

/// The model as a `DataModel` holds it (`docs/formats/metadata-sqlitedb.md`): without the name and
/// level of the database, without empty texts and default values, row-number columns left out.
pub fn as_stored(model: &SemanticModel) -> SemanticModel {
    /// Properties whose text stays when it is empty.
    const TEXTS: &[&str] = &["expression", "value", "name", "memberName", "content"];
    fn walk(v: &mut Value, key: &str) {
        match v {
            Value::Object(o) => {
                // what an extended property holds is the author's
                let verbatim = o.contains_key("value");
                for (k, x) in o.iter_mut().filter(|_| !verbatim) {
                    walk(x, k);
                }
                if [
                    "dataAccessOptions",
                    "automaticAggregationOptions",
                    "content",
                    "reference",
                ]
                .contains(&key)
                {
                    return;
                }
                let mode = if key == "partitions" { "default" } else { "import" };
                o.retain(|k, x| match x {
                    Value::Bool(b) => {
                        *b == ["isNullable", "isAvailableInMdx", "is_active", "isActive"]
                            .iter()
                            .all(|n| n != k)
                            || ["is_hidden", "is_active"].contains(&k.as_str())
                    }
                    Value::String(s) if s.is_empty() => TEXTS.contains(&k.as_str()),
                    Value::String(s) if k == "mode" => s != mode,
                    Value::String(s) => !DEFAULTS.contains(&(k, s)),
                    Value::Number(n) => !DEFAULT_NUMBERS
                        .iter()
                        .any(|(d, i)| d == k && n.as_i64() == Some(*i)),
                    _ => true,
                });
            }
            Value::Array(a) => a.iter_mut().for_each(|x| walk(x, key)),
            _ => {}
        }
    }
    /// Leaves out the objects a translation names and gives no text for.
    fn translated(v: &mut Value) -> bool {
        match v {
            Value::Object(o) => {
                o.retain(|k, x| k == "name" || translated(x));
                o.keys().any(|k| k != "name")
            }
            Value::Array(a) => {
                a.retain_mut(translated);
                !a.is_empty()
            }
            _ => true,
        }
    }
    let mut m = model.clone();
    m.name.clear();
    m.compatibility_level = None;
    m.database_extra.clear();
    m.extra.entry("name".to_string()).or_insert(json!("Model"));
    for t in &mut m.tables {
        t.columns.retain(|c| !c.is_row_number());
        for p in &mut t.partitions {
            p.expression = p.expression.take().filter(|e| !e.is_empty());
        }
    }
    for r in &mut m.roles {
        r.model_permission.get_or_insert_with(|| "read".into());
    }
    let mut v = serde_json::to_value(&m).unwrap();
    walk(&mut v, "");
    let mut m: SemanticModel = serde_json::from_value(v).unwrap();
    let cultures = m.extra.get_mut("cultures").and_then(Value::as_array_mut);
    for c in cultures.into_iter().flatten().filter_map(Value::as_object_mut) {
        if c.get_mut("translations").is_some_and(|t| !translated(t)) {
            c.shift_remove("translations");
        }
    }
    m
}

fn excluded() -> Value {
    json!([
        {"artifactType": 4, "reference": {"table": "T", "column": "a b"}},
        {"artifactType": 0},
    ])
}
