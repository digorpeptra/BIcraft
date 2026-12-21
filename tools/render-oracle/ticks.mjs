// usage: node ticks.mjs PORT OUT.json PAGE1 PAGE2 ...
// Clicks each page tab in Desktop's report view and writes, per visual container, its box, its
// accessible name and every SVG text it draws: the text, the classes of its enclosing groups
// (innermost first, up to six) and its box in CSS pixels relative to the container. Axis ticks
// are the texts inside an axis group; the side of the plot tells the primary value axis from
// the secondary one. It reads what the page draws (the DOM), never the page's script objects.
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
      const texts = [...c.querySelectorAll('svg text')].map(e => { const groups = []; let g = e.parentElement;
        while (g && groups.length < 6 && g !== c) { if (g.tagName === 'g') groups.push(String(g.getAttribute('class') || '')); g = g.parentElement; }
        return { text: (e.textContent || '').trim(), groups, box: rel(e.getBoundingClientRect()) }; }).filter(t => t.text && (t.box[2] > 0 || t.box[3] > 0));
      return { box: [cr.x, cr.y, cr.width, cr.height].map(v => Math.round(v * 100) / 100), label: c.getAttribute('aria-label') || '', texts }; });
  })()`) };
  console.log(name, ok, (result[name].visuals || []).length);
}
writeFileSync(out, JSON.stringify(result, null, 1));
ws.close();
