//! What the rest of the product asks of the plan by blocks (`docs/dev/engine.md`, "Who asks the engine"): the rows of a
//! calculated table, the value of an expression in rows of a table (a calculated column, a role's filter), the values of a
//! visual's fields in its cells. In the tests that ask the judge (`preview_eval_judge.rs`), it answers in place of the plan.
//!
//! Role: evaluate dax-expression visual (fast-path)

use std::borrow::Cow;
use std::rc::Rc;
use std::sync::Arc;

use bicraft_dax::ast::Expr;
use bicraft_model::DataType;
use bicraft_vertipaq::system::TextStorage;
use bicraft_vertipaq::{CellRef, CellValue, CodedColumn};

use crate::computed_rows::ComputedRows;

use super::super::super::columns::{Cells, coded, column};
use super::super::super::store::ColData;
use super::super::super::{Out as Shown, whole};
use super::super::{Agg, ColId, Combos, Engine, Env, FCtx, Fail, MeasureDef, Scope, TCol, Tab, TabId, V};
use super::cols::{Column, Data, TASK, Wrong, some_value};
use super::plan::{Planner, X};
use super::{Asked, Out, Stop, refuse, run, told};

/// A value of a visual.
pub(in super::super) enum Item {
    Measure(Rc<MeasureDef>),
    Agg(Agg, ColId),
    /// The format string of a measure.
    Format(Rc<MeasureDef>),
}

/// Values, or the error each is.
pub(in super::super) type Values = Vec<Result<V, Wrong>>;

/// The value of an expression in each row of a table, as the plan made it: once for each different one while
/// it could be. A list of them would take some twenty times the bytes on a large table.
pub(in super::super) struct RowValues {
    column: Column,
    n: usize,
}

/// Values of a dictionary that are numbered by their codes, however few the rows: past them, and where there is not one for
/// four rows, the rows are numbered as a load numbers its own, which holds no cell for each.
const FEW: bicraft_env::seams::Seam = crate::preview::seam("batch::callers::FEW", 1 << 16, 4);

/// Rows between two looks at what a growing column holds.
const HOLD_EVERY: usize = crate::preview::limit(1 << 16, 256);

#[cfg(test)]
impl RowValues {
    /// Those given, one a row.
    pub(in super::super) fn of(values: &[Result<V, Wrong>]) -> RowValues {
        RowValues {
            column: given(values),
            n: values.len(),
        }
    }
}

#[cfg(test)]
impl InCells {
    /// Those given, the `n` of each item.
    pub(in super::super) fn of(items: &[Values], n: usize) -> InCells {
        InCells {
            columns: items.iter().map(|of| given(of)).collect(),
            n,
        }
    }
}

#[cfg(test)]
fn given(values: &[Result<V, Wrong>]) -> Column {
    super::cols::built(values.len(), |i| values.get(i).cloned().unwrap_or(Ok(V::Blank)))
}

impl RowValues {
    /// The value of each row, or the error it is.
    pub(in super::super) fn iter(&self) -> impl Iterator<Item = Result<Cow<'_, V>, Wrong>> + '_ {
        (0..self.n).map(|i| self.column.read(i))
    }

    /// The first row whose value is an error.
    fn first_error(&self) -> Option<(usize, Wrong)> {
        self.column.err.as_ref()?;
        self.iter().enumerate().find_map(|(i, v)| v.err().map(|e| (i, e)))
    }

    /// `f` of each row, asked once for each value that is held once; the first row it fails for, and why.
    pub(in super::super) fn each<T: Copy>(
        &self,
        mut f: impl FnMut(&V) -> Result<T, Fail>,
    ) -> Result<Vec<T>, (usize, Fail)> {
        if self.column.err.is_none()
            && let Data::Coded(dict, codes) = &self.column.data
        {
            let mut known: Vec<Option<T>> = vec![None; dict.len()];
            let rows = codes.iter().enumerate().take(self.n).map(|(i, code)| {
                if let Some(Some(t)) = known.get(*code as usize) {
                    return Ok(*t);
                }
                let t = f(&dict.get(*code)).map_err(|e| (i, e))?;
                if let Some(k) = known.get_mut(*code as usize) {
                    *k = Some(t);
                }
                Ok(t)
            });
            return rows.collect();
        }
        let rows = self.iter().enumerate();
        rows.map(|(i, v)| {
            v.map_err(|e| Fail::clone(&e))
                .and_then(|v| f(&v))
                .map_err(|e| (i, e))
        })
        .collect()
    }

