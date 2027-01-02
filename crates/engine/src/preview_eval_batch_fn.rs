//! The scalar functions of the plan by blocks (`docs/dev/engine.md`, "Add a function"): each a function of values that
//! any thread may call, made of the evaluator's own. One not listed here is asked of the evaluator itself,
//! once for each different value ([`bridged`]).
//!
//! Role: evaluate dax-expression scalar

use bicraft_scan::pool::Once as _;
use std::borrow::Cow;
use std::sync::Arc;

use bicraft_dax::ast::Expr;
use bicraft_locale::Locale;
use bicraft_locale::collation::TextOrder;
use bicraft_model::DataType;
use bicraft_vertipaq::system::TextStorage;

use super::super::currency::Kind;
use super::super::storage::{pure_function, word_argument};
use super::super::tables::{as_type, in_a_column, turns};
use super::super::values::{date_number, date_of_numbers};
use super::super::{
    CONVERT_LOCALE, Fail, INTERVALS, V, abs_int_sign, arith, compare_vals, date_diff, date_of, dax_error,
    equal_vals, holds, keyword, least_or_greatest, math, negate, num, round, same_value, shift_month,
    strictly_equal, text, text_of, truth, whole_pair,
};
use super::cols::{Args, Wrong, caught};

/// A function of the values of a row. It reads its arguments as the evaluator does, in its order and none that it
/// does not read: the error of an argument is met there or never.
pub(super) type Kernel = Arc<dyn Fn(&Args) -> Result<V, Wrong> + Send + Sync>;

/// What the functions know of the model.
#[derive(Clone)]
pub(super) struct Known {
    pub(super) lang: TextOrder,
    /// The model's culture, for `FORMAT` and `VALUE`; `None`: no data for it.
    pub(super) culture: Option<&'static Locale>,
    /// The language texts and values are converted in.
    pub(super) convert: &'static Locale,
    /// `INT`, the same wherever a question has it ([`Known::is_int`]).
    pub(super) int: Kernel,
    /// [`as_currency`], the same wherever a question has it ([`Known::is_amount`]).
    pub(super) amount: Kernel,
    pub(super) keys: Arc<TextStorage>,
}

fn told(r: Result<V, Fail>) -> Result<V, Wrong> {
    r.map_err(Wrong::from)
}

fn wrong<R>(why: impl Into<String>) -> Result<R, Wrong> {
    dax_error(why).map_err(Wrong::from)
}

/// `f` with the conversions of texts in the language of the evaluation: a worker does not know it.
pub(super) fn converting<R>(loc: &'static Locale, f: impl FnOnce() -> R) -> R {
    let before = CONVERT_LOCALE.with(|c| c.replace(loc));
    let r = f();
    CONVERT_LOCALE.with(|c| c.set(before));
    r
}

/// An operator of a comparison.
pub(super) fn comparison(op: &str, stored: bool, k: &Known) -> Option<Kernel> {
    let op: &'static str = ["=", "==", "<>", "<", "<=", ">", ">="]
        .into_iter()
        .find(|o| *o == op)?;
    let (lang, keys) = (k.lang, Arc::clone(&k.keys));
    Some(Arc::new(move |v| {
        let (a, b) = (v.get(0)?, v.get(1)?);
        let texts = matches!((a, b), (V::Text(_), V::Text(_)));
        told(match op {
            "=" | "==" | "<>" if stored && texts => {
                same_value(a, b, &keys, true).map(|same| V::Bool(same != (op == "<>")))
            }
            "==" => strictly_equal(a, b).map(V::Bool),
            "=" => equal_vals(a, b).map(V::Bool),
            "<>" => equal_vals(a, b).map(|x| V::Bool(!x)),
            _ => compare_vals(lang, a, b).map(|o| V::Bool(holds(op, o))),
        })
    }))
}

