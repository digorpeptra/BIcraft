// usage: node cells.mjs PORT OUT.json PAGE1 PAGE2 ...
// Clicks each page tab in Desktop's report view (started as capture.ps1 starts it) and writes,
// per visual container, its box on the page canvas and the text of its grid: each [role=row]'s
// header and data cells in order, as the table or matrix shows them, else the container's text
// (an error message, a card). Reads the page's DOM only (text and ARIA roles), never its scripts.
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
  result[name] = { tab: ok, visuals: await ev(`(() => { const area = document.querySelector('.displayArea'); if (!area) return null; const ar = area.getBoundingClientRect();
    const scale = area.offsetWidth > 0 ? ar.width / area.offsetWidth : 1;
    const conts = [...area.querySelectorAll('.visualContainer, visual-container')].filter(c => !c.parentElement.closest('.visualContainer, visual-container'));
    return conts.map(c => { const b = c.getBoundingClientRect();
      const rows = [...c.querySelectorAll('[role=row]')].map(r => [...r.querySelectorAll('[role=gridcell],[role=columnheader],[role=rowheader],[role=cell]')]
        .filter(x => !x.parentElement.closest('[role=gridcell],[role=columnheader],[role=rowheader],[role=cell]'))
        .map(x => (x.innerText || x.textContent || '').trim()));
      // the first text nodes with their computed style (titles, axis labels, messages)
      const styles = []; const w = document.createTreeWalker(c, NodeFilter.SHOW_TEXT); let n;
      while ((n = w.nextNode()) && styles.length < 12) { const t = n.textContent.trim(); const e = n.parentElement; if (!t || !e || e.getClientRects().length === 0) continue;
        const cs = getComputedStyle(e); styles.push({ t: t.slice(0, 60), color: cs.color, fill: cs.fill, fs: cs.fontSize, fw: cs.fontWeight, ff: cs.fontFamily }); }
      return { box: [(b.x - ar.x) / scale, (b.y - ar.y) / scale, b.width / scale, b.height / scale].map(Math.round),
               label: c.getAttribute('aria-label') || (c.querySelector('[aria-label]') || {}).getAttribute?.('aria-label') || '',
               rows, text: rows.length ? '' : (c.innerText || '').trim().slice(0, 600), styles }; }); })()`),
    page: await ev(`(() => { const a = document.querySelector('.displayArea'); if (!a) return null; const cs = getComputedStyle(a); return { background: cs.backgroundColor, width: a.offsetWidth, height: a.offsetHeight }; })()`) };
  console.log(name, ok, (result[name].visuals || []).length, 'visuals');
}
writeFileSync(out, JSON.stringify(result, null, 1));
ws.close();
