//! The heat map's cells, the sample and the part a click stands for, made of synthetic rows.

use super::*;

struct Table(Vec<Vec<Value>>);

impl Rows for Table {
    fn count(&self) -> usize {
        self.0.len()
    }

    fn cell(&self, row: usize, column: usize) -> Cell<'_> {
        match &self.0[row][column] {
            Value::Number(n) => Cell::Num(n.as_f64().unwrap()),
            Value::String(s) => Cell::Text(s),
            _ => Cell::Blank,
        }
    }

    fn value(&self, row: usize, column: usize) -> Value {
        self.0[row][column].clone()
    }
}

/// `n` points in a cloud, the last one far from it: `[name, x, y, legend]`.
fn cloud(n: usize) -> Table {
    let row = |i: usize| {
        let (a, b) = ((i * 7919 % 1009) as f64, (i * 104_729 % 997) as f64);
        let (x, y) = if i + 1 == n {
            (9_000.0, 9_000.0)
        } else {
            (a + b, a - b + 1_000.0)
        };
        // (the first third of the cloud's width is mostly of A)
        let legend = if a + b < 600.0 && !i.is_multiple_of(5) {
            "A"
        } else {
            "B"
        };
        vec![json!(format!("P{i}")), json!(x), json!(y), json!(legend)]
    };
    Table((0..n).map(row).collect())
}

fn asked(drawing: Drawing) -> Asked {
    Asked {
        drawing,
        many: MANY,
        shown: MANY,
        x: 1,
        y: 2,
        size: None,
        legend: None,
        color: None,
        log: [false; 2],
        room: [600.0, 300.0],
        radius: RADIUS,
        top: 0,
        part: None,
        cuts_itself: false,
    }
}

fn mode(f: &Option<Found>) -> &str {
    f.as_ref().map_or("", |f| f.told["mode"].as_str().unwrap())
}

#[test]
fn ten_thousand_points_are_points_and_one_more_a_heat_map() {
    let (few, more) = (cloud(MANY), cloud(MANY + 1));
    let of = |d, t: &Table| of_rows(&asked(d), t);
    assert_eq!(mode(&of(Drawing::Auto, &few)), "");
    assert_eq!(mode(&of(Drawing::Auto, &more)), "heat");
    // forced either way
    assert_eq!(mode(&of(Drawing::Heat, &cloud(50))), "heat");
    let forced = of(Drawing::Points, &more);
    assert_eq!(mode(&forced), "points");
    assert_eq!(forced.unwrap().rows.len(), MANY + 1);
    // Power BI's own number of points, of fewer than a heat map takes
    let a = Asked {
        shown: USUAL,
        ..asked(Drawing::Auto)
    };
    let some = of_rows(&a, &few).unwrap();
    assert_eq!(some.told["mode"], "sample");
    assert!(
        some.rows.len() <= USUAL && some.rows.len() > USUAL / 2,
        "{}",
        some.rows.len()
    );
}

#[test]
fn the_cells_add_up_to_every_point_and_an_outlier_stays_a_point() {
    let t = cloud(20_000);
    let found = of_rows(&asked(Drawing::Auto), &t).unwrap();
    let c = Crowd::of(&found.told).unwrap();
    let h = c.heat.unwrap();
    let held: usize = h.cells.iter().map(|c| c.n).sum();
    assert_eq!((held + h.far, c.points), (20_000, 20_000));
    assert_eq!(found.rows.len(), h.far);
    assert!(found.rows.contains(&19_999), "{:?}", found.rows);
    // the axes hold it
    assert_eq!((c.x[1], c.y[1]), (9_000.0, 9_000.0));
}

#[test]
fn a_cell_gives_back_its_own_rows_and_only_from_the_same_points() {
    let t = cloud(20_000);
    let a = asked(Drawing::Auto);
    let found = of_rows(&a, &t).unwrap();
    let h = Crowd::of(&found.told).unwrap().heat.unwrap();
    let c = h.cells.iter().max_by_key(|c| c.n).unwrap();
    let named = Part::Cell(c.at, h.seal.clone()).to_json();
    let part = Part::of(&named).unwrap();
    let rows = part.rows(&a, &t).unwrap();
    assert_eq!(rows.len(), c.n);
    for r in &rows {
        let (x, y) = (t.0[*r][1].as_f64().unwrap(), t.0[*r][2].as_f64().unwrap());
        assert!(x >= c.x[0] && x <= c.x[1] && y >= c.y[0] && y <= c.y[1]);
    }
    assert!(part.rows(&a, &cloud(19_999)).is_err());
    // a zone: from a threshold, included, to the next
    let zone = Part::of(&json!({"zone": [9_000.0, null, null, null]})).unwrap();
    assert_eq!(zone.rows(&a, &t).unwrap(), [19_999]);
}

#[test]
fn a_cell_takes_the_legend_value_of_most_of_its_points() {
    let t = cloud(20_000);
    let a = Asked {
        legend: Some(3),
        ..asked(Drawing::Auto)
    };
    let found = of_rows(&a, &t).unwrap();
    let c = Crowd::of(&found.told).unwrap();
    let h = c.heat.unwrap();
    for cell in h.cells.iter().filter(|c| c.n > 10) {
        let rows = Part::Cell(cell.at, h.seal.clone()).rows(&a, &t).unwrap();
        let (lead, n) = cell.lead.unwrap();
        let of = |name: &Value| rows.iter().filter(|r| t.0[**r][3] == *name).count();
        assert_eq!(of(&c.legend[lead]), n);
        assert!(c.legend.iter().all(|l| of(l) <= n));
    }
}

