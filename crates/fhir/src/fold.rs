//! Query folding: the filters of a `Table.SelectRows` sent to the server as search parameters
//! (HL7 FHIR R4, `search.html`; Microsoft Learn, *FHIR*, *FHIR query folding*:
//! `[birthDate] < #date(1980, 1, 1)` folds into `birthdate=lt1980-01-01`).
//!
//! A filter on a typed column ([`crate::schema`]) folds into the search parameter the
//! CapabilityStatement declares for the resource type (`rest[].resource[].searchParam[]`) under
//! the column's name in lower case, with a matching type, and defined by FHIR itself (no
//! `definition`, or one under `http://hl7.org/fhir/SearchParameter/`): a parameter the server did
//! not declare is never sent. What folds:
//!
//! | Filter | Column | Parameter |
//! |---|---|---|
//! | `=`, `<`, `<=`, `>`, `>=` a date | `date` | `date`: `eq`, `lt`, `le`, `gt`, `ge` and the date |
//! | `=` a text, `List.Contains` of texts | `code` | `token`: the code(s), `,` between them |
//! | `=` a text, `List.Contains` of texts | `string` | `string`: the text(s) |
//! | `=` true or false | `boolean` | `token`: `true`, `false` |
//! | `=`, `<`, `<=`, `>`, `>=` a whole number | `integer`, `decimal` | `number`: `eq`… and the number |
//!
//! and each part of an `and`. Each such search answers every resource the filter keeps, and may
//! answer more (a string search also matches the texts that start with the value, in any case; a
//! partial date overlaps a range): every filter is applied again to the rows read, so the table
//! is the same whether a filter folds or not. `<>`, `or`, null tests and filters on other columns
//! do not fold; they are applied to the rows read.
//!
//! Role: convert filter query

use bicraft_data::connect::{CmpOp, Literal, Pred};
use serde_json::Value;

use crate::schema::{Element, Kind};

/// The type of a search parameter (`searchParam[].type`) this module folds into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamType {
    Date,
    Token,
    String,
    Number,
}

/// A search parameter the server declares for a resource type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    pub name: String,
    pub ty: ParamType,
}

/// Most search parameters read for one resource type.
const MAX_PARAMS: usize = 4096;
/// Where FHIR's own search parameters are defined.
const CORE: &str = "http://hl7.org/fhir/SearchParameter/";

/// The search parameters of `ty` the CapabilityStatement `cs` declares, of the types that fold
/// and defined by FHIR itself.
pub fn read_params(cs: &Value, ty: &str) -> Vec<Param> {
    let mut out = Vec::new();
    let rests = cs
        .get("rest")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    for rest in rests {
        if rest
            .get("mode")
            .and_then(Value::as_str)
            .is_some_and(|m| m != "server")
        {
            continue;
        }
        let resources = rest
            .get("resource")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        for r in resources
            .iter()
            .filter(|r| r.get("type").and_then(Value::as_str) == Some(ty))
        {
            let params = r
                .get("searchParam")
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice);
            for p in params {
                let (Some(name), Some(kind)) = (
                    p.get("name").and_then(Value::as_str),
                    p.get("type").and_then(Value::as_str),
                ) else {
                    continue;
                };
                let ty = match kind {
                    "date" => ParamType::Date,
                    "token" => ParamType::Token,
                    "string" => ParamType::String,
                    "number" => ParamType::Number,
                    _ => continue,
                };
                let core = match p.get("definition") {
                    None | Some(Value::Null) => true,
                    Some(d) => d.as_str().is_some_and(|d| d.starts_with(CORE)),
                };
                let plain = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
                if core && plain && out.len() < MAX_PARAMS {
                    out.push(Param {
                        name: name.to_string(),
                        ty,
                    });
                }
            }
        }
    }
    out
}

/// `v` as a search value: `\`, `,`, `|` and `$` escaped with `\` (`search.html`, *Escaping
/// Search Parameters*), then percent-encoded but for unreserved characters.
fn escaped(v: &str) -> String {
    let mut out = String::new();
    for c in v.chars() {
        if matches!(c, '\\' | ',' | '|' | '$') {
            out.push_str("%5C");
        }
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~') {
            out.push(c);
        } else {
            let mut b = [0u8; 4];
            for x in c.encode_utf8(&mut b).bytes() {
                out.push_str(&format!("%{x:02X}"));
            }
        }
    }
    out
}

fn prefix(op: CmpOp) -> Option<&'static str> {
    Some(match op {
        CmpOp::Eq => "eq",
        CmpOp::Lt => "lt",
        CmpOp::Le => "le",
        CmpOp::Gt => "gt",
        CmpOp::Ge => "ge",
        CmpOp::Ne => return None,
    })
}

/// A literal as the value of a parameter of type `ty` over an element of kind `kind`.
fn value(kind: Kind, ty: ParamType, v: &Literal) -> Option<String> {
    match (kind, ty, v) {
        (Kind::Date, ParamType::Date, Literal::Date { year, month, day }) if (1..=9999).contains(year) => {
            Some(format!("{year:04}-{month:02}-{day:02}"))
        }
        (Kind::Code, ParamType::Token, Literal::Text(t))
        | (Kind::String, ParamType::String, Literal::Text(t))
            if !t.is_empty() =>
        {
            Some(escaped(t))
        }
        (Kind::Boolean, ParamType::Token, Literal::Logical(b)) => Some(b.to_string()),
        (Kind::Integer | Kind::Decimal, ParamType::Number, Literal::Int(n)) => Some(n.to_string()),
        _ => None,
    }
}

