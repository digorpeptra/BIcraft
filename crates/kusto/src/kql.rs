//! KQL for the queries the evaluator folds ([`RemoteQuery`]) and for navigation (Microsoft
//! Learn, *Kusto Query Language*: `where`, `sort`, `top`, `take`, `project`, `summarize`, entity
//! names, string literals; docs/formats/kusto.md).
//!
//! The folded query is the table (or the query the connector call gave) followed by tabular
//! operators, in M's order: `| where …` (every filter, `and`), then `| sort by …` or
//! `| top n by …` with M's null order written out (`asc nulls first`, `desc nulls last`), or
//! `| take n`, then `| project …` of the columns kept. A grouping is
//! `| summarize … by …`, then `| project` of M's values:
//!
//! - `List.Sum([c])` is `sum(c)` guarded by `countif(isnotnull(c))`, so a group whose values are
//!   all null gives null (M) rather than KQL's sum of nothing; `List.Min`/`List.Max` are `min`/
//!   `max` (which skip nulls); `List.NonNullCount` is `countif(isnotnull(c))`; `Table.RowCount`
//!   is `count()`;
//! - without keys, KQL's `summarize` gives one row even for no rows; M gives none, so a
//!   `count()` column is kept and `| where` drops a group of no rows;
//! - a comparison with null is false in KQL, so `<>` is written `(c != v or isnull(c))`, which
//!   keeps nulls as M does; `=` and the orders drop them, as M does;
//! - names are quoted `['name']` (a `'` or `\` escaped), texts `'…'` with `\` escapes (control
//!   characters as `\uXXXX`); `==` compares text case-sensitively, as M does; a date is
//!   `datetime(yyyy-mm-dd)`;
//! - order comparisons of text, joins and row expressions are not written (the connector does
//!   not offer them: [`crate`]'s `folds_*`).
//!
//! Role: write query

use bicraft_data::connect::{AggFn, CmpOp, Grouping, Literal, Pred, RemoteColumn, RemoteQuery, RemoteType};

/// `['name']`.
pub fn ident(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    out.push_str("['");
    for c in name.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push_str("']");
    out
}

/// `'text'`: `\` and `'` escaped by a backslash, control characters as `\uXXXX` (a character
/// past the Basic Multilingual Plane is not a control character and stays as it is).
pub fn text_literal(t: &str) -> String {
    let mut out = String::with_capacity(t.len() + 2);
    out.push('\'');
    for c in t.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

fn literal(v: &Literal) -> Result<String, String> {
    Ok(match v {
        Literal::Logical(b) => if *b { "true" } else { "false" }.to_string(),
        Literal::Int(n) => n.to_string(),
        Literal::DateTime { .. } | Literal::Time(_) | Literal::Duration(_) | Literal::Fraction { .. } => {
            return Err(bicraft_data::connect::NO_DATETIME_LITERAL.into());
        }
        Literal::Text(t) => text_literal(t),
        Literal::Date { year, month, day } => {
            if !(1..=9999).contains(year) {
                return Err(format!("the year {year} is outside Kusto's dates (1–9999)"));
            }
            format!("datetime({year:04}-{month:02}-{day:02})")
        }
    })
}

fn column<'c>(columns: &'c [RemoteColumn], name: &str) -> Result<&'c RemoteColumn, String> {
    columns
        .iter()
        .find(|c| c.name == name)
        .ok_or_else(|| format!("no column `{name}`"))
}

