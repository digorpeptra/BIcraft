//! Report images: PNG, JPEG (turned as its camera was held), GIF (first frame), WebP, BMP and SVG, decoded in pure Rust with size caps.
//! A decoding failure (or a panic inside a decoder) just leaves the image out.

use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};

use resvg::usvg::roxmltree;
use tiny_skia::{ColorU8, Pixmap};

/// Largest decoded image (pixels).
pub const MAX_IMAGE_PIXELS: u64 = 16_000_000;
/// Largest side of a decoded image.
const MAX_SIDE: u32 = 16_384;

/// A decoded image.
pub enum Image {
    Raster(Pixmap),
    Svg(Box<resvg::usvg::Tree>),
}

impl Image {
    /// Natural size in CSS pixels.
    pub fn size(&self) -> (f32, f32) {
        match self {
            Image::Raster(p) => (p.width() as f32, p.height() as f32),
            Image::Svg(t) => (t.size().width(), t.size().height()),
        }
    }

    /// A pixmap of `w`×`h` device pixels (SVG rendered at that size; rasters as they are).
    pub fn pixmap(&self, w: u32, h: u32) -> Option<Pixmap> {
        match self {
            Image::Raster(p) => Some(p.clone()),
            Image::Svg(t) => {
                let (w, h) = (w.clamp(1, MAX_SIDE), h.clamp(1, MAX_SIDE));
                if u64::from(w) * u64::from(h) > MAX_IMAGE_PIXELS {
                    return None;
                }
                let mut pm = Pixmap::new(w, h)?;
                let s = t.size();
                let tf = tiny_skia::Transform::from_scale(
                    w as f32 / s.width().max(1e-3),
                    h as f32 / s.height().max(1e-3),
                );
                if !drawable(t, tf, w, h) {
                    return None;
                }
                catch_unwind(AssertUnwindSafe(|| {
                    resvg::render(t, tf, &mut pm.as_mut());
                    pm
                }))
                .ok()
            }
        }
    }
}

/// Decodes `bytes` by sniffing their type.
pub fn decode(bytes: &[u8]) -> Option<Image> {
    catch_unwind(AssertUnwindSafe(|| decode_inner(bytes)))
        .ok()
        .flatten()
}

/// Longest `data:` URL a cell's image is read from.
const MAX_DATA_URL: usize = 4_000_000;

/// The image of a `data:` URL as Power BI Desktop 2.160.1151.0 draws one in a table cell
/// (docs/formats/value-styles.md, "What Desktop draws"): a utf8 SVG (percent-encoded, cut at a
/// `#` as a browser cuts a URL's fragment) or a base64 PNG. Anything else, a base64 SVG among
/// them, gives none.
pub fn from_data_url(url: &str) -> Option<Image> {
    if url.len() > MAX_DATA_URL {
        return None;
    }
    let (head, data) = url.split_once(',')?;
    let svg = head.eq_ignore_ascii_case("data:image/svg+xml;utf8");
    let bytes = if svg {
        percent_decode(data.split('#').next().unwrap_or(""))
    } else if head.eq_ignore_ascii_case("data:image/png;base64") {
        base64(data)?
    } else {
        return None;
    };
    match decode(&bytes)? {
        img @ Image::Svg(_) if svg => Some(img),
        img @ Image::Raster(_) if !svg => Some(img),
        _ => None,
    }
}

/// The picture of an accepted `data:` URL (`chart_pack::org::is_picture`): what its bytes are, as
/// a browser reads them whatever type the URL names, but never an SVG.
pub(crate) fn picture(url: &str) -> Option<Pixmap> {
    let (_, data) = url.split_once(',')?;
    match decode(&base64(data)?)? {
        Image::Raster(p) => Some(p),
        Image::Svg(_) => None,
    }
}

/// `img` cut to its middle square and clipped to the circle in it, `side` × `side` pixels.
pub(crate) fn round(img: &Pixmap, side: u32) -> Option<Pixmap> {
    let side = side.clamp(1, 512);
    let square = img.width().min(img.height());
    let (left, top) = ((img.width() - square) / 2, (img.height() - square) / 2);
    // a larger picture is averaged down first: each pixel the mean of those it covers
    let small;
    let (src, left, top, square) = if square > side {
        small = averaged(img, left, top, square, side)?;
        (&small, 0, 0, side)
    } else {
        (img, left, top, square)
    };
    let scale = side as f32 / square.max(1) as f32;
    let place = tiny_skia::Transform::from_scale(scale, scale).pre_translate(-(left as f32), -(top as f32));
    let paint = tiny_skia::Paint {
        shader: tiny_skia::Pattern::new(
            src.as_ref(),
            tiny_skia::SpreadMode::Pad,
            tiny_skia::FilterQuality::Bilinear,
            1.0,
            place,
        ),
        anti_alias: true,
        ..Default::default()
    };
    let r = side as f32 / 2.0;
    let circle = tiny_skia::PathBuilder::from_circle(r, r, r)?;
    let mut out = Pixmap::new(side, side)?;
    out.fill_path(
        &circle,
        &paint,
        tiny_skia::FillRule::Winding,
        tiny_skia::Transform::identity(),
        None,
    );
    Some(out)
}