/// The parameter of `column`, when the server declares one this module folds into.
fn param<'a>(column: &str, elements: &[Element], params: &'a [Param]) -> Option<(Kind, &'a Param)> {
    let e = elements.iter().find(|e| e.name == column)?;
    let name = column.to_ascii_lowercase();
    params.iter().find(|p| p.name == name).map(|p| (e.kind, p))
}

fn fold_one(pred: &Pred, elements: &[Element], params: &[Param], out: &mut Vec<(String, String)>) {
    match pred {
        Pred::And(parts) => {
            for p in parts {
                fold_one(p, elements, params, out);
            }
        }
        Pred::Compare { column, op, value: v } => {
            let Some((kind, p)) = param(column, elements, params) else {
                return;
            };
            let ordered = matches!(p.ty, ParamType::Date | ParamType::Number);
            let Some(text) = value(kind, p.ty, v) else {
                return;
            };
            match (ordered, prefix(*op)) {
                (true, Some(pre)) => out.push((p.name.clone(), format!("{pre}{text}"))),
                (false, Some("eq")) => out.push((p.name.clone(), text)),
                _ => {}
            }
        }
        Pred::In { column, values } => {
            let Some((kind, p)) = param(column, elements, params) else {
                return;
            };
            let texts: Option<Vec<String>> = values.iter().map(|v| value(kind, p.ty, v)).collect();
            if let Some(texts) = texts.filter(|t| !t.is_empty()) {
                out.push((p.name.clone(), texts.join(",")));
            }
        }
        Pred::IsNull(_)
        | Pred::NotNull(_)
        | Pred::Or(_)
        | Pred::Not(_)
        | Pred::AnyCase { .. }
        | Pred::Among { .. }
        | Pred::Collated { .. } => {}
    }
}

/// The search parameters (name, value as sent) `filter` folds into over a table of `elements`,
/// given the parameters the server declares for its resource type.
pub fn parameters(filter: &[Pred], elements: &[Element], params: &[Param]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for p in filter {
        fold_one(p, elements, params, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn elements() -> Vec<Element> {
        [
            ("birthDate", Kind::Date),
            ("gender", Kind::Code),
            ("active", Kind::Boolean),
            ("name", Kind::Other),
            ("family", Kind::String),
        ]
        .into_iter()
        .map(|(n, kind)| Element { name: n.into(), kind })
        .collect()
    }

    fn cs() -> Value {
        json!({"resourceType": "CapabilityStatement", "rest": [{"mode": "server", "resource": [
            {"type": "Observation", "searchParam": [{"name": "gender", "type": "token"}]},
            {"type": "Patient", "searchParam": [
                {"name": "birthdate", "definition": "http://hl7.org/fhir/SearchParameter/individual-birthdate", "type": "date"},
                {"name": "gender", "type": "token"},
                {"name": "active", "type": "token"},
                {"name": "family", "type": "string"},
                {"name": "name", "type": "string"},
                {"name": "custom", "definition": "http://example.org/SearchParameter/x", "type": "token"},
                {"name": "bad name", "type": "token"},
                {"name": "general-practitioner", "type": "reference"}]}]}]})
    }

    fn cmp(column: &str, op: CmpOp, value: Literal) -> Pred {
        Pred::Compare {
            column: column.into(),
            op,
            value,
        }
    }

    #[test]
    fn declared_core_parameters_of_the_type() {
        let names: Vec<String> = read_params(&cs(), "Patient")
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(names, ["birthdate", "gender", "active", "family", "name"]);
    }

    #[test]
    fn filters_fold_into_their_parameters() {
        let params = read_params(&cs(), "Patient");
        let date = Literal::Date {
            year: 1980,
            month: 1,
            day: 1,
        };
        let filter = vec![Pred::And(vec![
            cmp("birthDate", CmpOp::Lt, date.clone()),
            cmp("gender", CmpOp::Eq, Literal::Text("fe,m|a$le\\é".into())),
        ])];
        assert_eq!(
            parameters(&filter, &elements(), &params),
            [
                ("birthdate".to_string(), "lt1980-01-01".to_string()),
                (
                    "gender".to_string(),
                    "fe%5C%2Cm%5C%7Ca%5C%24le%5C%5C%C3%A9".to_string()
                )
            ]
        );
        let one = |p: Pred| parameters(&[p], &elements(), &params);
        assert_eq!(
            one(Pred::In {
                column: "gender".into(),
                values: vec![Literal::Text("female".into()), Literal::Text("other".into())]
            }),
            [("gender".to_string(), "female,other".to_string())]
        );
        assert_eq!(
            one(cmp("active", CmpOp::Eq, Literal::Logical(true))),
            [("active".to_string(), "true".to_string())]
        );
        // not folded: `<>`, an order on a token, null tests, `or`, an untyped or undeclared column
        for p in [
            cmp("birthDate", CmpOp::Ne, date.clone()),
            cmp("gender", CmpOp::Lt, Literal::Text("m".into())),
            cmp("family", CmpOp::Eq, Literal::Text(String::new())),
            Pred::IsNull("birthDate".into()),
            Pred::Or(vec![cmp("birthDate", CmpOp::Lt, date.clone())]),
            cmp("name", CmpOp::Eq, Literal::Text("x".into())),
            cmp("deceased", CmpOp::Eq, Literal::Logical(true)),
        ] {
            assert!(one(p.clone()).is_empty(), "{p:?}");
        }
        // the server declares no `birthdate` for Observation
        let obs = read_params(&cs(), "Observation");
        assert!(parameters(&[cmp("birthDate", CmpOp::Lt, date)], &elements(), &obs).is_empty());
    }
}
