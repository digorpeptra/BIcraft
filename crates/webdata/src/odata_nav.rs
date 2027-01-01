//! The structured values of an OData entity (G69): complex properties as records (nested),
//! collection properties as lists, `Edm.Duration` and v3 `Edm.Time` properties as durations, and
//! navigation properties as values read only when used: one entity a record
//! ([`RemoteValue::Entity`], [`EntityLink`]), a collection of them a table ([`RemoteValue::Rows`],
//! [`EntityRows`]), each fetched from its URL on the feed's origin with the feed's credentials and
//! headers. A navigation property the payload already holds (`$expand`) is read inline instead.
//!
//! The URL of a navigation property is its `@odata.navigationLink` (v3 `navigationLinkUrl`,
//! verbose `__deferred.uri`) when the payload gives one, else the entity's URL (`@odata.id`, v3
//! `odata.id`, verbose `__metadata.uri`, else its set's URL and key) followed by the property's
//! name (OData v4 *Part 2: URL Conventions*, §4.3 and §4.4).
//!
//! A singleton of the service is an entity read when used ([`singleton`]), and a function import
//! an M function ([`Function`]) that sends `Name(p=…)` (v2/v3 `Name?p=…`) when called.
//!
//! Bounds: a complex value nests at most [`MAX_DEPTH`] deep, a collection value holds at most the
//! evaluation's row cap, navigation links (and nested `$expand` levels read inline) are followed
//! at most [`MAX_LINKS`] deep (a cycle of links stops there), the pages of a collection stop at
//! the client's page cap or when a next link repeats one already read, and a feed's functions are
//! called at most [`MAX_CALLS`] times. See docs/formats/odata.md, *Navigation, complex and
//! collection columns* and *Singletons and function imports*.
//!
//! Role: load value connector

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use bicraft_data::connect::{
    Arg, ConnectError, ConnectErrorKind, FnParam, Lazy, LazyRecord, LazyRows, Literal, RemoteFunction,
    RemoteRows, RemoteType, RemoteValue,
};
use serde_json::{Map, Value};

use crate::csdl::{FunctionImport, Metadata, Parameter, Property, Returns, Shape};
use crate::http::{self, Client, net, source, unsupported};
use crate::odata::{self, Options};

/// Deepest nesting of complex values (and collections of them) read.
pub const MAX_DEPTH: usize = 32;
/// Most navigation links followed from a feed's entity set to reach a value.
pub const MAX_LINKS: usize = 32;
/// Most calls of a feed's function imports.
pub const MAX_CALLS: usize = 10_000;

/// What every value read from one feed shares: the service, its metadata and the request
/// options (the custom query options without `$expand`).
pub struct Service {
    pub client: Arc<Client>,
    pub opts: Options,
    pub metadata: Arc<Metadata>,
    /// A v2 or v3 service (key literals of `Edm.Int64` and `Edm.Guid` keys differ).
    pub legacy: bool,
    /// Sends no request: a value that needs one fails (the fuzz targets).
    pub offline: bool,
    /// The calls of the feed's function imports so far ([`MAX_CALLS`]).
    pub calls: AtomicUsize,
}

impl std::fmt::Debug for Service {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Service")
            .field("url", &self.opts.url)
            .finish_non_exhaustive()
    }
}

impl Service {
    fn refuse_offline(&self, url: &str) -> Result<(), ConnectError> {
        if self.offline {
            return Err(net(format!(
                "OData.Feed: {} is not read offline",
                http::clip(url)
            )));
        }
        Ok(())
    }
}

/// Where the entities of a page live: the URL of their collection (an entity set, or a
/// collection-valued navigation property), and how many links were followed to reach them.
#[derive(Debug, Clone)]
pub struct Place {
    pub collection: Option<String>,
    pub links: usize,
}

fn mismatch(v: &Value, p: &Property) -> ConnectError {
    net(format!(
        "OData.Feed: the value `{}` of the {} property `{}` does not read as its type",
        http::clip(&v.to_string()),
        p.edm,
        p.name
    ))
}

/// A structural property's value: a primitive, a duration, a complex value (a record of its
/// type's properties) or a collection (a list); `depth` complex values deep, `budget` the
/// collection items still allowed.
pub fn structural(
    v: &Value,
    p: &Property,
    m: &Metadata,
    depth: usize,
    budget: &mut usize,
) -> Result<RemoteValue, ConnectError> {
    if v.is_null() {
        return Ok(RemoteValue::Null);
    }
    match &p.shape {
        Shape::Primitive => odata::value(v, p.ty).ok_or_else(|| mismatch(v, p)),
        Shape::Duration => v
            .as_str()
            .and_then(odata::duration)
            .map(|ticks| RemoteValue::Duration { ticks })
            .ok_or_else(|| mismatch(v, p)),
        Shape::Complex(t) => {
            if depth >= MAX_DEPTH {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!(
                        "OData.Feed: the property `{}` nests complex values more than {MAX_DEPTH} deep",
                        p.name
                    ),
                ));
            }
            let obj = v.as_object().ok_or_else(|| mismatch(v, p))?;
            let fields = m.complex.get(t).ok_or_else(|| {
                net(format!(
                    "OData.Feed: the metadata does not describe the complex type `{t}`"
                ))
            })?;
            let mut out = Vec::with_capacity(fields.len());
            for f in fields {
                let fv = obj.get(&f.name).unwrap_or(&Value::Null);
                out.push((f.name.clone(), structural(fv, f, m, depth + 1, budget)?));
            }
            Ok(RemoteValue::Record(out))
        }
        Shape::Collection(item) => {
            // v2 verbose JSON wraps a collection in `results`
            let items = v
                .as_array()
                .or_else(|| v.get("results").and_then(Value::as_array))
                .ok_or_else(|| mismatch(v, p))?;
            if items.len() > *budget {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!(
                        "OData.Feed: the collection property `{}` holds more values than the row cap allows",
                        p.name
                    ),
                ));
            }
            *budget -= items.len();
            let mut out = Vec::with_capacity(items.len());
            for x in items {
                out.push(structural(x, item, m, depth + 1, budget)?);
            }
            Ok(RemoteValue::List(out))
        }
        Shape::Undeclared | Shape::Navigation { .. } => Err(net(format!(
            "OData.Feed: the property `{}` is not a structural value",
            p.name
        ))),
    }
}

/// A literal written in a URL's path, where a `/` of its own would end a segment.
fn in_path(literal: &str) -> String {
    http::encode(literal).replace('/', "%2F")
}

/// A key value in the URL syntax (`5`, `'O''Hara'`, a GUID; v2/v3 `5L` and `guid'…'`).
fn key_literal(v: &Value, p: &Property, legacy: bool) -> Option<String> {
    match (p.edm.as_str(), v) {
        ("Edm.String", Value::String(s)) => Some(format!("'{}'", in_path(&s.replace('\'', "''")))),
        ("Edm.Guid", Value::String(s)) if s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') => {
            Some(if legacy { format!("guid'{s}'") } else { s.clone() })
        }
        ("Edm.Int64", _) if legacy => odata::value(v, p.ty).and_then(|x| match x {
            RemoteValue::Int(i) => Some(format!("{i}L")),
            _ => None,
        }),
        ("Edm.SByte" | "Edm.Byte" | "Edm.Int16" | "Edm.Int32" | "Edm.Int64", _) => odata::value(v, p.ty)
            .and_then(|x| match x {
                RemoteValue::Int(i) => Some(i.to_string()),
                _ => None,
            }),
        _ => None,
    }
}

