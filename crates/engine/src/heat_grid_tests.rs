//! The heat grid's colours and sizes. The command itself: `tests/report/heat_grid_tests.rs`.

use super::*;

#[test]
fn every_default_scale_has_its_ink_and_leaves_the_blank_apart() {
    let own = |l: &[&str]| -> Vec<String> { l.iter().map(|c| (*c).to_string()).collect() };
    let light = [
        own(&[LIGHT_ONE.0, LIGHT_ONE.1]),
        own(&[LIGHT_TWO.0, LIGHT_TWO.1, LIGHT_TWO.2]),
    ];
    let dark = [
        own(&[DARK_ONE.0, DARK_ONE.1]),
        own(&[DARK_TWO.0, DARK_TWO.1, DARK_TWO.2]),
    ];
    for (stops, page) in light
        .iter()
        .map(|s| (s, "#FFFFFF"))
        .chain(dark.iter().map(|s| (s, "#1B1A19")))
    {
        assert!(ink(stops).is_some(), "{stops:?}");
        for c in stops {
            assert!(contrast(c, page) > 1.2, "{c} on {page}");
        }
    }
}

#[test]
fn the_cells_share_the_room() {
    let c = |rows, columns| Cells {
        rows,
        columns,
        row_label: 5,
        column_label: 3,
        figure: 4,
        ..Cells::default()
    };
    let room = (900.0, 500.0);
    let small = sizes(&c(7, 24), room, 3, None);
    assert!(small.figures && small.all_rows && small.all_columns, "{small:?}");
    let used = small.row_labels + small.cell * 24.0;
    assert!(used <= room.0 && used > room.0 - 24.0, "{small:?}");
    // too many for the figures, then for the page: the labels stay legible, and it says so
    let wide = sizes(&c(10, 26), room, 3, None);
    assert!(wide.all_columns && !wide.figures, "{wide:?}");
    let large = sizes(&c(200, 400), room, 3, None);
    assert!(
        !large.all_rows && !large.all_columns && large.cell > 8.0,
        "{large:?}"
    );
}
