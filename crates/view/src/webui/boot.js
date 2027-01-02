// Starts the browser build of the BIcraft app (apps/bicraft-web, docs/dev/browser-app.md, "Serving"): the module that
// wasm-bindgen generated, then its WebAssembly. Its `main` takes over the canvas. A browser that
// cannot run it is told so, with the link to the HTML page. On a phone, the page the report opens on
// is shown meanwhile as the server drew it for this reader (docs/dev/browser-app.md, "The first page on a phone").

const place = document.getElementById("bicraft_loading");

// The app's runner asks for the browser's next frame at each frame, drawn or not: sixty times a second for a page that
// nobody touches, each of which wakes the page, and the program that shows it. So once nothing was drawn for a
// second, a frame that is asked for waits: for a hand on the page, for the app, which calls `bicraftAwake` when it
// draws and when it hears something, or for a tenth of a second, in which the app sees that its next drawing is due.
const AWAKE_MS = 1000;
const ASLEEP_MS = 100;
{
  const ask = window.requestAnimationFrame.bind(window);
  const forget = window.cancelAnimationFrame.bind(window);
  const waiting = new Map();
  let until = performance.now() + 20000;
  let timer = 0;
  let made = 0;
  const give = () => {
    clearTimeout(timer);
    timer = 0;
    const all = [...waiting.values()];
    waiting.clear();
    for (const one of all) ask(one);
  };
  window.bicraftAwake = () => {
    until = performance.now() + AWAKE_MS;
    if (waiting.size) give();
  };
  window.requestAnimationFrame = (then) => {
    if (performance.now() < until) return ask(then);
    // (below zero: no number of the browser's own)
    made -= 1;
    waiting.set(made, then);
    timer ||= setTimeout(give, ASLEEP_MS);
    return made;
  };
  window.cancelAnimationFrame = (id) => {
    if (!waiting.delete(id)) forget(id);
  };
  const hand = ["pointerdown", "pointermove", "pointerup", "pointercancel", "pointerover", "pointerout", "mousedown", "mousemove", "mouseup",
    "wheel", "touchstart", "touchmove", "touchend", "touchcancel", "keydown", "keyup", "beforeinput", "input", "compositionstart",
    "compositionupdate", "compositionend", "paste", "copy", "cut", "click", "contextmenu", "dragenter", "dragover", "dragleave", "drop",
    "focus", "blur", "resize", "scroll", "popstate", "hashchange", "pageshow", "message"];
  for (const e of hand) window.addEventListener(e, window.bicraftAwake, { capture: true, passive: true });
  document.addEventListener("visibilitychange", window.bicraftAwake);
}
// The sentences of this page, in the languages of the app.
const words = {
  en: ["This browser cannot show the BIcraft app: it needs WebAssembly, and WebGL 2 or WebGPU.", "Open the report in the simple page",
    "Loading…", "Report page: {name}", "Model roles applied by the server: {n}. The report shows only what they allow; they cannot be turned off."],
  fr: ["Ce navigateur ne peut pas afficher l'application BIcraft : il lui faut WebAssembly, et WebGL 2 ou WebGPU.", "Ouvrir le rapport dans la page simple",
    "Chargement…", "Page du rapport : {name}", "Rôles du modèle appliqués par le serveur : {n}. Le rapport ne montre que ce qu'ils autorisent ; ils ne peuvent pas être désactivés."],
  de: ["Dieser Browser kann die BIcraft-App nicht anzeigen: Sie braucht WebAssembly und WebGL 2 oder WebGPU.", "Bericht auf der einfachen Seite öffnen",
    "Wird geladen…", "Berichtsseite: {name}", "Vom Server angewendete Modellrollen: {n}. Der Bericht zeigt nur, was sie zulassen; sie lassen sich nicht deaktivieren."],
  es: ["Este navegador no puede mostrar la aplicación BIcraft: necesita WebAssembly y WebGL 2 o WebGPU.", "Abrir el informe en la página sencilla",
    "Cargando…", "Página del informe: {name}", "Roles del modelo aplicados por el servidor: {n}. El informe muestra solo lo que permiten; no se pueden desactivar."],
  pt: ["Este navegador não pode mostrar o aplicativo BIcraft: ele precisa de WebAssembly e de WebGL 2 ou WebGPU.", "Abrir o relatório na página simples",
    "Carregando…", "Página do relatório: {name}", "Funções do modelo aplicadas pelo servidor: {n}. O relatório mostra somente o que elas permitem; não é possível desativá-las."],
  ja: ["このブラウザーではBIcraftアプリを表示できません。WebAssemblyと、WebGL 2またはWebGPUが必要です。", "シンプルなページでレポートを開く",
    "読み込み中…", "レポートページ：{name}", "サーバーが適用するモデルのロール：{n}。レポートには、ロールで許可された内容のみが表示されます。オフにすることはできません。"],
  zh: ["此浏览器无法显示 BIcraft 应用：它需要 WebAssembly，以及 WebGL 2 或 WebGPU。", "在简易页面中打开报表",
    "正在加载…", "报表页：{name}", "服务器应用的模型角色：{n}。报表仅显示这些角色允许的内容；无法关闭这些角色。"],
};
const meta = (name) => document.querySelector(`meta[name="bicraft-${name}"]`)?.getAttribute("content") || "";
// What the reader chose on an earlier visit (the app's preferences, crates/ui/src/prefs.rs): the theme and
// the language, which the address goes before.
let kept = {};
try {
  kept = JSON.parse(localStorage.getItem("bicraft.ui")) || {};
} catch {
  // blocked or damaged: as on a first visit
}
const chosen = meta("language-given") !== "1" && typeof kept.language === "string" ? kept.language : "";
const language = chosen || meta("language") || navigator.language || "";
const tag = language.toLowerCase();
const [needs, simple, loading, pageNamed, rolesSaid] =
  words[/^zh.*(hant|tw|hk|mo)/.test(tag) ? "en" : tag.split("-")[0]] || words.en;
