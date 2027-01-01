//! An OData service's `$metadata` (CSDL XML, OData v4 *CSDL XML Representation*; the v2/v3
//! `edmx` documents have the same elements): its entity sets and the properties of their entity
//! types, base types first: the structural ones (primitive, complex, collection, duration), then
//! the navigation properties (v4 `NavigationProperty Type`, v2/v3 through their `Association`).
//! Streams and geography properties are left out (docs/formats/odata.md). The entity container's
//! singletons (v4), function imports (v4 `FunctionImport` of an unbound `Function`, v2/v3 a
//! `FunctionImport` read with `GET`) and action imports (v4 `ActionImport`, v2/v3 the other
//! function imports) are read too, and the v4 functions and actions bound to the entities of an
//! entity set or a singleton, or to an entity set.

use std::collections::HashMap;

use bicraft_data::connect::RemoteType;

/// Most XML nodes a document may have.
const MAX_NODES: u32 = 4_000_000;
/// Deepest base-type chain followed.
const MAX_BASES: usize = 32;

/// How a property's value reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shape {
    /// A primitive value of the property's [`Property::ty`].
    Primitive,
    /// An `Edm.Duration` (v4) or an `Edm.Time` (v2/v3): a duration.
    Duration,
    /// A value of the complex type of that qualified name: a record of its properties
    /// ([`Metadata::complex`]).
    Complex(String),
    /// A collection: a list of values of the item property.
    Collection(Box<Property>),
    /// The fields a payload holds that the metadata does not declare (`MoreColumns`): a record.
    Undeclared,
    /// A navigation property to the entity type `target` (qualified name): one entity (a
    /// record) or, `many`, a collection of them (a table).
    Navigation { target: String, many: bool },
}

/// A property with an M column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property {
    pub name: String,
    /// The EDM type name (`Edm.Int32`, or `Edm.String` for an enumeration, the qualified name of
    /// a complex or entity type, `Collection(…)`).
    pub edm: String,
    pub ty: RemoteType,
    pub shape: Shape,
}

impl Property {
    /// A property of the EDM primitive type `edm` (`None`: no column).
    pub fn primitive(name: &str, edm: &str) -> Option<Self> {
        Some(Self {
            name: name.to_string(),
            edm: edm.to_string(),
            ty: edm_type(edm)?,
            shape: Shape::Primitive,
        })
    }

    /// A value of the EDM primitive type `edm`, or of a collection of one, as an answer's context names
    /// it (`Edm.Int64`, `Collection(Edm.Date)`); `None` for any other type.
    pub fn of_type(edm: &str) -> Option<Self> {
        let named = |edm: &str, ty, shape| Self {
            name: "value".into(),
            edm: edm.to_string(),
            ty,
            shape,
        };
        if let Some(item) = collection_of(edm) {
            let item = Self::of_type(item).filter(|p| !matches!(p.shape, Shape::Collection(_)))?;
            return Some(named(edm, RemoteType::Any, Shape::Collection(Box::new(item))));
        }
        if edm == "Edm.Duration" || edm == "Edm.Time" {
            return Some(named(edm, RemoteType::Any, Shape::Duration));
        }
        Self::primitive("value", edm)
    }

    /// Whether this is a navigation property.
    pub fn is_navigation(&self) -> bool {
        matches!(self.shape, Shape::Navigation { .. })
    }
}

/// An entity set and the columns of its rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntitySet {
    pub name: String,
    /// The qualified name of its entity type.
    pub entity_type: String,
    pub columns: Vec<Property>,
}

/// An entity type: its columns (structural properties, then navigation properties, base types
/// first) and its key properties.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntityType {
    pub columns: Vec<Property>,
    pub key: Vec<String>,
    /// Its entities may hold fields its columns do not declare: the type is open (`OpenType`), or
    /// another one derives from it.
    pub open: bool,
}

/// A singleton of the entity container (v4): one entity of `entity_type`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Singleton {
    pub name: String,
    pub entity_type: String,
}

/// A parameter of a function import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parameter {
    pub name: String,
    /// The EDM type name, resolved (an enumeration is `Edm.String`).
    pub edm: String,
    /// Its M type; `None` for a type BIcraft does not send (complex, collection, entity).
    pub ty: Option<RemoteType>,
    /// `Nullable="false"` not given.
    pub nullable: bool,
    /// Annotated `Core.OptionalParameter` (OData v4.01).
    pub optional: bool,
}