/// The square of `img` at (`left`, `top`), `square` pixels wide, as `side` × `side` pixels.
fn averaged(img: &Pixmap, left: u32, top: u32, square: u32, side: u32) -> Option<Pixmap> {
    let mut out = Pixmap::new(side, side)?;
    let px = img.pixels();
    let edge = |i: u32| (u64::from(i) * u64::from(square) / u64::from(side.max(1))) as u32;
    for (i, dst) in out.pixels_mut().iter_mut().enumerate() {
        let (x, y) = (i as u32 % side, i as u32 / side);
        let (xa, xb) = (left + edge(x), left + edge(x + 1));
        let (mut sum, mut n) = ([0u64; 4], 0u64);
        for row in top + edge(y)..top + edge(y + 1) {
            let at = |c: u32| row as usize * img.width() as usize + c as usize;
            for p in px.get(at(xa)..at(xb)).unwrap_or(&[]) {
                for (s, v) in sum.iter_mut().zip([p.red(), p.green(), p.blue(), p.alpha()]) {
                    *s += u64::from(v);
                }
                n += 1;
            }
        }
        // the mean of premultiplied pixels is one: no channel over the alpha
        let [r, g, b, a] = sum.map(|s| (s / n.max(1)) as u8);
        if let Some(p) = tiny_skia::PremultipliedColorU8::from_rgba(r, g, b, a) {
            *dst = p;
        }
    }
    Some(out)
}

fn percent_decode(text: &str) -> Vec<u8> {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0usize;
    while let Some(&c) = b.get(i) {
        let hex = |x: &u8| (*x as char).to_digit(16);
        if c == b'%'
            && let (Some(h), Some(l)) = (b.get(i + 1).and_then(hex), b.get(i + 2).and_then(hex))
        {
            out.push((h << 4 | l) as u8);
            i += 3;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            _ => return None,
        };
        acc = (acc << 6 | u32::from(v)) & 0xFF_FFFF;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

fn decode_inner(b: &[u8]) -> Option<Image> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        let w = u32::from_be_bytes(b.get(16..20)?.try_into().ok()?);
        let h = u32::from_be_bytes(b.get(20..24)?.try_into().ok()?);
        check(w, h)?;
        return Pixmap::decode_png(b).ok().map(Image::Raster);
    }
    if b.starts_with(&[0xff, 0xd8, 0xff]) {
        let held = crate::photo::orientation(b);
        return jpeg(b)
            .and_then(|p| crate::photo::upright(p, held))
            .map(Image::Raster);
    }
    if b.starts_with(b"GIF8") {
        return gif_first(b).map(Image::Raster);
    }
    if b.len() > 12 && b.get(0..4) == Some(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        return webp(b).map(Image::Raster);
    }
    if let Some((w, h)) = crate::bmp::size(b) {
        check(w, h)?;
        return crate::bmp::decode(b).map(Image::Raster);
    }
    let head = String::from_utf8_lossy(b.get(..b.len().min(4096))?).to_lowercase();
    if head.contains("<svg") {
        let text = std::str::from_utf8(b).ok()?;
        if !tags_fit(b) || !styles_fit(b) {
            return None;
        }
        let xml = roxmltree::ParsingOptions {
            allow_dtd: true,
            nodes_limit: MAX_SVG_NODES as u32,
            ..Default::default()
        };
        let doc = roxmltree::Document::parse_with_options(text, xml).ok()?;
        if !arcs_fit(&doc) || !references_fit(&doc) {
            return None;
        }
        let tree = resvg::usvg::Tree::from_xmltree(&doc, &svg_options()).ok()?;
        return Some(Image::Svg(Box::new(tree)));
    }
    None
}

/// SVG parsing options that read nothing outside the bytes: an `<image>` element's reference
/// (a file path, a `data:` URL, a web link) resolves to nothing, so a hostile SVG cannot make the
/// renderer read a local file (`file:///…`, `C:…`, `/etc/…`) and draw it into a page that a
/// server then sends back. No fonts are loaded either (the `text` feature is off: SVG text is
/// not drawn).
fn svg_options() -> resvg::usvg::Options<'static> {
    resvg::usvg::Options {
        resources_dir: None,
        image_href_resolver: resvg::usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    }
}

/// Most attributes of a tag, and most namespaces of an SVG: the XML parser compares each with the
/// others.
const MAX_ATTRIBUTES: usize = 5_000;