/// An absolute URL from a payload, resolved against `at` (`None`: not a URL of the origin of the
/// feed `home`, or not an http URL).
fn absolute(link: &str, at: &str, home: &str) -> Option<String> {
    let url = http::on_origin(&http::resolve(at, &http::escape(link)), home)?;
    http::check_url(&url).is_ok().then_some(url)
}

/// The next page's URL a page read at `at` names, `None` when it is the last one. A page that
/// goes on elsewhere than on the feed's origin is an error, not the end of the rows.
pub fn next_page(
    link: Option<&str>,
    at: &str,
    home: &str,
    what: &str,
) -> Result<Option<String>, ConnectError> {
    let Some(link) = link else { return Ok(None) };
    absolute(link, at, home).map(Some).ok_or_else(|| {
        net(format!(
            "OData.Feed: the next page of {what} is on another host ({})",
            http::clip(link)
        ))
    })
}

/// The URL of an entity: its id in the payload, else its collection's URL and its key.
fn entity_url(obj: &Map<String, Value>, ty: &str, svc: &Service, place: &Place) -> Option<String> {
    let at = place.collection.as_deref().unwrap_or(&svc.opts.url);
    let id = obj
        .get("@odata.id")
        .or_else(|| obj.get("odata.id"))
        .or_else(|| obj.get("@id"))
        .or_else(|| obj.get("__metadata").and_then(|m| m.get("uri")))
        .and_then(Value::as_str);
    // an id elsewhere (a host's own name behind a proxy) is not followed: the key says the same
    if let Some(url) = id.and_then(|id| absolute(id, at, &svc.opts.url)) {
        return Some(url);
    }
    let collection = place.collection.as_deref()?;
    let entity = svc.metadata.entities.get(ty)?;
    let mut parts = Vec::with_capacity(entity.key.len());
    for k in &entity.key {
        let p = entity.columns.iter().find(|c| c.name == *k)?;
        parts.push((k, key_literal(obj.get(k)?, p, svc.legacy)?));
    }
    let key = match parts.as_slice() {
        [] => return None,
        [(_, one)] => one.clone(),
        many => many
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(","),
    };
    let path = collection.split(['?', '#']).next().unwrap_or(collection);
    Some(format!("{}({key})", path.trim_end_matches('/')))
}

/// The URL of the navigation property `name` of an entity (`None`: the payload names none and
/// the entity has no URL).
fn link(
    obj: &Map<String, Value>,
    name: &str,
    entity: Option<&str>,
    svc: &Service,
    at: &str,
) -> Option<String> {
    let given = obj
        .get(&format!("{name}@odata.navigationLink"))
        .or_else(|| obj.get(&format!("{name}@odata.navigationLinkUrl")))
        .or_else(|| obj.get(&format!("{name}@navigationLink")))
        .or_else(|| {
            obj.get(name)
                .and_then(|v| v.get("__deferred"))
                .and_then(|d| d.get("uri"))
        })
        .and_then(Value::as_str);
    match given {
        Some(l) => absolute(l, at, &svc.opts.url),
        None => entity.map(|e| format!("{e}/{}", http::encode(name))),
    }
}

/// The value the payload holds inline for a navigation property (`$expand`): `None` when it
/// holds none (absent, or a verbose deferred link).
fn inline<'a>(obj: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    let v = obj.get(name)?;
    if v.get("__deferred").is_some() {
        return None;
    }
    Some(v)
}

/// One entity of the entity type `ty` as a row of `columns`, its navigation properties read
/// inline or left to read when used.
pub fn entity_row(
    obj: &Map<String, Value>,
    ty: &str,
    columns: &[Property],
    svc: &Arc<Service>,
    place: &Place,
    budget: &mut usize,
) -> Result<Vec<RemoteValue>, ConnectError> {
    let navigates = columns.iter().any(Property::is_navigation);
    let url = if navigates {
        entity_url(obj, ty, svc, place)
    } else {
        None
    };
    let at = place.collection.clone().unwrap_or_else(|| svc.opts.url.clone());
    let mut out = Vec::with_capacity(columns.len());
    for p in columns {
        if p.shape == Shape::Undeclared {
            // the declared fields are the type's, whichever of them the query keeps
            let of_type = svc.metadata.entities.get(ty).map(|t| t.columns.as_slice());
            out.push(undeclared(obj, of_type.unwrap_or(columns), svc, budget)?);
            continue;
        }
        let Shape::Navigation { target, many } = &p.shape else {
            let v = obj.get(&p.name).unwrap_or(&Value::Null);
            out.push(structural(v, p, &svc.metadata, 0, budget)?);
            continue;
        };
        let to = link(obj, &p.name, url.as_deref(), svc, &at);
        let links = place.links.saturating_add(1);
        let held = inline(obj, &p.name);
        if links > MAX_LINKS && held.is_some_and(|v| !v.is_null()) {
            // a nested `$expand` read inline counts as the links it stands for
            return Err(too_deep(to.as_deref()));
        }
        let v = match (held, many) {
            (Some(Value::Null), _) => RemoteValue::Null,
            (Some(Value::Object(e)), false) => {
                // an expanded entity: its own navigation properties stay links
                let e = e.get("results").and_then(Value::as_object).unwrap_or(e);
                let cols = &svc
                    .metadata
                    .entities
                    .get(target)
                    .map(|t| t.columns.clone())
                    .unwrap_or_default();
                let here = Place {
                    collection: to.clone(),
                    links,
                };
                record(e, target, cols, svc, &here, budget)?
            }
            (Some(v), true) => {
                // an expanded collection: its first page, then its next link
                let page = v
                    .as_array()
                    .or_else(|| v.get("results").and_then(Value::as_array))
                    .ok_or_else(|| mismatch(v, p))?;
                let next = obj
                    .get(&format!("{}@odata.nextLink", p.name))
                    .or_else(|| obj.get(&format!("{}@odata.nextLinkUrl", p.name)))
                    .or_else(|| obj.get(&format!("{}@nextLink", p.name)))
                    .or_else(|| v.get("__next"))
                    .and_then(Value::as_str);
                let next = next_page(next, &at, &svc.opts.url, &format!("`{}`", p.name))?;
                RemoteValue::Rows(Lazy(Arc::new(EntityRows {
                    svc: Arc::clone(svc),
                    collection: to.clone(),
                    url: to,
                    target: target.clone(),
                    first: Some((page.clone(), next)),
                    links,
                })))
            }
            (Some(v), false) => return Err(mismatch(v, p)),
            (None, false) => RemoteValue::Entity(Lazy(Arc::new(EntityLink {
                svc: Arc::clone(svc),
                url: to,
                target: target.clone(),
                links,
            }))),
            (None, true) => RemoteValue::Rows(Lazy(Arc::new(EntityRows {
                svc: Arc::clone(svc),
                collection: to.clone(),
                url: to,
                target: target.clone(),
                first: None,
                links,
            }))),
        };
        out.push(v);
    }
    Ok(out)
}

/// The entity `v` of the type `ty` read at `url` (a feed that is one entity): a record.
pub fn entity_value(
    v: &Value,
    ty: &str,
    svc: &Arc<Service>,
    url: String,
) -> Result<RemoteValue, ConnectError> {
    let obj = single(v).ok_or_else(|| net(format!("OData.Feed: {} is not an entity", http::clip(&url))))?;
    let columns = svc
        .metadata
        .entities
        .get(ty)
        .map(|t| t.columns.clone())
        .unwrap_or_default();
    let mut obj = obj.clone();
    if !["@odata.id", "odata.id", "@id"]
        .iter()
        .any(|k| obj.contains_key(*k))
    {
        let url = url.split(['?', '#']).next().unwrap_or(&url).to_string();
        obj.insert("@odata.id".into(), Value::String(url));
    }
    let place = Place {
        collection: None,
        links: 0,
    };
    let mut budget = usize::MAX;
    record(&obj, ty, &columns, svc, &place, &mut budget)
}

