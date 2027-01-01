//! What an edit of a model makes stale among the values it computes: the calculated tables and
//! calculated columns whose stored values came from something the edit changed, so that a save
//! computes them again as a refresh of the whole model would (`crate::pbix_struct`), a refresh of
//! some tables reaches the others (`crate::refresh_pbix`), and the rows shown before the save are
//! those it writes (`crate::preview`).
//!
//! An object reads the columns and tables its expression names, those of the measures, user-defined
//! functions and calculation items it goes through, and, where filters pass between two tables it
//! reads, the columns of the relationships on the way. It is computed again when one of them has new
//! rows, new values or another definition, and so is what reads it in turn; the rest keeps its
//! stored values.
//!
//! Role: find table column (import-mode)

use std::collections::{HashMap, HashSet};

use bicraft_dax::deps::{ObjectRef, References, calculated_table_expression};
use bicraft_dax::{TokenKind, tokenize, udf};
use bicraft_model::{Column, Relationship, SemanticModel, Table};
use bicraft_pbix::structural::Changes;
use serde_json::Value;

/// The computed objects of a model to compute again, by the names of the edited model.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Affected {
    /// Calculated tables that keep their definition, in model order.
    pub tables: Vec<String>,
    /// (table, calculated column) of tables that keep their rows and columns that keep their
    /// definition, but for the new names of what they read, in model order.
    pub columns: Vec<(String, String)>,
}

/// Most measures, functions and calculation items an expression is followed through.
const MAX_THROUGH: usize = 10_000;

/// Functions whose result shows the blank row a table gets for the rows of another that match none
/// of its own.
const BLANK_ROW: &[&str] = &[
    "VALUES",
    "ALL",
    "ALLSELECTED",
    "ALLEXCEPT",
    "ALLCROSSFILTERED",
    "REMOVEFILTERS",
    "FILTERS",
    "DISTINCTCOUNT",
    "APPROXIMATEDISTINCTCOUNT",
    "HASONEVALUE",
    "HASONEFILTER",
    "SELECTEDVALUE",
    "SUMMARIZECOLUMNS",
    "ADDMISSINGITEMS",
];
/// Functions that take filters off, after which those of the related tables are left.
const FILTERS_OFF: &[&str] = &[
    "ALL",
    "ALLSELECTED",
    "ALLEXCEPT",
    "ALLCROSSFILTERED",
    "ALLNOBLANKROW",
    "REMOVEFILTERS",
];

fn low(s: &str) -> String {
    s.to_lowercase()
}

fn has(list: &[&str], name: &str) -> bool {
    list.iter().any(|f| f.eq_ignore_ascii_case(name))
}

/// (table, column), lower-cased.
type ColumnKey = (String, String);

/// What an expression reads, lower-cased.
#[derive(Debug, Default)]
struct Reads {
    /// Tables named as a whole.
    tables: HashSet<String>,
    columns: HashSet<ColumnKey>,
    /// Tables whose rows it filters by, all their columns at once: a row's calculated columns follow
    /// from its others, so new values of theirs tell no two rows apart.
    rows: HashSet<String>,
    /// Something it goes through has another definition.
    redefined: bool,
    /// The relationships its filters go through, and those whose rows without a match it shows.
    links: Vec<usize>,
    /// The expressions of the measures, functions and calculation items it goes through.
    through: Vec<String>,
}

/// A calculated table (`column` empty) or a calculated column.
struct Object<'m> {
    table: &'m Table,
    column: Option<&'m Column>,
    reads: Reads,
}

/// The names an edit changed, lower-cased.
#[derive(Default)]
struct Names {
    /// Stored table name → new name.
    tables: HashMap<String, String>,
    /// Stored table → its stored columns → their names now.
    columns: HashMap<String, HashMap<String, String>>,
    /// Stored measure name → its name now. A measure is known by its lineage tag.
    measures: HashMap<String, String>,
    /// The new names of tables, and of columns and measures.
    taken: (HashSet<String>, HashSet<String>),
    /// Whether anything but a table was renamed.
    members: bool,
    /// Whether a user-defined function gives the name of what it is given.
    told: bool,
}

impl Names {
    fn of(base: &SemanticModel, now: &SemanticModel, ch: &Changes) -> Names {
        let functions = now.extra.get("functions").map(Value::to_string);
        let mut n = Names {
            told: functions.is_some_and(|f| f.to_ascii_lowercase().contains("nameof")),
            ..Names::default()
        };
        for (old, new) in &ch.renamed_tables {
            n.tables.insert(low(old), low(new));
            n.taken.0.insert(low(new));
        }
        let mut tagged: HashMap<&str, &str> = HashMap::new();
        for m in now.tables.iter().flat_map(|t| &t.measures) {
            if let Some(tag) = &m.lineage_tag {
                tagged.insert(tag, &m.name);
            }
        }
        for m in base.tables.iter().flat_map(|t| &t.measures) {
            let new = m.lineage_tag.as_ref().and_then(|tag| tagged.get(tag.as_str()));
            let (old, new) = (low(&m.name), low(new.unwrap_or(&m.name.as_str())));
            if old != new {
                n.members = true;
                n.taken.1.insert(new.clone());
            }
            n.measures.insert(old, new);
        }
        let stored: HashMap<&str, &str> = ch.renamed_tables.iter().map(|(o, n)| (&**n, &**o)).collect();
        let mut renamed: HashMap<ColumnKey, String> = HashMap::new();
        for (t, old, new) in &ch.renamed_columns {
            let table = stored.get(t.as_str()).copied().unwrap_or(t);
            renamed.insert((low(table), low(old)), low(new));
            n.taken.1.insert(low(new));
            n.members = true;
        }
        if n.members {
            for t in &base.tables {
                let table = low(&t.name);
                let columns = t.columns.iter().map(|c| {
                    let old = low(&c.name);
                    let new = renamed.get(&(table.clone(), old.clone())).cloned();
                    (old.clone(), new.unwrap_or(old))
                });
                let columns = columns.collect();
                n.columns.insert(table, columns);
            }
        }
        n
    }