/// What a function import returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Returns {
    /// Entities of the entity type `target`: one (a record) or, `many`, a table.
    Entities { target: String, many: bool },
    /// A structural value: a primitive, a duration, a complex value or a collection of them,
    /// read as the property named after the function.
    Value(Property),
    /// No return type, or one BIcraft does not read: the call is refused.
    Unknown(String),
}

/// What a bound function is called on: its URL follows the one of an entity set or a singleton.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bound {
    /// The entity set or the singleton.
    pub to: String,
    /// The qualified name of the function.
    pub function: String,
    /// The key properties of the entity of the set it is called on, the first parameters of
    /// [`FunctionImport::params`]; none for a function bound to the set or to a singleton.
    pub key: Vec<String>,
}

/// A function import: an unbound function the service runs on `GET`; or a bound function
/// (`bound`), as if it were imported once for each entity set and singleton it can be called on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionImport {
    /// The import's name; `<set or singleton>/<qualified name>` for a bound function.
    pub name: String,
    pub bound: Option<Bound>,
    pub params: Vec<Parameter>,
    pub returns: Returns,
    /// The entity set its entities belong to (`EntitySet`), when the metadata names one.
    pub entity_set: Option<String>,
    /// The overloads this one stands for (`FunctionOverloads = false`); none when it is a function of the
    /// service.
    pub overloads: Vec<FunctionImport>,
}

/// What `$metadata` says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Metadata {
    pub sets: Vec<EntitySet>,
    /// Entity types by qualified name.
    pub entities: HashMap<String, EntityType>,
    /// Complex types by qualified name: their structural properties, base types first.
    pub complex: HashMap<String, Vec<Property>>,
    pub singletons: Vec<Singleton>,
    /// The function imports, each overload of a v4 function its own entry, then the bound
    /// functions.
    pub functions: Vec<FunctionImport>,
    /// The names of the action imports (and of the v2/v3 function imports that are not read
    /// with `GET`), and of the bound actions, named as the bound functions: a query does not run
    /// them.
    pub actions: Vec<String>,
}

impl Metadata {
    pub fn set(&self, name: &str) -> Option<&EntitySet> {
        self.sets.iter().find(|s| s.name == name)
    }

    pub fn singleton(&self, name: &str) -> Option<&Singleton> {
        self.singletons.iter().find(|s| s.name == name)
    }
}

/// Most function imports, overloads included, read from one document.
pub const MAX_FUNCTIONS: usize = 1_000;
/// Most parameters a function import may take.
pub const MAX_PARAMS: usize = 64;

/// The M type of an EDM primitive type (`None`: no column).
pub fn edm_type(name: &str) -> Option<RemoteType> {
    Some(match name {
        "Edm.String" | "Edm.Guid" => RemoteType::Text,
        "Edm.Boolean" => RemoteType::Logical,
        "Edm.SByte" => RemoteType::Int8,
        "Edm.Byte" | "Edm.Int16" => RemoteType::Int16,
        "Edm.Int32" => RemoteType::Int32,
        "Edm.Int64" => RemoteType::Int64,
        "Edm.Single" => RemoteType::Single,
        "Edm.Double" => RemoteType::Double,
        "Edm.Decimal" => RemoteType::Decimal,
        "Edm.Date" => RemoteType::Date,
        // OData v2/v3: a date and time without offset
        "Edm.DateTime" => RemoteType::DateTime,
        "Edm.DateTimeOffset" => RemoteType::DateTimeZone,
        "Edm.TimeOfDay" => RemoteType::Time,
        "Edm.Binary" => RemoteType::Binary,
        _ => return None,
    })
}

/// A navigation property as declared: v4 gives its type, v2/v3 its association and the role it
/// goes to.
enum RawNav {
    Typed(String),
    Association { relationship: String, to_role: String },
}

#[derive(Default)]
struct RawType {
    base: Option<String>,
    props: Vec<(String, String)>,
    navs: Vec<(String, RawNav)>,
    key: Vec<String>,
    open: bool,
}

fn attr<'a>(n: &roxmltree::Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attribute(name)
}

