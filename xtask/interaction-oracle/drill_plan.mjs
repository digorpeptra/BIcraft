// The drill recording's plan (G51, docs/interaction-oracle.md "Drill"): reads the drill corpus
// (crates/engine/tests/desktop/drill_g51.json) and writes, into a work folder,
//   cmds.json  the corpus's `build` commands for `bicraft-cli run`, saving DIR/drill.pbix;
//   plan.json  one drive.mjs scenario per corpus scenario: each view.interact action written as
//              the Desktop gesture it stands for, a `save` after each step the corpus marks `saved`.
// usage: node drill_plan.mjs CORPUS.json DIR
// Gestures: drill_mode / drill_up / drill_next / drill_expand -> the visual header's icon (with
// the matrix's "Drill on" role); select -> a click on the point (a chart's mark found by its
// value when its axis ticks carry no position) or the matrix member; drill_down -> the point's
// context menu, second entry; matrix_expand / matrix_collapse with `path` -> the member's +/-,
// with `level` or `all` -> the row header menu's Expand or Collapse (second and third entries)
// and its Entire level or All entry (second and third); drillthrough -> the menu entry whose
// submenu lists the target page, then the page; back -> the Back button; page -> its tab.
// Entries are picked by position: the order Desktop 2.161.851.0 showed (fr-FR), no Desktop text.
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { join } from 'node:path';

const [corpusFile, dir] = process.argv.slice(2);
if (!corpusFile || !dir) { console.error('usage: node drill_plan.mjs CORPUS.json DIR'); process.exit(2); }
const corpus = JSON.parse(readFileSync(corpusFile, 'utf8'));
mkdirSync(dir, { recursive: true });
const pbix = join(dir, 'drill.pbix');
writeFileSync(join(dir, 'cmds.json'), JSON.stringify([...corpus.build,
  { command: 'file.save_as', params: { path: pbix, overwrite: true } }], null, 1));

// the pages and visuals of the build's report.apply spec (positions in report pixels)
const spec = corpus.build.find(c => c.command === 'report.apply').params.spec;
const DRILLS = new Set(corpus.build.filter(c => c.command === 'visual.bind_hierarchy').map(c => c.params.visual));
const pages = {};
for (const p of spec.pages) pages[p.name] = p.visuals.map(v => ({ name: v.name, type: v.type, x: v.x, y: v.y, width: v.width, height: v.height, drill: DRILLS.has(v.name) }));
const MATRIX = new Set(Object.values(pages).flat().filter(v => v.type === 'pivotTable').map(v => v.name));
const MENU = { expand: 1, collapse: 2, selection: 0, level: 1, all: 2, drillDown: 1 };

// a chart's first points in the corpus (its top level as the file opens): where a scenario's
// first click finds its mark
const seed = {};
for (const sc of corpus.scenarios) for (const st of sc.steps) for (const [v, e] of Object.entries(st.expect || {}))
  if (e && e.points && !seed[v]) seed[v] = Object.fromEntries(e.points.map(([l, x]) => [String(l), x]));

const scenarios = corpus.scenarios.map(sc => {
  const points = { ...seed };  // the last points the corpus shows for each chart: label -> value
  let page = 'Main';
  const steps = sc.steps.map(st => {
    const actions = [];
    for (const a of st.do) {
      const role = a.role || undefined;
      const last = a.point ? a.point[a.point.length - 1].v : undefined;
      switch (a.action) {
        case 'drill_mode': actions.push({ do: 'header', visual: a.visual, button: 'mode', role }); break;
        case 'drill_up': actions.push({ do: 'header', visual: a.visual, button: 'up', role }); break;
        case 'drill_next': actions.push({ do: 'header', visual: a.visual, button: 'next', role }); break;
        case 'drill_expand': actions.push({ do: 'header', visual: a.visual, button: 'expand', role }); break;
        case 'select': actions.push({ do: 'click', visual: a.visual, point: String(last), value: MATRIX.has(a.visual) ? undefined : (points[a.visual] || {})[String(last)] }); break;
        case 'drill_down': actions.push({ do: 'menu', visual: a.visual, point: String(last), value: (points[a.visual] || {})[String(last)], items: [MENU.drillDown] }); break;
        case 'matrix_expand': case 'matrix_collapse': {
          const which = a.action === 'matrix_expand' ? MENU.expand : MENU.collapse;
          if (a.path) actions.push({ do: 'plusminus', visual: a.visual, member: String(a.path[a.path.length - 1]) });
          else actions.push({ do: 'menu', visual: a.visual, member: 'Toys', items: [which, a.all ? MENU.all : MENU.level] });
          break;
        }
        case 'drillthrough': actions.push({ do: 'menu', visual: a.visual, point: String(last), value: (points[a.visual] || {})[String(last)], items: [{ opens: a.target }, a.target], shows: a.target }); break;
        case 'back': actions.push({ do: 'back', shows: page }); break;
        case 'page': page = a.page; actions.push({ do: 'page', page: a.page }); break;
        default: throw new Error(`no gesture for ${a.action}`);
      }
    }
    if (st.saved) actions.push({ do: 'save', as: st.saved });
    for (const [v, e] of Object.entries(st.expect || {})) if (e && e.points) points[v] = Object.fromEntries(e.points.map(([l, x]) => [String(l), x]));
    return { id: st.id, note: st.note, actions };
  });
  return { page: sc.id, tab: 'Main', title: sc.note, visuals: pages.Main, steps };
});
writeFileSync(join(dir, 'plan.json'), JSON.stringify({ version: 1, pbix: 'drill.pbix', width: 1280, height: 720, pages, scenarios }, null, 1));
console.log(`wrote ${join(dir, 'cmds.json')} and ${join(dir, 'plan.json')}: ${scenarios.length} scenarios`);