    /// The values as a stored column holds them, equal texts spelled one way (`keys`); the first row that
    /// has none, and why. What the column takes as it grows is reserved in `pool`. `ty`: that of the column they go to: where
    /// it is of decimal numbers, whole ones and amounts among them are numbered as such, which a column of several kinds of
    /// values, held as cells, would take ten times as long to be.
    pub(in super::super) fn into_coded(
        self,
        keys: &TextStorage,
        pool: &'static bicraft_mem::Pool,
        ty: Option<DataType>,
    ) -> Result<CodedColumn, String> {
        let said = |row: usize, f: Fail| format!("row {}: {}", row.saturating_add(1), f.told());
        if let Some((row, e)) = self.first_error() {
            return Err(said(row, Fail::clone(&e)));
        }
        bicraft_env::timings::mark("computed column: values made");
        let mut held = pool.empty(bicraft_mem::Class::Io);
        let rows = self.n;
        let mut hold = |bytes: usize| -> Result<(), String> {
            let more = bytes.saturating_sub(held.bytes());
            held.grow(more, None, &mut |_| 0).map_err(|e| {
                let bytes = bicraft_mem::size_text(bytes);
                format!("its {rows} values need about {bytes} of memory, {e}")
            })?;
            // (beside the columns it is made from, which are not counted here)
            bicraft_mem::fits_in_fact(bytes / 2)
                .map_err(|e| format!("its {rows} values do not fit in memory: {e}"))
        };
        let mut made = match self.column.data {
            Data::Coded(dict, codes) if dict.len() <= FEW.get().max(self.n / 4) => {
                hold(
                    dict.len()
                        .saturating_mul(size_of::<CellValue>().saturating_mul(2)),
                )?;
                // the values in the order the rows meet them
                let mut places: Vec<u32> = vec![u32::MAX; dict.len()];
                let mut met: Vec<CellValue> = Vec::new();
                let mut codes = Arc::try_unwrap(codes).unwrap_or_else(|held| held.to_vec());
                codes.truncate(self.n);
                for (row, code) in codes.iter_mut().enumerate() {
                    let Some(place) = places.get_mut(*code as usize) else {
                        *code = 0;
                        continue;
                    };
                    if *place == u32::MAX {
                        *place = match dict.get(*code).stored().map_err(|f| said(row, f))? {
                            CellValue::Null => 0,
                            v => {
                                met.push(v);
                                u32::try_from(met.len()).map_err(|_| "too many values".to_string())?
                            }
                        };
                    }
                    *code = *place;
                }
                CodedColumn::from_codes(met, codes).map_err(|e| e.to_string())?
            }
            data => {
                let column = Column::of(data);
                // (numbers are decoded together, texts read where they are)
                let (texts, other) = match &column.data {
                    Data::Coded(dict, codes) if dict.of_texts() => (Some((dict, codes)), None),
                    Data::Coded(dict, codes) => (None, Some((dict.all(), codes))),
                    _ => (None, None),
                };
                let mut out = ComputedRows::new(pool);
                for row in 0..self.n {
                    if row % HOLD_EVERY == 0 && pool.limit().is_some() {
                        hold(out.heap_bytes())?;
                    }
                    let code = |codes: &[u32]| codes.get(row).copied().unwrap_or(0);
                    if let Some((dict, codes)) = texts {
                        match dict.text(code(codes)) {
                            Some(t) => out.push(CellRef::Text(&t))?,
                            None => out.push(dict.get(code(codes)).held().map_err(|f| said(row, f))?)?,
                        }
                        continue;
                    }
                    let v = match other {
                        Some((values, codes)) => values.get(code(codes) as usize),
                        None => column.get(row),
                    };
                    let v = v.held().map_err(|f| said(row, f))?;
                    out.push(match ty {
                        Some(t @ DataType::Double) => crate::pbix_struct::normalize(v, t),
                        _ => v,
                    })?;
                }
                out.finish()?
            }
        };
        // (many numbers of one kind: none is spelled, nor held as another)
        if made.numbers().is_none() && made.pool().is_none() {
            hold(made.heap_bytes().saturating_mul(3))?;
            made = made
                .map_distinct(|d| {
                    let mut d = d.to_vec();
                    whole::one_kind(&mut d);
                    d
                })
                .map_err(|e| e.to_string())?;
        }
        // equal texts spelled one way
        let mut made = made.canonicalize(keys).map_err(|e| e.to_string())?;
        made.shrink_to_fit();
        bicraft_env::timings::mark("computed column: coded");
        Ok(made)
    }
}

