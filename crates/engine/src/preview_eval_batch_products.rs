//! Two columns of a table just imported, multiplied row by row and added up (`SUMX(Sales, Sales[Qty] * Sales[Price])`), while the
//! rows of one of them at least wait to be numbered: as for a column alone ([`super`]), the numbers of the rows are all it takes.
//! The product has the type that those of the columns say: that of two whole numbers is whole, an amount times a number is an
//! amount, and any other is a decimal number.
//!
//! Role: aggregate row value (fast-path)

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bicraft_dax::ast::Expr;
use bicraft_vertipaq::{GrowingColumn, NumberKind};

use super::*;
use crate::preview::currency;

/// Rows whose sizes are looked at together.
const PART: usize = 1 << 16;

/// The numbers of two columns, multiplied.
pub(super) struct Product<'a> {
    a: Box<ByRow<'a>>,
    b: Box<ByRow<'a>>,
    kind: NumberKind,
    /// Those that no product is below or above, of whole ones.
    most: i64,
    /// A product was met that its type does not hold.
    past: AtomicBool,
}

/// The type of the product of two columns; `None`: not computed here.
fn kind_of(a: NumberKind, b: NumberKind) -> Option<NumberKind> {
    use NumberKind::{DateTime, Decimal, Int, Real};
    Some(match (a, b) {
        (DateTime, _) | (_, DateTime) => return None,
        (Int, Int) => Int,
        (Decimal, Decimal) | (Real, Real | Int) | (Int, Real) => Real,
        (Decimal, _) | (_, Decimal) => Decimal,
    })
}

/// The largest size of the numbers of `read`.
fn size(read: &ByRow<'_>) -> Option<f64> {
    if read.is_whole() {
        let (least, most) = read.ends();
        return Some(least.unsigned_abs().max(most.unsigned_abs()) as f64);
    }
    let n = read.len();
    let part = |k: usize| {
        let from = k.saturating_mul(PART);
        let mut some = [0f64; AT_ONCE];
        let (mut size, mut at) = (0f64, from);
        let end = from.saturating_add(PART).min(n);
        while at < end {
            let some = some.get_mut(..AT_ONCE.min(end - at)).unwrap_or_default();
            read.reals(at, 0.0, some);
            size = some.iter().fold(size, |size, x| size.max(x.abs()));
            at = at.saturating_add(AT_ONCE);
        }
        size
    };
    let sizes = pool::map(n.div_ceil(PART), part)?;
    Some(sizes.into_iter().fold(0f64, f64::max))
}

