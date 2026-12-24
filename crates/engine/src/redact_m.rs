//! Where the text literals of a query (M) hold a secret by their place (`file.redact`): the
//! arguments of data source functions, through steps, parameters and `&` concatenations; the
//! values of credential fields, steps and parameters; the names an item access navigates to.
//!
//! Role: find token (vocabulary)

use std::collections::{BTreeMap, HashMap};

use bicraft_data::Limits;
use bicraft_data::m::scan::{Around, Placed, TextLiteral, placed, text_literals};
use bicraft_data::m::sources::{Form, Part, source_calls};

use crate::redact_find::{
    is_connection_string, is_credential_name, is_path, is_placeholder, is_plain_word, is_url,
};
use crate::redact_sql::{SqlName, names, own_names};

/// Namespaces of the M standard library: their functions read no data source.
const STD_NAMESPACES: &[&str] = &[
    "Table",
    "List",
    "Text",
    "Number",
    "Date",
    "DateTime",
    "DateTimeZone",
    "Time",
    "Duration",
    "Record",
    "Value",
    "Splitter",
    "Combiner",
    "Comparer",
    "Replacer",
    "Binary",
    "BinaryFormat",
    "Json",
    "Csv",
    "Lines",
    "Character",
    "Byte",
    "Int8",
    "Int16",
    "Int32",
    "Int64",
    "Single",
    "Double",
    "Decimal",
    "Currency",
    "Percentage",
    "Logical",
    "Expression",
    "Function",
    "Type",
    "Uri",
    "Xml",
    "Excel",
    "Parquet",
    "Pdf",
    "Cube",
    "Error",
    "Diagnostics",
    "Guid",
    "Variable",
    "Precision",
    "Order",
    "JoinKind",
    "JoinAlgorithm",
    "MissingField",
    "QuoteStyle",
    "Occurrence",
    "RoundingMode",
    "ExtraValues",
    "GroupKind",
    "Compression",
    "BinaryEncoding",
    "TextEncoding",
    "Culture",
    "Embedded",
    "Html",
];

/// Fields of an item access's record that name what is navigated to.
const NAV_FIELDS: &[&str] = &["name", "schema", "item", "database", "catalog"];

/// A secret literal of an M text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Secret {
    pub value: String,
    pub kind: &'static str,
    /// Byte range of the literal, quotes included.
    pub span: (usize, usize),
    /// Replaced at its place only: a name that may stand for something else in the model (a
    /// schema, an item, a piece of a server's name).
    pub local: bool,
}

/// The names (lower case) of the steps and parameters a data source reads its address from,
/// with the kind of what they hold.
pub(crate) type Used = HashMap<String, &'static str>;

/// A function outside the standard library (a data source).
fn is_source(call: &str) -> bool {
    match call.split_once('.') {
        Some((ns, _)) => !STD_NAMESPACES.iter().any(|s| s.eq_ignore_ascii_case(ns)),
        None => false,
    }
}

/// The kind of a value, by its content, else by its place among the source function's
/// arguments (the first: a server, a URL or a path; the second: a database).
pub(crate) fn classify(v: &str, call: Option<(&str, usize)>) -> &'static str {
    if is_connection_string(v) {
        "connection"
    } else if is_url(v) {
        "url"
    } else if is_path(v) {
        "path"
    } else {
        match call {
            Some((c, _))
                if c.to_ascii_lowercase().starts_with("odbc.")
                    || c.to_ascii_lowercase().starts_with("oledb.") =>
            {
                "connection"
            }
            Some((_, 0)) => "server",
            Some((_, 1)) => "database",
            _ => "text",
        }
    }
}

/// The literals naming what an item access navigates to, with their kind (`database`,
/// `schema` or `item`): by the record's `Kind` field, else by the field (`Schema`, `Item`,
/// `Database`; a `Name` alone in its record, as after `Sql.Databases`, names a database).
fn nav_literals(lits: &[TextLiteral]) -> Vec<(&TextLiteral, &'static str)> {
    let mut records: HashMap<usize, (usize, Option<&str>)> = HashMap::new();
    for l in lits {
        if let (Some(sel), Some(f)) = (l.selector, l.field.as_deref()) {
            let e = records.entry(sel).or_insert((0, None));
            e.0 += 1;
            if f.eq_ignore_ascii_case("kind") {
                e.1 = Some(l.value.as_str());
            }
        }
    }
    let mut out = Vec::new();
    for l in lits {
        let (Some(sel), Some(f)) = (l.selector, l.field.as_deref()) else {
            continue;
        };
        let f = f.to_ascii_lowercase();
        if !NAV_FIELDS.contains(&f.as_str()) {
            continue;
        }
        let (fields, kind) = records.get(&sel).copied().unwrap_or((1, None));
        let kind = match kind.map(str::to_ascii_lowercase).as_deref() {
            Some("database" | "catalog") => "database",
            Some("schema") => "schema",
            Some(_) => "item",
            None => match f.as_str() {
                "schema" => "schema",
                "database" | "catalog" => "database",
                "name" if fields == 1 => "database",
                _ => "item",
            },
        };
        out.push((l, kind));
    }
    out
}

