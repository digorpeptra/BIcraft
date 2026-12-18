// usage: node geometry.mjs PORT OUT.json PAGE1 PAGE2 ...
// Clicks each page tab in Desktop's report view and writes, per visual container, its box and
// the boxes of the SVG shapes it draws (rect, path, circle, line, polyline: class, fill, stroke,
// box, a path's `d` up to 4,000 characters and a polyline's `points`) and its visible text, all
// in CSS pixels relative to the container. It reads what the page draws (the DOM), never the
// page's script objects.
import { writeFileSync } from 'node:fs';
const [port, out, ...pages] = process.argv.slice(2);
const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
const page = list.find(p => p.type === 'page' && p.url.includes('reportView'));
const ws = new WebSocket(page.webSocketDebuggerUrl);
let id = 0; const pending = new Map();
ws.onmessage = e => { const m = JSON.parse(e.data); if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); } };
await new Promise(r => ws.onopen = r);
const send = (method, params = {}) => new Promise(r => { const i = ++id; pending.set(i, r); ws.send(JSON.stringify({ id: i, method, params })); });
const ev = async expr => (await send('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true })).result?.result?.value;
const sleep = ms => new Promise(r => setTimeout(r, ms));
const result = {};
for (const name of pages) {
  const ok = await ev(`(() => { const t = [...document.querySelectorAll('[role=tab]')].find(t => t.textContent.trim().replace(/x$/, '') === ${JSON.stringify(name)}); if (!t) return false; t.click(); return true; })()`);
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 1, y: 1 });
  await sleep(9000);
  result[name] = { ok, visuals: await ev(`(() => {
    const boxes = [...document.querySelectorAll('visual-container, .visual-container')].filter(c => !c.parentElement.closest('visual-container, .visual-container'));
    return boxes.map(c => { const cr = c.getBoundingClientRect(); const rel = b => [b.x - cr.x, b.y - cr.y, b.width, b.height].map(v => Math.round(v * 100) / 100);
      const shapes = [...c.querySelectorAll('svg rect, svg path, svg circle, svg line, svg polyline')].map(e => { const cs = getComputedStyle(e);
        return { tag: e.tagName, cls: String(e.getAttribute('class') || ''), fill: cs.fill, stroke: cs.stroke, op: cs.opacity, box: rel(e.getBoundingClientRect()),
          d: e.tagName === 'path' ? String(e.getAttribute('d') || '').slice(0, 4000) : undefined,
          points: e.tagName === 'polyline' ? String(e.getAttribute('points') || '').slice(0, 2000) : undefined }; }).filter(s => s.box[2] > 0 || s.box[3] > 0);
      const divs = [...c.querySelectorAll('div')].filter(d => { const s = getComputedStyle(d); return s.overflow !== 'visible' || /scroll/i.test(d.className); })
        .map(d => ({ cls: String(d.className).slice(0, 80), box: rel(d.getBoundingClientRect()) })).slice(0, 40);
      return { box: [cr.x, cr.y, cr.width, cr.height], label: c.getAttribute('aria-label') || '', text: (c.innerText || '').slice(0, 1500), shapes, divs }; });
  })()`) };
  console.log(name, ok, (result[name].visuals || []).length);
}
writeFileSync(out, JSON.stringify(result, null, 1));
ws.close();
