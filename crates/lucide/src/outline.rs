//! An icon's drawing as one path of a 24 × 24 grid, in absolute moves, lines, cubic curves and
//! closings only (`M 1 2 L 3 4 C … Z`), stroked 2 wide with round ends: what a visual carries of an
//! icon (`docs/formats/icons.md`, "Beside a value"), so that each drawer reads four letters. The paths,
//! circles, rectangles and lines of the SVG go in as they are in SVG 1.1; an arc becomes curves of a
//! quarter turn at most.
//!
//! Role: convert png

use std::f64::consts::PI;

/// The value of attribute `key` in the tag `tag`.
fn attr<'a>(tag: &'a str, key: &str) -> Option<&'a str> {
    let want = format!(" {key}=\"");
    let from = tag.find(&want)? + want.len();
    let rest = tag.get(from..)?;
    rest.get(..rest.find('"')?)
}

fn num(tag: &str, key: &str) -> Option<f64> {
    attr(tag, key)?
        .trim()
        .parse()
        .ok()
        .filter(|n: &f64| n.is_finite())
}

/// Two decimals: a hundredth of the grid is less than a tenth of a pixel in an icon of 240.
fn write(out: &mut String, v: f64) {
    let v = (v * 100.0).round() / 100.0;
    // (no "-0")
    let s = format!("{}", if v == 0.0 { 0.0 } else { v });
    out.push(' ');
    out.push_str(&s);
}

/// The path being written, where it is and where its outline began.
#[derive(Default)]
struct Pen {
    out: String,
    at: (f64, f64),
    from: (f64, f64),
}

impl Pen {
    fn put(&mut self, letter: char, points: &[(f64, f64)]) {
        if !self.out.is_empty() {
            self.out.push(' ');
        }
        self.out.push(letter);
        for (x, y) in points {
            write(&mut self.out, *x);
            write(&mut self.out, *y);
        }
        if let Some(p) = points.last() {
            self.at = *p;
        }
    }

    fn go(&mut self, p: (f64, f64)) {
        self.put('M', &[p]);
        self.from = p;
    }

    fn line(&mut self, p: (f64, f64)) {
        self.put('L', &[p]);
    }

    fn curve(&mut self, a: (f64, f64), b: (f64, f64), p: (f64, f64)) {
        self.put('C', &[a, b, p]);
    }

    /// A curve of one handle `c`.
    fn bend(&mut self, c: (f64, f64), p: (f64, f64)) {
        let third = |e: (f64, f64)| (e.0 + (c.0 - e.0) * 2.0 / 3.0, e.1 + (c.1 - e.1) * 2.0 / 3.0);
        self.curve(third(self.at), third(p), p);
    }

    fn close(&mut self) {
        self.put('Z', &[]);
        self.at = self.from;
    }

    /// An elliptic arc to `p` (SVG 1.1, F.6: from its ends to its centre), in curves.
    fn arc(&mut self, (rx, ry): (f64, f64), turn: f64, large: bool, sweep: bool, p: (f64, f64)) {
        let (mut rx, mut ry) = (rx.abs(), ry.abs());
        let q = self.at;
        if rx < 1e-9 || ry < 1e-9 || ((q.0 - p.0).abs() < 1e-9 && (q.1 - p.1).abs() < 1e-9) {
            self.line(p);
            return;
        }
        let (sin, cos) = (turn / 180.0 * PI).sin_cos();
        let (dx, dy) = ((q.0 - p.0) / 2.0, (q.1 - p.1) / 2.0);
        let (x, y) = (cos * dx + sin * dy, cos * dy - sin * dx);
        let grow = (x * x / (rx * rx) + y * y / (ry * ry)).sqrt();
        if grow > 1.0 {
            (rx, ry) = (rx * grow, ry * grow);
        }
        let below = rx * rx * y * y + ry * ry * x * x;
        let k =
            ((rx * rx * ry * ry - below) / below).max(0.0).sqrt() * if large == sweep { -1.0 } else { 1.0 };
        let (cx, cy) = (k * rx * y / ry, -k * ry * x / rx);
        let mid = (
            cos * cx - sin * cy + (q.0 + p.0) / 2.0,
            sin * cx + cos * cy + (q.1 + p.1) / 2.0,
        );
        let start = ((y - cy) / ry).atan2((x - cx) / rx);
        let mut span = ((-y - cy) / ry).atan2((-x - cx) / rx) - start;
        if sweep && span < 0.0 {
            span += 2.0 * PI;
        } else if !sweep && span > 0.0 {
            span -= 2.0 * PI;
        }
        let n = (span.abs() / (PI / 2.0) - 1e-6).ceil().clamp(1.0, 4.0);
        let step = span / n;
        let reach = 4.0 / 3.0 * (step / 4.0).tan();
        let on = |(u, v): (f64, f64)| {
            let (u, v) = (rx * u, ry * v);
            (mid.0 + cos * u - sin * v, mid.1 + sin * u + cos * v)
        };
        let mut a = start;
        for i in 0..n as usize {
            let b = a + step;
            let ((sa, ca), (sb, cb)) = (a.sin_cos(), b.sin_cos());
            let end = if i + 1 == n as usize { p } else { on((cb, sb)) };
            self.curve(
                on((ca - reach * sa, sa + reach * ca)),
                on((cb + reach * sb, sb - reach * cb)),
                end,
            );
            a = b;
        }
    }
}

