//! The cubes of an Analysis Services database ([MS-SSAS] schema rowsets `MDSCHEMA_CUBES`,
//! `MDSCHEMA_DIMENSIONS`, `MDSCHEMA_LEVELS`, `MDSCHEMA_MEASURES`) and the MDX query of a cube's
//! view: the view's attribute columns are levels cross-joined on axis 1 (`NON EMPTY`), its measure
//! columns the measures on axis 0, an equality filter on an attribute column narrows that level's
//! set by member caption; the multidimensional data set that answers it ([`crate::answer::DataSet`])
//! becomes the view's rows, the filter applied again exactly and the limit taken after it.
//!
//! Every name written into the query comes from the server's rowsets, checked to be a bracketed
//! MDX name ([`is_unique_name`]); captions are MDX strings with `"` doubled. See
//! docs/formats/xmla.md, *Cubes*.
//!
//! Role: write query

use bicraft_data::connect::{
    ConnectError, ConnectErrorKind, CubeColumn, CubeDimension, CubeFields, CubeHierarchy, CubeMeasure,
    CubeQuery, Literal, Pred, RemoteColumn, RemoteRows, RemoteType, RemoteValue,
};

use crate::answer::{self, Cell, DataSet, PRODUCT};

/// Most captions one level's folded filter lists.
const MAX_FOLDED: usize = 1000;

fn source_error(message: impl Into<String>) -> ConnectError {
    ConnectError::new(
        ConnectErrorKind::DataSource,
        format!("{PRODUCT}: {}", message.into()),
    )
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(
        ConnectErrorKind::Unsupported,
        format!("{PRODUCT}: {}", message.into()),
    )
}

fn protocol(message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::protocol(PRODUCT, message)
}

/// At most 80 characters of a name, for a message.
fn clip(s: &str) -> String {
    let mut out: String = s.chars().take(80).collect();
    if s.chars().nth(80).is_some() {
        out.push('…');
    }
    out
}

/// A cube or a perspective of a database (`MDSCHEMA_CUBES`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CubeEntry {
    pub name: String,
    /// The cube a perspective shows (`BASE_CUBE_NAME`); `None` for a cube.
    pub base: Option<String>,
}

/// A level of a cube's dimension (`MDSCHEMA_LEVELS`, the `All` levels left out).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Level {
    pub dimension: String,
    pub hierarchy: String,
    pub unique_name: String,
    /// `LEVEL_CAPTION` when the rowset has it, else the last part of the unique name.
    pub caption: String,
}

/// A measure of a cube (`MDSCHEMA_MEASURES`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Measure {
    pub name: String,
    pub unique_name: String,
    /// Its column's type (by `DATA_TYPE` when measure columns are typed, else a number).
    pub ty: RemoteType,
    /// `MEASURE_CAPTION` when the rowset has it, else its name.
    pub caption: String,
    /// `MEASURE_DISPLAY_FOLDER` when the rowset has it (empty: none).
    pub folder: String,
}

/// What a cube (or a perspective) holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Meta {
    /// The unique names of its dimensions, the measure dimension left out.
    pub dimensions: Vec<String>,
    pub levels: Vec<Level>,
    pub measures: Vec<Measure>,
}

/// Whether `s` is an MDX name of bracketed parts joined by `.` (`[Customer].[City]`), each part
/// with `]` doubled inside: such a name can be written into a query as it is.
pub fn is_unique_name(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    if s.is_empty() || s.len() > 4096 {
        return false;
    }
    loop {
        if b.get(i) != Some(&b'[') {
            return false;
        }
        i += 1;
        loop {
            match b.get(i) {
                None => return false,
                Some(b']') if b.get(i + 1) == Some(&b']') => i += 2,
                Some(b']') => break,
                Some(c) if c.is_ascii_control() => return false,
                Some(_) => i += 1,
            }
        }
        i += 1;
        match b.get(i) {
            None => return true,
            Some(b'.') => i += 1,
            Some(_) => return false,
        }
    }
}

