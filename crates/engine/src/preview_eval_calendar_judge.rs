//! Time intelligence over a calendar of the model, by the judge of the tests
//! (`preview_eval_judge.rs`).
//!
//! Role: evaluate dax-expression row (in tests)

use super::super::ArgEff;
use super::super::Scope;
use super::*;

impl Engine<'_, '_> {
    /// The rows of the calendar's table visible in the context of `s` (after context transition).
    pub(in crate::preview::general) fn cal_visible(
        &mut self,
        up: &str,
        cal: &Calendar,
        s: &Scope,
    ) -> Result<Vec<u32>, Fail> {
        let mut fc = if s.rc.is_empty() {
            s.fc.child()
        } else {
            self.transitioned(s.fc, s.rc)?
        };
        let others = self.cal_unread(up, cal);
        if !others.is_empty() {
            self.remove_cols(&mut fc.filters, &others)?;
        }
        self.visible_rows(&fc, cal.table)
    }

    /// A calendar function `up(calendar, …)` (one of [`takes_calendar`]): its table, and whether
    /// it shifts laterally only (`DATEADD`, `SAMEPERIODLASTYEAR`).
    pub(in crate::preview::general) fn calendar_table(
        &mut self,
        up: &str,
        cal: &Calendar,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<(Tab, bool), Fail> {
        let mut given = Vec::new();
        for i in 1..3 {
            given.push(match arg(args, i) {
                Some(e) if cal_value(up, i) => self.scalar(e, s)?,
                _ => V::Blank,
            });
        }
        let visible = match cal_reads(up) {
            true => self.cal_visible(up, cal, s)?,
            false => Vec::new(),
        };
        self.calendar_rows(up, cal, args, &given, &visible)
    }

    /// A calendar function as a filter argument of `CALCULATE` (or `CALCULATETABLE`): the
    /// filters on the calendar's tagged columns removed, then its rows set. `Ok(false)` when
    /// `e` is not a calendar function call.
    pub(in crate::preview::general) fn calendar_filter(
        &mut self,
        e: &Expr,
        s: &Scope,
        keep: bool,
        out: &mut Vec<ArgEff>,
    ) -> Result<bool, Fail> {
        let Expr::Call { name, args, .. } = e else {
            return Ok(false);
        };
        let up = name.to_ascii_uppercase();
        if !takes_calendar(&up) {
            return Ok(false);
        }
        let Some(cal) = arg(args, 0).and_then(|a| self.calendar_of(a)) else {
            return Ok(false);
        };
        let (tab, fixed) = self.calendar_table(&up, &cal, args, s)?;
        let filters = self.tab_filters(s.fc, &tab)?;
        out.push(ArgEff::Remove(if fixed { cal.categorized } else { cal.tagged }));
        out.push(ArgEff::Set {
            filters,
            keep,
            also_remove: Vec::new(),
        });
        Ok(true)
    }

    /// `TOTALWTD`/`TOTALMTD`/`TOTALQTD`/`TOTALYTD(expression, calendar [, filter])`.
    pub(in crate::preview::general) fn calendar_total(
        &mut self,
        up: &str,
        cal: &Calendar,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<V, Fail> {
        let body = need(args, 0, up)?;
        if arg(args, 3).is_some() {
            return dax_error(format!(
                "{up}() takes at most 3 arguments with a calendar (a year-end date only with a date column)"
            ));
        }
        let dates_fn = format!("DATES{}", up.get(5..).unwrap_or("YTD"));
        let (dates, _) = self.calendar_table(&dates_fn, cal, args.get(1..2).unwrap_or_default(), s)?;
        let filters: Vec<&Expr> = arg(args, 2).into_iter().collect();
        let fc = self.calc_ctx_removing(&filters, vec![dates], Some(cal.tagged.clone()), s)?;
        let inner = Scope {
            fc: &fc,
            rc: &[],
            ..*s
        };
        self.scalar(body, &inner)
    }

    /// `OPENINGBALANCE*`/`CLOSINGBALANCE*(expression, calendar [, filter])`.
    pub(in crate::preview::general) fn calendar_balance(
        &mut self,
        up: &str,
        cal: &Calendar,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<V, Fail> {
        let body = need(args, 0, up)?;
        if arg(args, 3).is_some() {
            return dax_error(format!("{up}() takes at most 3 arguments with a calendar"));
        }
        let dc = self.cal_date(up, cal)?;
        // the days of the current context (after context transition)
        let codes = if s.rc.is_empty() {
            self.values_codes(s.fc, dc, false)?
        } else {
            let fc = self.transitioned(s.fc, s.rc)?;
            self.values_codes(&fc, dc, false)?
        };
        let mut held = Vec::with_capacity(codes.len());
        for code in codes {
            held.push(self.value_of_code(dc, code)?);
        }
        let dates = self.balance_dates(up, cal, &held)?;
        let filters: Vec<&Expr> = arg(args, 2).into_iter().collect();
        let fc = self.calc_ctx_removing(&filters, vec![dates], Some(cal.tagged.clone()), s)?;
        let inner = Scope {
            fc: &fc,
            rc: &[],
            ..*s
        };
        self.scalar(body, &inner)
    }
}