/// Whether no tag has more than [`MAX_ATTRIBUTES`] attributes, counted from above by the `=`
/// between two `<`, nor the text as many namespaces.
fn tags_fit(b: &[u8]) -> bool {
    b.split(|c| *c == b'<')
        .all(|tag| tag.iter().filter(|c| **c == b'=').count() <= MAX_ATTRIBUTES)
        && b.windows(6).filter(|w| w == b"xmlns:").count() <= MAX_ATTRIBUTES
}

/// Whether the arcs of an SVG have radii and ends the parser can cut into curves in time: it makes
/// more of them the larger the arc, and one coordinate of 1e30 is minutes.
fn arcs_fit(doc: &roxmltree::Document<'_>) -> bool {
    doc.descendants().flat_map(|n| n.attributes()).all(|a| {
        let arc = match a.name() {
            "d" => a.value().contains(['a', 'A']),
            "r" | "rx" | "ry" => true,
            _ => false,
        };
        !arc || numbers_fit(a.value())
    })
}

/// Whether no number of `text` has more than nine digits before its point or a power of ten over 6.
fn numbers_fit(text: &str) -> bool {
    /// The part of a number the next character is in.
    #[derive(Clone, Copy)]
    enum Part {
        Whole(usize),
        Fraction,
        /// Just after the `e`.
        E,
        Power(usize),
    }
    let mut part = Part::Whole(0);
    for c in text.bytes() {
        part = match (c, part) {
            (b'0'..=b'9', Part::Whole(n)) => Part::Whole(n + 1),
            (b'0'..=b'9', Part::Fraction) => Part::Fraction,
            (b'0'..=b'9', Part::E) => Part::Power(usize::from(c - b'0')),
            (b'0'..=b'9', Part::Power(p)) => {
                Part::Power(p.saturating_mul(10).saturating_add(usize::from(c - b'0')))
            }
            (b'.', _) => Part::Fraction,
            (b'e' | b'E', _) => Part::E,
            (b'+', Part::E) => Part::Power(0),
            // a power below zero only makes the number smaller
            (b'-', Part::E) => Part::Fraction,
            _ => Part::Whole(0),
        };
        if matches!(part, Part::Whole(10..) | Part::Power(7..)) {
            return false;
        }
    }
    true
}

/// The elements a reference copies, or draws again, where it is used. Gradients are not: a
/// reference to one costs the same whatever it holds.
const COPIED: &[&str] = &[
    "clipPath", "filter", "g", "marker", "mask", "pattern", "svg", "switch", "symbol", "use",
];

/// The ids `text` refers to by `url(#id)`.
fn url_ids(text: &str) -> impl Iterator<Item = &str> {
    text.split("url(").skip(1).filter_map(|rest| {
        let id = rest.trim_start_matches([' ', '"', '\'']).strip_prefix('#')?;
        Some(id.split([')', '"', '\'', ' ']).next().unwrap_or(id))
    })
}

/// Whether the elements inside one with this property take it from it.
fn inherited(property: &str) -> bool {
    matches!(property, "fill" | "stroke") || property.starts_with("marker")
}

/// The properties of a `style` attribute, or of the body of a style sheet's rule, that refer to
/// something: their name and the id.
fn style_refs(body: &str) -> impl Iterator<Item = (&str, &str)> {
    body.split(';')
        .filter_map(|p| p.split_once(':'))
        .flat_map(|(name, value)| {
            let name = name.trim();
            url_ids(value).map(move |id| (name, id))
        })
}

/// A rule of a style sheet that refers to something.
struct Rule<'a> {
    selector: &'a str,
    refs: Vec<(&'a str, &'a str)>,
}

impl Rule<'_> {
    /// Whether the rule may be the element's: its class, its id or its name is in the selector.
    fn may_match(&self, n: roxmltree::Node<'_, '_>) -> bool {
        let s = self.selector;
        // whether `name` is a whole name of the selector, after `mark` if there is one
        let named = |mark: Option<char>, name: &str| {
            let of_name = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_');
            s.match_indices(name).any(|(at, _)| {
                let before = s.get(..at).and_then(|b| b.chars().next_back());
                let after = s.get(at + name.len()..).and_then(|b| b.chars().next());
                let start = match mark {
                    Some(m) => before == Some(m),
                    None => !before.is_some_and(|c| of_name(c) || matches!(c, '.' | '#')),
                };
                !name.is_empty() && start && !after.is_some_and(of_name)
            })
        };
        // an escaped name, an attribute or any element: taken as a match
        s.contains(['*', '[', ':', '\\'])
            || named(None, n.tag_name().name())
            || n.attribute("id").is_some_and(|id| named(Some('#'), id))
            || n.attribute("class")
                .is_some_and(|c| c.split_whitespace().any(|c| named(Some('.'), c)))
    }
}