const embedded = /\/embed(\/(index\.html)?)?$/.test(location.pathname);

// Says that the app cannot run here and why (`detail`: the browser's own words), and leads to the
// page that needs neither WebAssembly nor WebGL. An embedded report has no such page.
function cannot(detail) {
  first.done();
  if (!place) return;
  const line = (tag, text) => {
    const e = document.createElement(tag);
    e.textContent = text;
    place.append(e);
    return e;
  };
  place.textContent = "";
  place.className = "failed";
  place.setAttribute("role", "alert");
  line("p", needs);
  if (!embedded) {
    line("a", simple)
      .setAttribute("href", "../?ui=html");
  }
  if (detail) line("small", String(detail).slice(0, 300));
}

// Whether the browser has what the app draws with; whether it works shows when the app starts.
function draws() {
  if (navigator.gpu) return true;
  try {
    return Boolean(document.createElement("canvas").getContext("webgl2"));
  } catch {
    return false;
  }
}

// The first page on a phone, and what the app takes from it (apps/bicraft-web/src/first.rs):
// `session`, the answer to the view a frame asks for (`[status, bytes]`); `state`, the snapshot the
// picture was drawn from (null: none came) and `language`, the one it was asked in;
// `images`, its images (`[[[id, length], …], bytes]`); `shown`, whether the
// picture is on screen; `at()`, how far the reader scrolled it and where they touched it last; `live(top)`, the
// app has the finger now, its page starting `top` pixels down; `done()`, the app's own page is in its place.
const first = (window.bicraftFirst = {
  session: null, state: null, images: null, language, shown: false,
  at: () => [0, -1, -1], live: () => {}, done: () => { first.over = true; }, over: false,
});
let painted;
first.painted = new Promise((ok) => { painted = ok; });

// Reads the blocks of the answer (crates/view/src/first.rs) as they come: each gives its bytes.
function blocks(body) {
  const reader = body.getReader();
  let held = new Uint8Array(0);
  const take = async (n) => {
    const parts = [held];
    let have = held.length;
    while (have < n) {
      const { done, value } = await reader.read();
      if (done) throw new Error("cut short");
      parts.push(value);
      have += value.length;
    }
    const all = new Uint8Array(have);
    let at = 0;
    for (const p of parts) {
      all.set(p, at);
      at += p.length;
    }
    held = all.subarray(n);
    return all.subarray(0, n);
  };
  return async () => {
    const n = await take(4);
    return take(new DataView(n.buffer, n.byteOffset).getUint32(0));
  };
}

// The bytes of a picture as an address an image takes (the page's policy allows `data:`).
const picture = (bytes) => new Promise((ok, no) => {
  const r = new FileReader();
  r.onload = () => ok(r.result);
  r.onerror = no;
  r.readAsDataURL(new Blob([bytes], { type: "image/png" }));
});

const make = (tag, className, text) => {
  const e = document.createElement(tag);
  if (className) e.className = className;
  if (text) e.textContent = text;
  return e;
};