    /// The name now of what `[name]` stands for in a stored expression: a column of the table
    /// named before it, or without one a column of `home` or a measure. `None`: another name, or one
    /// that columns now called otherwise share.
    fn member(&self, table: Option<&str>, home: Option<&str>, name: &str) -> Option<&str> {
        let of = |t: &str| self.columns.get(&low(t))?.get(name);
        let found = match table {
            Some(t) => of(t),
            None => home.and_then(of),
        };
        let found = found.or_else(|| self.measures.get(name)).map(String::as_str);
        found.or_else(|| {
            let mut all = self.columns.values().filter_map(|t| t.get(name));
            let first = all.next()?;
            all.all(|x| x == first).then_some(first.as_str())
        })
    }

    /// Whether `now` is `then` with the renamed objects under their new names, and gives the same values: one
    /// that gives their names, as a field parameter does, does not. `home`: the stored table whose rows it is on.
    fn same_text(&self, then: &str, now: &str, home: Option<&str>) -> bool {
        if self.tables.is_empty() && !self.members {
            return then == now;
        }
        let (a, b) = (tokenize(then), tokenize(now));
        let names = |t: &bicraft_dax::Token| matches!(&t.kind, TokenKind::Ident(x) if x.eq_ignore_ascii_case("NAMEOF"));
        if then != now && (self.told || b.iter().any(names)) {
            return false;
        }
        let table = |x: &str, y: &str| {
            let (x, y) = (low(x), low(y));
            match self.tables.get(&x) {
                Some(new) => *new == y,
                None => x == y && !self.taken.0.contains(&y),
            }
        };
        let column = |before: Option<&TokenKind>, x: &str, y: &str| {
            let (x, y) = (low(x), low(y));
            if !self.members {
                return x == y;
            }
            let of = match before {
                Some(TokenKind::Ident(t) | TokenKind::QuotedTable(t))
                    if self.columns.contains_key(&low(t)) =>
                {
                    Some(t.as_str())
                }
                _ => None,
            };
            match self.member(of, home, &x) {
                Some(new) => new == y,
                None => x == y && !self.taken.1.contains(&y),
            }
        };
        a.len() == b.len()
            && a.iter()
                .zip(&b)
                .enumerate()
                .all(|(i, (p, q))| match (&p.kind, &q.kind) {
                    (
                        TokenKind::Ident(x) | TokenKind::QuotedTable(x),
                        TokenKind::Ident(y) | TokenKind::QuotedTable(y),
                    ) => table(x, y),
                    (TokenKind::Bracket(x), TokenKind::Bracket(y)) => {
                        let before = i.checked_sub(1).and_then(|i| a.get(i));
                        column(before.map(|t| &t.kind), x, y)
                    }
                    (x, y) => x == y,
                })
    }
}

/// A relationship of the edited model, or of the stored one when it is gone or another, under the
/// new names.
struct Link {
    /// The many side.
    from: ColumnKey,
    to: ColumnKey,
    active: bool,
    /// Filters pass from the many side to the one side too.
    both: bool,
    /// The one side gets a blank row for the many side's values it does not have.
    blank_row: bool,
    changed: bool,
}

fn is_word(v: Option<&String>, word: &str) -> bool {
    v.is_some_and(|v| v.eq_ignore_ascii_case(word))
}

impl Link {
    fn of(r: &Relationship, name: &dyn Fn(&str, &str) -> ColumnKey) -> Link {
        let one_to_one = is_word(r.from_cardinality.as_ref(), "one");
        let to_many = is_word(r.to_cardinality.as_ref(), "many");
        Link {
            from: name(&r.from_table, &r.from_column),
            to: name(&r.to_table, &r.to_column),
            active: r.is_active,
            both: one_to_one
                || to_many
                || r.cross_filtering_behavior
                    .as_deref()
                    .is_some_and(|b| !b.eq_ignore_ascii_case("oneDirection")),
            blank_row: !to_many,
            changed: false,
        }
    }

    fn same(&self, o: &Link) -> bool {
        self.from == o.from
            && self.to == o.to
            && self.active == o.active
            && self.both == o.both
            && self.blank_row == o.blank_row
    }
}

/// The relationships of an edit and where filters go through them.
struct Links {
    all: Vec<Link>,
    /// By table: itself and the tables its rows are related to, on the one side of one relationship
    /// after another.
    up: HashMap<String, HashSet<String>>,
}

