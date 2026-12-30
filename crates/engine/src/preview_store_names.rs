//! The names a session's model gives to the tables and columns of its stored data: a rename leaves the
//! data where it is, under the old name, until a save writes it again (a project's `cache.abf` keeps
//! it after the save too). Objects are told by their lineage tag, so that a column that took the name
//! of another does not read its values.
//!
//! Role: rename storage column

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use bicraft_model::{Column, SemanticModel, Table};

use super::{ColumnLoc, SqlRow, VertipaqStore, int, text};

/// A stored table, as the backup's metadata names it.
#[derive(Debug, Clone)]
struct StoredTable {
    name: String,
    tag: Option<String>,
    rows: u64,
    columns: Vec<StoredColumn>,
}

#[derive(Debug, Clone)]
struct StoredColumn {
    name: String,
    tag: Option<String>,
    expression: Option<String>,
    loc: ColumnLoc,
}

/// What [`VertipaqStore::following`] starts from.
#[derive(Debug, Clone, Default)]
pub(super) struct Names {
    tables: Arc<Vec<StoredTable>>,
    /// Of the names in use (0: the stored ones).
    view: u64,
}

fn tag(t: Option<&str>) -> Option<String> {
    t.filter(|t| !t.is_empty()).map(str::to_lowercase)
}

/// The tables and columns `located` (keyed as [`VertipaqStore::columns`]) of the `Table` and `Column`
/// rows.
pub(super) fn names(
    tables: &[SqlRow],
    columns: &[SqlRow],
    located: &HashMap<(String, String), ColumnLoc>,
    rows: &HashMap<String, u64>,
) -> Names {
    let mut out: Vec<StoredTable> = Vec::new();
    let mut at: HashMap<i64, usize> = HashMap::new();
    for t in tables {
        let (Some(id), Some(name)) = (int(t, "ID"), text(t, "Name")) else {
            continue;
        };
        if int(t, "SystemFlags").unwrap_or(0) & 1 != 0 {
            continue;
        }
        let name = name.to_lowercase();
        let Some(rows) = rows.get(&name).copied() else {
            continue;
        };
        at.insert(id, out.len());
        out.push(StoredTable {
            name,
            tag: tag(text(t, "LineageTag")),
            rows,
            columns: Vec::new(),
        });
    }
    for c in columns {
        let table = int(c, "TableID").and_then(|id| at.get(&id));
        let Some(t) = table.and_then(|i| out.get_mut(*i)) else {
            continue;
        };
        let Some(name) = text(c, "ExplicitName").or_else(|| text(c, "InferredName")) else {
            continue;
        };
        let name = name.to_lowercase();
        if let Some(loc) = located.get(&(t.name.clone(), name.clone())) {
            t.columns.push(StoredColumn {
                name,
                tag: tag(text(c, "LineageTag")),
                expression: text(c, "Expression").map(str::to_string),
                loc: loc.clone(),
            });
        }
    }
    Names {
        tables: Arc::new(out),
        view: 0,
    }
}

/// The objects of a model by lower-cased name and by tag.
struct ByName<'m, T> {
    names: HashMap<String, (&'m T, Option<String>)>,
    tags: HashMap<String, &'m T>,
}

impl<'m, T> ByName<'m, T> {
    fn of(items: impl Iterator<Item = &'m T>, key: impl Fn(&T) -> (&str, Option<&str>)) -> Self {
        let mut out = ByName {
            names: HashMap::new(),
            tags: HashMap::new(),
        };
        for x in items {
            let (name, own) = key(x);
            let own = tag(own);
            if let Some(own) = &own {
                out.tags.entry(own.clone()).or_insert(x);
            }
            out.names.entry(name.to_lowercase()).or_insert((x, own));
        }
        out
    }