/// An operator of arithmetic, or `&`; `of`: the types of its sides by their expressions, where they are known.
pub(super) fn arithmetic(op: &str, of: (Option<Kind>, Option<Kind>), k: &Known) -> Option<Kernel> {
    let op: &'static str = ["+", "-", "*", "/", "^", "&"].into_iter().find(|o| *o == op)?;
    let convert = k.convert;
    Some(Arc::new(move |v| {
        let (a, b) = (v.get(0)?, v.get(1)?);
        // (two plain numbers far from what a double holds)
        if let (V::Num(x), V::Num(y)) = (a, b) {
            let r = match op {
                "+" => x + y,
                "-" => x - y,
                "*" => x * y,
                "/" => return Ok(V::Num(x / y)),
                _ => f64::NAN,
            };
            if r.abs() < 1.0e15 {
                return Ok(V::Num(r));
            }
        }
        told(converting(convert, || {
            arith(op, a, b, |left| if left { of.0 } else { of.1 })
        }))
    }))
}

/// `NOT`, or a sign.
pub(super) fn unary(op: &str) -> Option<Kernel> {
    Some(match op {
        "-" => Arc::new(|v| told(negate(v.get(0)?))),
        "NOT" => Arc::new(|v| told(truth(v.get(0)?).map(|x| V::Bool(!x)))),
        _ => return None,
    })
}

/// `ISBLANK`.
pub(super) fn blank() -> Kernel {
    Arc::new(|v| Ok(V::Bool(v.get(0)?.is_blank())))
}

/// A value as a condition.
pub(super) fn condition() -> Kernel {
    Arc::new(|v| told(truth(v.get(0)?).map(V::Bool)))
}

/// `&&` (`true`) or `||`, whose second side is read where the first does not settle it.
pub(super) fn joined(and: bool) -> Kernel {
    Arc::new(move |v| {
        let first = truth(v.get(0)?)?;
        if first != and {
            return Ok(V::Bool(first));
        }
        told(truth(v.get(1)?).map(V::Bool))
    })
}

/// Operators of two sides, each of what those before it gave and of the next argument.
pub(super) fn one_after_the_other(steps: Vec<Kernel>) -> Kernel {
    Arc::new(move |v| {
        let mut made = v.get(0).cloned();
        for (i, step) in steps.iter().enumerate() {
            let next = v.get(i.saturating_add(1)).cloned();
            made = step(&Args::of(&[made.map(Cow::Owned), next.map(Cow::Owned)]));
        }
        made
    })
}

/// A value `IFERROR` does not keep, though it is no error: a division by zero of decimal numbers.
pub(super) fn endless(v: &V) -> bool {
    matches!(v, V::Num(x) if !x.is_finite())
}

/// `IFERROR`, or `ISERROR` (`false`), of a value.
pub(super) fn catching(instead: bool) -> Kernel {
    Arc::new(move |v| match v.get(0) {
        Ok(x) if !endless(x) => Ok(if instead { x.clone() } else { V::Bool(false) }),
        Err(e) if !caught(&e) => Err(e),
        _ if instead => v.get(1).cloned(),
        _ => Ok(V::Bool(true)),
    })
}

/// `DIVIDE`, the same wherever a question has it ([`is_division`]).
pub(super) fn division() -> Kernel {
    static ONE: std::sync::OnceLock<Kernel> = std::sync::OnceLock::new();
    let one = || -> Kernel {
        Arc::new(|v| match super::super::divide(v.get(0)?, v.get(1)?)? {
            Some(r) => Ok(r),
            None => v.get(2).cloned(),
        })
    };
    Arc::clone(ONE.once(one))
}

/// `ROUND`, the same wherever a question has it ([`is_rounding`]).
fn rounding() -> Kernel {
    static ONE: std::sync::OnceLock<Kernel> = std::sync::OnceLock::new();
    Arc::clone(ONE.once(|| Arc::new(|v| told(round(v.get(0)?, v.get(1)?)))))
}

/// Whether `k` is `ROUND`.
pub(super) fn is_rounding(k: &Kernel) -> bool {
    is_one(k, &rounding())
}

/// Whether two are one, not only alike.
pub(super) fn is_one(a: &Kernel, b: &Kernel) -> bool {
    std::ptr::addr_eq(Arc::as_ptr(a), Arc::as_ptr(b))
}

/// Whether `k` is `DIVIDE`.
pub(super) fn is_division(k: &Kernel) -> bool {
    is_one(k, &division())
}

/// `INT`, in the language `convert` for the texts it is given.
pub(super) fn int(convert: &'static Locale) -> Kernel {
    Arc::new(move |v| {
        let x = v.get(0)?;
        converting(convert, || told(abs_int_sign("INT", x)))
    })
}