/// What an element refers to: the property and the id.
fn own_refs<'a>(n: roxmltree::Node<'a, '_>, rules: &[Rule<'a>]) -> Vec<(&'a str, &'a str)> {
    let mut out = Vec::new();
    for a in n.attributes() {
        match a.name() {
            "style" => out.extend(style_refs(a.value())),
            "href" if n.tag_name().name() != "a" => {
                out.extend(a.value().trim().strip_prefix('#').map(|id| ("href", id)));
            }
            name => out.extend(url_ids(a.value()).map(|id| (name, id))),
        }
    }
    for r in rules.iter().filter(|r| r.may_match(n)) {
        out.extend(&r.refs);
    }
    out
}

/// Most elements of an SVG one within another, references followed. The SVG parser and the renderer call themselves for each, with
/// some kilobytes of the stack every time, and stop at 1024: 200 ended a thread of 512 KB, 1000 one of 4 MB. Drawing programs
/// nest a few dozen.
const MAX_SVG_NESTED: usize = 64;

/// Whether an SVG has at most [`MAX_SVG_NODES`] elements, [`MAX_SVG_NESTED`] of them one within another, once each reference (`use`, a pattern, a
/// marker, a clip, a mask, a filter) is replaced by what it refers to, as the SVG parser does: a
/// dozen patterns that each use the one before ten times make billions of them. A fill, a stroke
/// and the markers count for each element inside the one that has them. References that go round
/// in a circle are refused: the parser would follow some of them until its stack ends.
fn references_fit<'a>(doc: &'a roxmltree::Document<'a>) -> bool {
    use roxmltree::{Node, NodeId};
    use std::collections::HashMap;
    let elements = || doc.descendants().filter(Node::is_element);
    let mut ids: HashMap<&str, Node<'_, '_>> = HashMap::new();
    let mut rules: Vec<Rule<'_>> = Vec::new();
    for n in elements() {
        if COPIED.contains(&n.tag_name().name())
            && let Some(id) = n.attribute("id")
        {
            ids.entry(id).or_insert(n);
        }
        if n.tag_name().name() == "style" {
            for text in n.children().filter_map(|t| t.text()) {
                rules.extend(text.split('}').filter_map(|r| {
                    let (selector, body) = r.rsplit_once('{')?;
                    let refs: Vec<_> = style_refs(body).collect();
                    (!refs.is_empty()).then_some(Rule { selector, refs })
                }));
            }
        }
    }
    // how many elements each is within
    let mut levels: HashMap<NodeId, usize> = HashMap::new();
    for n in elements() {
        let around = n.parent().and_then(|p| levels.get(&p.id()));
        let level = around.map_or(0, |l| l.saturating_add(1));
        if level >= MAX_SVG_NESTED {
            return false;
        }
        levels.insert(n.id(), level);
    }
    let level = |n: Node<'_, '_>| levels.get(&n.id()).copied().unwrap_or(0);
    let mut read = 0usize;
    // the references of each element that has some, and those that the elements inside it take
    let mut refs: HashMap<NodeId, Vec<(&str, &str)>> = HashMap::new();
    let mut passed_on = false;
    for n in elements() {
        read += 1 + rules.len();
        if read > 8 * MAX_SVG_NODES {
            return false;
        }
        let mut own = own_refs(n, &rules);
        own.retain(|(_, id)| ids.contains_key(id));
        if !own.is_empty() {
            passed_on |= own.iter().any(|(p, _)| inherited(p));
            refs.insert(n.id(), own);
        }
    }
    // depth first over the ids, each with its elements and how many are one within another: `None` while the ids an id refers to
    // are being counted
    let mut counted: HashMap<&str, Option<(usize, usize)>> = HashMap::new();
    let mut open: Vec<(Option<&str>, Node<'_, '_>)> = vec![(None, doc.root_element())];
    while let Some((id, node)) = open.last().copied() {
        if let Some(id) = id {
            if matches!(counted.get(id), Some(Some(_))) {
                open.pop();
                continue;
            }
            counted.insert(id, None);
        }
        let (mut total, mut nested) = (0usize, 0usize);
        let mut missing = Vec::new();
        for n in node.descendants().filter(Node::is_element) {
            read += 1;
            // what a marker is drawn on: each point of the shape
            let points = ["d", "points"]
                .iter()
                .filter_map(|a| n.attribute(*a))
                .map(str::len)
                .fold(1, usize::saturating_add);
            // the copies made for this element's own references, and for those it hands on
            let (mut copies, mut handed) = (0usize, 0usize);
            let own = refs.get(&n.id()).into_iter().flatten();
            let around = n
                .ancestors()
                .skip(1)
                .take_while(|_| passed_on)
                .inspect(|_| read += 1)
                .filter_map(|a| refs.get(&a.id()))
                .flatten()
                .filter(|(p, _)| inherited(p));
            let mut within = 1usize;
            for &(property, to) in own.chain(around) {
                if let Some(Some((_, deep))) = counted.get(to) {
                    within = within.max(deep.saturating_add(1));
                }
                match counted.get(to) {
                    Some(Some((c, _))) if inherited(property) => {
                        let times = if property.starts_with("marker") { points } else { 1 };
                        handed = handed.saturating_add(c.saturating_mul(times));
                    }
                    Some(Some((c, _))) => copies = copies.saturating_add(*c),
                    Some(None) => return false,
                    None => missing.extend(ids.get(to).map(|target| (Some(to), *target))),
                }
            }
            // each element a `use` copies takes the fill of the `use`
            let each = handed.saturating_add(1);
            total = total.saturating_add(copies.saturating_add(1).saturating_mul(each));
            nested = nested.max(level(n).saturating_sub(level(node)).saturating_add(within));
            if total > MAX_SVG_NODES || nested > MAX_SVG_NESTED || read > 8 * MAX_SVG_NODES {
                return false;
            }
        }
        if missing.is_empty() {
            open.pop();
            if let Some(id) = id {
                counted.insert(id, Some((total, nested)));
            }
        }
        open.extend(missing);
    }
    true
}

