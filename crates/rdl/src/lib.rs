//! L3: a read-only outline of paginated report files (`.rdl`, Report Definition Language).
//! Role: parse report (legacy)
//!
//! [`outline`] reads an RDL document (any of the 2005, 2008, 2010 and 2016 namespaces: elements
//! are matched by local name) and lists its data sources (connection strings with their secrets
//! masked), datasets (data source, command text, fields), report parameters (type, prompt,
//! defaults, allowed values) and report items (data regions, text boxes, images, subreports and
//! the rest) with the dataset and fields each uses. Nothing is rendered or evaluated. The format
//! facts are in `docs/formats/rdl.md`.
//!
//! The input is untrusted: its size, node count and nesting depth are capped, DTDs are refused
//! (so no entity is ever expanded or fetched), and every malformed input yields an [`Error`].
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use std::collections::BTreeSet;

use roxmltree::{Document, Node, ParsingOptions};
use serde::Serialize;

/// Most bytes read from one file.
pub const MAX_BYTES: usize = 32 << 20;
/// Most XML nodes parsed.
pub const MAX_NODES: u32 = 2_000_000;
/// Deepest element nesting accepted.
pub const MAX_DEPTH: usize = 256;

/// Why a file cannot be outlined.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("the file is {0} bytes, over the {MAX_BYTES}-byte limit of a report definition")]
    TooLarge(usize),
    #[error("the file is not UTF-8 or UTF-16 text")]
    NotText,
    #[error("not valid XML: {0}")]
    Xml(String),
    #[error("not a report definition: the root element is `{0}`, not `Report`")]
    NotReport(String),
    #[error("elements are nested more than {MAX_DEPTH} deep")]
    TooDeep,
}

/// The outline of a report definition.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Outline {
    /// The namespace of the root element.
    pub namespace: String,
    /// The schema version that namespace names (`2016/01`, …), when it is a known one.
    pub version: Option<&'static str>,
    pub data_sources: Vec<DataSource>,
    pub datasets: Vec<Dataset>,
    pub parameters: Vec<Parameter>,
    pub items: Vec<Item>,
}

/// A data source.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct DataSource {
    pub name: String,
    /// `embedded` (its own connection properties) or `shared` (a reference to a shared data
    /// source on the server).
    pub kind: &'static str,
    /// The data extension (`SQL`, `OLEDB`, …) of an embedded source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extension: Option<String>,
    /// The connection string, with password, key, token and secret values masked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub integrated_security: Option<bool>,
    /// The shared data source a `shared` source refers to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
}

/// A dataset: a query on a data source and the fields it gives.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Dataset {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_source: Option<String>,
    /// `Text` (the default), `StoredProcedure` or `TableDirect`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command_text: Option<String>,
    /// The shared dataset this one refers to, when it is not its own query.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_dataset: Option<String>,
    pub query_parameters: Vec<QueryParameter>,
    pub fields: Vec<Field>,
}

/// A parameter of a dataset's query and the expression that gives its value.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct QueryParameter {
    pub name: String,
    pub value: String,
}

/// A field of a dataset: a column of the query (`data_field`) or a calculated value.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Field {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_field: Option<String>,
    /// The expression of a calculated field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// The type the designer recorded, when it did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub type_name: Option<String>,
}

/// A report parameter.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Parameter {
    pub name: String,
    /// `String` (the default), `Boolean`, `DateTime`, `Integer` or `Float`.
    pub data_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    pub nullable: bool,
    pub allow_blank: bool,
    pub multi_value: bool,
    pub hidden: bool,
    /// Default values written in the definition.
    pub defaults: Vec<String>,
    /// Defaults read from a dataset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defaults_from: Option<DatasetRef>,
    /// Allowed values written in the definition.
    pub allowed_values: Vec<AllowedValue>,
    /// Allowed values read from a dataset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed_from: Option<DatasetRef>,
}

/// Values a parameter reads from a dataset.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct DatasetRef {
    pub dataset: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_field: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label_field: Option<String>,
}

