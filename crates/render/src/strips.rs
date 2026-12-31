//! A long line painted strip by strip (G1361). The painter goes down its picture row by row, and at each row through
//! every segment that crosses it: for a line that jumps up and down over thousands of points that is most of them, and
//! the time grows as their square. Of a line that only goes one way across, a strip some pixels wide sees the
//! segments over it alone. The picture is the one painted in one go: each strip's pixels are painted once, from all that
//! touches them; an edge may differ by one of its sixteen samples.
//! Role: render visual

use tiny_skia::{
    IntRect, Paint, Path, PathBuilder, PathSegment, Pixmap, PixmapPaint, Point, Stroke, Transform,
};

/// Fewer points are painted in one go.
const LONG: usize = 300;
/// A strip's width, in pixels of the picture.
const WIDE: u32 = 32;

/// Paints `path` on `pm` as `pm.stroke_path` does.
pub(crate) fn stroke(pm: &mut Pixmap, path: &Path, paint: &Paint<'_>, stroke: &Stroke, tf: Transform) {
    if in_strips(pm, path, paint, stroke, tf).is_none() {
        pm.stroke_path(path, paint, stroke, tf, None);
    }
}

/// The points of a line that is long and goes one way across, in the picture's order and pixels.
fn one_way(path: &Path, tf: Transform) -> Option<Vec<Point>> {
    if path.len() <= LONG || tf.has_skew() {
        return None;
    }
    let mut out = Vec::with_capacity(path.len());
    for (i, s) in path.segments().enumerate() {
        match (i, s) {
            (0, PathSegment::MoveTo(p)) => out.push(p),
            (1.., PathSegment::LineTo(p)) => out.push(p),
            _ => return None,
        }
    }
    let across = |a: &Point, b: &Point| (b.x - a.x) * tf.sx;
    if out.windows(2).all(|w| matches!(w, [a, b] if across(a, b) >= 0.0)) {
        Some(out)
    } else if out.windows(2).all(|w| matches!(w, [a, b] if across(a, b) <= 0.0)) {
        out.reverse();
        Some(out)
    } else {
        None
    }
}

