//! The functions of values: what each gives is told by the values of its arguments, whoever reads them. The evaluator
//! reads them where they are written; the plan by blocks (`preview_eval_batch_run.rs`) and visual calculations
//! (`preview_eval_calculated.rs`) have them already ([`Given`]). Those of texts, numbers, money and statistics are in
//! their own files (`preview_eval_text.rs`, `_math.rs`, `_finance.rs`, `_stats.rs`).
//!
//! Role: evaluate dax-expression scalar

use bicraft_dax::ast::Expr;

use super::outer::{pairs, sorted};
use super::{
    Engine, Env, FCtx, Fail, Ordering, Scope, V, abs_int_sign, arg, currency, date_diff, date_of, date_part,
    dax_error, day_of, divide, equal_vals, finance, keyword, least_or_greatest, math, month_start, need, num,
    of_session, overflow, round, shift_month, stats, text, truth, unsupported, ymd,
};

/// Who reads the arguments of a function.
pub(super) trait Reads<'c, 'a: 'c> {
    /// The value of an argument.
    fn scalar(&mut self, e: &Expr, s: &Scope) -> Result<V, Fail>;
    /// The rows of an argument that is a table of one column, for `f`.
    fn listed(&mut self, f: &str, e: &Expr, s: &Scope) -> Result<Vec<Vec<V>>, Fail>;
    /// The model, its languages, the types of expressions, the work counted.
    fn eng(&mut self) -> &mut Engine<'c, 'a>;
}

impl<'c, 'a: 'c> Reads<'c, 'a> for Engine<'c, 'a> {
    #[inline]
    fn scalar(&mut self, e: &Expr, s: &Scope) -> Result<V, Fail> {
        Engine::scalar(self, e, s)
    }

    fn listed(&mut self, f: &str, e: &Expr, s: &Scope) -> Result<Vec<Vec<V>>, Fail> {
        let t = self.table(e, s)?;
        if self.tab_cols(&t).len() > 1 {
            return dax_error(format!("{f}(): the holidays must be a table of one column"));
        }
        Ok(self.tab_values(&t)?.to_vec())
    }

    #[inline]
    fn eng(&mut self) -> &mut Engine<'c, 'a> {
        self
    }
}

/// Arguments that are known: variables, by name, each a value or the error it is, and constants.
pub(super) struct Given<'x, 'c, 'a: 'c> {
    pub(super) eng: &'x mut Engine<'c, 'a>,
    pub(super) values: &'x [(&'x str, Result<V, Fail>)],
}

impl<'c, 'a: 'c> Reads<'c, 'a> for Given<'_, 'c, 'a> {
    fn scalar(&mut self, e: &Expr, _: &Scope) -> Result<V, Fail> {
        match e {
            Expr::Name { name, .. } => match self
                .values
                .iter()
                .rev()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
            {
                Some((_, v)) => v.clone(),
                None => unsupported(format!("`{name}` is not a value the preview evaluates")),
            },
            Expr::Number { text, .. } => match V::literal(text) {
                Some(v) => Ok(v),
                None => unsupported(format!("number `{text}`")),
            },
            Expr::Str { value, .. } => Ok(V::Text(value.clone())),
            Expr::Bool { value, .. } => Ok(V::Bool(*value)),
            Expr::Date { serial, .. } => Ok(V::Date(*serial)),
            _ => unsupported("an argument that is not a value"),
        }
    }

    fn listed(&mut self, f: &str, _: &Expr, _: &Scope) -> Result<Vec<Vec<V>>, Fail> {
        unsupported(format!("{f}() of a table, among values"))
    }

    fn eng(&mut self) -> &mut Engine<'c, 'a> {
        self.eng
    }
}

/// Whether `up` with `n` arguments is one of them.
pub(super) fn handles(up: &str, n: usize) -> bool {
    matches!(
        up,
        "DIVIDE"
            | "CURRENCY"
            | "IF"
            | "IF.EAGER"
            | "SWITCH"
            | "ISBLANK"
            | "COALESCE"
            | "BLANK"
            | "TRUE"
            | "FALSE"
            | "NOT"
            | "AND"
            | "OR"
            | "ABS"
            | "INT"
            | "SIGN"
            | "ROUND"
            | "DATE"
            | "YEAR"
            | "MONTH"
            | "DAY"
            | "QUARTER"
            | "EOMONTH"
            | "EDATE"
            | "DATEDIFF"
            | "ISAFTER"
            | "ISONORAFTER"
    ) || (up == "MIN" || up == "MAX") && n == 2
        || of_session(up)
        || text::handles(up)
        || math::handles(up)
        || finance::handles(up)
        || stats::handles(up)
}