/// The values of some items in `n` cells, held as the operators made them: a number takes nine bytes, and a text that
/// is the same in every cell is held once.
pub(in super::super) struct InCells {
    columns: Vec<Column>,
    n: usize,
}

impl InCells {
    /// The value of the item `k` in the cell `i`.
    pub(in super::super) fn at(&self, k: usize, i: usize) -> Option<Result<V, Fail>> {
        let c = self.columns.get(k).filter(|_| i < self.n)?;
        Some(match c.read(i) {
            Ok(v) => Ok(v.into_owned()),
            Err(e) => Err(Fail::clone(&e)),
        })
    }

    /// The values of the item `k` as a visual's rows hold them, blank where there is an error.
    pub(in super::super) fn cells(&self, k: usize) -> Option<Cells> {
        let c = self.columns.get(k)?;
        let value = |i: usize| c.read(i).map_or(Shown::Blank, |v| v.into_owned().out());
        let (n, failed) = (self.n, c.err.is_some());
        Some(match &c.data {
            Data::Const(v) if !failed => coded(n, 1, |_| 0, |_| v.clone().out()),
            Data::Coded(d, codes) if !failed && d.of_texts() => {
                let code = |i: usize| codes.get(i).copied().unwrap_or(0);
                coded(n, d.len(), code, |c| d.get(c).into_owned().out())
            }
            _ => column((0..n).map(value)),
        })
    }

    /// Whether the item `k` has a value that is neither a text nor a blank.
    pub(in super::super) fn has_others(&self, k: usize) -> bool {
        let text = |v: &V| matches!(v, V::Blank | V::Text(_));
        match self.columns.get(k) {
            Some(c) if matches!(&c.data, Data::Coded(d, _) if d.of_texts()) => false,
            Some(c) => (0..self.n).any(|i| !text(&c.get(i))),
            None => false,
        }
    }

    /// The first cell in which the item `k` has an error.
    pub(in super::super) fn first_error(&self, k: usize) -> Option<usize> {
        let of = self.columns.get(k)?.err.as_ref()?;
        (0..self.n).find(|i| of.get(*i).is_some())
    }

    /// Whether one of the items has a value, in each cell; `None`: in all of them.
    pub(in super::super) fn shown(&self) -> Option<Vec<bool>> {
        let columns: Vec<&Column> = self.columns.iter().collect();
        match some_value(&columns, self.n)?.data {
            Data::Flags(shown) => Some(Arc::unwrap_or_clone(shown)),
            _ => None,
        }
    }
}

impl Engine<'_, '_> {
    /// `f`, a question of its own; what is noted of types is noted again by whoever comes next.
    fn planned_alone<R>(&mut self, f: impl FnOnce(&mut Self) -> Out<R>) -> Result<R, Fail> {
        let from = std::time::Instant::now();
        let (types, defined) = (self.type_tables.len(), self.type_defined);
        let outer = self.outer.child();
        let r = self.in_time(f);
        self.type_tables.truncate(types);
        self.type_defined = defined;
        self.measure_types.clear();
        self.var_types.clear();
        self.outer = outer;
        match r {
            Ok(r) => {
                told(None, from);
                Ok(r)
            }
            Err(stop) => Err(self.stopped(stop, from)),
        }
    }

