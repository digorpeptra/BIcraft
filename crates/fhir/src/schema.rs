//! A resource type's columns from the server's StructureDefinition of it (HL7 FHIR R4,
//! `structuredefinition.html` and `elementdefinition.html`: `snapshot.element[]`, each with its
//! `path`, `max` and `type[].code`; `json.html` for the JSON names of choice elements;
//! `datatypes.html` for the primitive types), read with `GET [base]/StructureDefinition/<Type>`.
//!
//! The columns are `resourceType`, then each top-level element of the snapshot in its order (a
//! choice element `value[x]` one column per type, `valueQuantity`, `valueString`, as JSON names
//! it), then `<referenceId>`. An element of at most one value whose type is a primitive FHIR
//! defines is typed: `date` a date, `dateTime` and `instant` a date-time with its offset,
//! `boolean` a logical, `integer`, `positiveInt` and `unsignedInt` a whole number, `decimal` a
//! decimal, `code`, `string` and the other text primitives text. A value that does not have its
//! element's form (a partial date such as `1979`, a date-time without a time) stays the text the
//! server sent. Other elements are untyped, read as [`crate::bundle`] reads them.
//!
//! Role: parse schema column

use bicraft_data::connect::{RemoteColumn, RemoteType, RemoteValue, ticks_below};
use serde_json::{Map, Value};

use crate::bundle::{self, MAX_COLUMNS, REFERENCE_ID};

/// What an element holds, as far as its columns' type and search parameters go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Date,
    /// `dateTime` or `instant`.
    DateTime,
    Boolean,
    /// `integer`, `positiveInt`, `unsignedInt`.
    Integer,
    Decimal,
    /// `code`: a token search parameter may match it.
    Code,
    /// `string`: a string search parameter may match it.
    String,
    /// Other text primitives (`id`, `uri`, `markdown`…).
    Text,
    /// A complex type, a repeated element or an element of no known type: untyped.
    Other,
}

/// A column of a resource type's table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    /// The JSON name (`birthDate`, `deceasedBoolean`).
    pub name: String,
    pub kind: Kind,
}

fn kind(code: &str) -> Kind {
    match code {
        "date" => Kind::Date,
        "dateTime" | "instant" => Kind::DateTime,
        "boolean" => Kind::Boolean,
        "integer" | "positiveInt" | "unsignedInt" => Kind::Integer,
        "decimal" => Kind::Decimal,
        "code" => Kind::Code,
        "string" => Kind::String,
        "id"
        | "uri"
        | "url"
        | "canonical"
        | "markdown"
        | "oid"
        | "uuid"
        | "http://hl7.org/fhirpath/System.String" => Kind::Text,
        _ => Kind::Other,
    }
}

/// The type code with its first letter in upper case, as a choice element's JSON name ends.
fn suffix(code: &str) -> Option<String> {
    let mut c = code.chars();
    let first = c.next().filter(char::is_ascii_alphabetic)?;
    let rest: String = c.collect();
    rest.chars()
        .all(|x| x.is_ascii_alphanumeric())
        .then(|| format!("{}{rest}", first.to_ascii_uppercase()))
}

/// The top-level elements of `ty` its StructureDefinition `data` describes, in order (at most
/// [`MAX_COLUMNS`]); an error when it is not a resource's StructureDefinition of `ty` with a
/// snapshot.
pub fn read_definition(data: &[u8], ty: &str) -> Result<Vec<Element>, String> {
    let o = match serde_json::from_slice::<Value>(data) {
        Ok(Value::Object(o)) => o,
        Ok(_) => return Err("the answer is not a JSON object".into()),
        Err(e) => return Err(format!("the answer is not JSON: {e}")),
    };
    let text = |k: &str| o.get(k).and_then(Value::as_str);
    if text("resourceType") != Some("StructureDefinition")
        || text("type") != Some(ty)
        || text("kind") != Some("resource")
    {
        return Err(format!(
            "the answer is not the StructureDefinition of the resource {ty}"
        ));
    }
    let elements = o
        .get("snapshot")
        .and_then(|s| s.get("element"))
        .and_then(Value::as_array)
        .ok_or("the StructureDefinition has no snapshot")?;
    let mut out: Vec<Element> = vec![Element {
        name: "resourceType".into(),
        kind: Kind::Text,
    }];
    for e in elements {
        let Some(name) = e
            .get("path")
            .and_then(Value::as_str)
            .and_then(|p| p.strip_prefix(ty))
            .and_then(|p| p.strip_prefix('.'))
        else {
            continue;
        };
        let (base, choice) = match name.strip_suffix("[x]") {
            Some(b) => (b, true),
            None => (name, false),
        };
        let max = e.get("max").and_then(Value::as_str).unwrap_or("*");
        if base.is_empty() || !base.chars().all(|c| c.is_ascii_alphanumeric()) || max == "0" {
            continue;
        }
        let single = max == "1";
        let codes: Vec<&str> = e
            .get("type")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .filter_map(|t| t.get("code").and_then(Value::as_str))
            .collect();
        let mut add = |name: String, kind: Kind| {
            if out.iter().any(|x| x.name == name) || name == REFERENCE_ID {
                return Ok(());
            }
            if out.len() >= MAX_COLUMNS {
                return Err(format!("more than {MAX_COLUMNS} elements"));
            }
            out.push(Element { name, kind });
            Ok(())
        };
        if choice {
            for code in codes {
                if let Some(s) = suffix(code) {
                    add(
                        format!("{base}{s}"),
                        if single { kind(code) } else { Kind::Other },
                    )?;
                }
            }
        } else {
            let k = match codes.as_slice() {
                [code] if single => kind(code),
                _ => Kind::Other,
            };
            add(base.to_string(), k)?;
        }
    }
    Ok(out)
}