/// Most pairs of a style sheet's selector and an element: the SVG parser tries each selector on
/// each element.
const MAX_STYLE_PAIRS: usize = 4_000_000;

/// Whether the style sheets of an SVG are small enough for its elements ([`MAX_STYLE_PAIRS`]).
/// Selectors are counted from above, by the braces and commas after the first `<style`.
fn styles_fit(b: &[u8]) -> bool {
    let Some(at) = b.windows(6).position(|w| w == b"<style") else {
        return true;
    };
    let count = |b: &[u8], of: &[u8]| b.iter().filter(|c| of.contains(c)).count();
    let selectors = count(b.get(at..).unwrap_or(&[]), b"{,");
    selectors.saturating_mul(count(b, b"<")) <= MAX_STYLE_PAIRS
}

/// Most pixels the layers, the filters, the pattern tiles and the shapes of an SVG may fill, all
/// together.
const MAX_SVG_WORK: f64 = (1u64 << 30) as f64;
/// Most pixels of the layers and tiles held at the same time.
const MAX_SVG_HELD: f64 = 8.0 * MAX_IMAGE_PIXELS as f64;
/// Most nodes drawn, a shared pattern counted each time it is used.
const MAX_SVG_NODES: usize = 1_000_000;

/// A group still to count: how it is drawn, on a canvas of which size, over how many pixels of
/// layers.
struct Pending<'a> {
    group: &'a resvg::usvg::Group,
    tf: tiny_skia::Transform,
    canvas: (f64, f64),
    held: f64,
}

/// Whether drawing `tree` with `tf` on `w` × `h` pixels stays within the limits above. The
/// renderer allocates a layer for each group with an opacity, a clip, a mask or a filter and a
/// bitmap for each pattern tile, of the size the file says: a few hundred bytes of SVG could ask
/// for more memory than there is, which ends the process, or for hours of filters.
fn drawable(tree: &resvg::usvg::Tree, tf: tiny_skia::Transform, w: u32, h: u32) -> bool {
    use resvg::usvg::{Node, Paint};
    let (mut work, mut most_held, mut nodes) = (0f64, 0f64, 0usize);
    let mut stack = vec![Pending {
        group: tree.root(),
        tf,
        canvas: (f64::from(w), f64::from(h)),
        held: 0.0,
    }];
    // the pixels of a rectangle, no more than `times` the canvas each way
    let area = |r: tiny_skia::Rect, tf: tiny_skia::Transform, canvas: (f64, f64), times: f64| {
        let (sx, sy) = r.transform(tf).map_or((f64::INFINITY, f64::INFINITY), |r| {
            (f64::from(r.width()), f64::from(r.height()))
        });
        sx.min(canvas.0 * times).max(1.0) * sy.min(canvas.1 * times).max(1.0)
    };
    while let Some(p) = stack.pop() {
        let tf = p.tf.pre_concat(p.group.transform());
        let mut held = p.held;
        if p.group.should_isolate() {
            // the renderer keeps a layer within five times its canvas
            let layer = area(p.group.layer_bounding_box().to_rect(), tf, p.canvas, 5.0);
            held += layer;
            work += layer;
            for primitive in p.group.filters().iter().flat_map(|f| f.primitives()) {
                work += layer * filter_weight(primitive.kind(), tf, p.canvas);
            }
            let clip = p.group.clip_path().map(|c| (c.root(), c.transform()));
            let mask = p
                .group
                .mask()
                .map(|m| (m.root(), tiny_skia::Transform::identity()));
            for (group, own) in clip.into_iter().chain(mask) {
                held += layer;
                work += layer;
                stack.push(Pending {
                    group,
                    tf: tf.pre_concat(own),
                    canvas: p.canvas,
                    held,
                });
            }
        }
        most_held = most_held.max(held);
        for node in p.group.children() {
            nodes += 1;
            match node {
                Node::Group(group) => stack.push(Pending {
                    group,
                    tf,
                    canvas: p.canvas,
                    held,
                }),
                Node::Path(path) => {
                    work += area(path.stroke_bounding_box(), tf, p.canvas, 1.0);
                    let fill = path.fill().map(|f| f.paint());
                    for paint in fill.into_iter().chain(path.stroke().map(|s| s.paint())) {
                        let Paint::Pattern(pattern) = paint else { continue };
                        let (sx, sy) = tf.pre_concat(pattern.transform()).get_scale();
                        let tile = (
                            f64::from(pattern.rect().width() * sx).max(1.0),
                            f64::from(pattern.rect().height() * sy).max(1.0),
                        );
                        let held = held + tile.0 * tile.1;
                        work += tile.0 * tile.1;
                        most_held = most_held.max(held);
                        stack.push(Pending {
                            group: pattern.root(),
                            tf: tiny_skia::Transform::from_scale(sx, sy),
                            canvas: tile,
                            held,
                        });
                    }
                }
                // no image is loaded and no text drawn (`svg_options`)
                Node::Image(_) | Node::Text(_) => {}
            }
        }
        // written so that a value that is no number refuses the drawing
        let fits = work <= MAX_SVG_WORK && most_held <= MAX_SVG_HELD && nodes <= MAX_SVG_NODES;
        if !fits {
            return false;
        }
    }
    true
}