    /// The table `e` without a filter.
    pub(in super::super) fn table_by_plan(&mut self, e: &Expr) -> Result<Tab, Fail> {
        #[cfg(test)]
        if self.is_judge() {
            return self.judged_table(e);
        }
        self.planned_alone(|eng| match eng.answered(&[], &[Asked::table(e)])? {
            Ok(mut made) => match made.pop() {
                Some(made) => Ok(made.map(|m| m.tab)),
                None => refuse("a table without rows"),
            },
            Err((_, f)) => Ok(Err(f)),
        })?
    }

    /// The columns of the table expression `e` under no filter, each as the plan made it, to be stored.
    pub(in super::super) fn stored_by_plan(&mut self, e: &Expr) -> Result<(Vec<TCol>, Vec<RowValues>), Fail> {
        #[cfg(test)]
        if self.is_judge() {
            let tab = self.judged_table(e)?;
            let cols = self.tab_cols(&tab);
            let values = |(i, _): (usize, &TCol)| {
                let values: Values = self.tab_column(&tab, i)?.into_iter().map(Ok).collect();
                Ok(RowValues::of(&values))
            };
            let values = cols.iter().enumerate().map(values).collect::<Result<_, Fail>>()?;
            return Ok((cols, values));
        }
        self.planned_alone(|eng| {
            let asked = Asked {
                stored: true,
                ..Asked::table(e)
            };
            match eng.answered(&[], &[asked])? {
                Ok(mut made) => match made.pop() {
                    Some(Ok(made)) => {
                        let (columns, n) = made.stored;
                        let values = columns.into_iter().map(|column| RowValues { column, n });
                        Ok(Ok((eng.tab_cols(&made.tab), values.collect())))
                    }
                    Some(Err(f)) => Ok(Err(f)),
                    None => refuse("a table without rows"),
                },
                Err((_, f)) => Ok(Err(f)),
            }
        })?
    }

    /// The value of `e` in each of the rows `rows` of the table `t` (`None`: in every one), nothing filtering.
    pub(in super::super) fn rows_by_plan(
        &mut self,
        t: TabId,
        e: &Expr,
        rows: Option<&[u32]>,
    ) -> Result<RowValues, Fail> {
        #[cfg(test)]
        if self.is_judge() {
            return self.judged_rows(t, e, rows);
        }
        self.planned_alone(|eng| {
            let n = match rows {
                Some(rows) => rows.len(),
                None => eng.rows(t)?,
            };
            let rows = rows.map(|r| Arc::new(r.to_vec()));
            let made = eng.columns(
                |p| Ok(vec![p.in_rows_of(t, e)?]),
                |run, top, xs| match xs.as_slice() {
                    [(own, x)] => Ok(vec![run.in_rows_of(t, (n, rows), *own, x, top)?]),
                    _ => refuse("an expression that is not there"),
                },
            )?;
            let column = made.into_iter().next();
            let column = column.unwrap_or_else(|| Column::constant(V::Blank));
            Ok(RowValues { column, n })
        })
    }

    /// The column of `e` in every row of the table `t`, nothing filtering, each of its values made once: `values` says how
    /// the different ones, in the order the rows meet them, are stored. `None`: it is made of the values of the rows,
    /// which say the errors too.
    pub(in super::super) fn column_by_plan(
        &mut self,
        t: TabId,
        e: &Expr,
        values: impl FnOnce(Vec<CellValue>) -> Vec<CellValue>,
    ) -> Option<Result<ColData, Fail>> {
        #[cfg(test)]
        if self.is_judge() {
            return None;
        }
        let mut coded = None;
        let made = self.planned_alone(|eng| {
            let n = eng.rows(t)?;
            eng.columns(
                |p| Ok(vec![p.in_rows_of(t, e)?]),
                |run, top, xs| {
                    if let [(own, x)] = xs.as_slice() {
                        coded = run.numbered_rows(t, *own, x, top)?;
                        if coded.is_none() {
                            let made = run.in_rows_of(t, (n, None), *own, x, top)?;
                            coded = super::numbered(&made, n, &run.known().keys);
                        }
                    }
                    Ok(Vec::new())
                },
            )
        });
        if let Err(f) = made {
            return Some(Err(f));
        }
        let (dict, codes) = coded?;
        if let Some(texts) = super::texts_in_order(&dict, &codes) {
            return Some(Ok(ColData::of_codes(Arc::unwrap_or_clone(codes), texts)));
        }
        Some(
            super::met(&dict, &codes)
                .and_then(|(met, place)| ColData::from_met(values(met), codes, &place).map_err(Fail::Miss)),
        )
    }

