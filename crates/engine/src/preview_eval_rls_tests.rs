//! The rows roles keep, however they are found: the fast ways against the filter evaluated in the
//! context of each row and the relationships crossed row by row, as they first were ([`cross`],
//! [`kept_rows`] here), on small random models ([`super::super::same_tests`]).

use bicraft_dax::ast::Expr;
use bicraft_model::{Role, TablePermission};

use super::super::batch::by_plan;
use super::super::same_tests::{Few, random, session, text};
use super::super::storage_fuzz::Rng;
use super::super::{Env, RowB, Scope};
use super::*;
use crate::Session;
use crate::preview::rls::keep_rows;
use bicraft_vertipaq::CellValue;

thread_local! {
    static ROW_BY_ROW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the rows are found as they first were.
pub(super) fn row_by_row() -> bool {
    ROW_BY_ROW.with(std::cell::Cell::get)
}

/// The filter evaluated in the context of each row of `t`.
pub(super) fn kept_rows(eng: &mut Engine<'_, '_>, t: TabId, expr: &Expr) -> Result<Vec<bool>, String> {
    let (fc, env) = (FCtx::default(), Env::new());
    let n = eng.rows(t).map_err(fail_text)?;
    (0..n)
        .map(|row| {
            let rc = [RowB::Row {
                table: t,
                row: row as u32,
            }];
            let scope = Scope {
                fc: &fc,
                rc: &rc,
                env: &env,
            };
            let v = eng.scalar(expr, &scope).map_err(fail_text)?;
            truth(&v).map_err(fail_text)
        })
        .collect()
}

/// The other end of `r`, its rows one after the other.
pub(super) fn cross(
    eng: &mut Engine<'_, '_>,
    masks: &[Option<Vec<bool>>],
    blanks: &Blanks,
    r: &SecRel,
    down: bool,
) -> Result<(Vec<bool>, bool, bool), String> {
    let from = eng.col(r.from).map_err(fail_text)?;
    let to = eng.col(r.to).map_err(fail_text)?;
    // from code → to code
    let map = eng.rel_map_of(&from, &to).unwrap().map;
    let code = |c: &ColData, i: usize| c.codes.get(i).unwrap_or(0) as usize;
    let partner = |i: usize| map.get(code(&from, i)).copied().filter(|t| *t != NONE);
    let rows = |t: usize, n: usize| -> Vec<bool> {
        match masks.get(t) {
            Some(Some(k)) => k.clone(),
            _ => vec![true; n],
        }
    };
    if down {
        let kept = rows(r.to_t, to.codes.len());
        let (shown, reach) = (blanks.shown(r.to_t), blanks.reach(r.to_t));
        let blank = if r.one_to_one { shown } else { reach && r.to_one };
        let mut ok = vec![false; to.values.len()];
        for (i, k) in kept.iter().enumerate() {
            if *k && let Some(slot) = ok.get_mut(code(&to, i)) {
                *slot = true;
            }
        }
        let m = (0..from.codes.len())
            .map(|i| match partner(i) {
                Some(t) => ok.get(t as usize).copied().unwrap_or(false),
                None => blank,
            })
            .collect();
        // each blank row follows the other side's
        if r.one_to_one {
            Ok((m, shown, reach))
        } else {
            Ok((m, blank, blank))
        }
    } else {
        let kept = rows(r.from_t, from.codes.len());
        let mut ok = vec![false; to.values.len()];
        let mut matched = vec![false; to.values.len()];
        let (mut unmatched, mut blank_key) = (false, false);
        for (i, k) in kept.iter().enumerate() {
            match partner(i) {
                Some(t) => {
                    if let Some(slot) = matched.get_mut(t as usize) {
                        *slot = true;
                    }
                    if *k && let Some(slot) = ok.get_mut(t as usize) {
                        *slot = true;
                    }
                }
                None => {
                    unmatched |= *k;
                    blank_key |= *k && code(&from, i) == 0;
                }
            }
        }
        // (the blank row of the many side has a blank key, which the other side may not have)
        let without = map.first().is_none_or(|t| *t == NONE);
        unmatched |= !blanks.by_value
            && without
            && blanks.reach(r.from_t)
            && eng.has_blank_row(r.from_t).map_err(fail_text)?;
        let n = to.codes.len();
        if r.one_to_one {
            // the to rows without a partner go with the from side's blank row
            let (blank, reach) = (blanks.shown(r.from_t), blanks.reach(r.from_t));
            let m = (0..n)
                .map(|i| {
                    let c = code(&to, i);
                    if matched.get(c).copied().unwrap_or(false) {
                        ok.get(c).copied().unwrap_or(false)
                    } else {
                        blank
                    }
                })
                .collect();
            Ok((m, blank, reach))
        } else {
            let m = (0..n)
                .map(|i| ok.get(code(&to, i)).copied().unwrap_or(false))
                .collect();
            let shown = if blanks.by_value { blank_key } else { unmatched };
            Ok((m, shown, unmatched))
        }
    }
}

/// Filters of every way they are evaluated: once per value of a column, per combination of a few,
/// by blocks of rows, by the general evaluator; some fail for some rows.
const FILTERS: &[(&str, &str)] = &[
    ("Sales", "Sales[Tag] = \"ab\""),
    ("Sales", "Sales[Qty] > 0 && Sales[Paid]"),
    ("Sales", "Sales[Qty] > 0 || Sales[Tag] = \"x\""),
    ("Sales", "Sales[Amount] * 2 > Sales[Weight] + Sales[Qty]"),
    ("Sales", "Sales[Amount] > AVERAGE(Sales[Amount])"),
    ("Sales", "RELATED(Prod[Name]) IN {\"ab\", \"x\"}"),
    ("Sales", "RELATED(Cat[Rank]) <> 1 && Sales[Qty] >= 0"),
    ("Sales", "Sales[Tag] IN VALUES(Team[Tag])"),
    (
        "Sales",
        "Sales[Prod] IN SELECTCOLUMNS(FILTER(Prod, Prod[Price] > 0), \"p\", Prod[Id])",
    ),
    (
        "Sales",
        "COUNTROWS(FILTER(Stock, Stock[Prod] = Sales[Prod] && Stock[Level] > 1)) > 0",
    ),
    ("Sales", "LOOKUPVALUE(Prod[Name], Prod[Id], Sales[Prod]) = \"ab\""),
    (
        "Sales",
        "CONTAINS(Team, Team[Tag], Sales[Tag], Team[Squad], \"x\")",
    ),
    (
        "Sales",
        "VAR t = Sales[Tag] VAR m = MAX(Sales[Qty]) RETURN t <> \"x\" && Sales[Qty] < m",
    ),
    ("Sales", "[Units] > 1"),
    ("Sales", "CALCULATE(COUNTROWS(Sales)) = 1"),
    ("Sales", "Sales[Tag] = USERPRINCIPALNAME()"),
    ("Sales", "MONTH(Sales[Date]) <= 3 && Sales[Date] <> BLANK()"),
    ("Sales", "Sales[Qty] <> 0 && 6 / Sales[Qty] > 1"),
    ("Sales", "6 / Sales[Qty] > 1 && Sales[Qty] <> 0"),
    ("Sales", "VALUE(Sales[Tag]) = 1"),
    ("Sales", "IF(Sales[Paid], Sales[Qty] > 0, Sales[Weight] > 0)"),
    (
        "Sales",
        "COUNTROWS(FILTER(ALL(Sales[Qty]), Sales[Qty] > EARLIER(Sales[Qty]))) < 3",
    ),
    ("Sales", "TRUE()"),
    ("Sales", "BLANK()"),
    ("Sales", "\"yes\""),
    ("Prod", "Prod[Name] <> \"ab\""),
    ("Prod", "Prod[Price] > 0 || ISBLANK(Prod[Price])"),
    ("Prod", "RELATED(Cat[Name]) = \"x\""),
    ("Prod", "COUNTROWS(RELATEDTABLE(Sales)) > 3"),
    ("Prod", "Prod[Id] > 10"),
    ("Info", "Info[Grade] >= 1"),
    ("Cat", "Cat[Rank] <> 1"),
    ("Cal", "Cal[Month] <= 3"),
    ("Cal", "Cal[Date] = MAX(Sales[Date])"),
    ("Stock", "Stock[Level] > 0"),
];

fn role(filters: &[(&str, &str)]) -> Role {
    Role {
        name: "R".into(),
        table_permissions: filters
            .iter()
            .map(|(table, dax)| TablePermission {
                table: (*table).into(),
                filter_expression: Some((*dax).into()),
                ..TablePermission::default()
            })
            .collect(),
        ..Role::default()
    }
}

/// What `roles` keep of the data of `s`, found one way or the other.
fn secured(s: &Session, roles: &[&Role], by_row: bool) -> Result<Secured, String> {
    ROW_BY_ROW.with(|b| b.set(by_row));
    let limits = crate::preview::rls::unlimited(s);
    let mut st = s.preview.lock();
    st.sync(s);
    st.user = Some("ab".into());
    let out = secured_rows(
        &mut Ctx {
            s,
            st: &mut st,
            model: s.model.as_ref().unwrap(),
            limits: &limits,
        },
        roles,
        &HashMap::new(),
        &HashMap::new(),
    );
    ROW_BY_ROW.with(|b| b.set(false));
    out
}

#[test]
fn the_rows_roles_keep_are_those_of_the_filter_in_each_row() {
    let (mut kept, mut failed) = (0, 0);
    for seed in 0..70u64 {
        let mut r = Rng(0x6484_0000 + seed);
        let d = random(&mut r);
        let mut s = session(&d);
        // (every relationship filtering back too, a table is reached by several ways, again and again)
        if r.chance(35) {
            for rel in s.model.iter_mut().flat_map(|m| &mut m.relationships) {
                rel.extra
                    .insert("securityFilteringBehavior".into(), "bothDirections".into());
            }
        }
        let one = |r: &mut Rng| role(&(0..1 + r.below(2)).map(|_| *r.pick(FILTERS)).collect::<Vec<_>>());
        for k in 0..12 {
            let roles: Vec<Role> = (0..1 + u64::from(k % 4 == 3)).map(|_| one(&mut r)).collect();
            let roles: Vec<&Role> = roles.iter().collect();
            let want = secured(&s, &roles, true);
            let by_plan = by_plan(|| secured(&s, &roles, false)).0;
            for got in [secured(&s, &roles, false), by_plan] {
                match (&want, &got) {
                    (Ok(a), Ok(b)) if a == b => kept += 1,
                    (Err(_), Err(_)) => failed += 1,
                    _ => panic!("seed {seed}: {roles:?}\n  in each row {want:?}\n  got         {got:?}"),
                }
            }
        }
    }
    assert!(kept > 3 * failed && failed > 0, "{kept} kept, {failed} failed");
}

/// A table narrowed again after its rows went through a relationship sends them through it again.
#[test]
fn a_table_reached_two_ways_is_crossed_again() {
    let mut d = Few::new();
    let day = |n: i64| CellValue::DateTime(44_000.0 + n as f64);
    for n in [1, 2] {
        d.row("Cal", &[("Date", day(n)), ("Month", CellValue::Int(n))]);
        d.row("Prod", &[("Id", CellValue::Int(n))]);
        d.row("Sales", &[("Date", day(1)), ("Prod", CellValue::Int(n))]);
        d.row("Stock", &[("Date", day(n)), ("Prod", CellValue::Int(n))]);
    }
    let mut s = session(&d.0);
    if let Some(m) = &mut s.model {
        m.relationships
            .retain(|rel| rel.from_table == "Sales" || rel.from_table == "Stock");
    }
    for rel in s.model.iter_mut().flat_map(|m| &mut m.relationships) {
        rel.extra
            .insert("securityFilteringBehavior".into(), "bothDirections".into());
    }
    // the second product has no stock on the day kept, so its sale of that day goes
    let role = role(&[("Cal", "Cal[Month] = 1")]);
    let got = secured(&s, &[&role], false).unwrap();
    assert_eq!(got, secured(&s, &[&role], true).unwrap());
    assert_eq!(got.0["sales"].iter().collect::<Vec<_>>(), [0]);
}

/// A condition that fails in rows the ones before it leave out fails nothing, and one that fails in
/// a row kept says which.
#[test]
fn a_condition_fails_only_for_the_rows_that_reach_it() {
    let mut d = Few::new();
    for k in 0..300i64 {
        d.row(
            "Sales",
            &[
                ("Qty", CellValue::Int(k)),
                ("Tag", text(if k == 7 { "x" } else { "1" })),
            ],
        );
    }
    let s = session(&d.0);
    let ask = |dax: &str| secured(&s, &[&role(&[("Sales", dax)])], false);
    let kept = ask("Sales[Qty] <> 7 && VALUE(Sales[Tag]) = 1").unwrap();
    assert_eq!(kept.0["sales"].len(), 299);
    let e = ask("VALUE(Sales[Tag]) = 1 && Sales[Qty] <> 7").unwrap_err();
    assert!(e.contains("row 8"), "{e}");
    // (by the plan, a filter that reads one column is judged once for each of its values)
    let e = by_plan(|| ask("VALUE(Sales[Tag]) = 1")).0.unwrap_err();
    assert!(e.contains("row 8"), "{e}");
    // (of several values that fail, the first of their rows is told, whatever the order the values are held in: G1154)
    for bad in [["x", "b"], ["b", "x"]] {
        let mut d = Few::new();
        for k in 0..300i64 {
            let tag = if k == 7 {
                bad[0]
            } else if k == 20 {
                bad[1]
            } else {
                "1"
            };
            d.row("Sales", &[("Qty", CellValue::Int(k)), ("Tag", text(tag))]);
        }
        let s = session(&d.0);
        let roles = [&role(&[("Sales", "VALUE(Sales[Tag]) = 1")])];
        let e = by_plan(|| secured(&s, &roles, false)).0.unwrap_err();
        assert!(e.contains("row 8"), "{bad:?}: {e}");
    }
}

/// A column kept to some rows is the same whether it stays compressed or not: no value of another
/// row, and its values numbered in the order the kept rows meet them.
#[test]
fn a_kept_column_says_nothing_of_the_other_rows() {
    let mut r = Rng(0x6484_1000);
    for round in 0..60 {
        let d = random(&mut r);
        let s = session(&d);
        let st = s.preview.lock();
        for t in st.literal.values().filter_map(|(_, t)| t.as_ref().ok()) {
            let share = r.below(101);
            let mask: Vec<bool> = (0..t.rows).map(|_| r.chance(share)).collect();
            let set = RowSet::of_mask(&mask);
            for (name, c) in &t.columns {
                let kept: Vec<CellValue> = (0..t.rows)
                    .filter(|i| mask[*i])
                    .map(|i| c.values[c.codes.get(i).unwrap() as usize].clone())
                    .collect();
                let want = ColData::from_stored(kept).unwrap();
                let packed = c.keep_packed(&set).unwrap().expect("packed");
                for got in [packed, keep_rows(c, &set).unwrap()] {
                    assert_eq!(got.codes, want.codes, "round {round} {name}");
                    assert_eq!(
                        format!("{:?}", got.values),
                        format!("{:?}", want.values),
                        "{name}"
                    );
                    if let Some(b) = got.codes.known_blank() {
                        assert_eq!(b, want.codes.contains(&0), "{name}");
                    }
                }
            }
        }
    }
}