/// `name` as one bracketed MDX name part (`]` doubled).
pub fn bracket(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

/// `text` as an MDX string (`"` doubled).
fn string(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

/// The text cell of `rows`' column `name` in `row` (empty when missing or null).
fn cell<'a>(rows: &RemoteRows, row: &'a [RemoteValue], name: &str) -> Option<&'a RemoteValue> {
    let i = rows.columns.iter().position(|c| c.name == name)?;
    row.get(i)
}

fn text<'a>(rows: &RemoteRows, row: &'a [RemoteValue], name: &str) -> &'a str {
    match cell(rows, row, name) {
        Some(RemoteValue::Text(t)) => t,
        _ => "",
    }
}

/// A whole number of a cell (an untyped column's text too).
fn int(rows: &RemoteRows, row: &[RemoteValue], name: &str) -> Option<i64> {
    match cell(rows, row, name)? {
        RemoteValue::Int(i) => Some(*i),
        RemoteValue::Text(t) => t.trim().parse().ok(),
        RemoteValue::Double(x) if x.fract() == 0.0 && x.abs() < 9.0e15 => Some(*x as i64),
        RemoteValue::Decimal(t) => t.trim().parse().ok(),
        _ => None,
    }
}

fn needs(rows: &RemoteRows, what: &str, columns: &[&str]) -> Result<(), ConnectError> {
    for c in columns {
        if !rows.columns.iter().any(|x| x.name == *c) {
            return Err(protocol(format!("the {what} rowset has no {c} column")));
        }
    }
    Ok(())
}

/// The cubes and perspectives of an `MDSCHEMA_CUBES` rowset (dimension cubes left out).
pub fn cubes(rows: &RemoteRows) -> Result<Vec<CubeEntry>, ConnectError> {
    needs(rows, "cube", &["CUBE_NAME"])?;
    let mut out = Vec::new();
    for r in &rows.rows {
        let name = text(rows, r, "CUBE_NAME");
        let kind = text(rows, r, "CUBE_TYPE");
        if name.is_empty() || !(kind.is_empty() || kind.eq_ignore_ascii_case("CUBE")) {
            continue;
        }
        let base = text(rows, r, "BASE_CUBE_NAME");
        out.push(CubeEntry {
            name: name.to_string(),
            base: (!base.is_empty() && base != name).then(|| base.to_string()),
        });
    }
    Ok(out)
}

/// The M type of a measure of OLE DB type `code` (`DATA_TYPE`).
pub fn measure_type(code: Option<i64>) -> RemoteType {
    match code {
        Some(16) => RemoteType::Int8,
        Some(2 | 17) => RemoteType::Int16,
        Some(3 | 18) => RemoteType::Int32,
        Some(19 | 20) => RemoteType::Int64,
        Some(4) => RemoteType::Single,
        Some(6 | 14 | 21 | 131) => RemoteType::Decimal,
        Some(11) => RemoteType::Logical,
        Some(7) => RemoteType::DateTime,
        Some(130) => RemoteType::Text,
        _ => RemoteType::Double,
    }
}

