//! A page's text with its positions (ISO 32000-1 §8.4, §9.3, §9.4): content streams run for
//! their graphics state, text state and text-showing operators, form XObjects followed, each
//! shown glyph placed in user space with the direction it runs in; the straight horizontal and vertical lines that painted
//! paths draw (§8.5) are kept for ruled tables. Images are only noted, so a page with nothing
//! but images can say it has no text. Text that nobody sees is left out: outside the page or the
//! clipping path (§8.5.4), in a layer that is off (§8.11), in the white of the paper with nothing painted
//! under it.
//!
//! Role: parse pdf text

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::doc::Doc;
use super::font::Font;
use super::object::{Dict, Lexer, Obj, Tok, get, object};
use super::turn::Shown;
use super::{PdfError, R, bad};

/// A straight horizontal or vertical line a painted path draws, in user space.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Rule {
    pub(crate) x0: f64,
    pub(crate) y0: f64,
    pub(crate) x1: f64,
    pub(crate) y1: f64,
}

/// Lines a page may draw; the ruled tables of a page with more are not looked for.
const MAX_RULES: usize = 1 << 16;
/// Lines shorter than this (in user space units) are not kept: the ends of a thin filled
/// rectangle, dots.
const MIN_RULE: f64 = 2.0;
/// A line whose ends differ by at most this across its direction is straight.
const STRAIGHT: f64 = 0.5;

type Matrix = [f64; 6];

/// A rectangle: its left, bottom, right and top.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Area(pub(crate) [f64; 4]);

impl Area {
    /// The one around `points`; `None` without any.
    fn around(points: impl IntoIterator<Item = (f64, f64)>) -> Option<Self> {
        let mut out: Option<[f64; 4]> = None;
        for (x, y) in points {
            let [a, b, c, d] = out.unwrap_or([x, y, x, y]);
            out = Some([a.min(x), b.min(y), c.max(x), d.max(y)]);
        }
        out.map(Area)
    }

    pub(crate) fn and(self, other: Area) -> Area {
        let ([a, b, c, d], [e, f, g, h]) = (self.0, other.0);
        Area([a.max(e), b.max(f), c.min(g), d.min(h)])
    }

    fn holds(&self, (x, y): (f64, f64)) -> bool {
        let [a, b, c, d] = self.0;
        a <= x && x <= c && b <= y && y <= d
    }
}

/// Painted areas kept to tell white text on a dark ground from text nobody sees; past them, all is kept.
const MAX_PAINTED: usize = 4_096;
/// A line this wide may be the ground of a text.
const WIDE_LINE: f64 = 6.0;