/// Deepest element nesting a document may have (the XML parser recurses on nesting; CSDL is a
/// handful of levels deep).
const MAX_DEPTH: usize = 256;

/// Whether the elements of `xml` nest at most [`MAX_DEPTH`] deep, counted from its tags (an
/// overestimate when a comment or an attribute value holds `<`: never an underestimate), and
/// have no more attributes and namespaces than the parser reads in time.
pub(crate) fn shallow(xml: &str) -> bool {
    let b = xml.as_bytes();
    let mut depth = 0usize;
    let mut i = 0usize;
    while let Some(off) = b.get(i..).and_then(|r| r.iter().position(|&c| c == b'<')) {
        let at = i + off;
        match b.get(at + 1) {
            Some(b'/') => depth = depth.saturating_sub(1),
            Some(b'!' | b'?') | None => {}
            Some(_) => {
                let end = b
                    .get(at..)
                    .and_then(|r| r.iter().position(|&c| c == b'>'))
                    .map(|e| at + e);
                let empty = end.is_some_and(|e| e > 0 && b.get(e - 1) == Some(&b'/'));
                if !empty {
                    depth += 1;
                    if depth > MAX_DEPTH {
                        return false;
                    }
                }
            }
        }
        i = at + 1;
    }
    bicraft_opc::xml_fits(xml)
}

/// The element children of `n` named `name`.
fn children<'a, 'i>(
    n: roxmltree::Node<'a, 'i>,
    name: &'static str,
) -> impl Iterator<Item = roxmltree::Node<'a, 'i>> {
    n.children()
        .filter(move |c| c.is_element() && c.tag_name().name() == name)
}

/// The inner type of `Collection(…)`.
fn collection_of(t: &str) -> Option<&str> {
    t.strip_prefix("Collection(")?.strip_suffix(')')
}