impl Known {
    /// Whether `k` is `INT`.
    pub(super) fn is_int(&self, k: &Kernel) -> bool {
        is_one(k, &self.int)
    }

    /// Whether `k` is [`as_currency`].
    pub(super) fn is_amount(&self, k: &Kernel) -> bool {
        is_one(k, &self.amount)
    }
}

/// A whole number of an expression that is a Currency by its type, as one (`Engine::as_currency`).
pub(super) fn as_currency() -> Kernel {
    Arc::new(|v| {
        let v = v.get(0)?;
        let whole = match v {
            V::Num(_) | V::Whole(_) => v.as_whole(),
            _ => None,
        };
        Ok(whole.map_or_else(|| v.clone(), |n| V::amount(super::super::whole::units_of(n))))
    })
}

/// The same for a value of a column of the type `to` (`tables::in_a_column`).
pub(super) fn turned_in_a_column(own: DataType, to: DataType) -> Option<Kernel> {
    turns(own, to).then(|| Arc::new(move |v: &Args| Ok(in_a_column(v.get(0)?, own, to))) as Kernel)
}

/// What makes a value of the type `to` of one of the type `own`; `None`: it is one already, or keeps its own.
pub(super) fn turned_to(own: DataType, to: DataType) -> Option<Kernel> {
    turns(own, to).then(|| Arc::new(move |v: &Args| Ok(as_type(v.get(0)?, own, to))) as Kernel)
}

/// A number to rank by, as the evaluator compares it: a blank is zero, a text the number it writes.
pub(super) fn rankable() -> Kernel {
    Arc::new(|v| {
        Ok(match v.get(0)? {
            v @ (V::Whole(_) | V::Cur(_) | V::Large(_)) => v.clone(),
            v => V::Num(num(v)?.unwrap_or(0.0)),
        })
    })
}

/// `x IN {…}`: the constants listed.
pub(super) fn listed(of: Vec<V>, stored: bool, k: &Known) -> Kernel {
    let keys = Arc::clone(&k.keys);
    Arc::new(move |v| {
        let x = v.get(0)?;
        for b in &of {
            let same = match stored {
                true => same_value(x, b, &keys, true),
                false => strictly_equal(x, b),
            };
            if same? {
                return Ok(V::Bool(true));
            }
        }
        Ok(V::Bool(false))
    })
}

/// Whether the first `width` values are together one of the rows that the others make.
pub(super) fn listed_together(width: usize, stored: bool, k: &Known) -> Kernel {
    let keys = Arc::clone(&k.keys);
    Arc::new(move |v| {
        let mut at = width;
        // (every value of a table is read, the row's before it)
        for i in 0..v.count() {
            v.get(i)?;
        }
        while at < v.count() {
            let mut all = true;
            for i in 0..width {
                let (a, b) = (v.get(i)?, v.get(at.saturating_add(i))?);
                let same = match stored {
                    true => same_value(a, b, &keys, true),
                    false => strictly_equal(a, b),
                };
                if !same? {
                    all = false;
                    break;
                }
            }
            if all {
                return Ok(V::Bool(true));
            }
            at = at.saturating_add(width.max(1));
        }
        Ok(V::Bool(false))
    })
}

/// The characters a number asks for; an error past the largest.
pub(super) fn count(v: &V) -> Result<i64, Wrong> {
    let x = num(v)?.unwrap_or(0.0);
    if !x.is_finite() || x.abs() > 1.0e9 {
        return wrong("a number out of range");
    }
    Ok(x.trunc() as i64)
}

/// [`count`] of `LEFT`, `RIGHT` and `MID` ([`pieces::nearest`]).
pub(super) fn nearest(v: &V) -> Result<i64, Wrong> {
    let x = num(v)?.unwrap_or(0.0);
    if !x.is_finite() || x.abs() > 1.0e9 {
        return wrong("a number out of range");
    }
    Ok(super::super::pieces::nearest(x) as i64)
}