impl Links {
    fn of(base: Option<&SemanticModel>, now: &SemanticModel, ch: &Changes) -> Links {
        let plain = |t: &str, c: &str| (low(t), low(c));
        let mut all: Vec<Link> = now.relationships.iter().map(|r| Link::of(r, &plain)).collect();
        if let Some(base) = base {
            // by the new names of the ends
            let renamed = |t: &str, c: &str| {
                let table = ch
                    .renamed_tables
                    .iter()
                    .find(|(old, _)| old.eq_ignore_ascii_case(t))
                    .map_or(t, |(_, new)| new);
                let column = ch
                    .renamed_columns
                    .iter()
                    .find(|(x, old, _)| x.eq_ignore_ascii_case(table) && old.eq_ignore_ascii_case(c))
                    .map_or(c, |(_, _, new)| new);
                (low(table), low(column))
            };
            let before: Vec<Link> = base.relationships.iter().map(|r| Link::of(r, &renamed)).collect();
            for l in &mut all {
                l.changed = !before.iter().any(|b| b.same(l));
            }
            let gone: Vec<Link> = before
                .into_iter()
                .filter(|b| !all.iter().any(|l| l.same(b)))
                .map(|b| Link { changed: true, ..b })
                .collect();
            all.extend(gone);
        }
        let mut next: HashMap<&str, Vec<&str>> = HashMap::new();
        for l in all.iter().filter(|l| l.active) {
            next.entry(&l.from.0).or_default().push(&l.to.0);
            if l.both {
                next.entry(&l.to.0).or_default().push(&l.from.0);
            }
        }
        let mut up = HashMap::new();
        for t in &now.tables {
            let name = low(&t.name);
            let mut seen: HashSet<String> = HashSet::new();
            let mut stack = vec![name.as_str()];
            while let Some(t) = stack.pop() {
                if seen.insert(t.to_string()) {
                    stack.extend(next.get(t).into_iter().flatten());
                }
            }
            up.insert(name.clone(), seen);
        }
        Links { all, up }
    }

    fn meet(&self, a: &str, b: &str) -> bool {
        match (self.up.get(a), self.up.get(b)) {
            (Some(a), Some(b)) => !a.is_disjoint(b),
            _ => false,
        }
    }

