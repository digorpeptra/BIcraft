//! What a `CALCULATE` does to the filter context once the tables its filter arguments are have been made, by the
//! evaluator or by the plan by blocks (`preview_eval_batch_run.rs`), and the tables that read neither a row nor the
//! filters: every value of columns, every row of a table, the rows written in a query.
//!
//! Role: filter column table

use std::collections::HashSet;
use std::sync::Arc;

use bicraft_dax::ast::Expr;
use bicraft_model::DataType;

use super::tables::{in_a_column, turns};
use super::{
    ArgEff, ColId, Dir, Engine, FCtx, FKind, Fail, Filter, RelOverride, RowB, Tab, TabId, V, arg, dax_error,
    keyword, need, one_spelling, text_of, unsupported, visible,
};

/// What `ALL` and its like are of.
#[derive(Clone)]
pub(super) enum Every {
    Rows(TabId),
    Values(Vec<ColId>),
    /// Columns that a window function goes by where it names no relation: what `ALLSELECTED` of them lists, under the filters
    /// on the other columns of their table too.
    Clauses(Vec<ColId>),
}

impl Engine<'_, '_> {
    /// The context `fc` after the filter arguments whose effects are `effects`.
    pub(super) fn with_effects(&mut self, effects: Vec<ArgEff>, mut fc: FCtx) -> Result<FCtx, Fail> {
        self.check_rel_args(&effects, &fc)?;
        // (a filter on columns that `ALLSELECTED` names and on others is not cut in two: `preview_eval_apart.rs`)
        let whole = self.whole_under(&mut fc, &effects);
        let (mut freed, mut named) = (None, HashSet::new());
        if !whole.is_empty() {
            freed = self.freed_in(&effects, &fc);
            let of = effects.iter().filter_map(|e| match e {
                ArgEff::Back(cols, _) => cols.as_ref(),
                _ => None,
            });
            named.extend(of.flatten().copied());
        }
        for eff in &effects {
            match eff {
                ArgEff::RemoveAll => {
                    self.reset_unfiltered(&mut fc, None);
                    fc.filters.clear();
                }
                ArgEff::Remove(cols) => {
                    self.reset_unfiltered(&mut fc, Some(cols));
                    self.remove_cols(&mut fc.filters, cols)?;
                }
                ArgEff::Back(cols, _) => {
                    self.groups_back(&mut fc, cols.as_ref());
                    match cols {
                        None => fc.filters.clear(),
                        Some(cols) => self.remove_cols(&mut fc.filters, cols)?,
                    }
                }
                ArgEff::Rel(o, others) => {
                    // `CROSSFILTER(…, NONE)` of a relationship an outer `USERELATIONSHIP`
                    // activated cancels it: the relationships it replaced are back (Power BI
                    // Desktop 2.161.851.0, `tests/dax_related_active`, `ra-nest-crossfilter-none`)
                    let inactive = self.rels.get(o.rel).is_some_and(|r| !r.active);
                    if o.active.is_none()
                        && o.dir == Some(Dir::None)
                        && inactive
                        && self.rel_state(&fc, o.rel).0
                    {
                        let back: Vec<RelOverride> = self
                            .same_pair(o.rel)
                            .into_iter()
                            .map(|i| RelOverride {
                                rel: i,
                                active: Some(self.rels.get(i).is_some_and(|r| r.active)),
                                dir: None,
                            })
                            .collect();
                        fc.rels.extend(back);
                        continue;
                    }
                    fc.rels.push(*o);
                    fc.rels.extend(others.iter().copied());
                }
                ArgEff::Set { .. } | ArgEff::Reaching(_) | ArgEff::LookedUp(_) => {}
            }
        }
        // (by the relationships as the other arguments leave them, wherever they stand)
        for eff in &effects {
            let cols = match eff {
                ArgEff::Reaching(t) => self.reaching_cols(&fc, *t),
                ArgEff::LookedUp(t) => self.lookup_cols(&fc, *t),
                _ => continue,
            };
            self.reset_unfiltered(&mut fc, Some(&cols));
            self.remove_cols(&mut fc.filters, &cols)?;
        }
        let mut removed: HashSet<ColId> = HashSet::new();
        for eff in &effects {
            if let ArgEff::Set {
                filters,
                keep: false,
                also_remove,
            } = eff
            {
                removed.extend(filters.iter().flat_map(|f| f.cols.iter().copied()));
                removed.extend(also_remove.iter().copied());
            }
        }
        if !removed.is_empty() {
            self.remove_cols(&mut fc.filters, &removed)?;
        }
        for eff in effects {
            match eff {
                ArgEff::Set { filters, .. } => {
                    let cols: Vec<ColId> = filters.iter().flat_map(|f| f.cols.iter().copied()).collect();
                    self.reset_groups(&mut fc, &mut cols.into_iter());
                    fc.filters.extend(filters);
                }
                ArgEff::Back(cols, back) => fc.filters.extend(self.of_back(back, cols.as_ref(), &whole)?),
                _ => {}
            }
        }
        fc.filters.extend(self.left_whole(whole, freed, &named)?);
        Ok(fc)
    }