/// One filter in KQL.
fn pred(p: &Pred, columns: &[RemoteColumn]) -> Result<String, String> {
    Ok(match p {
        Pred::Compare { column: c, op, value } => {
            let col = column(columns, c)?;
            if col.ty == RemoteType::Text && !matches!(op, CmpOp::Eq | CmpOp::Ne) {
                return Err("KQL's order of text is not written".into());
            }
            let (c, v) = (ident(c), literal(value)?);
            match op {
                CmpOp::Eq => format!("{c} == {v}"),
                CmpOp::Ne => format!("({c} != {v} or isnull({c}))"),
                CmpOp::Lt => format!("{c} < {v}"),
                CmpOp::Le => format!("{c} <= {v}"),
                CmpOp::Gt => format!("{c} > {v}"),
                CmpOp::Ge => format!("{c} >= {v}"),
            }
        }
        Pred::IsNull(c) => format!("isnull({})", ident(&column(columns, c)?.name)),
        Pred::NotNull(c) => format!("isnotnull({})", ident(&column(columns, c)?.name)),
        Pred::And(ps) | Pred::Or(ps) if ps.is_empty() => if matches!(p, Pred::And(_)) {
            "true"
        } else {
            "false"
        }
        .to_string(),
        Pred::And(ps) | Pred::Or(ps) => {
            let sep = if matches!(p, Pred::And(_)) {
                " and "
            } else {
                " or "
            };
            let parts = ps
                .iter()
                .map(|x| pred(x, columns))
                .collect::<Result<Vec<_>, _>>()?;
            format!("({})", parts.join(sep))
        }
        Pred::In { column: c, values } => {
            column(columns, c)?;
            if values.is_empty() {
                "false".to_string()
            } else {
                let vs = values.iter().map(literal).collect::<Result<Vec<_>, _>>()?;
                format!("{} in ({})", ident(c), vs.join(", "))
            }
        }
        Pred::Collated { .. } => return Err("Kusto compares text without a collation".into()),
        Pred::AnyCase { .. } | Pred::Among { .. } | Pred::Columns { .. } | Pred::Not(_) => {
            return Err("Kusto: this condition is not written".into());
        }
    })
}

/// The typed null of a sum of `ty` (KQL's `iff` takes branches of one type).
fn null_of(ty: RemoteType) -> Result<&'static str, String> {
    Ok(match ty {
        RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32 | RemoteType::Int64 => "long(null)",
        RemoteType::Single | RemoteType::Double => "real(null)",
        RemoteType::Decimal => "decimal(null)",
        other => return Err(format!("a sum of {other:?} values is not written")),
    })
}

/// `| summarize … by … | project …` of a grouping.
fn grouped(q: &RemoteQuery, g: &Grouping, columns: &[RemoteColumn]) -> Result<String, String> {
    let mut aggs: Vec<String> = Vec::new();
    let mut outs: Vec<String> = Vec::new();
    for k in &g.keys {
        outs.push(ident(&column(columns, k)?.name));
    }
    for (i, a) in g.aggregates.iter().enumerate() {
        let tmp = ident(&format!("bicraft_kusto_a{i}"));
        let value = match &a.function {
            AggFn::Sum(c) => {
                let col = column(columns, c)?;
                let n = ident(&format!("bicraft_kusto_n{i}"));
                aggs.push(format!("{tmp} = sum({})", ident(c)));
                aggs.push(format!("{n} = countif(isnotnull({}))", ident(c)));
                if q.wide_sums && col.ty == RemoteType::Int64 {
                    // the sum of `long` values is one, and its page says nothing of one past 64 bits: near them, the
                    // sum is the one of doubles, as M's are
                    let r = ident(&format!("bicraft_kusto_r{i}"));
                    aggs.push(format!("{r} = sum(toreal({}))", ident(c)));
                    format!(
                        "iff({n} == 0, decimal(null), iff(abs({r}) < 9e18, todecimal({tmp}), todecimal({r})))"
                    )
                } else {
                    format!("iff({n} == 0, {}, {tmp})", null_of(col.ty)?)
                }
            }
            AggFn::Min(c) | AggFn::Max(c) => {
                column(columns, c)?;
                let f = if matches!(a.function, AggFn::Min(_)) {
                    "min"
                } else {
                    "max"
                };
                aggs.push(format!("{tmp} = {f}({})", ident(c)));
                tmp
            }
            AggFn::Count(c) => {
                column(columns, c)?;
                aggs.push(format!("{tmp} = countif(isnotnull({}))", ident(c)));
                tmp
            }
            AggFn::Rows => {
                aggs.push(format!("{tmp} = count()"));
                tmp
            }
            AggFn::Row(..) => return Err("row expressions are not written in KQL".into()),
        };
        outs.push(format!("{} = {value}", ident(&a.name)));
    }
    let rows = ident("bicraft_kusto_rows");
    let mut out = String::new();
    if g.keys.is_empty() {
        aggs.push(format!("{rows} = count()"));
    }
    out.push_str("\n| summarize ");
    out.push_str(&aggs.join(", "));
    if !g.keys.is_empty() {
        out.push_str(" by ");
        out.push_str(&g.keys.iter().map(|k| ident(k)).collect::<Vec<_>>().join(", "));
    } else {
        out.push_str(&format!("\n| where {rows} > 0"));
    }
    out.push_str("\n| project ");
    out.push_str(&outs.join(", "));
    Ok(out)
}