    /// The values of `items` in the cells `combos` of the columns `groups`, under `base`.
    pub(in super::super) fn cells_by_plan(
        &mut self,
        items: &[Item],
        base: &FCtx,
        groups: &[ColId],
        combos: &Combos,
    ) -> Result<Vec<Values>, Fail> {
        let made = self.held_by_plan(items, base, groups, combos)?;
        Ok(made.columns.iter().map(|c| values(c, made.n)).collect())
    }

    /// [`Engine::cells_by_plan`], the values held as they were made.
    pub(in super::super) fn held_by_plan(
        &mut self,
        items: &[Item],
        base: &FCtx,
        groups: &[ColId],
        combos: &Combos,
    ) -> Result<InCells, Fail> {
        #[cfg(test)]
        if self.is_judge() {
            return self.judged_cells(items, base, groups, combos);
        }
        self.planned_alone(|eng| {
            let columns = eng.columns(
                |p| items.iter().map(|i| Ok((0, p.item(i)?))).collect(),
                |run, top, xs| {
                    let xs: Vec<&X> = xs.iter().map(|(_, x)| x).collect();
                    run.in_cells(&xs, (base.child(), true), groups, combos, top)
                },
            )?;
            Ok(InCells {
                columns,
                n: combos.len(),
            })
        })
    }

    /// [`Engine::held_by_plan`] in the cells of each of `levels`, the finest first, up to one after the first that is not answered.
    /// Each is given the work and the time that one visual is.
    pub(in super::super) fn levels_by_plan(
        &mut self,
        items: &[Item],
        base: &FCtx,
        levels: &[(Vec<ColId>, Combos)],
    ) -> Result<Vec<InCells>, Fail> {
        self.planned_alone(|eng| {
            let mut out: Vec<InCells> = Vec::with_capacity(levels.len());
            let (mut work, mut start) = (eng.work, eng.start);
            eng.columns(
                |p| items.iter().map(|i| Ok((0, p.item(i)?))).collect(),
                |run, top, xs| {
                    let xs: Vec<&X> = xs.iter().map(|(_, x)| x).collect();
                    run.in_levels(&xs, base, levels, top, |eng, i, made| {
                        let n = levels.get(i).map_or(0, |(_, cells)| cells.len());
                        let made = match made {
                            Err(e) if i == 0 => return Err(e),
                            // (it is asked by itself, and told why)
                            Err(_) => return Ok(false),
                            Ok(made) => made,
                        };
                        out.push(InCells { columns: made, n });
                        if i == 0 {
                            (work, start) = (eng.work, eng.start);
                        } else {
                            // (the time the levels took is none of the first's)
                            start = start.checked_add(eng.start.elapsed()).unwrap_or(start);
                        }
                        (eng.work, eng.start) = (0, std::time::Instant::now());
                        Ok(true)
                    })?;
                    Ok(Vec::new())
                },
            )?;
            (eng.work, eng.start) = (work, start);
            Ok(out)
        })
    }