/// The numbers and letters of a path's `d`.
struct Reader<'a> {
    s: &'a [u8],
    i: usize,
}

impl Reader<'_> {
    fn peek(&mut self) -> Option<u8> {
        while self
            .s
            .get(self.i)
            .is_some_and(|c| c.is_ascii_whitespace() || *c == b',')
        {
            self.i += 1;
        }
        self.s.get(self.i).copied()
    }

    /// The flag of an arc, which may touch what follows it.
    fn flag(&mut self) -> Option<bool> {
        let c = self.peek()?;
        self.i += 1;
        match c {
            b'0' => Some(false),
            b'1' => Some(true),
            _ => None,
        }
    }

    fn num(&mut self) -> Option<f64> {
        self.peek()?;
        let from = self.i;
        let (mut dot, mut power) = (false, false);
        while let Some(c) = self.s.get(self.i) {
            let first = self.i == from || matches!(self.s.get(self.i - 1), Some(b'e' | b'E'));
            match c {
                b'0'..=b'9' => {}
                b'-' | b'+' if first => {}
                b'.' if !dot && !power => dot = true,
                b'e' | b'E' if !power && !first => power = true,
                _ => break,
            }
            self.i += 1;
        }
        let s = std::str::from_utf8(self.s.get(from..self.i)?).ok()?;
        s.parse().ok().filter(|n: &f64| n.is_finite())
    }

    fn pair(&mut self) -> Option<(f64, f64)> {
        Some((self.num()?, self.num()?))
    }
}

/// Draws the path `d` with `pen`; `None` for one that cannot be read.
fn path(pen: &mut Pen, d: &str) -> Option<()> {
    let mut r = Reader {
        s: d.as_bytes(),
        i: 0,
    };
    let mut letter = 0u8;
    // the other end of the last curve's handle, which a smooth one goes on from
    let mut handle: Option<(f64, f64)> = None;
    let mut bend: Option<(f64, f64)> = None;
    pen.at = (0.0, 0.0);
    while let Some(c) = r.peek() {
        if c.is_ascii_alphabetic() {
            letter = c;
            r.i += 1;
        } else if letter == 0 || matches!(letter, b'z' | b'Z') {
            return None;
        }
        let at = pen.at;
        let o = if letter.is_ascii_lowercase() {
            at
        } else {
            (0.0, 0.0)
        };
        let to = |p: (f64, f64)| (p.0 + o.0, p.1 + o.1);
        let mirrored = handle.map_or(at, |h| (2.0 * at.0 - h.0, 2.0 * at.1 - h.1));
        let (mut next, mut bent) = (None, None);
        match letter.to_ascii_lowercase() {
            b'm' => {
                pen.go(to(r.pair()?));
                // what follows a move without a letter are lines
                letter = if letter == b'm' { b'l' } else { b'L' };
            }
            b'l' => pen.line(to(r.pair()?)),
            b'h' => pen.line((r.num()? + o.0, at.1)),
            b'v' => pen.line((at.0, r.num()? + o.1)),
            b'c' => {
                let (a, b, p) = (to(r.pair()?), to(r.pair()?), to(r.pair()?));
                pen.curve(a, b, p);
                next = Some(b);
            }
            b's' => {
                let (b, p) = (to(r.pair()?), to(r.pair()?));
                pen.curve(mirrored, b, p);
                next = Some(b);
            }
            b'q' => {
                let (c, p) = (to(r.pair()?), to(r.pair()?));
                pen.bend(c, p);
                bent = Some(c);
            }
            b't' => {
                let c = bend.map_or(at, |h| (2.0 * at.0 - h.0, 2.0 * at.1 - h.1));
                pen.bend(c, to(r.pair()?));
                bent = Some(c);
            }
            b'a' => {
                let radii = r.pair()?;
                let turn = r.num()?;
                let (large, sweep) = (r.flag()?, r.flag()?);
                pen.arc(radii, turn, large, sweep, to(r.pair()?));
            }
            b'z' => pen.close(),
            _ => return None,
        }
        (handle, bend) = (next, bent);
    }
    Some(())
}