/// A cube's dimensions, levels and measures from its `MDSCHEMA_DIMENSIONS`, `MDSCHEMA_LEVELS`
/// and `MDSCHEMA_MEASURES` rowsets; `typed`: measure columns by their `DATA_TYPE`.
pub fn meta(
    dimensions: &RemoteRows,
    levels: &RemoteRows,
    measures: &RemoteRows,
    typed: bool,
) -> Result<Meta, ConnectError> {
    needs(dimensions, "dimension", &["DIMENSION_UNIQUE_NAME"])?;
    needs(
        levels,
        "level",
        &[
            "DIMENSION_UNIQUE_NAME",
            "HIERARCHY_UNIQUE_NAME",
            "LEVEL_UNIQUE_NAME",
        ],
    )?;
    needs(measures, "measure", &["MEASURE_UNIQUE_NAME"])?;
    let mut m = Meta::default();
    for r in &dimensions.rows {
        let name = text(dimensions, r, "DIMENSION_UNIQUE_NAME");
        // the measure dimension (MD_DIMTYPE_MEASURE)
        if name.is_empty() || int(dimensions, r, "DIMENSION_TYPE") == Some(2) {
            continue;
        }
        m.dimensions.push(name.to_string());
    }
    for r in &levels.rows {
        // the All level (MDLEVEL_TYPE_ALL)
        if int(levels, r, "LEVEL_TYPE") == Some(1) {
            continue;
        }
        let dimension = text(levels, r, "DIMENSION_UNIQUE_NAME");
        if !m.dimensions.iter().any(|d| d == dimension) {
            continue;
        }
        let unique_name = text(levels, r, "LEVEL_UNIQUE_NAME");
        m.levels.push(Level {
            dimension: dimension.to_string(),
            hierarchy: text(levels, r, "HIERARCHY_UNIQUE_NAME").to_string(),
            unique_name: unique_name.to_string(),
            caption: caption_or(text(levels, r, "LEVEL_CAPTION"), unique_name),
        });
    }
    for r in &measures.rows {
        let unique_name = text(measures, r, "MEASURE_UNIQUE_NAME");
        if unique_name.is_empty() {
            continue;
        }
        let name = text(measures, r, "MEASURE_NAME");
        let caption = match text(measures, r, "MEASURE_CAPTION") {
            "" if name.is_empty() => last_part(unique_name),
            "" => name.to_string(),
            c => c.to_string(),
        };
        m.measures.push(Measure {
            caption,
            folder: text(measures, r, "MEASURE_DISPLAY_FOLDER").to_string(),
            name: name.to_string(),
            unique_name: unique_name.to_string(),
            ty: if typed {
                measure_type(int(measures, r, "DATA_TYPE"))
            } else {
                RemoteType::Double
            },
        });
    }
    Ok(m)
}

/// The last bracketed part of a unique name, its `]]` undoubled (`[Customer].[City]` gives
/// `City`); the name itself when it is not bracketed.
pub fn last_part(unique_name: &str) -> String {
    let whole = unique_name.trim();
    let mut chars = whole.chars().peekable();
    loop {
        if chars.next() != Some('[') {
            return whole.to_string();
        }
        let mut part = String::new();
        loop {
            match chars.next() {
                None => return whole.to_string(),
                Some(']') if chars.peek() == Some(&']') => {
                    chars.next();
                    part.push(']');
                }
                Some(']') => break,
                Some(c) => part.push(c),
            }
        }
        match chars.next() {
            None => return part,
            Some('.') => {}
            Some(_) => return whole.to_string(),
        }
    }
}

/// `caption` when not empty, else the last part of `unique_name`.
fn caption_or(caption: &str, unique_name: &str) -> String {
    if caption.trim().is_empty() {
        last_part(unique_name)
    } else {
        caption.to_string()
    }
}

/// Most levels or measures a cube's fields list.
pub const MAX_FIELDS: usize = 10_000;

/// What the cube `m` holds for a Navigator: its dimensions in the rowset's order, each with its
/// hierarchies in the order their first level comes and their levels (the `All` levels left out),
/// and its measures with their display folders. A dimension and a hierarchy are captioned by the
/// last part of their unique name (`MDSCHEMA_HIERARCHIES` is not read). More than [`MAX_FIELDS`]
/// levels or measures is a limit error.
pub fn fields(m: &Meta) -> Result<CubeFields, ConnectError> {
    if m.levels.len() > MAX_FIELDS || m.measures.len() > MAX_FIELDS || m.dimensions.len() > MAX_FIELDS {
        return Err(ConnectError::new(
            ConnectErrorKind::Limit,
            format!("{PRODUCT}: the cube has more than {MAX_FIELDS} levels or measures"),
        ));
    }
    use std::collections::{HashMap, HashSet};
    let mut out = CubeFields::default();
    // each dimension's index, and each hierarchy's (dimension, hierarchy) indexes
    let mut dims: HashMap<&str, usize> = HashMap::new();
    for d in &m.dimensions {
        if !dims.contains_key(d.as_str()) {
            dims.insert(d, out.dimensions.len());
            out.dimensions.push(CubeDimension {
                name: d.clone(),
                caption: last_part(d),
                hierarchies: Vec::new(),
            });
        }
    }
    let mut hierarchies: HashMap<(&str, &str), usize> = HashMap::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for l in &m.levels {
        let Some(dim) = dims
            .get(l.dimension.as_str())
            .and_then(|i| out.dimensions.get_mut(*i))
        else {
            continue;
        };
        if !seen.insert(&l.unique_name) {
            continue;
        }
        let at = *hierarchies
            .entry((&l.dimension, &l.hierarchy))
            .or_insert_with(|| {
                dim.hierarchies.push(CubeHierarchy {
                    name: l.hierarchy.clone(),
                    caption: last_part(&l.hierarchy),
                    levels: Vec::new(),
                });
                dim.hierarchies.len() - 1
            });
        if let Some(h) = dim.hierarchies.get_mut(at) {
            h.levels.push((l.unique_name.clone(), l.caption.clone()));
        }
    }
    let mut measures: HashSet<&str> = HashSet::new();
    for x in &m.measures {
        if measures.insert(&x.unique_name) {
            out.measures.push(CubeMeasure {
                name: x.unique_name.clone(),
                caption: x.caption.clone(),
                folder: x.folder.clone(),
            });
        }
    }
    Ok(out)
}