fn digits(s: &str) -> Option<u32> {
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

/// `YYYY-MM-DD`.
fn date(s: &str) -> Option<(i32, u8, u8)> {
    let (y, m, d) = (s.get(..4)?, s.get(5..7)?, s.get(8..)?);
    if s.len() != 10 || s.get(4..5)? != "-" || s.get(7..8)? != "-" {
        return None;
    }
    let (y, m, d) = (digits(y)?, digits(m)?, digits(d)?);
    ((1..=12).contains(&m) && (1..=31).contains(&d) && y >= 1)
        .then(|| {
            Some((
                i32::try_from(y).ok()?,
                u8::try_from(m).ok()?,
                u8::try_from(d).ok()?,
            ))
        })
        .flatten()
}

/// `YYYY-MM-DDThh:mm:ss[.fff…](Z|±hh:mm)`: the date, milliseconds of the day and the offset.
fn date_time(s: &str) -> Option<RemoteValue> {
    let (year, month, day) = date(s.get(..10)?)?;
    let rest = s.get(10..)?.strip_prefix('T')?;
    let (h, mi, sec) = (
        digits(rest.get(..2)?)?,
        digits(rest.get(3..5)?)?,
        digits(rest.get(6..8)?)?,
    );
    if rest.get(2..3)? != ":" || rest.get(5..6)? != ":" || h > 23 || mi > 59 || sec > 59 {
        return None;
    }
    let mut tail = rest.get(8..)?;
    let mut millis = 0;
    if let Some(f) = tail.strip_prefix('.') {
        let n = f.bytes().take_while(u8::is_ascii_digit).count();
        let frac = f.get(..n)?;
        millis =
            digits(frac.get(..n.min(3))?)? * 10u32.pow(3u32.saturating_sub(u32::try_from(n.min(3)).ok()?));
        tail = f.get(n..)?;
    }
    let offset_minutes: i16 = match tail {
        "Z" => 0,
        _ => {
            let sign = match tail.get(..1)? {
                "+" => 1,
                "-" => -1,
                _ => return None,
            };
            let (oh, om) = (digits(tail.get(1..3)?)?, digits(tail.get(4..)?)?);
            if tail.len() != 6 || tail.get(3..4)? != ":" || om > 59 || oh * 60 + om > 14 * 60 {
                return None;
            }
            sign * i16::try_from(oh * 60 + om).ok()?
        }
    };
    let whole = RemoteValue::DateTimeZone {
        year,
        month,
        day,
        millis: ((h * 60 + mi) * 60 + sec) * 1000 + millis,
        offset_minutes,
    };
    Some(whole.finer(ticks_below(rest)))
}

/// A value of an element of `kind`, typed when it has the element's form.
fn typed(kind: Kind, v: Value) -> Result<RemoteValue, String> {
    Ok(match (kind, &v) {
        (Kind::Date, Value::String(s)) => match date(s) {
            Some((year, month, day)) => RemoteValue::Date { year, month, day },
            None => RemoteValue::Text(s.clone()),
        },
        (Kind::DateTime, Value::String(s)) => date_time(s).unwrap_or_else(|| RemoteValue::Text(s.clone())),
        (Kind::Decimal, Value::Number(n)) => RemoteValue::Decimal(n.to_string()),
        _ => bundle::value_in(v, 1)?,
    })
}

/// The column of an element.
pub fn column(e: &Element) -> RemoteColumn {
    let ty = match e.kind {
        Kind::Date => RemoteType::Date,
        Kind::DateTime => RemoteType::DateTimeZone,
        Kind::Boolean => RemoteType::Logical,
        Kind::Integer => RemoteType::Int64,
        Kind::Decimal => RemoteType::Decimal,
        Kind::Code | Kind::String | Kind::Text => RemoteType::Text,
        Kind::Other => RemoteType::Any,
    };
    RemoteColumn {
        name: e.name.clone(),
        ty,
        // filters on these columns run here, in M's semantics ([`bicraft_data::connect::Pred::holds`])
        comparable: ty != RemoteType::Any,
        padded_text: false,
        binary_collation: None,
    }
}

/// The columns of a table of `elements`, then `<referenceId>`.
pub fn columns(elements: &[Element]) -> Vec<RemoteColumn> {
    let mut out: Vec<RemoteColumn> = elements.iter().map(column).collect();
    out.push(column(&Element {
        name: REFERENCE_ID.into(),
        kind: Kind::Text,
    }));
    out
}

/// The row of `resource` over the columns of `elements` (elements it lacks null, elements the
/// definition does not list left out), then its `<referenceId>`.
pub fn row(elements: &[Element], mut resource: Map<String, Value>) -> Result<Vec<RemoteValue>, String> {
    let reference = bundle::reference(&resource);
    let mut out = Vec::with_capacity(elements.len().saturating_add(1));
    for e in elements {
        out.push(match resource.remove(&e.name) {
            Some(v) => typed(e.kind, v)?,
            None => RemoteValue::Null,
        });
    }
    out.push(reference);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn definition() -> Value {
        json!({"resourceType": "StructureDefinition", "id": "Patient", "type": "Patient", "kind": "resource",
        "snapshot": {"element": [
            {"path": "Patient", "max": "*"},
            {"path": "Patient.id", "max": "1", "type": [{"code": "http://hl7.org/fhirpath/System.String"}]},
            {"path": "Patient.active", "max": "1", "type": [{"code": "boolean"}]},
            {"path": "Patient.name", "max": "*", "type": [{"code": "HumanName"}]},
            {"path": "Patient.name.family", "max": "1", "type": [{"code": "string"}]},
            {"path": "Patient.gender", "max": "1", "type": [{"code": "code"}]},
            {"path": "Patient.birthDate", "max": "1", "type": [{"code": "date"}]},
            {"path": "Patient.deceased[x]", "max": "1", "type": [{"code": "boolean"}, {"code": "dateTime"}]},
            {"path": "Patient.photo", "max": "0", "type": [{"code": "Attachment"}]},
            {"path": "Patient.bad name", "max": "1", "type": [{"code": "string"}]}
        ]}})
    }

    #[test]
    fn a_definition_gives_typed_top_level_columns() {
        let d = read_definition(definition().to_string().as_bytes(), "Patient").unwrap();
        let got: Vec<(&str, Kind)> = d.iter().map(|e| (e.name.as_str(), e.kind)).collect();
        assert_eq!(
            got,
            [
                ("resourceType", Kind::Text),
                ("id", Kind::Text),
                ("active", Kind::Boolean),
                ("name", Kind::Other),
                ("gender", Kind::Code),
                ("birthDate", Kind::Date),
                ("deceasedBoolean", Kind::Boolean),
                ("deceasedDateTime", Kind::DateTime)
            ]
        );
        assert!(read_definition(definition().to_string().as_bytes(), "Observation").is_err());
        assert!(read_definition(b"{\"resourceType\":\"StructureDefinition\"}", "Patient").is_err());
    }

    #[test]
    fn values_typed_only_in_their_form() {
        assert_eq!(
            typed(Kind::Date, json!("1979-05-02")).unwrap(),
            RemoteValue::Date {
                year: 1979,
                month: 5,
                day: 2
            }
        );
        for partial in ["1979", "1979-05", "1979-13-01", "79-05-02"] {
            assert_eq!(
                typed(Kind::Date, json!(partial)).unwrap(),
                RemoteValue::Text(partial.into())
            );
        }
        assert_eq!(
            typed(Kind::DateTime, json!("2020-01-02T03:04:05.600123+02:00")).unwrap(),
            RemoteValue::DateTimeZone {
                year: 2020,
                month: 1,
                day: 2,
                millis: (3 * 3600 + 4 * 60 + 5) * 1000 + 600,
                offset_minutes: 120
            }
            .finer(1230)
        );
        for partial in [
            "2020-01-02",
            "2020-01-02T03:04",
            "2020-01-02T03:04:05",
            "2020-01-02T03:04:05+2:00",
        ] {
            assert_eq!(
                typed(Kind::DateTime, json!(partial)).unwrap(),
                RemoteValue::Text(partial.into())
            );
        }
        assert_eq!(
            typed(Kind::Decimal, json!(1.5)).unwrap(),
            RemoteValue::Decimal("1.5".into())
        );
        assert_eq!(
            typed(Kind::Boolean, json!(true)).unwrap(),
            RemoteValue::Logical(true)
        );
    }
}