/// The function `up` of values, called on any thread; `with`: its arguments that are constants; `of`: the types of
/// the first two by their expressions, where they are known. `None`: it is asked of the evaluator ([`bridged`]).
pub(super) fn kernel(
    up: &str,
    with: &[Option<V>],
    of: (Option<Kind>, Option<Kind>),
    k: &Known,
) -> Option<Kernel> {
    let n = with.len();
    let convert = k.convert;
    let whole = move |a: &V, b: &V| {
        let is = |left: bool| Some((if left { of.0 } else { of.1 })? == Kind::Int);
        whole_pair(a, b, is)
    };
    fn words<'v>(v: Result<&'v V, Wrong>, convert: &'static Locale) -> Result<Cow<'v, str>, Wrong> {
        Ok(match v? {
            V::Text(t) => Cow::Borrowed(t),
            other => Cow::Owned(converting(convert, || text_of(other))),
        })
    }
    Some(match (up, n) {
        // (the error a text asks for)
        ("ERROR", 1) => Arc::new(move |v| wrong(words(v.get(0), convert)?)),
        ("VALUE", 1) => {
            let culture = k.culture?;
            Arc::new(move |v| {
                let v = v.get(0)?;
                let loc = if matches!(v, V::Text(_)) {
                    culture
                } else {
                    Locale::en_us()
                };
                converting(convert, || told(text::value_of(v, loc)))
            })
        }
        ("ISBLANK", 1) => return Some(blank()),
        ("NOT", 1) => return unary("NOT"),
        ("SQRT", 1) => Arc::new(|v| told(text::sqrt(v.get(0)?))),
        ("EXP", 1) => Arc::new(|v| told(math::exp(v.get(0)?))),
        ("LN" | "LOG10" | "LOG", 1) => {
            let up = ["LN", "LOG10", "LOG"].into_iter().find(|f| *f == up)?;
            Arc::new(move |v| told(math::log_of(up, v.get(0)?)))
        }
        ("INT", 1) => return Some(Arc::clone(&k.int)),
        ("ABS" | "SIGN", 1) => {
            let up = ["ABS", "SIGN"].into_iter().find(|f| *f == up)?;
            Arc::new(move |v| {
                let x = v.get(0)?;
                converting(convert, || told(abs_int_sign(up, x)))
            })
        }
        ("POWER", 2) => Arc::new(|v| told(text::power(v.get(0)?, v.get(1)?))),
        ("ROUND", 2) => return Some(rounding()),
        // (each argument is judged before the next is read)
        ("DATE", 3) => Arc::new(|v| {
            let mut part = [0i64; 3];
            for (i, slot) in part.iter_mut().enumerate() {
                *slot = date_number(v.get(i)?).map_err(Wrong::from)?;
            }
            told(date_of_numbers(part))
        }),
        ("EDATE" | "EOMONTH", 2) => {
            let up = ["EDATE", "EOMONTH"].into_iter().find(|f| *f == up)?;
            Arc::new(move |v| {
                let (x, k) = (v.get(0)?, v.get(1)?);
                converting(convert, || told(shift_month(up, x, k)))
            })
        }
        ("TRUNC" | "ROUNDUP" | "ROUNDDOWN", 1 | 2) => {
            let up = ["TRUNC", "ROUNDUP", "ROUNDDOWN"].into_iter().find(|f| *f == up)?;
            Arc::new(move |v| {
                let x = v.get(0)?;
                num(x)?;
                told(text::round_towards(up, x, v.get(1)?))
            })
        }
        ("QUOTIENT", 2) => Arc::new(move |v| {
            let (a, b) = (v.get(0)?, v.get(1)?);
            match math::of_wholes("QUOTIENT", whole(a, b))? {
                Some(q) => Ok(q),
                None => told(math::quotient("QUOTIENT", a, b)),
            }
        }),
        ("CEILING" | "FLOOR" | "MROUND", 2) => {
            let up = ["CEILING", "FLOOR", "MROUND"].into_iter().find(|f| *f == up)?;
            Arc::new(move |v| {
                let (a, b) = (v.get(0)?, v.get(1)?);
                match math::of_wholes(up, whole(a, b))? {
                    Some(r) => Ok(r),
                    None => told(math::to_multiple(up, a, b)),
                }
            })
        }
        ("MOD" | "MIN" | "MAX", 2) => {
            let up = ["MOD", "MIN", "MAX"].into_iter().find(|f| *f == up)?;
            Arc::new(move |v| {
                let (a, b) = (v.get(0)?, v.get(1)?);
                told(match up {
                    "MOD" => text::modulo(a, b, whole(a, b)),
                    _ => least_or_greatest(up == "MIN", a, b, |left| if left { of.0 } else { of.1 }),
                })
            })
        }
        _ => return None,
    })
}