/// The cube's columns as the evaluator sees them: one text column per dimension (named by its
/// unique name, the name a view's attribute column refers to, compared exactly), then one per
/// measure (by its unique name, typed).
pub fn columns(m: &Meta) -> Vec<RemoteColumn> {
    m.dimensions
        .iter()
        .map(|d| RemoteColumn {
            name: d.clone(),
            ty: RemoteType::Text,
            comparable: true,
            padded_text: false,
            binary_collation: None,
        })
        .chain(m.measures.iter().map(|x| RemoteColumn {
            name: x.unique_name.clone(),
            ty: x.ty,
            comparable: false,
            padded_text: false,
            binary_collation: None,
        }))
        .collect()
}

/// Where a view's column reads its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    /// The caption of the member of axis 1's tuple at this position.
    Level(usize),
    /// The cell of axis 0's tuple at this position.
    Measure(usize),
}

/// The query of a view and how its answer becomes the view's rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub mdx: String,
    slots: Vec<Slot>,
    columns: Vec<RemoteColumn>,
    /// Measures on axis 0 (none: the default measure, whose cells are not read).
    measures: usize,
    has_rows_axis: bool,
}

/// The captions an attribute column's filter keeps, when the filter says so exactly with `=` or
/// `List.Contains` on text (an `and` of such filters intersected).
fn kept(filter: &[Pred], column: &str) -> Option<Vec<String>> {
    fn walk(p: &Pred, column: &str, out: &mut Option<Vec<String>>) {
        let found: Option<Vec<String>> = match p {
            Pred::And(v) => {
                for q in v {
                    walk(q, column, out);
                }
                None
            }
            Pred::Compare {
                column: c,
                op: bicraft_data::connect::CmpOp::Eq,
                value: Literal::Text(t),
            } if c == column => Some(vec![t.clone()]),
            Pred::In { column: c, values } if c == column => values
                .iter()
                .map(|v| match v {
                    Literal::Text(t) => Some(t.clone()),
                    _ => None,
                })
                .collect(),
            _ => None,
        };
        if let Some(f) = found {
            *out = Some(match out.take() {
                Some(before) => before.into_iter().filter(|t| f.contains(t)).collect(),
                None => f,
            });
        }
    }
    let mut out = None;
    for p in filter {
        walk(p, column, &mut out);
    }
    out
}