/// How many times a filter primitive goes over its layer, about.
fn filter_weight(kind: &resvg::usvg::filter::Kind, tf: tiny_skia::Transform, canvas: (f64, f64)) -> f64 {
    use resvg::usvg::filter::Kind;
    match kind {
        Kind::Turbulence(t) => 16.0 * (1.0 + f64::from(t.num_octaves())),
        Kind::ConvolveMatrix(m) => f64::from(m.matrix().columns()) * f64::from(m.matrix().rows()),
        // every pixel looks at a window of twice the radius, no larger than the layer
        Kind::Morphology(m) => {
            let (sx, sy) = tf.get_scale();
            let window = |radius: f32, scale: f32, side: f64| {
                (2.0 * f64::from(radius * scale)).min(side * 5.0).max(1.0)
            };
            window(m.radius_x().get(), sx, canvas.0) * window(m.radius_y().get(), sy, canvas.1)
        }
        _ => 4.0,
    }
}

fn check(w: u32, h: u32) -> Option<()> {
    (w > 0 && h > 0 && w <= MAX_SIDE && h <= MAX_SIDE && u64::from(w) * u64::from(h) <= MAX_IMAGE_PIXELS)
        .then_some(())
}

/// Straight RGBA → premultiplied pixmap.
fn from_rgba(w: u32, h: u32, rgba: &[u8]) -> Option<Pixmap> {
    check(w, h)?;
    let mut pm = Pixmap::new(w, h)?;
    let need = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    let src = rgba.get(..need)?;
    for (dst, px) in pm.pixels_mut().iter_mut().zip(src.as_chunks::<4>().0.iter()) {
        let [r, g, b, a] = *px;
        *dst = ColorU8::from_rgba(r, g, b, a).premultiply();
    }
    Some(pm)
}

fn jpeg(b: &[u8]) -> Option<Pixmap> {
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;
    let opts = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGBA)
        .set_max_width(MAX_SIDE as usize)
        .set_max_height(MAX_SIDE as usize);
    let mut d = zune_jpeg::JpegDecoder::new_with_options(Cursor::new(b), opts);
    d.decode_headers().ok()?;
    let info = d.info()?;
    let (w, h) = (u32::from(info.width), u32::from(info.height));
    check(w, h)?;
    let size = d.output_buffer_size()?;
    let mut out = vec![0u8; size];
    d.decode_into(&mut out).ok()?;
    match d.output_colorspace()? {
        ColorSpace::RGBA => from_rgba(w, h, &out),
        ColorSpace::RGB => {
            let rgba: Vec<u8> = out
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|&[r, g, b]| [r, g, b, 255])
                .collect();
            from_rgba(w, h, &rgba)
        }
        ColorSpace::Luma => {
            let rgba: Vec<u8> = out.iter().flat_map(|l| [*l, *l, *l, 255]).collect();
            from_rgba(w, h, &rgba)
        }
        _ => None,
    }
}

fn gif_first(b: &[u8]) -> Option<Pixmap> {
    let mut opts = gif::DecodeOptions::new();
    opts.set_color_output(gif::ColorOutput::RGBA);
    let mut d = opts.read_info(Cursor::new(b)).ok()?;
    let (sw, sh) = (u32::from(d.width()), u32::from(d.height()));
    check(sw, sh)?;
    let frame = d.read_next_frame().ok()??;
    let (fw, fh) = (u32::from(frame.width), u32::from(frame.height));
    let (fl, ft) = (u32::from(frame.left), u32::from(frame.top));
    let mut canvas = vec![0u8; (sw as usize) * (sh as usize) * 4];
    for y in 0..fh {
        for x in 0..fw {
            let (cx, cy) = (x + fl, y + ft);
            if cx >= sw || cy >= sh {
                continue;
            }
            let si = ((y * fw + x) * 4) as usize;
            let di = ((cy * sw + cx) * 4) as usize;
            if let (Some(src), Some(dst)) = (frame.buffer.get(si..si + 4), canvas.get_mut(di..di + 4)) {
                dst.copy_from_slice(src);
            }
        }
    }
    from_rgba(sw, sh, &canvas)
}

