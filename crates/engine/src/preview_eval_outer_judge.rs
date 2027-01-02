//! `EARLIER`, `PATH` and the values of rows around, by the judge of the tests
//! (`preview_eval_judge.rs`).
//!
//! Role: evaluate dax-expression row (in tests)

use super::super::RowB;
use super::super::Scope;
use super::super::num;
use super::*;

/// Functions this module evaluates.
pub(in crate::preview::general) fn handles(up: &str) -> bool {
    handles_order(up) || matches!(up, "EARLIER" | "EARLIEST" | "PATH")
}

impl Engine<'_, '_> {
    /// A function of [`handles`].
    pub(in crate::preview::general) fn outer_function(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<V, Fail> {
        match up {
            "EARLIER" | "EARLIEST" => self.earlier(up, args, s),
            "PATH" => self.path(args, s),
            _ => unsupported(format!("{up}() is not evaluated by the preview")),
        }
    }

    /// The value of the column `e` in the row context `b`, when `b` holds it.
    pub(in crate::preview::general) fn held_value(&mut self, e: &Expr, b: &RowB) -> Result<Option<V>, Fail> {
        let Expr::Column { table, name, .. } = e else {
            return Ok(None);
        };
        let one = std::slice::from_ref(b);
        if table.is_none()
            && let Some(v) = self.named_value(name, one)
        {
            return Ok(Some(v));
        }
        let Ok(c) = self.resolve_col(e, table.as_deref(), name, one) else {
            return Ok(None);
        };
        let t = self.col_table(c)?;
        let holds = match b {
            RowB::Row { table, .. } => *table == t,
            RowB::Tuple { cols, .. } => cols.iter().any(|x| x.lin == Some(c)),
        };
        if holds {
            self.row_value(c, one).map(Some)
        } else {
            Ok(None)
        }
    }

    /// `EARLIER(column [, n])`: the column's value `n` passes over it out from the current one;
    /// `EARLIEST(column)`: the one pass out, when there is one only.
    pub(in crate::preview::general) fn earlier(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<V, Fail> {
        let e = need(args, 0, up)?;
        if !matches!(e, Expr::Column { .. }) {
            return unsupported(format!("{up}() of something other than a column"));
        }
        let n = match arg(args, 1) {
            Some(x) => num(&self.scalar(x, s)?)?.unwrap_or(0.0),
            None => 1.0,
        };
        if n < 1.0 || n.fract() != 0.0 {
            return dax_error(format!("{up}(): the number of passes is a whole number from 1"));
        }
        let mut found = Vec::new();
        for b in s.rc.iter().rev() {
            if let Some(v) = self.held_value(e, b)? {
                found.push(v);
                if up == "EARLIER" && found.len() as f64 > n {
                    break;
                }
            }
        }
        // (written for an error only: this runs once a row)
        let label = || super::super::expr_label(e);
        match (up, found.len()) {
            (_, 0) => dax_error(format!("{up}(): no row context holds {}", label())),
            (_, 1) if s.rc.len() > 1 => unsupported(format!(
                "{up}() where one row context only holds {}: the reference does not say whether \
                 those of other tables count",
                label()
            )),
            ("EARLIEST", k) if k > 2 => unsupported(format!(
                "EARLIEST() where {k} row contexts hold {0}: the reference does not say which one it \
                 reads; EARLIER({0}, n) does",
                label()
            )),
            ("EARLIEST", 2) => found.pop().map_or_else(internal, Ok),
            (_, k) if k as f64 > n => found.pop().map_or_else(internal, Ok),
            _ => dax_error(format!(
                "{up}(): there is no row context that far out for {}",
                label()
            )),
        }
    }

    /// `PATH(id, parent)`: the identifiers from the top down to the current row's, `|` between
    /// them.
    pub(in crate::preview::general) fn path(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<V, Fail> {
        let id = self.col_arg(need(args, 0, "PATH")?, s.rc, "PATH")?;
        let parent = self.col_arg(need(args, 1, "PATH")?, s.rc, "PATH")?;
        let t = self.path_table(id, parent)?;
        let own = self.row_value(id, s.rc)?;
        let mask = self.mask(s.fc, t)?;
        let visible = match &mask {
            Some(_) => Some(self.values_codes(s.fc, id, true)?),
            None => None,
        };
        self.path_to((id, parent), &own, |code| {
            visible.as_ref().is_none_or(|v| v.contains(&code))
        })
    }
}