    /// The relationships filters go through between two of the tables `named`: from a table up to
    /// the one side, then down to the many side. `any`: whatever their direction, active or not.
    fn between(&self, named: &HashSet<String>, columns: &HashSet<ColumnKey>, any: bool) -> Vec<usize> {
        let on_the_way = |from: &str, to: &str| {
            named.iter().any(|a| {
                self.up
                    .get(a)
                    .is_some_and(|up| up.contains(from) && up.contains(to))
                    && named.iter().any(|b| a != b && self.meet(to, b))
            })
        };
        self.all
            .iter()
            .enumerate()
            .filter(|(_, l)| {
                any
                    // one USERELATIONSHIP turns on
                    || (columns.contains(&l.from) && columns.contains(&l.to))
                    || (l.active
                        && (on_the_way(&l.from.0, &l.to.0) || (l.both && on_the_way(&l.to.0, &l.from.0))))
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// The relationships whose unmatched values give a blank row to one of the tables `named`, from
    /// one many side to the next.
    fn blank_rows(&self, named: &HashSet<String>) -> Vec<usize> {
        let mut seen: HashSet<&str> = named.iter().map(String::as_str).collect();
        let mut stack: Vec<&str> = seen.iter().copied().collect();
        let mut out = Vec::new();
        while let Some(t) = stack.pop() {
            for (i, l) in self.all.iter().enumerate() {
                if l.blank_row && l.to.0 == t {
                    out.push(i);
                    if seen.insert(&l.from.0) {
                        stack.push(&l.from.0);
                    }
                }
            }
        }
        out
    }
}

/// Reads the expressions of a model.
struct Reader<'m> {
    base: Option<&'m SemanticModel>,
    now: &'m SemanticModel,
    names: Names,
    references: References<'m>,
    links: Links,
    /// The expressions of the measures, by lower-cased name: the table and the text now, and whether
    /// the stored model had it so.
    measures: HashMap<String, (&'m str, &'m str, bool)>,
}

fn expression_of(item: &Value) -> Option<String> {
    item.get("expression").and_then(udf::expression_text)
}

/// The calculation items of a table: names and expressions.
fn items(t: &Table) -> Vec<(String, String)> {
    t.extra
        .get("calculationGroup")
        .and_then(|g| g.get("calculationItems"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|i| {
            let name = i.get("name").and_then(Value::as_str).unwrap_or_default();
            (low(name), expression_of(i).unwrap_or_default())
        })
        .collect()
}

impl<'m> Reader<'m> {
    fn new(base: Option<&'m SemanticModel>, now: &'m SemanticModel, ch: &Changes) -> Self {
        let names = base.map_or_else(Names::default, |b| Names::of(b, now, ch));
        let mut before: HashMap<String, &str> = HashMap::new();
        for m in base.iter().flat_map(|b| &b.tables).flat_map(|t| &t.measures) {
            let old = low(&m.name);
            before.insert(names.measures.get(&old).cloned().unwrap_or(old), &m.expression);
        }
        let mut measures = HashMap::new();
        for t in &now.tables {
            for m in &t.measures {
                let key = low(&m.name);
                let same = base.is_none()
                    || before
                        .get(&key)
                        .is_some_and(|then| names.same_text(then, &m.expression, None));
                measures.insert(key, (t.name.as_str(), m.expression.as_str(), same));
            }
        }
        Reader {
            base,
            now,
            names,
            references: References::new(now),
            links: Links::of(base, now, ch),
            measures,
        }
    }

    fn table(&self, name: &str) -> Option<&'m Table> {
        self.now.tables.iter().find(|t| t.name.eq_ignore_ascii_case(name))
    }

    /// What `text` reads: the expression of a calculated table, or of a column of `home`.
    fn reads(&self, text: &str, home: Option<&str>) -> Reads {
        let mut out = Reads::default();
        let mut functions: HashSet<String> = HashSet::new();
        let mut through: HashSet<(u8, String)> = HashSet::new();
        let mut transition = false;
        let mut stack: Vec<(String, Option<String>, bool)> =
            vec![(text.to_string(), home.map(str::to_string), home.is_some())];
        while let Some((text, at, row)) = stack.pop() {
            for w in tokenize(&text).windows(2) {
                if let [a, b] = w
                    && let (TokenKind::Ident(f), TokenKind::LParen) = (&a.kind, &b.kind)
                {
                    functions.insert(f.to_ascii_uppercase());
                }
            }
            for f in udf::called_functions(self.now, &text) {
                if through.len() < MAX_THROUGH
                    && through.insert((0, low(&f)))
                    && let Some((_, e)) = udf::model_function(self.now, &f)
                {
                    let same = self.base.is_none_or(|b| {
                        udf::model_function(b, &f)
                            .is_some_and(|(_, then)| self.names.same_text(&then, &e, None))
                    });
                    out.redefined |= !same;
                    out.through.push(e.clone());
                    let body = e.split_once("=>").map_or(e.as_str(), |(_, body)| body);
                    stack.push((body.to_string(), at.clone(), row));
                }
            }
            for r in self.references.of(&text, at.as_deref(), row) {
                let table = match r {
                    ObjectRef::Measure { name, .. } => {
                        transition = true;
                        if through.len() < MAX_THROUGH
                            && through.insert((1, low(&name)))
                            && let Some((t, e, same)) = self.measures.get(&low(&name))
                        {
                            out.redefined |= !same;
                            out.through.push((*e).to_string());
                            stack.push(((*e).to_string(), Some((*t).to_string()), false));
                        }
                        continue;
                    }
                    ObjectRef::Column { table, name } => {
                        out.columns.insert((low(&table), low(&name)));
                        table
                    }
                    ObjectRef::Table { name } => {
                        out.tables.insert(low(&name));
                        name
                    }
                    ObjectRef::RowFilter { .. } => continue,
                };
                // a calculation item picked by its name changes the measures under it
                if let Some(t) = self.table(&table)
                    && t.extra.contains_key("calculationGroup")
                    && through.insert((2, low(&table)))
                {
                    let now = items(t);
                    let then = self
                        .base
                        .and_then(|b| b.tables.iter().find(|x| x.name.eq_ignore_ascii_case(&t.name)))
                        .map(items);
                    let same = |(n, e): &(String, String)| {
                        then.as_ref().is_some_and(|l| {
                            l.iter().any(|(m, f)| m == n && self.names.same_text(f, e, None))
                        })
                    };
                    out.redefined |= self.base.is_some() && !now.iter().all(same);
                    out.through.extend(now.iter().map(|(n, e)| format!("{n}={e}")));
                    stack.extend(now.into_iter().map(|(_, e)| (e, None, false)));
                }
            }
        }
        let used = |list: &[&str]| functions.iter().any(|f| has(list, f));
        transition |= used(&["CALCULATE", "CALCULATETABLE"]);
        let mut named: HashSet<String> = out.tables.iter().cloned().collect();
        named.extend(out.columns.iter().map(|(t, _)| t.clone()));
        if let Some(home) = home {
            // the row filters every column of its table, and through them the related tables
            if transition {
                out.rows.insert(low(home));
                if used(FILTERS_OFF)
                    && let Some(up) = self.links.up.get(&low(home))
                {
                    out.rows.extend(up.iter().cloned());
                    named.extend(up.iter().cloned());
                }
            }
            named.insert(low(home));
        }
        out.links = self
            .links
            .between(&named, &out.columns, functions.contains("CROSSFILTER"));
        if used(BLANK_ROW) {
            out.links.extend(self.links.blank_rows(&named));
        }
        out
    }

    /// The calculated tables, and the calculated columns of every table.
    fn objects(&self) -> Vec<Object<'m>> {
        let mut out = Vec::new();
        for table in &self.now.tables {
            if let Some(e) = calculated_table_expression(table) {
                out.push(Object {
                    table,
                    column: None,
                    reads: self.reads(e, None),
                });
            }
            for c in &table.columns {
                if let Some(e) = &c.expression {
                    out.push(Object {
                        table,
                        column: Some(c),
                        reads: self.reads(e, Some(&table.name)),
                    });
                }
            }
        }
        out
    }
}

/// What an edit changed, lower-cased by the new names.
#[derive(Default)]
struct Changed {
    /// Tables of other rows.
    rows: HashSet<String>,
    columns: HashSet<ColumnKey>,
    /// Tables of other columns, with other values in a data column, or marked otherwise as a date
    /// table: what reads anything of them.
    shape: HashSet<String>,
    /// Tables with a column that took the name another of theirs had: a calculated table made of
    /// their rows finds its columns by name.
    exchanged: HashSet<String>,
}

impl Changed {
    fn holds(&self, column: &ColumnKey) -> bool {
        self.rows.contains(&column.0) || self.columns.contains(column)
    }

    fn whole(&self, t: &String) -> bool {
        self.rows.contains(t) || self.shape.contains(t) || self.columns.iter().any(|(x, _)| x == t)
    }