impl<'a> Product<'a> {
    /// `None`: a product may be larger than its type holds, or is not computed here.
    pub(super) fn of(a: ByRow<'a>, b: ByRow<'a>) -> Option<Product<'a>> {
        // (the amount first)
        let (a, b) = match b.kind() {
            NumberKind::Decimal => (b, a),
            _ => (a, b),
        };
        let kind = kind_of(a.kind(), b.kind()).filter(|_| a.len() == b.len())?;
        let most = match kind {
            NumberKind::Real => 0,
            _ => {
                let most = size(&a)? * size(&b)? * 1.000_001 + 1.0;
                (most < (1u64 << 62) as f64).then_some(most as i64)?
            }
        };
        Some(Product {
            a: Box::new(a),
            b: Box::new(b),
            kind,
            most,
            past: AtomicBool::new(false),
        })
    }

    pub(super) fn len(&self) -> usize {
        self.a.len()
    }

    pub(super) fn kind(&self) -> NumberKind {
        self.kind
    }

    pub(super) fn ends(&self) -> (i64, i64) {
        (self.most.saturating_neg(), self.most)
    }

    pub(super) fn is_past(&self) -> bool {
        self.past.load(Ordering::Relaxed)
    }

    pub(super) fn wholes(&self, from: usize, blank: i64, out: &mut [i64]) {
        let (mut wholes, mut reals) = ([0i64; AT_ONCE], [0f64; AT_ONCE]);
        let mut past = false;
        for (from, out) in (from..).step_by(AT_ONCE).zip(out.chunks_mut(AT_ONCE)) {
            self.a.wholes(from, Added::NO_WHOLE, out);
            if self.b.is_whole() {
                let b = wholes.get_mut(..out.len()).unwrap_or_default();
                self.b.wholes(from, Added::NO_WHOLE, b);
                for (o, y) in out.iter_mut().zip(b) {
                    *o = match *o == Added::NO_WHOLE || *y == Added::NO_WHOLE {
                        true => blank,
                        // (within the ends)
                        false => o.wrapping_mul(*y),
                    };
                }
                continue;
            }
            let b = reals.get_mut(..out.len()).unwrap_or_default();
            self.b.reals(from, f64::from_bits(Added::NO_REAL), b);
            for (o, y) in out.iter_mut().zip(b) {
                *o = match *o == Added::NO_WHOLE || y.to_bits() == Added::NO_REAL {
                    true => blank,
                    false => currency::times(*o, *y).unwrap_or_else(|| {
                        past = true;
                        0
                    }),
                };
            }
        }
        if past {
            self.past.store(true, Ordering::Relaxed);
        }
    }

    pub(super) fn reals(&self, from: usize, blank: f64, out: &mut [f64]) {
        let mut other = [0f64; AT_ONCE];
        let mut past = false;
        for (from, out) in (from..).step_by(AT_ONCE).zip(out.chunks_mut(AT_ONCE)) {
            let b = other.get_mut(..out.len()).unwrap_or_default();
            doubles(&self.a, from, out);
            doubles(&self.b, from, b);
            for (o, y) in out.iter_mut().zip(b) {
                let is_blank = o.to_bits() == Added::NO_REAL || y.to_bits() == Added::NO_REAL;
                let product = *o * *y;
                past |= !is_blank & !product.is_finite();
                *o = if is_blank { blank } else { product };
            }
        }
        if past {
            self.past.store(true, Ordering::Relaxed);
        }
    }
}

/// The numbers of the rows of `read` from `from` on as doubles, [`Added::NO_REAL`] for a blank.
fn doubles(read: &ByRow<'_>, from: usize, out: &mut [f64]) {
    let none = f64::from_bits(Added::NO_REAL);
    if !read.is_whole() {
        return read.reals(from, none, out);
    }
    let mut wholes = [0i64; AT_ONCE];
    let amount = read.kind() == NumberKind::Decimal;
    for (from, out) in (from..).step_by(AT_ONCE).zip(out.chunks_mut(AT_ONCE)) {
        let own = wholes.get_mut(..out.len()).unwrap_or_default();
        read.wholes(from, Added::NO_WHOLE, own);
        for (o, n) in out.iter_mut().zip(own) {
            *o = match *n {
                Added::NO_WHOLE => none,
                n if amount => currency::to_f64(n),
                n => n as f64,
            };
        }
    }
}

/// The rows of a column, before their codes or after.
enum Held {
    Waiting(Arc<WaitingColumn>, Arc<GrowingColumn>),
    Ready(Arc<ColData>),
}

impl Held {
    fn by_row(&self) -> Option<ByRow<'_>> {
        match self {
            Held::Waiting(_, rows) => rows.as_read(&crate::pbix_struct::on_pool).map(ByRow::Read),
            Held::Ready(d) => numbers_by_code(d),
        }
    }
}

impl Engine<'_, '_> {
    /// The rows of the column `c`: as they were imported, or by its codes where they are there. `None`: something else reads them.
    fn rows_held(&mut self, c: ColId) -> Option<Held> {
        if let Some((waiting, rows)) = self.as_imported(c) {
            return Some(Held::Waiting(waiting, rows));
        }
        let info = self.cols.get(c)?;
        if info.row_number || self.ctx.st.security.is_some() {
            return None;
        }
        if let Some(d) = &info.data {
            return Some(Held::Ready(Arc::clone(d)));
        }
        let (t, name) = (info.table, info.name.to_lowercase());
        let ready = Arc::clone(self.waiting(t)?.waiting.get(&name)?.ready()?);
        Some(Held::Ready(ready))
    }

