// usage: node highlight-ticks.mjs PORT OUT.json PAGE1 PAGE2 ...
// For each page of Desktop's report view: clicks its tab, reads every visual's SVG texts (as
// ticks.mjs does), clicks the first column of the page's first visual (a column chart, so the
// other visuals are highlighted by its first category), reads them again, then clicks the same
// column again to clear the selection. Clicks are input events at the column's centre; texts are
// read from the page DOM, never from the page's script objects.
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
const click = async (x, y) => {
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y });
  await send('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', clickCount: 1 });
  await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button: 'left', clickCount: 1 });
};
const read = () => ev(`(() => {
  const boxes = [...document.querySelectorAll('visual-container, .visual-container')].filter(c => !c.parentElement.closest('visual-container, .visual-container'));
  return boxes.map(c => { const cr = c.getBoundingClientRect(); const rel = b => [b.x - cr.x, b.y - cr.y, b.width, b.height].map(v => Math.round(v * 100) / 100);
    const texts = [...c.querySelectorAll('svg text')].map(e => { const groups = []; let g = e.parentElement;
      while (g && groups.length < 6 && g !== c) { if (g.tagName === 'g') groups.push(String(g.getAttribute('class') || '')); g = g.parentElement; }
      return { text: (e.textContent || '').trim(), groups, box: rel(e.getBoundingClientRect()) }; }).filter(t => t.text && (t.box[2] > 0 || t.box[3] > 0));
    return { texts }; });
})()`);
const result = {};
for (const name of pages) {
  const ok = await ev(`(() => { const t = [...document.querySelectorAll('[role=tab]')].find(t => t.textContent.trim().replace(/x$/, '') === ${JSON.stringify(name)}); if (!t) return false; t.click(); return true; })()`);
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 1, y: 1 });
  await sleep(9000);
  const plain = await read();
  const at = await ev(`(() => { const c = [...document.querySelectorAll('visual-container, .visual-container')].filter(c => !c.parentElement.closest('visual-container, .visual-container'))[0];
    const r = [...c.querySelectorAll('svg rect')].filter(e => /column/.test(String(e.getAttribute('class') || ''))).map(e => e.getBoundingClientRect()).filter(b => b.width > 2 && b.height > 2).sort((a, b) => a.x - b.x)[0];
    return r ? [r.x + r.width / 2, r.y + r.height / 2] : null; })()`);
  let highlighted = null;
  if (at) {
    await click(at[0], at[1]);
    await sleep(6000);
    highlighted = await read();
    await click(at[0], at[1]);
    await sleep(3000);
  }
  result[name] = { ok, clicked: at, plain, highlighted };
  console.log(name, ok, at);
}
writeFileSync(out, JSON.stringify(result, null, 1));
ws.close();