/// The names a context's fragment is made of, without the keys and the lists in parentheses:
/// `People('a')/Home` is `People` and `Home`.
pub fn steps(fragment: &str) -> Vec<String> {
    let (mut out, mut depth, mut quoted) = (Vec::new(), 0usize, false);
    let mut name = String::new();
    for c in fragment.chars() {
        match c {
            '\'' if depth > 0 => quoted = !quoted,
            _ if quoted => {}
            '(' => depth = depth.saturating_add(1),
            ')' => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            '/' => out.push(std::mem::take(&mut name)),
            c => name.push(c),
        }
    }
    out.push(name);
    out
}

/// Whether a step of a context names a property, not a type (`P.Boss`) nor what the answer is
/// (`$entity`, v3 `@Element`).
pub fn is_property(step: &str) -> bool {
    !step.starts_with(['$', '@']) && !step.contains('.')
}

/// The property the `steps` of a context lead to, from an entity set or a singleton.
fn property_at(m: &Metadata, steps: &[String]) -> Option<Property> {
    let (set, rest) = steps.split_first()?;
    let of_set = m.set(set).map(|s| s.entity_type.clone());
    let mut ty = of_set.or_else(|| Some(m.singleton(set)?.entity_type.clone()))?;
    let mut at = None;
    for step in rest {
        if !is_property(step) {
            if step.contains('.') {
                ty.clone_from(step);
            }
            continue;
        }
        let fields = m.entities.get(&ty).map(|t| &t.columns);
        let p = fields
            .or_else(|| m.complex.get(&ty))?
            .iter()
            .find(|p| p.name == *step)?;
        let inner = match &p.shape {
            Shape::Collection(item) => &item.shape,
            s => s,
        };
        ty = match inner {
            Shape::Complex(t) | Shape::Navigation { target: t, .. } => t.clone(),
            _ => String::new(),
        };
        at = Some(p.clone());
    }
    at
}

/// The value `doc` read at `url`, whose context names a type or a property of an entity (`fragment`):
/// typed as the metadata of `svc` says, else as JSON gives it. A complex value and an entity are the
/// document itself, the others its `value` (*JSON Format*, §7 and §11).
pub fn value_at(
    doc: &Value,
    fragment: &str,
    svc: Option<&Arc<Service>>,
    url: String,
) -> Result<RemoteValue, ConnectError> {
    let mut budget = bicraft_data::m::navigate::MAX_ITEMS;
    let held = doc.get("value");
    if let Some(p) = Property::of_type(fragment) {
        let v = held.unwrap_or(&Value::Null);
        return structural(v, &p, &Metadata::default(), 0, &mut budget);
    }
    let found = svc.and_then(|s| Some((s, property_at(&s.metadata, &steps(fragment))?)));
    match (found, held) {
        (
            Some((
                svc,
                Property {
                    shape: Shape::Navigation { target, .. },
                    ..
                },
            )),
            None,
        ) => entity_value(doc, &target, svc, url),
        (Some((svc, p)), held) if !p.is_navigation() => {
            let v = match p.shape {
                Shape::Complex(_) => doc,
                _ => held.unwrap_or(&Value::Null),
            };
            structural(v, &p, &svc.metadata, 0, &mut budget)
        }
        // entities that live in another one, as a list
        (
            Some((
                svc,
                Property {
                    shape: Shape::Navigation { target, .. },
                    ..
                },
            )),
            Some(Value::Array(items)),
        ) => {
            budget = budget.checked_sub(items.len()).ok_or_else(|| {
                let message = format!(
                    "OData.Feed: {} has more values than the row cap allows",
                    http::clip(&url)
                );
                ConnectError::new(ConnectErrorKind::Limit, message)
            })?;
            let entities = items.iter().map(|v| as_sent(v, &target, svc, &mut budget));
            Ok(RemoteValue::List(entities.collect::<Result<_, _>>()?))
        }
        _ => any_value(held.unwrap_or(doc), 0, &mut budget),
    }
}

/// The entity `v` of the type `ty` with the fields it was sent with: those `$metadata` describes have their
/// types (a decimal or a 64-bit number may come as a text), the others what JSON says.
fn as_sent(v: &Value, ty: &str, svc: &Service, budget: &mut usize) -> Result<RemoteValue, ConnectError> {
    let Value::Object(fields) = v else {
        return any_value(v, 0, budget);
    };
    let own = fields.get("@odata.type").and_then(Value::as_str);
    let own = own.and_then(|t| svc.metadata.entities.get(t.trim_start_matches('#')));
    let columns = own
        .or_else(|| svc.metadata.entities.get(ty))
        .map_or(&[][..], |t| &t.columns);
    let field = |(name, v): (&String, &Value)| {
        let p = columns.iter().find(|c| c.name == *name && !c.is_navigation());
        let v = match p {
            Some(p) => structural(v, p, &svc.metadata, 0, budget)?,
            None => any_value(v, 0, budget)?,
        };
        Ok((name.clone(), v))
    };
    Ok(RemoteValue::Record(
        fields.iter().map(field).collect::<Result<_, ConnectError>>()?,
    ))
}

/// The fields of an entity that `columns` do not declare, as a record: those of its own type
/// (`@odata.type`) when the metadata describes it, else by the type the payload gives each
/// (`Age@odata.type`), else by their JSON form.
fn undeclared(
    obj: &Map<String, Value>,
    columns: &[Property],
    svc: &Service,
    budget: &mut usize,
) -> Result<RemoteValue, ConnectError> {
    let named = |k: &str| {
        obj.get(k)
            .and_then(Value::as_str)
            .map(|t| t.trim_start_matches('#'))
    };
    let own = named("@odata.type")
        .or_else(|| named("odata.type"))
        .and_then(|t| svc.metadata.entities.get(t));
    let mut out = Vec::new();
    for (name, v) in obj {
        // annotations, and the verbose format's own
        if name.contains('@') || name.starts_with("odata.") || name == "__metadata" {
            continue;
        }
        if columns.iter().any(|c| c.name == *name) {
            continue;
        }
        let declared = own.and_then(|t| t.columns.iter().find(|c| c.name == *name));
        if declared.is_some_and(Property::is_navigation) {
            continue;
        }
        let typed = named(&format!("{name}@odata.type")).and_then(|t| {
            Property::primitive(name, t).or_else(|| Property::primitive(name, &format!("Edm.{t}")))
        });
        let value = match declared.or(typed.as_ref()) {
            Some(p) => structural(v, p, &svc.metadata, 0, budget)?,
            None => any_value(v, 0, budget)?,
        };
        out.push((name.clone(), value));
    }
    Ok(RemoteValue::Record(out))
}

