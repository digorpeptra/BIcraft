//! Rows of a table as filters in the plan by blocks (`docs/dev/engine.md`, "Rows as filters"): a row filters its
//! table and
//! each table it leads to, by the key of each; where a table has no key, its rows are held as they are, and what reads the table
//! starts from them.
//!
//! Role: evaluate dax-expression filter

use super::super::super::{Dir, RelOverride};
use super::lists::Among;
use super::*;

/// Rows of a table without a key that each row of a frame keeps.
#[derive(Clone)]
pub(super) struct Rowed {
    pub(super) table: TabId,
    pub(super) cols: Rc<HashSet<ColId>>,
    pub(super) at: Rc<Frame>,
    pub(super) of: Arc<Vec<u32>>,
    pub(super) lists: Rc<Lists>,
    pub(super) from: Origin,
}

/// The parts of a filter context that depend on the row.
pub(super) type Parts<'f> = (
    &'f mut Vec<By>,
    &'f mut Vec<When>,
    &'f mut Vec<Among>,
    &'f mut Vec<Rowed>,
);

/// Which rows a filter was made of: where these rows are read, the filters on the tables they lead to say nothing more.
#[derive(Clone)]
pub(super) struct Origin {
    /// The rows, by a number of their own: several where filters met.
    made: Rc<[usize]>,
    /// Their table; those of each where rows of several tables met.
    pub(super) tables: Rc<[TabId]>,
    /// Whether something else met them, so that the filter says more than they do.
    more: bool,
    /// The relationships turned on or off where they led to the other tables: by others they lead elsewhere (G1082).
    rels: Rc<[RelOverride]>,
}

impl Origin {
    /// For a filter on the rows of `t`: the number of the rows it is made of, and whether they are rows of `t` themselves.
    /// `None`: of several, or it says more of another table than they do.
    pub(super) fn told(&self, t: TabId) -> Option<(usize, bool)> {
        match (&*self.made, &*self.tables) {
            ([made], [table]) if *table == t || !self.more => Some((*made, *table == t)),
            _ => None,
        }
    }

    /// The relationships turned on or off where the filter was made.
    pub(super) fn rels(&self) -> &[RelOverride] {
        &self.rels
    }

    /// The same rows, of which some are left out.
    pub(super) fn less(self) -> Origin {
        Origin { more: true, ..self }
    }

    /// What two filters that meet were made of: rows still where one of them was, which go on leading where they did.
    pub(super) fn met(a: Option<Origin>, b: Option<Origin>) -> Option<Origin> {
        match (a, b) {
            (Some(a), Some(b)) => Some(Origin {
                made: a.made.iter().chain(b.made.iter()).copied().collect(),
                tables: (a.tables.iter())
                    .chain(b.tables.iter().filter(|t| !a.tables.contains(t)))
                    .copied()
                    .collect(),
                more: a.more || b.more,
                rels: a.rels,
            }),
            (a, b) => a.or(b).map(Origin::less),
        }
    }
}

impl Ctx {
    /// The same filters, to be changed.
    pub(super) fn child(&self) -> Ctx {
        Ctx {
            base: self.base.child(),
            by: self.by.clone(),
            when: self.when.clone(),
            among: self.among.clone(),
            rowed: self.rowed.clone(),
            links: self.links.clone(),
            scope: Rc::clone(&self.scope),
        }
    }

    /// The filters that are the same for every row.
    pub(super) fn common(&self) -> Ctx {
        Ctx {
            by: Vec::new(),
            when: Vec::new(),
            among: Vec::new(),
            rowed: Vec::new(),
            ..self.child()
        }
    }

    /// Whether what depends on the row is one value for each column.
    pub(super) fn by_value(&self) -> bool {
        self.when.is_empty() && self.among.is_empty() && self.rowed.is_empty()
    }

    /// Whether no filter depends on the row.
    pub(super) fn alike(&self) -> bool {
        self.by.is_empty() && self.by_value()
    }

    /// Whether a filter on `col` made of the rows `from` says nothing of the rows of a table: their own table's filter, which
    /// is there still, reaches it too. `reach`: the tables whose filters reach `home`.
    pub(super) fn implied(
        &self,
        eng: &Engine<'_, '_>,
        from: Option<&Origin>,
        col: ColId,
        (home, reach): (TabId, &[bool]),
    ) -> bool {
        let reaches = |t: TabId| t == home || reach.get(t) == Some(&true);
        let Some(from) = from.filter(|o| !o.more) else {
            return false;
        };
        let [table] = *from.tables else { return false };
        if !reaches(table) {
            return false;
        }
        // (under another relationship the filters on what the rows led to say more than these)
        if self.leads_elsewhere(eng, table) {
            return false;
        }
        let own = |c: ColId| eng.col_table(c).is_ok_and(|t| t == table);
        let there = |made: &usize| {
            let of = |o: &Origin| o.made.contains(made);
            self.rowed.iter().any(|r| of(&r.from))
                || self
                    .by
                    .iter()
                    .any(|b| b.from.as_ref().is_some_and(of) && own(b.col))
                || self
                    .among
                    .iter()
                    .any(|a| a.from.as_ref().is_some_and(of) && own(a.col))
        };
        !own(col) && from.made.iter().all(there)
    }