    /// Adds to `out` what the filter argument `e` does when it is none of a table: filters taken away, a relationship
    /// turned on. `false`: it is a table, or a condition.
    pub(super) fn modifier(
        &mut self,
        e: &Expr,
        (fc, rc): (&FCtx, &[RowB]),
        out: &mut Vec<ArgEff>,
    ) -> Result<bool, Fail> {
        if let Expr::Call { name, args, .. } = e {
            let up = name.to_ascii_uppercase();
            match up.as_str() {
                "ALL" | "REMOVEFILTERS" | "ALLSELECTED" | "ALLNOBLANKROW" | "ALLCROSSFILTERED" => {
                    // (nothing iterates and no visual asks: the filters there are were written, and stay)
                    let stays = up == "ALLSELECTED" && self.all_written(fc) && rc.is_empty();
                    if args.iter().all(Option::is_none) {
                        if stays {
                            return Ok(true);
                        }
                        out.push(match up.as_str() {
                            // back to the visual's outer filters
                            "ALLSELECTED" => ArgEff::Back(None, self.outer_on(fc, None)?),
                            _ => ArgEff::RemoveAll,
                        });
                        return Ok(true);
                    }
                    let mut cols = HashSet::new();
                    for a in args.iter().flatten() {
                        match a {
                            Expr::Name { name, .. } => match self.table_id(name) {
                                // (every filter that reaches the table, whichever way it comes)
                                Some(t) if up == "ALLCROSSFILTERED" => {
                                    out.push(ArgEff::Reaching(t));
                                }
                                Some(t) => cols.extend(self.expanded_cols(t)),
                                None => return unsupported(format!("{up}() of `{name}`")),
                            },
                            other => {
                                cols.insert(self.col_arg(other, rc, &up)?);
                            }
                        }
                    }
                    if stays {
                        return Ok(true);
                    }
                    if up == "ALLSELECTED" {
                        let filters = self.outer_on(fc, Some(&cols))?;
                        out.push(ArgEff::Back(Some(cols), filters));
                        return Ok(true);
                    }
                    let restore = match up.as_str() {
                        "ALLNOBLANKROW" => self.but_the_blank_row(args, rc)?,
                        _ => Vec::new(),
                    };
                    out.push(ArgEff::Remove(cols));
                    if !restore.is_empty() {
                        out.push(ArgEff::Set {
                            filters: restore,
                            keep: true,
                            also_remove: Vec::new(),
                        });
                    }
                    return Ok(true);
                }
                // (which columns those are is told by the relationships of the whole call)
                super::lookup::LOOKED_UP => {
                    if let Some(Expr::Name { name, .. }) = arg(args, 0)
                        && let Some(t) = self.table_id(name)
                    {
                        out.push(ArgEff::LookedUp(t));
                    }
                    return Ok(true);
                }
                "ALLEXCEPT" => {
                    let (t, kept) = self.except_cols(args, rc)?;
                    let mut cols = self.expanded_cols(t);
                    cols.retain(|c| !kept.contains(c));
                    out.push(ArgEff::Remove(cols));
                    return Ok(true);
                }
                "USERELATIONSHIP" | "CROSSFILTER" => {
                    let a = self.col_arg(need(args, 0, &up)?, rc, &up)?;
                    let b = self.col_arg(need(args, 1, &up)?, rc, &up)?;
                    let Some(r) = self
                        .rels
                        .iter()
                        .position(|r| (r.from == a && r.to == b) || (r.from == b && r.to == a))
                    else {
                        // (a relationship by a key the roles hide has a column of its own there: the name leads to the hidden one)
                        self.shown_to_roles(a)?;
                        self.shown_to_roles(b)?;
                        return unsupported(format!("{up}() without a relationship between its columns"));
                    };
                    if up == "USERELATIONSHIP" {
                        let (ft, tt) = self.rels.get(r).map_or((0, 0), |x| (x.from_t, x.to_t));
                        let others = self
                            .rels
                            .iter()
                            .enumerate()
                            .filter(|(i, x)| {
                                *i != r
                                    && ((x.from_t == ft && x.to_t == tt) || (x.from_t == tt && x.to_t == ft))
                            })
                            .map(|(i, _)| RelOverride {
                                rel: i,
                                active: Some(false),
                                dir: None,
                            })
                            .collect();
                        out.push(ArgEff::Rel(
                            RelOverride {
                                rel: r,
                                active: Some(true),
                                dir: None,
                            },
                            others,
                        ));
                    } else {
                        let dir = match arg(args, 2).and_then(keyword).as_deref() {
                            Some("NONE") => Dir::None,
                            Some("BOTH") => Dir::Both,
                            Some("ONEWAY") => Dir::Single,
                            other => {
                                return unsupported(format!(
                                    "CROSSFILTER direction `{}`",
                                    other.unwrap_or("?")
                                ));
                            }
                        };
                        out.push(ArgEff::Rel(
                            RelOverride {
                                rel: r,
                                active: None,
                                dir: Some(dir),
                            },
                            Vec::new(),
                        ));
                    }
                    return Ok(true);
                }
                _ => {}
            }
        }
        Ok(false)
    }

