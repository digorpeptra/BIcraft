//! The texts of error bars: the labels at their ends (`error.labelShow`, `error.labelFormat`) and
//! their tooltip rows (`error.tooltipShow`, `error.tooltipFormat`). The four formats are the public
//! report theme schema's; Microsoft Learn ("Use the Analytics pane", *Add error bars*) says what
//! each one shows: the range as one text, both bounds, the distance of each bound from the
//! measure, or that distance as a percentage. Which one an unset format means is BIcraft's choice
//! (both bounds), not read from Power BI Desktop (docs/gaps.md G56).
//!
//! Role: format value label

/// How a bound is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum BoundFormat {
    /// Each bound's value.
    #[default]
    Absolute,
    /// Each bound's distance from the value.
    RelativeNumeric,
    /// That distance over the value's size.
    RelativePercentage,
    /// `lower – upper`, one text.
    Range,
}

impl BoundFormat {
    /// The format of a theme schema name (unknown or unset: both bounds).
    pub(crate) fn of(name: &str) -> BoundFormat {
        match name {
            "relativeNumeric" => BoundFormat::RelativeNumeric,
            "relativePercentage" => BoundFormat::RelativePercentage,
            "range" => BoundFormat::Range,
            _ => BoundFormat::Absolute,
        }
    }
}

/// One point's texts: the upper bound's (the range's, when both bounds are one text) and the
/// lower bound's. `num` writes a value as the series', `pct` a ratio as a percentage. A bound
/// that is not there, or a percentage of zero, has no text.
pub(crate) fn texts(
    how: BoundFormat,
    value: f64,
    upper: Option<f64>,
    lower: Option<f64>,
    num: &dyn Fn(f64) -> String,
    pct: &dyn Fn(f64) -> String,
) -> (Option<String>, Option<String>) {
    let signed = |d: f64, t: String| if d > 0.0 { format!("+{t}") } else { t };
    let one = |b: f64| -> Option<String> {
        let d = b - value;
        match how {
            BoundFormat::Absolute | BoundFormat::Range => Some(num(b)),
            BoundFormat::RelativeNumeric => Some(signed(d, num(d))),
            BoundFormat::RelativePercentage if value == 0.0 => None,
            BoundFormat::RelativePercentage => Some(signed(d, pct(d / value.abs()))),
        }
    };
    if how == BoundFormat::Range
        && let (Some(u), Some(l)) = (upper, lower)
    {
        return (Some(format!("{} – {}", num(l), num(u))), None);
    }
    (upper.and_then(one), lower.and_then(one))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_format_writes_the_bounds_as_learn_describes_it() {
        let num = |x: f64| format!("{x}");
        let pct = |x: f64| format!("{}%", x * 100.0);
        let t = |how: &str, v, u, l| {
            let (a, b) = texts(BoundFormat::of(how), v, u, l, &num, &pct);
            (a.unwrap_or_default(), b.unwrap_or_default())
        };
        let s = |a: &str, b: &str| (a.to_string(), b.to_string());
        // the value 80, its bounds 100 and 60: 20 away on each side, 20 / 80 = 25 %
        assert_eq!(t("absolute", 80.0, Some(100.0), Some(60.0)), s("100", "60"));
        assert_eq!(
            t("relativeNumeric", 80.0, Some(100.0), Some(60.0)),
            s("+20", "-20")
        );
        assert_eq!(
            t("relativePercentage", 80.0, Some(100.0), Some(60.0)),
            s("+25%", "-25%")
        );
        assert_eq!(t("range", 80.0, Some(100.0), Some(60.0)), s("60 – 100", ""));
        // a negative value: the percentage keeps the distance's sign
        assert_eq!(
            t("relativePercentage", -80.0, Some(-60.0), Some(-100.0)),
            s("+25%", "-25%")
        );
        // no percentage of zero, and a range missing a bound is that bound alone
        assert_eq!(t("relativePercentage", 0.0, Some(5.0), Some(-5.0)), s("", ""));
        assert_eq!(t("range", 80.0, None, Some(60.0)), s("", "60"));
    }
}
