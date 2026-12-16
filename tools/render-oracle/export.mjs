// usage: node export.mjs PORT PAGE VISUAL_INDEX
// Opens the Export data command of one visual in Desktop's report view (started as capture.ps1
// starts it): clicks the page tab, moves the pointer over the visual container VISUAL_INDEX (in
// document order) so its header shows, clicks the header's More options button and the menu's
// Export data item (English or French UI). Desktop then shows its Save As dialog, which
// tools/packaging-oracle/save-as.ps1 fills. Reads and clicks the page's DOM only.
const [port, name, index = '0'] = process.argv.slice(2);
const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
const page = list.find(p => p.type === 'page' && p.url.includes('reportView'));
const ws = new WebSocket(page.webSocketDebuggerUrl);
let id = 0; const pending = new Map();
ws.onmessage = e => { const m = JSON.parse(e.data); if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); } };
await new Promise(r => ws.onopen = r);
const send = (method, params = {}) => new Promise(r => { const i = ++id; pending.set(i, r); ws.send(JSON.stringify({ id: i, method, params })); });
const ev = async expr => (await send('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true })).result?.result?.value;
const sleep = ms => new Promise(r => setTimeout(r, ms));
const tab = await ev(`(() => { const t = [...document.querySelectorAll('[role=tab]')].find(t => t.textContent.trim().replace(/x$/, '') === ${JSON.stringify(name)}); if (!t) return false; t.click(); return true; })()`);
await sleep(6000);
const box = await ev(`(() => { const c = [...document.querySelectorAll('.visualContainer')].filter(c => c.getBoundingClientRect().width > 0)[${Number(index)}];
  if (!c) return null; const r = c.getBoundingClientRect(); return [r.x, r.y, r.width, r.height]; })()`);
if (!box) { console.log(JSON.stringify({ tab, error: 'no visual' })); process.exit(1); }
for (const [dx, dy] of [[0.5, 0.5], [0.6, 0.4], [0.5, 0.3]]) {
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: box[0] + box[2] * dx, y: box[1] + box[3] * dy });
  await sleep(500);
}
const more = await ev(`(() => { const re = /more options|plus d.options/i;
  const b = [...document.querySelectorAll('button, [role=button]')].filter(b => re.test(b.getAttribute('aria-label') || b.getAttribute('title') || ''))
    .map(b => ({ b, r: b.getBoundingClientRect() })).filter(x => x.r.width > 0 && x.r.x >= ${box[0] - 40} && x.r.x <= ${box[0] + box[2] + 40} && x.r.y >= ${box[1] - 60} && x.r.y <= ${box[1] + box[3]})
    .sort((p, q) => Math.hypot(p.r.x - ${box[0] + box[2]}, p.r.y - ${box[1]}) - Math.hypot(q.r.x - ${box[0] + box[2]}, q.r.y - ${box[1]}))[0];
  if (!b) return 'no button'; b.b.click(); return b.b.getAttribute('aria-label') || b.b.getAttribute('title'); })()`);
await sleep(1500);
const item = await ev(`(() => { const re = /^(export data|exporter (les|des) donn)/i;
  const m = [...document.querySelectorAll('[role=menuitem], button')].find(b => re.test((b.textContent || '').trim()));
  if (!m) return [...document.querySelectorAll('[role=menuitem]')].map(b => (b.textContent || '').trim()).join(' | ') || 'no item';
  m.click(); return (m.textContent || '').trim(); })()`);
console.log(JSON.stringify({ tab, box, more, item }));
ws.close();
