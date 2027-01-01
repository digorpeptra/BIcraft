//! Outside data labels of pies and donuts under the Fluent 2 base theme, placed as Power BI
//! Desktop 2.161.732.0 placed them on our synthetic pies (docs/dev/render.md "Pie and donut, and their labels",
//! `tests/desktop/rendertest.json` `fluent2_layout.pie_labels`): a leader from just outside the
//! arc, bent outward and then run across, the text after it; a label that does not fit at its
//! slice's middle moves a quarter of the slice along, wraps onto two lines, is cut with "…" at the
//! plot's edge, or is left out.
//! Role: render text layout (desktop-compatible)

use crate::canvas::{Anchor, Base, Canvas, Rgb, Text};
use crate::data::Ctx;
use crate::fonts::Font;

/// Where a leader starts and where it bends, in radii from the centre (Desktop: 1.025 and 1.125
/// on 23 pies and donuts from 31 to 112 px in radius).
pub(crate) const LEAD_FROM: f32 = 1.025;
pub(crate) const LEAD_BEND: f32 = 1.125;
/// The leader's run across after its bend, and the gap from its end to the text (page px).
pub(crate) const LEAD_ACROSS: f32 = 12.0;
pub(crate) const TEXT_GAP: f32 = 4.0;
/// A label line's height in font sizes: Desktop's lines were 17.33 px apart for 12.67 px text.
pub(crate) const LINE: f32 = 1.368;
/// The places along its slice a label may take, in order: the middle, then three quarters and a
/// quarter of the slice (on a tie, as on a 50/50 pie, Desktop gave the first slice's label three
/// quarters and the second's a quarter).
pub(crate) const ALONG: [f32; 3] = [0.5, 0.75, 0.25];
/// How far from the centre a label moved off its slice's middle stays when it can, in halves of
/// the width labels have: past it, a label wraps before it moves further out. BIcraft's reading of
/// the captures, as is [`ROOM`]: with them, 322 of Desktop's 377 recorded labels
/// take Desktop's place and form (307 with the rule of 2026-12-16).
pub(crate) const REACH: f32 = 0.86;
/// The room a whole label keeps beyond its text towards the plot's side (page px): Desktop kept a
/// label at its slice's middle with 7.34 px to spare and moved or cut it with 6.6 px.
pub(crate) const ROOM: f32 = 7.0;

/// One slice's label: its first part and the rest (the two lines when wrapped), and its arc
/// (radians clockwise from 3 o'clock).
pub(crate) struct SliceLabel {
    pub l1: String,
    pub l2: String,
    pub a0: f32,
    pub da: f32,
    /// The label's own colour (a rule's, or its category's).
    pub color: Option<Rgb>,
}

/// The pie's centre and radius and the box its labels stay in.
#[derive(Clone, Copy)]
pub(crate) struct Plot {
    pub cx: f32,
    pub cy: f32,
    pub r: f32,
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

/// A placed label: its leader's angle, its lines and text box.
#[derive(Clone, Debug)]
pub(crate) struct Placed {
    pub angle: f32,
    pub lines: Vec<String>,
    pub color: Option<Rgb>,
    pub right: bool,
    /// The text box: left, top, right, bottom.
    pub bx: (f32, f32, f32, f32),
}

/// The label's text box at `angle` with `widths` per line, its side and how far it reaches
/// from the centre horizontally.
fn layout(p: &Plot, angle: f32, widths: &[f32], line_h: f32) -> ((f32, f32, f32, f32), bool, f32) {
    let (c, s) = (angle.cos(), angle.sin());
    let right = c >= 0.0;
    let bx = p.cx + c * p.r * LEAD_BEND;
    let by = p.cy + s * p.r * LEAD_BEND;
    let w = widths.iter().copied().fold(0.0f32, f32::max);
    let h = widths.len() as f32 * line_h;
    let off = LEAD_ACROSS + TEXT_GAP;
    let (x0, x1) = if right {
        (bx + off, bx + off + w)
    } else {
        (bx - off - w, bx - off)
    };
    let reach = if right { x1 - p.cx } else { p.cx - x0 };
    ((x0, by - h / 2.0, x1, by + h / 2.0), right, reach)
}

fn inside(p: &Plot, b: (f32, f32, f32, f32)) -> bool {
    b.0 >= p.left - 0.5 && b.2 <= p.right + 0.5 && b.1 >= p.top - 0.5 && b.3 <= p.bottom + 0.5
}

fn clear(placed: &[Placed], b: (f32, f32, f32, f32)) -> bool {
    placed
        .iter()
        .all(|q| b.2 <= q.bx.0 || b.0 >= q.bx.2 || b.3 <= q.bx.1 || b.1 >= q.bx.3)
}

/// `text` cut with "…" to `room`; a percentage in parentheses is cut inside them, as Desktop
/// writes "(39,3…)". Empty when not even the ellipsis fits.
fn cut(measure: &dyn Fn(&str) -> f32, text: &str, room: f32) -> String {
    if measure(text) <= room {
        return text.to_string();
    }
    let fit = |t: &str, room: f32| -> String {
        let chars: Vec<char> = t.chars().take(4000).collect();
        let ell = measure("…");
        if ell > room {
            return String::new();
        }
        let mut n = chars.len();
        while n > 0 {
            let s: String = chars.iter().take(n).collect();
            if measure(s.trim_end()) + ell <= room {
                return format!("{}…", s.trim_end());
            }
            n -= 1;
        }
        "…".into()
    };
    if let Some(inner) = text.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        let parens = measure("()");
        let s = fit(inner, room - parens);
        return if s.is_empty() { s } else { format!("({s})") };
    }
    fit(text, room)
}