/// The MDX query of the view `q` of the cube (or perspective) `view`, whose contents are `m`.
pub fn plan(view: &str, m: &Meta, q: &CubeQuery) -> Result<Plan, ConnectError> {
    let mut levels: Vec<&Level> = Vec::new();
    let mut measures: Vec<&Measure> = Vec::new();
    let mut slots = Vec::new();
    let mut columns = Vec::new();
    for c in &q.columns {
        match c {
            CubeColumn::Dimension {
                dimension,
                attribute,
                name,
            } => {
                if !m.dimensions.iter().any(|d| d == dimension) {
                    return Err(source_error(format!(
                        "the cube `{}` has no dimension `{}` (a dimension is named by its unique name, \
                         such as [Customer])",
                        clip(view),
                        clip(dimension)
                    )));
                }
                let Some(level) = m
                    .levels
                    .iter()
                    .find(|l| l.unique_name == *attribute && l.dimension == *dimension)
                else {
                    return Err(source_error(format!(
                        "`{}` is not a level of the dimension `{}` (an attribute is named by its level's unique \
                         name, such as [Customer].[City].[City])",
                        clip(attribute),
                        clip(dimension)
                    )));
                };
                let at = match levels.iter().position(|l| l.unique_name == level.unique_name) {
                    Some(i) => i,
                    None => {
                        if levels.iter().any(|l| l.hierarchy == level.hierarchy) {
                            return Err(unsupported(format!(
                                "two levels of the hierarchy `{}` in one view are not supported by bicraft \
                                 (MDX cannot cross-join a hierarchy with itself)",
                                clip(&level.hierarchy)
                            )));
                        }
                        levels.push(level);
                        levels.len() - 1
                    }
                };
                slots.push(Slot::Level(at));
                columns.push(RemoteColumn {
                    name: name.clone(),
                    ty: RemoteType::Text,
                    comparable: true,
                    padded_text: false,
                    binary_collation: None,
                });
            }
            CubeColumn::Measure { measure, name } => {
                let Some(x) = m
                    .measures
                    .iter()
                    .find(|x| x.unique_name == *measure)
                    .or_else(|| m.measures.iter().find(|x| x.name == *measure))
                else {
                    return Err(source_error(format!(
                        "the cube `{}` has no measure `{}`",
                        clip(view),
                        clip(measure)
                    )));
                };
                let at = match measures.iter().position(|y| y.unique_name == x.unique_name) {
                    Some(i) => i,
                    None => {
                        measures.push(x);
                        measures.len() - 1
                    }
                };
                slots.push(Slot::Measure(at));
                columns.push(RemoteColumn {
                    name: name.clone(),
                    ty: x.ty,
                    comparable: false,
                    padded_text: false,
                    binary_collation: None,
                });
            }
        }
    }
    let names = levels
        .iter()
        .map(|l| l.unique_name.as_str())
        .chain(levels.iter().map(|l| l.hierarchy.as_str()))
        .chain(measures.iter().map(|x| x.unique_name.as_str()));
    for n in names {
        if !is_unique_name(n) {
            return Err(protocol(format!(
                "the cube's rowsets name `{}`, which is not an MDX name",
                clip(n)
            )));
        }
    }
    let axis0 = if measures.is_empty() {
        "[Measures].DefaultMember".to_string()
    } else {
        measures
            .iter()
            .map(|x| x.unique_name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut mdx = format!("SELECT {{{axis0}}} ON 0");
    if !levels.is_empty() {
        let sets: Vec<String> = levels
            .iter()
            .enumerate()
            .map(|(i, l)| {
                // the captions the filters on the level's columns keep
                let mut keep: Option<Vec<String>> = None;
                for (s, c) in slots.iter().zip(&q.columns) {
                    if *s == Slot::Level(i)
                        && let Some(k) = kept(&q.filter, c.name())
                    {
                        keep = Some(match keep.take() {
                            Some(before) => before.into_iter().filter(|t| k.contains(t)).collect(),
                            None => k,
                        });
                    }
                }
                match keep.filter(|k| k.len() <= MAX_FOLDED) {
                    Some(k) if !k.is_empty() => {
                        let tests: Vec<String> = k
                            .iter()
                            .map(|t| {
                                format!(
                                    "{}.CurrentMember.Properties(\"MEMBER_CAPTION\") = {}",
                                    l.hierarchy,
                                    string(t)
                                )
                            })
                            .collect();
                        format!("{{FILTER({}.MEMBERS, {})}}", l.unique_name, tests.join(" OR "))
                    }
                    // no caption kept: the empty set
                    Some(_) => "{}".to_string(),
                    None => format!("{{{}.MEMBERS}}", l.unique_name),
                }
            })
            .collect();
        mdx.push_str(&format!(", NON EMPTY {} ON 1", sets.join(" * ")));
    }
    mdx.push_str(&format!(" FROM {}", bracket(view)));
    Ok(Plan {
        mdx,
        slots,
        columns,
        measures: measures.len(),
        has_rows_axis: !levels.is_empty(),
    })
}

/// The view's rows from the query's answer: the filter applied exactly, at most `limit` rows
/// kept, more than `max_rows` a limit error.
pub fn rows(
    plan: &Plan,
    set: &DataSet,
    filter: &[Pred],
    limit: Option<u64>,
    max_rows: usize,
) -> Result<RemoteRows, ConnectError> {
    let width = set.columns.len();
    if (plan.measures > 0 && width != plan.measures) || (plan.measures == 0 && width > 1) {
        return Err(protocol(format!(
            "the answer has {width} columns for {} measures",
            plan.measures
        )));
    }
    let single = [Vec::new()];
    let tuples: &[Vec<answer::Member>] = match (&set.rows, plan.has_rows_axis) {
        (Some(r), true) => r,
        (None, false) => &single,
        _ => return Err(protocol("the answer's axes are not the query's")),
    };
    let names: Vec<&str> = plan.columns.iter().map(|c| c.name.as_str()).collect();
    let mut out: Vec<Vec<RemoteValue>> = Vec::new();
    for (i, tuple) in tuples.iter().enumerate() {
        let mut row = Vec::with_capacity(plan.slots.len());
        for (slot, col) in plan.slots.iter().zip(&plan.columns) {
            row.push(match slot {
                Slot::Level(at) => match tuple.get(*at) {
                    Some(member) => RemoteValue::Text(member.caption.clone()),
                    None => return Err(protocol("a row of the answer lacks a member")),
                },
                Slot::Measure(at) => {
                    let ordinal = u64::try_from(i)
                        .ok()
                        .zip(u64::try_from(width).ok())
                        .and_then(|(r, w)| r.checked_mul(w))
                        .and_then(|o| o.checked_add(u64::try_from(*at).ok()?))
                        .ok_or_else(|| protocol("a cell ordinal overflows"))?;
                    match set.cells.get(&ordinal) {
                        None => RemoteValue::Null,
                        Some(Cell::Error(e)) => return Err(source_error(e.clone())),
                        Some(Cell::Value { text, xsi }) => answer::value(text, col.ty, xsi.as_deref())
                            .map_err(|e| protocol(format!("column `{}`: {e}", clip(&col.name))))?,
                    }
                }
            });
        }
        let get = |name: &str| {
            names
                .iter()
                .position(|n| *n == name)
                .and_then(|i| row.get(i).cloned())
        };
        let mut keep = true;
        for p in filter {
            keep &= p
                .holds(&get)
                .ok_or_else(|| unsupported("a filter of the view this connector cannot apply"))?;
        }
        if !keep {
            continue;
        }
        if limit.is_some_and(|l| out.len() as u64 >= l) {
            break;
        }
        if out.len() >= max_rows {
            return Err(ConnectError::new(
                ConnectErrorKind::Limit,
                format!("{PRODUCT}: the view has more than {max_rows} rows"),
            ));
        }
        out.push(row);
    }
    Ok(RemoteRows {
        columns: plan.columns.clone(),
        rows: out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mdx_names_are_checked() {
        for ok in ["[a]", "[Customer].[City].[City]", "[a]]b]", "[Measures].[x.y]"] {
            assert!(is_unique_name(ok), "{ok}");
        }
        for bad in [
            "",
            "a",
            "[a",
            "[a]b",
            "[a].",
            "[a]] FROM x",
            "[a] ON 0",
            "[a\n]",
            "[a].[b]]",
        ] {
            assert!(!is_unique_name(bad), "{bad}");
        }
        assert_eq!(bracket("a]b"), "[a]]b]");
        assert_eq!(last_part("[Customer].[City].[City]"), "City");
        assert_eq!(last_part("[a].[b]]c]"), "b]c");
        assert_eq!(string("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(last_part("Amount"), "Amount");
    }

    /// A rowset of text columns `names` and rows of their cells.
    fn rowset(names: &[&str], rows: Vec<Vec<&str>>) -> RemoteRows {
        RemoteRows {
            columns: names
                .iter()
                .map(|n| RemoteColumn {
                    name: n.to_string(),
                    ty: RemoteType::Text,
                    comparable: true,
                    padded_text: false,
                    binary_collation: None,
                })
                .collect(),
            rows: rows
                .into_iter()
                .map(|r| r.into_iter().map(|c| RemoteValue::Text(c.into())).collect())
                .collect(),
        }
    }

    const LEVEL_COLUMNS: [&str; 5] = [
        "DIMENSION_UNIQUE_NAME",
        "HIERARCHY_UNIQUE_NAME",
        "LEVEL_UNIQUE_NAME",
        "LEVEL_TYPE",
        "LEVEL_CAPTION",
    ];

    /// The fields follow the rowsets: hierarchies grouped under their dimension, the All level
    /// and the measure dimension left out, captions read when given; a rowset without a column
    /// they need, or more fields than the cap, is an error.
    #[test]
    fn fields_follow_the_schema_rowsets() {
        let dims = rowset(
            &["DIMENSION_UNIQUE_NAME", "DIMENSION_TYPE"],
            vec![vec!["[Measures]", "2"], vec!["[Customer]", "3"]],
        );
        let levels = rowset(
            &LEVEL_COLUMNS,
            vec![
                vec![
                    "[Customer]",
                    "[Customer].[Geo]",
                    "[Customer].[Geo].[(All)]",
                    "1",
                    "All",
                ],
                vec![
                    "[Customer]",
                    "[Customer].[Geo]",
                    "[Customer].[Geo].[Country]",
                    "0",
                    "Pays",
                ],
                vec![
                    "[Customer]",
                    "[Customer].[City]",
                    "[Customer].[City].[City]",
                    "0",
                    "",
                ],
                vec![
                    "[Customer]",
                    "[Customer].[Geo]",
                    "[Customer].[Geo].[City]",
                    "0",
                    "Ville",
                ],
            ],
        );
        let measures = rowset(
            &["MEASURE_NAME", "MEASURE_UNIQUE_NAME", "MEASURE_DISPLAY_FOLDER"],
            vec![vec!["Units", "[Measures].[Units]", "Volume"]],
        );
        let f = fields(&meta(&dims, &levels, &measures, false).unwrap()).unwrap();
        let shape: Vec<(String, Vec<String>)> = f
            .dimensions
            .iter()
            .flat_map(|d| &d.hierarchies)
            .map(|h| {
                (
                    h.caption.clone(),
                    h.levels.iter().map(|(_, c)| c.clone()).collect(),
                )
            })
            .collect();
        assert_eq!(
            shape,
            [
                ("Geo".to_string(), vec!["Pays".to_string(), "Ville".to_string()]),
                ("City".to_string(), vec!["City".to_string()]),
            ]
        );
        assert_eq!(f.dimensions.len(), 1);
        assert_eq!(
            f.measures
                .iter()
                .map(|m| (m.caption.as_str(), m.folder.as_str()))
                .collect::<Vec<_>>(),
            [("Units", "Volume")]
        );
        // a rowset without a column the fields need
        let bare = rowset(&["LEVEL_UNIQUE_NAME"], vec![vec!["[a].[b].[c]"]]);
        assert!(meta(&dims, &bare, &measures, false).is_err());
        // more levels than the cap
        let many: Vec<Vec<&str>> = (0..=MAX_FIELDS)
            .map(|_| {
                vec![
                    "[Customer]",
                    "[Customer].[City]",
                    "[Customer].[City].[City]",
                    "0",
                    "City",
                ]
            })
            .collect();
        let m = meta(&dims, &rowset(&LEVEL_COLUMNS, many), &measures, false).unwrap();
        let e = fields(&m).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Limit, "{e:?}");
    }
}