/// One allowed value of a parameter.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct AllowedValue {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// A report item.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Item {
    /// `tablix`, `chart`, `textbox`, `image`, `subreport`, `rectangle`, `line`, `map`, `gauge`,
    /// `custom`, or the 2005 data regions `table`, `matrix` and `list`; other elements give their
    /// own name in lower case.
    pub kind: String,
    pub name: String,
    /// Where it is drawn: `body`, `page_header` or `page_footer`.
    pub location: &'static str,
    /// The item it is inside (a rectangle, a data region's cell), when it is inside one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    /// Its dataset: its own, or the one of the data region it is inside.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dataset: Option<String>,
    /// The dataset fields its expressions name (`Fields!Name`), sorted; a data region lists those
    /// of its whole content, except nested data regions.
    pub fields: Vec<String>,
    /// The report a subreport shows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report_name: Option<String>,
    /// Where an image comes from: `External`, `Embedded` or `Database`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_source: Option<String>,
    /// The image's value (a URL, an embedded image name or a field expression).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_value: Option<String>,
}

/// The known RDL namespaces and the schema version each names.
const NAMESPACES: &[(&str, &str)] = &[
    (
        "http://schemas.microsoft.com/sqlserver/reporting/2003/10/reportdefinition",
        "2003/10",
    ),
    (
        "http://schemas.microsoft.com/sqlserver/reporting/2005/01/reportdefinition",
        "2005/01",
    ),
    (
        "http://schemas.microsoft.com/sqlserver/reporting/2008/01/reportdefinition",
        "2008/01",
    ),
    (
        "http://schemas.microsoft.com/sqlserver/reporting/2010/01/reportdefinition",
        "2010/01",
    ),
    (
        "http://schemas.microsoft.com/sqlserver/reporting/2016/01/reportdefinition",
        "2016/01",
    ),
];

/// Report item elements that are data regions: they carry a `DataSetName`.
const DATA_REGIONS: &[&str] = &[
    "Tablix",
    "Chart",
    "GaugePanel",
    "Map",
    "CustomReportItem",
    "Table",
    "Matrix",
    "List",
];

/// Outlines the report definition in `bytes`.
pub fn outline(bytes: &[u8]) -> Result<Outline, Error> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::TooLarge(bytes.len()));
    }
    let text = decode(bytes)?;
    if !bicraft_opc::xml_fits(&text) {
        return Err(Error::Xml("too many attributes or namespaces".into()));
    }
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_NODES,
        ..ParsingOptions::default()
    };
    let doc = Document::parse_with_options(&text, options).map_err(|e| Error::Xml(e.to_string()))?;
    let root = doc.root_element();
    if root.tag_name().name() != "Report" {
        return Err(Error::NotReport(root.tag_name().name().to_string()));
    }
    check_depth(root)?;
    let namespace = root.tag_name().namespace().unwrap_or("").to_string();
    let version = NAMESPACES
        .iter()
        .find(|(ns, _)| ns.eq_ignore_ascii_case(&namespace))
        .map(|(_, v)| *v);
    Ok(Outline {
        version,
        namespace,
        data_sources: children(root, "DataSources", "DataSource")
            .map(data_source)
            .collect(),
        datasets: children(root, "DataSets", "DataSet").map(dataset).collect(),
        parameters: children(root, "ReportParameters", "ReportParameter")
            .map(parameter)
            .collect(),
        items: items(root),
    })
}

/// Outlines `bytes` and drops the result: the fuzz entry point (`docs/dev/checks.md`, "The cargo-fuzz targets").
pub fn fuzz(bytes: &[u8]) {
    let _ = outline(bytes);
}

/// The text of `bytes`: UTF-8 (with or without its byte-order mark) or UTF-16 with one.
fn decode(bytes: &[u8]) -> Result<String, Error> {
    let utf16 = |rest: &[u8], le: bool| {
        let units = rest.as_chunks::<2>().0.iter().map(|&pair| {
            if le {
                u16::from_le_bytes(pair)
            } else {
                u16::from_be_bytes(pair)
            }
        });
        char::decode_utf16(units)
            .collect::<Result<String, _>>()
            .map_err(|_| Error::NotText)
    };
    match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => std::str::from_utf8(rest)
            .map(str::to_string)
            .map_err(|_| Error::NotText),
        [0xFF, 0xFE, rest @ ..] => utf16(rest, true),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, false),
        _ => std::str::from_utf8(bytes)
            .map(str::to_string)
            .map_err(|_| Error::NotText),
    }
}