/// Parses a `$metadata` document.
pub fn parse(xml: &str) -> Result<Metadata, String> {
    if !shallow(xml) {
        return Err(format!(
            "the OData metadata nests elements more than {MAX_DEPTH} deep"
        ));
    }
    let opts = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_NODES,
        ..roxmltree::ParsingOptions::default()
    };
    let doc = roxmltree::Document::parse_with_options(xml, opts)
        .map_err(|e| format!("the OData metadata is not XML: {e}"))?;
    // qualified names: Namespace.Name, and the same through the schema's Alias
    let mut entities: HashMap<String, RawType> = HashMap::new();
    let mut complex: HashMap<String, RawType> = HashMap::new();
    let mut enums: Vec<String> = Vec::new();
    let mut defs: HashMap<String, String> = HashMap::new();
    let mut aliases: HashMap<String, String> = HashMap::new();
    // v2/v3 associations: their ends (role, type, multiplicity)
    let mut associations: HashMap<String, Vec<(String, String, String)>> = HashMap::new();
    let mut containers = Vec::new();
    // v4 unbound functions by qualified name: (parameters (name, type, nullable, optional),
    // return type), one per overload
    type RawFunction = (Vec<(String, String, bool, bool)>, Option<String>);
    let mut functions: HashMap<String, Vec<RawFunction>> = HashMap::new();
    // bound functions and actions: the qualified name, the function's parameters (the first
    // is what it is bound to) and return type, whether it is an action
    let mut bound: Vec<(String, RawFunction, bool)> = Vec::new();
    for schema in doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "Schema")
    {
        let Some(ns) = attr(&schema, "Namespace") else {
            continue;
        };
        if let Some(a) = attr(&schema, "Alias") {
            aliases.insert(a.to_string(), ns.to_string());
        }
        for child in schema.children().filter(roxmltree::Node::is_element) {
            let Some(name) = attr(&child, "Name") else {
                continue;
            };
            let q = format!("{ns}.{name}");
            match child.tag_name().name() {
                kind @ ("EntityType" | "ComplexType") => {
                    let props = children(child, "Property")
                        .filter_map(|p| Some((attr(&p, "Name")?.to_string(), attr(&p, "Type")?.to_string())))
                        .collect();
                    let navs = children(child, "NavigationProperty")
                        .filter_map(|p| {
                            let name = attr(&p, "Name")?.to_string();
                            let nav = match (attr(&p, "Type"), attr(&p, "Relationship"), attr(&p, "ToRole")) {
                                (Some(t), _, _) => RawNav::Typed(t.to_string()),
                                (None, Some(r), Some(to)) => RawNav::Association {
                                    relationship: r.to_string(),
                                    to_role: to.to_string(),
                                },
                                _ => return None,
                            };
                            Some((name, nav))
                        })
                        .collect();
                    let key = children(child, "Key")
                        .flat_map(|k| children(k, "PropertyRef"))
                        .filter_map(|r| attr(&r, "Name").map(str::to_string))
                        .collect();
                    let t = RawType {
                        base: attr(&child, "BaseType").map(str::to_string),
                        props,
                        navs,
                        key,
                        open: attr(&child, "OpenType") == Some("true"),
                    };
                    if kind == "EntityType" {
                        entities.insert(q, t);
                    } else {
                        complex.insert(q, t);
                    }
                }
                "Association" => {
                    let ends = children(child, "End")
                        .filter_map(|e| {
                            Some((
                                attr(&e, "Role")?.to_string(),
                                attr(&e, "Type")?.to_string(),
                                attr(&e, "Multiplicity").unwrap_or("1").to_string(),
                            ))
                        })
                        .collect();
                    associations.insert(q, ends);
                }
                "EnumType" => enums.push(q),
                "TypeDefinition" => {
                    if let Some(u) = attr(&child, "UnderlyingType") {
                        defs.insert(q, u.to_string());
                    }
                }
                "EntityContainer" => containers.push(child),
                "Function" if attr(&child, "IsBound") != Some("true") => {
                    let overloads = functions.entry(q).or_default();
                    if overloads.len() < MAX_FUNCTIONS {
                        overloads.push((
                            raw_params(child),
                            children(child, "ReturnType").find_map(|r| attr(&r, "Type").map(str::to_string)),
                        ));
                    }
                }
                kind @ ("Function" | "Action")
                    if attr(&child, "IsBound") == Some("true") && bound.len() < MAX_FUNCTIONS =>
                {
                    let ret =
                        children(child, "ReturnType").find_map(|r| attr(&r, "Type").map(str::to_string));
                    bound.push((q, (raw_params(child), ret), kind == "Action"));
                }
                _ => {}
            }
        }
    }
    let resolve = |t: &str| -> String {
        match t.rsplit_once('.') {
            Some((prefix, name)) if aliases.contains_key(prefix) => {
                format!("{}.{name}", aliases.get(prefix).map_or(prefix, String::as_str))
            }
            _ => t.to_string(),
        }
    };
    // a structural property's column; a collection's items are never collections themselves
    let column = |name: &str, t: &str| -> Option<Property> {
        let primitive = |t: &str| -> Option<Property> {
            let mut t = resolve(t);
            for _ in 0..MAX_BASES {
                match defs.get(&t) {
                    Some(u) => t = resolve(u),
                    None => break,
                }
            }
            let (edm, ty, shape) = if enums.contains(&t) {
                ("Edm.String".to_string(), RemoteType::Text, Shape::Primitive)
            } else if t == "Edm.Duration" || t == "Edm.Time" {
                (t, RemoteType::Any, Shape::Duration)
            } else if complex.contains_key(&t) {
                (t.clone(), RemoteType::Record, Shape::Complex(t))
            } else {
                let ty = edm_type(&t)?;
                (t, ty, Shape::Primitive)
            };
            Some(Property {
                name: name.to_string(),
                edm,
                ty,
                shape,
            })
        };
        match collection_of(t.trim()) {
            Some(inner) if collection_of(inner.trim()).is_none() => {
                let item = primitive(inner.trim())?;
                Some(Property {
                    name: name.to_string(),
                    edm: format!("Collection({})", item.edm),
                    ty: RemoteType::Any,
                    shape: Shape::Collection(Box::new(item)),
                })
            }
            Some(_) => None,
            None => primitive(t.trim()),
        }
    };
    let navigation = |name: &str, nav: &RawNav| -> Option<Property> {
        let (target, many) = match nav {
            RawNav::Typed(t) => match collection_of(t.trim()) {
                Some(inner) => (resolve(inner.trim()), true),
                None => (resolve(t.trim()), false),
            },
            RawNav::Association {
                relationship,
                to_role,
            } => {
                let ends = associations.get(&resolve(relationship))?;
                let (_, t, m) = ends.iter().find(|(role, _, _)| role == to_role)?;
                (resolve(t), m == "*")
            }
        };
        if !entities.contains_key(&target) {
            return None;
        }
        Some(Property {
            name: name.to_string(),
            edm: if many {
                format!("Collection({target})")
            } else {
                target.clone()
            },
            ty: if many {
                RemoteType::Table
            } else {
                RemoteType::Record
            },
            shape: Shape::Navigation { target, many },
        })
    };
    // a type's chain, most derived first
    fn chain_of<'a>(
        types: &'a HashMap<String, RawType>,
        ty: String,
        resolve: &dyn Fn(&str) -> String,
    ) -> Vec<&'a RawType> {
        let mut chain: Vec<&RawType> = Vec::new();
        let mut cur = Some(ty);
        while let Some(t) = cur {
            if chain.len() >= MAX_BASES {
                break;
            }
            let Some(e) = types.get(&t) else { break };
            chain.push(e);
            cur = e.base.as_deref().map(resolve);
        }
        chain
    }
    let chain = |types, ty: &str| chain_of(types, resolve(ty), &resolve);
    let structural = |chain: &[&RawType]| -> Vec<Property> {
        let mut columns: Vec<Property> = Vec::new();
        for e in chain.iter().rev() {
            for (n, t) in &e.props {
                if columns.iter().any(|c| c.name == *n) {
                    continue;
                }
                if let Some(p) = column(n, t) {
                    columns.push(p);
                }
            }
        }
        columns
    };
    let mut complex_out = HashMap::new();
    for name in complex.keys() {
        complex_out.insert(name.clone(), structural(&chain(&complex, name)));
    }
    let bases: std::collections::HashSet<String> = entities
        .values()
        .filter_map(|e| e.base.as_deref().map(resolve))
        .collect();
    let mut entities_out = HashMap::new();
    for name in entities.keys() {
        let chain = chain(&entities, name);
        let mut columns = structural(&chain);
        for e in chain.iter().rev() {
            for (n, nav) in &e.navs {
                if columns.iter().any(|c| c.name == *n) {
                    continue;
                }
                if let Some(p) = navigation(n, nav) {
                    columns.push(p);
                }
            }
        }
        // the key is declared on the root of the chain
        let key = chain
            .iter()
            .rev()
            .find(|e| !e.key.is_empty())
            .map(|e| e.key.clone())
            .unwrap_or_default();
        entities_out.insert(
            name.clone(),
            EntityType {
                columns,
                key,
                open: bases.contains(name) || chain.iter().any(|e| e.open),
            },
        );
    }
    let mut sets = Vec::new();
    let mut singletons = Vec::new();
    let mut imports = Vec::new();
    let mut actions = Vec::new();
    // a parameter's or a return value's type
    let parameter = |(name, t, nullable, optional): &(String, String, bool, bool)| -> Parameter {
        let p = column(name, t).filter(|p| matches!(p.shape, Shape::Primitive | Shape::Duration));
        Parameter {
            name: name.clone(),
            edm: p.as_ref().map_or_else(|| resolve(t), |p| p.edm.clone()),
            ty: p.map(|p| p.ty),
            nullable: *nullable,
            optional: *optional,
        }
    };
    let returns = |name: &str, t: Option<&str>| -> Returns {
        let Some(t) = t.map(str::trim) else {
            return Returns::Unknown("no return type".into());
        };
        let (inner, many) = match collection_of(t) {
            Some(inner) => (resolve(inner.trim()), true),
            None => (resolve(t), false),
        };
        if entities_out.contains_key(&inner) {
            return Returns::Entities { target: inner, many };
        }
        column(name, t).map_or_else(|| Returns::Unknown(t.to_string()), Returns::Value)
    };
    for c in &containers {
        for s in children(*c, "Singleton") {
            if let (Some(name), Some(ty)) = (attr(&s, "Name"), attr(&s, "Type")) {
                singletons.push(Singleton {
                    name: name.to_string(),
                    entity_type: resolve(ty),
                });
            }
        }
        for f in children(*c, "FunctionImport") {
            let Some(name) = attr(&f, "Name") else { continue };
            if imports.len() >= MAX_FUNCTIONS {
                break;
            }
            let entity_set = attr(&f, "EntitySet").map(str::to_string);
            match attr(&f, "Function") {
                // v4: the import of an unbound function, each overload an entry
                Some(func) => {
                    for (params, ret) in functions.get(&resolve(func)).into_iter().flatten() {
                        imports.push(FunctionImport {
                            name: name.to_string(),
                            bound: None,
                            params: params.iter().take(MAX_PARAMS).map(parameter).collect(),
                            returns: returns(name, ret.as_deref()),
                            entity_set: entity_set.clone(),
                            overloads: Vec::new(),
                        });
                    }
                }
                // v2/v3: read with GET when the service says so, an action otherwise
                None => {
                    let get = f
                        .attributes()
                        .any(|a| a.name() == "HttpMethod" && a.value().eq_ignore_ascii_case("GET"))
                        || attr(&f, "IsSideEffecting") == Some("false");
                    if attr(&f, "IsBindable") == Some("true") && bound.len() < MAX_FUNCTIONS {
                        // v3 (`[MS-ODATA]` 2.2.1.4): called on what its first parameter names, its name
                        // after its container's (2.2.3.1, `functionFQName`)
                        let own = attr(c, "Name").map_or_else(|| name.to_string(), |c| format!("{c}.{name}"));
                        let ret = attr(&f, "ReturnType").map(str::to_string);
                        bound.push((own, (raw_params(f), ret), !get));
                    } else if get {
                        imports.push(FunctionImport {
                            name: name.to_string(),
                            bound: None,
                            params: raw_params(f).iter().take(MAX_PARAMS).map(parameter).collect(),
                            returns: returns(name, attr(&f, "ReturnType")),
                            entity_set,
                            overloads: Vec::new(),
                        });
                    } else {
                        actions.push(name.to_string());
                    }
                }
            }
        }
        for a in children(*c, "ActionImport") {
            if let Some(name) = attr(&a, "Name") {
                actions.push(name.to_string());
            }
        }
    }
    for c in containers {
        for s in children(c, "EntitySet") {
            let (Some(name), Some(ty)) = (attr(&s, "Name"), attr(&s, "EntityType")) else {
                continue;
            };
            let ty = resolve(ty);
            let columns = entities_out
                .get(&ty)
                .map(|e: &EntityType| e.columns.clone())
                .unwrap_or_default();
            sets.push(EntitySet {
                name: name.to_string(),
                entity_type: ty,
                columns,
            });
        }
    }
    // the bound functions and actions, once for each entity set and singleton of their type or of
    // one derived from it
    let hosts: Vec<(&str, &str, bool)> = sets
        .iter()
        .map(|s: &EntitySet| (s.name.as_str(), s.entity_type.as_str(), true))
        .chain(
            singletons
                .iter()
                .map(|s: &Singleton| (s.name.as_str(), s.entity_type.as_str(), false)),
        )
        .collect();
    let of_type = |ty: &str, base: &str| {
        let mut cur = Some(ty.to_string());
        (0..MAX_BASES).any(|_| {
            let Some(t) = cur.take() else { return false };
            let found = t == base;
            cur = entities.get(&t).and_then(|e| e.base.as_deref()).map(resolve);
            found
        })
    };
    for (function, (params, ret), action) in &bound {
        let Some(((_, first, _, _), rest)) = params.split_first() else {
            continue;
        };
        let (base, whole) = match collection_of(first.trim()) {
            Some(inner) => (resolve(inner.trim()), true),
            None => (resolve(first.trim()), false),
        };
        for (to, ty, is_set) in &hosts {
            if imports.len() >= MAX_FUNCTIONS || actions.len() >= MAX_FUNCTIONS {
                break;
            }
            if whole && !is_set || !of_type(ty, &base) {
                continue;
            }
            let name = format!("{to}/{function}");
            if *action {
                actions.push(name);
                continue;
            }
            let mut all = Vec::new();
            let mut key = Vec::new();
            if *is_set && !whole {
                let Some(t) = entities_out.get(*ty) else { continue };
                let columns = t.key.iter().map(|k| t.columns.iter().find(|c| c.name == *k));
                let Some(columns) = columns
                    .collect::<Option<Vec<&Property>>>()
                    .filter(|c| !c.is_empty())
                else {
                    continue;
                };
                for c in columns {
                    key.push(c.name.clone());
                    // told apart from a parameter of the same name
                    let same = rest.iter().any(|(n, _, _, _)| *n == c.name);
                    all.push(Parameter {
                        name: if same {
                            format!("{}Key", c.name)
                        } else {
                            c.name.clone()
                        },
                        edm: c.edm.clone(),
                        ty: Some(c.ty),
                        nullable: false,
                        optional: false,
                    });
                }
            }
            all.extend(rest.iter().take(MAX_PARAMS).map(parameter));
            let returns = returns(function, ret.as_deref());
            // the entities it returns are those of the one set of their type
            let entity_set = match &returns {
                Returns::Entities { target, .. } => {
                    let mut of = sets.iter().filter(|s| s.entity_type == *target);
                    of.next().filter(|_| of.next().is_none()).map(|s| s.name.clone())
                }
                _ => None,
            };
            imports.push(FunctionImport {
                name,
                bound: Some(Bound {
                    to: to.to_string(),
                    function: function.clone(),
                    key,
                }),
                params: all,
                returns,
                entity_set,
                overloads: Vec::new(),
            });
        }
    }
    actions.truncate(MAX_FUNCTIONS);
    singletons.truncate(MAX_FUNCTIONS);
    Ok(Metadata {
        sets,
        entities: entities_out,
        complex: complex_out,
        singletons,
        functions: imports,
        actions,
    })
}