    fn touches(&self, r: &Reads, links: &Links) -> bool {
        r.redefined
            || r.columns
                .iter()
                .any(|c| self.holds(c) || self.shape.contains(&c.0))
            || r.tables.iter().any(|t| self.whole(t))
            || r.rows
                .iter()
                .any(|t| self.rows.contains(t) || self.shape.contains(t))
            || r.links
                .iter()
                .filter_map(|i| links.all.get(*i))
                .any(|l| l.changed || self.holds(&l.from) || self.holds(&l.to))
    }
}

/// How a table is marked as a date table.
fn date_mark(t: &Table) -> (Option<&str>, Option<String>) {
    let key = t
        .columns
        .iter()
        .filter(|c| !c.is_row_number())
        .find(|c| c.extra.get("isKey").and_then(Value::as_bool) == Some(true));
    (
        t.extra.get("dataCategory").and_then(Value::as_str),
        key.map(|c| low(&c.name)),
    )
}

/// Whether (table, column) of `m` is not a calculated column.
fn is_data(m: &SemanticModel, (table, column): &(String, String)) -> bool {
    m.tables
        .iter()
        .find(|t| t.name.eq_ignore_ascii_case(table))
        .and_then(|t| t.columns.iter().find(|c| c.name.eq_ignore_ascii_case(column)))
        .is_some_and(|c| c.expression.is_none())
}

/// The calculated tables of `base` whose expression in `now` is the stored one with the new names of what it
/// reads, over the same columns: (stored name, expression). Their rows are theirs still.
pub(crate) fn restated(base: &SemanticModel, now: &SemanticModel, ch: &Changes) -> Vec<(String, String)> {
    let names = Names::of(base, now, ch);
    let mut out = Vec::new();
    for t in &now.tables {
        if !ch.replaced_tables.contains(&t.name) {
            continue;
        }
        let stored = bicraft_pbix::structural::stored_table(base, now, &t.name);
        let (Some(b), Some(new)) = (stored, calculated_table_expression(t)) else {
            continue;
        };
        let ([was], [is], Some(old)) = (
            b.partitions.as_slice(),
            t.partitions.as_slice(),
            calculated_table_expression(b),
        ) else {
            continue;
        };
        let plain = |p: &bicraft_model::Partition| {
            let mut p = p.clone();
            p.expression = None;
            p.name.clear();
            p
        };
        let data = |t: &Table| {
            let own = t
                .columns
                .iter()
                .filter(|c| c.expression.is_none() && !c.is_row_number());
            own.count()
        };
        let columns = t
            .columns
            .iter()
            .filter(|c| c.expression.is_none() && !c.is_row_number());
        let same = columns.into_iter().all(|c| {
            bicraft_pbix::structural::stored_column(b, t, c).is_some_and(|o| o.data_type == c.data_type)
        });
        if old != new
            && plain(was) == plain(is)
            && data(b) == data(t)
            && same
            && names.same_text(old, new, None)
        {
            out.push((b.name.clone(), new.to_string()));
        }
    }
    out
}

/// The columns of `ch.redefined_columns` whose stored values still are theirs: written in another
/// form, or with an expression that names what it reads by its new names.
pub(crate) fn keeping_values(
    base: &SemanticModel,
    now: &SemanticModel,
    ch: &Changes,
) -> HashSet<(String, String)> {
    if ch.redefined_columns.is_empty() {
        return HashSet::new();
    }
    let names = Names::of(base, now, ch);
    let all = ch.redefined_columns.iter();
    all.filter(|c| keeps(base, now, &names, c)).cloned().collect()
}

fn keeps(
    base: &SemanticModel,
    now: &SemanticModel,
    names: &Names,
    (table, column): &(String, String),
) -> bool {
    let find = |m: &'_ SemanticModel, t: &str, c: &str| {
        m.tables
            .iter()
            .find(|x| x.name.eq_ignore_ascii_case(t))
            .and_then(|x| x.columns.iter().find(|x| x.name.eq_ignore_ascii_case(c)))
            .cloned()
    };
    let Some((ot, oc)) = bicraft_pbix::structural::stored_name(base, now, table, column) else {
        return false;
    };
    let (Some(o), Some(c)) = (find(base, &ot, &oc), find(now, table, column)) else {
        return false;
    };
    let same = match (&o.expression, &c.expression) {
        (Some(then), Some(now)) => names.same_text(then, now, Some(&ot)),
        (None, None) => o.source_column == c.source_column,
        _ => false,
    };
    same && o.data_type == c.data_type
}

/// What the edit `ch`, from the stored model `base` to `now`, makes stale.
pub(crate) fn affected(base: &SemanticModel, now: &SemanticModel, ch: &Changes) -> Affected {
    let calculated = |t: &Table| {
        calculated_table_expression(t).is_some() || t.columns.iter().any(|c| c.expression.is_some())
    };
    if !now.tables.iter().any(calculated) || same_definitions(base, now, ch) {
        return Affected::default();
    }
    if base.culture != now.culture {
        // what formats, reads or orders a text does it in the model's language
        return everything(now, ch);
    }
    let reader = Reader::new(Some(base), now, ch);
    let mut changed = Changed {
        rows: ch.tables_needing_data().map(|t| low(t)).collect(),
        columns: ch
            .added_columns
            .iter()
            .chain(
                ch.redefined_columns
                    .iter()
                    .filter(|c| !keeps(base, now, &reader.names, c)),
            )
            .map(|(t, c)| (low(t), low(c)))
            .collect(),
        shape: ch
            .removed_columns
            .iter()
            .chain(
                ch.redefined_columns
                    .iter()
                    .filter(|c| is_data(now, c) && !keeps(base, now, &reader.names, c)),
            )
            .map(|(t, _)| low(t))
            .collect(),
        exchanged: ch
            .renamed_columns
            .iter()
            .filter(|(t, old, new)| {
                let stored = bicraft_pbix::structural::stored_table(base, now, t);
                !old.eq_ignore_ascii_case(new)
                    && stored.is_some_and(|b| b.columns.iter().any(|c| c.name.eq_ignore_ascii_case(new)))
            })
            .map(|(t, _, _)| low(t))
            .collect(),
    };
    for t in &now.tables {
        let stored = ch
            .renamed_tables
            .iter()
            .find(|(_, new)| *new == t.name)
            .map_or(&t.name, |(old, _)| old);
        let then = base.tables.iter().find(|o| o.name.eq_ignore_ascii_case(stored));
        let renamed = ch.renamed_columns.iter().any(|(x, _, _)| *x == t.name);
        if then.is_some_and(|o| {
            let (a, b) = (date_mark(o), date_mark(t));
            a.0 != b.0 || a.1.is_some() != b.1.is_some() || (a.1 != b.1 && !renamed)
        }) {
            changed.shape.insert(low(&t.name));
        }
    }
    // one that only names what it reads by its new names may be stale for another reason
    let known: HashSet<ColumnKey> = ch
        .added_columns
        .iter()
        .chain(
            ch.redefined_columns
                .iter()
                .filter(|c| !keeps(base, now, &reader.names, c)),
        )
        .map(|(t, c)| (low(t), low(c)))
        .collect();
    spread(&reader, changed, &known)
}

