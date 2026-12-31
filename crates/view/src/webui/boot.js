// Starts the browser build of the BIcraft app (apps/bicraft-web, docs/dev/webui.md): the module that
// wasm-bindgen generated, then its WebAssembly. Its `main` takes over the canvas. A browser that
// cannot run it is told so, with the link to the HTML page.

const place = document.getElementById("bicraft_loading");
// The two sentences of this page, in the languages of the app.
const words = {
  en: ["This browser cannot show the BIcraft app: it needs WebAssembly, and WebGL 2 or WebGPU.", "Open the report in the simple page"],
  fr: ["Ce navigateur ne peut pas afficher l'application BIcraft : il lui faut WebAssembly, et WebGL 2 ou WebGPU.", "Ouvrir le rapport dans la page simple"],
  de: ["Dieser Browser kann die BIcraft-App nicht anzeigen: Sie braucht WebAssembly und WebGL 2 oder WebGPU.", "Bericht auf der einfachen Seite öffnen"],
  es: ["Este navegador no puede mostrar la aplicación BIcraft: necesita WebAssembly y WebGL 2 o WebGPU.", "Abrir el informe en la página sencilla"],
  pt: ["Este navegador não pode mostrar o aplicativo BIcraft: ele precisa de WebAssembly e de WebGL 2 ou WebGPU.", "Abrir o relatório na página simples"],
  ja: ["このブラウザーではBIcraftアプリを表示できません。WebAssemblyと、WebGL 2またはWebGPUが必要です。", "シンプルなページでレポートを開く"],
  zh: ["此浏览器无法显示 BIcraft 应用：它需要 WebAssembly，以及 WebGL 2 或 WebGPU。", "在简易页面中打开报表"],
};
const said = document.querySelector('meta[name="bicraft-language"]');
const tag = ((said && said.getAttribute("content")) || navigator.language || "").toLowerCase();
const [needs, simple] = words[/^zh.*(hant|tw|hk|mo)/.test(tag) ? "en" : tag.split("-")[0]] || words.en;

// Says that the app cannot run here and why (`detail`: the browser's own words), and leads to the
// page that needs neither WebAssembly nor WebGL. An embedded report has no such page.
function cannot(detail) {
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
  if (!/\/embed(\/(index\.html)?)?$/.test(location.pathname)) {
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

if (typeof WebAssembly !== "object" || !draws()) {
  cannot("");
} else {
  // the app found no way to draw (apps/bicraft-web/src/web.rs)
  if (place) place.addEventListener("bicraft-no-start", () => cannot(place.dataset.why));
  import("./bicraft_web.js")
    .then((m) => m.default({ module_or_path: new URL("./bicraft_web_bg.wasm", import.meta.url) }))
    .catch(cannot);
}
