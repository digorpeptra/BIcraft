//! The HTML viewer's page (crates/view/src/page.html) for tests: its script, and its own drawing code
//! run under node with a minimal DOM (crates/view/tests/page.rs, and
//! crates/engine/tests/report/viewer_templates_tests.rs). The including crate has a `tempdir` module.

pub const PAGE: &str = include_str!("../crates/view/src/page.html");

pub fn script() -> &'static str {
    let start = PAGE.find("<script>").expect("inline script") + "<script>".len();
    let end = PAGE.rfind("</script>").expect("script end");
    &PAGE[start..end]
}

/// A minimal DOM for the page's drawing code, and a driver that draws each case's visual
/// (`buildRendered`) with the reader's scroll position set, then reports the text drawn (in
/// order), the scroll bars (their attributes), and the thumbs and tracks drawn (their rects).
const DRAW_HARNESS: &str = r#"
const fs = require('fs');
let WIDTHS = null;
class Node { constructor() { this.childNodes = []; this.parentNode = null; }
  append(...k) { for (const c of k) { const n = typeof c === 'string' ? new Text(c) : c; n.parentNode = this; this.childNodes.push(n); } }
  get textContent() { return this.childNodes.map(c => c.textContent).join(''); }
  remove() { const p = this.parentNode; if (p) p.childNodes = p.childNodes.filter(c => c !== this); this.parentNode = null; } }
class Text extends Node { constructor(t) { super(); this.t = String(t); } get textContent() { return this.t; } }
class Element extends Node {
  constructor(tag) { super(); this.tagName = tag; this.attrs = {}; this.style = { setProperty(k, v) { this[k] = v; } }; this.dataset = {};
    this.classList = { add: c => { this.attrs.class = ((this.attrs.class || '') + ' ' + c).trim(); }, remove() {}, toggle() {}, contains: () => false }; }
  setAttribute(k, v) { this.attrs[k] = String(v); } getAttribute(k) { return k in this.attrs ? this.attrs[k] : null; } removeAttribute(k) { delete this.attrs[k]; }
  get attributes() { return Object.entries(this.attrs).map(([name, value]) => ({ name, value })); }
  addEventListener() {} replaceChildren(...k) { this.childNodes = []; this.append(...k); }
  all() { const out = []; const walk = n => { for (const c of n.childNodes) if (c instanceof Element) { out.push(c); walk(c); } }; walk(this); return out; }
  querySelectorAll(sel) { const at = /^\.(\w+)\[data-i="(\d+)"\]$/.exec(sel); if (at) return this.all().filter(e => (e.attrs.class || '').split(' ').includes(at[1]) && e.dataset.i === at[2]);
    const m = sel.split(',').map(s => s.trim()); return this.all().filter(e => m.some(s => s === e.tagName || (s.startsWith('.') && (e.attrs.class || '').split(' ').includes(s.slice(1))))); }
  querySelector(sel) { return this.querySelectorAll(sel)[0] || null; }
  // a canvas measures with the widths a case gives (its `widths`: by weight, a character's in em, and what a
  // pair of them adds; `faces`, the same for the font lists that start with a name, `italic` before it when they
  // are), else none does
  getContext() { return WIDTHS && { font: '', measureText(s) { const m = /^(italic )?(?:(\d+) )?([\d.]+)px "?([^",]*)/.exec(this.font), w = Number(m[2] || 400), all = (WIDTHS.faces || {})[(m[1] || '') + m[4]] || WIDTHS, t = all[w >= 700 ? 700 : w >= 600 ? 600 : 400];
    return { width: Array.from(s).reduce((a, c, i, chars) => a + (t[c] === undefined ? 0.56 : t[c]) + (i && t[chars[i - 1] + c] || 0), 0) * Number(m[3]) }; } }; }
  getBoundingClientRect() { return { left: 0, top: 0, width: 0, height: 0 }; } focus() {} contains() { return false; } }
class SVGElement extends Element {
  // a rectangle's own box, and where the groups around it move it
  getBBox() { const n = k => Number(this.attrs[k]) || 0; return { x: n('x'), y: n('y'), width: n('width'), height: n('height') }; }
getScreenCTM() { let e = 0, f = 0; for (let t = this; t && t.attrs && t.tagName !== 'svg'; t = t.parentNode) { const m = /^translate\(([-\d.]+)[ ,]+([-\d.]+)\)$/.exec(t.attrs.transform || ''); if (m) { e += Number(m[1]); f += Number(m[2]); } }
    const at = (e, f) => ({ a: 1, b: 0, c: 0, d: 1, e, f, inverse: () => at(-e, -f), multiply: o => at(e + o.e, f + o.f) }); return at(e, f); } }