    /// The value of `e` in the row of `t` that the rows of other tables without a match lead to: blank in every column.
    pub(in super::super) fn blank_row_by_plan(&mut self, t: TabId, e: &Expr) -> Result<V, Fail> {
        #[cfg(test)]
        if self.is_judge() {
            let cols = self.value_cols(t).into_iter().map(TCol::of).collect::<Vec<_>>();
            let blank = vec![V::Blank; cols.len()];
            return self.judged_row(cols, blank, e);
        }
        let made = self.planned_alone(|eng| {
            let cols: Vec<TCol> = eng.value_cols(t).into_iter().map(TCol::of).collect();
            let rel = run::Rel {
                n: 1,
                cols: cols.iter().map(|_| Column::constant(V::Blank)).collect(),
                model: None,
            };
            let made = eng.columns(
                |p| {
                    let (own, xs) = p.in_rows_with(&cols, &[e])?;
                    Ok(xs.into_iter().map(|x| (own, x)).collect())
                },
                |run, top, xs| {
                    let own = xs.first().map_or(0, |(own, _)| *own);
                    let xs: Vec<X> = xs.into_iter().map(|(_, x)| x).collect();
                    run.in_rows_given(rel, own, &xs, top)
                },
            )?;
            Ok(made.first().map_or_else(Vec::new, |c| values(c, 1)))
        })?;
        let first = made.into_iter().next().unwrap_or(Ok(V::Blank));
        first.map_err(|e| Fail::clone(&e))
    }

    /// The value of `e` in rows of one column, `name`, whose values are `of`, nothing filtering.
    pub(in super::super) fn values_by_plan(
        &mut self,
        e: &Expr,
        name: &str,
        of: Vec<V>,
    ) -> Result<Values, Fail> {
        self.values_in_by_plan(e, &[TCol::named(name, None)], 0, of)
    }

    /// The value of `e` in rows of the columns `cols`, all of them blank but the one at `at`, whose values are `of`; nothing
    /// filters.
    pub(in super::super) fn values_in_by_plan(
        &mut self,
        e: &Expr,
        cols: &[TCol],
        at: usize,
        of: Vec<V>,
    ) -> Result<Values, Fail> {
        #[cfg(test)]
        if self.is_judge() {
            let one = |v: V| {
                let mut vals = vec![V::Blank; cols.len()];
                vals.get_mut(at).into_iter().for_each(|x| *x = v.clone());
                self.judged_row(cols.to_vec(), vals, e)
            };
            return Ok(of.into_iter().map(one).map(|v| v.map_err(Wrong::from)).collect());
        }
        self.planned_alone(|eng| {
            let n = of.len();
            let given = Column::of(super::cols::Data::Vals(Arc::new(of)));
            let column = |i: usize| match i == at {
                true => given.clone(),
                false => Column::constant(V::Blank),
            };
            let rel = run::Rel {
                n,
                cols: (0..cols.len()).map(column).collect(),
                model: None,
            };
            let made = eng.columns(
                |p| {
                    let (own, xs) = p.in_rows_with(cols, &[e])?;
                    Ok(xs.into_iter().map(|x| (own, x)).collect())
                },
                |run, top, xs| {
                    let own = xs.first().map_or(0, |(own, _)| *own);
                    let xs: Vec<X> = xs.into_iter().map(|(_, x)| x).collect();
                    run.in_rows_given(rel, own, &xs, top)
                },
            )?;
            Ok(made.first().map_or_else(Vec::new, |c| values(c, n)))
        })
    }

    /// The value of `e`, a part of an expression over rows that reads none of them, once for all.
    pub(in super::super) fn value_once(&mut self, e: &Expr, s: &Scope) -> Result<V, Fail> {
        #[cfg(test)]
        if self.is_judge() || !s.rc.is_empty() {
            return self.scalar(e, s);
        }
        let made = self.inside_another(s, |eng| {
            let made = eng.columns_in(
                s,
                |p| Ok(vec![(0, p.alone_value(e)?)]),
                |run, at, xs| xs.iter().map(|(_, x)| run.column_of(x, at)).collect(),
            )?;
            let first = |c: &Column| c.read(0).map(std::borrow::Cow::into_owned);
            Ok(made.first().map_or(Ok(V::Blank), first))
        });
        made?.map_err(|e| Fail::clone(&e))
    }