#[test]
fn a_sample_is_the_same_each_time_and_keeps_the_ends_and_the_outlier() {
    let t = cloud(MOST + 50_000);
    let a = asked(Drawing::Points);
    let (one, two) = (of_rows(&a, &t).unwrap(), of_rows(&a, &t).unwrap());
    assert_eq!(one.rows, two.rows);
    assert!(
        one.rows.len() <= MOST && one.rows.len() > MOST * 9 / 10,
        "{}",
        one.rows.len()
    );
    assert!(one.rows.contains(&(MOST + 49_999)), "the outlier is gone");
    let extent = |c: usize, rows: &mut dyn Iterator<Item = usize>| {
        let l: Vec<f64> = rows.map(|r| t.0[r][c].as_f64().unwrap()).collect();
        super::extent(&l)
    };
    for c in [1, 2] {
        let all = extent(c, &mut (0..t.0.len()));
        assert_eq!(extent(c, &mut one.rows.iter().copied()), all);
    }
    // not the first rows
    assert!(one.rows.iter().filter(|r| **r >= MOST).count() > 20_000);
}

#[test]
fn a_point_under_a_later_one_as_large_leaves_it_the_pointer() {
    // (the same places twice: those drawn first are under the others, but for one larger than what covers it)
    let n = MANY;
    let mut places: Vec<[f64; 3]> = (0..2 * n)
        .map(|i| [(i % n % 100) as f64 * 4.0, (i % n / 100) as f64 * 4.0, 5.0])
        .collect();
    places[7][2] = 9.0;
    let on = on_top(&places);
    assert!(on[n..].iter().all(|on| *on));
    assert_eq!((0..n).filter(|i| on[*i]).collect::<Vec<_>>(), [7]);
    // up to the number that can be read, each answers
    assert!(on_top(&places[..n]).iter().all(|on| *on));
}

#[test]
fn rows_without_a_place_and_hostile_data_are_read() {
    let mut t = cloud(MANY + 1);
    t.0[5][1] = Value::Null;
    let found = of_rows(&asked(Drawing::Auto), &t).unwrap();
    assert_eq!((found.rows.len(), found.told), (MANY, Value::Null));
    for v in [
        json!({"mode": "heat", "points": 3, "x": [0, 1], "y": [0, 1], "room": [1e300, -5], "radius": 0, "cells": [[9e18, 1, 2], [1], "x", [0, 0, 5, 0, 1, 0, 1, 7, 5]]}),
        json!({"mode": "heat", "points": 3, "x": [1, 0], "y": [0, 1]}),
        json!({"mode": "sample", "points": -1, "x": [0, 1], "y": [0, 1]}),
        json!([1, 2]),
    ] {
        if let Some(h) = Crowd::of(&v).and_then(|c| c.heat) {
            for c in &h.cells {
                assert!(
                    h.lattice
                        .corners(c.at, 1.0)
                        .iter()
                        .all(|p| p.0.is_finite() && p.1.is_finite())
                );
            }
        }
    }
}

/// The points of the cells that an axis ends before are counted under the drawing, in both scatter charts.
#[test]
fn points_past_the_end_of_an_axis_are_counted() {
    let heat = crate::pdf_tests::heat_map();
    let power_bi = |axis: Value| {
        let mut v = heat.clone();
        v["format"] = json!({"x_axis": axis});
        let s = json!({"version": 1, "model": {"culture": "en-US", "tables": []},
            "report": {"theme": null, "pages": [{"name": "p", "width": 700, "height": 400, "visuals": [v]}]}});
        let o = crate::RenderOptions {
            system_fonts: false,
            text_dump: true,
            ..crate::RenderOptions::default()
        };
        let none = std::collections::HashMap::<String, Vec<u8>>::new();
        let img = crate::render_page(&s, 0, &none, &crate::FontBook::bundled_only(), &o).unwrap();
        img.texts
            .iter()
            .map(|t| t.text.clone())
            .collect::<Vec<_>>()
            .join("|")
    };
    let ours = |options: Value| {
        let input = json!({"rows": [["P1", null, 80, 45, null], ["P0", null, 0, 5, null]], "crowd": heat["data"]["scatter"], "options": options});
        chart_pack_said(&input)
    };
    let said = "Points past the ends of an axis: 4,999";
    for (whole, cut) in [
        (power_bi(json!({})), power_bi(json!({"max": 10}))),
        (ours(json!({})), ours(json!({"xEnd": 10}))),
    ] {
        assert!(!whole.contains("past the ends"), "{whole}");
        assert!(cut.contains(said), "{cut}");
    }
}

/// The texts of Scatter+ drawn of `input`.
fn chart_pack_said(input: &Value) -> String {
    let out = crate::chart_pack::layout("scatter", input, 640.0, 360.0);
    let l = out.prims.iter().filter_map(|p| match p {
        crate::spec::Prim::Text { text, .. } => Some(text.clone()),
        _ => None,
    });
    l.collect::<Vec<_>>().join("|")
}