const document = { createElement: t => new Element(t), createElementNS: (ns, t) => new SVGElement(t), createTextNode: t => new Text(t),
  addEventListener() {}, getElementById: () => null, querySelector: () => null, querySelectorAll: () => [],
  body: new Element('body'), documentElement: new Element('html'), activeElement: null };
const WINDOW = {}, window = { addEventListener(k, f) { WINDOW[k] = f; }, matchMedia: () => ({ matches: false, addEventListener() {} }), location: { search: '', pathname: '/', href: 'http://localhost/' } };
Object.assign(globalThis, { Node, Text, Element, SVGElement, document, window, location: window.location, matchMedia: window.matchMedia, requestAnimationFrame: () => 0 });
Object.defineProperty(globalThis, 'navigator', { value: { language: 'en-US' }, configurable: true });
eval(fs.readFileSync(process.argv[2], 'utf8'));
const out = [];
// each text of a drawing with its size, colour and weight
const styled = el => {
  const up = (n, k) => { for (let e = n; e; e = e.parentNode) if (e.style && e.style[k] != null && e.style[k] !== '') return e.style[k]; return null; }, all = [];
  const walk = n => { for (const c of n.childNodes) if (!(c instanceof Text)) walk(c); else if (c.t.trim()) all.push({ text: c.t, px: parseFloat(up(n, 'fontSize')), color: String(up(n, 'color')).toLowerCase(), weight: Number(up(n, 'fontWeight') || 400) }); };
  walk(el);
  return all;
};
// a drawing's shapes and texts as they are seen, from the visual's corner: each shape's path, circle or
// box, where the elements around it move it, its fill and stroke as [colour, opacity]; each text's anchor
// (its left, middle or right end and the middle of its line), size, colour and weight
const marksOf = root => {
  const shapes = [], texts = [], odd = [], own = (e, k) => e.style && e.style[k] != null && e.style[k] !== '' ? e.style[k] : null;
  const up = (n, k) => { for (let e = n; e; e = e.parentNode) { const x = own(e, k); if (x != null) return x; } return null; };
  const at = (e, k, d) => { for (let n = e; n; n = n.parentNode) { if (n.attrs && k in n.attrs) return n.attrs[k]; if (n.tagName === 'svg') break; } return d; };
  const seen = e => { let a = 1; for (let n = e; n && n.attrs; n = n.parentNode) if ('opacity' in n.attrs) a *= Number(n.attrs.opacity); return a; };
  const walk = (el, x, y) => {
    for (const c of el.childNodes) {
      if (!(c instanceof Element)) continue;
      if (c instanceof SVGElement) {
        const t = c.attrs.transform, m = /^translate\(([-\d.]+)(?:[ ,]+([-\d.]+))?\)$/.exec(t || ''), n = k => Number(c.attrs[k]) || 0;
        if (t && !m) { odd.push(t); continue; }
        const cx = x + (m ? Number(m[1]) : 0), cy = y + (m ? Number(m[2] || 0) : 0);
        const o = { path: ({ rect: () => { const [a, b, w, h] = ['x', 'y', 'width', 'height'].map(n), r = Math.min(n('rx'), w / 2, h / 2), turn = (x, y) => r ? ' A' + r + ' ' + r + ' 0 0 1 ' + x + ' ' + y : '';
          return 'M' + (a + r) + ' ' + b + ' L' + (a + w - r) + ' ' + b + turn(a + w, b + r) + ' L' + (a + w) + ' ' + (b + h - r) + turn(a + w - r, b + h) + ' L' + (a + r) + ' ' + (b + h) + turn(a, b + h - r) + ' L' + a + ' ' + (b + r) + turn(a + r, b) + ' Z'; },
           line: () => 'M' + n('x1') + ' ' + n('y1') + ' L' + n('x2') + ' ' + n('y2'),
          path: () => c.attrs.d, polyline: () => 'M' + c.attrs.points.split(' ').map(p => p.replace(',', ' ')).join(' L'), polygon: () => 'M' + c.attrs.points.split(' ').map(p => p.replace(',', ' ')).join(' L') + ' Z' }[c.tagName] || (() => null))(),
          circle: c.tagName === 'circle' ? [n('cx'), n('cy'), n('r')] : null, x: cx, y: cy };
        const a = seen(c), fill = c.tagName === 'line' ? 'none' : at(c, 'fill', '#000000'), stroke = at(c, 'stroke', 'none');
        if (o.path || o.circle) {
          if (fill !== 'none' && fill !== 'transparent') shapes.push({ ...o, fill: [fill, a * Number(at(c, 'fill-opacity', 1))] });
          if (stroke !== 'none') shapes.push({ ...o, stroke: [stroke, a * Number(at(c, 'stroke-opacity', 1))], width: Number(at(c, 'stroke-width', 1)), dash: at(c, 'stroke-dasharray', null) });
        }
        walk(c, cx, cy);
        continue;
      }
      const cls = (c.attrs.class || '').split(' '), dx = parseFloat(own(c, 'left')) || 0, dy = parseFloat(own(c, 'top')) || 0;
      if (c.tagName === 'span' && c.childNodes.every(k => k instanceof Text)) {
        const px = parseFloat(up(c, 'fontSize')), move = own(c, 'transform') || '', turn = /rotate\(([-\d.]+)deg\)/.exec(move), din = /pbc-din/.test(up(c, 'fontFamily') || '') ? 0.92 : 1;
        // upright, a text's top is its baseline less 0.914 em here (nothing is laid out): the middle of its line
        texts.push({ text: c.textContent, x: x + dx, y: y + dy + (turn ? 0 : (0.914 - 0.414 * din) * px), px: px * din, turn: turn ? Number(turn[1]) : 0,
          anchor: /-50%/.test(move.replace(/, ?-\d+%/, '')) ? 0.5 : /-100%/.test(move.replace(/, ?-\d+%/, '')) ? 1 : 0, color: String(up(c, 'color')).toLowerCase(), weight: Number(up(c, 'fontWeight') || 400) });
        continue;
      }
      // a rule between two panels
      if (own(c, 'background') && /^#/.test(c.style.background) && own(c, 'width')) shapes.push({ path: 'M0 0 h' + parseFloat(c.style.width) + ' v' + parseFloat(c.style.height) + ' h-' + parseFloat(c.style.width) + ' Z', circle: null, x: x + dx, y: y + dy, fill: [c.style.background, 1] });
      if (!cls.includes('scb') && !cls.includes('slg')) walk(c, x + dx, y + dy);
    }
  };
  walk(root, 0, 0);
  return { shapes, texts, odd };
};
for (const c of JSON.parse(fs.readFileSync(process.argv[3], 'utf8'))) {
  // one visual's shapes and texts, where they are (`{marks: a snapshot of one visual, widths}`)
  if (c.marks) {
    WIDTHS = c.widths;
    P.S.snap = c.marks;
    P.SCROLLED.clear(); P.SM_WIN.clear();
    const v = c.marks.report.pages[0].visuals[0];
    try { out.push(marksOf(P.buildRendered(v, P.renderKind(v), P.renderCtx(), 'p1').el)); } catch (e) { out.push({ error: String(e.stack) }); }
    WIDTHS = null;
    continue;
  }
  // a whole report: the texts of each page's visuals by name, 'picture' for one the server drew
  if (c.snapshot) {
    WIDTHS = c.widths;
    P.S.snap = c.snapshot;
    out.push(c.snapshot.report.pages.map(p => Object.fromEntries(p.visuals.map(v => {
      const kind = P.renderKind(v);
      if (!kind) return [v.name, P.ownDrawn(v) ? 'picture' : null];
      try { return [v.name, styled(P.buildRendered(v, kind, P.renderCtx(), p.name).el)]; } catch (e) { return [v.name, { error: String(e.stack) }]; }
    }))));
    continue;
  }
  if (c.formats) {
    out.push(c.formats.map(f => { P.S.snap = { model: f.model }; return P.fmtCell(f.value, { fmt: P.plainFormat(f.format), kind: f.kind, type: f.type }, P.renderCtx(), f.short === true); }));
    continue;
  }
  // what a chart says of itself, and its values as a table: each cell's tag, scope and text
  if (c.told) {
    P.S.snap = { model: { culture: 'en-US' } };
    const t = P.tellVisual(c.told, P.renderKind(c.told), P.renderCtx(), P.buildRendered(c.told, P.renderKind(c.told), P.renderCtx(), 'p1').el), cell = e => [e.tagName, e.attrs.scope || '', e.textContent];
    out.push({ said: t.said, caption: t.table.querySelector('caption').textContent, cells: t.table.querySelectorAll('th, td').map(cell) });
    continue;
  }
  // what the keys read in a chart, point by point: its words, its place and whether it can be chosen
  if (c.reads) {
    P.S.snap = { revision: 1, model: { culture: 'en-US' }, report: { theme: c.theme || null, pages: [{ name: 'p1', visuals: [c.reads] }] } };
    P.sendTo(() => {});
    out.push(P.chartReads(P.buildRendered(c.reads, P.renderKind(c.reads), P.renderCtx(), 'p1').el).map(p => ({ text: P.readText(p), x: p.x + p.w / 2, y: p.y + p.h / 2, act: p.act ? p.act.ixPoint.point : null })));
    continue;
  }
  // a map's picture: its areas, and its places for the keyboard, one reached and chosen by each key
  if (c.map) {
    P.S.snap = { revision: 1, report: { pages: [{ name: 'p1', visuals: [c.map] }] } };
    const all = P.ownDrawing(c.map, 'p1').all(), items = all.filter(e => (e.attrs.class || '').split(' ').includes('sli')), sent = [], ev = { preventDefault() {}, stopPropagation() {} };
    P.sendTo(a => sent.push(a));
    let reached = -1;
    items.forEach((e, i) => { e.focus = () => { reached = i; }; });
    for (const [i, key, ctrl] of c.keys) items[i].onkeydown({ ...ev, key, ctrlKey: ctrl === true });
    out.push({ sent, reached, group: all.find(e => e.attrs.class === 'slg').attrs,
      items: items.map(e => ({ label: e.attrs['aria-label'], checked: e.attrs['aria-checked'], left: e.style.left, width: e.style.width })),
      areas: all.filter(e => ['path', 'polygon', 'circle'].includes(e.tagName)).map(e => ({ tag: e.tagName, d: e.attrs.d, tip: P.TIP.get(e) })) });
    continue;
  }
  // the scroll bar over a server's image, moved while that image stays: the position after each move
  if (c.drawing) {
    P.S.snap = { revision: 1, report: { pages: [{ name: 'p1', visuals: [] }] } };
    P.SCROLLED.clear();
    const root = P.ownDrawing(c, 'p1'), bar = root.all().find(e => e.attrs.role === 'scrollbar'), at = [], ev = { button: 0, preventDefault() {}, stopPropagation() {} };
    for (const [kind, x] of c.moves) {
      if (kind === 'wheel') root.onwheel.call(root, { ...ev, clientX: 5, clientY: 5, deltaX: 0, deltaY: x, deltaMode: 1 });
      if (kind === 'key') bar.onkeydown({ ...ev, key: x });
      if (kind === 'down') bar.onpointerdown({ ...ev, clientX: x, clientY: x });
      if (kind === 'move') WINDOW.pointermove({ clientX: x, clientY: x });
      if (kind === 'up') WINDOW.pointerup();
      at.push(P.SCROLLED.get('p1/c') || 0);
    }
    const again = P.ownDrawing(c, 'p1').all(), thumb = again.find(e => e.attrs.class === 'sct');
    out.push({ at, now: Number(again.find(e => e.attrs.role === 'scrollbar').attrs['aria-valuenow']), thumb: thumb ? parseFloat(thumb.style.left || thumb.style.top) : null });
    continue;
  }
  // a visual that reads from right to left, cut out of the page the server drew
  if (c.turned) {
    P.S.snap = { revision: 1, report: { pages: [{ name: 'p1', visuals: [c.visual] }] } };
    const el = P.rtlDrawing(c.visual, 'p1', c.turned);
    // the list its slicer opens
    const box = el.querySelector(".sldd"), before = document.body.childNodes.length;
    let list = null, dir = null;
    if (box) {
      P.drawnPopup(c.turned.hits[0].popup)({ clientX: 0, clientY: 0 });
      list = document.body.childNodes.slice(before).flatMap(n => n.all()).filter(e => 'aria-checked' in e.attrs).map(e => [e.textContent, e.attrs['aria-checked']]);
      dir = document.body.childNodes.slice(before).flatMap(n => n.all()).map(e => e.attrs.dir).find(d => d);
    }
    out.push({ list, dir, left: el.style.left, top: el.style.top, width: el.style.width, image: el.querySelector('img').attrs.src,
      circles: el.querySelectorAll('circle').map(e => e.attrs.cx), plots: el.all().flatMap(e => P.PLOT.get(e) || []).map(p => p.area) });
    continue;
  }
  P.S.snap = { revision: 1, model: { culture: c.culture || 'en-US', tables: c.format_string ? [{ name: 'T', measures: [{ name: 'V', format_string: c.format_string }] }] : [] }, report: { theme: c.theme || null, pages: [{ name: 'p1', visuals: [c.visual] }] } };
  P.SCROLLED.clear();
  if (c.scroll) P.SCROLLED.set('p1/' + c.visual.name, c.scroll);
  if (c.legend) P.SCROLLED.set('p1/' + c.visual.name + '\u001flegend', c.legend);
  // a window of small multiples read past the snapshot's (the view's `rows` answer)
  P.SM_WIN.clear();
  if (c.window) P.SM_WIN.set('p1/' + c.visual.name, { data: c.window, asked: c.asked || 0, of: c.visual.data });
  const el = P.buildRendered(c.visual, c.kind, P.renderCtx(), 'p1').el, all = el.all();
  out.push({ texts: all.filter(e => e.tagName === 'span').map(e => e.textContent),
    bars: all.filter(e => e.attrs.role === 'scrollbar').map(e => e.attrs),
    thumbs: all.filter(e => e.tagName === 'rect' && e.attrs.fill === '#c4c4c4').map(e => e.attrs),
    tracks: all.filter(e => e.tagName === 'rect' && e.attrs.fill === '#f4f4f4').map(e => e.attrs),
    rects: all.filter(e => e.tagName === 'rect').map(e => e.attrs),
    lines: all.filter(e => e.tagName === 'line').map(e => e.attrs),
    paths: all.filter(e => e.tagName === 'path').map(e => e.attrs),
    // each text with its size, and where its anchor is
    spans: all.filter(e => e.tagName === 'span').map(e => ({ text: e.textContent, px: parseFloat(e.style.fontSize), x: parseFloat(e.style.left), y: parseFloat(e.style.top) })),
    titles: all.filter(e => e.attrs.class === 'smt').map(e => e.textContent),
    heads: all.filter(e => e.attrs.class === 'rt' || e.attrs.class === 'rst').map(e => e.textContent),
    // the marks that have a tooltip, and its last cells
    tips: all.filter(e => P.TIP.has(e)).map(e => ({ tag: e.tagName, fill: e.attrs.fill, says: P.TIP.get(e).map(r => String(r[1])) })),
    // what the pointer reads anywhere in a plot: its box, its categories and the dots of the lines
    // the small marks the pointer reads from a few pixels away, and where they are
    small: all.filter(e => e.tagName === 'svg').flatMap(e => P.smallMarks(e)).map(q => [q.x, q.y]),
    plots: all.flatMap(e => P.PLOT.get(e) || []).map(p => ({ area: p.area, stops: p.stops.map(t => t.x) })),
    checks: all.filter(e => 'aria-checked' in e.attrs).map(e => [e.attrs['aria-label'], e.attrs['aria-checked']]) });
}
fs.writeFileSync(process.argv[4], JSON.stringify(out));
"#;

/// Draws each case (`{kind, visual, scroll, legend?, theme?, format_string?, culture?, window?,
/// asked?}`) with the page's own code under node; `None` (and a
/// note) when node is not on the PATH.
pub fn draw_with_node(cases: &serde_json::Value) -> Option<Vec<serde_json::Value>> {
    let node = std::process::Command::new("node").arg("--version").output();
    if !node.is_ok_and(|o| o.status.success()) {
        eprintln!("note: node is not on the PATH; the page's charts are not drawn (development check)");
        return None;
    }
    let anchor = "render();\nconnect();";
    assert_eq!(
        script().matches(anchor).count(),
        1,
        "the page no longer starts with {anchor:?}"
    );
    let js = script()
        .replace("const IX_TOKEN =", "let IX_TOKEN =")
        .replace(
        anchor,
        "globalThis.P = { S, buildRendered, renderCtx, SCROLLED, SM_WIN, ownDrawing, rtlDrawing, drawnPopup, TIP, PLOT, renderKind, ownDrawn, fmtCell, smallMarks, tellVisual, chartReads, readText, plainFormat, sendTo: f => { IX_TOKEN = 't'; ixSend = f; } };",
    );
    let dir = crate::tempdir::TempDir::new("view-page");
    let (page, harness, input, output) = (
        dir.join("page.js"),
        dir.join("draw.js"),
        dir.join("cases.json"),
        dir.join("out.json"),
    );
    std::fs::write(&page, js).unwrap();
    std::fs::write(&harness, DRAW_HARNESS).unwrap();
    std::fs::write(&input, cases.to_string()).unwrap();
    let o = std::process::Command::new("node")
        .arg(&harness)
        .arg(&page)
        .arg(&input)
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let out: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&output).unwrap()).unwrap();
    Some(out.as_array().cloned().unwrap_or_default())
}
