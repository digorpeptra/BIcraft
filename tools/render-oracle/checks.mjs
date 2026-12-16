// usage: node checks.mjs PORT OUT.json PAGE [--click X,Y]... [--ctrl] [--viewport W,H] [--stay]
// Opens one page tab in Desktop's report view (started as capture.ps1 starts it), optionally
// resizes the view (--viewport: the WebView's layout size, so the page is fitted at another
// zoom) and clicks points of the page (X,Y in report-page pixels; --ctrl holds Ctrl), then
// writes, per visual container: its box in page pixels, its text nodes (text, box, size,
// colour), its thin boxes that draw a line (dividers, rules: height or width at most 3 px with a
// background or border), its SVG paths (stroke, the stroke-width attribute and computed value,
// the screen pixels per page pixel of the path), its buttons (role=button or <button>: text,
// aria-label, box) and its grid rows ([role=row] cells). --stay skips the tab click (the page is
// already open, after an earlier --click). Reads what the page draws (the DOM), never the page's
// script objects.
import { writeFileSync } from 'node:fs';
const args = process.argv.slice(2);
const [port, out, name] = args;
const clicks = []; let ctrl = false; let viewport = null; let stay = false;
for (let i = 3; i < args.length; i++) {
  if (args[i] === '--click') clicks.push(args[++i].split(',').map(Number));
  else if (args[i] === '--ctrl') ctrl = true;
  else if (args[i] === '--viewport') viewport = args[++i].split(',').map(Number);
  else if (args[i] === '--stay') stay = true;
}
const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
const page = list.find(p => p.type === 'page' && p.url.includes('reportView'));
const ws = new WebSocket(page.webSocketDebuggerUrl);
let id = 0; const pending = new Map();
ws.onmessage = e => { const m = JSON.parse(e.data); if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); } };
await new Promise(r => ws.onopen = r);
const send = (method, params = {}) => new Promise(r => { const i = ++id; pending.set(i, r); ws.send(JSON.stringify({ id: i, method, params })); });
const ev = async expr => (await send('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true })).result?.result?.value;
const sleep = ms => new Promise(r => setTimeout(r, ms));
if (viewport) { await send('Emulation.setDeviceMetricsOverride', { width: viewport[0], height: viewport[1], deviceScaleFactor: 0, mobile: false }); await sleep(12000); }
let tab = true;
if (!stay) {
  tab = await ev(`(() => { const t = [...document.querySelectorAll('[role=tab]')].find(t => t.textContent.trim().replace(/x$/, '') === ${JSON.stringify(name)}); if (!t) return false; t.click(); return true; })()`);
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 1, y: 1 });
  await sleep(9000);
}
// page pixels to the view's pixels
const area = await ev(`(() => { const a = document.querySelector('.displayArea'); const r = a.getBoundingClientRect(); return [r.x, r.y, r.width / a.offsetWidth]; })()`);
for (const [x, y] of clicks) {
  const vx = area[0] + x * area[2], vy = area[1] + y * area[2];
  const modifiers = ctrl ? 2 : 0;
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: vx, y: vy, modifiers });
  await sleep(300);
  await send('Input.dispatchMouseEvent', { type: 'mousePressed', x: vx, y: vy, button: 'left', clickCount: 1, modifiers });
  await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: vx, y: vy, button: 'left', clickCount: 1, modifiers });
  await sleep(4000);
}
if (clicks.length) { await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 1, y: 1 }); await sleep(4000); }
const visuals = await ev(`(() => { const area = document.querySelector('.displayArea'); const ar = area.getBoundingClientRect();
  const scale = area.offsetWidth > 0 ? ar.width / area.offsetWidth : 1;
  const conts = [...area.querySelectorAll('.visualContainer, visual-container')].filter(c => !c.parentElement.closest('.visualContainer, visual-container'));
  const r2 = v => Math.round(v * 100) / 100;
  return conts.map(c => { const cb = c.getBoundingClientRect();
    const rel = b => [(b.x - cb.x) / scale, (b.y - cb.y) / scale, b.width / scale, b.height / scale].map(r2);
    const texts = []; const w = document.createTreeWalker(c, NodeFilter.SHOW_TEXT); let n;
    while ((n = w.nextNode())) { const t = n.textContent.trim(); const e = n.parentElement; if (!t || !e) continue;
      const rg = document.createRange(); rg.selectNodeContents(n); const b = rg.getBoundingClientRect(); if (b.width === 0) continue;
      const cs = getComputedStyle(e); let vis = true;
      for (let a = e; a && a !== c; a = a.parentElement) { const s = getComputedStyle(a); const r = a.getBoundingClientRect();
        if (s.opacity === '0' || s.visibility === 'hidden' || s.display === 'none' || s.clipPath === 'inset(50%)' || (s.overflow !== 'visible' && (r.width <= 1 || r.height <= 1))) { vis = false; break; } }
      texts.push({ t: t.slice(0, 80), box: rel(b), fs: cs.fontSize, color: cs.color, cls: String(e.getAttribute('class') || '').slice(0, 60), vis }); }
    const lines = [...c.querySelectorAll('*')].filter(e => { const b = e.getBoundingClientRect(); if (b.width === 0 || b.height === 0) return false;
        if (b.height / scale > 3 && b.width / scale > 3) return false; const s = getComputedStyle(e);
        return (s.backgroundColor !== 'rgba(0, 0, 0, 0)' && s.backgroundColor !== 'transparent') || parseFloat(s.borderTopWidth) > 0 || parseFloat(s.borderBottomWidth) > 0; })
      .map(e => { const s = getComputedStyle(e); return { tag: e.tagName, cls: String(e.getAttribute('class') || '').slice(0, 60), box: rel(e.getBoundingClientRect()), bg: s.backgroundColor, bt: s.borderTopWidth + ' ' + s.borderTopStyle + ' ' + s.borderTopColor, bb: s.borderBottomWidth + ' ' + s.borderBottomStyle + ' ' + s.borderBottomColor }; }).slice(0, 40);
    const paths = [...c.querySelectorAll('svg path')].map(e => { const s = getComputedStyle(e); const m = e.getScreenCTM();
        return { cls: String(e.getAttribute('class') || '').slice(0, 60), stroke: s.stroke, fill: s.fill, sw_attr: e.getAttribute('stroke-width'), sw_style: e.style.strokeWidth || null, sw: s.strokeWidth,
          ctm: m ? r2(Math.hypot(m.a, m.b) * 1000) / 1000 : null, box: rel(e.getBoundingClientRect()), dlen: String(e.getAttribute('d') || '').length }; })
      .filter(p => p.stroke !== 'none' && p.dlen > 0).slice(0, 40);
    const buttons = [...c.querySelectorAll('[role=button], button')].filter(b => b.getBoundingClientRect().width > 0)
      .map(b => ({ text: (b.innerText || '').trim().slice(0, 60), label: b.getAttribute('aria-label') || '', box: rel(b.getBoundingClientRect()), cls: String(b.getAttribute('class') || '').slice(0, 60) })).slice(0, 20);
    const rows = [...c.querySelectorAll('[role=row]')].map(r => [...r.querySelectorAll('[role=gridcell],[role=columnheader],[role=rowheader],[role=cell]')]
      .filter(x => !x.parentElement.closest('[role=gridcell],[role=columnheader],[role=rowheader],[role=cell]'))
      .map(x => (x.innerText || x.textContent || '').trim()));
    return { box: [(cb.x - ar.x) / scale, (cb.y - ar.y) / scale, cb.width / scale, cb.height / scale].map(r2),
      label: c.getAttribute('aria-label') || '', texts, lines, paths, buttons, rows }; }); })()`);
const view = await ev(`(() => { const a = document.querySelector('.displayArea'); const r = a.getBoundingClientRect(); return { inner: [innerWidth, innerHeight], dpr: devicePixelRatio, area: [a.offsetWidth, a.offsetHeight], page_scale: r.width / a.offsetWidth }; })()`);
if (viewport) await send('Emulation.clearDeviceMetricsOverride');
writeFileSync(out, JSON.stringify({ page: name, tab, clicks, view, visuals }, null, 1));
console.log(name, tab, (visuals || []).length, 'visuals', JSON.stringify(view));
ws.close();