/// Every calculated table, and every calculated column of the tables that keep their rows, but those `ch` computes
/// by itself.
fn everything(now: &SemanticModel, ch: &Changes) -> Affected {
    let mut out = Affected::default();
    for t in &now.tables {
        if ch.tables_needing_data().any(|x| x.eq_ignore_ascii_case(&t.name))
            || crate::storage_mode::is_direct_query(now, t)
        {
            continue;
        }
        if calculated_table_expression(t).is_some() {
            out.tables.push(t.name.clone());
            continue;
        }
        let given = |c: &Column| {
            let mut all = ch.added_columns.iter().chain(&ch.redefined_columns);
            all.any(|(x, y)| x.eq_ignore_ascii_case(&t.name) && y.eq_ignore_ascii_case(&c.name))
        };
        for c in t.columns.iter().filter(|c| c.expression.is_some() && !given(c)) {
            out.columns.push((t.name.clone(), c.name.clone()));
        }
    }
    out
}

/// What new rows in the tables `refreshed` make stale in `m`.
pub(crate) fn readers(m: &SemanticModel, refreshed: &[String]) -> Affected {
    let reader = Reader::new(None, m, &Changes::default());
    let changed = Changed {
        rows: refreshed.iter().map(|t| low(t)).collect(),
        ..Changed::default()
    };
    spread(&reader, changed, &HashSet::new())
}

/// What the values of each calculated table (no column) and calculated column of `m` come from but the
/// rows read, as a print that is the same in every build: its expression, those of the measures, functions,
/// calculated tables and columns it goes through, the queries and columns of the tables it reads (`query`
/// gives a table's) and the relationships on the way. All names count: one renamed gives another print.
pub(crate) fn prints(
    m: &SemanticModel,
    query: &dyn Fn(&Table) -> String,
) -> HashMap<(String, Option<String>), u64> {
    use bicraft_data::store::fingerprint;
    let print = |parts: &[String]| fingerprint(&parts.iter().map(String::as_str).collect::<Vec<_>>());
    let calculated = |t: &Table| calculated_table_expression(t).is_some();
    if !m
        .tables
        .iter()
        .any(|t| calculated(t) || t.columns.iter().any(|c| c.expression.is_some()))
    {
        return HashMap::new();
    }
    let reader = Reader::new(None, m, &Changes::default());
    let objects = reader.objects();
    // what a table read as a whole, or by one of its data columns, is
    let tables: HashMap<String, String> = m
        .tables
        .iter()
        .map(|t| {
            let mut parts = vec![low(&t.name), format!("{:?}", date_mark(t))];
            if !calculated(t) {
                parts.push(query(t));
            }
            for c in t.columns.iter().filter(|c| !c.is_row_number()) {
                parts.push(c.name.clone());
                parts.push(c.source_column.clone().unwrap_or_default());
                parts.push(format!("{:?}", c.data_type));
            }
            (low(&t.name), format!("{:016x}", print(&parts)))
        })
        .collect();
    // each object's own part, then the objects it reads
    let mut own: Vec<u64> = Vec::with_capacity(objects.len());
    let mut reads: Vec<Vec<usize>> = Vec::with_capacity(objects.len());
    for o in &objects {
        let home = low(&o.table.name);
        let expression = match o.column {
            Some(c) => c.expression.as_deref(),
            None => calculated_table_expression(o.table),
        };
        let mut parts = vec![
            home.clone(),
            o.column
                .map(|c| format!("{} {:?}", c.name, c.data_type))
                .unwrap_or_default(),
            expression.unwrap_or_default().to_string(),
        ];
        let mut named: HashSet<&String> = o.reads.tables.iter().chain(&o.reads.rows).collect();
        named.extend(o.reads.columns.iter().map(|(t, _)| t));
        named.insert(&home);
        let mut texts: Vec<String> = o.reads.through.clone();
        texts.extend(named.iter().filter_map(|t| tables.get(*t)).cloned());
        texts.extend(
            o.reads
                .links
                .iter()
                .filter_map(|i| reader.links.all.get(*i))
                .map(|l| {
                    let ends = [&l.from.0, &l.from.1, &l.to.0, &l.to.1];
                    format!("{ends:?} {} {} {}", l.active, l.both, l.blank_row)
                }),
        );
        texts.sort();
        texts.dedup();
        parts.extend(texts);
        own.push(print(&parts));
        let read = objects.iter().enumerate().filter(|(_, x)| {
            let table = low(&x.table.name);
            match x.column {
                None => named.contains(&table),
                Some(c) => {
                    o.reads.tables.contains(&table) || o.reads.columns.contains(&(table, low(&c.name)))
                }
            }
        });
        reads.push(read.map(|(i, _)| i).collect());
    }
    let mut out = HashMap::with_capacity(objects.len());
    for (i, o) in objects.iter().enumerate() {
        let mut seen: HashSet<usize> = HashSet::from([i]);
        let mut stack = vec![i];
        while let Some(x) = stack.pop() {
            for r in reads.get(x).into_iter().flatten() {
                if seen.insert(*r) {
                    stack.push(*r);
                }
            }
        }
        let mut all: Vec<String> = seen
            .iter()
            .filter(|x| **x != i)
            .filter_map(|x| own.get(*x))
            .map(|p| format!("{p:016x}"))
            .collect();
        all.sort();
        all.insert(0, format!("{:016x}", own.get(i).copied().unwrap_or(0)));
        let key = (low(&o.table.name), o.column.map(|c| low(&c.name)));
        out.insert(key, print(&all));
    }
    out
}