    /// Whether `a` times `b` may be added up as the import kept them, or by the codes of one of them.
    pub(super) fn multiplies_as_read(&mut self, (a, b): (ColId, ColId)) -> bool {
        let mut kind = |c: ColId| match self.rows_held(c)? {
            Held::Waiting(_, rows) => rows.kind_as_read().filter(|kind| self.is_of_its_type(c, *kind)),
            Held::Ready(d) => {
                (d.values.numbers_held()).and_then(|(_, kind)| self.is_of_its_type(c, kind).then_some(kind))
            }
        };
        kind(a).zip(kind(b)).is_some_and(|(a, b)| kind_of(a, b).is_some())
    }

    /// The columns of the table `t` that `body` multiplies, where it does nothing else.
    fn columns_multiplied(&mut self, body: &Expr, t: TabId) -> Option<(ColId, ColId)> {
        let mut column = |e: &Expr| match e {
            Expr::Column {
                table: Some(of),
                name,
                variation: None,
                ..
            } if self.measure_def(Some(of), name).is_none() => {
                let c = self.col_id(of, name)?;
                (self.col_table(c).ok()? == t).then_some(c)
            }
            _ => None,
        };
        match body {
            Expr::Binary { op, lhs, rhs, .. } if op == "*" => Some((column(lhs)?, column(rhs)?)),
            Expr::Chain { ops, operands, .. } => match (ops.as_slice(), operands.as_slice()) {
                ([op], [a, b]) if *op == "*" => Some((column(a)?, column(b)?)),
                _ => None,
            },
            _ => None,
        }
    }
}

impl Run<'_, '_, '_> {
    /// The iterator `e` over the rows of the table `t`, for each combination of codes, where it adds up two columns multiplied and one
    /// of them waits for its codes at least; `None`: they are there, or needed.
    pub(in super::super) fn product_as_read(
        &mut self,
        e: &Expr,
        t: TabId,
        base: &FCtx,
        cols: &[ColId],
        combos: &Combos,
    ) -> Out<Option<Column>> {
        let Expr::Call { name, args, .. } = e else {
            return Ok(None);
        };
        let agg = match name.to_ascii_uppercase().as_str() {
            "SUMX" => Agg::Sum,
            "AVERAGEX" => Agg::Avg,
            "MINX" => Agg::Min,
            "MAXX" => Agg::Max,
            "COUNTX" => Agg::Count,
            _ => return Ok(None),
        };
        let [Some(Expr::Name { .. }), Some(body)] = args.as_slice() else {
            return Ok(None);
        };
        let Some((a, b)) = self.eng.columns_multiplied(body, t) else {
            return Ok(None);
        };
        let (Some(of_a), Some(of_b)) = (self.eng.rows_held(a), self.eng.rows_held(b)) else {
            return Ok(None);
        };
        if matches!((&of_a, &of_b), (Held::Ready(_), Held::Ready(_))) || !self.eng.multiplies_as_read((a, b))
        {
            return Ok(None);
        }
        let n = self.eng.rows(t)?;
        self.eng.tick_scan(n)?;
        let product = of_a.by_row().zip(of_b.by_row());
        let Some(product) = product.and_then(|(a, b)| Product::of(a, b)) else {
            return Ok(None);
        };
        let made = match self.added_by_combos((agg, &[a, b]), &ByRow::Product(product), base, cols, combos) {
            Err(Stop::Failed(f)) if !super::super::super::super::storage::blocks::stops(&f) => None,
            made => made?,
        };
        if made.is_some() {
            for (c, of) in [(a, &of_a), (b, &of_b)] {
                if let Held::Waiting(waiting, _) = of {
                    self.eng.serve(c, waiting);
                }
            }
            #[cfg(test)]
            PRODUCTS.with(|p| p.set(p.get().saturating_add(1)));
        }
        Ok(made)
    }
}

#[cfg(test)]
thread_local! {
    /// Questions answered so.
    pub(in crate::preview::general) static PRODUCTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