    /// Whether the relationships in use here may lead the rows of `table` to others than those the model's own lead them to.
    pub(super) fn leads_elsewhere(&self, eng: &Engine<'_, '_>, table: TabId) -> bool {
        let turned = |d: TabId, by: usize| {
            let on = |r: &usize| *r != by && eng.rels.get(*r).is_some_and(|r| r.to_t == d || r.from_t == d);
            eng.has_sibling(by) || self.base.rels.iter().any(|o| on(&o.rel))
        };
        !self.base.rels.is_empty()
            && (eng.expanded(table).into_iter()).any(|(d, how)| how.is_some_and(|(r, _)| turned(d, r)))
    }

    /// The columns with a value for each row that say something of the rows of `home`.
    pub(super) fn telling(&self, eng: &Engine<'_, '_>, home: TabId, reach: &[bool]) -> Vec<&By> {
        let told = |b: &&By| !self.implied(eng, b.from.as_ref(), b.col, (home, reach));
        self.by.iter().filter(told).collect()
    }
}

/// The parts of a filter that `one`, made of `had` when it is, and `new` make together.
pub(super) fn made_of(had: Option<&Rc<Vec<Part>>>, one: Part, new: Part) -> MadeOf {
    let mut all = had.map_or_else(|| vec![one], |had| had.to_vec());
    all.push(new);
    Some(Rc::new(all))
}

/// What is left of the columns `all` of a filter without `gone`; `None`: all of them.
fn left(all: &HashSet<ColId>, gone: &HashSet<ColId>) -> Option<HashSet<ColId>> {
    let stay: HashSet<ColId> = all.difference(gone).copied().collect();
    (stay.len() != all.len()).then_some(stay)
}

/// Why filters that met are not told apart.
const MET: &str = "a filter made of several of which a column is removed";

/// Ways by which rows without a key filter another table that are followed together.
const WAYS: usize = 8;

/// Kinds of rows without a match that are followed one by one.
const KINDS: Seam = Seam::new("batch::rows::KINDS", 16);

/// Rows that lead to no row of a table, or to several ([`Run::unmatched`]).
struct Unmatched {
    /// The kind of each row ([`NONE`]: it leads to one row of each table).
    of: Vec<u32>,
    /// What each kind leads to: codes of the column that tells the rows of a table.
    leads: Vec<HashMap<TabId, Vec<u32>>>,
}

impl Unmatched {
    /// How many codes [`Unmatched::told`] gives.
    fn size(&self, d: TabId) -> usize {
        let of = |k: &u32| {
            self.leads
                .get(*k as usize)
                .and_then(|to| to.get(&d))
                .map_or(1, Vec::len)
        };
        self.of.iter().map(of).fold(0usize, usize::saturating_add)
    }

    /// The codes of `d` that the rows lead to, where `codes` has the one of each that is not a blank, and the cells they are in.
    fn told(&self, d: TabId, codes: &[u32], cell: &Map) -> (Option<Codes>, Map) {
        let (mut all, mut cells) = (Vec::with_capacity(codes.len()), Vec::new());
        for (i, (code, kind)) in codes.iter().zip(&self.of).enumerate() {
            let kind = self.leads.get(*kind as usize).filter(|_| *code == 0);
            match kind.and_then(|to| to.get(&d)) {
                None => all.push(*code),
                Some(to) => all.extend_from_slice(to),
            }
            if let Some(cell) = cell {
                cells.resize(all.len(), cell.get(i).copied().unwrap_or(0));
            }
        }
        (Some(Arc::new(all)), cell.as_ref().map(|_| Arc::new(cells)))
    }
}