/// `None`, with nothing painted, when the line is not one to cut.
fn in_strips(pm: &mut Pixmap, path: &Path, paint: &Paint<'_>, stroke: &Stroke, tf: Transform) -> Option<()> {
    let wide = stroke.width * tf.sx.abs().max(tf.sy.abs());
    // (the painter lays a line of a pixel or less segment by segment, each over the ones before)
    if stroke.dash.is_some() || wide <= 1.0 {
        return None;
    }
    let line = one_way(path, tf)?;
    let at = |p: &Point| (p.x * tf.sx + tf.tx, p.y * tf.sy + tf.ty);
    // what the line's width, and its smoothed edge, take on each side of it
    let side = wide / 2.0 + 2.0;
    let pixels = |x: f32, most: u32| (x.max(0.0) as u32).min(most);
    let ys = line.iter().map(|p| at(p).1);
    let (top, foot) = ys.fold((f32::MAX, f32::MIN), |(a, b), y| (a.min(y), b.max(y)));
    let (top, foot) = (
        pixels(top - side, pm.height()),
        pixels((foot + side).ceil(), pm.height()),
    );
    let first = pixels(at(line.first()?).0 - side, pm.width());
    let last = pixels((at(line.last()?).0 + side).ceil(), pm.width());
    let tall = foot.checked_sub(top).filter(|h| *h > 0)?;
    // every strip before any is painted
    let mut strips = Vec::new();
    let mut left = first;
    while left < last {
        let span = WIDE.min(last - left);
        let (from, to) = (left as f32 - side, (left + span) as f32 + side);
        // the segments over it: from the last point before it to the first after
        let a = line.partition_point(|p| at(p).0 < from).saturating_sub(1);
        let b = line.partition_point(|p| at(p).0 <= to).saturating_add(1);
        let over = line.get(a..b.min(line.len()))?;
        if let [head, rest @ ..] = over
            && !rest.is_empty()
        {
            let mut part = PathBuilder::with_capacity(over.len(), over.len());
            part.move_to(head.x, head.y);
            for p in rest {
                part.line_to(p.x, p.y);
            }
            let (x, y) = (i32::try_from(left).ok()?, i32::try_from(top).ok()?);
            strips.push((IntRect::from_xywh(x, y, span, tall)?, part.finish()?));
        }
        left += span;
    }
    let done: Option<Vec<_>> = strips
        .iter()
        .map(|(place, part)| {
            let mut strip = pm.clone_rect(*place)?;
            let there = tf.post_translate(-(place.x() as f32), -(place.y() as f32));
            strip.stroke_path(part, paint, stroke, there, None);
            Some((place, strip))
        })
        .collect();
    let copy = PixmapPaint {
        blend_mode: tiny_skia::BlendMode::Source,
        ..PixmapPaint::default()
    };
    for (place, strip) in done? {
        pm.draw_pixmap(
            place.x(),
            place.y(),
            strip.as_ref(),
            &copy,
            Transform::identity(),
            None,
        );
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::{Color, LineCap, LineJoin};

    /// A line that jumps from one point to the next, `n` of them across `w` pixels.
    fn jumping(n: usize, w: f32) -> Path {
        let mut b = PathBuilder::new();
        for i in 0..n {
            let (x, y) = (
                5.0 + i as f32 * w / n as f32,
                10.0 + (i * 7919 % 1009) as f32 * 0.17,
            );
            if i == 0 { b.move_to(x, y) } else { b.line_to(x, y) }
        }
        b.finish().unwrap()
    }

    /// The strips leave the picture that painting in one go leaves, over a ground, whatever the width, the
    /// opacity, the scale and the way across.
    #[test]
    fn a_line_in_strips_is_the_line_in_one_go() {
        for (n, width, alpha, scale, turned) in [
            (2_000, 2.5, 1.0, 1.0, false),
            (2_000, 1.5, 0.4, 1.0, true),
            (900, 6.0, 0.7, 1.25, false),
            (5_000, 0.6, 1.0, 2.0, true),
        ] {
            let path = jumping(n, 300.0);
            let mut paint = Paint::default();
            paint.set_color(Color::from_rgba(0.1, 0.3, 0.9, alpha).unwrap());
            paint.anti_alias = true;
            let pen = Stroke {
                width,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            let mut tf = Transform::from_scale(scale, scale);
            if turned {
                tf = tf.pre_concat(Transform::from_row(-1.0, 0.0, 0.0, 1.0, 310.0, 0.0));
            }
            let mut ground = Pixmap::new(640, 400).unwrap();
            ground.fill(Color::from_rgba8(250, 240, 200, 255));
            let (mut whole, mut cut) = (ground.clone(), ground.clone());
            whole.stroke_path(&path, &paint, &pen, tf, None);
            assert!(in_strips(&mut cut, &path, &paint, &pen, tf).is_some());
            assert!(whole.data() != ground.data());
            let far = whole.data().iter().zip(cut.data()).map(|(a, b)| a.abs_diff(*b));
            let (most, differ) = far.fold((0, 0), |(m, n), d| (m.max(d), n + usize::from(d > 0)));
            // (an edge cut at a strip's side may fall on the other side of one of a pixel's sixteen samples)
            assert!(
                most <= 16 && differ < whole.data().len() / 10_000,
                "{n} points: {differ} apart, by {most} at most"
            );
        }
    }

    /// What strips do not serve is left to the painter: a short line, one that comes back, a dashed one, a
    /// hairline.
    #[test]
    fn other_lines_are_not_cut() {
        let mut pm = Pixmap::new(320, 200).unwrap();
        let mut back = PathBuilder::new();
        back.move_to(0.0, 0.0);
        for i in 0..1_000u16 {
            back.line_to(f32::from(i * 37 % 300), f32::from(i % 190));
        }
        let pen = Stroke {
            width: 2.0,
            ..Stroke::default()
        };
        let dashed = Stroke {
            dash: tiny_skia::StrokeDash::new(vec![4.0, 2.0], 0.0),
            ..pen.clone()
        };
        for (path, pen) in [
            (jumping(100, 300.0), pen.clone()),
            (back.finish().unwrap(), pen),
            (jumping(1_000, 300.0), dashed),
            (jumping(1_000, 300.0), Stroke::default()),
        ] {
            assert!(in_strips(&mut pm, &path, &Paint::default(), &pen, Transform::identity()).is_none());
        }
    }
}