fn ellipse(pen: &mut Pen, (cx, cy): (f64, f64), rx: f64, ry: f64) {
    pen.go((cx + rx, cy));
    pen.arc((rx, ry), 0.0, false, true, (cx - rx, cy));
    pen.arc((rx, ry), 0.0, false, true, (cx + rx, cy));
    pen.close();
}

fn rect(pen: &mut Pen, tag: &str) -> Option<()> {
    let (x, y) = (num(tag, "x").unwrap_or(0.0), num(tag, "y").unwrap_or(0.0));
    let (w, h) = (num(tag, "width")?, num(tag, "height")?);
    let (rx, ry) = (num(tag, "rx"), num(tag, "ry"));
    let (rx, ry) = (rx.or(ry).unwrap_or(0.0), ry.or(rx).unwrap_or(0.0));
    let (rx, ry) = (rx.min(w / 2.0), ry.min(h / 2.0));
    let (r, b) = (x + w, y + h);
    pen.go((x + rx, y));
    pen.line((r - rx, y));
    let round = rx > 0.0 && ry > 0.0;
    let mut corner = |line: (f64, f64), to: (f64, f64)| {
        if round {
            pen.arc((rx, ry), 0.0, false, true, to);
        }
        pen.line(line);
    };
    corner((r, b - ry), (r, y + ry));
    corner((x + rx, b), (r - rx, b));
    corner((x, y + ry), (x, b - ry));
    if round {
        pen.arc((rx, ry), 0.0, false, true, (x + rx, y));
    }
    pen.close();
    Some(())
}

fn points(pen: &mut Pen, list: &str, closed: bool) -> Option<()> {
    let mut r = Reader {
        s: list.as_bytes(),
        i: 0,
    };
    let mut first = true;
    while r.peek().is_some() {
        let p = r.pair()?;
        if first {
            pen.go(p)
        } else {
            pen.line(p)
        }
        first = false;
    }
    if closed {
        pen.close();
    }
    Some(())
}

/// The drawing of `svg`, one of Lucide's; `None` for one with an element that is not of the set's.
pub(crate) fn of(svg: &str) -> Option<String> {
    let mut pen = Pen::default();
    // (a line break parts the attributes of the root alone)
    for tag in svg.split('<').skip(1) {
        let tag = tag.split('>').next()?.replace(['\n', '\r', '\t'], " ");
        let name = tag.split([' ', '/']).next().unwrap_or("");
        let at = |x: &str, y: &str| (num(&tag, x).unwrap_or(0.0), num(&tag, y).unwrap_or(0.0));
        match name {
            // (its end, the root, and a comment)
            "" | "svg" => {}
            _ if name.starts_with('!') => {}
            "path" => path(&mut pen, attr(&tag, "d")?)?,
            "circle" => {
                let r = num(&tag, "r")?;
                ellipse(&mut pen, at("cx", "cy"), r, r);
            }
            "ellipse" => ellipse(&mut pen, at("cx", "cy"), num(&tag, "rx")?, num(&tag, "ry")?),
            "rect" => rect(&mut pen, &tag)?,
            "line" => {
                pen.go(at("x1", "y1"));
                pen.line(at("x2", "y2"));
            }
            "polyline" | "polygon" => points(&mut pen, attr(&tag, "points")?, name == "polygon")?,
            _ => return None,
        }
    }
    (!pen.out.is_empty()).then_some(pen.out)
}
