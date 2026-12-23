//! Every icon of the interface on one sheet, large and at the sizes the app uses, light and dark
//! (`--features gpu-tests`), saved into `BICRAFT_DESKTOP_SHOTS` when set: to look at after a change
//! of a drawing.

use std::path::PathBuf;

use bicraft_ui::icons::{Icon, paint, paint_visual_type};
use egui::{Align2, Color32, FontId, Rect, pos2, vec2};
use egui_kittest::Harness;

const VISUALS: &[&str] = &[
    "tableEx",
    "pivotTable",
    "card",
    "cardVisual",
    "multiRowCard",
    "slicer",
    "clusteredColumnChart",
    "columnChart",
    "hundredPercentStackedColumnChart",
    "clusteredBarChart",
    "barChart",
    "hundredPercentStackedBarChart",
    "lineChart",
    "areaChart",
    "stackedAreaChart",
    "lineClusteredColumnComboChart",
    "pieChart",
    "donutChart",
    "scatterChart",
    "treemap",
    "funnel",
    "waterfallChart",
    "ribbonChart",
    "gauge",
    "kpi",
    "map",
    "filledMap",
    "azureMap",
    "shapeMap",
    "decompositionTreeVisual",
    "keyDriversVisual",
    "ganttChart",
    "pythonVisual",
    "rdlVisual",
];

#[test]
fn every_icon_on_a_sheet() {
    let shots = bicraft_env::var_os("BICRAFT_DESKTOP_SHOTS").map(PathBuf::from);
    for dark in [false, true] {
        for visuals in [false, true] {
            let mut h = Harness::builder()
                .with_size(vec2(1500.0, 1300.0))
                .wgpu()
                .build_ui(move |ui| sheet(ui, dark, visuals));
            h.run_steps(2);
            let image = h.render().unwrap();
            if let Some(dir) = &shots {
                std::fs::create_dir_all(dir).unwrap();
                let kind = if visuals { "visuals" } else { "icons" };
                let theme = if dark { "dark" } else { "light" };
                image.save(dir.join(format!("sheet-{kind}-{theme}.png"))).unwrap();
            }
        }
    }
}

fn sheet(ui: &egui::Ui, dark: bool, visuals: bool) {
    let (back, ink) = if dark { (32, 235) } else { (255, 36) };
    let (back, ink) = (Color32::from_gray(back), Color32::from_gray(ink));
    let p = ui.painter();
    p.rect_filled(Rect::EVERYTHING, 0.0, back);
    let names: Vec<&str> = if visuals {
        VISUALS.to_vec()
    } else {
        Icon::ALL.iter().map(|i| i.name()).collect()
    };
    for (i, name) in names.into_iter().enumerate() {
        let at = pos2((i % 12) as f32 * 124.0 + 6.0, (i / 12) as f32 * 180.0 + 6.0);
        for (dx, dy, size) in [
            (0.0, 0.0, 96.0),
            (0.0, 104.0, 32.0),
            (44.0, 104.0, 20.0),
            (72.0, 104.0, 16.0),
        ] {
            let r = Rect::from_min_size(at + vec2(dx, dy), vec2(size, size));
            match Icon::from_name(name).filter(|_| !visuals) {
                Some(icon) => paint(p, r, icon, ink, false),
                None => paint_visual_type(p, r, name, ink, false),
            }
        }
        p.text(
            at + vec2(0.0, 142.0),
            Align2::LEFT_TOP,
            name.get(..17).unwrap_or(name),
            FontId::proportional(12.0),
            ink,
        );
    }
}