/// A JSON value no metadata describes.
pub(crate) fn any_value(v: &Value, depth: usize, budget: &mut usize) -> Result<RemoteValue, ConnectError> {
    let too_much = |what: &str| {
        ConnectError::new(
            ConnectErrorKind::Limit,
            format!("OData.Feed: an undeclared property holds {what}"),
        )
    };
    if depth >= MAX_DEPTH {
        return Err(too_much(&format!("values more than {MAX_DEPTH} deep")));
    }
    Ok(match v {
        Value::Null => RemoteValue::Null,
        Value::Bool(b) => RemoteValue::Logical(*b),
        Value::Number(n) => match n.as_i64() {
            Some(i) => RemoteValue::Int(i),
            None => n
                .as_f64()
                .map_or_else(|| RemoteValue::Decimal(n.to_string()), RemoteValue::Double),
        },
        Value::String(s) => RemoteValue::Text(s.clone()),
        Value::Array(items) => {
            *budget = budget
                .checked_sub(items.len())
                .ok_or_else(|| too_much("more values than the row cap allows"))?;
            RemoteValue::List(
                items
                    .iter()
                    .map(|x| any_value(x, depth + 1, budget))
                    .collect::<Result<_, _>>()?,
            )
        }
        Value::Object(o) => RemoteValue::Record(
            o.iter()
                .filter(|(k, _)| !k.contains('@') && !k.starts_with("odata."))
                .map(|(k, x)| Ok((k.clone(), any_value(x, depth + 1, budget)?)))
                .collect::<Result<_, ConnectError>>()?,
        ),
    })
}

/// One entity as a record of its type's columns.
fn record(
    obj: &Map<String, Value>,
    ty: &str,
    columns: &[Property],
    svc: &Arc<Service>,
    place: &Place,
    budget: &mut usize,
) -> Result<RemoteValue, ConnectError> {
    let row = entity_row(obj, ty, columns, svc, place, budget)?;
    Ok(RemoteValue::Record(
        columns.iter().map(|c| c.name.clone()).zip(row).collect(),
    ))
}

fn too_deep(url: Option<&str>) -> ConnectError {
    ConnectError::new(
        ConnectErrorKind::Limit,
        format!(
            "OData.Feed: {} is more than {MAX_LINKS} navigation links away from the feed",
            url.map_or_else(|| "a navigation property".to_string(), http::clip)
        ),
    )
}

/// The URL of a navigation property, or why it has none.
fn target_url(url: Option<&str>, target: &str) -> Result<String, ConnectError> {
    url.map(str::to_string).ok_or_else(|| {
        net(format!(
            "OData.Feed: a navigation property to `{target}` has no URL: the entity has no id and no key the metadata describes"
        ))
    })
}

/// A single-valued navigation property: the entity at its URL, read when used.
#[derive(Debug)]
pub struct EntityLink {
    svc: Arc<Service>,
    url: Option<String>,
    target: String,
    links: usize,
}

/// One entity of a payload (JSON light, verbose `d`, an Atom entry read as a one-row feed).
fn single(v: &Value) -> Option<&Map<String, Value>> {
    if let Some(d) = v.get("d") {
        return d
            .get("results")
            .and_then(Value::as_object)
            .or_else(|| d.as_object());
    }
    if v.get("@odata.context").is_none()
        && let Some(first) = v.get("value").and_then(Value::as_array)
    {
        return first.first().and_then(Value::as_object);
    }
    v.as_object()
}

impl LazyRecord for EntityLink {
    fn record(&self) -> Result<Option<Vec<(String, RemoteValue)>>, ConnectError> {
        if self.links > MAX_LINKS {
            return Err(too_deep(self.url.as_deref()));
        }
        let url = target_url(self.url.as_deref(), &self.target)?;
        self.svc.refuse_offline(&url)?;
        let Some(doc) = odata::get_entity(&self.svc.client, &self.svc.opts, &url)? else {
            // 204 No Content: no related entity
            return Ok(None);
        };
        let obj = single(&doc).ok_or_else(|| {
            net(format!(
                "OData.Feed: {} did not return an entity",
                http::clip(&url)
            ))
        })?;
        let columns = self
            .svc
            .metadata
            .entities
            .get(&self.target)
            .map(|t| t.columns.clone())
            .unwrap_or_default();
        let place = Place {
            // the entity's own URL is the link itself: its navigation properties follow from it
            collection: None,
            links: self.links,
        };
        let mut budget = usize::MAX;
        let mut obj = obj.clone();
        if !obj.contains_key("@odata.id") && !obj.contains_key("odata.id") {
            obj.insert("@odata.id".into(), Value::String(url));
        }
        let row = entity_row(&obj, &self.target, &columns, &self.svc, &place, &mut budget)?;
        Ok(Some(columns.iter().map(|c| c.name.clone()).zip(row).collect()))
    }
}

/// A collection-valued navigation property: the entities at its URL (or the first page an
/// expansion gave, then its next link), read when used.
#[derive(Debug)]
pub struct EntityRows {
    svc: Arc<Service>,
    url: Option<String>,
    /// The URL the entities' keys follow (`Customers(1)/Orders` → `Customers(1)/Orders(10)`):
    /// `url` for a navigation property, the entity set of a function's entities.
    collection: Option<String>,
    target: String,
    /// An expansion's entities and its next link.
    first: Option<(Vec<Value>, Option<String>)>,
    links: usize,
}

impl EntityRows {
    /// The columns of the entities.
    fn columns(&self) -> Vec<Property> {
        self.svc
            .metadata
            .entities
            .get(&self.target)
            .map(|t| t.columns.clone())
            .unwrap_or_default()
    }

    /// The rows of the expansion's first page only (no request): the fuzz targets read them.
    pub fn inline_rows(&self, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let columns = self.columns();
        let mut rows = Vec::new();
        let mut budget = max_rows;
        if let Some((page, _)) = &self.first {
            self.read_page(page, &columns, &mut rows, max_rows, &mut budget)?;
        }
        Ok(RemoteRows {
            columns: columns.iter().map(odata::column).collect(),
            rows,
        })
    }

    fn read_page(
        &self,
        page: &[Value],
        columns: &[Property],
        rows: &mut Vec<Vec<RemoteValue>>,
        max_rows: usize,
        budget: &mut usize,
    ) -> Result<(), ConnectError> {
        let place = Place {
            collection: self.collection.clone(),
            links: self.links,
        };
        for e in page {
            if rows.len() >= max_rows {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!(
                        "OData.Feed: the navigation property at {} has more than {max_rows} rows",
                        self.url.as_deref().map_or_else(String::new, http::clip)
                    ),
                ));
            }
            let obj = e
                .as_object()
                .ok_or_else(|| net("OData.Feed: an entity is not a JSON object"))?;
            rows.push(entity_row(obj, &self.target, columns, &self.svc, &place, budget)?);
        }
        Ok(())
    }
}

impl LazyRows for EntityRows {
    fn rows(&self, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if self.links > MAX_LINKS {
            return Err(too_deep(self.url.as_deref()));
        }
        let columns = self.columns();
        let mut rows = Vec::new();
        let mut budget = max_rows;
        let mut seen: HashSet<String> = HashSet::new();
        let (mut next, mut at) = match &self.first {
            Some((page, next)) => {
                self.read_page(page, &columns, &mut rows, max_rows, &mut budget)?;
                (next.clone(), self.url.clone().unwrap_or_default())
            }
            None => {
                let url = target_url(self.url.as_deref(), &self.target)?;
                (Some(url.clone()), url)
            }
        };
        let mut pages = 0usize;
        while let Some(url) = next.take() {
            if !seen.insert(url.clone()) {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!(
                        "OData.Feed: the pages of {} link back to {}",
                        http::clip(&at),
                        http::clip(&url)
                    ),
                ));
            }
            pages = pages.saturating_add(1);
            if pages > self.svc.client.settings().max_pages {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!(
                        "OData.Feed: {} has more than {} pages",
                        http::clip(&url),
                        pages - 1
                    ),
                ));
            }
            self.svc.refuse_offline(&url)?;
            let doc = odata::get_json(&self.svc.client, &self.svc.opts, &url)?;
            odata::stopped(&doc, &url)?;
            let page = doc.get("value").and_then(Value::as_array).ok_or_else(|| {
                net(format!(
                    "OData.Feed: {} did not return a list of entities",
                    http::clip(&url)
                ))
            })?;
            self.read_page(page, &columns, &mut rows, max_rows, &mut budget)?;
            next = next_page(odata::next_link(&doc), &url, &self.svc.opts.url, &http::clip(&at))?;
            at = url;
        }
        Ok(RemoteRows {
            columns: columns.iter().map(odata::column).collect(),
            rows,
        })
    }
}