/// Places the labels in the slices' order: at its slice's middle on one line when it fits; else
/// the place and form (one line within [`REACH`] before two lines) that reach least among those
/// inside the plot, [`ROOM`] to spare, and clear of the labels placed before it; else cut where it
/// has the most room; else left out (as is a label cut down to its ellipsis).
pub(crate) fn place(
    p: &Plot,
    labels: &[SliceLabel],
    measure: &dyn Fn(&str) -> f32,
    line_h: f32,
) -> Vec<Placed> {
    let soft = REACH * (p.right - p.left).max(0.0) / 2.0;
    let mut placed: Vec<Placed> = Vec::new();
    for l in labels {
        let one = if l.l2.is_empty() {
            l.l1.clone()
        } else {
            format!("{} {}", l.l1, l.l2)
        };
        let mut forms: Vec<Vec<String>> = vec![vec![one]];
        if !l.l2.is_empty() {
            forms.push(vec![l.l1.clone(), l.l2.clone()]);
        }
        // every place and form that fits: (form, place, angle, box, right, reach)
        let mut fits = Vec::new();
        for (fi, form) in forms.iter().enumerate() {
            let widths: Vec<f32> = form.iter().map(|t| measure(t)).collect();
            for (k, along) in ALONG.iter().enumerate() {
                let angle = l.a0 + along * l.da;
                let (bx, right, reach) = layout(p, angle, &widths, line_h);
                let spare = if right {
                    (bx.0, bx.1, bx.2 + ROOM, bx.3)
                } else {
                    (bx.0 - ROOM, bx.1, bx.2, bx.3)
                };
                if inside(p, spare) && clear(&placed, bx) {
                    fits.push((fi, k, angle, bx, right, reach));
                }
            }
        }
        let least = |pred: &dyn Fn(usize, usize, f32) -> bool| {
            fits.iter()
                .filter(|f| pred(f.0, f.1, f.5))
                .min_by(|a, b| {
                    a.5.partial_cmp(&b.5)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then(a.0.cmp(&b.0))
                })
                .cloned()
        };
        let pick = least(&|fi, k, _| fi == 0 && k == 0)
            .or_else(|| least(&|fi, _, reach| fi == 0 && reach <= soft))
            .or_else(|| least(&|_, _, _| true));
        if let Some((fi, _, angle, bx, right, _)) = pick {
            let lines = forms.get(fi).cloned().unwrap_or_default();
            placed.push(Placed {
                angle,
                color: l.color,
                lines,
                right,
                bx,
            });
            continue;
        }
        // cut: where the text has the most room, on two lines when they fit, else on one
        let mut best: Option<Placed> = None;
        let mut best_room = 0.0f32;
        for (fi, form) in forms.iter().enumerate().rev() {
            for along in ALONG {
                let angle = l.a0 + along * l.da;
                let (bx, right, _) = layout(p, angle, &[0.0], line_h);
                let room = if right { p.right - bx.0 } else { bx.2 - p.left };
                let lines: Vec<String> = form.iter().map(|t| cut(measure, t, room)).collect();
                // a label cut down to its ellipsis is left out
                if lines.iter().any(|t| t.is_empty() || t == "…") {
                    continue;
                }
                let widths: Vec<f32> = lines.iter().map(|t| measure(t)).collect();
                let (bx, right, _) = layout(p, angle, &widths, line_h);
                if inside(p, bx) && clear(&placed, bx) && (best.is_none() || room > best_room + 0.01) {
                    best_room = room;
                    best = Some(Placed {
                        angle,
                        color: l.color,
                        lines,
                        right,
                        bx,
                    });
                }
            }
            if best.is_some() && fi > 0 {
                break;
            }
        }
        if let Some(b) = best {
            placed.push(b);
        }
    }
    placed
}