    /// What `ALLNOBLANKROW` leaves out as a filter, as it does as a table: the blank row that the rows of other tables without
    /// a match have (Desktop 2.161.851.0; docs/formats/dax-functions.md, "`ALLNOBLANKROW` as a filter"). Nothing where there
    /// is none, or where `args` are columns whose own blank it cannot be told from.
    fn but_the_blank_row(&mut self, args: &[Option<Expr>], rc: &[RowB]) -> Result<Vec<Filter>, Fail> {
        let (table, cols) = match args.iter().flatten().next() {
            Some(Expr::Name { name, .. }) => match self.table_id(name) {
                Some(t) if self.has_blank_row(t)? => (t, self.table_cols(t)),
                _ => return Ok(Vec::new()),
            },
            Some(_) => {
                let mut cols = Vec::new();
                for a in args.iter().flatten() {
                    cols.push(self.col_arg(a, rc, "ALLNOBLANKROW")?);
                }
                match cols.first() {
                    Some(c) if self.blank_is_unmatched(&cols)? => (self.col_table(*c)?, cols),
                    _ => return Ok(Vec::new()),
                }
            }
            None => return Ok(Vec::new()),
        };
        let mut rows = vec![true; self.rows(table)?];
        rows.push(false);
        Ok(vec![Filter {
            table,
            cols: Arc::new(cols),
            kind: FKind::Rows(Arc::new(rows)),
        }])
    }