/// A singleton of the service at `url`: its entity of type `target`, read when used.
pub fn singleton(svc: Arc<Service>, url: String, target: String) -> RemoteValue {
    RemoteValue::Entity(Lazy(Arc::new(EntityLink {
        svc,
        url: Some(url),
        target,
        links: 0,
    })))
}

/// The M name of a type (`number`, `text`, …) in a function's signature.
pub fn type_name(t: RemoteType) -> &'static str {
    match t {
        RemoteType::Text => "text",
        RemoteType::Logical => "logical",
        RemoteType::Int8
        | RemoteType::Int16
        | RemoteType::Int32
        | RemoteType::Int64
        | RemoteType::Single
        | RemoteType::Double
        | RemoteType::Decimal => "number",
        RemoteType::Date => "date",
        RemoteType::DateTime => "datetime",
        RemoteType::DateTimeZone => "datetimezone",
        RemoteType::Time => "time",
        RemoteType::Binary => "binary",
        RemoteType::Record => "record",
        RemoteType::Table => "table",
        RemoteType::Any => "any",
    }
}

/// The M type of what a function import returns.
pub fn returns(r: &Returns) -> RemoteType {
    match r {
        Returns::Entities { many: true, .. } => RemoteType::Table,
        Returns::Entities { many: false, .. } => RemoteType::Record,
        Returns::Value(p) => match p.shape {
            Shape::Primitive => p.ty,
            Shape::Complex(_) | Shape::Undeclared => RemoteType::Record,
            Shape::Duration | Shape::Collection(_) | Shape::Navigation { .. } => RemoteType::Any,
        },
        Returns::Unknown(_) => RemoteType::Any,
    }
}

/// One function for the overloads `all` of a name: a parameter that some of them do not have may be left out.
/// `None` for none.
pub fn union(all: &[&FunctionImport]) -> Option<FunctionImport> {
    let (first, rest) = all.split_first()?;
    if rest.is_empty() {
        return Some((*first).clone());
    }
    let mut params: Vec<Parameter> = Vec::new();
    for p in all.iter().flat_map(|f| &f.params) {
        let of: Vec<&Parameter> = all
            .iter()
            .filter_map(|f| f.params.iter().find(|q| q.name == p.name))
            .collect();
        if params.iter().any(|q| q.name == p.name) {
            continue;
        }
        let everywhere = of.len() == all.len();
        let same = of.iter().all(|q| q.edm == p.edm);
        params.push(Parameter {
            name: p.name.clone(),
            edm: if same { p.edm.clone() } else { String::new() },
            ty: p.ty.filter(|_| same),
            nullable: !everywhere || of.iter().any(|q| q.nullable),
            optional: !everywhere || of.iter().any(|q| q.optional),
        });
    }
    // (an M function's optional parameters are its last)
    params.sort_by_key(|p| p.optional);
    let same = all.iter().all(|f| returns(&f.returns) == returns(&first.returns));
    Some(FunctionImport {
        name: first.name.clone(),
        bound: None,
        params,
        returns: if same {
            first.returns.clone()
        } else {
            Returns::Unknown(String::new())
        },
        entity_set: None,
        overloads: all.iter().map(|f| (*f).clone()).collect(),
    })
}

/// The overload that takes the arguments given to the function `f` stands for, with them in its order: the one
/// with the fewest parameters among those that have every one given and miss none they need.
fn chosen(f: &FunctionImport, args: &[Arg]) -> Result<(FunctionImport, Vec<Arg>), ConnectError> {
    let given: Vec<(&str, &Arg)> = f.params.iter().map(|p| p.name.as_str()).zip(args).collect();
    let arg = |name: &str| given.iter().find(|(n, _)| *n == name).map(|(_, a)| *a);
    let known = |a: &&(&str, &Arg)| !matches!(a.1, Arg::Null);
    let fits = f.overloads.iter().filter(|o| {
        given
            .iter()
            .filter(known)
            .all(|(n, _)| o.params.iter().any(|p| p.name == *n))
            && o.params
                .iter()
                .all(|p| p.optional || arg(&p.name).is_some_and(|a| p.nullable || !matches!(a, Arg::Null)))
    });
    let Some(o) = fits.min_by_key(|o| o.params.len()) else {
        let names: Vec<&str> = given.iter().filter(known).map(|(n, _)| *n).collect();
        return Err(source(format!(
            "OData.Feed: no overload of the function `{}` takes these parameters ({})",
            f.name,
            names.join(", ")
        )));
    };
    // (left out at the end, not sent)
    let mut args: Vec<Option<Arg>> = o.params.iter().map(|p| arg(&p.name).cloned()).collect();
    while args.last().is_some_and(Option::is_none) {
        args.pop();
    }
    Ok((
        o.clone(),
        args.into_iter().map(|a| a.unwrap_or(Arg::Null)).collect(),
    ))
}

/// A function import of the feed: an M function whose call reads `Name(p=…)` (v2/v3
/// `Name?p=…`) below the service root, with the feed's credentials, headers and custom query
/// options.
#[derive(Debug)]
pub struct Function {
    svc: Arc<Service>,
    import: FunctionImport,
    /// The service root, ending with `/`.
    root: String,
}

impl Function {
    pub fn new(svc: Arc<Service>, import: FunctionImport, root: String) -> Self {
        Self { svc, import, root }
    }