/// Draws the placed labels: each leader from [`LEAD_FROM`] to [`LEAD_BEND`] radii along its
/// angle, then across; the lines centred on the leader's end.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    p: &Plot,
    placed: &[Placed],
    face: &Font,
    color: Rgb,
    line_c: Rgb,
    line_h: f32,
    background: Option<(Rgb, f32)>,
) {
    for l in placed {
        let (c, s) = (l.angle.cos(), l.angle.sin());
        let dir = if l.right { 1.0 } else { -1.0 };
        let p1 = (p.cx + c * p.r * LEAD_FROM, p.cy + s * p.r * LEAD_FROM);
        let p2 = (p.cx + c * p.r * LEAD_BEND, p.cy + s * p.r * LEAD_BEND);
        let p3 = (p2.0 + dir * LEAD_ACROSS, p2.1);
        cv.polyline(&[p1, p2, p3], line_c, 1.0, 1.0, None);
        let x = p3.0 + dir * TEXT_GAP;
        let n = l.lines.len() as f32;
        let anchor = if l.right { Anchor::Start } else { Anchor::End };
        for (k, t) in l.lines.iter().enumerate() {
            let y = p2.1 + (k as f32 - (n - 1.0) / 2.0) * line_h;
            if let Some(bg) = background {
                crate::axes::label_box(cv, ctx, x, y, t, face.size, anchor, bg);
            }
            cv.text(
                ctx.fonts,
                &Text::new(t, face.clone(), l.color.unwrap_or(color))
                    .anchor(anchor)
                    .base(Base::Central),
                x,
                y,
            );
        }
    }
}

/// Inside labels (the third reading, `fluent2_layout.pie_inside`): how far from the centre a
/// pie's label sits, in radii: the last slice's at half the radius, the one before it at three
/// quarters, and so on alternately (Desktop's 15 recorded inside labels); a donut's sits in the
/// middle of its ring.
pub(crate) const INSIDE_RADII: [f32; 2] = [0.5, 0.75];
/// An inside label's line pitch in font sizes (Desktop: 15.33 px for 12.67 px text; each line's
/// box is [`LINE`] tall), and its box's padding beside and above and below the text (page px).
pub(crate) const INSIDE_LINE: f32 = 1.21;
pub(crate) const INSIDE_PAD: (f32, f32) = (4.0, 2.0);
/// The box under an inside label: #E6E6E6 at half opacity.
pub(crate) const INSIDE_BOX: (Rgb, f32) = (Rgb(0xE6, 0xE6, 0xE6), 0.5);

/// A placed inside label: its lines, their centres, and its text block (left, top, right,
/// bottom).
#[derive(Clone, Debug)]
pub(crate) struct InsidePlaced {
    pub color: Option<Rgb>,
    pub lines: Vec<(String, f32, f32)>,
    pub bx: (f32, f32, f32, f32),
}

