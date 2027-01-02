//! What lies under the plot of one of Power BI's charts (`plotArea` of the report and its theme): its colour, then
//! its image, over the whole plot and under the gridlines. An image keeps its size, is stretched to the plot or
//! fills its width, as a page's background does (docs/formats/visual-options.md, "The plot area's image").
//!
//! Role: render visual png

use std::sync::Arc;

use serde_json::Value;

use crate::canvas::{Canvas, Rgb};
use crate::data::{Ctx, Fmt, ImgRef, fit_of, get, img_of, opacity_of, sk};
use crate::imgs::Image;

/// The image of the plot area of a visual's `format`, when it has one.
pub(crate) fn image_of(format: &Value) -> Option<ImgRef> {
    img_of(get(get(format, "plot_area"), "image"))
}

/// Draws the ground of the plot of `f`, whose corner is `x`, `y`.
pub(crate) fn draw(cv: &mut Canvas, ctx: &Ctx<'_>, f: &Fmt, (x, y, w, h): (f32, f32, f32, f32)) {
    let set = get(&f.raw, "plot_area");
    if !set.is_object() || w < 1.0 || h < 1.0 {
        return;
    }
    if let Some(c) = Rgb::from_value(get(set, "color")) {
        cv.rect(x, y, w, h, c, opacity_of(get(set, "color_transparency")));
    }
    let held: Option<Arc<Image>> = ctx.plot_image.borrow().clone();
    if let (Some(img), Some(r)) = (held, image_of(&f.raw)) {
        let fit = fit_of(sk(set, "image_fit"));
        let alpha = opacity_of(get(set, "transparency"));
        crate::image_layer(cv, &img, (r.w, r.h), fit, x, y, w, h, alpha);
    }
}