/// Whether a value is of the type the function `up` asks about: by what it is or, for a number that may be of two, by the type of
/// its expression (`whole`: whole numbers; `None`: not known).
pub(super) fn of_type(up: &str, whole: Option<bool>) -> Kernel {
    let up = up.to_string();
    Arc::new(move |v| {
        let v = v.get(0)?;
        let is_whole = match (up.as_str(), v) {
            ("ISNUMERIC", v) => {
                return Ok(V::Bool(matches!(
                    v,
                    V::Num(_) | V::Whole(_) | V::Cur(_) | V::Large(_) | V::Date(_)
                )));
            }
            ("ISCURRENCY" | "ISDECIMAL", v) => return Ok(V::Bool(v.is_amount())),
            (_, V::Whole(_)) => true,
            (_, V::Num(x)) => match whole {
                Some(whole) => whole,
                None if x.fract() != 0.0 || !x.is_finite() => false,
                None => {
                    return Err(Wrong::new(Fail::Unsupported(format!(
                        "{up}() of a number whose type, whole or decimal, is not known before it is evaluated"
                    ))));
                }
            },
            _ => return Ok(V::Bool(false)),
        };
        Ok(V::Bool(is_whole == (up != "ISDOUBLE")))
    })
}

/// `DATEDIFF` in the unit `unit`.
pub(super) fn difference(unit: &Expr) -> Option<Kernel> {
    let unit = keyword(unit)?;
    let unit = INTERVALS.into_iter().find(|u| *u == unit)?;
    Some(Arc::new(move |v| {
        let a = v.get(0)?;
        date_of(a)?;
        told(date_diff(unit, a, v.get(1)?))
    }))
}

/// `PATHITEM` or `PATHITEMREVERSE` with the word that says the type of the item (`TEXT`, `INTEGER`) as the number it is
/// (<https://learn.microsoft.com/dax/pathitem-function-dax>); `None`: there is no such word.
pub(super) fn path_type_told(e: &Expr) -> Option<Expr> {
    let Expr::Call { name, args, .. } = e else {
        return None;
    };
    if !["PATHITEM", "PATHITEMREVERSE"]
        .iter()
        .any(|f| name.eq_ignore_ascii_case(f))
    {
        return None;
    }
    let word = args.get(2)?.as_ref()?;
    let number = match keyword(word)?.as_str() {
        "INTEGER" => "1",
        "TEXT" => "0",
        _ => return None,
    };
    let mut told = e.clone();
    if let Expr::Call { args, .. } = &mut told
        && let Some(a) = args.get_mut(2)
    {
        *a = Some(Expr::Number {
            text: number.to_string(),
            span: word.span(),
        });
    }
    Some(told)
}

/// The call `e` with a variable in the place of each argument, for the evaluator to be asked of values: the
/// variables' names, and which arguments they stand for. `None`: it reads more than its arguments' values.
pub(super) fn bridged(e: &Expr) -> Option<(Expr, Vec<String>, Vec<usize>)> {
    let Expr::Call {
        name,
        name_span,
        args,
        span,
    } = e
    else {
        return None;
    };
    let up = name.to_ascii_uppercase();
    // (an error is not a value; the type of an expression is not its value's)
    let more = [
        "IFERROR",
        "ISERROR",
        "NETWORKDAYS",
        "ISNUMERIC",
        "ISINTEGER",
        "ISINT64",
        "ISDOUBLE",
        "ISDECIMAL",
        "ISCURRENCY",
    ];
    if !pure_function(&up, args.len()) || more.contains(&up.as_str()) {
        return None;
    }
    let (mut names, mut which, mut made) = (Vec::new(), Vec::new(), Vec::new());
    for (i, a) in args.iter().enumerate() {
        made.push(match a {
            Some(a) if word_argument(&up, i) => Some(a.clone()),
            Some(_) => {
                let name = format!("\u{1}batch{i}");
                names.push(name.clone());
                which.push(i);
                Some(Expr::Name {
                    name,
                    quoted: false,
                    span: *span,
                })
            }
            None => None,
        });
    }
    let call = Expr::Call {
        name: name.clone(),
        name_span: *name_span,
        args: made,
        span: *span,
    };
    Some((call, names, which))
}