    /// The URL of one call: the parameters given, in the URL syntax.
    pub fn url(&self, args: &[Arg]) -> Result<String, ConnectError> {
        let name = &self.import.name;
        let mut pairs = Vec::with_capacity(args.len());
        // the values of the parameters written `p=@p`: records and lists, in JSON (OData v4 *Part 2: URL
        // Conventions*, *Complex and Collection Literals* and *Parameter Aliases*)
        let mut aliases: Vec<(String, String)> = Vec::new();
        for (p, a) in self.import.params.iter().zip(args) {
            if !self.svc.legacy
                && p.ty.is_none()
                && matches!(a, Arg::Record(_) | Arg::List(_))
                && let Some(v) = parameter_json(a, 0)
            {
                pairs.push((p.name.clone(), format!("@{}", p.name)));
                aliases.push((format!("@{}", p.name), v.to_string()));
                continue;
            }
            let text = parameter_literal(a, p.ty, &p.edm, self.svc.legacy).ok_or_else(|| {
                unsupported(format!(
                    "OData.Feed: the parameter `{}` ({}) of the function `{name}` is not sent by BIcraft for this value",
                    p.name, p.edm
                ))
            })?;
            pairs.push((p.name.clone(), text));
        }
        let at = match &self.import.bound {
            None => http::join_path(&self.root, &http::encode(name)),
            Some(b) => {
                // `Customers(1)/Sales.Orders`: the arguments of the key come first
                let rest = pairs.split_off(b.key.len().min(pairs.len()));
                let key = std::mem::replace(&mut pairs, rest);
                let key = match (key.as_slice(), b.key.as_slice()) {
                    ([], _) => String::new(),
                    ([(_, v)], _) => format!("({})", in_path(v)),
                    (many, names) => {
                        let many = many.iter().zip(names);
                        let parts = many.map(|((_, v), k)| format!("{}={}", http::encode(k), in_path(v)));
                        format!("({})", parts.collect::<Vec<_>>().join(","))
                    }
                };
                let to = http::join_path(&self.root, &http::encode(&b.to));
                // ([MS-ODATA] 2.2.3.1: a v3 call has its parentheses, its parameters after them)
                let call = if self.svc.legacy { "()" } else { "" };
                format!("{to}{key}/{}{call}", http::encode(&b.function))
            }
        };
        let url = if self.svc.legacy {
            // v2/v3 service operations take their parameters as query options
            pairs.extend(self.svc.opts.query.iter().cloned());
            http::with_query(&at, &pairs)
        } else {
            let inside: Vec<String> = pairs
                .iter()
                .map(|(k, v)| match aliases.iter().any(|(a, _)| a == v) {
                    true => format!("{0}=@{0}", http::encode(k)),
                    false => format!("{}={}", http::encode(k), in_path(v)),
                })
                .collect();
            aliases.extend(self.svc.opts.query.iter().cloned());
            http::with_query(&format!("{at}({})", inside.join(",")), &aliases)
        };
        http::check_url(&url)?;
        Ok(url)
    }

    /// The URL the entities of a call's answer are keyed under: their entity set's.
    fn collection(&self) -> Option<String> {
        self.import
            .entity_set
            .as_deref()
            .filter(|s| self.svc.metadata.set(s).is_some())
            .map(|s| http::join_path(&self.root, &http::encode(s)))
    }
}

/// An argument in the OData URL syntax for a parameter of type `ty` (`edm` its EDM name): `None`
/// when BIcraft does not write it (a value of another type than the parameter's, a complex value
/// or a collection).
fn parameter_literal(a: &Arg, ty: Option<RemoteType>, edm: &str, legacy: bool) -> Option<String> {
    let whole = |x: f64| (x.fract() == 0.0 && x.abs() < 9_007_199_254_740_992.0).then_some(x as i64);
    Some(match (a, ty?) {
        (Arg::Null, _) => "null".into(),
        (Arg::Text(t), RemoteType::Text) if edm == "Edm.Guid" => {
            if !t.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
                return None;
            }
            if legacy { format!("guid'{t}'") } else { t.clone() }
        }
        (Arg::Text(t), RemoteType::Text) => format!("'{}'", t.replace('\'', "''")),
        (Arg::Logical(b), RemoteType::Logical) => b.to_string(),
        (Arg::Number(x), RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32) => whole(*x)?.to_string(),
        (Arg::Number(x), RemoteType::Int64) => {
            let i = whole(*x)?;
            if legacy { format!("{i}L") } else { i.to_string() }
        }
        (Arg::Number(x), RemoteType::Single | RemoteType::Double | RemoteType::Decimal) => {
            let text = if x.is_nan() {
                "NaN".to_string()
            } else if x.is_infinite() {
                if *x > 0.0 { "INF".into() } else { "-INF".into() }
            } else {
                format!("{x:?}")
            };
            if !legacy || !x.is_finite() {
                return (ty? != RemoteType::Decimal || x.is_finite()).then_some(text);
            }
            // v2/v3 literals carry their type's suffix
            match ty? {
                RemoteType::Single => format!("{text}f"),
                RemoteType::Double => format!("{text}d"),
                _ => format!("{text}M"),
            }
        }
        (Arg::Date { year, month, day }, RemoteType::Date | RemoteType::DateTime) => {
            let d = format!("{year:04}-{month:02}-{day:02}");
            if legacy || ty? == RemoteType::DateTime {
                format!("datetime'{d}T00:00:00'")
            } else {
                d
            }
        }
        (
            Arg::DateTime {
                year,
                month,
                day,
                millis,
                offset_minutes,
            },
            t,
        ) if t == RemoteType::DateTimeZone && offset_minutes.is_some()
            || t == RemoteType::DateTime && offset_minutes.is_none() =>
        {
            odata::literal(
                &Literal::DateTime {
                    year: *year,
                    month: *month,
                    day: *day,
                    millis: *millis,
                    offset_minutes: *offset_minutes,
                },
                legacy,
            )
        }
        (Arg::Time(ms), RemoteType::Time) => odata::literal(&Literal::Time(*ms), legacy),
        (Arg::Duration(ms), _) if matches!(edm, "Edm.Duration" | "Edm.Time") => {
            odata::literal(&Literal::Duration(*ms), legacy)
        }
        (Arg::Binary(b), RemoteType::Binary) if legacy => {
            let hex: String = b.iter().map(|x| format!("{x:02X}")).collect();
            format!("X'{hex}'")
        }
        (Arg::Binary(b), RemoteType::Binary) => format!("binary'{}'", base64url(b)),
        _ => return None,
    })
}

/// A record or a list given to a parameter, in the JSON of OData v4 (*JSON Format*, *Primitive Value*); `None` for
/// a value it has no form for.
fn parameter_json(a: &Arg, depth: usize) -> Option<Value> {
    if depth > MAX_DEPTH {
        return None;
    }
    let text = |a: &Arg, ty: RemoteType, edm: &str| {
        let t = parameter_literal(a, Some(ty), edm, false)?;
        // (`duration'P1D'` in a URL is `P1D` in JSON)
        let bare = t
            .split_once('\'')
            .map_or(t.as_str(), |(_, v)| v.trim_end_matches('\''));
        Some(Value::String(bare.to_string()))
    };
    Some(match a {
        Arg::Null => Value::Null,
        Arg::Logical(b) => Value::Bool(*b),
        Arg::Text(t) => Value::String(t.clone()),
        Arg::Number(x) if x.fract() == 0.0 && x.abs() < 9_007_199_254_740_992.0 => Value::from(*x as i64),
        Arg::Number(x) if x.is_finite() => Value::from(*x),
        Arg::Number(_) => text(a, RemoteType::Double, "Edm.Double")?,
        Arg::Date { .. } => text(a, RemoteType::Date, "Edm.Date")?,
        Arg::Time(_) => text(a, RemoteType::Time, "Edm.TimeOfDay")?,
        Arg::DateTime { .. } => text(a, RemoteType::DateTimeZone, "Edm.DateTimeOffset")?,
        Arg::Duration(_) => text(a, RemoteType::Any, "Edm.Duration")?,
        Arg::Binary(b) => Value::String(base64url(b)),
        Arg::List(l) => l
            .iter()
            .map(|v| parameter_json(v, depth.saturating_add(1)))
            .collect::<Option<Vec<_>>>()?
            .into(),
        Arg::Record(fields) => Value::Object(
            fields
                .iter()
                .map(|(n, v)| Some((n.clone(), parameter_json(v, depth.saturating_add(1))?)))
                .collect::<Option<Map<_, _>>>()?,
        ),
        Arg::Other(_) => return None,
    })
}

/// `bytes` in base64url without padding (the ABNF's `binaryValue`).
fn base64url(bytes: &[u8]) -> String {
    let text = bicraft_env::encode::base64(bytes);
    text.trim_end_matches('=').replace('+', "-").replace('/', "_")
}