/// Places inside labels in the slices' order, each at its slice's middle angle and at its one
/// distance from the centre ([`INSIDE_RADII`]; a donut: its ring's middle, `ri` its hole), on
/// two lines (the first part over the rest), each line cut with "…" so that its box stays within
/// the pie's width. A
/// label whose text block would overlap a label placed before it, or with a line cut to nothing,
/// is left out. Returns the placed labels and the indexes of those left out (Desktop draws them
/// outside under "prefer inside").
pub(crate) fn place_inside(
    p: &Plot,
    ri: f32,
    labels: &[SliceLabel],
    measure: &dyn Fn(&str) -> f32,
    px: f32,
) -> (Vec<InsidePlaced>, Vec<usize>) {
    let (lh, pitch) = (px * LINE, px * INSIDE_LINE);
    let mut placed: Vec<InsidePlaced> = Vec::new();
    let mut out = Vec::new();
    let n_all = labels.len();
    for (i, l) in labels.iter().enumerate() {
        let parts: Vec<&str> = [l.l1.as_str(), l.l2.as_str()]
            .into_iter()
            .filter(|t| !t.is_empty())
            .collect();
        let n = parts.len();
        let rad = if ri > 0.0 {
            (ri + p.r) / 2.0
        } else {
            let k = n_all.saturating_sub(i + 1) % 2;
            INSIDE_RADII.get(k).copied().unwrap_or(0.5) * p.r
        };
        let angle = l.a0 + l.da / 2.0;
        let (x, y) = (p.cx + angle.cos() * rad, p.cy + angle.sin() * rad);
        let h = n as f32 * lh;
        // each line cut with "…" so that its box stays within the pie's width (Desktop cut
        // "(26,51%)" so, and let others reach past the arc above and below)
        let room = 2.0 * (p.r - (x - p.cx).abs() - INSIDE_PAD.0).max(0.0);
        let lines: Vec<(String, f32, f32)> = parts
            .iter()
            .enumerate()
            .map(|(k, t)| {
                let ly = y - h / 2.0 + lh / 2.0 + k as f32 * pitch;
                (cut(measure, t, room), x, ly)
            })
            .collect();
        let w = lines.iter().map(|t| measure(&t.0)).fold(0.0f32, f32::max);
        let bx = (x - w / 2.0, y - h / 2.0, x + w / 2.0, y + h / 2.0);
        let free = placed
            .iter()
            .all(|q| bx.2 <= q.bx.0 || bx.0 >= q.bx.2 || bx.3 <= q.bx.1 || bx.1 >= q.bx.3);
        if n > 0 && free && lines.iter().all(|t| !t.0.is_empty() && t.0 != "…") {
            placed.push(InsidePlaced {
                color: l.color,
                lines,
                bx,
            });
        } else {
            out.push(i);
        }
    }
    (placed, out)
}