/// The step, member or parameter a token is the value of: the innermost binding with no source
/// call after it, else `own`, the name of the shared expression the text is.
fn binding<'a>(p: &'a Placed, own: Option<&'a str>) -> Option<&'a str> {
    let mut found = own;
    for a in &p.around {
        match a {
            Around::Binding(n) => found = Some(n),
            Around::Call(c) if is_source(c) => found = None,
            _ => {}
        }
    }
    found
}

/// The innermost record field around a token.
fn field(p: &Placed) -> Option<&str> {
    p.around.iter().rev().find_map(|a| match a {
        Around::Field(n) => Some(&**n),
        _ => None,
    })
}

/// Whether the token is the value of a credential: in a credential field at any depth, or
/// straight in a step or parameter named as one.
fn in_credential(p: &Placed, own: Option<&str>) -> bool {
    // a parameter's metadata (`meta [Type = "Text", List = {…}, DefaultValue = …]`): only the
    // fields that hold values
    let value = |f: &str| {
        ["list", "defaultvalue", "currentvalue"]
            .iter()
            .any(|x| f.eq_ignore_ascii_case(x))
    };
    p.around
        .iter()
        .any(|a| matches!(a, Around::Field(n) if is_credential_name(n)))
        || (field(p).is_none_or(value) && binding(p, own).is_some_and(is_credential_name))
}