/// The query `base` (a quoted table name, or the query text of the connector call) with the
/// operators of `q` over its `columns`.
pub fn query(base: &str, q: &RemoteQuery, columns: &[RemoteColumn]) -> Result<String, String> {
    if !q.joins.is_empty() {
        return Err("joins are not written in KQL".into());
    }
    let mut out = base.trim_end().trim_end_matches(';').trim_end().to_string();
    if !q.filter.is_empty() {
        let parts = q
            .filter
            .iter()
            .map(|p| pred(p, columns))
            .collect::<Result<Vec<_>, _>>()?;
        out.push_str("\n| where ");
        out.push_str(&parts.join(" and "));
    }
    if let Some(g) = &q.group {
        out.push_str(&grouped(q, g, columns)?);
        return Ok(out);
    }
    if !q.sort.is_empty() {
        let mut keys = Vec::with_capacity(q.sort.len());
        for k in &q.sort {
            let c = column(columns, &k.column)?;
            let (name, way) = (
                ident(&c.name),
                if k.descending {
                    "desc nulls last"
                } else {
                    "asc nulls first"
                },
            );
            // (`NaN` stands beside the nulls both ways there, and after every number for M)
            if c.ty == RemoteType::Double {
                keys.push(format!("isnan({name}) {way}"));
            }
            keys.push(format!("{name} {way}"));
        }
        match q.limit {
            // (`top` takes one expression)
            Some(n) if keys.len() == 1 => out.push_str(&format!("\n| top {n} by {}", keys.join(", "))),
            Some(n) => out.push_str(&format!("\n| sort by {}\n| take {n}", keys.join(", "))),
            None => out.push_str(&format!("\n| sort by {}", keys.join(", "))),
        }
    } else if let Some(n) = q.limit {
        out.push_str(&format!("\n| take {n}"));
    }
    if let Some(cs) = &q.columns {
        let mut names = Vec::with_capacity(cs.len());
        for c in cs {
            names.push(ident(&column(columns, c)?.name));
        }
        out.push_str("\n| project ");
        out.push_str(&names.join(", "));
    }
    Ok(out)
}

/// The query whose answer gives the columns of `base`, without rows.
pub fn columns(base: &str) -> String {
    format!("{}\n| take 0", base.trim_end().trim_end_matches(';').trim_end())
}

/// The management command listing the databases (`DatabaseName`, `PrettyName`, …).
pub const DATABASES: &str = ".show databases";
/// The management command listing the tables of the request's database (`TableName`, …).
pub const TABLES: &str = ".show tables";

#[cfg(test)]
mod tests {
    use super::*;
    use bicraft_data::connect::{Aggregate, SortKey};

    fn col(name: &str, ty: RemoteType) -> RemoteColumn {
        RemoteColumn {
            name: name.into(),
            ty,
            comparable: true,
            padded_text: false,
            binary_collation: None,
        }
    }

    fn cols() -> Vec<RemoteColumn> {
        vec![
            col("ID", RemoteType::Int64),
            col("na'me", RemoteType::Text),
            col("AMOUNT", RemoteType::Decimal),
            col("DAY", RemoteType::Date),
        ]
    }

    #[test]
    fn filters_sorts_limits_and_names() {
        let q = RemoteQuery {
            columns: Some(vec!["ID".into(), "na'me".into()]),
            filter: vec![
                Pred::Compare {
                    column: "ID".into(),
                    op: CmpOp::Ne,
                    value: Literal::Int(-3),
                },
                Pred::In {
                    column: "na'me".into(),
                    values: vec![Literal::Text("O'B\\\n\u{1}é".into())],
                },
                Pred::Compare {
                    column: "DAY".into(),
                    op: CmpOp::Ge,
                    value: Literal::Date {
                        year: 2026,
                        month: 1,
                        day: 2,
                    },
                },
                Pred::In {
                    column: "ID".into(),
                    values: vec![],
                },
            ],
            sort: vec![SortKey {
                column: "ID".into(),
                descending: true,
            }],
            limit: Some(10),
            ..Default::default()
        };
        assert_eq!(
            query("['T'];", &q, &cols()).unwrap(),
            "['T']\n| where (['ID'] != -3 or isnull(['ID'])) and ['na\\'me'] in ('O\\'B\\\\\\n\\u0001é') \
             and ['DAY'] >= datetime(2026-01-02) and false\n| top 10 by ['ID'] desc nulls last\n| project ['ID'], ['na\\'me']"
        );
        let take = RemoteQuery {
            limit: Some(5),
            ..Default::default()
        };
        assert_eq!(
            query("Q | where x", &take, &cols()).unwrap(),
            "Q | where x\n| take 5"
        );
        let text_order = RemoteQuery {
            filter: vec![Pred::Compare {
                column: "na'me".into(),
                op: CmpOp::Lt,
                value: Literal::Text("b".into()),
            }],
            ..Default::default()
        };
        assert!(query("['T']", &text_order, &cols()).is_err());
        assert_eq!(columns("T | take 3;  "), "T | take 3\n| take 0");
    }