/// What other values in `columns` (table, column) make stale in `m`, those columns left out.
pub(crate) fn readers_of_columns(m: &SemanticModel, columns: &[(String, String)]) -> Affected {
    let reader = Reader::new(None, m, &Changes::default());
    let known: HashSet<ColumnKey> = columns.iter().map(|(t, c)| (low(t), low(c))).collect();
    let changed = Changed {
        columns: known.clone(),
        ..Changed::default()
    };
    spread(&reader, changed, &known)
}

/// Whether nothing an expression reads differs: no measure, function, calculation group,
/// relationship, date table or stored value.
fn same_definitions(base: &SemanticModel, now: &SemanticModel, ch: &Changes) -> bool {
    let measures = |m: &SemanticModel| -> HashMap<String, String> {
        let all = m.tables.iter().flat_map(|t| &t.measures);
        all.map(|x| (low(&x.name), x.expression.clone())).collect()
    };
    let groups = |m: &SemanticModel| -> Vec<Vec<(String, String)>> { m.tables.iter().map(items).collect() };
    let marks = |m: &SemanticModel| -> Vec<(Option<String>, Option<String>)> {
        let mut all: Vec<_> = m
            .tables
            .iter()
            .map(|t| (low(&t.name), date_mark(t)))
            .map(|(n, (a, b))| (n, a.map(str::to_string), b))
            .collect();
        all.sort();
        all.into_iter().map(|(_, a, b)| (a, b)).collect()
    };
    ch.is_empty()
        && base.culture == now.culture
        && base.relationships == now.relationships
        && base.extra.get("functions") == now.extra.get("functions")
        && measures(base) == measures(now)
        && groups(base) == groups(now)
        && marks(base) == marks(now)
}

/// Follows what reads what from `changed` on; `known`: the columns computed whatever they read.
fn spread(reader: &Reader<'_>, mut changed: Changed, known: &HashSet<ColumnKey>) -> Affected {
    let given = changed.rows.clone();
    let mut left = reader.objects();
    let mut tables: HashSet<String> = HashSet::new();
    let mut columns: HashSet<ColumnKey> = HashSet::new();
    loop {
        let before = left.len();
        let mut next = Vec::with_capacity(before);
        for o in left {
            let table = low(&o.table.name);
            if changed.rows.contains(&table) {
                // its rows are new: its columns are computed with them
                continue;
            }
            let by_name = o.column.is_none() && !o.reads.tables.is_disjoint(&changed.exchanged);
            if !by_name && !changed.touches(&o.reads, &reader.links) {
                next.push(o);
                continue;
            }
            match o.column {
                None => {
                    changed.rows.insert(table.clone());
                    tables.insert(table);
                }
                Some(c) => {
                    let key = (table, low(&c.name));
                    changed.columns.insert(key.clone());
                    columns.insert(key);
                }
            }
        }
        if next.len() == before {
            break;
        }
        left = next;
    }
    let mut out = Affected::default();
    for t in &reader.now.tables {
        let table = low(&t.name);
        if tables.contains(&table) {
            out.tables.push(t.name.clone());
        }
        // a DirectQuery table stores no rows to compute
        if changed.rows.contains(&table)
            || given.contains(&table)
            || crate::storage_mode::is_direct_query(reader.now, t)
        {
            continue;
        }
        for c in &t.columns {
            let key = (table.clone(), low(&c.name));
            if columns.contains(&key) && !known.contains(&key) {
                out.columns.push((t.name.clone(), c.name.clone()));
            }
        }
    }
    out
}

