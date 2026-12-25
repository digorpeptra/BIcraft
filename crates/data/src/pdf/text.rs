//! A page's text with its positions (ISO 32000-1 §8.4, §9.3, §9.4): content streams run for
//! their graphics state, text state and text-showing operators, form XObjects followed, each
//! shown glyph placed in user space with the direction it runs in; the straight horizontal and vertical lines that painted
//! paths draw (§8.5) are kept for ruled tables. Images are only noted, so a page with nothing
//! but images can say it has no text.
//!
//! Role: parse pdf text

use std::collections::HashMap;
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
}

impl<'d, 'a> Run<'d, 'a> {
    pub(crate) fn new(doc: &'d mut Doc<'a>) -> Self {
        Run {
            doc,
            out: PageText::default(),
            fonts: HashMap::new(),
        }
    }

    pub(crate) fn finish(self) -> PageText {
        self.out
    }

    fn problem(&mut self, why: String) {
        if self.out.problem.is_none() {
            self.out.problem = Some(why);
        }
    }

    /// Runs a content stream with its resources under the matrix `ctm`.
    pub(crate) fn content(&mut self, data: &[u8], resources: &Dict, ctm: Matrix, forms: usize) -> R<()> {
        let mut st = State {
            ctm,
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
            match op {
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
                        self.show(&st, &mut tm, &s)?;
                    }
                }
                b"TJ" => {
                    if let Some(Obj::Array(items)) = ops.first() {
                        let items = items.clone();
                        for item in &items {
                            match item {
                                Obj::Str(s) => self.show(&st, &mut tm, s)?,
                                other => {
                                    let n = other.number().unwrap_or(0.0);
                                    tm = mul(&translate(-n / 1000.0 * st.size * st.scale, 0.0), &tm);
                                }
                            }
                        }
                    }
                }
                b"Do" => {
                    if let Some(n) = ops.first().and_then(Obj::name) {
                        let n = n.to_vec();
                        self.xobject(resources, &n, &st, forms)?;
                    }
                }
                b"BI" => {
                    self.out.images = true;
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

    fn show(&mut self, st: &State, tm: &mut Matrix, s: &[u8]) -> R<()> {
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
            match font.text(code) {
                Ok(text) => {
                    if self.out.glyphs.len() >= self.doc.caps.max_glyphs {
                        return Err(PdfError::Limit(format!(
                            "a PDF page shows more than {} characters",
                            self.doc.caps.max_glyphs
                        )));
                    }
                    let advance = w * unit;
                    if [x, y, dir.0, dir.1, advance, size].iter().all(|v| v.is_finite()) {
                        self.out.glyphs.push(Shown {
                            x,
                            y,
                            dir,
                            advance,
                            size: size.abs(),
                            text,
                        });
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
        match get(d, b"Subtype").and_then(Obj::name) {
            Some(b"Image") => self.out.images = true,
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
                self.content(&data, &res, mul(&matrix, &st.ctm), forms + 1)?;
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