    /// The value of `e` in each of the rows `rows` of `t` under the scope `s`, for a part of an expression over them.
    pub(in super::super) fn part_by_plan(
        &mut self,
        t: TabId,
        rows: &[u32],
        e: &Expr,
        s: &Scope,
    ) -> Result<Values, Fail> {
        #[cfg(test)]
        if self.is_judge() || !s.rc.is_empty() {
            return self.judged_part(t, rows, e, s);
        }
        self.inside_another(s, |eng| {
            let n = rows.len();
            let rows = Arc::new(rows.to_vec());
            let made = eng.columns_in(
                s,
                |p| Ok(vec![p.in_rows_of(t, e)?]),
                |run, at, xs| match xs.as_slice() {
                    [(own, x)] => Ok(vec![run.in_rows_of(t, (n, Some(rows)), *own, x, at)?]),
                    _ => refuse("an expression that is not there"),
                },
            )?;
            Ok(made.first().map_or_else(Vec::new, |c| values(c, n)))
        })
    }

    /// [`Engine::part_by_plan`]: the values, or the first error among them.
    pub(in super::super) fn values_there(
        &mut self,
        t: TabId,
        rows: Vec<u32>,
        e: &Expr,
        s: &Scope,
    ) -> Result<Vec<V>, Fail> {
        let made = self.part_by_plan(t, &rows, e, s)?.into_iter();
        made.map(|v| v.map_err(|e| Fail::clone(&e))).collect()
    }

    /// The value of `e` in the cells `combos` of the columns `groups`, under the filters and the variables of `s`.
    pub(in super::super) fn in_cells_by_plan(
        &mut self,
        e: &Expr,
        s: &Scope,
        groups: &[ColId],
        combos: &Combos,
    ) -> Result<Values, Fail> {
        self.inside_another(s, |eng| {
            let made = eng.columns_in(
                s,
                |p| Ok(vec![(0, p.alone_value(e)?)]),
                |run, at, xs| {
                    let xs: Vec<&X> = xs.iter().map(|(_, x)| x).collect();
                    run.in_cells(&xs, (s.fc.child(), false), groups, combos, at)
                },
            )?;
            Ok(made.first().map_or_else(Vec::new, |c| values(c, combos.len())))
        })
    }

    /// The filters that the filter arguments of `CALCULATE`, `args`, make of those of `s`, where the rows of `t` are to be read
    /// under them; `None`: they are no list of filters.
    pub(in super::super) fn context_by_plan(
        &mut self,
        args: &[Option<Expr>],
        t: TabId,
        s: &Scope,
    ) -> Result<Option<FCtx>, Fail> {
        let made = self.contexts_by_plan(args, t, s, std::slice::from_ref(s.fc))?;
        Ok(made.and_then(|all| all.into_iter().next()))
    }

    /// [`Engine::context_by_plan`] for each of `under` in the place of the filters of `s`, translated once: they differ by their
    /// filters alone. `None`: one of them is no list of filters.
    pub(in super::super) fn contexts_by_plan(
        &mut self,
        args: &[Option<Expr>],
        t: TabId,
        s: &Scope,
        under: &[FCtx],
    ) -> Result<Option<Vec<FCtx>>, Fail> {
        #[cfg(test)]
        if self.is_judge() {
            let one = |fc| self.calc_ctx(args, &Scope { fc, ..*s });
            return under.iter().map(one).collect::<Result<_, _>>().map(Some);
        }
        let Some(home) = self.tabs.get(t).map(|t| t.name.clone()) else {
            return super::super::internal();
        };
        let span = args.iter().flatten().next().map(Expr::span).unwrap_or_default();
        let call = |name: &str, args: Vec<Option<Expr>>| Expr::Call {
            name: name.to_string(),
            name_span: span,
            args,
            span,
        };
        let home = Expr::Name {
            name: home,
            quoted: true,
            span,
        };
        let mut all = vec![Some(call("COUNTROWS", vec![Some(home)]))];
        all.extend(args.iter().skip(1).cloned());
        let e = call("CALCULATE", all);
        let mut made = Vec::with_capacity(under.len());
        self.inside_another(s, |eng| {
            eng.columns_in(
                s,
                |p| Ok(vec![(0, p.alone_value(&e)?)]),
                |run, _, xs| {
                    for (fc, (_, x)) in under.iter().flat_map(|fc| xs.iter().map(move |x| (fc, x))) {
                        let at = run.under_filters(fc);
                        match run.filters_of(x, &at)? {
                            Some(fc) => made.push(fc),
                            None => break,
                        }
                    }
                    Ok(Vec::new())
                },
            )
        })?;
        Ok((made.len() == under.len()).then_some(made))
    }