    /// The object the stored one of `name` and `own` tag is now; `stored`: the tags of the stored
    /// ones. `strict`: an object of its name with another tag is another object, though no stored one
    /// has that tag (else the data may be of another copy of the model, tagged apart).
    fn now(
        &self,
        name: &str,
        own: Option<&String>,
        stored: &HashSet<&String>,
        strict: bool,
    ) -> Option<&'m T> {
        let named = self.names.get(name);
        let Some(own) = own else {
            return named.map(|(x, _)| *x);
        };
        match named {
            Some((x, Some(t))) if t == own => Some(x),
            _ if self.tags.contains_key(own) => self.tags.get(own).copied(),
            Some((x, Some(t))) => (!strict && !stored.contains(t)).then_some(*x),
            Some((x, None)) => Some(x),
            None => None,
        }
    }
}

/// Whether a stored column of `expression` still holds the values of `c`.
fn holds(expression: Option<&str>, c: &Column) -> bool {
    let lines = |e: &str| e.replace("\r\n", "\n").trim().to_string();
    match (expression, c.expression.as_deref()) {
        (_, None) => true,
        (None, Some(_)) => false,
        (Some(a), Some(b)) => a == b || lines(a) == lines(b),
    }
}

impl VertipaqStore {
    /// This store under the names of `model`, without the calculated columns whose formula changed, nor the
    /// calculated tables and columns that read them (each is computed again, [`crate::recalc`]);
    /// `None` when it has them already. `strict`: see [`ByName::now`].
    pub fn following(&self, model: &SemanticModel, strict: bool) -> Option<Self> {
        let stored = &self.names.tables;
        if stored.is_empty() {
            return None;
        }
        let own = ByName::of(model.tables.iter(), |t: &Table| {
            (&t.name, t.lineage_tag.as_deref())
        });
        let tags: HashSet<&String> = stored.iter().filter_map(|t| t.tag.as_ref()).collect();
        let mut hash = DefaultHasher::new();
        let mut same = true;
        // the calculated columns of another formula
        let mut formulas: Vec<(String, String)> = Vec::new();
        let mut tables = HashMap::new();
        let mut columns = HashMap::new();
        for t in stored.iter() {
            let Some(owner) = own.now(&t.name, t.tag.as_ref(), &tags, strict) else {
                // removed: nothing reads it
                same = false;
                t.name.hash(&mut hash);
                continue;
            };
            let name = owner.name.to_lowercase();
            same &= name == t.name;
            (&t.name, &name).hash(&mut hash);
            let members = ByName::of(owner.columns.iter(), |c: &Column| {
                (&c.name, c.lineage_tag.as_deref())
            });
            let tags: HashSet<&String> = t.columns.iter().filter_map(|c| c.tag.as_ref()).collect();
            for c in &t.columns {
                let now = members.now(&c.name, c.tag.as_ref(), &tags, strict);
                if let Some(x) = now
                    && !holds(c.expression.as_deref(), x)
                {
                    formulas.push((owner.name.clone(), x.name.clone()));
                }
                let Some(now) = now.filter(|x| holds(c.expression.as_deref(), x)) else {
                    same = false;
                    (&c.name, false).hash(&mut hash);
                    continue;
                };
                let column = now.name.to_lowercase();
                same &= column == c.name;
                (&c.name, &column).hash(&mut hash);
                columns.insert((name.clone(), column), c);
            }
            tables.insert(name, t.rows);
        }
        // what reads a changed formula has other values too
        if !formulas.is_empty() {
            let stale = crate::recalc::readers_of_columns(model, &formulas);
            for (t, c) in &stale.columns {
                columns.remove(&(t.to_lowercase(), c.to_lowercase()));
            }
            for t in stale.tables.iter().map(|t| t.to_lowercase()) {
                tables.remove(&t);
                columns.retain(|(of, _), _| *of != t);
            }
            (&formulas, &stale.columns, &stale.tables).hash(&mut hash);
        }
        let view = if same { 0 } else { hash.finish() | 1 };
        if view == self.names.view {
            return None;
        }
        Some(Self {
            abf: Arc::clone(&self.abf),
            columns: columns.into_iter().map(|(k, c)| (k, c.loc.clone())).collect(),
            tables,
            unread: Arc::clone(&self.unread),
            given: Arc::clone(&self.given),
            joins: Arc::clone(&self.joins),
            compatibility_level: self.compatibility_level,
            names: Names {
                tables: Arc::clone(stored),
                view,
            },
        })
    }
}
