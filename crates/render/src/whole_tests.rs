//! What is drawn from a few rows and what the engine says of them all is what is drawn from all of them (G546).

use serde_json::{Value, json};

use super::{Asked, KEY, lit, made_of};
use crate::bvis::{self, Data};
use crate::chart_pack;
use crate::lines::{Cell, Rows};

struct Table(Vec<Vec<Value>>);

impl Rows for Table {
    fn count(&self) -> usize {
        self.0.len()
    }

    fn cell(&self, row: usize, column: usize) -> Cell<'_> {
        match &self.0[row][column] {
            Value::Number(n) => Cell::Num(n.as_f64().unwrap()),
            Value::String(s) => Cell::Text(s),
            Value::Bool(b) => Cell::Bool(*b),
            _ => Cell::Blank,
        }
    }

    fn value(&self, row: usize, column: usize) -> Value {
        self.0[row][column].clone()
    }
}

/// 2,520 rows: 70 names across, 18 series, a value that is sometimes none and sometimes below zero, in no order.
fn rows() -> Table {
    let row = |i: usize| {
        let i = i * 1_009 % 2_520;
        let v = (i * 37 % 211) as f64 - 9.0;
        let v = match i % 41 {
            0 => Value::Null,
            _ => json!(v),
        };
        vec![
            json!(format!("c{}", i % 70)),
            json!(format!("s{}", i / 70 % 18)),
            v,
            json!(i % 7),
        ]
    };
    Table((0..2_520).map(row).collect())
}

fn kept(t: &Table, at: &[usize]) -> Vec<Vec<Value>> {
    at.iter().map(|r| t.0[*r].clone()).collect()
}

fn grid(mekko: bool, stacked: bool) -> Asked {
    Asked::Grid {
        across: 0,
        series: Some(1),
        // (the fourth column is a line's second value)
        values: if mekko {
            vec![Some(2)]
        } else {
            vec![Some(2), Some(3)]
        },
        events: None,
        stacked,
        mekko,
    }
}

/// The drawing of a visual of the chart pack, a mark's row left out: another stands for it.
fn drawn(kind: &str, input: &Value) -> Value {
    let out = chart_pack::layout(kind, input, 700.0, 420.0);
    json!([
        out.prims.iter().map(crate::spec::Prim::json).collect::<Vec<_>>(),
        out.cuts.note()
    ])
}

/// Where two drawings differ first.
fn differ(a: &Value, b: &Value) -> Option<String> {
    let l = |v: &Value| v[0].as_array().unwrap().clone();
    let at = l(a).iter().zip(&l(b)).position(|(x, y)| x != y);
    let at = at.or((l(a).len() != l(b).len()).then_some(usize::MAX));
    let of = |v: &Value| at.and_then(|i| l(v).get(i).cloned());
    (a != b).then(|| format!("{at:?}: {:?}, {:?}; {}, {}", of(a), of(b), a[1], b[1]))
}