/// The value of `call`, a function of the variables `values` and of constants.
pub(super) fn of_given(
    eng: &mut Engine<'_, '_>,
    call: &Expr,
    values: &[(&str, Result<V, Fail>)],
) -> Result<V, Fail> {
    let Expr::Call { name, args, .. } = call else {
        return unsupported("a call that is not one");
    };
    let up = name.to_ascii_uppercase();
    if !handles(&up, args.len()) {
        return unsupported(format!("{up}() is not evaluated by the preview"));
    }
    let (fc, env) = (FCtx::default(), Env::new());
    let s = Scope {
        fc: &fc,
        rc: &[],
        env: &env,
        depth: 0,
        mdepth: 0,
    };
    function(&mut Given { eng, values }, &up, args, &s)
}

/// The value of the function `up` ([`handles`]) of `args`, which `r` reads in `s`.
pub(super) fn function<'c, 'a: 'c>(
    r: &mut impl Reads<'c, 'a>,
    up: &str,
    args: &[Option<Expr>],
    s: &Scope,
) -> Result<V, Fail> {
    let n = args.len();
    match up {
        "DIVIDE" => {
            let va = r.scalar(need(args, 0, up)?, s)?;
            let vb = r.scalar(need(args, 1, up)?, s)?;
            match (divide(&va, &vb)?, arg(args, 2)) {
                (Some(v), _) => Ok(v),
                (None, Some(alt)) => r.scalar(alt, s),
                (None, None) => Ok(V::Blank),
            }
        }
        "CURRENCY" => match r.scalar(need(args, 0, up)?, s)? {
            V::Blank => Ok(V::Blank),
            v @ (V::Cur(_) | V::Large(_)) => Ok(v),
            v => match num(&v)?.map(currency::from_f64) {
                Some(Some(n)) => Ok(V::Cur(n)),
                _ => overflow(),
            },
        },
        "IF" | "IF.EAGER" => {
            let c = truth(&r.scalar(need(args, 0, up)?, s)?)?;
            if c {
                r.scalar(need(args, 1, up)?, s)
            } else {
                match arg(args, 2) {
                    Some(x) => r.scalar(x, s),
                    None => Ok(V::Blank),
                }
            }
        }
        "SWITCH" => {
            let v = r.scalar(need(args, 0, up)?, s)?;
            let mut i = 1usize;
            while i.saturating_add(1) < n {
                let w = r.scalar(need(args, i, up)?, s)?;
                let hit = if v.is_blank() || w.is_blank() {
                    v.is_blank() && w.is_blank()
                } else {
                    equal_vals(&v, &w)?
                };
                if hit {
                    return r.scalar(need(args, i.saturating_add(1), up)?, s);
                }
                i = i.saturating_add(2);
            }
            match arg(args, i).filter(|_| i < n) {
                Some(x) => r.scalar(x, s),
                None => Ok(V::Blank),
            }
        }
        "ISBLANK" => Ok(V::Bool(r.scalar(need(args, 0, up)?, s)?.is_blank())),
        "COALESCE" => {
            for a in args.iter().flatten() {
                let v = r.scalar(a, s)?;
                if !v.is_blank() {
                    return Ok(v);
                }
            }
            Ok(V::Blank)
        }
        "BLANK" => Ok(V::Blank),
        "TRUE" => Ok(V::Bool(true)),
        "FALSE" => Ok(V::Bool(false)),
        "NOT" => Ok(V::Bool(!truth(&r.scalar(need(args, 0, up)?, s)?)?)),
        "AND" | "OR" => {
            let a = truth(&r.scalar(need(args, 0, up)?, s)?)?;
            // (OR stops at the first TRUE, as its page says; that of AND does not say)
            if up == "OR" && a {
                return Ok(V::Bool(true));
            }
            let b = truth(&r.scalar(need(args, 1, up)?, s)?)?;
            Ok(V::Bool(if up == "AND" { a && b } else { b }))
        }
        "MIN" | "MAX" => {
            let a = r.scalar(need(args, 0, up)?, s)?;
            let b = r.scalar(need(args, 1, up)?, s)?;
            least_or_greatest(up == "MIN", &a, &b, |left| {
                let e = arg(args, usize::from(!left))?;
                r.eng().kind_in(e, (s.rc, Some(s.fc)), s.env)
            })
        }
        "ABS" | "INT" | "SIGN" => abs_int_sign(up, &r.scalar(need(args, 0, up)?, s)?),
        "ROUND" => {
            let v = r.scalar(need(args, 0, up)?, s)?;
            let digits = match arg(args, 1) {
                Some(d) => r.scalar(d, s)?,
                None => V::Blank,
            };
            round(&v, &digits)
        }
        "DATE" => {
            // Arguments are rounded half away from zero; years 0–49 are 2000–2049, 50–99 are
            // 1950–1999 and negative years count back from 1900; months and days out of range
            // carry into the next or previous ones, but a day of 0 is an error, and so is a
            // result after 9999 (Desktop 2.159).
            let mut part = [0i64; 3];
            for (i, slot) in part.iter_mut().enumerate() {
                let x = num(&r.scalar(need(args, i, up)?, s)?)?.unwrap_or(0.0);
                if !x.is_finite() || x.abs() > 1.0e6 {
                    return dax_error("DATE() argument out of range");
                }
                *slot = x.round() as i64;
            }
            let [y, m, d] = part;
            let y = match y {
                0..=49 => y + 2000,
                50..=99 => y + 1900,
                _ if y < 0 => y + 1900,
                _ => y,
            };
            if d == 0 || !(1..=9999).contains(&y) {
                return dax_error("an argument of DATE() is out of range");
            }
            let mi = y * 12 + m - 1;
            let x = month_start(mi) + d - 1;
            if ymd(x).0 > 9999 || x < -657_434 {
                return dax_error("an argument of DATE() is out of range");
            }
            Ok(V::Date(x as f64))
        }
        "YEAR" | "MONTH" | "DAY" | "QUARTER" => date_part(up, &r.scalar(need(args, 0, up)?, s)?),
        "EOMONTH" | "EDATE" => {
            let day = r.scalar(need(args, 0, up)?, s)?;
            if day_of(&day)?.is_none() {
                return Ok(V::Blank);
            }
            shift_month(up, &day, &r.scalar(need(args, 1, up)?, s)?)
        }
        _ if of_session(up) => r.eng().session_value(up),
        "DATEDIFF" => datediff(r, args, s),
        "ISAFTER" | "ISONORAFTER" => {
            for (a, b, descending) in pairs(up, args)? {
                let (a, b) = (r.scalar(a, s)?, r.scalar(b, s)?);
                let o = sorted(r.eng().lang, &a, &b)?;
                if o != Ordering::Equal {
                    return Ok(V::Bool((o == Ordering::Greater) != descending));
                }
            }
            Ok(V::Bool(up == "ISONORAFTER"))
        }
        _ if text::handles(up) => text::function(r, up, args, s),
        _ if math::handles(up) => math::function(r, up, args, s),
        _ if finance::handles(up) => finance::function(r, up, args, s),
        _ if stats::handles(up) => stats::function(r, up, args, s),
        _ => unsupported(format!("{up}() is not evaluated by the preview")),
    }
}

fn datediff<'c, 'a: 'c>(r: &mut impl Reads<'c, 'a>, args: &[Option<Expr>], s: &Scope) -> Result<V, Fail> {
    let a = r.scalar(need(args, 0, "DATEDIFF")?, s)?;
    date_of(&a)?;
    let b = r.scalar(need(args, 1, "DATEDIFF")?, s)?;
    // (a text that is no date is an error, beside a blank too)
    if let (None, _) | (_, None) = (date_of(&a)?, date_of(&b)?) {
        return Ok(V::Blank);
    }
    let Some(unit) = need(args, 2, "DATEDIFF").map(keyword)? else {
        return unsupported("DATEDIFF() with an interval that is not a keyword");
    };
    date_diff(&unit, &a, &b)
}