/// Adds to `used` the names one text's data sources read their address from. `true` when it
/// added one.
pub(crate) fn used_names(src: &str, own: Option<&str>, used: &mut Used) -> bool {
    let limits = Limits::default();
    let before = used.len();
    let add = |used: &mut Used, name: &str, kind: &'static str| {
        used.entry(name.to_lowercase()).or_insert(kind);
    };
    if let Ok((_, idents)) = text_literals(src, &limits) {
        for i in idents.iter().filter(|i| is_source(&i.call)) {
            add(used, &i.name, classify("", Some((&i.call, i.position))));
        }
    }
    for c in source_calls(src).unwrap_or_default() {
        for a in &c.args {
            let kind = role_kind(a.role.name());
            match &a.form {
                Form::Name { name, .. } => add(used, name, kind),
                Form::Concat(parts) => {
                    for p in parts {
                        if let Part::Name(n, _, _) = p {
                            add(used, n, kind);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    // a used step or parameter that is itself made of others (`Server = Host & ".corp"`)
    if let Ok(tokens) = placed(src, &limits) {
        for p in tokens.iter().filter(|p| !p.text && field(p).is_none()) {
            if let Some(kind) = binding(p, own).and_then(|b| used.get(&b.to_lowercase())).copied() {
                add(used, &p.value, kind);
            }
        }
    }
    used.len() > before
}

fn role_kind(role: &str) -> &'static str {
    match role {
        "server" | "host" | "account" | "warehouse" => "server",
        "database" => "database",
        "url" => "url",
        "path" | "folder" => "path",
        "connection_string" => "connection",
        _ => "text",
    }
}

/// The secret literals of `src` by their place, in the text's order. `own`: the shared
/// expression `src` is, `used`: what [`used_names`] found over every query. `None`: M that does
/// not read (its content is still searched).
pub(crate) fn secrets(src: &str, own: Option<&str>, used: &Used) -> Option<Vec<Secret>> {
    let limits = Limits::default();
    let (lits, _) = text_literals(src, &limits).ok()?;
    let mut by_span: HashMap<(usize, usize), (&'static str, bool)> = HashMap::new();
    // the last word wins: a credential's place, over a source's, over a navigated name
    for (l, kind) in nav_literals(&lits) {
        by_span.insert(l.span, (kind, kind != "database"));
    }
    for c in source_calls(src).unwrap_or_default() {
        for a in &c.args {
            let kind = role_kind(a.role.name());
            match &a.form {
                Form::StepText(_, l) => {
                    by_span.insert((l.start, l.end), (kind, false));
                }
                Form::Concat(parts) => {
                    for p in parts {
                        if let Part::Text(l) = p {
                            by_span.insert((l.start, l.end), (kind, true));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    for l in &lits {
        if let Some((call, pos)) = l.call.as_ref().filter(|(c, _)| is_source(c)) {
            by_span.insert(l.span, (classify(&l.value, Some((call, *pos))), false));
        }
    }
    let mut out = Vec::new();
    for p in placed(src, &limits).ok()?.into_iter().filter(|p| p.text) {
        let v = p.value.trim();
        if is_plain_word(v) || is_placeholder(v) {
            continue;
        }
        let mut hit = by_span.get(&p.span).copied();
        if hit.is_none()
            && field(&p).is_none_or(|f| {
                ["list", "defaultvalue", "currentvalue"]
                    .iter()
                    .any(|x| f.eq_ignore_ascii_case(x))
            })
            && let Some(kind) = binding(&p, own).and_then(|b| used.get(&b.to_lowercase()))
            // a step's own call (`Text.Lower("…")`) or a parameter's value
            && !p.around.iter().any(|a| matches!(a, Around::Call(c) if is_source(c)))
        {
            hit = Some((kind, false));
        }
        if in_credential(&p, own) {
            hit = Some(("credential", false));
        }
        let Some((kind, local)) = hit else { continue };
        // what the value says of itself is truer than its place
        let kind = match classify(v, None) {
            "text" if kind == "url" => "server",
            "text" if kind == "path" => "text",
            "text" => kind,
            own if kind == "credential" && own != "connection" => kind,
            own => own,
        };
        // a piece of a name is replaced at its place; a whole address everywhere
        let local = local && !matches!(kind, "url" | "path" | "connection" | "credential");
        out.push(Secret {
            value: v.to_string(),
            kind,
            span: p.span,
            local,
        });
    }
    Some(out)
}

/// The literals of `src` that hold native SQL, by their spans, with the names each reads from
/// (their ranges in the literal's value): the text of `Value.NativeQuery`
/// and of a source's `Query` option, whole, in pieces joined with `&`, or through a step.
pub(crate) fn sql_literals(src: &str) -> BTreeMap<(usize, usize), Vec<SqlName>> {
    let limits = Limits::default();
    let native = |c: &str| c.eq_ignore_ascii_case("Value.NativeQuery");
    let Ok((_, idents)) = text_literals(src, &limits) else {
        return BTreeMap::new();
    };
    let steps: Vec<&str> = idents
        .iter()
        .filter(|i| i.position == 1 && native(&i.call))
        .map(|i| i.name.as_str())
        .collect();
    let holds = |p: &Placed| match p.around.last() {
        Some(Around::Call(c)) => native(c),
        Some(Around::Field(f)) => f.eq_ignore_ascii_case("Query"),
        Some(Around::Binding(b)) => steps.iter().any(|s| s.eq_ignore_ascii_case(b)),
        None => false,
    };
    let sql: Vec<Placed> = placed(src, &limits)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.text && holds(p))
        .collect();
    // one text may be in several pieces
    let own: Vec<String> = sql.iter().flat_map(|p| own_names(&p.value)).collect();
    sql.iter().map(|p| (p.span, names(&p.value, &own))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(src: &str) -> Vec<(String, &'static str, bool)> {
        let mut used = Used::new();
        while used_names(src, None, &mut used) {}
        secrets(src, None, &used)
            .unwrap()
            .into_iter()
            .map(|s| (s.value, s.kind, s.local))
            .collect()
    }

    #[test]
    fn literals_are_secret_by_their_place() {
        let got = of(
            "let host = \"h1\", srv = host & \".corp\", db = Text.Trim(\"d1 \"), ApiKey = \"k1\", \
             Source = Sql.Database(srv, db), T = Source{[Schema = \"dbo\", Item = \"Orders\"]}[Data], \
             W = Web.Contents(\"https://x.example/\" & \"tail\", [Headers = [Authorization = \"Basic \" & \
             Binary.ToText(Text.ToBinary(\"u:p\"))], Query = [format = \"json\"]]), \
             R = Table.SelectColumns(T, {\"City\"}) in R",
        );
        let has = |v: &str, k: &str| got.iter().any(|(a, b, _)| a == v && *b == k);
        assert!(has("h1", "server") && has(".corp", "server"), "{got:?}");
        assert!(has("d1", "database"), "{got:?}");
        assert!(has("k1", "credential") && has("u:p", "credential"), "{got:?}");
        assert!(has("https://x.example/", "url"), "{got:?}");
        assert!(got.contains(&("dbo".into(), "schema", true)), "{got:?}");
        for plain in ["City", "json", "Basic"] {
            assert!(!got.iter().any(|(v, _, _)| v == plain), "{plain}: {got:?}");
        }
        // a parameter: its value and its allowed values, not its type
        let mut used = Used::new();
        used_names("Sql.Database(Srv, \"d\")", None, &mut used);
        let p = "\"dev\" meta [IsParameterQuery = true, Type = \"Text\", List = {\"dev\", \"prod\"}, DefaultValue = \"dev\"]";
        let v: Vec<String> = secrets(p, Some("Srv"), &used)
            .unwrap()
            .into_iter()
            .map(|s| s.value)
            .collect();
        assert_eq!(v, ["dev", "dev", "prod", "dev"]);
    }
}