// The page in words, where the app writes it (`write_words`), until it does.
function tell(said) {
  const report = document.getElementById("bicraft_words_report");
  const status = document.getElementById("bicraft_words_status");
  if (!report || !status) return;
  status.textContent = loading;
  report.setAttribute("aria-busy", "true");
  report.append(make("h1", "", pageNamed.replace("{name}", said.page)));
  for (const v of said.words) {
    const s = make("section");
    if (v.name) s.append(make("h2", "", v.name));
    if (v.text) s.append(make("p", "", v.text));
    if (v.rows) {
      const t = make("table");
      const row = (cells, cell) => {
        const r = make("tr");
        for (const c of cells) r.append(make(cell, "", c));
        t.append(r);
      };
      row(v.columns, "th");
      for (const r of v.rows) row(r, "td");
      s.append(t);
    }
    report.append(s);
  }
}

// Shows the page drawn, where the app will draw it: under the bar, over the row at the foot.
// `alone`: in a window that shows the report and nothing else, with its page tabs when `tabs`.
function show(said, seen, alone, tabs) {
  const all = make("div");
  all.id = "bicraft_first";
  all.dataset.theme = kept.theme === "dark" ? "dark" : "light";
  all.setAttribute("aria-hidden", "true");
  if (said.bar) {
    const bar = make("div", "bar");
    const names = make("div", "names");
    if (!alone) names.append(make("b", "", said.page), make("span", "", said.report));
    bar.append(names, make("span", "wait", loading));
    all.append(bar);
  }
  if (said.roles) {
    const band = make("div", said.lying ? "band side" : "band");
    // a padlock
    const of = (tag, at) => {
      const e = document.createElementNS("http://www.w3.org/2000/svg", tag);
      for (const [k, v] of Object.entries(at)) e.setAttribute(k, v);
      return e;
    };
    const lock = of("svg", { viewBox: "0 0 16 16", fill: "none", stroke: "currentColor", "stroke-width": "1.3" });
    lock.append(of("rect", { x: 3, y: 7, width: 10, height: 7, rx: 1.5, fill: "#f2a51a" }), of("path", { d: "M5 7V5a3 3 0 0 1 6 0v2" }));
    band.append(lock, make("span", "", rolesSaid.replace("{n}", said.roles)));
    all.append(band);
  }
  if (!said.bar) all.append(make("span", "wait alone", loading));
  // (on its side a phone has the computer's page whole, in the middle of the room)
  const page = make("div", said.lying ? "page lying" : "page");
  if (!said.lying) page.style.background = said.ground;
  const sheet = make("div", "sheet");
  sheet.style.height = `${said.whole}px`;
  if (said.lying) sheet.style.width = `${said.width}px`;
  const add = (src, i) => {
    const img = make("img");
    img.alt = "";
    img.src = src;
    img.style.height = `${said.heights[i]}px`;
    sheet.append(img);
    return img;
  };
  const img = add(seen, 0);
  page.append(sheet);
  all.append(page);
  if (tabs) all.append(make("div", alone ? "foot low" : "foot"));
  let touch = null;
  let ring = null;
  all.addEventListener("click", (e) => {
    const box = all.getBoundingClientRect();
    const on = page.contains(e.target);
    touch = { x: e.clientX - box.left, y: e.clientY - box.top, from: on ? page.scrollTop : null };
    // the finger was felt: it is answered when the app is there
    ring?.remove();
    ring = make("i", "touch");
    ring.style.left = `${touch.x}px`;
    ring.style.top = `${on ? e.clientY - sheet.getBoundingClientRect().top : touch.y}px`;
    (on ? sheet : all).append(ring);
  });
  first.at = () => {
    const by = page.scrollTop;
    const y = touch && (touch.from === null ? touch.y : touch.y + touch.from - by);
    return [by, touch ? touch.x : -1, touch ? y : -1];
  };
  first.live = (top) => {
    // (the band over the page is written in another font than the app's)
    const by = (e) => `${top - (e.getBoundingClientRect().top - all.getBoundingClientRect().top)}px`;
    if (top >= 0 && said.lying) sheet.style.translate = `0 ${by(sheet)}`;
    else if (top >= 0) page.style.marginTop = by(page);
    all.style.pointerEvents = "none";
    all.querySelector(".wait")?.remove();
  };
  first.done = () => {
    first.over = true;
    first.shown = false;
    all.remove();
  };
  if (place) place.style.visibility = "hidden";
  document.body.append(all);
  // (the band took of the room that the page was drawn for: it stays whole, as the app shows it)
  const part = said.lying ? Math.min(1, page.clientHeight / said.whole) : 1;
  if (part < 1) {
    sheet.style.width = `${said.width * part}px`;
    sheet.style.height = `${said.whole * part}px`;
    img.style.height = `${said.heights[0] * part}px`;
  }
  tell(said);
  first.shown = true;
  return { add, img };
}

