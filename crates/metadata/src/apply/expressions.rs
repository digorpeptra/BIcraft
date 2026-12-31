//! Shared expressions (queries and parameters) and the query groups they and the partitions are in:
//! added, changed, renamed and removed in place. No stored row depends on them: a loaded table keeps
//! the rows its query gave (the caller refuses a change those would no longer match).
//!
//! Role: write model m-expression

use bicraft_model::{NamedExpression, SemanticModel};
use serde_json::{Value, json};

use super::{At, Cell, Differ, find_name, new_tag, text};
use crate::Error;
use crate::codes::{self, object_type as ot};
use crate::input::{MetaValue, Row};
use crate::nested::{WOwner, handles};
use crate::scalars;
use crate::spec;

const GROUPS: &str = "queryGroups";

fn folder(group: &Value) -> Option<&str> {
    group.get("folder").and_then(Value::as_str)
}

fn extra_text<'x>(e: &'x bicraft_model::Properties, key: &str) -> Option<&'x str> {
    e.get(key).and_then(Value::as_str)
}

fn groups(model: &SemanticModel) -> impl Iterator<Item = &Value> {
    model
        .extra
        .get(GROUPS)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// The `extra` of `model` with every query group the edit needs while it runs: those of `model`,
/// those only a query of it names, and those of `orig` it no longer has, whose rows go last
/// ([`Differ::drop_groups`]), once no query is in them.
pub(super) fn with_groups(orig: &SemanticModel, model: &SemanticModel) -> bicraft_model::Properties {
    let mut extra = model.extra.clone();
    let mut all: Vec<Value> = groups(model).cloned().collect();
    let named = model
        .expressions
        .iter()
        .map(|e| &e.extra)
        .chain(model.tables.iter().flat_map(|t| &t.partitions).map(|p| &p.extra))
        .filter_map(|x| extra_text(x, "queryGroup"))
        .map(|f| json!({"folder": f}));
    for g in groups(orig).cloned().chain(named) {
        if !all.iter().any(|a| folder(a) == folder(&g)) {
            all.push(g);
        }
    }
    if !all.is_empty() {
        extra.insert(GROUPS.into(), Value::Array(all));
    }
    extra
}

impl Differ<'_> {
    /// The row a query of group `f` points at (0: in none), those this edit adds included.
    pub(super) fn group_id(&self, f: Option<&str>) -> i64 {
        let Some(f) = f else { return 0 };
        let named = |r: &Row<'_>| r.text("Folder") == Some(f);
        self.ed
            .rows_now("QueryGroup")
            .find(named)
            .and_then(|r| r.id())
            .unwrap_or(0)
    }

    /// Removes the query groups `model` no longer has, once no query is in them.
    pub(super) fn drop_groups(&mut self, model: &SemanticModel) {
        let known = |list: &SemanticModel, f: &str| groups(list).any(|g| folder(g) == Some(f));
        for pos in self.ed.find("QueryGroup", |r| {
            r.text("Folder")
                .is_some_and(|f| known(self.orig, f) && !known(model, f))
        }) {
            let id = self.base.rows("QueryGroup").get(pos).and_then(|r| Row(r).id());
            for table in ["Expression", "Partition"] {
                let used = |r: Row<'_>| id.is_some() && r.reference("QueryGroupID") == id;
                if self.ed.rows_now(table).any(used) {
                    self.unsupported(
                        "model queryGroups",
                        format!("query group removed while `{table}` rows use it"),
                    );
                    return;
                }
            }
            self.ed.delete("QueryGroup", pos);
            if let Some(id) = id {
                self.ed.delete_dependents(ot::QUERY_GROUP, id);
            }
        }
    }

    /// The expression of the base each one of `model` stands for: the one of its name, else, when
    /// that name is new, the one of its lineage tag whose name is gone (a rename).
    fn expression_matches(&self, model: &SemanticModel) -> Vec<Option<usize>> {
        let orig = self.orig;
        let by_name = |e: &NamedExpression| find_name(&orig.expressions, &e.name, |x| &x.name);
        model
            .expressions
            .iter()
            .map(|e| {
                by_name(e).or_else(|| {
                    let tag = e.lineage_tag.as_ref()?;
                    orig.expressions.iter().position(|o| {
                        o.lineage_tag.as_ref() == Some(tag)
                            && find_name(&model.expressions, &o.name, |x| &x.name).is_none()
                    })
                })
            })
            .collect()
    }

    pub(super) fn expressions(&mut self, model: &SemanticModel) -> Result<(), Error> {
        let orig = self.orig;
        let ix = self.ix;
        let mut matched = vec![false; orig.expressions.len()];
        let mut rows: Vec<Option<At>> = Vec::with_capacity(model.expressions.len());
        // the row of each expression first: one can name another as its source
        let mut names: Vec<&str> = Vec::new();
        for (e, found) in model.expressions.iter().zip(self.expression_matches(model)) {
            let object = format!("expression '{}'", e.name);
            let twice = names.iter().any(|n| n.eq_ignore_ascii_case(&e.name))
                || found.is_some_and(|i| matched.get(i).copied().unwrap_or(true));
            if twice || e.name.trim().is_empty() {
                let what = if twice {
                    "duplicate expression name"
                } else {
                    "expression without a name"
                };
                self.unsupported(object, what);
                return Ok(());
            }
            if let Some(x) = found.and_then(|i| matched.get_mut(i)) {
                *x = true;
            }
            names.push(&e.name);
            rows.push(found.and_then(|i| ix.expressions.get(i)).copied());
        }
        let stored: Vec<Option<i64>> = rows.iter().map(|at| at.and_then(|a| a.id)).collect();
        let ids = self.ed.places_of("Expression", &stored, &names)?;
        let ids: Vec<(String, i64)> = names.into_iter().map(str::to_string).zip(ids).collect();
        for ((e, at), found) in model
            .expressions
            .iter()
            .zip(&rows)
            .zip(self.expression_matches(model))
        {
            let object = format!("expression '{}'", e.name);
            match (at, found.and_then(|i| orig.expressions.get(i))) {
                (Some(at), Some(o)) => self.expression(o, e, *at, &ids, &object)?,
                _ => self.new_expression(e, &ids, &object)?,
            }
        }
        for (i, m) in matched.iter().enumerate() {
            if !m && let (Some(o), Some(at)) = (orig.expressions.get(i), ix.expressions.get(i)) {
                self.remove_expression(*at, &format!("expression '{}'", o.name));
            }
        }
        Ok(())
    }

    /// The cells of an expression's references: its group, the expression it comes from and its
    /// parameter's values.
    fn expression_links(
        &mut self,
        e: &NamedExpression,
        ids: &[(String, i64)],
        object: &str,
    ) -> [(&'static str, &'static str, MetaValue); 3] {
        let source = extra_text(&e.extra, "expressionSource").map_or(0, |n| {
            let id = ids.iter().find(|(x, _)| x.eq_ignore_ascii_case(n));
            if id.is_none() {
                self.unsupported(object, format!("expressionSource: no expression named '{n}'"));
            }
            id.map_or(0, |(_, id)| *id)
        });
        let values = e.extra.get("parameterValuesColumn").map_or(0, |v| {
            let part = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default();
            let id = self
                .look
                .table_id(part("table"))
                .and_then(|t| self.look.column_id(Some(t), part("column")));
            if id.is_none() {
                self.unsupported(object, format!("parameterValuesColumn: no such column: {v}"));
            }
            id.unwrap_or(0)
        });
        let group = self.group_id(extra_text(&e.extra, "queryGroup"));
        [
            ("queryGroup", "QueryGroupID", group.into()),
            ("expressionSource", "ExpressionSourceID", source.into()),
            ("parameterValuesColumn", "ParameterValuesColumnID", values.into()),
        ]
    }

    fn expression_kind(&mut self, e: &NamedExpression, object: &str) -> MetaValue {
        let code = if e.kind.is_empty() {
            Some(0)
        } else {
            codes::code_of(codes::expression_kind, &e.kind)
        };
        if code.is_none() {
            self.unsupported(object, format!("unknown kind `{}`", e.kind));
        }
        code.unwrap_or(0).into()
    }

    fn expression(
        &mut self,
        o: &NamedExpression,
        e: &NamedExpression,
        at: At,
        ids: &[(String, i64)],
        object: &str,
    ) -> Result<(), Error> {
        const T: &str = "Expression";
        if o == e {
            return Ok(());
        }
        const LINKS: [&str; 3] = ["queryGroup", "expressionSource", "parameterValuesColumn"];
        self.scalars(T, at.pos, scalars::EXPRESSION, (&o.extra, &e.extra), object)?;
        let allowed: Vec<&str> = scalars::EXPRESSION.iter().map(|s| s.key).chain(LINKS).collect();
        if self.extra_split(spec::EXPRESSION_CHILDREN, &o.extra, &e.extra, object, &allowed) {
            self.update_nested(
                spec::EXPRESSION_CHILDREN,
                T,
                at,
                ot::EXPRESSION,
                None,
                (&o.extra, &e.extra),
                false,
                object,
            )?;
        }
        for (key, col, v) in self.expression_links(e, ids, object) {
            if o.extra.get(key) != e.extra.get(key) {
                self.ed.set(T, at.pos, col, v)?;
            }
        }
        if o.name != e.name {
            self.ed.set(T, at.pos, "Name", e.name.as_str().into())?;
        }
        if o.kind != e.kind {
            let kind = self.expression_kind(e, object);
            self.ed.set(T, at.pos, "Kind", kind)?;
        }
        if o.lineage_tag != e.lineage_tag {
            self.ed
                .set(T, at.pos, "LineageTag", text(e.lineage_tag.as_deref()))?;
        }
        if o.expression != e.expression {
            self.ed
                .set(T, at.pos, "Expression", e.expression.as_str().into())?;
            self.ed.structural(T, at.pos);
        }
        if o.description != e.description {
            self.ed
                .set(T, at.pos, "Description", text(e.description.as_deref()))?;
        }
        self.annotations(ot::EXPRESSION, at.id, &o.annotations, &e.annotations, object)
    }

    fn new_expression(
        &mut self,
        e: &NamedExpression,
        ids: &[(String, i64)],
        object: &str,
    ) -> Result<(), Error> {
        let Some(id) = ids.iter().find(|(n, _)| *n == e.name).map(|(_, id)| *id) else {
            return Ok(());
        };
        let known = |k: &String| {
            handles(spec::EXPRESSION_CHILDREN, k)
                || scalars::find(scalars::EXPRESSION, k).is_some()
                || ["queryGroup", "expressionSource", "parameterValuesColumn"].contains(&k.as_str())
        };
        for k in e.extra.keys().filter(|k| !known(k)) {
            self.unsupported(object, format!("property `{k}` changed"));
        }
        let now = self.ed.now;
        let tag = match &e.lineage_tag {
            Some(tag) => Cell::User(tag.as_str().into()),
            None => Cell::Engine(new_tag(now, id, &e.name).into()),
        };
        let model_id = self.ix.model.id.unwrap_or(0);
        let mut cells = vec![
            ("ID", Cell::User(id.into())),
            ("ModelID", Cell::User(model_id.into())),
            ("Name", Cell::User(e.name.as_str().into())),
            ("Description", Cell::User(text(e.description.as_deref()))),
            ("Kind", Cell::User(self.expression_kind(e, object))),
            ("Expression", Cell::User(e.expression.as_str().into())),
            ("ModifiedTime", Cell::Engine(now.into())),
            ("LineageTag", tag),
        ];
        for s in scalars::EXPRESSION {
            match s.cell(e.extra.get(s.key)) {
                Ok(v) => cells.push((s.col, Cell::User(v))),
                Err(why) => self.unsupported(object, why),
            }
        }
        for (key, col, v) in self.expression_links(e, ids, object) {
            let given = e.extra.contains_key(key);
            cells.push((col, if given { Cell::User(v) } else { Cell::Engine(v) }));
        }
        self.ed.add("Expression", cells);
        let owner = WOwner {
            table: "Expression",
            row: None,
            id,
            object_type: Some(ot::EXPRESSION),
            scope: None,
            object: object.to_string(),
        };
        self.writer()
            .insert_children(spec::EXPRESSION_CHILDREN, &owner, &e.extra, false)?;
        self.new_annotations(ot::EXPRESSION, id, &e.annotations, object)
    }

    fn remove_expression(&mut self, at: At, object: &str) {
        let Some(id) = at.id else {
            self.unsupported(object, "expression without an ID removed");
            return;
        };
        for table in ["Partition", "Expression"] {
            let used = |r: &Row<'_>| r.reference("ExpressionSourceID") == Some(id);
            if self.ed.rows_now(table).any(|r| used(&r)) {
                self.unsupported(
                    object,
                    format!("expression removed while a `{table}` comes from it"),
                );
                return;
            }
        }
        if let Some(owner) = self.owner("Expression", at, ot::EXPRESSION, None, object) {
            self.writer().delete_children(spec::EXPRESSION_CHILDREN, &owner);
        }
        self.ed.delete("Expression", at.pos);
        self.ed.delete_dependents(ot::EXPRESSION, id);
    }
}