#[test]
fn a_marimekko_and_lines_are_those_of_every_row() {
    let t = rows();
    for (kind, mekko, options) in [
        ("mekko", true, json!({})),
        (
            "linearea",
            false,
            json!({"stacked": true, "area": true, "percent": true}),
        ),
        ("linearea", false, json!({"stacked": true})),
        ("linearea", false, json!({})),
    ] {
        let a = grid(mekko, mekko || options["stacked"] == true);
        let f = made_of(&a, &t).unwrap();
        assert!(f.rows.len() < t.0.len(), "{kind}");
        let every = json!({"rows": t.0, "options": options, "lang": "en"});
        let some = json!({"rows": kept(&t, &f.rows), "options": options, "lang": "en", KEY: f.told});
        assert_eq!(
            differ(&drawn(kind, &every), &drawn(kind, &some)),
            None,
            "{kind} {options}"
        );
        // and the part that a selection lights
        let on: Vec<Vec<Value>> =
            t.0.iter()
                .filter(|r| r[3].as_u64().unwrap() < 3)
                .cloned()
                .collect();
        let of = |r: &Vec<Value>| match r[3].as_u64().unwrap() < 3 {
            true => r[2].clone(),
            false => Value::Null,
        };
        let mut every = every;
        every["highlights"] = t.0.iter().map(of).collect();
        let parts = lit(
            &a,
            &some[KEY],
            some["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(Value::clone)
                .collect::<Vec<_>>()
                .as_slice(),
            &Table(on),
            4,
        );
        let mut some = some;
        some["highlights"] = parts.iter().map(|r| r[2].clone()).collect();
        if mekko {
            // (a cell whose every value lit is below zero has no part: not told from one of none)
            assert_eq!(drawn(kind, &every)[0], drawn(kind, &some)[0], "{kind} lit");
        } else {
            assert_eq!(
                differ(&drawn(kind, &every), &drawn(kind, &some)),
                None,
                "{kind} {options} lit"
            );
        }
    }
}

/// The data of one of BIcraft's visuals: each column, its role and its values.
fn data(t: &[Vec<Value>], roles: &[(&str, usize)], told: &Value) -> Data {
    let columns: Vec<Value> = roles
        .iter()
        .map(|(role, c)| json!({"role": role, "name": role, "values": t.iter().map(|r| r[*c].clone()).collect::<Vec<_>>()}))
        .collect();
    Data::from_json(&json!({"columns": columns, KEY: told}))
}

#[test]
fn a_histogram_has_the_bins_of_every_row() {
    let t = rows();
    for (options, weight) in [
        (json!({"bins": {"count": 12}}), None),
        (json!({"bins": {"size": 25, "cumulative": true}}), None),
        (
            json!({"bins": {"count": 9, "density": true}, "labels": {"show": true}}),
            Some(3),
        ),
    ] {
        let n = |k: &str| options["bins"][k].as_f64();
        let a = Asked::Histogram {
            value: 2,
            weight,
            count: n("count").unwrap_or(10.0) as usize,
            size: n("size").unwrap_or(0.0),
        };
        let f = made_of(&a, &t).unwrap();
        let mut roles = vec![("values", 2)];
        roles.extend(weight.map(|c| ("frequency", c)));
        let of = |rows: &[Vec<Value>], told: &Value| {
            bvis::layout_json("histogram", &data(rows, &roles, told), &options, 600.0, 400.0)
        };
        let some = kept(&t, &f.rows);
        assert_eq!(of(&t.0, &Value::Null), of(&some, &f.told), "{options}");
        // the rows of a bin are those between its ends
        let marks = f.told["marks"].as_array().unwrap();
        let held = marks.iter().filter(|m| !m.is_null()).map(|m| {
            let ends = [m[1].as_f64().unwrap(), m[2].as_f64().unwrap()];
            super::between(&a, &t, ends).len()
        });
        let valued =
            t.0.iter()
                .filter(|r| !r[2].is_null() && weight.is_none_or(|c| r[c] != 0))
                .count();
        assert_eq!(held.sum::<usize>(), valued);
        // a selection that keeps the values below 50 lights the bins that hold one
        let on = t.0.iter().filter(|r| r[2].as_f64().is_some_and(|v| v < 50.0));
        let parts = lit(
            &a,
            &f.told,
            &some.iter().map(|r| json!(r)).collect::<Vec<_>>(),
            &Table(on.cloned().collect()),
            4,
        );
        let c = weight.unwrap_or(2);
        for m in marks.iter().filter(|m| !m.is_null()) {
            let row = m[0].as_u64().unwrap() as usize;
            assert_eq!(!parts[row][c].is_null(), m[1].as_f64().unwrap() < 50.0, "{m}");
        }
    }
}

#[test]
fn a_box_plot_has_the_statistics_of_every_row() {
    let t = rows();
    let a = Asked::BoxPlot {
        category: Some(3),
        value: 2,
    };
    let f = made_of(&a, &t).unwrap();
    assert_eq!(f.rows.len(), 7);
    let roles = [("category", 3), ("value", 2)];
    let some = kept(&t, &f.rows);
    for options in [
        json!({}),
        json!({"box": {"violin": true, "notch": true}}),
        json!({"box": {"shape": "ranges"}}),
        json!({"box": {"shape": "values"}}),
    ] {
        let of = |rows: &[Vec<Value>], told: &Value| {
            bvis::layout_json("box_plot", &data(rows, &roles, told), &options, 600.0, 400.0)
        };
        assert_eq!(of(&t.0, &Value::Null), of(&some, &f.told), "{options}");
    }
    let on: Vec<Vec<Value>> = t.0.iter().filter(|r| r[3] == 2 || r[3] == 5).cloned().collect();
    let given: Vec<Value> = some.iter().map(|r| json!(r)).collect();
    let parts = lit(&a, &f.told, &given, &Table(on), 4);
    for (r, p) in some.iter().zip(&parts) {
        assert_eq!(!p[2].is_null(), r[3] == 2 || r[3] == 5, "{r:?} {p}");
    }
}

/// A category past those told keeps the first rows, as before.
#[test]
fn a_box_plot_of_too_many_categories_is_not_told() {
    let t = Table(
        (0..super::MAX_GROUPS + 1)
            .map(|i| vec![json!(i), json!(1)])
            .collect(),
    );
    let a = Asked::BoxPlot {
        category: Some(0),
        value: 1,
    };
    assert_eq!(made_of(&a, &t), None);
}