/// The order to compute `objects` in (a table, or a table and its calculated column): each after
/// those it reads, as their places in the list. Those that read each other keep the given order.
pub(crate) fn order(m: &SemanticModel, objects: &[(String, Option<String>)]) -> Vec<usize> {
    let reader = Reader::new(None, m, &Changes::default());
    let mut tables: HashMap<String, usize> = HashMap::new();
    let mut columns: HashMap<ColumnKey, usize> = HashMap::new();
    let mut of_table: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, (t, c)) in objects.iter().enumerate() {
        match c {
            None => {
                tables.insert(low(t), i);
            }
            Some(c) => {
                columns.insert((low(t), low(c)), i);
                of_table.entry(low(t)).or_default().push(i);
            }
        }
    }
    // what each one reads for certain, then also every column of the tables it reads whole
    let mut firm: Vec<HashSet<usize>> = Vec::with_capacity(objects.len());
    let mut loose: Vec<HashSet<usize>> = Vec::with_capacity(objects.len());
    for (i, (t, c)) in objects.iter().enumerate() {
        let text = reader.table(t).and_then(|x| match c {
            None => calculated_table_expression(x),
            Some(c) => {
                let c = x.columns.iter().find(|y| y.name.eq_ignore_ascii_case(c));
                c.and_then(|c| c.expression.as_deref())
            }
        });
        let reads = text.map_or_else(Reads::default, |e| {
            reader.reads(e, c.as_ref().map(|_| t.as_str()))
        });
        let ends = reads.links.iter().filter_map(|l| reader.links.all.get(*l));
        let ends: Vec<&ColumnKey> = ends.flat_map(|l| [&l.from, &l.to]).collect();
        let mut a: HashSet<usize> = HashSet::new();
        for key in reads.columns.iter().chain(ends) {
            a.extend(columns.get(key));
            a.extend(tables.get(&key.0));
        }
        let whole = || reads.tables.iter().chain(&reads.rows);
        a.extend(whole().filter_map(|t| tables.get(t)));
        a.extend(c.as_ref().and_then(|_| tables.get(&low(t))));
        a.remove(&i);
        let mut b = a.clone();
        b.extend(whole().filter_map(|t| of_table.get(t)).flatten());
        b.remove(&i);
        firm.push(a);
        loose.push(b);
    }
    let mut out: Vec<usize> = Vec::with_capacity(objects.len());
    let mut done: HashSet<usize> = HashSet::new();
    let mut left: Vec<usize> = (0..objects.len()).collect();
    while !left.is_empty() {
        let ready = |reads: &[HashSet<usize>], i: &usize, done: &HashSet<usize>| {
            reads.get(*i).is_none_or(|r| r.is_subset(done))
        };
        let mut next: Vec<usize> = left.iter().copied().filter(|i| ready(&loose, i, &done)).collect();
        if next.is_empty() {
            next.extend(left.iter().copied().find(|i| ready(&firm, i, &done)));
        }
        if next.is_empty() {
            next.extend(left.first().copied());
        }
        left.retain(|i| !next.contains(i));
        done.extend(next.iter().copied());
        out.extend(next);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Two facts over a dimension, a date table, a calculation group, and columns that read them.
    fn model() -> SemanticModel {
        let data = |n: &str, ty: &str| json!({"name": n, "dataType": ty, "sourceColumn": n});
        let calculated = |n: &str, e: &str| json!({"name": n, "dataType": "double", "type": "calculated", "expression": e});
        let table = |n: &str, columns: Value, measures: Value| {
            json!({"name": n, "columns": columns, "measures": measures,
                "partitions": [{"name": n, "source": {"type": "m", "expression": "1"}}]})
        };
        let mut group = table("Show", json!([data("As", "string")]), json!([]));
        group["calculationGroup"] =
            json!({"calculationItems": [{"name": "Twice", "expression": "SELECTEDMEASURE() * 2"}]});
        let key = |t: &str, c: &str, to: &str| json!({"name": format!("{t} {to}"), "fromTable": t, "fromColumn": c, "toTable": to, "toColumn": c});
        let text = json!({"name": "m", "model": {"tables": [
            table("Product", json!([data("Key", "int64"), data("Price", "double"),
                calculated("Returned", "CALCULATE(SUM(Returns[Qty]))")]), json!([])),
            table("Sales", json!([data("Key", "int64"), data("Day", "dateTime"), data("Qty", "int64"),
                calculated("Amount", "Sales[Qty] * RELATED(Product[Price])"),
                calculated("Plain", "Sales[Qty] + 1")]),
                json!([{"name": "Total", "expression": "SUM(Sales[Qty])"}, {"name": "Other", "expression": "1"}])),
            table("Returns", json!([data("Key", "int64"), data("Qty", "int64")]), json!([])),
            table("Days", json!([data("Day", "dateTime")]), json!([])),
            group,
            table("Read", json!([data("N", "int64"),
                calculated("By measure", "[Total]"),
                calculated("By item", "CALCULATE(1 + [Other], 'Show'[As] = \"Twice\")"),
                calculated("By date", "CALCULATE(1, DATESYTD(Days[Day]))")]), json!([])),
        ], "relationships": [key("Sales", "Key", "Product"), key("Returns", "Key", "Product"), key("Sales", "Day", "Days")]}});
        bicraft_tmsl::read(&text.to_string()).unwrap()
    }

    fn after(edit: impl Fn(&mut SemanticModel)) -> Vec<String> {
        let base = model();
        let mut now = base.clone();
        edit(&mut now);
        let ch = bicraft_pbix::structural::diff(&base, &now);
        let a = affected(&base, &now, &ch);
        assert!(a.tables.is_empty());
        a.columns.into_iter().map(|(t, c)| format!("{t}[{c}]")).collect()
    }

    fn table<'m>(m: &'m mut SemanticModel, name: &str) -> &'m mut Table {
        m.tables.iter_mut().find(|t| t.name == name).unwrap()
    }

    /// Only what reads the change is computed again.
    #[test]
    fn an_edit_reaches_what_reads_it_and_nothing_else() {
        let new_rows = |t: &'static str| {
            move |m: &mut SemanticModel| table(m, t).partitions[0].expression = Some("2".into())
        };
        assert_eq!(after(|m| m.description = Some("x".into())), [""; 0]);
        assert_eq!(after(new_rows("Returns")), ["Product[Returned]"]);
        assert_eq!(after(new_rows("Product")), ["Sales[Amount]"]);
        let measure = after(|m| table(m, "Sales").measures[0].expression = "2".into());
        assert_eq!(measure, ["Read[By measure]"]);
        let item = after(|m| {
            table(m, "Show").extra["calculationGroup"]["calculationItems"][0]["expression"] = json!("3");
        });
        assert_eq!(item, ["Read[By item]"]);
        let marked = after(|m| {
            let t = table(m, "Days");
            t.extra.insert("dataCategory".into(), json!("Time"));
            t.columns[0].extra.insert("isKey".into(), json!(true));
        });
        assert_eq!(marked, ["Read[By date]"]);
        let related = after(|m| m.relationships[0].is_active = false);
        assert_eq!(related, ["Sales[Amount]"]);
    }
}