    #[test]
    fn groups() {
        let agg = |name: &str, function: AggFn| Aggregate {
            name: name.into(),
            function,
        };
        let q = RemoteQuery {
            group: Some(Grouping {
                keys: vec!["na'me".into()],
                aggregates: vec![
                    agg("s", AggFn::Sum("ID".into())),
                    agg("lo", AggFn::Min("AMOUNT".into())),
                    agg("n", AggFn::Count("ID".into())),
                    agg("r", AggFn::Rows),
                ],
            }),
            ..Default::default()
        };
        assert_eq!(
            query("['T']", &q, &cols()).unwrap(),
            "['T']\n| summarize ['bicraft_kusto_a0'] = sum(['ID']), ['bicraft_kusto_n0'] = countif(isnotnull(['ID'])), \
             ['bicraft_kusto_a1'] = min(['AMOUNT']), ['bicraft_kusto_a2'] = countif(isnotnull(['ID'])), \
             ['bicraft_kusto_a3'] = count() by ['na\\'me']\n| project ['na\\'me'], \
             ['s'] = iff(['bicraft_kusto_n0'] == 0, long(null), ['bicraft_kusto_a0']), ['lo'] = ['bicraft_kusto_a1'], \
             ['n'] = ['bicraft_kusto_a2'], ['r'] = ['bicraft_kusto_a3']"
        );
        let totals = RemoteQuery {
            group: Some(Grouping {
                keys: vec![],
                aggregates: vec![agg("t", AggFn::Sum("AMOUNT".into()))],
            }),
            ..Default::default()
        };
        let text = query("['T']", &totals, &cols()).unwrap();
        assert!(
            text.contains("['bicraft_kusto_rows'] = count()\n| where ['bicraft_kusto_rows'] > 0\n| project ['t'] = iff(['bicraft_kusto_n0'] == 0, decimal(null)"),
            "{text}"
        );
    }

    /// `top` takes one expression, and a number that is none comes after the others, as in M, whichever way they are sorted.
    #[test]
    fn first_rows_by_several_keys_are_sorted_then_taken() {
        let mut columns = cols();
        columns.push(RemoteColumn {
            name: "x".into(),
            ty: RemoteType::Double,
            comparable: true,
            padded_text: false,
            binary_collation: None,
        });
        let asked = |keys: &[(&str, bool)]| {
            let sort = keys.iter().map(|(c, descending)| SortKey {
                column: (*c).into(),
                descending: *descending,
            });
            let q = RemoteQuery {
                sort: sort.collect(),
                limit: Some(10),
                ..RemoteQuery::default()
            };
            query("T", &q, &columns).unwrap()
        };
        assert_eq!(
            asked(&[("ID", true), ("DAY", false)]),
            "T\n| sort by ['ID'] desc nulls last, ['DAY'] asc nulls first\n| take 10"
        );
        assert_eq!(asked(&[("ID", true)]), "T\n| top 10 by ['ID'] desc nulls last");
        assert_eq!(
            asked(&[("x", false)]),
            "T\n| sort by isnan(['x']) asc nulls first, ['x'] asc nulls first\n| take 10"
        );
    }

    /// M adds doubles up: a sum of `long` values past 64 bits is a number.
    #[test]
    fn sums_past_64_bits_are_numbers() {
        let mut q = RemoteQuery {
            group: Some(Grouping {
                keys: vec![],
                aggregates: vec![Aggregate {
                    name: "s".into(),
                    function: AggFn::Sum("ID".into()),
                }],
            }),
            wide_sums: true,
            ..Default::default()
        };
        let whole = [col("ID", RemoteType::Int64)];
        let wide = query("T", &q, &whole).unwrap();
        assert!(
            wide.contains("sum(toreal(['ID']))") && wide.contains("< 9e18"),
            "{wide}"
        );
        q.wide_sums = false;
        assert!(!query("T", &q, &whole).unwrap().contains("toreal"));
    }
}