/// Refuses elements nested deeper than [`MAX_DEPTH`] (iterative: the input is untrusted).
fn check_depth(root: Node<'_, '_>) -> Result<(), Error> {
    let mut stack = vec![(root, 1usize)];
    while let Some((node, depth)) = stack.pop() {
        if depth > MAX_DEPTH {
            return Err(Error::TooDeep);
        }
        stack.extend(node.children().filter(Node::is_element).map(|c| (c, depth + 1)));
    }
    Ok(())
}

/// The first child element of `node` named `name`.
fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
}

/// The text of the child element `name` of `node`, when it has one.
fn text(node: Node<'_, '_>, name: &str) -> Option<String> {
    child(node, name).and_then(|c| c.text()).map(str::to_string)
}

/// Whether the child element `name` of `node` says `true`.
fn flag(node: Node<'_, '_>, name: &str) -> Option<bool> {
    text(node, name).map(|t| t.trim().eq_ignore_ascii_case("true"))
}

/// The elements `item` inside the child `list` of `node` (`DataSets` / `DataSet`).
fn children<'a, 'i: 'a>(
    node: Node<'a, 'i>,
    list: &str,
    item: &'a str,
) -> impl Iterator<Item = Node<'a, 'i>> + 'a {
    child(node, list)
        .into_iter()
        .flat_map(|l| l.children())
        .filter(move |c| c.is_element() && c.tag_name().name() == item)
}

fn name(node: Node<'_, '_>) -> String {
    node.attribute("Name").unwrap_or_default().to_string()
}

fn data_source(node: Node<'_, '_>) -> DataSource {
    let props = child(node, "ConnectionProperties");
    let reference = text(node, "DataSourceReference");
    DataSource {
        name: name(node),
        kind: if props.is_none() && reference.is_some() {
            "shared"
        } else {
            "embedded"
        },
        extension: props.and_then(|p| text(p, "DataProvider")),
        connection: props
            .and_then(|p| text(p, "ConnectString"))
            .map(|c| mask_secrets(&c)),
        integrated_security: props.and_then(|p| flag(p, "IntegratedSecurity")),
        reference,
    }
}

/// Connection string keys whose values are masked (compared in lower case, spaces removed).
const SECRET_KEYS: &[&str] = &["pwd", "accountkey", "sharedaccesssignature", "sas", "apikey"];