// Asks the server for the page of a phone, and shows it.
async function ask() {
  const canvas = document.getElementById("bicraft_canvas");
  const query = new URLSearchParams(location.search);
  const [w, h] = [canvas.clientWidth, canvas.clientHeight];
  // (a page in high contrast is the app's to draw, one that turns by itself has another frame)
  // (a screen for fingers this low is a phone on its side, crates/ui/src/phone.rs)
  const lying = w >= 600 && h < 480 && matchMedia("(pointer: coarse)").matches;
  if ((w >= 600 && !lying) || kept.theme === "high-contrast" || kept.report_contrast || query.has("play") || query.has("webgl")) return;
  const headers = { "X-Bicraft-Language": language };
  const root = location.pathname.replace(/\/(app|embed)\/[^/]*$/, "/");
  let view = meta("view-id");
  if (embedded) {
    const token = /(?:^#|&)token=(bce_[\w.-]+)/.exec(location.hash)?.[1];
    if (!token) return;
    headers.Authorization = `Bearer ${token}`;
    const opened = fetch(`${root}api/session`, { method: "POST", headers, cache: "no-store" })
      .then(async (r) => [r.status, new Uint8Array(await r.arrayBuffer())]);
    first.session = opened;
    const [status, bytes] = await opened;
    if (status !== 200) return;
    view = JSON.parse(new TextDecoder().decode(bytes)).view;
  }
  // (a page followed from this computer's own file has no view of a reader's)
  if (!/^[0-9a-f]{32}$/.test(view)) return;
  const alone = embedded || /^(1|true)$/.test(query.get("embed") || "");
  // (a frame on its side has another bar, drawn or not by what its token allows)
  if (lying && alone) return;
  const tabs = !lying && (!alone || !/^(0|false)$/.test(query.get("tabs") || ""));
  const room = h - (alone ? (tabs ? 48 : 0) : lying ? 48 : 48 + 58);
  let sent = `v=${view}&w=${w}&h=${Math.max(room, 100)}&d=${devicePixelRatio || 1}`;
  if (alone) sent += "&alone=1";
  if (lying) sent += "&lying=1";
  if (query.get("page")) sent += `&page=${encodeURIComponent(query.get("page"))}`;
  let told;
  let given;
  first.state = new Promise((ok) => { told = ok; });
  first.images = new Promise((ok) => { given = ok; });
  try {
    const answer = await fetch(`${root}api/first?${sent}`, { headers, cache: "no-store", priority: "high" });
    if (!answer.ok) return;
    const next = blocks(answer.body);
    const said = JSON.parse(new TextDecoder().decode(await next()));
    const seen = await next();
    let on = null;
    if (said && !first.over) {
      on = show(said, await picture(seen), alone, tabs);
      await on.img.decode().catch(() => {});
      requestAnimationFrame(() => setTimeout(painted));
    }
    const under = await next();
    if (on && under.length) on.add(await picture(under), 1);
    told(await next());
    const names = JSON.parse(new TextDecoder().decode(await next()));
    given([names, await next()]);
  } finally {
    told(null);
    given(null);
  }
}

if (typeof WebAssembly !== "object" || !draws()) {
  cannot("");
} else {
  // the app found no way to draw (apps/bicraft-web/src/web.rs)
  if (place) place.addEventListener("bicraft-no-start", () => cannot(place.dataset.why));
  // the picture before the app: starting it holds the page for a second on a slow phone (kept from an earlier
  // visit, it would be there first)
  const drawn = ask().catch(() => {});
  const turn = Promise.race([first.painted, drawn, new Promise((ok) => setTimeout(ok, 1200))]);
  // (their addresses name their contents: they are kept from one visit to the next)
  const file = (rel, name) => document.querySelector(`link[rel="${rel}"]`)?.href || new URL(name, import.meta.url);
  import(file("modulepreload", "./bicraft_web.js"))
    .then(async (m) => {
      await turn;
      return m.default({ module_or_path: file("preload", "./bicraft_web_bg.wasm") });
    })
    .catch(cannot);
}
