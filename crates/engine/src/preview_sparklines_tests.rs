use serde_json::json;

use super::*;

/// The layout of a flat table without sort-by columns.
fn flat(n_groups: usize, n_x: usize) -> Layout {
    Layout {
        n_groups,
        n_x,
        keys: (n_groups..n_groups + n_x).collect(),
        y: n_groups + n_x,
    }
}

/// Points are grouped by the group cells, sorted by X (numbers, then text), and past 53 X values
/// in the whole visual sampled to 53 evenly spaced ones.
#[test]
fn points_are_grouped_sorted_and_capped() {
    let mut rows = vec![
        json!(["A", "2025-02-01", 2]),
        json!(["A", "2025-01-01", 1]),
        json!(["B", null, 5]),
        json!(["B", 3, 4]),
    ];
    for i in 0..60 {
        rows.push(json!(["C", i, i]));
    }
    let d = json!({"status": "ok", "rows": rows});
    let Points { of: pts, cut, short } = points_by_group(&d, &flat(1, 1), Default::default()).unwrap();
    // (cut to the points a sparkline draws: every row was read)
    assert!(cut && short.is_none());
    assert_eq!(
        pts.get(&key_of([json!("A")].iter())).cloned(),
        Some(vec![json!(["2025-01-01", 1]), json!(["2025-02-01", 2])])
    );
    assert_eq!(
        pts.get(&key_of([json!("B")].iter())).cloned(),
        Some(vec![json!([null, 5]), json!([3, 4])])
    );
    let c = pts.get(&key_of([json!("C")].iter())).cloned().unwrap_or_default();
    let all: std::collections::HashSet<String> = pts.values().flatten().map(|p| p[0].to_string()).collect();
    assert_eq!(all.len(), 53, "the visual keeps 53 X values: {all:?}");
    // C's kept points still run from its start to its end, with no gap wider than two steps
    let xs: Vec<i64> = c.iter().filter_map(|p| p[0].as_i64()).collect();
    assert!(
        xs.len() < 60 && xs.first() <= Some(&1) && xs.last() >= Some(&58),
        "{xs:?}"
    );
    assert!(xs.windows(2).all(|w| (1..=2).contains(&(w[1] - w[0]))), "{xs:?}");
    // a failed evaluation is the reason
    let e = points_by_group(
        &json!({"status": "unsupported", "reason": "why"}),
        &flat(1, 1),
        Default::default(),
    )
    .unwrap_err();
    assert_eq!(e, "why");
    // hostile shapes are no rows
    let Points { of: pts, .. } = points_by_group(
        &json!({"status": "ok", "rows": [1, "x", null, [], [[]]]}),
        &flat(3, 2),
        Default::default(),
    )
    .unwrap();
    assert!(pts.values().all(|p| p.len() <= 2));
}