/// `s` with the value of every password, key, token or secret entry replaced by `***`.
pub fn mask_secrets(s: &str) -> String {
    s.split(';')
        .map(|part| {
            let Some((key, _)) = part.split_once('=') else {
                return part.to_string();
            };
            let k: String = key
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .to_ascii_lowercase();
            let secret = SECRET_KEYS.contains(&k.as_str())
                || ["password", "secret", "token"].iter().any(|w| k.contains(w));
            if secret {
                format!("{key}=***")
            } else {
                part.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(";")
}

fn dataset(node: Node<'_, '_>) -> Dataset {
    let query = child(node, "Query");
    let shared = child(node, "SharedDataSet");
    Dataset {
        name: name(node),
        data_source: query.and_then(|q| text(q, "DataSourceName")),
        command_type: query.and_then(|q| text(q, "CommandType")),
        command_text: query.and_then(|q| text(q, "CommandText")),
        shared_dataset: shared.and_then(|s| text(s, "SharedDataSetReference")),
        query_parameters: query
            .or(shared)
            .into_iter()
            .flat_map(|q| children(q, "QueryParameters", "QueryParameter"))
            .map(|p| QueryParameter {
                name: name(p),
                value: text(p, "Value").unwrap_or_default(),
            })
            .collect(),
        fields: children(node, "Fields", "Field")
            .map(|f| Field {
                name: name(f),
                data_field: text(f, "DataField"),
                value: text(f, "Value"),
                type_name: text(f, "TypeName"),
            })
            .collect(),
    }
}

fn dataset_ref(node: Node<'_, '_>) -> Option<DatasetRef> {
    let r = child(node, "DataSetReference")?;
    Some(DatasetRef {
        dataset: text(r, "DataSetName").unwrap_or_default(),
        value_field: text(r, "ValueField"),
        label_field: text(r, "LabelField"),
    })
}

fn parameter(node: Node<'_, '_>) -> Parameter {
    let default = child(node, "DefaultValue");
    let valid = child(node, "ValidValues");
    Parameter {
        name: name(node),
        data_type: text(node, "DataType").unwrap_or_else(|| "String".into()),
        prompt: text(node, "Prompt"),
        nullable: flag(node, "Nullable").unwrap_or(false),
        allow_blank: flag(node, "AllowBlank").unwrap_or(false),
        multi_value: flag(node, "MultiValue").unwrap_or(false),
        hidden: flag(node, "Hidden").unwrap_or(false),
        defaults: default
            .into_iter()
            .flat_map(|d| children(d, "Values", "Value"))
            .map(|v| v.text().unwrap_or_default().to_string())
            .collect(),
        defaults_from: default.and_then(dataset_ref),
        allowed_values: valid
            .into_iter()
            .flat_map(|v| children(v, "ParameterValues", "ParameterValue"))
            .map(|v| AllowedValue {
                value: text(v, "Value"),
                label: text(v, "Label"),
            })
            .collect(),
        allowed_from: valid.and_then(dataset_ref),
    }
}

/// The kind an item element is listed as.
fn kind(element: &str) -> String {
    match element {
        "GaugePanel" => "gauge".into(),
        "CustomReportItem" => "custom".into(),
        other => other.to_ascii_lowercase(),
    }
}

/// Where the walk of [`items`] is: the innermost item and data region, and the page area.
#[derive(Clone, Copy)]
struct At {
    item: Option<usize>,
    region: Option<usize>,
    location: &'static str,
}

/// The report items (the children of `ReportItems`, and a data region cell's `CellContents`),
/// in document order, with the fields their expressions name.
fn items(root: Node<'_, '_>) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    let mut fields: Vec<BTreeSet<String>> = Vec::new();
    let start = At {
        item: None,
        region: None,
        location: "body",
    };
    // iterative and in document order: children are pushed in reverse
    let mut stack = vec![(root, start)];
    while let Some((node, mut at)) = stack.pop() {
        if node.is_text() {
            if let Some(t) = node.text() {
                add_fields(t, at, &mut fields);
            }
            continue;
        }
        if !node.is_element() {
            continue;
        }
        for a in node.attributes() {
            add_fields(a.value(), at, &mut fields);
        }
        let tag = node.tag_name().name();
        match tag {
            "PageHeader" => at.location = "page_header",
            "PageFooter" => at.location = "page_footer",
            "Body" => at.location = "body",
            _ => {}
        }
        let is_item = node
            .parent_element()
            .is_some_and(|p| matches!(p.tag_name().name(), "ReportItems" | "CellContents"));
        if is_item {
            let index = out.len();
            let region = DATA_REGIONS.contains(&tag);
            let dataset = text(node, "DataSetName")
                .or_else(|| at.region.and_then(|r| out.get(r)).and_then(|r| r.dataset.clone()));
            let image = (tag == "Image").then_some(node);
            out.push(Item {
                kind: kind(tag),
                name: name(node),
                location: at.location,
                container: at.item.and_then(|i| out.get(i)).map(|i| i.name.clone()),
                dataset,
                fields: Vec::new(),
                report_name: (tag == "Subreport").then(|| text(node, "ReportName")).flatten(),
                image_source: image.and_then(|n| text(n, "Source")),
                image_value: image.and_then(|n| text(n, "Value")),
            });
            fields.push(BTreeSet::new());
            at.item = Some(index);
            if region {
                at.region = Some(index);
            }
        }
        let kids: Vec<_> = node.children().collect();
        stack.extend(kids.into_iter().rev().map(|c| (c, at)));
    }
    for (item, set) in out.iter_mut().zip(fields) {
        item.fields = set.into_iter().collect();
    }
    out
}

/// Adds the fields `text` names (`Fields!Name`) to the innermost item and data region.
fn add_fields(text: &str, at: At, fields: &mut [BTreeSet<String>]) {
    let mut rest = text;
    while let Some(i) = rest.find("Fields!") {
        rest = rest.get(i + "Fields!".len()..).unwrap_or("");
        let end = rest
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        let field = rest.get(..end).unwrap_or("");
        if !field.is_empty() {
            for target in [at.item, at.region].into_iter().flatten() {
                if let Some(set) = fields.get_mut(target) {
                    set.insert(field.to_string());
                }
            }
        }
        rest = rest.get(end..).unwrap_or("");
    }
}

#[cfg(test)]
mod tests;
