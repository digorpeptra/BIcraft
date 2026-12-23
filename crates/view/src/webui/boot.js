// Starts the browser build of the BIcraft app (apps/bicraft-web, docs/webui.md): the module that
// wasm-bindgen generated, then its WebAssembly. Its `main` takes over the canvas. A browser that
// cannot run it is told so, with the link to the HTML page.

const place = document.getElementById("bicraft_loading");
const french = (navigator.language || "").toLowerCase().startsWith("fr");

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
  line("p", french
    ? "Ce navigateur ne peut pas afficher l'application BIcraft : il lui faut WebAssembly, et WebGL 2 ou WebGPU."
    : "This browser cannot show the BIcraft app: it needs WebAssembly, and WebGL 2 or WebGPU.");
  if (!/\/embed(\/(index\.html)?)?$/.test(location.pathname)) {
    line("a", french ? "Ouvrir le rapport dans la page simple" : "Open the report in the simple page")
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