    /// The effect of a filter argument that sets `filters`; a filter on the date key of a date
    /// table also removes the filters on the rest of that table.
    pub(super) fn set_effect(&self, filters: Vec<Filter>, keep: bool) -> ArgEff {
        let mut also_remove = Vec::new();
        if let [f] = filters.as_slice()
            && let (FKind::Codes(_) | FKind::Limits(_) | FKind::Code(_), Some(c)) = (&f.kind, f.cols.first())
            && self.is_date_key(*c)
        {
            also_remove = self.table_cols(f.table);
        }
        ArgEff::Set {
            filters,
            keep,
            also_remove,
        }
    }

    /// The table that `up`, `ALL`, `ALLNOBLANKROW` or `ALLSELECTED`, gives of `of` in `fc`.
    pub(super) fn every(&mut self, up: &str, of: &Every, fc: &FCtx) -> Result<Tab, Fail> {
        let cols = match of {
            Every::Rows(t) => return self.every_row(up, *t, fc),
            Every::Values(cols) => cols,
            Every::Clauses(cols) => return self.allselected_cols(cols, fc),
        };
        if up == "ALLSELECTED" {
            return self.allselected_of(cols, fc);
        }
        let t = self.all_tuples(cols)?;
        if up != "ALLNOBLANKROW" || !self.blank_is_unmatched(cols)? {
            return Ok(t);
        }
        let Tab::Tuples { cols, rows, .. } = t else {
            return Ok(t);
        };
        Ok(Tab::Tuples {
            cols,
            rows: rows
                .iter()
                .filter(|r| !r.iter().all(V::is_blank))
                .cloned()
                .collect::<Vec<_>>()
                .into(),
            levels: None,
        })
    }

    fn every_row(&mut self, up: &str, t: TabId, fc: &FCtx) -> Result<Tab, Fail> {
        let n = self.rows(t)?;
        let outer = match up == "ALLSELECTED" {
            true => self.back_for_rows(fc, &self.expanded_cols(t))?,
            false => FCtx::default(),
        };
        let (mut rows, blank) = if !outer.filters.is_empty() {
            // the rows that what it goes back to leaves
            let rows = self.visible_rows(&outer, t)?;
            // with the blank row, as `ALL` and as of its columns, when they leave it
            (rows, visible(self.mask(&outer, t)?.as_ref(), n))
        } else {
            let rows = (0..n).filter_map(|r| u32::try_from(r).ok()).collect();
            // ALL(table) includes the virtual blank row when it exists.
            (rows, up != "ALLNOBLANKROW")
        };
        if blank
            && self.has_blank_row(t)?
            && let Ok(b) = u32::try_from(n)
        {
            rows.push(b);
        }
        Ok(Tab::rows_of(t, rows))
    }

    /// The table written as `rows`, whose values are `out`.
    pub(super) fn constructed(&mut self, rows: &[Expr], mut out: Vec<Vec<V>>) -> Result<Tab, Fail> {
        let width = out.first().map_or(1, Vec::len);
        if out.iter().any(|r| r.len() != width) {
            return dax_error("table constructor rows of different widths");
        }
        let cols = self.ctor_cols(rows, width, 0);
        // (each value is of the type of its column: "numbers widen", docs/formats/dax-functions.md)
        for (i, c) in cols.iter().enumerate() {
            let Some(to) = c.ty else { continue };
            for (row, values) in rows.iter().zip(&mut out) {
                let item = match row {
                    Expr::Tuple { items, .. } => items.get(i),
                    other => Some(other),
                };
                if let Some(own) = item.and_then(|e| self.static_type(e, 0))
                    && let Some(v) = values.get_mut(i)
                    && turns(own, to)
                {
                    *v = in_a_column(v, own, to);
                }
            }
        }
        let keys = self.text_keys();
        for (i, c) in cols.iter().enumerate() {
            if c.ty == Some(DataType::String) {
                for r in &mut out {
                    if let Some(v) = r.get_mut(i)
                        && !matches!(v, V::Blank | V::Text(_))
                    {
                        *v = V::Text(text_of(v));
                    }
                }
                one_spelling(&mut out, i, &keys);
            }
        }
        Ok(Tab::tuples(cols, out))
    }
}