/// The value a function's answer holds: v4 `{"value": …}`, verbose `{"d": {"<name>": …}}` or `d`
/// itself; a complex or entity value is the answer's object.
fn answer<'a>(doc: &'a Value, name: &str) -> &'a Value {
    if let Some(v) = doc.get("value") {
        return v;
    }
    if let Some(d) = doc.get("d") {
        return d.get(name).or_else(|| d.get("results")).unwrap_or(d);
    }
    doc
}

impl RemoteFunction for Function {
    fn params(&self) -> Vec<FnParam> {
        self.import
            .params
            .iter()
            .map(|p| FnParam {
                name: p.name.clone(),
                ty: p.ty.unwrap_or(RemoteType::Any),
                nullable: p.nullable,
                optional: p.optional,
            })
            .collect()
    }

    fn returns(&self) -> RemoteType {
        returns(&self.import.returns)
    }

    fn call(&self, args: &[Arg], max_rows: usize) -> Result<RemoteValue, ConnectError> {
        let name = &self.import.name;
        if !self.import.overloads.is_empty() {
            let (import, args) = chosen(&self.import, args)?;
            return Function::new(Arc::clone(&self.svc), import, self.root.clone()).call(&args, max_rows);
        }
        if let Returns::Unknown(t) = &self.import.returns {
            return Err(unsupported(format!(
                "OData.Feed: the function `{name}` returns {t}, which BIcraft does not read"
            )));
        }
        let url = self.url(args)?;
        if self.svc.calls.fetch_add(1, Ordering::Relaxed) >= MAX_CALLS {
            return Err(ConnectError::new(
                ConnectErrorKind::Limit,
                format!("OData.Feed: the functions of the feed were called more than {MAX_CALLS} times"),
            ));
        }
        self.svc.refuse_offline(&url)?;
        match &self.import.returns {
            Returns::Entities { target, many: true } => {
                if !self.svc.metadata.entities.contains_key(target) {
                    return Err(net(format!(
                        "OData.Feed: the metadata does not describe the entity type `{target}`"
                    )));
                }
                // read when used, its pages followed as an entity set's
                Ok(RemoteValue::Rows(Lazy(Arc::new(EntityRows {
                    svc: Arc::clone(&self.svc),
                    url: Some(url),
                    collection: self.collection(),
                    target: target.clone(),
                    first: None,
                    links: 1,
                }))))
            }
            _ => {
                let Some(doc) = odata::get_entity(&self.svc.client, &self.svc.opts, &url)? else {
                    // 204 No Content: no entity, no value
                    return Ok(RemoteValue::Null);
                };
                self.answer(&doc, &url, max_rows)
            }
        }
    }
}

impl Function {
    /// The value of the answer `doc` (from `url`) to a call that returns one entity or a value.
    fn answer(&self, doc: &Value, url: &str, max_rows: usize) -> Result<RemoteValue, ConnectError> {
        let name = &self.import.name;
        match &self.import.returns {
            Returns::Entities { target, many: false } => {
                let obj = single(answer(doc, name)).or_else(|| single(doc)).ok_or_else(|| {
                    net(format!(
                        "OData.Feed: {} did not return an entity",
                        http::clip(url)
                    ))
                })?;
                let columns = self
                    .svc
                    .metadata
                    .entities
                    .get(target)
                    .map(|t| t.columns.clone())
                    .unwrap_or_default();
                let place = Place {
                    collection: self.collection(),
                    links: 1,
                };
                let mut budget = max_rows;
                let row = entity_row(obj, target, &columns, &self.svc, &place, &mut budget)?;
                Ok(RemoteValue::Record(
                    columns.iter().map(|c| c.name.clone()).zip(row).collect(),
                ))
            }
            Returns::Value(p) => {
                let v = match p.shape {
                    Shape::Complex(_) => match answer(doc, name) {
                        v @ Value::Object(_) => v,
                        _ => doc,
                    },
                    _ => answer(doc, name),
                };
                let mut budget = max_rows;
                structural(v, p, &self.svc.metadata, 0, &mut budget)
            }
            // a table is read from its URL when used ([`Function::call`])
            Returns::Entities { many: true, .. } | Returns::Unknown(_) => Err(net(format!(
                "OData.Feed: the function `{name}` does not answer {} with one value",
                http::clip(url)
            ))),
        }
    }
}

/// Reads `body` as the answer of each function import of `metadata` with no request (a table's
/// first page, one entity, a value), after building each one's call URL from texts and numbers
/// taken from `body`: the readers the fuzz targets exercise. How many answers read.
pub fn function_answers(body: &[u8], metadata: Metadata) -> Result<usize, ConnectError> {
    let root = "http://localhost/feed/";
    let doc = odata::parse_payload(body, root)?;
    let functions = metadata.functions.clone();
    let svc = Arc::new(Service {
        client: Arc::new(Client::new(crate::Settings::default())),
        opts: Options {
            url: root.into(),
            headers: Vec::new(),
            query: Vec::new(),
            timeout: None,
            more_columns: false,
            function_overloads: None,
            omit_nulls: false,
        },
        metadata: Arc::new(metadata),
        legacy: false,
        offline: true,
        calls: AtomicUsize::new(0),
    });
    let words: Vec<&str> = std::str::from_utf8(body)
        .map(|t| t.split('"').take(64).collect())
        .unwrap_or_default();
    let mut read = 0usize;
    for (i, import) in functions.into_iter().take(64).enumerate() {
        let f = Function::new(Arc::clone(&svc), import, root.to_string());
        let args: Vec<Arg> = f
            .import
            .params
            .iter()
            .enumerate()
            .map(|(j, _)| {
                let w = words.get((i + j) % words.len().max(1)).copied().unwrap_or("");
                w.trim()
                    .parse::<f64>()
                    .map_or_else(|_| Arg::Text(w.to_string()), Arg::Number)
            })
            .collect();
        let _ = f.url(&args);
        let got = match &f.import.returns {
            Returns::Entities { target, many: true } => {
                let page = doc
                    .get("value")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                EntityRows {
                    svc: Arc::clone(&svc),
                    url: None,
                    collection: f.collection(),
                    target: target.clone(),
                    first: Some((page, None)),
                    links: 1,
                }
                .inline_rows(1_000)
                .map(|_| ())
            }
            _ => f.answer(&doc, root, 1_000).map(|_| ()),
        };
        if got.is_ok() {
            read += 1;
        }
    }
    Ok(read)
}

/// Most lazy values [`page_entities`] reads.
const MAX_TOUCHED: usize = 10_000;