impl Run<'_, '_, '_> {
    /// Takes the filters on `gone` away.
    pub(super) fn without(&mut self, gone: &HashSet<ColId>, (by, tests, among, rowed): Parts<'_>) -> Out<()> {
        // (the number of a row is no filter of its own: it goes with the values of the row)
        let values = |stay: &HashSet<ColId>| {
            let numbers = |c: &ColId| self.eng.cols.get(*c).is_some_and(|i| i.row_number);
            // (nor is the column that is being computed for that row)
            !stay.iter().all(|c| numbers(c) || self.eng.filled_now(*c))
        };
        let nothing = |cols: &HashSet<ColId>| left(cols, gone).is_some_and(|stay| !values(&stay));
        by.retain(|b| !b.cols.as_deref().is_some_and(nothing));
        among.retain(|a| !nothing(&a.cols));
        rowed.retain(|r| !nothing(&r.cols));
        *by = self.left_of(std::mem::take(by), gone)?;
        tests.retain(|w| !gone.contains(&w.col));
        for mut a in std::mem::take(among) {
            match left(&a.cols, gone) {
                None => among.push(a),
                Some(_) if a.parts.is_some() => return refuse(MET),
                Some(stay) => {
                    if !stay.contains(&a.col) {
                        a = self.lists_without(a, &stay)?;
                    }
                    a.cols = Rc::new(stay);
                    among.push(a);
                }
            }
        }
        for mut r in std::mem::take(rowed) {
            match left(&r.cols, gone) {
                None => rowed.push(r),
                Some(stay) => {
                    let had = r.lists.1.len();
                    r.lists = Rc::new(self.rows_without(r.table, &r.lists, &stay)?);
                    // (more rows than those it was made of: what these lead to is said by its own filters)
                    if r.lists.1.len() != had {
                        r.from = self.origin(r.table, r.from.rels());
                    }
                    r.cols = Rc::new(stay);
                    rowed.push(r);
                }
            }
        }
        Ok(())
    }

    /// The lists of rows `of` of the table `t`, each with the rows that are the same as one of its own on the columns `stay`.
    fn rows_without(&mut self, t: TabId, of: &Lists, stay: &HashSet<ColId>) -> Out<Lists> {
        let n = self.eng.rows(t)?;
        let mut parts = Vec::with_capacity(stay.len());
        for c in self.eng.value_cols(t).into_iter().filter(|c| stay.contains(c)) {
            if self.eng.filled_now(c) {
                continue;
            }
            parts.push((self.row_codes(c)?, 0));
        }
        self.step(n.saturating_mul(parts.len().max(1)), n.saturating_mul(12))?;
        let g = self.combined(n, &parts)?;
        let count = g.first.len();
        let class = Arc::new(g.of);
        let members = lists(&Some(Arc::clone(&class)), n, count);
        // (the rows that are blank in all these columns, among which the one that stands for those without a match is)
        let blank = |row: &u32| parts.iter().all(|(k, _)| k.get(*row as usize) == Some(&0));
        let blank = g.first.iter().position(blank).map(row_number);
        let (mut first, mut rows) = (vec![0u32], Vec::new());
        let mut met = vec![u32::MAX; count];
        for k in 0..of.0.len().saturating_sub(1) {
            let had = rows.len();
            let mut unmatched = false;
            for r in list(of, k) {
                let own = class.get(*r as usize).copied();
                unmatched |= own.is_none() || own == blank;
                if let Some(c) = own.or(blank)
                    && let Some(seen) = met.get_mut(c as usize).filter(|s| **s != row_number(k))
                {
                    *seen = row_number(k);
                    rows.extend_from_slice(list(&members, c as usize));
                }
            }
            rows.extend(unmatched.then_some(row_number(n)));
            self.step(
                rows.len().saturating_sub(had),
                rows.len().saturating_sub(had).saturating_mul(4),
            )?;
            first.push(row_number(rows.len()));
        }
        Ok((first, rows))
    }

    /// The lists of `a`, by the key of a table that is no more among its columns, each with the rows that are the same as one of
    /// its own on the columns `stay`.
    pub(super) fn lists_without(&mut self, a: Among, stay: &HashSet<ColId>) -> Out<Among> {
        let home = self.eng.col_table(a.col)?;
        let keys = self.row_codes(a.col)?;
        let by_key = lists(&Some(Arc::clone(&keys)), keys.len(), self.dict(a.col)?.len());
        let past = row_number(keys.len());
        let (mut first, mut rows) = (vec![0u32], Vec::new());
        for k in 0..a.lists.len() {
            for code in a.lists.codes(k) {
                rows.extend_from_slice(list(&by_key, code as usize));
                rows.extend((code == 0).then_some(past));
            }
            first.push(row_number(rows.len()));
        }
        self.step(rows.len(), rows.len().saturating_mul(4))?;
        let had = rows.len();
        let more = self.rows_without(home, &(first, rows), stay)?;
        // (more rows than those it was made of: what these lead to is said by its own filters)
        let from = a.from.filter(|_| more.1.len() == had);
        let codes: Vec<u32> = more
            .1
            .iter()
            .map(|r| keys.get(*r as usize).copied().unwrap_or(0))
            .collect();
        let n = codes.len();
        let mut cell = Vec::with_capacity(n);
        for k in 0..a.lists.len() {
            cell.resize(cell.len().saturating_add(list(&more, k).len()), row_number(k));
        }
        let of = Tables {
            rel: Rel { n, ..Rel::none() },
            cell: Some(Arc::new(cell)),
            count: a.lists.len(),
            of: Some(Arc::clone(&a.of)),
            err: None,
            order: Order::Same,
        };
        let cell = of.cell.clone();
        let cols = (a.col, a.cols.as_ref().clone());
        let made = self.listed_codes(cols, Arc::new(codes), &cell, &of, &a.at, from)?;
        Ok(Among {
            of: a.of,
            led: a.led,
            ..made
        })
    }

    /// The values `by` without those on `gone`: a row whose key goes and some of whose other columns stay is a filter on
    /// each of these.
    fn left_of(&mut self, by: Vec<By>, gone: &HashSet<ColId>) -> Out<Vec<By>> {
        let mut out = Vec::with_capacity(by.len());
        for mut b in by {
            let Some(cols) = &b.cols else {
                if !gone.contains(&b.col) {
                    out.push(b);
                }
                continue;
            };
            let stay: HashSet<ColId> = cols.difference(gone).copied().collect();
            if stay.is_empty() {
                continue;
            }
            if b.parts.is_some() && stay.len() != cols.len() {
                return refuse(MET);
            }
            if stay.contains(&b.col) {
                b.cols = Some(Rc::new(stay));
                out.push(b);
                continue;
            }
            // (the number of the row is no filter of its own)
            let home = self.eng.col_table(b.col)?;
            let own = self.eng.value_cols(home);
            // (nor is a column whose values are not there, such as the calculated one these rows are read for)
            let left: Vec<ColId> = own
                .into_iter()
                .filter(|c| stay.contains(c) && self.eng.col(*c).is_ok())
                .collect();
            if left.is_empty() {
                continue;
            }
            // the row that has each code of the key; the blank row has no other
            let keys = self.row_codes(b.col)?;
            let mut rows = vec![u32::MAX; self.dict(b.col)?.len()];
            for (r, k) in keys.iter().enumerate() {
                if let Some(slot) = rows.get_mut(*k as usize) {
                    *slot = row_number(r);
                }
            }
            for c in left {
                let own = self.row_codes(c)?;
                let of_key = gathered(&own, &rows);
                self.step(b.codes.len(), b.codes.len().saturating_mul(4))?;
                out.push(By {
                    col: c,
                    at: Rc::clone(&b.at),
                    codes: Arc::new(gathered(&of_key, &b.codes)),
                    none: b.none.clone(),
                    cols: None,
                    from: None,
                    parts: None,
                });
            }
        }
        Ok(out)
    }

    /// The code of `c` in each of the rows `rows` of `t`, which lead to one.
    pub(super) fn led_once(&mut self, base: &FCtx, t: TabId, c: ColId, rows: &Map) -> Out<Codes> {
        match self.led(base, t, c)? {
            Some(lut) => self.led_at(&lut, c, rows),
            None => refuse("a column that rows do not lead to one value of"),
        }
    }

    /// A number for the rows a filter is made of.
    pub(super) fn origin(&mut self, t: TabId, rels: &[RelOverride]) -> Origin {
        self.origins = self.origins.saturating_add(1);
        Origin {
            made: Rc::new([self.origins]),
            tables: Rc::new([t]),
            more: false,
            rels: rels.into(),
        }
    }

    /// The tables a row of `t` leads to under `base`, itself first, each with the column that tells its rows.
    fn leads_to(&mut self, base: &FCtx, t: TabId) -> Out<Vec<(TabId, Option<ColId>)>> {
        self.leads_but(base, t, &HashSet::new())
    }

    /// [`Run::leads_to`], without the tables `spared`, which are not read.
    fn leads_but(
        &mut self,
        base: &FCtx,
        t: TabId,
        spared: &HashSet<TabId>,
    ) -> Out<Vec<(TabId, Option<ColId>)>> {
        let path = self.eng.expanded_in(base, t);
        let mut out = Vec::with_capacity(path.len());
        for (d, _) in path.into_iter().filter(|(d, _)| !spared.contains(d)) {
            let u = self.eng.unique_col(d)?;
            if d != t && u.is_none() {
                return refuse("rows that lead to a table without a key as a filter");
            }
            out.push((d, u));
        }
        Ok(out)
    }

    /// The row of a table that each row of `f` is, as filters: on it and on the tables it leads to but `spared`.
    pub(super) fn row_filters(
        &mut self,
        rows: Rows,
        t: TabId,
        spared: &HashSet<TabId>,
        f: &Rc<Frame>,
    ) -> Out<(Vec<By>, Option<Rowed>)> {
        let Some((at, rel)) = self.rows.get(rows).cloned().flatten() else {
            return refuse("a row that is not there");
        };
        let Some((_, own)) = &rel.model else {
            return refuse("rows of a table that are not its own as a filter");
        };
        let base = f.ctx.base.child();
        let from = self.origin(t, &base.rels);
        let map = self.map(f, &at)?;
        let (mut out, mut rowed) = (Vec::new(), None);
        for (d, u) in self.leads_but(&base, t, spared)? {
            let Some(u) = u else {
                // (the rows that are the same as this one)
                let (class, lists) = self.same_rows(t)?;
                let of = self.moved(&class, own)?;
                rowed = Some(Rowed {
                    table: t,
                    cols: Rc::new(self.eng.table_cols(t).into_iter().collect()),
                    at: Rc::clone(f),
                    of: self.moved(&of, &map)?,
                    lists,
                    from: from.clone(),
                });
                continue;
            };
            let codes = match d == t {
                true => self.codes_at((t, u), own)?,
                false => self.led_once(&base, t, u, own)?,
            };
            out.push(By {
                col: u,
                at: Rc::clone(f),
                codes: self.moved(&codes, &map)?,
                none: None,
                cols: Some(Rc::new(self.eng.table_cols(d).into_iter().collect())),
                from: Some(from.clone()),
                parts: None,
            });
        }
        Ok((out, rowed))
    }

    /// The rows of `t` that hold the same values, numbered, and those of each number.
    fn same_rows(&mut self, t: TabId) -> Out<(Arc<Vec<u32>>, Rc<Lists>)> {
        if let Some(made) = self.classes.get(&t) {
            return Ok(made.clone());
        }
        let n = self.eng.rows(t)?;
        let mut parts = Vec::new();
        for c in self.eng.value_cols(t) {
            // (but by a column whose values are not there: the calculated one that is being computed is one, and none is
            // computed for it, since rows equal in the others are equal there)
            if !self.eng.not_computed(c) && self.eng.col(c).is_ok() {
                parts.push((self.row_codes(c)?, 0));
            }
        }
        self.step(n.saturating_mul(parts.len()), n.saturating_mul(16))?;
        let g = self.combined(n, &parts)?;
        let of = Arc::new(g.of);
        let made = (Arc::clone(&of), Rc::new(lists(&Some(of), n, g.first.len())));
        self.classes.insert(t, made.clone());
        Ok(made)
    }

    /// The rows of `home` in the tables `t` of `f`, as filters: on it and on the tables they lead to but `spared` ([`Run::spared`]),
    /// by the relationships `rels` (`None`: those in use in `f`).
    pub(super) fn rows_filters(
        &mut self,
        t: &Tables,
        home: TabId,
        spared: &HashSet<TabId>,
        rels: Option<&[RelOverride]>,
        f: &Rc<Frame>,
    ) -> Out<(Vec<Among>, Option<Rowed>)> {
        let Some((_, rows)) = &t.rel.model else {
            return refuse("rows of a table that are not its own as a filter");
        };
        let mut base = f.ctx.base.child();
        if let Some(rels) = rels {
            base.rels = rels.to_vec();
        }
        let from = self.origin(home, &base.rels);
        let odd = match spared.is_empty() {
            true => self.unmatched(&base, home, rows)?,
            false => None,
        };
        let leads = self.leads_but(&base, home, spared)?;
        let (mut lists_of, mut rowed) = (Vec::new(), None);
        for (d, u) in leads {
            let cols: HashSet<ColId> = self.eng.table_cols(d).into_iter().collect();
            let Some(u) = u else {
                let n = t.rel.n;
                self.step(n, n.saturating_mul(12))?;
                let (first, at) = lists(&t.cell, n, t.count);
                let own = match rows {
                    None => at,
                    Some(rows) => gathered(rows, &at),
                };
                rowed = Some(Rowed {
                    table: home,
                    cols: Rc::new(cols),
                    at: Rc::clone(f),
                    of: self.table_of_rows(t, f.n),
                    lists: Rc::new((first, own)),
                    from: from.clone(),
                });
                continue;
            };
            let codes = match d == home {
                true => self.codes_at((home, u), rows)?,
                false => self.led_once(&base, home, u, rows)?,
            };
            let (more, cell) = match &odd {
                Some(odd) if d != home => {
                    let size = odd.size(d);
                    if size > MAX_PAIRS.get() {
                        return refuse(TOO_MANY);
                    }
                    self.step(size, size.saturating_mul(8))?;
                    odd.told(d, &codes, &t.cell)
                }
                _ => (None, t.cell.clone()),
            };
            let codes = more.unwrap_or(codes);
            let mut made = self.listed_codes((u, cols), codes, &cell, t, f, Some(from.clone()))?;
            if d == home {
                made.rows = Some(lists::OwnRows::new(home, rows, t));
            }
            lists_of.push(made);
        }
        Ok((lists_of, rowed))
    }

    /// Whether the rows of `home` lead to others by a one-to-one relationship.
    pub(super) fn paired(&self, base: &FCtx, home: TabId) -> bool {
        let pair = |r: usize| self.eng.rels.get(r).is_some_and(|r| r.from_one && r.to_one);
        let path = self.eng.expanded_in(base, home);
        path.iter().any(|(_, how)| how.is_some_and(|(r, _)| pair(r)))
    }

    /// What the rows `rows` of `home` lead to where it is not one row of each table, by the evaluator's own rule. Across a
    /// one-to-one relationship the blank row of a table stands for the rows without a match of the other as well. `None`: each leads to one row, a missing one to the
    /// blank row.
    fn unmatched(&mut self, base: &FCtx, home: TabId, rows: &Map) -> Out<Option<Unmatched>> {
        if !self.paired(base, home) {
            return Ok(None);
        }
        let all = self.eng.rows(home)?;
        let n = rows.as_ref().map_or(all, |r| r.len());
        let row = |i: usize| rows.as_ref().map_or(Some(i), |r| r.get(i).map(|r| *r as usize));
        let mut parts: Vec<(Codes, usize)> = Vec::new();
        for (d, u) in self.leads_to(base, home)? {
            if let Some(u) = u.filter(|_| d != home) {
                parts.push((self.led_once(base, home, u, rows)?, 0));
            }
        }
        self.step(n.saturating_mul(parts.len()), n.saturating_mul(4))?;
        let none = |i: usize| parts.iter().any(|(k, _)| k.get(i) == Some(&0));
        let odd: Vec<u32> = (0..n)
            .filter(|i| none(*i) || row(*i) == Some(all))
            .map(row_number)
            .collect();
        if odd.is_empty() {
            return Ok(None);
        }
        // the rows that lead to none of the same tables are of one kind
        let lost = |k: &Codes| gathered(k, &odd).into_iter().map(|k| u32::from(k == 0)).collect();
        let mut kinds: Vec<(Codes, usize)> = parts.iter().map(|(k, _)| (Arc::new(lost(k)), 2)).collect();
        let blank = odd.iter().map(|i| u32::from(row(*i as usize) == Some(all)));
        kinds.push((Arc::new(blank.collect()), 2));
        let g = self.combined(odd.len(), &kinds)?;
        if g.first.len() > KINDS.get() {
            return refuse("a row that leads to none of a table it filters");
        }
        let mut leads = Vec::with_capacity(g.first.len());
        for first in &g.first {
            let mut one = vec![false; all.saturating_add(1)];
            let of = odd.get(*first as usize).and_then(|i| row(*i as usize));
            if let Some(slot) = of.and_then(|r| one.get_mut(r)) {
                *slot = true;
            }
            let mut to: HashMap<TabId, Vec<u32>> = HashMap::new();
            for made in self.eng.rows_filters(base, home, one)? {
                let FKind::Rows(kept) = &made.kind else { continue };
                let Some(u) = self.eng.unique_col(made.table)?.filter(|_| made.table != home) else {
                    continue;
                };
                let own = self.row_codes(u)?;
                self.step(own.len(), 0)?;
                let mut codes: Vec<u32> = (own.iter().zip(kept.iter()))
                    .filter(|(_, kept)| **kept)
                    .map(|(k, _)| *k)
                    .collect();
                if kept.get(own.len()) == Some(&true) {
                    codes.push(0);
                }
                to.insert(made.table, codes);
            }
            leads.push(to);
        }
        let mut of = vec![NONE; n];
        for (i, k) in odd.iter().zip(&g.of) {
            if let Some(slot) = of.get_mut(*i as usize) {
                *slot = *k;
            }
        }
        Ok(Some(Unmatched { of, leads }))
    }

    /// The table of `t` that each of the `n` rows of its frame has.
    pub(super) fn table_of_rows(&self, t: &Tables, n: usize) -> Arc<Vec<u32>> {
        match (&t.of, t.count) {
            (_, 1) => Arc::new(vec![0; n]),
            (Some(of), _) => Arc::clone(of),
            (None, _) => Arc::new(pool::table(n, row_number)),
        }
    }

    /// `f` where the rows of a table without a key that filter `t` from another table are the lists of the values they lead to in
    /// the tables beside theirs, on each way to `t`: those of the rows that all the filters which reach them leave. `None`: none
    /// does, by too many ways, or by several where `t` filters these rows too.
    pub(super) fn led_by_rows(&mut self, f: &Rc<Frame>, t: TabId) -> Out<Option<Rc<Frame>>> {
        let ctx = Rc::clone(&f.ctx);
        if ctx.rowed.is_empty() {
            return Ok(None);
        }
        let reach = self.eng.reach(&ctx.base, t)?;
        let far = (ctx.rowed.iter()).find(|r| r.table != t && reach.get(r.table) == Some(&true));
        let Some(home) = far.map(|r| r.table) else {
            return Ok(None);
        };
        let tabs = self.eng.tabs.len();
        let mut ends: Vec<(usize, TabId)> = Vec::new();
        if !self.ways_to(&ctx.base, t, home, &mut vec![false; tabs], &mut ends, 0) || ends.is_empty() {
            return Ok(None);
        }
        // (each way takes these rows without the filters it comes from: told so where there is one way, or none of these)
        if ends.len() > 1 && self.eng.reach(&ctx.base, home)?.get(t) == Some(&true) {
            return Ok(None);
        }
        ends.sort_unstable();
        ends.dedup();
        let mut keys: Vec<(usize, bool, ColId)> = Vec::with_capacity(ends.len());
        for (r, beside) in &ends {
            let Some(rel) = self.eng.rels.get(*r) else {
                return Ok(None);
            };
            let from_home = rel.from_t == home && rel.to_t == *beside;
            let (one, own_one, key) = match from_home {
                true => (rel.to_one, rel.from_one, rel.to),
                false => (rel.from_one, rel.to_one, rel.from),
            };
            // (nothing is asked of rows by their own filters before it is sure that they lead to one value each, or meet those of the
            // other table by theirs)
            if own_one || keys.iter().any(|(.., k)| *k == key) {
                return Ok(None);
            }
            if one && (!from_home || self.led(&ctx.base, home, key)?.is_none()) {
                return Ok(None);
            }
            keys.push((*r, one, key));
        }
        let Some((rows, cell)) = self.rows_filtering(f, home)? else {
            return Ok(None);
        };
        let rows = Some(Arc::new(rows));
        let mut lists = Vec::with_capacity(keys.len());
        for (r, one, key) in &keys {
            let (codes, cell) = match one {
                true => (self.led_once(&ctx.base, home, *key, &rows)?, cell.clone()),
                false => self.met_across((*r, home), &rows, &cell)?,
            };
            let held = Tables {
                rel: Rel {
                    n: codes.len(),
                    ..Rel::none()
                },
                cell: Some(Arc::new(cell)),
                count: f.n,
                of: None,
                err: None,
                order: Order::Same,
            };
            let cell = held.cell.clone();
            let from = self.origin(home, &ctx.base.rels).less();
            let mut made =
                self.listed_codes((*key, HashSet::from([*key])), codes, &cell, &held, f, Some(from))?;
            // (a blank there is a value of the column, not what rows without a match lead to)
            made.led = *one;
            lists.push(made);
        }
        // (the filters on that very column, and those that reach `t` by these rows alone, have kept their rows already)
        let (mut visited, mut beside) = (vec![false; tabs], vec![false; tabs]);
        if let Some(v) = visited.get_mut(home) {
            *v = true;
        }
        self.eng.walk(
            &ctx.base,
            t,
            None,
            &mut visited,
            0,
            None,
            &mut Vec::new(),
            &mut Vec::new(),
            &mut beside,
        );
        let keys: HashSet<ColId> = keys.iter().map(|(.., key)| *key).collect();
        // (a filter on it that does not reach these rows, the relationship filtering one way only, has kept none of them)
        let reached = self.eng.reach(&ctx.base, home)?;
        let mut done = HashSet::new();
        for key in &keys {
            if reached.get(self.eng.col_table(*key)?) == Some(&true) {
                done.insert(*key);
            }
        }
        let on = (ctx.by.iter().map(|b| b.col))
            .chain(ctx.when.iter().map(|w| w.col))
            .chain(ctx.among.iter().map(|a| a.col));
        for c in on {
            let of = self.eng.col_table(c)?;
            if reach.get(of) == Some(&true) && beside.get(of) != Some(&true) {
                done.insert(c);
            }
        }
        let mut under = ctx.child();
        under.rowed.retain(|r| r.table != home);
        under.by.retain(|b| !done.contains(&b.col));
        under
            .when
            .retain(|w| keys.contains(&w.col) || !done.contains(&w.col));
        under.among.retain(|a| !done.contains(&a.col));
        under.among.extend(lists);
        Ok(Some(Frame::new(f.n, Some((Rc::clone(f), None)), Rc::new(under))))
    }

    /// The ways by which a filter on the table `home` reaches `t`, as the store goes through them (`Engine::mask_from`): the last
    /// relationship of each, and the table it comes to `home` from. `false`: there are too many.
    fn ways_to(
        &self,
        base: &FCtx,
        t: TabId,
        home: TabId,
        visited: &mut Vec<bool>,
        out: &mut Vec<(usize, TabId)>,
        depth: usize,
    ) -> bool {
        if depth >= super::super::super::MAX_FILTER_HOPS {
            return true;
        }
        if let Some(v) = visited.get_mut(t) {
            *v = true;
        }
        let mut few = true;
        for r in 0..self.eng.rels.len() {
            let (active, dir) = self.eng.rel_state(base, r);
            let Some(rel) = self.eng.rels.get(r).filter(|_| active) else {
                continue;
            };
            let other = match (rel.from_t == t, rel.to_t == t, dir) {
                (_, _, Dir::None) => continue,
                (true, ..) => rel.to_t,
                (_, true, Dir::Both) => rel.from_t,
                _ => continue,
            };
            if visited.get(other) != Some(&false) {
                continue;
            }
            if other == home {
                out.push((r, t));
                few &= out.len() <= WAYS;
            } else {
                few = few && self.ways_to(base, other, home, visited, out, depth.saturating_add(1));
            }
            if !few {
                break;
            }
        }
        if let Some(v) = visited.get_mut(t) {
            *v = false;
        }
        few
    }

    /// The values of the column at the other end of the relationship `r`, neither side of which has one row for a value, that the rows
    /// `rows` of `home` have, and the cell of each.
    fn met_across(&mut self, (r, home): (usize, TabId), rows: &Map, cell: &[u32]) -> Out<(Codes, Vec<u32>)> {
        let Some(rel) = self.eng.rels.get(r) else {
            return refuse("a relationship that is not there");
        };
        let from_home = rel.from_t == home;
        let own = if from_home { rel.from } else { rel.to };
        let own = self.codes_at((home, own), rows)?;
        // (which values there are each of these)
        let to = self.eng.rel_map(r, !from_home)?;
        let mut all: Vec<(u32, u32)> = (0u32..)
            .zip(to.iter())
            .map(|(there, here)| (*here, there))
            .collect();
        all.retain(|(here, _)| *here != NONE);
        pool::sort(&mut all);
        self.step(to.len().saturating_add(own.len()), own.len().saturating_mul(8))?;
        let (mut codes, mut cells) = (Vec::with_capacity(own.len()), Vec::with_capacity(own.len()));
        for (k, c) in own.iter().zip(cell).looking() {
            let from = all.partition_point(|(here, _)| here < k);
            for (_, there) in all.iter().skip(from).take_while(|(here, _)| here == k) {
                codes.push(*there);
                cells.push(*c);
            }
        }
        Ok((Arc::new(codes), cells))
    }

    /// Of pairs of a row of `t` and the row of `f` that sees it, those that all the filters but rows of a table without a key leave,
    /// where rows of `t` lead to several values of a column that filters them.
    fn left_among_several(
        &mut self,
        f: &Rc<Frame>,
        t: TabId,
        (rows, cell): lists::Pairs,
    ) -> Out<lists::Pairs> {
        let mut asked = rows.clone();
        asked.sort_unstable();
        asked.dedup();
        let seen = self.reached(f, t, self.most, Some(&asked))?;
        let all = |m: Map| m.unwrap_or_else(|| Arc::new(pool::table(seen.n, row_number)));
        let sides = (
            vec![Arc::new(rows.clone()), Arc::new(cell.clone())],
            vec![all(seen.rows), all(seen.cell)],
        );
        let (kept, _) = self.joined((rows.len(), sides.0), (seen.n, sides.1))?;
        Ok((gathered(&rows, &kept), gathered(&cell, &kept)))
    }

    /// The rows of `t` that each row of `f` sees where some of its filters are rows of it: which, and whose. `None`: none is.
    pub(super) fn rows_filtering(&mut self, f: &Rc<Frame>, t: TabId) -> Out<Option<(Vec<u32>, Vec<u32>)>> {
        let ctx = Rc::clone(&f.ctx);
        if ctx.rowed.is_empty() {
            return Ok(None);
        }
        let reach = self.eng.reach(&ctx.base, t)?;
        if ctx
            .rowed
            .iter()
            .any(|r| r.table != t && reach.get(r.table) == Some(&true))
        {
            return refuse("rows of a table without a key that filter another");
        }
        let mut own = ctx.rowed.iter().filter(|r| r.table == t);
        let Some(first) = own.next() else {
            return Ok(None);
        };
        let map = self.map(f, &first.at)?;
        let of = self.moved(&first.of, &map)?;
        let which = |i: usize| of.get(i).map_or(usize::MAX, |k| *k as usize);
        let total = (0..f.n).fold(0usize, |s, i| {
            s.saturating_add(list(&first.lists, which(i)).len())
        });
        if total > self.most {
            return refuse(TOO_MANY);
        }
        self.step(total, total.saturating_mul(8))?;
        let (mut rows, mut cell) = (Vec::with_capacity(total), Vec::with_capacity(total));
        // (the blank row that unmatched ones lead to is none of the table's)
        let all = self.eng.rows(t)?;
        for i in (0..f.n).looking() {
            let own = list(&first.lists, which(i)).iter().copied();
            rows.extend(own.filter(|r| (*r as usize) < all));
            cell.resize(rows.len(), row_number(i));
        }
        // the other filters judge them
        for r in own {
            let map = self.map(f, &r.at)?;
            let of = self.moved(&r.of, &map)?;
            let mut held: HashSet<(u32, u32)> = HashSet::new();
            for (k, l) in (0u32..).zip(r.lists.0.iter().skip(1)) {
                let _ = l;
                held.extend(list(&r.lists, k as usize).iter().map(|x| (k, *x)));
            }
            self.step(held.len(), held.len().saturating_mul(16))?;
            let keep = |i: usize| {
                let k = cell
                    .get(i)
                    .and_then(|c| of.get(*c as usize))
                    .copied()
                    .unwrap_or(NONE);
                held.contains(&(k, rows.get(i).copied().unwrap_or(NONE)))
            };
            let kept: Vec<usize> = (0..rows.len()).filter(|i| keep(*i)).collect();
            (rows, cell) = picked(&rows, &cell, &kept);
        }
        self.rows_left(f, t, (rows, cell), None).map(Some)
    }

    /// Of rows of `t`, each seen by a row of `f` as far as a filter tells, those that the others leave: all but its filters
    /// of rows of a table without a key, and the lists `done`.
    pub(super) fn rows_left(
        &mut self,
        f: &Rc<Frame>,
        t: TabId,
        (mut rows, mut cell): lists::Pairs,
        done: Option<&Rc<lists::Listed>>,
    ) -> Out<lists::Pairs> {
        if !self.several(f, t)?.is_empty() {
            return self.left_among_several(f, t, (rows, cell));
        }
        let ctx = Rc::clone(&f.ctx);
        let reach = self.eng.reach(&ctx.base, t)?;
        if !ctx.base.filters.is_empty() {
            let mut seen = vec![false; self.eng.rows(t)?];
            for r in self.eng.visible_rows(&ctx.base, t)? {
                if let Some(s) = seen.get_mut(r as usize) {
                    *s = true;
                }
            }
            let sees = |i: &usize| rows.get(*i).and_then(|r| seen.get(*r as usize)) == Some(&true);
            let kept: Vec<usize> = (0..rows.len()).filter(sees).collect();
            (rows, cell) = picked(&rows, &cell, &kept);
        }
        for (col, codes) in self.reaching(f, t)? {
            let led = self.led_once(&ctx.base, t, col, &None)?;
            let same = |i: &usize| {
                let r = rows.get(*i).and_then(|r| led.get(*r as usize));
                r.is_some() && r == cell.get(*i).and_then(|c| codes.get(*c as usize))
            };
            let kept: Vec<usize> = (0..rows.len()).filter(same).collect();
            (rows, cell) = picked(&rows, &cell, &kept);
        }
        if let Some(b) = self.blind(f, t)? {
            let sees = |i: &usize| cell.get(*i).and_then(|c| b.get(*c as usize)) != Some(&true);
            let kept: Vec<usize> = (0..rows.len()).filter(sees).collect();
            (rows, cell) = picked(&rows, &cell, &kept);
        }
        for (l, of) in self.lists_reaching(f, t)? {
            if done.is_some_and(|d| Rc::ptr_eq(d, &l)) {
                continue;
            }
            let led = self.led_once(&ctx.base, t, l.col, &None)?;
            let held = |i: &usize| {
                let k = cell.get(*i).and_then(|c| of.get(*c as usize)).copied();
                let code = rows.get(*i).and_then(|r| led.get(*r as usize)).copied();
                l.holds(k, code)
            };
            let kept: Vec<usize> = (0..rows.len()).filter(held).collect();
            (rows, cell) = picked(&rows, &cell, &kept);
        }
        for w in &ctx.when {
            let home = self.eng.col_table(w.col)?;
            if home != t && reach.get(home) != Some(&true) {
                continue;
            }
            let n = rows.len();
            let at = Some(Arc::new(rows.clone()));
            let own = self.led_once(&ctx.base, t, w.col, &at)?;
            let own = Column::of(Data::Coded(self.dict(w.col)?, own));
            let to = through(&self.map(f, &w.at)?, &Some(Arc::new(cell.clone())));
            let with = self.at(&w.value, &to)?;
            // (a value that cannot be compared is the filter's error already: such a row sees nothing)
            let kept = self.applied(&[&own, &with], &w.test, n)?.split().0;
            if let Some(kept) = self.kept(&kept, n)?.0 {
                let kept: Vec<usize> = kept.iter().map(|i| *i as usize).collect();
                (rows, cell) = picked(&rows, &cell, &kept);
            }
        }
        Ok((rows, cell))
    }
}

fn picked(rows: &[u32], cell: &[u32], kept: &[usize]) -> (Vec<u32>, Vec<u32>) {
    let at = |v: &[u32]| kept.iter().filter_map(|i| v.get(*i).copied()).collect();
    (at(rows), at(cell))
}
