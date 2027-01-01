//! The items of calculation groups, by the judge of the tests
//! (`preview_eval_judge.rs`).
//!
//! Role: evaluate dax-expression row (in tests)

use super::super::Scope;
use super::super::arg;
use super::*;

impl AppliedGroups {}

impl Spent {}

impl Engine<'_, '_> {
    /// `fc` with group `gi` consumed, `what` applied.
    pub(in crate::preview::general) fn consumed(fc: &FCtx, gi: usize, what: Applies) -> FCtx {
        let mut out = fc.child();
        out.applied.take(gi, what);
        out
    }

    /// Evaluates `e` with `def` as the selected measure.
    pub(in crate::preview::general) fn with_selected(
        &mut self,
        def: &Rc<MeasureDef>,
        e: &Expr,
        fc: &FCtx,
    ) -> Result<V, Fail> {
        let env = Env::new();
        let inner = Scope {
            fc,
            rc: &[],
            env: &env,
        };
        self.selected.push(Rc::clone(def));
        self.selected_in.push(fc.child());
        let r = self.deeper(true, |eng| eng.scalar(e, &inner));
        self.selected.pop();
        self.selected_in.pop();
        r
    }

    /// A measure reference in `fc` (row contexts already transitioned): the first applicable
    /// item with this measure selected, else the measure's own expression.
    pub(in crate::preview::general) fn measure_with_items(
        &mut self,
        def: &Rc<MeasureDef>,
        fc: &FCtx,
    ) -> Result<Option<V>, Fail> {
        if self.groups.is_empty() {
            return Ok(None);
        }
        let Some(&(gi, what)) = self.applicable(fc)?.first() else {
            return Ok(None);
        };
        let Some(expr) = self
            .groups
            .get(gi)
            .and_then(|g| g.applied(what))
            .map(|i| i.expr.clone())
        else {
            return Ok(None);
        };
        let Some(expr) = expr else {
            return unsupported("a calculation item, or a group's selection expression, that does not parse");
        };
        let fc2 = Self::consumed(fc, gi, what);
        self.with_selected(def, &expr, &fc2).map(Some)
    }

    /// The format string of measure `def` in `fc` (see the module notes).
    pub(in crate::preview::general) fn format_of(
        &mut self,
        def: &Rc<MeasureDef>,
        fc: &FCtx,
    ) -> Result<V, Fail> {
        let mut cur = fc.child();
        for (gi, what) in self.applicable(fc)? {
            let f = self
                .groups
                .get(gi)
                .and_then(|g| g.applied(what))
                .and_then(|i| i.format.clone());
            match f {
                Some(f) => {
                    let fc2 = Self::consumed(&cur, gi, what);
                    return self.with_selected(def, &f, &fc2);
                }
                None => cur.applied.take(gi, what),
            }
        }
        match def.format_expr.clone() {
            // the measure's own dynamic format string sees the items applied
            Some(fe) => self.with_selected(def, &fe, fc),
            None => Ok(def.format.clone().map_or(V::Blank, V::Text)),
        }
    }

    /// `SELECTEDMEASURE`, `SELECTEDMEASURENAME`, `ISSELECTEDMEASURE`,
    /// `SELECTEDMEASUREFORMATSTRING`.
    pub(in crate::preview::general) fn selected_measure(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<V, Fail> {
        let Some(def) = self.selected.last().cloned() else {
            return Err(no_selected());
        };
        match up {
            // a reference to the measure: a row context becomes filters, as for any other
            "SELECTEDMEASURE" => self.eval_measure(&def, s),
            "SELECTEDMEASURENAME" => Ok(V::Text(crate::dax_rename::without_models_mark(&def.name).into())),
            "SELECTEDMEASUREFORMATSTRING" => {
                let transitioned;
                let fc = if s.rc.is_empty() {
                    s.fc
                } else {
                    transitioned = self.transitioned(s.fc, s.rc)?;
                    &transitioned
                };
                self.format_of(&def, fc)
            }
            _ => {
                let mut hit = false;
                for i in 0..args.len() {
                    match arg(args, i) {
                        Some(Expr::Column { name, .. }) => hit |= one_name(name, &def.name),
                        _ => return unsupported("ISSELECTEDMEASURE() of something other than a measure"),
                    }
                }
                Ok(V::Bool(hit))
            }
        }
    }
}