/// The parameters of a function or function import: (name, type, nullable, optional).
fn raw_params(n: roxmltree::Node<'_, '_>) -> Vec<(String, String, bool, bool)> {
    children(n, "Parameter")
        .take(MAX_PARAMS)
        .filter_map(|p| {
            let optional = children(p, "Annotation")
                .any(|a| attr(&a, "Term").is_some_and(|t| t.ends_with(".OptionalParameter")));
            Some((
                attr(&p, "Name")?.to_string(),
                attr(&p, "Type")?.to_string(),
                attr(&p, "Nullable") != Some("false"),
                optional,
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sets_types_bases_aliases() {
        let xml = r#"<?xml version="1.0"?>
<edmx:Edmx Version="4.0" xmlns:edmx="http://docs.oasis-open.org/odata/ns/edmx">
 <edmx:DataServices>
  <Schema Namespace="Shop.Model" Alias="self" xmlns="http://docs.oasis-open.org/odata/ns/edm">
   <EnumType Name="Color"><Member Name="Red"/></EnumType>
   <TypeDefinition Name="Money" UnderlyingType="Edm.Decimal"/>
   <EntityType Name="Base"><Key><PropertyRef Name="ID"/></Key><Property Name="ID" Type="Edm.Int32" Nullable="false"/></EntityType>
   <EntityType Name="Product" BaseType="self.Base">
    <Property Name="Name" Type="Edm.String"/>
    <Property Name="Price" Type="self.Money"/>
    <Property Name="Color" Type="Shop.Model.Color"/>
    <Property Name="Tags" Type="Collection(Edm.String)"/>
    <Property Name="Since" Type="Edm.DateTimeOffset"/>
    <NavigationProperty Name="Category" Type="self.Category"/>
   </EntityType>
   <EntityContainer Name="Shop">
    <EntitySet Name="Products" EntityType="self.Product"/>
    <Singleton Name="Me" Type="self.Product"/>
   </EntityContainer>
  </Schema>
 </edmx:DataServices>
</edmx:Edmx>"#;
        let m = parse(xml).unwrap();
        let p = m.set("Products").unwrap();
        let cols: Vec<(&str, RemoteType)> = p.columns.iter().map(|c| (c.name.as_str(), c.ty)).collect();
        assert_eq!(
            cols,
            [
                ("ID", RemoteType::Int32),
                ("Name", RemoteType::Text),
                ("Price", RemoteType::Decimal),
                ("Color", RemoteType::Text),
                ("Tags", RemoteType::Any),
                ("Since", RemoteType::DateTimeZone),
            ]
        );
        assert_eq!(m.sets.len(), 1);
        assert_eq!(
            m.entities.get("Shop.Model.Product").map(|t| t.key.clone()),
            Some(vec!["ID".to_string()])
        );
        assert!(parse("<a><b></a>").is_err());
        assert!(parse("<!DOCTYPE x [<!ENTITY e 'x'>]><x>&e;</x>").is_err());
    }

    /// Complex, collection, duration and navigation properties (v4 types, v2/v3 associations);
    /// a complex type that holds itself parses (its values are bounded when read).
    #[test]
    fn complex_collections_durations_and_navigation() {
        let v4 = r#"<edmx:Edmx Version="4.0" xmlns:edmx="http://docs.oasis-open.org/odata/ns/edmx"><edmx:DataServices>
  <Schema Namespace="S" xmlns="http://docs.oasis-open.org/odata/ns/edm">
   <ComplexType Name="Node"><Property Name="Next" Type="S.Node"/><Property Name="V" Type="Edm.Int32"/></ComplexType>
   <EntityType Name="A"><Key><PropertyRef Name="K"/></Key>
    <Property Name="K" Type="Edm.String"/>
    <Property Name="N" Type="S.Node"/>
    <Property Name="Ns" Type="Collection(S.Node)"/>
    <Property Name="Deep" Type="Collection(Collection(Edm.Int32))"/>
    <Property Name="D" Type="Edm.Duration"/>
    <Property Name="Pic" Type="Edm.Stream"/>
    <NavigationProperty Name="Many" Type="Collection(S.A)"/>
    <NavigationProperty Name="One" Type="S.A" Nullable="false"/>
    <NavigationProperty Name="Gone" Type="S.Missing"/>
   </EntityType>
   <EntityContainer Name="C"><EntitySet Name="As" EntityType="S.A"/></EntityContainer>
  </Schema></edmx:DataServices></edmx:Edmx>"#;
        let m = parse(v4).unwrap();
        let shapes: Vec<(&str, &Shape)> = m
            .set("As")
            .unwrap()
            .columns
            .iter()
            .map(|c| (c.name.as_str(), &c.shape))
            .collect();
        let node = Shape::Complex("S.Node".into());
        assert_eq!(shapes.len(), 6, "{shapes:?}");
        assert_eq!(shapes[1], ("N", &node));
        assert!(matches!(shapes[2].1, Shape::Collection(item) if item.shape == node));
        assert_eq!(shapes[3], ("D", &Shape::Duration));
        let nav = |target: &str, many| Shape::Navigation {
            target: target.into(),
            many,
        };
        assert_eq!(shapes[4], ("Many", &nav("S.A", true)));
        assert_eq!(shapes[5], ("One", &nav("S.A", false)));
        assert_eq!(m.complex.get("S.Node").map(Vec::len), Some(2));
        let v3 = r#"<edmx:Edmx Version="1.0" xmlns:edmx="http://schemas.microsoft.com/ado/2007/06/edmx"><edmx:DataServices>
  <Schema Namespace="T" xmlns="http://schemas.microsoft.com/ado/2009/11/edm">
   <EntityType Name="P"><Key><PropertyRef Name="ID"/></Key><Property Name="ID" Type="Edm.Int64"/><Property Name="At" Type="Edm.Time"/>
    <NavigationProperty Name="Cat" Relationship="T.P_C" FromRole="P" ToRole="C"/>
   </EntityType>
   <EntityType Name="C"><Key><PropertyRef Name="ID"/></Key><Property Name="ID" Type="Edm.Int32"/>
    <NavigationProperty Name="Ps" Relationship="T.P_C" FromRole="C" ToRole="P"/>
   </EntityType>
   <Association Name="P_C"><End Type="T.P" Role="P" Multiplicity="*"/><End Type="T.C" Role="C" Multiplicity="0..1"/></Association>
   <EntityContainer Name="X"><EntitySet Name="Ps" EntityType="T.P"/><EntitySet Name="Cs" EntityType="T.C"/></EntityContainer>
  </Schema></edmx:DataServices></edmx:Edmx>"#;
        let m = parse(v3).unwrap();
        let p: Vec<&Shape> = m.set("Ps").unwrap().columns.iter().map(|c| &c.shape).collect();
        assert_eq!(p[1], &Shape::Duration);
        assert_eq!(p[2], &nav("T.C", false));
        let c = &m.set("Cs").unwrap().columns[1];
        assert_eq!(c.shape, nav("T.P", true));
        assert_eq!(c.ty, RemoteType::Table);
    }
}
