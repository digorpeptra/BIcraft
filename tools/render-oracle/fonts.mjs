// usage: node fonts.mjs PORT OUT.json PAGE1 PAGE2 ...
// Clicks each page tab in Desktop's report view (started as capture.ps1 starts it) and writes,
// per element of the page canvas that holds text, its text, its computed font family, size and
// weight, and the faces the browser actually drew it with (DevTools' CSS.getPlatformFontsForNode:
// family name, PostScript name, glyph count). What the page draws, never its scripts: the
// elements are found through the DOM and marked with a `data-bcf` attribute to be addressed.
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
await send('DOM.enable'); await send('CSS.enable');
const result = {};
for (const name of pages) {
  const ok = await ev(`(() => { const t = [...document.querySelectorAll('[role=tab]')].find(t => t.textContent.trim().replace(/x$/, '') === ${JSON.stringify(name)}); if (!t) return false; t.click(); return true; })()`);
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: 1, y: 1 });
  await sleep(9000);
  // mark every element that owns a non-empty text node, in document order
  const marked = await ev(`(() => { const area = document.querySelector('.displayArea'); if (!area) return [];
    document.querySelectorAll('[data-bcf]').forEach(e => e.removeAttribute('data-bcf'));
    const out = []; const w = document.createTreeWalker(area, NodeFilter.SHOW_TEXT); let n;
    while ((n = w.nextNode())) { const t = n.textContent.trim(); const e = n.parentElement; if (!t || !e || e.hasAttribute('data-bcf')) continue;
      const b = e.getBoundingClientRect(); if (b.width === 0) continue; const cs = getComputedStyle(e);
      e.setAttribute('data-bcf', String(out.length));
      out.push({ t: t.slice(0, 80), tag: e.tagName, ff: cs.fontFamily, fs: cs.fontSize, fw: cs.fontWeight }); }
    return out; })()`) || [];
  const doc = await send('DOM.getDocument', { depth: -1, pierce: true });
  const q = await send('DOM.querySelectorAll', { nodeId: doc.result.root.nodeId, selector: '[data-bcf]' });
  for (const nodeId of q.result?.nodeIds || []) {
    const attrs = (await send('DOM.getAttributes', { nodeId })).result?.attributes || [];
    const i = Number(attrs[attrs.indexOf('data-bcf') + 1]);
    const f = await send('CSS.getPlatformFontsForNode', { nodeId });
    if (marked[i]) marked[i].faces = f.result?.fonts || f.error;
  }
  result[name] = { tab: ok, texts: marked };
  console.log(name, ok, marked.length, 'texts');
}
writeFileSync(out, JSON.stringify(result, null, 1));
ws.close();