    /// `f`, a question of its own within another, no row around it: what is noted for that one stays.
    fn inside_another<R>(&mut self, s: &Scope, f: impl FnOnce(&mut Self) -> Out<R>) -> Result<R, Fail> {
        if !s.rc.is_empty() {
            return super::super::internal();
        }
        let noted = (self.type_tables.clone(), self.type_defined);
        let types = (
            std::mem::take(&mut self.measure_types),
            std::mem::take(&mut self.var_types),
        );
        let outer = self.outer.child();
        let r = f(self);
        (self.type_tables, self.type_defined) = noted;
        (self.measure_types, self.var_types) = types;
        self.outer = outer;
        match r {
            Ok(r) => Ok(r),
            Err(Stop::Failed(f)) => Err(f),
            Err(Stop::Refused(why)) => Err(Fail::Unsupported(why.to_string())),
        }
    }

    /// Expressions translated by `plan`, each with the rows it is over, and computed by `compute`.
    fn columns(
        &mut self,
        plan: impl FnOnce(&mut Planner<'_, '_, '_>) -> Out<Vec<(usize, X)>>,
        compute: impl FnOnce(&mut run::Run<'_, '_, '_>, &Rc<run::Frame>, Vec<(usize, X)>) -> Out<Vec<Column>>,
    ) -> Out<Vec<Column>> {
        let (fc, env) = (FCtx::default(), Env::new());
        let nothing = Scope {
            fc: &fc,
            rc: &[],
            env: &env,
        };
        self.columns_in(&nothing, plan, compute)
    }

    /// [`Engine::columns`] under the filters and the variables of `s`.
    fn columns_in(
        &mut self,
        s: &Scope,
        plan: impl FnOnce(&mut Planner<'_, '_, '_>) -> Out<Vec<(usize, X)>>,
        compute: impl FnOnce(&mut run::Run<'_, '_, '_>, &Rc<run::Frame>, Vec<(usize, X)>) -> Out<Vec<Column>>,
    ) -> Out<Vec<Column>> {
        let known = self.known();
        // (where rows or groups are around, what `ALLSELECTED` goes back to is told beside the filters)
        if let Some(back) = &s.fc.back {
            self.shown_under(back);
        }
        let mut planner = Planner::new(self, known.clone(), s.env.clone());
        let around =
            s.fc.filters
                .iter()
                .chain(s.fc.back.iter().flat_map(|b| &b.filters));
        planner.sees_pairs(around.into_iter().any(|f| f.cols.len() > 1));
        let tables = planner.take_vars(s.env)?;
        let xs = plan(&mut planner)?;
        let items = planner.finish()?;
        let iterated = (std::mem::take(&mut planner.iterated), planner.goes_back);
        let slots = planner.made_of();
        let mut run = run::Run::new(self, known, s.env.clone(), slots, Rc::new(items), iterated);
        xs.iter().try_for_each(|(_, x)| run.foresee_value(x))?;
        let top = run.top();
        for (slot, bound) in tables {
            run.define(slot, bound, false, &top)?;
        }
        run.under_relationships(s.fc);
        let at = run.under_filters(s.fc);
        compute(&mut run, &at, xs)
    }
}

/// The `n` values of a column.
pub(super) fn values(c: &Column, n: usize) -> Values {
    let part = |t: usize| -> Values {
        let from = t.saturating_mul(TASK.get());
        (from..from.saturating_add(TASK.get()).min(n))
            .map(|i| c.read(i).map(std::borrow::Cow::into_owned))
            .collect()
    };
    let tasks = n.div_ceil(TASK.get());
    let made = match tasks > 1 {
        true => bicraft_scan::pool::map(tasks, part),
        false => None,
    };
    let Some(parts) = made else {
        return (0..tasks).flat_map(part).collect();
    };
    let mut all = Vec::with_capacity(n);
    parts.into_iter().for_each(|p| all.extend(p));
    all
}