/// Draws inside labels: a box of [`INSIDE_BOX`] round each, its text centred.
pub(crate) fn draw_inside(cv: &mut Canvas, ctx: &Ctx<'_>, placed: &[InsidePlaced], face: &Font, color: Rgb) {
    let (px, py) = INSIDE_PAD;
    for l in placed {
        let (w, h) = (l.bx.2 - l.bx.0, l.bx.3 - l.bx.1);
        cv.rect(
            l.bx.0 - px,
            l.bx.1 - py,
            w + 2.0 * px,
            h + 2.0 * py,
            INSIDE_BOX.0,
            INSIDE_BOX.1,
        );
        for (t, x, y) in &l.lines {
            cv.text(
                ctx.fonts,
                &Text::new(t, face.clone(), l.color.unwrap_or(color))
                    .anchor(Anchor::Middle)
                    .base(Base::Central),
                *x,
                *y,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::fonts::FontBook;

    /// Desktop 2.161.732.0's pie labels (tests/desktop/rendertest.json `fluent2_layout.pie_labels`).
    fn rec() -> Value {
        let all: Value = serde_json::from_str(include_str!("../tests/desktop/rendertest.json")).unwrap();
        all["fluent2_layout"]["pie_labels"].clone()
    }

    type Label = Option<(f32, Vec<String>)>;

    /// A recorded case placed by [`place`] with Desktop's own centre, radius, label box and texts:
    /// per slice, where Desktop put its label (the fraction along the slice, the lines) and where
    /// we do.
    fn replay(c: &Value, px: f32, line_h: f32) -> Vec<(String, Label, Label)> {
        let fonts = FontBook::bundled_only();
        let face = Font::new("Segoe UI", px);
        let measure = |t: &str| fonts.measure(&face, t);
        let f = |k: &str| c[k].as_f64().unwrap() as f32;
        let p = Plot {
            cx: f("cx"),
            cy: f("cy"),
            r: f("r"),
            left: f("left"),
            right: f("right"),
            top: f("top"),
            bottom: f("bottom"),
        };
        let slices = c["slices"].as_array().unwrap();
        let mut a = -std::f32::consts::FRAC_PI_2;
        let mut labels = Vec::new();
        for s in slices {
            let da = s["share"].as_f64().unwrap() as f32 * std::f32::consts::TAU;
            labels.push(SliceLabel {
                l1: s["l1"].as_str().unwrap().into(),
                l2: s["l2"].as_str().unwrap().into(),
                a0: a,
                da,
                color: None,
            });
            a += da;
        }
        let placed = place(&p, &labels, &measure, line_h);
        labels
            .iter()
            .zip(slices)
            .map(|(l, s)| {
                let desktop = s.get("along").map(|al| {
                    let lines = s["lines"].as_array().unwrap();
                    (
                        al.as_f64().unwrap() as f32,
                        lines.iter().map(|t| t.as_str().unwrap().to_string()).collect(),
                    )
                });
                let ours = placed
                    .iter()
                    .find(|q| q.angle >= l.a0 - 1e-4 && q.angle <= l.a0 + l.da + 1e-4)
                    .map(|q| (((q.angle - l.a0) / l.da * 100.0).round() / 100.0, q.lines.clone()));
                (s["name"].as_str().unwrap().to_string(), desktop, ours)
            })
            .collect()
    }

    /// Same place along the slice, same number of lines, cut or whole alike; or both left out.
    fn agree(d: &Label, o: &Label) -> bool {
        let cut = |l: &[String]| l.iter().any(|t| t.contains('…'));
        match (d, o) {
            (Some((a, l)), Some((b, m))) => (a - b).abs() < 0.01 && l.len() == m.len() && cut(l) == cut(m),
            (None, None) => true,
            _ => false,
        }
    }

    /// On Desktop's 73 recorded pies and donuts, most labels take Desktop's place along their
    /// slice (middle, quarter, three quarters) and its form (one line, two, cut, left out); each
    /// of the four rules is seen agreeing with Desktop. The rule of 2026-12-16 agreed on 307 of
    /// the 377 labels; this one on 322.
    #[test]
    fn labels_move_wrap_and_cut_as_desktop_did() {
        let r = rec();
        let px = r["font_px"].as_f64().unwrap() as f32;
        let lh = r["line_px"].as_f64().unwrap() as f32;
        let (mut same, mut all, mut moved, mut wrapped, mut cut, mut out) = (0, 0, 0, 0, 0, 0);
        let mut differ = Vec::new();
        for c in r["cases"].as_array().unwrap() {
            for (name, d, o) in replay(c, px, lh) {
                all += 1;
                if agree(&d, &o) {
                    same += 1;
                    match &o {
                        Some((a, l)) => {
                            moved += usize::from((a - 0.5).abs() > 0.01);
                            wrapped += usize::from(l.len() == 2);
                            cut += usize::from(l.iter().any(|t| t.contains('…')));
                        }
                        None => out += 1,
                    }
                } else {
                    differ.push(format!("{} / {name}: Desktop {d:?}, BIcraft {o:?}", c["key"]));
                }
            }
        }
        // each rule is seen agreeing with Desktop, and the whole agrees on most labels
        assert!(
            moved > 10 && wrapped > 10 && cut > 5 && out > 2,
            "{moved} {wrapped} {cut} {out}"
        );
        assert!(same * 100 >= all * 85, "{same} of {all}:\n{}", differ.join("\n"));
    }

    /// A label never leaves the plot, and two labels never overlap.
    #[test]
    fn labels_stay_inside_and_apart() {
        let r = rec();
        let fonts = FontBook::bundled_only();
        let face = Font::new("Segoe UI", 12.67);
        let measure = |t: &str| fonts.measure(&face, t);
        let p = Plot {
            cx: 120.0,
            cy: 150.0,
            r: 60.0,
            left: 0.0,
            right: 240.0,
            top: 40.0,
            bottom: 260.0,
        };
        let shares = [0.3, 0.02, 0.02, 0.02, 0.25, 0.01, 0.01, 0.2, 0.17];
        let mut a = -std::f32::consts::FRAC_PI_2;
        let labels: Vec<SliceLabel> = shares
            .iter()
            .map(|s| {
                let da = s * std::f32::consts::TAU;
                let l = SliceLabel {
                    l1: "Category name".into(),
                    l2: format!("1,234K ({:.2}%)", s * 100.0),
                    a0: a,
                    da,
                    color: None,
                };
                a += da;
                l
            })
            .collect();
        let placed = place(&p, &labels, &measure, r["line_px"].as_f64().unwrap() as f32);
        assert!(!placed.is_empty() && placed.len() < labels.len(), "{placed:?}");
        for (k, q) in placed.iter().enumerate() {
            assert!(q.bx.0 >= p.left - 0.5 && q.bx.2 <= p.right + 0.5, "{q:?}");
            assert!(q.bx.1 >= p.top - 0.5 && q.bx.3 <= p.bottom + 0.5, "{q:?}");
            for o in placed.iter().skip(k + 1) {
                let apart = q.bx.2 <= o.bx.0 || q.bx.0 >= o.bx.2 || q.bx.3 <= o.bx.1 || q.bx.1 >= o.bx.3;
                assert!(apart, "{q:?} {o:?}");
            }
        }
    }

    #[test]
    fn a_percentage_is_cut_inside_its_parentheses() {
        let fonts = FontBook::bundled_only();
        let face = Font::new("Segoe UI", 12.67);
        let measure = |t: &str| fonts.measure(&face, t);
        let whole = measure("(39,33%)");
        let c = cut(&measure, "(39,33%)", whole - 4.0);
        assert!(
            c.starts_with('(') && c.ends_with("…)") && measure(&c) <= whole - 4.0,
            "{c}"
        );
        assert_eq!(cut(&measure, "(39,33%)", whole), "(39,33%)");
        assert_eq!(cut(&measure, "40K", 0.5), "");
    }

    /// Desktop's inside labels on a pie of 10 slices and one of 5 (`fluent2_layout.pie_inside`
    /// `cases`), replayed with its radius, arcs and text widths: every label takes Desktop's
    /// distance from the centre or is left out as Desktop left it, and is cut as Desktop cut it.
    #[test]
    fn inside_labels_take_desktops_distance_turns_and_cuts() {
        let all: Value = serde_json::from_str(include_str!("../tests/desktop/rendertest.json")).unwrap();
        let pi = &all["fluent2_layout"]["pie_inside"];
        let widths = &pi["widths"];
        // text widths as Desktop measured them; others summed from its glyph widths
        let measure = |t: &str| {
            widths[t].as_f64().map_or_else(
                || {
                    t.chars()
                        .map(|c| match c {
                            '0'..='9' | 'K' => 7.125,
                            '(' | ')' => 3.8,
                            ',' => 2.9,
                            '%' => 9.0,
                            _ => 8.6,
                        })
                        .sum()
                },
                |w| w as f32,
            )
        };
        let px = pi["font_px"].as_f64().unwrap() as f32;
        for c in pi["cases"].as_array().unwrap() {
            let r = c["r"].as_f64().unwrap() as f32;
            let p = Plot {
                cx: 0.0,
                cy: 0.0,
                r,
                left: -200.0,
                right: 200.0,
                top: -165.0,
                bottom: 165.0,
            };
            let mut a = -std::f32::consts::FRAC_PI_2;
            let labels: Vec<SliceLabel> = c["slices"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| {
                    let da = (s[0].as_f64().unwrap() as f32).to_radians();
                    let l = SliceLabel {
                        l1: s[1].as_str().unwrap().into(),
                        l2: s[2].as_str().unwrap().into(),
                        a0: a,
                        da,
                        color: None,
                    };
                    a += da;
                    l
                })
                .collect();
            let (placed, out) = place_inside(&p, 0.0, &labels, &measure, px);
            let mut it = placed.iter();
            for (i, at) in c["at"].as_array().unwrap().iter().enumerate() {
                let name = &c["name"];
                match at.as_f64() {
                    None => assert!(out.contains(&i), "{name} {i}: placed, Desktop left it out"),
                    Some(k) => {
                        assert!(!out.contains(&i), "{name} {i}: left out, Desktop placed it");
                        let q = it.next().unwrap();
                        let (x, y) = ((q.bx.0 + q.bx.2) / 2.0, (q.bx.1 + q.bx.3) / 2.0);
                        let d = x.hypot(y) / r;
                        assert!((d - k as f32).abs() < 0.01, "{name} {i}: at {d}, Desktop {k}");
                        let cut = c["cut"][i.to_string()].as_str();
                        let second = &q.lines[1].0;
                        assert_eq!(second, cut.unwrap_or(&labels[i].l2), "{name} {i}");
                    }
                }
            }
        }
    }
}
