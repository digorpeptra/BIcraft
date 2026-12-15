// usage: node frames.mjs PORT OUT.json PAGE1 PAGE2 ...
// Clicks each page tab in Desktop's report view (started as capture.ps1 starts it) and writes,
// per visual container, its box on the page canvas and the computed frame of the container and
// of its descendants that draw one (a background colour, a border, a corner radius, a shadow or
// padding): what the page draws, read from the DOM's computed styles, never its scripts. With
// the page canvas's own background.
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
    const frame = (e, cb) => { const cs = getComputedStyle(e); const b = e.getBoundingClientRect();
      const f = { cls: String(e.className && e.className.baseVal !== undefined ? e.className.baseVal : e.className).slice(0, 80), tag: e.tagName,
        box: [(b.x - cb.x) / scale, (b.y - cb.y) / scale, b.width / scale, b.height / scale].map(v => Math.round(v * 10) / 10) };
      if (cs.backgroundColor !== 'rgba(0, 0, 0, 0)') f.bg = cs.backgroundColor;
      if (parseFloat(cs.borderTopWidth) > 0 && cs.borderTopStyle !== 'none') f.border = cs.borderTopWidth + ' ' + cs.borderTopStyle + ' ' + cs.borderTopColor;
      if (cs.borderTopLeftRadius !== '0px') f.radius = cs.borderTopLeftRadius;
      if (cs.boxShadow !== 'none') f.shadow = cs.boxShadow;
      if (cs.paddingTop !== '0px' || cs.paddingLeft !== '0px') f.padding = [cs.paddingTop, cs.paddingRight, cs.paddingBottom, cs.paddingLeft].join(' ');
      if (cs.outlineStyle !== 'none' && parseFloat(cs.outlineWidth) > 0) f.outline = cs.outlineWidth + ' ' + cs.outlineStyle + ' ' + cs.outlineColor;
      return f; };
    return conts.map(c => { const cb = c.getBoundingClientRect();
      const frames = [c, ...c.querySelectorAll('div, section')].slice(0, 400).map(e => frame(e, cb)).filter(f => f.bg || f.border || f.radius || f.shadow || f.padding || f.outline).slice(0, 30);
      return { box: [(cb.x - ar.x) / scale, (cb.y - ar.y) / scale, cb.width / scale, cb.height / scale].map(Math.round),
               label: c.getAttribute('aria-label') || '', frames }; }); })()`),
    page: await ev(`(() => { const a = document.querySelector('.displayArea'); if (!a) return null; const cs = getComputedStyle(a); const p = a.parentElement ? getComputedStyle(a.parentElement) : null;
      return { background: cs.backgroundColor, outer: p && p.backgroundColor, width: a.offsetWidth, height: a.offsetHeight }; })()`) };
  console.log(name, ok, (result[name].visuals || []).length, 'visuals');
}
writeFileSync(out, JSON.stringify(result, null, 1));
ws.close();