/// Reads a page of the entity set `set` (a response body) against `metadata` with no request,
/// then every value of its rows, records and expanded collections read when used too (each fails
/// or reads inline): the readers the fuzz targets exercise. The number of rows of the page.
pub fn page_entities(body: &[u8], metadata: Metadata, set: &str) -> Result<usize, ConnectError> {
    let url = "http://localhost/feed/";
    let page = odata::parse_payload(body, url)?;
    let entries = page
        .get("value")
        .and_then(Value::as_array)
        .ok_or_else(|| net("OData.Feed: the page holds no list of entities"))?;
    let set = metadata
        .set(set)
        .cloned()
        .ok_or_else(|| net("OData.Feed: no such entity set"))?;
    let svc = Arc::new(Service {
        client: Arc::new(Client::new(crate::Settings::default())),
        opts: Options {
            url: url.into(),
            headers: Vec::new(),
            query: Vec::new(),
            timeout: None,
            more_columns: false,
            function_overloads: None,
            omit_nulls: false,
        },
        metadata: Arc::new(metadata),
        legacy: false,
        offline: true,
        calls: AtomicUsize::new(0),
    });
    let place = Place {
        collection: Some(format!("{url}{}", set.name)),
        links: 0,
    };
    let mut budget = 100_000;
    let mut todo = Vec::new();
    for e in entries {
        let obj = e
            .as_object()
            .ok_or_else(|| net("OData.Feed: an entity is not a JSON object"))?;
        todo.extend(entity_row(
            obj,
            &set.entity_type,
            &set.columns,
            &svc,
            &place,
            &mut budget,
        )?);
    }
    let mut touched = 0usize;
    while let Some(v) = todo.pop() {
        touched += 1;
        if touched > MAX_TOUCHED {
            break;
        }
        match v {
            RemoteValue::Record(fields) => todo.extend(fields.into_iter().map(|(_, v)| v)),
            RemoteValue::List(items) => todo.extend(items),
            RemoteValue::Entity(e) => {
                if let Ok(Some(fields)) = e.0.record() {
                    todo.extend(fields.into_iter().map(|(_, v)| v));
                }
            }
            RemoteValue::Rows(r) => {
                if let Ok(rows) = r.0.rows(1_000) {
                    todo.extend(rows.rows.into_iter().flatten());
                }
            }
            _ => {}
        }
    }
    Ok(entries.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const META: &str = r#"<edmx:Edmx Version="4.0" xmlns:edmx="http://docs.oasis-open.org/odata/ns/edmx"><edmx:DataServices>
  <Schema Namespace="S" xmlns="http://docs.oasis-open.org/odata/ns/edm">
   <ComplexType Name="Node"><Property Name="V" Type="Edm.Int32"/><Property Name="Next" Type="S.Node"/></ComplexType>
   <EntityType Name="A"><Key><PropertyRef Name="K"/><PropertyRef Name="N"/></Key>
    <Property Name="K" Type="Edm.String"/><Property Name="N" Type="Edm.Int64"/>
    <Property Name="Node" Type="S.Node"/><Property Name="Ints" Type="Collection(Edm.Int32)"/>
    <NavigationProperty Name="Peer" Type="S.A"/>
   </EntityType>
   <EntityContainer Name="C"><EntitySet Name="As" EntityType="S.A"/></EntityContainer>
  </Schema></edmx:DataServices></edmx:Edmx>"#;

    fn meta() -> Metadata {
        crate::csdl::parse(META).unwrap()
    }

    fn column(m: &Metadata, name: &str) -> Property {
        m.set("As")
            .unwrap()
            .columns
            .iter()
            .find(|c| c.name == name)
            .unwrap()
            .clone()
    }

    /// A complex value nested past [`MAX_DEPTH`] is an error, not a stack overflow.
    #[test]
    fn deep_complex_values_stop_at_the_cap() {
        let m = meta();
        let p = column(&m, "Node");
        let nest = |n: usize| {
            let mut v = json!({"V": 1});
            for _ in 0..n {
                v = json!({"V": 1, "Next": v});
            }
            v
        };
        let mut budget = 100;
        let RemoteValue::Record(f) = structural(&nest(MAX_DEPTH - 1), &p, &m, 0, &mut budget).unwrap() else {
            panic!("a record")
        };
        assert_eq!(f.len(), 2);
        let e = structural(&nest(MAX_DEPTH), &p, &m, 0, &mut budget).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Limit, "{}", e.message);
    }

    /// A chain of single-valued navigation properties expanded inline (`$expand=Peer($expand=
    /// Peer(…))`) stops at [`MAX_LINKS`] levels, as links followed one by one do.
    #[test]
    fn inline_expansions_stop_at_the_link_cap() {
        let m = meta();
        let svc = Arc::new(Service {
            client: Arc::new(Client::new(crate::Settings::default())),
            opts: Options {
                url: "http://h/svc/".into(),
                headers: Vec::new(),
                query: Vec::new(),
                timeout: None,
                more_columns: false,
                function_overloads: None,
                omit_nulls: false,
            },
            metadata: Arc::new(meta()),
            legacy: false,
            offline: true,
            calls: AtomicUsize::new(0),
        });
        let columns = m.entities.get("S.A").unwrap().columns.clone();
        let chain = |n: usize| {
            let mut v = json!({"K": "a", "N": 1});
            for _ in 0..n {
                v = json!({"K": "a", "N": 1, "Peer": v});
            }
            v
        };
        let place = Place {
            collection: Some("http://h/svc/As".into()),
            links: 0,
        };
        let row = |n| {
            let v = chain(n);
            entity_row(v.as_object().unwrap(), "S.A", &columns, &svc, &place, &mut 100)
        };
        assert!(row(MAX_LINKS).is_ok());
        let e = row(MAX_LINKS + 1).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Limit, "{}", e.message);
    }

    /// The items of the collection values of the rows read share one budget.
    #[test]
    fn collection_values_share_the_row_budget() {
        let m = meta();
        let p = column(&m, "Ints");
        let mut budget = 5;
        let list = structural(&json!([1, 2, 3]), &p, &m, 0, &mut budget).unwrap();
        assert_eq!(
            list,
            RemoteValue::List(vec![
                RemoteValue::Int(1),
                RemoteValue::Int(2),
                RemoteValue::Int(3)
            ])
        );
        assert_eq!(budget, 2);
        let e = structural(&json!([1, 2, 3]), &p, &m, 0, &mut budget).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Limit);
        assert!(structural(&json!(["x"]), &p, &m, 0, &mut 9).is_err());
    }

    /// A navigation property's URL: the entity's key (several, quoted texts) after its set's
    /// URL, or the link the payload gives on the feed's origin only.
    #[test]
    fn navigation_urls() {
        let svc = Service {
            client: Arc::new(Client::new(crate::Settings::default())),
            opts: Options {
                url: "http://h/svc/".into(),
                headers: Vec::new(),
                query: Vec::new(),
                timeout: None,
                more_columns: false,
                function_overloads: None,
                omit_nulls: false,
            },
            metadata: Arc::new(meta()),
            legacy: false,
            offline: true,
            calls: AtomicUsize::new(0),
        };
        let place = Place {
            collection: Some("http://h/svc/As?$top=2".into()),
            links: 0,
        };
        let obj = json!({"K": "O'Hara x", "N": 7});
        let obj = obj.as_object().unwrap();
        let url = entity_url(obj, "S.A", &svc, &place);
        assert_eq!(url.as_deref(), Some("http://h/svc/As(K='O''Hara%20x',N=7)"));
        assert_eq!(
            link(obj, "Peer", url.as_deref(), &svc, "http://h/svc/As").as_deref(),
            Some("http://h/svc/As(K='O''Hara%20x',N=7)/Peer")
        );
        let given = json!({"Peer@odata.navigationLink": "As('a')/Peer", "@odata.id": "http://other/x"});
        let given = given.as_object().unwrap();
        assert_eq!(entity_url(given, "S.A", &svc, &place), None, "another origin");
        assert_eq!(
            link(given, "Peer", None, &svc, "http://h/svc/As").as_deref(),
            Some("http://h/svc/As('a')/Peer")
        );
        let legacy = Service { legacy: true, ..svc };
        assert_eq!(
            entity_url(obj, "S.A", &legacy, &place).as_deref(),
            Some("http://h/svc/As(K='O''Hara%20x',N=7L)")
        );
    }
}