const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn mul(a: &Matrix, b: &Matrix) -> Matrix {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

fn apply(m: &Matrix, x: f64, y: f64) -> (f64, f64) {
    (x * m[0] + y * m[2] + m[4], x * m[1] + y * m[3] + m[5])
}

fn translate(x: f64, y: f64) -> Matrix {
    [1.0, 0.0, 0.0, 1.0, x, y]
}

#[derive(Clone)]
struct State {
    ctm: Matrix,
    font: Option<Rc<Font>>,
    size: f64,
    char_space: f64,
    word_space: f64,
    scale: f64,
    leading: f64,
    rise: f64,
    /// Where something shows; `None`: everywhere.
    clip: Option<Area>,
    /// The colour that fills shapes and text is the white of the paper.
    pale: bool,
    /// The same of the colour of lines.
    pale_line: bool,
    line_width: f64,
}

/// Graphics states a `q` may save.
const MAX_SAVED: usize = 256;
/// Form XObjects nested in one another.
const MAX_FORMS: usize = 12;

/// What a page's content gave: its glyphs, its ruled lines, whether it draws more of these than
/// are kept, whether it draws images, and why some text could not be read.
#[derive(Default)]
pub(crate) struct PageText {
    pub(crate) glyphs: Vec<Shown>,
    pub(crate) rules: Vec<Rule>,
    pub(crate) too_many_rules: bool,
    pub(crate) images: bool,
    pub(crate) problem: Option<String>,
}

pub(crate) struct Run<'d, 'a> {
    doc: &'d mut Doc<'a>,
    out: PageText,
    fonts: HashMap<u32, Rc<Font>>,
    /// The part of the page that shows.
    page: Option<Area>,
    /// The layers that are off, by their object.
    off: Rc<HashSet<u32>>,
    /// What is painted in another colour than the paper's.
    painted: Vec<Area>,
}

impl<'d, 'a> Run<'d, 'a> {
    pub(crate) fn new(doc: &'d mut Doc<'a>, page: Option<Area>, off: Rc<HashSet<u32>>) -> Self {
        Run {
            doc,
            out: PageText::default(),
            fonts: HashMap::new(),
            page,
            off,
            painted: Vec::new(),
        }
    }

    pub(crate) fn finish(mut self) -> PageText {
        // a page whose text is all white has a ground that was not seen
        let some_shows = self.out.glyphs.iter().any(|g| !g.pale);
        if some_shows && self.painted.len() < MAX_PAINTED {
            let painted = std::mem::take(&mut self.painted);
            self.out
                .glyphs
                .retain(|g| !g.pale || painted.iter().any(|a| a.holds(g.middle())));
        }
        self.out
    }

    /// Notes what is painted, as far as it shows.
    fn ground(&mut self, area: Option<Area>, clip: Option<Area>) {
        let Some(area) = area.or(clip).or(self.page) else {
            // all of a page whose size is not known
            self.painted.resize(MAX_PAINTED, Area([0.0; 4]));
            return;
        };
        if self.painted.len() < MAX_PAINTED {
            self.painted.push(clip.map_or(area, |c| area.and(c)));
        }
    }

    /// Whether the optional content `o` (a layer, or layers of which one that is on is enough) is off.
    fn is_off(&mut self, o: Option<&Obj>) -> R<bool> {
        let Some(o) = o.filter(|_| !self.off.is_empty()) else {
            return Ok(false);
        };
        if let Obj::Ref(n) = o
            && self.off.contains(n)
        {
            return Ok(true);
        }
        let Some(d) = self.doc.dict(Some(o))? else {
            return Ok(false);
        };
        if get(&d, b"Type").and_then(Obj::name) != Some(b"OCMD") || get(&d, b"VE").is_some() {
            return Ok(false);
        }
        let layers = match get(&d, b"OCGs") {
            Some(one @ Obj::Ref(_)) => match self.doc.resolve(one)? {
                Obj::Array(a) => a,
                _ => vec![one.clone()],
            },
            Some(Obj::Array(a)) => a.clone(),
            _ => return Ok(false),
        };
        let off = |o: &Obj| matches!(o, Obj::Ref(n) if self.off.contains(n));
        Ok(!layers.is_empty()
            && match get(&d, b"P").and_then(Obj::name) {
                Some(b"AllOn") => layers.iter().any(off),
                Some(b"AnyOff") => !layers.iter().any(off),
                Some(b"AllOff") => !layers.iter().all(off),
                _ => layers.iter().all(off),
            })
    }

    fn problem(&mut self, why: String) {
        if self.out.problem.is_none() {
            self.out.problem = Some(why);
        }
    }

    /// Runs a content stream with its resources under the matrix `ctm`.
    pub(crate) fn content(&mut self, data: &[u8], resources: &Dict) -> R<()> {
        self.run(data, resources, (IDENTITY, self.page, false), 0)
    }

    /// The same of a form too, with the clipping and the colour it is drawn under.
    fn run(
        &mut self,
        data: &[u8],
        resources: &Dict,
        (ctm, clip, pale): (Matrix, Option<Area>, bool),
        forms: usize,
    ) -> R<()> {
        let mut st = State {
            ctm,
            clip,
            pale,
            pale_line: false,
            line_width: 1.0,
            font: None,
            size: 0.0,
            char_space: 0.0,
            word_space: 0.0,
            scale: 1.0,
            leading: 0.0,
            rise: 0.0,
        };
        let mut saved: Vec<State> = Vec::new();
        let mut tm = IDENTITY;
        let mut tlm = IDENTITY;
        let mut ops: Vec<Obj> = Vec::new();
        // the path being built: its straight lines, current point and subpath start
        let mut path: Vec<Rule> = Vec::new();
        let (mut current, mut start) = ((0.0, 0.0), (0.0, 0.0));
        // all its points, and whether it is to clip what follows
        let (mut points, mut clips): (Option<Area>, bool) = (None, false);
        // the marked content open, each whether it hides what is in it
        let mut marked: Vec<bool> = Vec::new();
        let mut lex = Lexer::new(data, 0);
        loop {
            let tok = match lex.token() {
                Ok(Some(t)) => t,
                Ok(None) => break,
                // a damaged stream ends here, the text before it kept
                Err(_) => {
                    self.problem("a content stream is damaged; the text after the damage is not read".into());
                    break;
                }
            };
            let op = match tok {
                Tok::Word(w) if !matches!(w, b"true" | b"false" | b"null") => w,
                t => {
                    match object(&mut lex, t, false, 0) {
                        Ok(o) => {
                            if ops.len() < 64 {
                                ops.push(o);
                            }
                        }
                        Err(_) => {
                            self.problem(
                                "a content stream is damaged; the text after the damage is not read".into(),
                            );
                            break;
                        }
                    }
                    continue;
                }
            };
            self.doc.tick(1)?;
            let num = |i: usize| ops.get(i).and_then(Obj::number).unwrap_or(0.0);
            let all = |n: usize, v: f64| ops.len() == n && (0..n).all(|i| num(i) == v);
            // the points the operator adds to the path
            let pairs = match op {
                b"m" | b"l" => 1,
                b"c" => 3,
                b"v" | b"y" => 2,
                _ => 0,
            };
            let mut added: Vec<(f64, f64)> = (0..pairs)
                .filter(|_| ops.len() >= 2 * pairs)
                .map(|i| apply(&st.ctm, num(2 * i), num(2 * i + 1)))
                .collect();
            if op == b"re" && ops.len() >= 4 {
                let (x, y, w, h) = (num(0), num(1), num(2), num(3));
                added.extend(
                    [(x, y), (x + w, y), (x + w, y + h), (x, y + h)].map(|(x, y)| apply(&st.ctm, x, y)),
                );
            }
            if let Some(Area([a, b, c, d])) = Area::around(added) {
                points = Area::around(
                    points
                        .iter()
                        .flat_map(|p| [(p.0[0], p.0[1]), (p.0[2], p.0[3])])
                        .chain([(a, b), (c, d)]),
                );
            }
            match op {
                b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" if !st.pale => {
                    self.ground(points, st.clip);
                }
                b"S" | b"s" if !st.pale_line && st.line_width >= WIDE_LINE => {
                    let half = st.line_width / 2.0;
                    let wide =
                        points.map(|Area([a, b, c, d])| Area([a - half, b - half, c + half, d + half]));
                    self.ground(wide, st.clip);
                }
                b"sh" => self.ground(None, st.clip),
                _ => {}
            }
            if matches!(op, b"W" | b"W*") {
                clips = true;
            }
            if matches!(
                op,
                b"n" | b"S" | b"s" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*"
            ) {
                if let Some(p) = points.take().filter(|_| clips) {
                    st.clip = Some(st.clip.map_or(p, |c| c.and(p)));
                }
                clips = false;
            }
            match op {
                b"g" => st.pale = all(1, 1.0),
                b"rg" => st.pale = all(3, 1.0),
                b"k" => st.pale = all(4, 0.0),
                // (one component may be an ink: 1 is all of it)
                b"sc" | b"scn" => st.pale = all(3, 1.0) || all(4, 0.0),
                b"cs" => st.pale = false,
                b"G" => st.pale_line = all(1, 1.0),
                b"RG" => st.pale_line = all(3, 1.0),
                b"K" => st.pale_line = all(4, 0.0),
                b"SC" | b"SCN" => st.pale_line = all(3, 1.0) || all(4, 0.0),
                b"CS" => st.pale_line = false,
                b"w" => st.line_width = num(0) * st.ctm[0].hypot(st.ctm[1]),
                b"BMC" | b"BDC" => {
                    if marked.len() >= MAX_SAVED {
                        return bad("marked content nested too deep");
                    }
                    let hidden = match (op, ops.first().and_then(Obj::name), ops.get(1)) {
                        (b"BDC", Some(b"OC"), Some(Obj::Name(n))) => {
                            let listed = self.doc.dict(get(resources, b"Properties"))?.unwrap_or_default();
                            self.is_off(get(&listed, n))?
                        }
                        _ => false,
                    };
                    marked.push(hidden);
                }
                b"EMC" => {
                    marked.pop();
                }
                b"q" => {
                    if saved.len() >= MAX_SAVED {
                        return bad("graphics states saved too deep");
                    }
                    saved.push(st.clone());
                }
                b"Q" => {
                    if let Some(s) = saved.pop() {
                        st = s;
                    }
                }
                b"cm" if ops.len() >= 6 => {
                    let m = [num(0), num(1), num(2), num(3), num(4), num(5)];
                    st.ctm = mul(&m, &st.ctm);
                }
                b"m" if ops.len() >= 2 => {
                    current = apply(&st.ctm, num(0), num(1));
                    start = current;
                }
                b"l" if ops.len() >= 2 => {
                    let to = apply(&st.ctm, num(0), num(1));
                    self.line(&mut path, current, to);
                    current = to;
                }
                // curves are not ruled lines; only their end point is kept
                b"c" if ops.len() >= 6 => current = apply(&st.ctm, num(4), num(5)),
                b"v" | b"y" if ops.len() >= 4 => current = apply(&st.ctm, num(2), num(3)),
                b"h" => {
                    self.line(&mut path, current, start);
                    current = start;
                }
                b"re" if ops.len() >= 4 => {
                    let (x, y, w, h) = (num(0), num(1), num(2), num(3));
                    let c = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
                        .map(|(px, py)| apply(&st.ctm, px, py));
                    for (i, &a) in c.iter().enumerate() {
                        if let Some(&b) = c.get((i + 1) % 4) {
                            self.line(&mut path, a, b);
                        }
                    }
                    current = c[0];
                    start = current;
                }
                b"s" | b"b" | b"b*" => {
                    self.line(&mut path, current, start);
                    self.paint(&mut path);
                }
                b"S" | b"f" | b"F" | b"f*" | b"B" | b"B*" => self.paint(&mut path),
                b"n" => path.clear(),
                b"BT" => {
                    tm = IDENTITY;
                    tlm = IDENTITY;
                }
                b"Tc" => st.char_space = num(0),
                b"Tw" => st.word_space = num(0),
                b"Tz" => st.scale = num(0) / 100.0,
                b"TL" => st.leading = num(0),
                b"Ts" => st.rise = num(0),
                b"Tf" => {
                    st.size = num(1);
                    st.font = match ops.first().and_then(Obj::name) {
                        Some(n) => self.font(resources, n)?,
                        None => None,
                    };
                }
                b"Td" | b"TD" => {
                    if op == b"TD" {
                        st.leading = -num(1);
                    }
                    tlm = mul(&translate(num(0), num(1)), &tlm);
                    tm = tlm;
                }
                b"Tm" if ops.len() >= 6 => {
                    tlm = [num(0), num(1), num(2), num(3), num(4), num(5)];
                    tm = tlm;
                }
                b"T*" => {
                    tlm = mul(&translate(0.0, -st.leading), &tlm);
                    tm = tlm;
                }
                b"Tj" | b"'" | b"\"" => {
                    if op != b"Tj" {
                        if op == b"\"" {
                            st.word_space = num(0);
                            st.char_space = num(1);
                        }
                        tlm = mul(&translate(0.0, -st.leading), &tlm);
                        tm = tlm;
                    }
                    if let Some(Obj::Str(s)) = ops.last() {
                        let s = s.clone();
                        self.show(&st, &mut tm, &s, marked.contains(&true))?;
                    }
                }
                b"TJ" => {
                    if let Some(Obj::Array(items)) = ops.first() {
                        let items = items.clone();
                        let hidden = marked.contains(&true);
                        for item in &items {
                            match item {
                                Obj::Str(s) => self.show(&st, &mut tm, s, hidden)?,
                                other => {
                                    let n = other.number().unwrap_or(0.0);
                                    tm = mul(&translate(-n / 1000.0 * st.size * st.scale, 0.0), &tm);
                                }
                            }
                        }
                    }
                }
                b"Do" if !marked.contains(&true) => {
                    if let Some(n) = ops.first().and_then(Obj::name) {
                        let n = n.to_vec();
                        self.xobject(resources, &n, &st, forms)?;
                    }
                }
                b"BI" => {
                    self.out.images = true;
                    self.image(&st);
                    skip_inline_image(&mut lex);
                }
                _ => {}
            }
            ops.clear();
        }
        Ok(())
    }

    /// Adds the line from `a` to `b` to the path when it is straight, horizontal or vertical,
    /// and long enough, while there is room for it.
    fn line(&self, path: &mut Vec<Rule>, a: (f64, f64), b: (f64, f64)) {
        let (dx, dy) = ((b.0 - a.0).abs(), (b.1 - a.1).abs());
        let straight = (dx <= STRAIGHT && dy >= MIN_RULE) || (dy <= STRAIGHT && dx >= MIN_RULE);
        if straight && [a.0, a.1, b.0, b.1].iter().all(|v| v.is_finite()) && path.len() <= MAX_RULES {
            path.push(Rule {
                x0: a.0,
                y0: a.1,
                x1: b.0,
                y1: b.1,
            });
        }
    }

    /// A painting operator: the path's lines are drawn.
    fn paint(&mut self, path: &mut Vec<Rule>) {
        if path.len().saturating_add(self.out.rules.len()) > MAX_RULES {
            self.out.too_many_rules = true;
            path.clear();
        }
        self.out.rules.append(path);
    }

    fn font(&mut self, resources: &Dict, name: &[u8]) -> R<Option<Rc<Font>>> {
        let fonts = self.doc.dict(get(resources, b"Font"))?.unwrap_or_default();
        let Some(entry) = get(&fonts, name) else {
            self.problem(format!(
                "text uses the font {}, which the page does not define",
                String::from_utf8_lossy(name)
            ));
            return Ok(None);
        };
        let key = match entry {
            Obj::Ref(r) => Some(*r),
            _ => None,
        };
        if let Some(f) = key.and_then(|k| self.fonts.get(&k)) {
            return Ok(Some(Rc::clone(f)));
        }
        let Some(d) = self.doc.dict(Some(entry))? else {
            return Ok(None);
        };
        let font = match Font::load(self.doc, &d, &String::from_utf8_lossy(name)) {
            Ok(f) => Rc::new(f),
            Err(PdfError::Limit(m)) => return Err(PdfError::Limit(m)),
            Err(e) => {
                self.problem(format!("font {}: {e}", String::from_utf8_lossy(name)));
                return Ok(None);
            }
        };
        if let Some(k) = key {
            self.fonts.insert(k, Rc::clone(&font));
        }
        Ok(Some(font))
    }

    /// An image is drawn: in the unit square of its space.
    fn image(&mut self, st: &State) {
        let corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
        let area = Area::around(corners.map(|(x, y)| apply(&st.ctm, x, y)));
        self.ground(area, st.clip);
    }

    /// Shows the string `s`; `hidden`: in a layer that is off, so that only what follows moves.
    fn show(&mut self, st: &State, tm: &mut Matrix, s: &[u8], hidden: bool) -> R<()> {
        let Some(font) = st.font.clone() else {
            self.problem("text is shown without a font".into());
            return Ok(());
        };
        if font.vertical {
            self.problem(format!(
                "font {} writes vertically, which BIcraft does not lay out",
                font.name
            ));
            return Ok(());
        }
        let clip = match (st.clip, self.page) {
            (Some(a), Some(b)) => Some(a.and(b)),
            (a, b) => a.or(b),
        };
        for (code, len) in font.codes(s) {
            self.doc.tick(1)?;
            let w = font.width(code);
            let m = mul(tm, &st.ctm);
            let (x, y) = apply(&m, 0.0, st.rise);
            // the text's direction and what one unit of width is along it
            let (dx, dy) = (m[0] * st.size * st.scale, m[1] * st.size * st.scale);
            let unit = dx.hypot(dy);
            let dir = if unit > 0.0 {
                (dx / unit, dy / unit)
            } else {
                (1.0, 0.0)
            };
            let size = st.size * (m[2] * m[2] + m[3] * m[3]).sqrt();
            let glyph = Shown {
                x,
                y,
                dir,
                advance: w * unit,
                size: size.abs(),
                text: String::new(),
                pale: st.pale,
            };
            let seen = !hidden && clip.is_none_or(|c| c.holds(glyph.middle()));
            match font.text(code) {
                _ if !seen => {}
                Ok(text) => {
                    if self.out.glyphs.len() >= self.doc.caps.max_glyphs {
                        return Err(PdfError::Limit(format!(
                            "a PDF page shows more than {} characters",
                            self.doc.caps.max_glyphs
                        )));
                    }
                    if [x, y, dir.0, dir.1, glyph.advance, size]
                        .iter()
                        .all(|v| v.is_finite())
                    {
                        self.out.glyphs.push(Shown { text, ..glyph });
                    }
                }
                Err(why) => self.problem(why),
            }
            let space = if len == 1 && code == 32 {
                st.word_space
            } else {
                0.0
            };
            let advance = (w * st.size + st.char_space + space) * st.scale;
            *tm = mul(&translate(advance, 0.0), tm);
        }
        Ok(())
    }

    fn xobject(&mut self, resources: &Dict, name: &[u8], st: &State, forms: usize) -> R<()> {
        let xobjects = self.doc.dict(get(resources, b"XObject"))?.unwrap_or_default();
        let Some(entry) = get(&xobjects, name) else {
            return Ok(());
        };
        let obj = self.doc.resolve(entry)?;
        let Obj::Stream(d, _, _) = &obj else {
            return Ok(());
        };
        if self.is_off(get(d, b"OC"))? {
            return Ok(());
        }
        match get(d, b"Subtype").and_then(Obj::name) {
            Some(b"Image") => {
                self.out.images = true;
                self.image(st);
            }
            Some(b"Form") => {
                if forms >= MAX_FORMS {
                    return bad("form XObjects nested too deep");
                }
                let matrix = match get(d, b"Matrix") {
                    Some(Obj::Array(a)) if a.len() == 6 => {
                        let n = |i: usize| a.get(i).and_then(Obj::number).unwrap_or(0.0);
                        [n(0), n(1), n(2), n(3), n(4), n(5)]
                    }
                    _ => IDENTITY,
                };
                let own = self.doc.dict(get(d, b"Resources"))?;
                let data = match self.doc.stream_data(&obj) {
                    Ok(data) => data,
                    Err(PdfError::Limit(m)) => return Err(PdfError::Limit(m)),
                    Err(e) => {
                        self.problem(format!("a form's content does not read: {e}"));
                        return Ok(());
                    }
                };
                let res = own.unwrap_or_else(|| resources.clone());
                self.run(&data, &res, (mul(&matrix, &st.ctm), st.clip, st.pale), forms + 1)?;
            }
            _ => {}
        }
        Ok(())
    }
}

/// Skips an inline image after its `BI`: the dictionary up to `ID`, then the data up to an `EI`
/// between white space.
fn skip_inline_image(lex: &mut Lexer<'_>) {
    loop {
        match lex.token() {
            Ok(Some(Tok::Word(b"ID"))) => break,
            Ok(Some(_)) => {}
            _ => return,
        }
    }
    let data = lex.data;
    let mut i = lex.pos + 1;
    while let Some(w) = data.get(i..i + 2) {
        let before = i == 0 || data.get(i - 1).is_some_and(|&c| super::object::is_space(c));
        let after = data.get(i + 2).is_none_or(|&c| super::object::is_space(c));
        if w == b"EI" && before && after {
            lex.pos = i + 2;
            return;
        }
        i += 1;
    }
    lex.pos = data.len();
}