fn webp(b: &[u8]) -> Option<Pixmap> {
    let mut d = image_webp::WebPDecoder::new(Cursor::new(b)).ok()?;
    let (w, h) = d.dimensions();
    check(w, h)?;
    let size = d.output_buffer_size()?;
    let mut out = vec![0u8; size];
    d.read_image(&mut out).ok()?;
    if d.has_alpha() {
        from_rgba(w, h, &out)
    } else {
        let rgba: Vec<u8> = out
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|&[r, g, b]| [r, g, b, 255])
            .collect();
        from_rgba(w, h, &rgba)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Elements one within another, by themselves or by what they refer to: drawn as far as they are read, on a small stack, and
    /// left out past that.
    #[test]
    fn elements_deep_in_others_do_not_fill_the_stack() {
        let of = |open: &str, close: &str, n: usize| {
            format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\"><clipPath id=\"c\"><rect width=\"5\" \
                 height=\"5\"/></clipPath><mask id=\"m\"><rect fill=\"white\" width=\"5\" height=\"5\"/></mask>{}<rect \
                 width=\"9\" height=\"9\"/>{}</svg>",
                open.repeat(n),
                close.repeat(n)
            )
        };
        // each group draws the one after, some levels down
        let used = |n: usize| {
            let group = |i: usize| {
                let next = format!("<use href=\"#g{}\"/>", i + 1);
                format!("<g id=\"g{i}\">{}{next}{}</g>", "<g>".repeat(8), "</g>".repeat(8))
            };
            let groups: String = (0..n).map(group).collect();
            format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\"><defs>{groups}<rect id=\"g{n}\" \
                 width=\"9\" height=\"9\"/></defs><use href=\"#g0\"/></svg>"
            )
        };
        let mut pictures = vec![(used(5), true), (used(100), false)];
        for (open, close) in [
            ("<g>", "</g>"),
            ("<g opacity=\"0.9\" transform=\"rotate(1)\">", "</g>"),
            ("<g clip-path=\"url(#c)\">", "</g>"),
            ("<g mask=\"url(#m)\">", "</g>"),
            ("<svg x=\"1\" width=\"9\" height=\"9\">", "</svg>"),
            ("<switch>", "</switch>"),
        ] {
            pictures.push((of(open, close, MAX_SVG_NESTED - 4), true));
            pictures.push((of(open, close, 1000), false));
        }
        let drawn = move || {
            for (svg, fits) in &pictures {
                let img = decode(svg.as_bytes());
                let drawn = img.is_some_and(|i| i.pixmap(9, 9).is_some());
                assert_eq!(drawn, *fits, "{}", svg.get(..300).unwrap_or(svg));
            }
        };
        let thread = std::thread::Builder::new().stack_size(512 << 10);
        thread.spawn(drawn).unwrap().join().unwrap();
    }

    #[test]
    fn png_and_svg_decode_garbage_does_not() {
        let mut pm = Pixmap::new(3, 2).unwrap();
        pm.fill(tiny_skia::Color::from_rgba8(255, 0, 0, 255));
        let png = pm.encode_png().unwrap();
        let img = decode(&png).unwrap();
        assert_eq!(img.size(), (3.0, 2.0));
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="20"><rect width="10" height="20" fill="blue"/></svg>"#;
        let img = decode(svg).unwrap();
        assert_eq!(img.size(), (10.0, 20.0));
        assert!(img.pixmap(5, 10).is_some());
        assert!(decode(b"\x89PNG\r\n\x1a\n garbage").is_none());
        assert!(decode(&[0xff, 0xd8, 0xff, 0, 1, 2]).is_none());
        assert!(decode(b"GIF89a").is_none());
        assert!(decode(b"RIFF\0\0\0\0WEBPxxxx").is_none());
        assert!(decode(b"").is_none());
    }

    /// Small SVGs that ask for a pattern tile larger than memory (which ends the process), for
    /// hours of a filter, or for billions of selector tests are not drawn; the same shapes with
    /// ordinary sizes are.
    #[test]
    fn svgs_that_ask_for_too_much_are_not_drawn() {
        let svg = |inner: &str| {
            format!("<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'>{inner}</svg>").into_bytes()
        };
        let drawn = |inner: &str| decode(&svg(inner)).and_then(|i| i.pixmap(200, 200)).is_some();
        let tile = |side: &str| {
            format!(
                "<pattern id='p' width='{side}' height='{side}' patternUnits='userSpaceOnUse'><rect width='1' height='1'/></pattern><rect fill='url(#p)' width='9' height='9'/>"
            )
        };
        assert!(drawn(&tile("3")));
        assert!(!drawn(&tile("90000")));
        let noise = |octaves: &str| {
            format!(
                "<filter id='f'><feTurbulence baseFrequency='.1' numOctaves='{octaves}'/></filter><rect filter='url(#f)' width='9' height='9'/>"
            )
        };
        assert!(drawn(&noise("2")));
        assert!(!drawn(&noise("100000000")));
        // each level of patterns uses the one below ten times
        let mut nested =
            "<pattern id='p0' width='1' height='1'><rect width='1' height='1'/></pattern>".to_string();
        for i in 1..12 {
            let uses = format!("<rect width='9' height='9' fill='url(#p{})'/>", i - 1).repeat(10);
            nested += &format!("<pattern id='p{i}' width='1' height='1'>{uses}</pattern>");
        }
        assert!(!drawn(&format!(
            "{nested}<rect width='9' height='9' fill='url(#p11)'/>"
        )));
        // a marker on each point of a path, nested
        let mut marked = "<marker id='m0'><rect width='1' height='1'/></marker>".to_string();
        for i in 1..5 {
            let path = format!(
                "<path marker-mid='url(#m{})' d='{}'/>",
                i - 1,
                "M0 0L1 1".repeat(50)
            );
            marked += &format!("<marker id='m{i}'>{path}</marker>");
        }
        assert!(!drawn(&format!(
            "{marked}<path marker-mid='url(#m4)' d='M0 0L1 1L2 2'/>"
        )));
        assert!(drawn(
            "<g id='a'><rect width='9' height='9'/></g><use href='#a' x='1'/><use href='#a' x='2'/>"
        ));
        // a pattern filled by itself, through the element around it or a style sheet
        let round = |around: &str| {
            format!(
                "{around}<pattern id='q' width='3' height='3'><rect class='c' width='1' height='1'/></pattern></g>"
            )
        };
        assert!(!drawn(&round("<g fill='url(#q)'>")));
        assert!(!drawn(&round("<g style='stroke:red;fill:url(#q)'>")));
        assert!(!drawn(&round("<style>.c{fill:url(#q)}</style><g>")));
        assert!(!drawn(&round("<style>g rect{fill:url(#q)}</style><g>")));
        let filled = "<rect class='d' width='9' height='9'/>";
        assert!(drawn(&format!(
            "<style>.d{{fill:url(#q)}}</style><g>{}{filled}",
            round("")
        )));
        // an arc cut into a number of curves that grows with its size
        let arc = |x: &str| format!("<path stroke='red' d='M0 0L1 1A4 5 6 0 1 {x} 8Z'/>");
        assert!(drawn(&arc("7.0000000000001e-30")));
        assert!(!drawn(&arc("31e30")) && !drawn(&arc("31000000000000000000")));
        let attributes: String = (0..100_000).map(|i| format!("a{i}='1' ")).collect();
        assert!(!drawn(&format!("<rect {attributes} width='9' height='9'/>")));
        let styled = |n: usize| {
            format!(
                "<style>{}</style>{}",
                ".a{fill:red}".repeat(n),
                "<rect class='a' width='1' height='1'/>".repeat(n)
            )
        };
        assert!(drawn(&styled(50)));
        assert!(!drawn(&styled(4000)));
    }

    /// An SVG's `<image>` naming a local file (here another SVG, which usvg would load and draw
    /// without the raster feature) or a `data:` URL is not followed: nothing of it is drawn.
    #[test]
    fn svg_references_outside_the_bytes_are_not_read() {
        let dir = crate::tempdir::TempDir::new("svg-href");
        let inner = dir.join("secret.svg");
        std::fs::write(
            &inner,
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="red"/></svg>"#,
        )
        .unwrap();
        let href = inner.to_string_lossy().replace('\\', "/");
        let data = "data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSIxMCIgaGVpZ2h0PSIxMCI+PHJlY3Qgd2lkdGg9IjEwIiBoZWlnaHQ9IjEwIiBmaWxsPSJyZWQiLz48L3N2Zz4=";
        for target in [href.clone(), format!("file:///{href}"), data.to_string()] {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="10" height="10"><image width="10" height="10" xlink:href="{target}"/></svg>"#
            );
            let img = decode(svg.as_bytes()).unwrap();
            let pm = img.pixmap(10, 10).unwrap();
            let red = pm.pixels().iter().filter(|p| p.red() > 0).count();
            assert_eq!(red, 0, "{target}: the referenced image was drawn");
        }
    }

    #[test]
    fn huge_png_header_is_refused() {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend_from_slice(&100_000u32.to_be_bytes());
        b.extend_from_slice(&100_000u32.to_be_bytes());
        b.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        assert!(decode(&b).is_none());
    }
}
