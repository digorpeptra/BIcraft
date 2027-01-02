//! Static checks of the embedded viewer page (crates/view/src/page.html): it must stay one
//! self-contained, offline, XSS-safe file. The page's behaviour is checked in a browser.

#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;
#[path = "../../../testsupport/viewer_page.rs"]
mod viewer_page;

use viewer_page::{PAGE, draw_with_node, script};

#[test]
fn no_html_injection_sinks() {
    for sink in [
        "innerHTML",
        "outerHTML",
        "insertAdjacentHTML",
        "document.write",
        "eval(",
        "new Function",
        "setTimeout('",
        "setTimeout(\"",
    ] {
        assert!(!PAGE.contains(sink), "page uses {sink}");
    }
}

#[test]
fn works_offline() {
    // The only absolute URL is the SVG namespace; no CDN, font or image is fetched. (The web
    // protocols a web-URL conditional format may link to are named once, without an address.)
    let mut rest = PAGE;
    while let Some(i) = rest.find("http") {
        let tail = &rest[i..];
        assert!(
            tail.starts_with("http://www.w3.org/2000/svg")
                || tail.starts_with("http:', 'https:']")
                || tail.starts_with("https:']"),
            "external URL in page: {}",
            &tail[..tail.len().min(60)]
        );
        rest = &tail[4..];
    }
    assert!(!PAGE.contains("<link rel=\"stylesheet\""));
    assert!(!PAGE.contains("@import"));
    assert!(!PAGE.contains("<script src"));
}

#[test]
fn storage_is_wrapped() {
    // localStorage is only touched inside the try/catch `store` helper.
    let js = script();
    let uses = js.matches("localStorage").count();
    let guarded = js.matches("try { const v = localStorage.getItem(").count()
        + js.matches("try { localStorage.setItem(").count();
    assert_eq!(uses, guarded, "unguarded localStorage access");
}

#[test]
fn has_the_rendering_mode() {
    let js = script();
    // render / wireframe toggle, remembered per viewer
    for needle in ["Rendu", "Maquette", "store.set('mode'", "cause_no_data"] {
        assert!(js.contains(needle), "missing {needle}");
    }
    // the visual types the M8.2 rendering covers
    for ty in [
        "cardvisual",
        "multirowcard",
        "clusteredcolumnchart",
        "hundredpercentstackedbarchart",
        "linechart",
        "areachart",
        "lineclusteredcolumncombochart",
        "piechart",
        "donutchart",
        "tableex",
        "pivottable",
        "slicer",
        "textbox",
        "actionbutton",
        "gauge",
        "kpi",
    ] {
        assert!(js.contains(&format!("{ty}:")), "no renderer for {ty}");
    }
}

#[test]
fn colours_and_fonts_are_sanitised() {
    let js = script();
    // Snapshot colours go through hexColor, fonts through safeFont, before reaching a style.
    assert!(js.contains("function hexColor("));
    assert!(js.contains("function safeFont("));
    assert!(!js.contains("style.cssText"));
    assert!(!js.contains("setAttribute('style', str("));
}

#[test]
fn images_come_from_the_asset_route_only() {
    let js = script();
    // Image URLs are built in one place, from an id checked against a strict pattern.
    assert!(js.contains("const IMG_ID = /^[0-9a-f]{16,64}$/;"));
    assert!(js.contains("if (!IMG_ID.test(id)) return null;"));
    assert_eq!(js.matches("'api/asset/' + id + VQ").count(), 1);
    assert_eq!(js.matches("src: img.src").count(), 1);
    // background images are set in one helper only, from that URL
    assert_eq!(js.matches("backgroundImage").count(), 1);
    assert!(js.contains("backgroundImage: 'url(\"' + img.src + '\")'"));
    assert!(!js.contains("url(' + str("));
    // wallpaper, page background, image visuals and visual backgrounds are drawn
    for needle in [
        "function wallpaperOf(",
        "function pageImageLayer(",
        "function imageBody(",
        "imgOf(b.image)",
        "page.background_transparency",
    ] {
        assert!(js.contains(needle), "missing {needle}");
    }
}

#[test]
fn renders_the_visual_details() {
    let js = script();
    // filters, conditional formatting and the visual details of the snapshot (M8.2 fidelity)
    for needle in [
        "function smallMultiples(",
        "function buttonBody(",
        "function refValues(",
        "function valueScale(",
        "d.cell_styles",
        "f.series_colors",
        "f.column_styles",
        "f.reference_lines",
        "f.small_multiples",
        "obj(f.subtitle)",
        "v.slicer",
        "t.paragraphs",
        "d.filters_ignored_reason",
    ] {
        assert!(js.contains(needle), "missing {needle}");
    }
    // cell styles: colours through hexColor, bar extents clamped numbers
    assert!(js.contains("bg: hexColor(o.bg, null), fg: hexColor(o.fg, null), fill: hexColor(o.fill, null)"));
    assert!(js.contains("from: clamp(num(bar.from, 0), 0, 1), to: clamp(num(bar.to, 0), 0, 1)"));
    // text runs: sanitised colour and font
    assert!(js.contains("color: hexColor(r.color, null), fontFamily: fam ? safeFont(fam) : null"));
    // icons, web URLs, matrix conditional formats, trend lines
    for needle in [
        "function iconKids(",
        "function webUrl(",
        "function trendFits(",
        "function drawTrends(",
        "url: webUrl(o.url)",
        "cellsOf([], false)",
    ] {
        assert!(js.contains(needle), "missing {needle}");
    }
    // a link only ever comes from webUrl (an absolute web address), never opens with an opener
    assert_eq!(js.matches("href: ").count(), 1);
    assert!(js.contains(
        "h('a', { href: c.url, target: '_blank', rel: 'noopener noreferrer', referrerpolicy: 'no-referrer'"
    ));
    assert!(js.contains("return WEB_PROTOCOLS.includes(u.protocol) ? u.href : null;"));
    // icon names are checked before they reach an attribute
    assert!(js.contains("/^[A-Za-z0-9_-]{1,100}$/.test(str(ic.name))"));
}

#[test]
fn renders_subtitle_fonts_dividers_and_slicer_search() {
    let js = script();
    // title and subtitle fonts go through safeFont; divider colour through hexColor, its style
    // from a fixed list and its width clamped
    assert!(js.contains("function fontOf(o, title) {"));
    assert!(js.contains("font: fontOf(sub, false)"));
    assert!(js.contains("divider: { show: dv.show === true, color: hexColor(dv.color, ctx.fluent2 ? FLUENT2_DIVIDER : ctx.grid), width: clamp(num(dv.width, 1), 1, 12)"));
    assert!(js.contains("['dashed', 'dotted'].includes(str(dv.style).toLowerCase())"));
    // a text slicer shows its typed text (a text node, clipped)
    assert!(js.contains("search: Array.from(str(sl.search)).slice(0, 200).join('')"));
}

#[test]
fn slicers_use_the_snapshot_settings() {
    let js = script();
    // header switch, search box, slider ends from the column's domain, relative-date inputs
    assert!(js.contains("(st.headerShow != null ? st.headerShow : !F.titled) && header"));
    assert!(js.contains("if (st.searchBox || st.search) {"));
    assert!(js.contains("own(dom, 'min') && dom.min != null ? dom.min : sorted.length ? sorted[0] : null"));
    assert!(js.contains("isObj(st.range) && own(rg, k) && rg.filter_only !== true"));
    assert!(
        js.contains("Number.isFinite(ro.duration) ? String(Math.round(clamp(ro.duration, -1e9, 1e9))) : '1'")
    );
}

#[test]
fn slicers_and_buttons_follow_the_renderer() {
    // crates/render/src/slicers.rs and bodies.rs, drawn by hand at the renderer's positions
    let js = script();
    let body = function(js, "slicerBody");
    assert!(function(js, "slMode").contains(
        "isObj(st.range) || (numeric && vals.length > 1 && hh >= 60) ? 'between' : hh < 50 ? 'dropdown' : 'list'"
    ));
    for needle in [
        "mode = slMode(st, col, vals, b.h);",
        "slText(P, 9, 13.7, fitText(header, Math.max(b.w - 9, 0), hpx), hpx, p.header);",
        "if (!rc.fmt && /double|decimal|currency/i.test(rc.type)) rc.fmt = '#,0.00';",
        "lower.endsWith(' date') || lower.endsWith(' time') || isDateFmt(rc.fmt)",
        "top = 16.3;",
    ] {
        assert!(body.contains(needle), "slicerBody lacks {needle}");
    }
    let list = function(js, "slList");
    for needle in [
        "bx = 7.7, bs = 13.3, pitch = 19",
        "let y = top + 5.3;",
        "hierarchy ? bx + 43.3 : bx + 22.7",
        "on === 0 ? 0 : on >= vals.length ? 1 : 2",
    ] {
        assert!(list.contains(needle), "slList lacks {needle}");
    }
    assert!(function(js, "slTiles").contains("Math.max(Math.floor((x1 - x0) / 60), 1)"));
    assert!(
        function(js, "slDropdown")
            .contains("x0 = 5.7, y0 = top + slInset(top), bw = Math.max(b.w - 10.7, 20), bh = 26.6")
    );
    let range = function(js, "slRange");
    for needle in [
        "Math.max(need, 72.7)",
        "const ty = top + (top > 0 ? 48 : 46.3);",
        "pRR(P, ha - 2.25, ty - 7.5, 4.5, 15, 2.2, SLC.item)",
    ] {
        assert!(range.contains(needle), "slRange lacks {needle}");
    }
    let rel = function(js, "slRelative");
    assert!(rel.contains("[x0 + total * 0.51, total * 0.49, period, true]"));
    assert!(rel.contains("if (y1 + 12 <= b.h && (!set || covered))"));
    assert!(function(js, "periodWord").contains("SL_PERIOD_ONE"));
    assert!(function(js, "newListSlicer").contains("radio = st.single !== false, pitch = 34, d = 16"));
    assert!(function(js, "buttonSlicer").contains("Math.max(Math.floor((b.w + gap) / 100), 1)"));
    assert!(function(js, "textSlicer").contains("w.enter + ' ' + name"));
    // words in the UI language: the snapshot's strings first, then fr / en
    assert!(function(js, "slWords").contains("typeof st[k] === 'string' && st[k] ? clip(st[k], 200)"));
    // buttons: the format's fill and text, icon beside the text; Desktop's blank button otherwise
    let b = function(js, "buttonBody");
    for needle in [
        "obj(fo.button_fill)",
        "Math.min(box.h * 0.6, Math.max(px * 1.2, size * 1.1))",
        "size * 0.4",
        "str(b.icon_placement) === 'right'",
    ] {
        assert!(b.contains(needle), "buttonBody lacks {needle}");
    }
    assert!(function(js, "buttonFallback").contains("'#666666', 2"));
    assert!(js.contains("body = isObj(v.button) ? buttonBody(v, box, ctx) : buttonFallback(v, box, ctx);"));
    // the empty-visual prompt sits where the renderer puts it in the visual
    assert!(function(js, "blankVisual").contains("tx(34 - ox, 22 - oy "));
}

/// G64: a what-if parameter's slicer (`mode: single`) is drawn as the renderer's single-value
/// slider (value box, track, one handle), not as a list; with interactions on, its track is a
/// keyboard slider and its value box takes a typed value, both sending `slicer_set`.
#[test]
fn the_what_if_slicer_is_a_keyboard_slider() {
    let js = script();
    assert!(function(js, "slicerBody").contains("else if (mode === 'single') {"));
    let s = function(js, "slSingle");
    for needle in [
        // the renderer's positions (slicers.rs `single`)
        "Math.min(Math.max(tw(text, px) + 16, 72.7), Math.max(b.w - 18, 10))",
        "const ty = top + (top > 0 ? 48 : 46.3);",
        "const xa = 8.3, xb = Math.max(b.w - 10, 9), span = xb - xa;",
        "svg('rect', { y: rd(ty - 7.5), width: 4.5, height: 15, rx: 2.2, fill: SLC.item })",
        // the selected value, else the default, else the smallest
        "picked != null ? picked : finite(st.def) ? st.def : vals.length ? vals[0] : null",
        // an accessible slider: role, value range and text, keys, focus kept across redraws
        "role: 'slider'",
        "aria-valuetext",
        "ArrowLeft: i - 1",
        "Home: 0, End: vals.length - 1",
        "if (SL_FOCUS === key) requestAnimationFrame(",
        // one value sent, as the app's slider does
        "A.send('slicer_set', { values: [x] })",
        // a typed value off the ends or between two steps is refused with its reason
        "else if (x < lo0 || x > hi0) why =",
        "if (why) { ixMsg('✕ ' + why); return; }",
    ] {
        assert!(s.contains(needle), "slSingle lacks {needle}");
    }
    assert!(function(js, "slState").contains("def: sl.default"));
    assert!(PAGE.contains(".tl .slh:focus-visible { outline: 2px solid var(--accent);"));
}

#[test]
fn column_formats_follow_the_renderer() {
    // crates/render/src/data.rs and fmt.rs: column format strings on columns and their implicit
    // measures (not counts), two decimals for decimal columns, named date formats
    let js = script();
    assert!(js.contains("if (str(o.format_string)) colFmts.set("));
    let fc = function(js, "fieldCol");
    assert!(fc.contains(
        "kind === 'column' || (kind === 'aggregation' && !/count/i.test(fn)) ? str(ctx.colFmts.get("
    ));
    assert!(function(js, "dataCol").contains("engineAggName(x) === name"));
    assert!(function(js, "fmtValU").contains("/double/i.test(col.type)) s = numText(ctx, n, 2, 2, true);"));
    let nd = function(js, "namedDate");
    assert!(nd.contains("netDate(dt, p[0], ctx) + ' ' + netDate(dt, p[2], ctx)"));
    assert!(function(js, "fmtCell").contains("namedDate(d, col.fmt, ctx)"));
    // the culture patterns come from bicraft-locale's data (en-US and fr-FR checked here)
    assert!(js.contains(r#"'en-US': ["M/d/yyyy", "dddd', 'MMMM' 'd', 'yyyy", "h:mm:ss' 'tt""#));
    assert!(js.contains(r#"'fr-FR': ["dd/MM/yyyy", "dddd' 'd' 'MMMM' 'yyyy", "HH:mm:ss""#));
    // the KPI goal keeps its own column's format
    assert!(function(js, "kpiChart").contains("fmtVal(goal, gcol, ctx, !gcol.fmt)"));
}

#[test]
fn numbers_and_chart_text_follow_desktop() {
    let js = script();
    // Desktop 2.158 (and the PNG renderer's fmt.rs): the culture gives only the separators;
    // display units stay K/M/bn/T, `%` sits where the format string puts it, no Intl percent
    assert!(js.contains("const UNITS = ['K', 'M', 'bn', 'T'];"));
    assert!(!js.contains("style: 'percent', maximumFractionDigits"));
    assert!(
        js.contains("numText(ctx, n * 100, min, max, p ? p.group : true) + (p && p.pctSp ? NB : '') + '%'")
    );
    assert!(js.contains(r".replace(/[\u202f\u2009]/g, NB)"));
    assert!(js.contains("return n > 0 && s && p.plus ? '+' + s : s;"));
    // auto axis units past 2 000 (K) and 100 000 (M)
    assert!(js.contains(": m >= 1e11 ? 4 : m >= 1e8 ? 3 : m >= 1e5 ? 2 : m > 2e3 ? 1 : 0;"));
    // date values of a measure with a date format string
    assert!(js.contains("function isDateFmt(") && js.contains("function vbDate("));
    assert!(js.contains("const t = ok && isDateFmt(col.fmt) ? vbDate(d, str(col.fmt), ctx) : null;"));
    // chart text at 9 pt (8 pt classic) whatever the theme says; tables keep the label size
    assert!(js.contains("chartPx: (classic ? 8 : 9) * PT,"));
    assert!(js.contains("'font-size': rd(ctx.chartPx)"));
    assert!(js.contains("const px = lay.fontPt != null ? lay.fontPt * PT : ctx.px"));
    // category labels: gap of 0.4 font sizes, 90° below 1.9 font sizes (continuous axes label
    // their ticks instead)
    assert!(js.contains("fitW = step - px * 0.4;"));
    assert!(!js.contains("mode: 'skip'"));
    assert!(js.contains("const deg = w < px * 1.9 || F.x.upright ? 90 : 35"));
}

/// The body of the page's function `name` (from its declaration to the next top-level `}`).
fn function(js: &str, name: &str) -> String {
    let start = js
        .find(&format!("\nfunction {name}("))
        .unwrap_or_else(|| panic!("no function {name}"));
    let body = &js[start + 1..];
    let end = body.find("\n}\n").unwrap_or_else(|| panic!("{name} has no end"));
    body[..end + 2].to_string()
}

#[test]
fn value_axes_follow_the_renderer() {
    // crates/render/src/axes.rs `scale`: d3 nice domain with 3, 5 or 8 intervals by axis length,
    // d3 v4 increments for 2, 3 or 5 intervals, the axis' own start and end, log axes apart
    let js = script();
    let scale = function(js, "axisScale");
    for needle in [
        "if (ax && ax.log) return valueScale(lo, hi, 4, ax);",
        "const m = vertical ? (len < 150 ? 3 : len < 300 ? 5 : 8) : (len < 300 ? 3 : len < 500 ? 5 : 8);",
        "const sd = d3Step(hi - lo, m);",
        "const a = ax && ax.min != null ? lo : Math.floor(lo / sd + 1e-9) * sd;",
        "let b = ax && (ax.max != null || ax.min != null) ? hi : Math.ceil(hi / sd - 1e-9) * sd;",
        "const st = Math.max(m < 4 ? d3Step(b - a, 2) : d3Increment(b - a, m < 6 ? 3 : 5), sd);",
    ] {
        assert!(scale.contains(needle), "axisScale lacks {needle}");
    }
    let step = function(js, "d3Step");
    assert!(step.contains(
        "if (err <= 0.15) step *= 10; else if (err <= 0.35) step *= 5; else if (err <= 0.75) step *= 2;"
    ));
    let inc = function(js, "d3Increment");
    assert!(inc.contains("e >= Math.sqrt(50) ? 10 : e >= Math.sqrt(10) ? 5 : e >= Math.SQRT2 ? 2 : 1"));
    // every cartesian chart takes its ticks from the plot length, none from a tick count
    for chart in ["barChart", "lineChart", "waterfallChart"] {
        let f = function(js, chart);
        assert!(f.contains("axisScale("), "{chart} does not use axisScale");
        assert!(
            !f.contains("valueScale(") && !f.contains("niceTicks("),
            "{chart} uses its own ticks"
        );
    }
    // bands: d3 rangeBands with a 0.4 outer padding, Desktop's minimum category width and scroll
    // bar; Fluent 2 shows every category that fits, the classic theme one fewer
    assert!(js.contains("const OUTER_PAD = 0.4, INNER_PAD = 0.2, BAR_SLOT = 0.966, MIN_CATEGORY = 20, MAX_MARGIN = 0.25, SCROLL = 9;"));
    assert!(function(js, "mkBands").contains("Math.floor(len / minW - pad) - 1"));
}

#[test]
fn data_labels_follow_the_renderer() {
    // crates/render/src/axes.rs `label_text` / fmt.rs `fmt_label`: auto labels take the value
    // axis' unit with two decimals (one in thousands); `labels.display_units` / `precision` and per-series
    // `series_labels` win; 100 % charts write shares with two decimals ("19,60%")
    let js = script();
    let text = function(js, "labelText");
    assert!(
        text.contains("return unit > 1 ? fmtLabel(x, col, ctx, unit, unit === 1e3 ? 1 : 2) : fmtLabel(x, col, ctx, 1, null);")
    );
    assert!(function(js, "labelStyles").contains("e.column === se.j"));
    let bar = function(js, "barChart");
    assert!(bar.contains(
        "const p = st.precision != null ? st.precision : 2; return pctText(ctx, val(j, i) || 0, p, p);"
    ));
    // positions: outside end by default (inside centre when stacked), inside, base, centre
    assert!(bar.contains("autoPos = o.stacked ? 'inCenter' : 'out'"));
    for pos in [
        "insideend: 'inEnd'",
        "insidecenter: 'inCenter'",
        "insidebase: 'inBase'",
        "outsideend: 'out'",
    ] {
        assert!(js.contains(pos), "label position {pos}");
    }
    // inside labels take the report's colour, else the background's, as Desktop; backgrounds are drawn behind the text
    assert!(js.contains("const insideColor = (st, ctx) => st.color || ctx.bg;"));
    assert!(
        function(js, "drawLabels").contains("labelBox(")
            && function(js, "labelBox").contains("rx: 3, fill: bg.c")
    );
    // line labels sit 9 px over their point (plus half the marker, and what a larger text asks)
    let line = function(js, "lineChart");
    assert!(
        line.contains("off = 9 + (lpx - px) / 2") && line.contains("y: Y(x) - off - (ls.marker || 0) * 0.5")
    );
}

#[test]
fn date_axes_read_as_months() {
    // first-of-month dates of a categorical date axis read "Jan 2025" (the culture's month names)
    let js = script();
    let cd = function(js, "chartData");
    assert!(cd.contains("const monthCat = ci >= 0 && /date|time/i.test(cols[ci].type);"));
    assert!(
        function(js, "catText")
            .contains("mo && mo[3] === '01' ? monthName(clamp(+mo[2] - 1, 0, 11), ctx) + ' ' + mo[1]")
    );
}

#[test]
fn continuous_axes_follow_the_renderer() {
    // crates/render/src/timeaxis.rs: a single date or number category column is continuous
    // unless set Categorical; a number level of a drill hierarchy stays categorical
    let js = script();
    let vals = function(js, "contValues");
    for needle in [
        "if (F.x.cont === false || cd.ci < 0 || cd.raw.length < 2 || cols.filter(c => c.rc === 'cat').length > 1) return null;",
        "if (drill || col.kind !== 'column' || !NUM_T.test(col.type)) return null;",
    ] {
        assert!(vals.contains(needle), "contValues lacks {needle}");
    }
    // start / end widen the axis and drop the categories outside it
    let ax = function(js, "contAxis");
    assert!(ax.contains(
        "const keep = v.t.map(x => (a == null || x >= a - 1e-9) && (b == null || x <= b + 1e-9));"
    ));
    assert!(
        ax.contains("const lo = a != null ? Math.min(a, d0) : d0, hi = b != null ? Math.max(b, d1) : d1;")
    );
    assert!(js.contains("minDate: dateBound(a.min), maxDate: dateBound(a.max) };"));
    // columns as wide as the smallest gap less the inner padding, each at its value
    assert!(function(js, "contScale").contains("(ca.hi - ca.lo + k * ca.gap)"));
    // ticks: the finest round step (dates: minutes to years; numbers: 1, 2, 5 × 10^n, whole
    // numbers at least 1) whose labels keep their room
    let ticks = function(js, "contTicks");
    assert!(ticks.contains("for (const m of [1, 2, 5])"));
    assert!(ticks.contains(
        "if ((ca.int && step < 1) || span / step > MAX_TICKS || !Number.isFinite(step)) continue;"
    ));
    assert!(ticks.contains("if (dd < ca.gap * 0.9 || (b0 - a0) / dd > MAX_TICKS) continue;"));
    // the charts place categories at their values; lines join them in value order
    let line = function(js, "lineChart");
    assert!(
        line.contains("const X = i => cont ? l + tm[0] + (ca.at(i) - ca.lo) * tm[1] : l + bands.mid(i);")
    );
    assert!(line.contains("for (const i of order) {"));
    let bar = function(js, "barChart");
    assert!(bar.contains(
        "bands = ca ? contBands(ca, r - l, ip) : scrolledBands(edge ? edgeBands(n, r - l, ip, minw) : mkBands(n, r - l, ip, minw, ctx.fluent2));"
    ));
    assert!(bar.contains(
        "const bands = ca ? contBands(ca, bb - t0, ip) : scrolledBands(mkBands(n, bb - t0, ip, minw, ctx.fluent2))"
    ));
    for chart in ["barChart", "lineChart"] {
        assert!(
            function(js, chart).contains("contAxis(cd, ds.cols, F, v && v.drill)"),
            "{chart}"
        );
    }
    assert!(!js.contains("function dateBands("));
}

#[test]
fn visual_font_sizes_reach_every_cartesian_chart() {
    let js = script();
    // horizontal bars: categories in the x axis' size, cut to a quarter of the width, never
    // wrapped nor turned; values in the y axis' size
    let bar = function(js, "barChart");
    assert!(bar.contains("const px = ctx.chartPx, cpx = F.x.px || px, vpx = F.y.px || px;"));
    assert!(bar.contains("box.w * (F.x.maxMargin != null ? F.x.maxMargin : MAX_MARGIN)"));
    assert!(bar.contains("fitText(cd.cats[i] || '', Math.max(cw - 4, cpx), cpx)"));
    let wf = function(js, "waterfallChart");
    assert!(wf.contains("const vpx = F.y.px || px, cpx = F.x.px || px"));
    assert!(wf.contains("catLabels(names, bands.step, cpx, ch, F)"));
    let sc = function(js, "scatterChart");
    assert!(sc.contains("const xpx = F.x.px || px, ypx = F.y.px || px"));
    // text is measured in the report font, like the renderer measures its fonts
    assert!(function(js, "tw").contains("TW_CTX.measureText("));
}

#[test]
fn ampm_uses_the_culture_designators() {
    // the `AMPM` token prints the culture's designators (empty in 24-hour cultures); the page's
    // table must list exactly bicraft-locale's cultures and designators
    let js = script();
    assert!(function(js, "vbDate").contains("out += ampmOf(ctx.culture)[pm ? 1 : 0];"));
    let start = js.find("const AMPM = {\n").expect("AMPM table") + "const AMPM = {\n".len();
    let table = &js[start..start + js[start..].find("\n};").expect("table end")];
    let page: Vec<(String, String, String)> = table
        .split("], ")
        .flat_map(|e| e.split("],\n"))
        .map(|e| {
            let parts: Vec<&str> = e.split('\'').collect();
            let unescape = |s: &str| s.replace("\\u202f", "\u{202f}");
            (parts[1].to_string(), unescape(parts[3]), unescape(parts[5]))
        })
        .collect();
    let data = include_str!("../../locale/src/data.rs");
    let mut locale = Vec::new();
    let mut name = None;
    let mut am = None;
    for line in data.lines().map(str::trim) {
        let val = |l: &str, key: &str| {
            l.strip_prefix(key)
                .and_then(|r| r.strip_suffix("\","))
                .map(|r| r.replace("\\u{202f}", "\u{202f}"))
        };
        if let Some(n) = val(line, "name: \"") {
            name = Some(n);
            am = None;
        } else if let (Some(_), Some(a)) = (&name, val(line, "am: \"")) {
            am = Some(a);
        } else if let (Some(n), Some(a), Some(p)) = (&name, &am, val(line, "pm: \"")) {
            locale.push((n.clone(), a.clone(), p));
            name = None;
        }
    }
    assert!(locale.len() > 50, "parsed {} cultures", locale.len());
    assert_eq!(page, locale);
}

#[test]
fn date_patterns_match_bicraft_locale() {
    // the page's DPAT table copies bicraft-locale's short date, long date and long time per
    // culture (its last two columns are the fixed Medium Date / Medium Time patterns); it must
    // list exactly the same cultures and patterns
    let js = script();
    let start = js.find("const DPAT = {\n").expect("DPAT table") + "const DPAT = {\n".len();
    let table = &js[start..start + js[start..].find("\n};").expect("table end")];
    let unescape = |s: &str| s.replace("\\u202f", "\u{202f}").replace("\\u{202f}", "\u{202f}");
    let page: Vec<[String; 4]> = table
        .lines()
        .map(|line| {
            let (name, rest) = line.trim().split_once("': [").expect("entry");
            let pats: Vec<String> = rest
                .trim_end_matches("],")
                .trim_end_matches(']')
                .split("\", \"")
                .map(|p| unescape(p.trim_matches('"')))
                .collect();
            assert_eq!(pats.len(), 5, "{line}");
            [
                name.trim_start_matches('\'').to_string(),
                pats[0].clone(),
                pats[1].clone(),
                pats[2].clone(),
            ]
        })
        .collect();
    let data = include_str!("../../locale/src/data.rs");
    let mut locale = Vec::new();
    let mut cur: Option<[String; 4]> = None;
    for line in data.lines().map(str::trim) {
        let val = |key: &str| {
            line.strip_prefix(key)
                .and_then(|r| r.strip_suffix("\","))
                .map(|r| unescape(&r.replace("\\\"", "\"")))
        };
        if let Some(n) = val("name: \"") {
            cur = Some([n, String::new(), String::new(), String::new()]);
        } else if let Some(c) = cur.as_mut() {
            for (i, key) in ["short_date: \"", "long_date: \"", "long_time: \""]
                .iter()
                .enumerate()
            {
                if let Some(v) = val(key) {
                    c[i + 1] = v;
                    if i == 2 {
                        locale.extend(cur.take());
                    }
                    break;
                }
            }
        }
    }
    assert!(locale.len() > 50, "parsed {} cultures", locale.len());
    assert_eq!(page, locale);
}

#[test]
fn classic_look_follows_the_renderer() {
    // crates/render/src/data.rs / lib.rs: a report without a theme gets Desktop's classic
    // palette, light grey regular 12 px titles, #777 text, #EAEAEA gridlines, 5 px chart padding
    // and the plot 4 px under the title
    let js = script();
    assert!(js.contains("const CLASSIC_COLORS = ['#01b8aa', '#374649', '#fd625e', '#f2c80f',"));
    assert!(js.contains("const CLASSIC_TITLE = '#c8c8c8', CLASSIC_TITLE_PX = 12"));
    let ctx = function(js, "renderCtx");
    assert!(ctx.contains("colors.length ? colors : !themed ? CLASSIC_COLORS : DEFAULT_COLORS"));
    assert!(
        ctx.contains("muted: cls2 || (classic ? '#777777'")
            && ctx.contains("grid: light || (classic ? '#eaeaea'")
    );
    // a custom theme without a base theme keeps the classic look under its colours
    assert!(ctx.contains("classic = !themed || t.classic === true;"));
    let fmt = function(js, "baseFormat");
    assert!(fmt.contains(": ctx.classic ? CLASSIC_TITLE_PX : 14,"));
    assert!(fmt.contains("{ fontWeight: 400 }"));
    let b = function(js, "buildRendered");
    assert!(b.contains("CHARTS.has(kind) ? (ctx.classic ? 5 : 8)"));
    assert!(b.contains("Math.round(F.title.size * 1.42)"));
    assert!(b.contains("top + (ctx.classic && CHARTS.has(kind) ? 4 : 8)"));
    assert!(b.contains("clamp(num(PD[k], 0), 0, 200)"));
}

#[test]
fn part_charts_follow_the_renderer() {
    // crates/render/src/parts.rs: 12 px DIN labels (Segoe UI standing in at 0.92), Desktop's
    // radius, label styles, inside / outside labels, funnel rates and treemap squarify
    let js = script();
    assert!(
        PAGE.contains("@font-face { font-family: \"pbc-din\"; src: local(\"Segoe UI\"); size-adjust: 92%; }")
    );
    assert!(js.contains("const LABEL_PX = 12, DIN_STAND_IN = 0.92;"));
    assert!(js.contains("fam = attr('font-family')") && js.contains("fontFamily: fam,"));
    let pie = function(js, "pieChart");
    for needle in [
        "2 + 1 / (1 + Math.exp(-5 * (vh / Math.max(vw, 1) - 1)))",
        "/ denom * 0.8",
        "pie.inner_radius / 100",
        "F.legend.show === true && legendFits(F, ctx, box) ? placeLegend(",
        "(ctx.classic ? '' : 'Category, percent of total')",
        "['inside', 'insidecenter', 'preferinside']",
        "cy + si * r * 1.13",
        "p2[0] + dir * 13",
        "lineC = ctx.classic ? '#666666' : ctx.muted",
    ] {
        assert!(pie.contains(needle), "pieChart lacks {needle}");
    }
    let st = function(js, "sliceParts");
    assert!(st.contains(
        "case 'category, data value, percent of total': return [x.name, val() + ' (' + pct() + ')'];"
    ));
    let fun = function(js, "funnelChart");
    for needle in [
        "Math.max(vh / (n + 2), 22.7)",
        "gh = band * FUNNEL_BAR",
        "pctText(ctx, last / first, 0, 1)",
        "x0 + (wAll + w) / 2 + 8",
    ] {
        assert!(fun.contains(needle), "funnelChart lacks {needle}");
    }
    assert!(function(js, "treemapChart").contains("squarify("));
    assert!(function(js, "squarify").contains("const phi = 0.5 * (1 + Math.sqrt(5))"));
}

#[test]
fn small_multiples_reindex_series_settings() {
    // a panel drops the split column: per-series labels and lines move down with their columns
    let sm = function(script(), "panelFormat");
    assert!(sm.contains("filter(e => isObj(e) && e.column !== ci).map(e => Number.isInteger(e.column) ? Object.assign({}, e, { column: at(e.column) }) : e)"));
    assert!(
        sm.contains("series_labels: reCol(F.raw.series_labels), series_lines: reCol(F.raw.series_lines)")
    );
}

#[test]
fn cards_gauges_and_kpis_follow_the_renderer() {
    // crates/render/src/bodies.rs and parts.rs, drawn by hand (plane + baseline-placed text)
    let js = script();
    let card = function(js, "cardBody");
    assert!(
        card.contains("clamp(Math.min((box.h - (showL ? lpx * 1.5 : 0)) * 0.78, box.w * 0.92 / per), 6, 36)")
    );
    assert!(card.contains("dinFace(ctx)"));
    let tile = function(js, "cardTile");
    for needle in [
        "inset = ctx.fluent2 ? FLUENT2_TILE.inset : 13.3, inner = Math.max(w - 2 * inset, 4)",
        "const gap = ctx.classic ? 8 : 2;",
        "top + 1.33 * first + gap + 1.06 * second",
    ] {
        assert!(tile.contains(needle), "cardTile lacks {needle}");
    }
    let nc = function(js, "cardNewBody");
    for needle in [
        "lpx: pt(lo, ctx.classic ? 24 : FLUENT2_TILE.label), vpx: pt(vo, ctx.classic ? 24 : ctx.fluent2 ? FLUENT2_TILE.value : 28 * PT)",
        "Math.sqrt(rowAspect * colAspect) >= 1.5",
        "top = 21.7, area = Math.max(box.h - 42, 8)",
        "if (ab.show !== true) return;",
        "const sub = plane(tW, rh, x, y);",
    ] {
        assert!(nc.contains(needle), "cardNewBody lacks {needle}");
    }
    let mr = function(js, "multiRowBody");
    assert!(mr.contains("head + (itemRows - 1) * 41.3 + 16 + 40.7"));
    let g = function(js, "gaugeChart");
    for needle in [
        "const inner = R - R * 0.3",
        "Math.min(vh - lift(R) - 6, half - 30)",
        "pct && value >= 0 && value <= 1 && lo < 1) hi = 1;",
        "inner * 1.8 / per), 6, 120)",
        "cy + 13.3",
    ] {
        assert!(g.contains(needle), "gaugeChart lacks {needle}");
    }
    assert!(function(js, "gaugeNum").contains("Math.floor(clamp(o.precision, 0, 10)) : 0"));
    let k = function(js, "kpiChart");
    for needle in [
        "Math.min(box.h * 0.19, box.w * 0.8 / per)",
        "const gcol = cellCol(goalRow, gi, ds.cols[gi]) || se.col;",
        "toLowerCase() === 'en'",
    ] {
        assert!(k.contains(needle), "kpiChart lacks {needle}");
    }
    // 'goal' comes from the snapshot's UI strings
    assert!(js.contains("'increase', 'decrease', 'goal'"));
    // text: the baseline placed from Chrome's measured offset, central = 0.414 em under y
    assert!(js.contains("const SEGOE_MID = 0.414;"));
    assert!(js.contains("const snapBase = yb => Math.round(yb + 0.2);"));
    assert!(function(js, "liftText").contains("snapBase(yb) - baseOff(px, wt, fam || TW_FONT)"));
    // the canvas border sits outside the page (no 1 px shift and squeeze of every visual)
    assert!(PAGE.contains("position: relative; box-sizing: content-box;"));
}

#[test]
fn grids_follow_the_renderer() {
    // crates/render/src/tables.rs: row heights, sort room, natural widths, scrolling, totals
    let js = script();
    let g = function(js, "gridTable");
    for needle in [
        "line = p => Math.round(p * 1.36)",
        "line(px) + 2 * lay.rowPad + rule",
        "Math.round(Math.round(hpx * 1.6) * 1.4)",
        "(arrowRoom ? SORT_ROOM : 0)",
        "return Math.min(m, px * 30) + pad * 2 + 1;",
        "nRows > fitN && (classic || fluent || lay.rowPad != null)",
        "clamp(Math.ceil(room / rowH), 0, 201)",
        "Math.max(box.w - (classic || fluent ? THUMB_W : SCROLL_W), 1)",
        "thumbLen(gridH, room, Math.max(nRows * rowH, 1))",
        "if (c.bar) pRect(P, x + w * c.bar.from",
    ] {
        assert!(g.contains(needle), "gridTable lacks {needle}");
    }
    let t = function(js, "tableBody");
    assert!(t.contains("ds.totals.some(x => x != null)") && t.contains("lay.rows = ds.totalRows;"));
    let m = function(js, "matrixBody");
    for needle in [
        "for (const l of arr(ds.subtotals)) {",
        "opt.bottom && rowSub(p.length)",
        "ds.rowLevels != null ? ds.rowLevels : nr",
        "if (colSub(0) && vI.length && (engine || (ckN > 1 && anyAdd)))",
    ] {
        assert!(m.contains(needle), "matrixBody lacks {needle}");
    }
    // the dataset carries the engine's totals, subtotal levels, displayed depth and row count
    let d = function(js, "dataset");
    assert!(
        d.contains("const totals = Array.isArray(d.totals)") && d.contains("rowLevels: nat(d.row_levels)")
    );
    assert!(d.contains("Math.min(d.total_rows, 2e9)"));
}

#[test]
fn expanded_matrices_follow_the_renderer() {
    // crates/render/src/tables.rs `matrix_body`: member-by-member expansion, header rows per
    // column level, per-level subtotals and labels, bottom subtotals, bold upper levels
    let js = script();
    let d = function(js, "dataset");
    for needle in [
        "rowExp: expansionOf(d.row_expansion), colExp: expansionOf(d.column_expansion)",
        "rowLevelTotals: levelTotals(d.row_level_totals), colLevelTotals: levelTotals(d.column_level_totals)",
    ] {
        assert!(d.contains(needle), "dataset lacks {needle}");
    }
    // a member is expanded when its level is open XOR its path is toggled
    assert!(js.contains(
        "const expandedIn = (e, p, n) => p.length > 0 && p.length < n && (e.open[p.length - 1] === true) !== e.toggled.has(pathKey(p.map(x => typeof x === 'bigint' ? Number(x) : x)));"
    ));
    let m = function(js, "matrixBody");
    for needle in [
        "const rowOpen = p => ds.rowExp ? expandedIn(ds.rowExp, p, nr) : p.length > 0 && p.length < uniformR;",
        "const colOpen = p => !!ds.colExp && expandedIn(ds.colExp, p, nc);",
        "l[d] && l[d].label != null ? l[d].label : all != null ? all : word",
        "rowLabel: lbl('row_subtotals_label'), colLabel: lbl('column_subtotals_label')",
        "if (colSub(p.length) && vI.length) stack.push([p, true]);",
        "const topN = !nc ? 0 : nV > 1 ? depthL : Math.max(depthL - 1, 0);",
        "if (last === key) row[row.length - 1].span += nV; else row.push({ t: tx, span: nV, bold });",
        "if (opt.bottom && rowSub(p.length)) stack.push([p, true]);",
        "{ t: rowLabel(d), bold: true, ind: d }",
        "const bold = d < deepest",
        "const filled = kind === 'shut' || (!opt.bottom && rowSub(d));",
        "filled ? cellsOf(p, bold) : blankCells()",
        "nr && rowSub(0) && (engine || (nTop > 1 && anyAdd))",
        "const grid = gridTable(box, ctx, heads, body, total, tops, true, lay);",
    ] {
        assert!(m.contains(needle), "matrixBody lacks {needle}");
    }
    // several header rows; a 10 px indent per level at any font size
    assert!(js.contains("const STEP_INDENT = 10;"));
    let g = function(js, "gridTable");
    for needle in [
        "const tops = rowH * top.length,",
        "for (const tr of top) {",
        "leftPad = pad + (c.ind || 0) * STEP_INDENT",
        "(c.ind || 0) * STEP_INDENT);",
        "tw(c.t, hpx, c.bold ? 700 : headW)",
    ] {
        assert!(g.contains(needle), "gridTable lacks {needle}");
    }
}

#[test]
fn matrix_plus_minus_buttons_follow_the_renderer() {
    // crates/render/src/tables.rs: the row headers' +/- icons (rowHeaders.showExpandCollapseButtons)
    // on a member with children, or of the deepest level shown when the hierarchy goes deeper;
    // each sends matrix_expand / matrix_collapse and has a screen-reader label
    let js = script();
    let m = function(js, "matrixBody");
    for needle in [
        "function matrixBody(ds, box, F, ctx, v) {",
        "const btns = t.expand_buttons === true, moreLevels = dr.matrix === true && str(dr.role).toLowerCase() === 'rows' && dr.can_down === true;",
        "if (btns && (d < nr || (d === nr && moreLevels))) row[0].btn = { open: kind === 'open', path: p.map(inDigits),",
        "const MAX_MATRIX_ROWS = 2000, MAX_MATRIX_COLUMNS = 60, MAX_MATRIX_LEVELS = 8;",
    ] {
        assert!(
            m.contains(needle) || js.contains(needle),
            "matrixBody lacks {needle}"
        );
    }
    let b = function(js, "matrixButton");
    for needle in [
        "action: c.btn.open ? 'matrix_collapse' : 'matrix_expand', page: IXB.pk, visual: IXB.name, path: c.btn.path",
        "r.setAttribute('role', 'button'); r.setAttribute('aria-label', (c.btn.open ? T('Réduire', 'Collapse') : T('Développer', 'Expand'))",
        "if (!c.btn.open) pRect(",
    ] {
        assert!(b.contains(needle), "matrixButton lacks {needle}");
    }
    let g = function(js, "gridTable");
    assert!(g.contains(
        "(c.btn ? matrixButton(P, c, x + pad + (c.ind || 0) * STEP_INDENT, y, hh, px, color) : 0)"
    ));
    assert!(g.contains("(c.btn ? px * 1.3 : 0)"));
}

#[test]
fn drill_header_icons_follow_the_app() {
    // crates/ui/src/drill.rs: a drillable visual's header icons (drill up, drill mode, go to the
    // next level, expand all down one level) send the app's view.interact actions, are buttons
    // a keyboard reaches with a screen-reader label, greyed from the snapshot's drill state
    let js = script();
    let d = function(js, "drillHead");
    for needle in [
        "const on = action === 'drill_mode' && dr.mode === true, enabled = !can || dr[can] === true",
        "h('button', { type: 'button', class: 'dhb', title: label, 'aria-label': label, 'aria-pressed': action === 'drill_mode' && !sel ? String(on) : null, disabled: enabled ? null : ''",
        "return Object.assign({ action: send, page: pk, visual: name }, role ? { role } : {});",
        "if (e.key === 'Enter' || e.key === ' ') e.stopPropagation();",
        "b.focus();",
    ] {
        assert!(d.contains(needle), "drillHead lacks {needle}");
    }
    for (action, can) in [
        ("drill_up", "'can_up'"),
        ("drill_mode", "null"),
        ("drill_next", "'can_next'"),
        ("drill_expand", "'can_expand'"),
    ] {
        assert!(
            js.contains(&format!("['{action}', {can}, [")),
            "no header icon for {action}"
        );
    }
    let labels = function(js, "drillLabel");
    for label in [
        "'Drill up'",
        "'Turn drill mode on'",
        "'Go to the next level'",
        "'Expand all down one level'",
    ] {
        assert!(labels.contains(label), "no label {label}");
    }
    // shown on hover and on keyboard focus, only to a reader of a drillable visual
    assert!(js.contains("if (ixOn() && isObj(v.drill)) box.append(drillHead(v, pk));"));
    assert!(PAGE.contains(".vis:hover > .dh, .vis:focus-within > .dh { opacity: 1; pointer-events: auto; }"));
}

#[test]
fn the_header_drills_the_selection_and_a_matrix_chooses_rows_or_columns() {
    // crates/ui/src/drill.rs `header`: drill mode off and one point selected, the drill-mode icon
    // sends drill_down without a point (the engine drills the selected point); a matrix with
    // hierarchies on Rows and Columns (the snapshot's drill.roles) has a "Drill on" button whose
    // role every icon sends
    let js = script();
    let d = function(js, "drillHead");
    for needle in [
        "const sel = dr.mode !== true && dr.can_down === true && oneSelected(v) != null;",
        "const send = action === 'drill_mode' && sel ? 'drill_down' : action;",
        "'Drill down on the selected point'",
        "T('Explorer sur', 'Drill on')",
        "DRILL_ROLE.set(pk + '/' + name, nextRole(v, role));",
    ] {
        assert!(d.contains(needle), "drillHead lacks {needle}");
    }
    let on = function(js, "drillOn");
    assert!(on.contains("const d = obj(v.drill), roles = arr(d.roles).filter(isObj);"));
    assert!(on.contains("return { role: str(r.role), dr: Object.assign({}, d, r) };"));
    assert!(function(js, "oneSelected").contains("pts.length === 1"));
    // the header leaves room for the More options (⋯) button at the right
    assert!(PAGE.contains(".dh { position: absolute; top: 2px; right: 30px;"));
}

#[test]
fn a_data_points_menu_follows_the_app() {
    // crates/ui/src/drill.rs `menu`: right-click (or Shift+F10 / the context-menu key on a
    // focused visual, for its selected point) opens Drill down, Drill up, Show next level, Expand
    // to next level, a matrix's Expand / Collapse, Drill through to each page the point reaches,
    // Show as a table and See records, each a view.interact action
    let js = script();
    let m = function(js, "ctxMenu");
    for needle in [
        "action: 'drill_down', point",
        "action: 'drill_up'",
        "action: 'drill_next'",
        "action: 'drill_expand'",
        "['matrix_expand', T('Développer', 'Expand')], ['matrix_collapse', T('Réduire', 'Collapse')]",
        "Object.assign({ action, path }, base)",
        "Object.assign({ action, level }, base)",
        "Object.assign({ action, all: true }, base)",
        "action: 'drillthrough', point, target: t.page",
        "other ? { report: t.report } : {}",
        "action: 'show_table'",
        "action: 'records', point",
        "role: 'menuitem', tabindex: '-1'",
        "'aria-disabled': ok ? null : 'true'",
        "role: 'menu', 'aria-label'",
        "if (first) first.focus();",
    ] {
        assert!(m.contains(needle), "ctxMenu lacks {needle}");
    }
    // the drillthrough pages are those the point holds a field of, as the app filters them
    assert!(m.contains("filter(t => arr(t.columns).some(c => cs.includes(c)))"));
    // the keyboard: arrows, Home, End, Escape back to the visual
    let k = function(js, "ctxKeys");
    for key in ["'ArrowDown'", "'ArrowUp'", "'Home'", "'End'", "'Escape'"] {
        assert!(k.contains(key), "ctxKeys lacks {key}");
    }
    assert!(
        js.contains("if (!(e.key === 'ContextMenu' || (e.shiftKey && e.key === 'F10')) || !ixOn()) return;")
    );
    assert!(js.contains("document.activeElement.ixPoint || oneSelected(v), null, box);"));
    // a point's hit carries its point; a matrix member's +/- its path
    assert!(function(js, "ptAct").contains("act.ixPoint = { page: pk, visual: name, point: wide };"));
    assert!(function(js, "matrixButton").contains("go.ixPath = c.btn.path;"));
    // a cross-report drillthrough: followed by `view`, else a message naming the report
    let dt = function(js, "drillThrough");
    assert!(dt.contains("isObj(res.followed)"));
    assert!(dt.contains("'This viewer shows one report: open '"));
    // See records: a labelled modal dialog, Escape closes it
    let rec = function(js, "seeRecords");
    assert!(rec.contains("role: 'dialog', 'aria-modal': 'true', 'aria-label': title"));
    assert!(rec.contains("if (e.key === 'Escape')"));
}

#[test]
fn report_page_tooltips_are_drawn_by_the_server_and_kept_per_point() {
    // crates/ui/src/drill.rs `tooltip`: after a dwell the engine evaluates the tooltip page under
    // the point (view.interact tooltip); the server draws it (GET api/drawn/<page>) and the image
    // shows under the pointer; each point's drawing is kept until the state or the file changes
    let js = script();
    let ask = function(js, "tipAsk");
    assert!(ask.contains("action: 'tooltip', page: pk, visual: name, point }, points ? { points } : {})"));
    // a mark of BIcraft's own visuals carries its point, or all of them
    let own = function(js, "ownDrawing");
    assert!(own.contains("points: a.points && typeof a.points === 'object' ? a.points : null };"));
    assert!(ask.contains("fetch('api/drawn/' + index + VQ"));
    assert!(ask.contains("TT.cache.set(key, d);"));
    assert!(js.contains("const kept = TT.cache.get(key);"));
    assert!(js.contains("ixSend({ action: 'tooltip', page: p, visual: '', point: null }"));
    let valid = function(js, "tipValid");
    assert!(valid.contains("if (TT.rev !== rev || (TT.seq != null && seq > TT.seq)) { TT.cache.clear();"));
    // named for screen readers, the default tooltip hidden under it
    let show = function(js, "tipShow");
    assert!(show.contains("role: 'tooltip'"));
    assert!(show.contains("alt: text"));
    assert!(show.contains("if (def) def.style.display = 'none';"));
}

#[test]
fn tooltips_read_near_a_point_and_clicks_do_not() {
    // G332, crates/render/src/hover.rs: the element under the pointer, else the category of the
    // plot nearest in x, else a small mark close by; the report-page tooltip asks for the same
    // point; clicks still go by the element clicked (`HIT`)
    let js = script();
    let read = function(js, "ixRead");
    let (own, plot, small) = (
        read.find("!PLOTPT.has(own)").unwrap(),
        read.find("plotStop(p, at.x)").unwrap(),
        read.find("smallMarks(s)").unwrap(),
    );
    assert!(own < plot && plot < small);
    assert!(function(js, "ixTip").contains("ixRead(e)"));
    assert!(js.contains("const read = ixRead(e), at = "));
    assert!(function(js, "lineChart").contains("plotAdd(s, {"));
    assert!(function(js, "ownDrawing").contains("arr(d.plots)"));
}

#[test]
fn kpis_follow_the_renderer() {
    // crates/render/src/fmt.rs `fmt_kpi` and parts.rs `kpi_chart` (Desktop 2.158, `oracle-gen kpis`)
    let js = script();
    let f = function(js, "fmtKpi");
    for needle in [
        "if (finite(units) && units >= 1) u = units >= 1000 ? units : null;",
        "else if (Math.abs(n) >= 1000 && (general || (p.max || 0) >= 2)) u = DIV[unitOf(Math.abs(n))];",
        "general && !Number.isInteger(n) ? numText(ctx, n, 2, 2, true) : fmtVal(n, col, ctx, false)",
        "precision != null ? [precision, precision] : !general && (p.max || 0) >= 2 ? [p.min || 0, p.max] : [2, 2]",
        "numText(ctx, n / DIV[i], min, Math.max(min, max), general || p.group)",
    ] {
        assert!(f.contains(needle), "fmtKpi lacks {needle}");
    }
    assert!(function(js, "literalEnds").contains("const ph = x => !x[1] && (x[0] === '0' || x[0] === '#');"));
    // a percentage is grouped only when its format groups ("95050,0%")
    assert!(js.contains("numText(ctx, n * 100, min, max, p ? p.group : true)"));
    assert!(js.contains("const KPI_VALUE_PX = 59.7;"));
    let k = function(js, "kpiChart");
    for needle in [
        "if (pts.length > 1 && hi > lo) {",
        "ctx.classic ? KPI_VALUE_PX : ctx.fluent2 ? Math.max(Math.min(KPI_FLUENT2.value, box.w * 0.8 / per), 6) : clamp(Math.min(box.h * 0.19, box.w * 0.8 / per), 6, 72)",
        "box.h * 0.519 - 1.7",
        "goal != null ? mid - vpx * 0.12 : mid",
        "box.w / 2 - vpx * 0.097",
        "pRect(P, bx - bw / 2, iy + gh * 0.32, bw, bw, color);",
        ": vc + vpx * 0.57",
        "pText(P, x0 + tw(head + ' ', px, gwt), y, dist, px, own('distance_color', ctx.fg), { wt: gwt });",
        "fmtKpi(value, vcol, ctx, finite(ind.display_units) ? ind.display_units : null, prec)",
    ] {
        assert!(k.contains(needle), "kpiChart lacks {needle}");
    }
}

#[test]
fn has_the_open_in_desktop_button() {
    // the server fills the token slot; the button posts with the token header only, never a path
    assert_eq!(
        PAGE.matches(r#"<meta name="bicraft-open-token" content="">"#)
            .count(),
        1
    );
    let s = script();
    assert!(s.contains("fetch('api/open-in-desktop', { method: 'POST'"));
    assert!(s.contains("'X-Bicraft-Token': OPEN_TOKEN"));
    assert!(s.contains("/^[0-9a-f]{32}$/.test(t)"));
    assert!(
        s.contains("U('open_in_desktop'"),
        "label from the snapshot's ui.strings"
    );
    assert!(s.contains("obj(obj(S.snap.source).desktop)"));
}

#[test]
fn interactions_go_through_the_server_only() {
    // the server fills the interaction token slot; the page posts what was clicked, as JSON, with
    // the token header, and draws the next snapshot (the rules are bicraft's, `view.interact`)
    assert_eq!(
        PAGE.matches(r#"<meta name="bicraft-interact-token" content="">"#)
            .count(),
        1
    );
    let s = script();
    assert!(s.contains("fetch('api/interact' + VQ, { method: 'POST'"));
    assert!(s.contains("'X-Bicraft-Token': IX_TOKEN, 'Content-Type': 'application/json'"));
    assert_eq!(s.matches("fetch('api/interact'").count(), 1, "one place posts");
    // every kind of click the snapshot can act on
    for action in [
        "action: 'select'",
        "action: 'slicer_toggle'",
        "action: 'slicer_select_all'",
        "'slicer_range'",
        "'slicer_relative'",
        "'slicer_text'",
        "action: 'page'",
        "action: 'button'",
    ] {
        assert!(s.contains(action), "{action}");
    }
    // points are matched against the snapshot's selection; tooltips read text nodes only
    assert!(s.contains("obj(obj(v.interaction).selected).points"));
    assert!(s.contains("ctrl: !!(e.ctrlKey || e.metaKey)"));
    assert!(s.contains("function ixTip(e)"));
}

#[test]
fn server_mode_uses_relative_urls_a_private_view_and_a_download_link() {
    // one page for `bicraft-cli view` (at `/`) and `bicraft-cli serve` (under `/w/<id>/view/`): every
    // request is relative and carries the private view id when the server set one
    let s = script();
    for absolute in ["'/api/", "\"/api/"] {
        assert!(!s.contains(absolute), "absolute URL {absolute}");
    }
    assert!(s.contains("new EventSource('api/events' + VQ)"));
    assert!(s.contains("fetch('api/state' + DRAWN,"));
    assert!(s.contains("const DRAWN = VQ && VQ + '&drawn=1';"));
    assert!(s.contains("const VQ = VIEW_ID ? '?v=' + VIEW_ID : '';"));
    assert_eq!(
        PAGE.matches(r#"<meta name="bicraft-view-id" content="">"#)
            .count(),
        1
    );
    assert_eq!(
        PAGE.matches(r#"<meta name="bicraft-download" content="">"#)
            .count(),
        1
    );
    // the download link is built from the server's workspace-relative path only, segment by
    // segment, through the workspace's file route; dot segments give no link
    assert!(s.contains("return '../files/' + parts.map(encodeURIComponent).join('/');"));
    assert!(s.contains("parts.some(p => !p || p === '.' || p === '..')"));
    assert!(s.contains("obj(obj(S.snap.source).download)"));
    assert_eq!(
        s.matches("h('a', { class: 'obtn', id: 'download', href,").count(),
        1
    );
}

/// G65: a reader under the server's model roles sees a banner saying how many apply, in a polite
/// live region that exists before it is filled (so it is announced) and is refilled only when the
/// count changes (once), focusable when shown, with an icon and words, and nothing that lifts
/// the roles.
#[test]
fn the_servers_model_roles_show_in_a_live_banner() {
    assert_eq!(
        PAGE.matches(r#"<div class="roles" id="roles" role="status" aria-live="polite"></div>"#)
            .count(),
        1
    );
    let js = script();
    assert!(
        js.contains("  renderHeader();\n  renderRoles();"),
        "not drawn each frame"
    );
    let f = function(js, "renderRoles");
    for want in [
        "obj(S.snap && S.snap.view).model_roles",
        "if (text === ROLES_SHOWN) return;",
        "box.tabIndex = text ? 0 : -1;",
        "'aria-hidden': 'true'",
        "Model roles applied by the server: ",
        "Rôles du modèle appliqués par le serveur : ",
        "they cannot be turned off",
        "obj(S.snap && S.snap.view).roles_refused",
        "so nothing is shown",
        "rien n’est affiché",
    ] {
        assert!(f.contains(want), "{want} not in renderRoles");
    }
    assert!(!f.contains("view_as"), "the banner must not lift the roles");
    assert!(PAGE.contains(".roles:empty { padding: 0; border: 0; }"));
}

/// A reader whose sign-in ended, or whose workspace is closed to them, sees no data any more but
/// a plain sentence in a live region; an unreachable or busy server is retried.
#[test]
fn a_readers_ended_access_takes_the_report_away() {
    let js = script();
    let end = function(js, "endAccess");
    for want in ["es.close()", "clearTimeout(retryTimer)", "++turn"] {
        assert!(function(js, "letGo").contains(want), "{want} not in letGo");
    }
    for want in [
        "letGo()",
        "S.snap = null",
        "document.body.replaceChildren(box)",
        "role: 'status', 'aria-live': 'polite'",
        "Your access to this report has ended",
        "Votre accès à ce rapport a pris fin",
    ] {
        assert!(end.contains(want), "{want} not in endAccess");
    }
    // nothing draws or asks again afterwards
    for f in ["render", "connect", "layout", "setConn"] {
        assert!(function(js, f).contains("if (ENDED) return;"), "{f}");
    }
    // every answer of the state route goes through the check
    assert_eq!(
        js.matches("fetch('api/state'").count(),
        js.matches(".then(stateAnswer)").count()
    );
    let Some(rule) = js
        .split_once("const accessOver = ")
        .and_then(|(_, r)| r.split_once("\nfunction"))
        .map(|(r, _)| r)
    else {
        panic!("no accessOver");
    };
    let checks = "const e = (r, s, c) => f(r, s, c === undefined ? null : { error: { code: c } });
        console.log(JSON.stringify([e('reader', 401), e('reader', 404, -31002), e('editor', 401),
          e('reader', 404, -31010), e('reader', 503, 1), e('reader', 429), e('', 401)]));";
    let Ok(o) = std::process::Command::new("node")
        .arg("-e")
        .arg(format!("const f = {rule}\n{checks}"))
        .output()
    else {
        eprintln!("note: node is not on the PATH; the rule is not run (development check)");
        return;
    };
    assert_eq!(
        String::from_utf8_lossy(&o.stdout).trim(),
        "[true,true,false,false,false,false,false]",
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
}

#[test]
fn exports_go_through_the_interaction_route_and_the_download_route() {
    let js = script();
    // with interactions, on a server too (the export runs under the page's view there)
    assert!(js.contains("const exportOn = () => !!IX_TOKEN;"));
    let menu = function(js, "dataMenu");
    for want in [
        "'export_data'",
        "'underlying'",
        "'current_layout'",
        "AllowSummarizedAndUnderlying",
        "'None'",
    ] {
        assert!(menu.contains(want), "{want} not in dataMenu");
    }
    assert!(function(js, "pdfMenu").contains("'export_pdf'"));
    // the file comes from the download route only, fetched with the page's token
    let export = function(js, "ixExport");
    assert!(export.contains(r"/^api\/download\/[0-9a-f]{32}$/"), "{export}");
    assert!(export.contains("'X-Bicraft-Token': IX_TOKEN"));
    // on a server, from this page's own view
    assert!(export.contains("fetch(url + VQ,"), "{export}");
    assert!(export.contains("URL.createObjectURL(blob)"));
    // the More options button is labelled and does not select the visual
    let shell = function(js, "visualShell");
    assert!(shell.contains("'aria-label'") && shell.contains("e.stopPropagation(); dataMenu"));
    // on a drillable visual, one header row: the drill icons, then More options (no overlap)
    let rendered = function(js, "renderedBox");
    assert!(rendered.contains("if (dhb && more) box.append(h('div', { class: 'vh' }, dhb, more));"));
    assert!(PAGE.contains(".vh > .dh, .vh > .vmore { position: static; }"));
}

#[test]
fn panels_scatter_waterfall_and_matrix_points_follow_the_renderer() {
    // G29, as `bicraft_render::hits`: a small-multiple panel's points are widened back to the
    // visual's columns with the panel's value, and the panel highlights its own rows
    let js = script();
    assert!(function(js, "ptWide").contains("concat([{ c: p.c, v: p.v }])"));
    assert!(function(js, "ptAct").contains("wide = ptWide(point)"));
    assert!(function(js, "ptSel").contains("point = ptWide(point)"));
    let sm = function(js, "multiplesGrid");
    assert!(sm.contains("IXB.panel = { c: ci, v: g.value }"));
    assert!(sm.contains("filter((_, i) => i !== ci)) : null"));
    assert!(!js.contains("IXB.off"));
    // scatter points, waterfall steps and matrix value cells are data points
    assert!(function(js, "scatterChart").contains("g.append(ixMark(svg('circle'"));
    assert!(function(js, "waterfallChart").contains("ixMark(bar, v, cdPoint(cd, st.cat, null)"));
    assert!(function(js, "matrixBody").contains("lay.cellHits = cellHits"));
    assert!(function(js, "gridTable").contains("for (const [i, pt, tip] of lay.cellHits[kk] || [])"));
}

/// The declarations of the first rule whose selector line is `selector` (up to its `}`), by name.
fn rule(selector: &str) -> std::collections::BTreeMap<String, String> {
    let at = PAGE
        .find(&format!("{selector} {{"))
        .unwrap_or_else(|| panic!("no rule {selector}"));
    let body = &PAGE[at + selector.len() + 2..];
    let body = &body[..body.find('}').expect("rule end")];
    body.split(';')
        .filter_map(|d| d.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

/// The text of the `@media` block that starts with `query`.
fn media(query: &str) -> &'static str {
    let at = PAGE
        .find(&format!("@media ({query}) {{"))
        .unwrap_or_else(|| panic!("no @media ({query})"));
    let mut depth = 0usize;
    for (i, c) in PAGE[at..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &PAGE[at..at + i];
                }
            }
            _ => {}
        }
    }
    panic!("@media ({query}) is not closed")
}

/// G73: the viewer's chrome follows the system's contrast setting: `prefers-contrast: more`
/// (unless the reader turned the High contrast button off) and the button itself apply the egui
/// app's high-contrast tokens, whose accent, focus and status colours are the renderer's
/// high-contrast report palette; under `forced-colors: active` the system colours win, focus
/// rings included.
#[test]
fn high_contrast_follows_the_system_with_the_apps_palette() {
    let more = media("prefers-contrast: more");
    assert!(more.contains(r#":root:not([data-contrast="off"]) {"#));
    let system = rule(r#":root:not([data-contrast="off"])"#);
    let button = rule(r#":root[data-contrast="on"]"#);
    assert_eq!(system, button, "both blocks hold the same tokens");
    let palette = bicraft_render::high_contrast_palette();
    for token in ["--accent", "--focus", "--err", "--warn", "--ok"] {
        let v = system.get(token).unwrap_or_else(|| panic!("no {token}"));
        assert!(palette.contains(v), "{token} {v} is not in {palette:?}");
    }
    let forced = media("forced-colors: active");
    for word in ["Canvas;", "CanvasText", "Highlight", ":focus-visible"] {
        assert!(forced.contains(word), "forced colours without {word}");
    }
}

fn luminance(rgb: [f64; 3]) -> f64 {
    let lin = |c: f64| {
        let c = c / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2])
}

/// A token's colour (`#rrggbb`, or `rgba(…)` laid over `under`).
fn colour(v: &str, under: [f64; 3]) -> [f64; 3] {
    if let Some(hex) = v.strip_prefix('#') {
        let n = u32::from_str_radix(hex, 16).unwrap();
        return [(n >> 16) & 255, (n >> 8) & 255, n & 255].map(f64::from);
    }
    let inner = v
        .strip_prefix("rgba(")
        .and_then(|r| r.strip_suffix(')'))
        .unwrap_or_else(|| panic!("colour {v}"));
    let p: Vec<f64> = inner.split(',').map(|x| x.trim().parse().unwrap()).collect();
    let a = p[3];
    [0, 1, 2].map(|i| p[i] * a + under[i] * (1.0 - a))
}

/// G73: in the high-contrast tokens every text colour reads at 4.5:1 or more on every surface
/// it is drawn on, and borders and focus rings at 3:1 (AGENTS.md rule 21).
#[test]
fn high_contrast_tokens_meet_the_contrast_ratios() {
    let t = rule(r#":root[data-contrast="on"]"#);
    let bg = colour(&t["--bg"], [0.0; 3]);
    let c = |name: &str| colour(t.get(name).unwrap_or_else(|| panic!("no {name}")), bg);
    let ratio = |a: [f64; 3], b: [f64; 3]| {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    };
    let surfaces = [
        "--bg",
        "--surface",
        "--surface2",
        "--sheet",
        "--vis",
        "--accent-soft",
    ];
    for text in [
        "--text", "--muted", "--faint", "--accent", "--focus", "--err", "--warn", "--ok",
    ] {
        for surface in surfaces {
            let r = ratio(c(text), c(surface));
            assert!(r >= 4.5, "{text} on {surface}: {r:.2}");
        }
    }
    for (text, surface) in [
        ("--err", "--err-soft"),
        ("--warn", "--warn-soft"),
        ("--ok", "--ok-soft"),
    ] {
        let r = ratio(c(text), c(surface));
        assert!(r >= 4.5, "{text} on {surface}: {r:.2}");
    }
    for line in [
        "--border",
        "--sheet-border",
        "--vis-border",
        "--focus",
        "--accent",
    ] {
        for surface in surfaces {
            let r = ratio(c(line), c(surface));
            assert!(r >= 3.0, "{line} on {surface}: {r:.2}");
        }
    }
}

// --- the page's charts drawn by node (#35) ------------------------------------------------------

/// An Arabic model's numbers and dates have the digits and the separators the renderer writes them with,
/// not the browser's own.
#[test]
fn arabic_numbers_are_written_as_the_renderer_writes_them() {
    let mut v = small_case(
        "clusteredColumnChart",
        (600, 300),
        false,
        serde_json::json!([["2025-01-03", 1234.5], ["2025-02-28", 2500.0]]),
        serde_json::json!({"labels": {"show": true, "display_units": 1}}),
    );
    v["data"]["columns"][0]["data_type"] = "dateTime".into();
    let cases =
        serde_json::json!([{"kind": "col", "visual": v, "culture": "ar-EG", "format_string": "#,0.0"}]);
    let Some(out) = draw_with_node(&cases) else { return };
    let drawn = texts(&out[0]);
    assert!(drawn.iter().any(|t| t.contains("2,500.0")), "{drawn:?}");
    let own = |c: char| matches!(c, '٠'..='٩' | '٫' | '٬');
    assert!(!drawn.iter().any(|t| t.contains(own)), "{drawn:?}");
}

/// A dropdown slicer in a drawing of the server: a click on its box lists its values, and one of them
/// sends the selection.
#[test]
fn a_slicer_drawn_by_the_server_opens_its_list() {
    let popup = serde_json::json!({"kind": "dropdown", "page": "p1", "visual": "c", "single": false,
        "select_all": {"label": "All of them", "on": false},
        "items": [{"label": "Riyadh", "value": "r", "on": true}, {"label": "Cairo", "value": "k", "on": false}]});
    let case = serde_json::json!([{
        "visual": {"name": "c", "type": "slicer", "rtl": true, "x": 0, "y": 0, "width": 200, "height": 80},
        "turned": {"asset": "a".repeat(48), "width": 1280, "height": 720, "plots": [],
                   "hits": [{"visual": "c", "shape": {"rect": [5, 20, 190, 26]}, "action": null, "tip": [],
                             "popup": popup}]}}]);
    let Some(out) = draw_with_node(&case) else { return };
    assert_eq!(
        out[0]["list"],
        serde_json::json!([["All of them", "false"], ["Riyadh", "true"], ["Cairo", "false"]])
    );
    assert_eq!(out[0]["dir"], "rtl");
}

/// A visual that reads from right to left shows its part of the page the server drew: the image moved
/// by the visual's place under its box, and the regions and plots of that visual only.
#[test]
fn a_turned_visual_is_cut_out_of_the_page_the_server_drew() {
    let hit = |visual: &str, cx: u32| {
        serde_json::json!({"visual": visual, "shape": {"circle": [cx, 60, 4]}, "action": null,
                           "tip": [["City", "Riyadh"]]})
    };
    let plot = |visual: &str, x: u32| {
        serde_json::json!({"visual": visual, "area": [x, 50, 80, 40], "guide": "#605e5c",
                           "stops": [{"x": x + 10, "head": "a", "rows": []}]})
    };
    let asset = "a".repeat(48);
    let case = serde_json::json!([{
        "visual": {"name": "c", "type": "lineChart", "rtl": true, "x": 300, "y": 40, "width": 100, "height": 80},
        "turned": {"asset": asset, "width": 1280, "height": 720, "hits": [hit("c", 320), hit("other", 20)],
                   "plots": [plot("c", 310), plot("other", 10)]}}]);
    let Some(out) = draw_with_node(&case) else { return };
    let el = &out[0];
    assert_eq!(el["left"], "calc(var(--k) * -300px)");
    assert_eq!(el["top"], "calc(var(--k) * -40px)");
    assert_eq!(el["width"], "1280px");
    assert!(el["image"].as_str().is_some_and(|s| s.contains(&asset)), "{el}");
    assert_eq!(el["circles"], serde_json::json!(["320"]));
    assert_eq!(el["plots"], serde_json::json!([[310, 50, 80, 40]]));
    // the box takes it for a visual the snapshot calls turned, and says when no server draws it
    let js = script();
    let boxed = function(js, "renderedBox");
    assert!(boxed.contains("v.rtl === true") && boxed.contains("rtlDrawing(v, pk, page.d)"));
    assert!(function(js, "renderReport").contains("rtlError()"));
}

/// Visual `v` of type `ty`, `w` × `h` px: a text category, a legend when `series`, one measure.
fn small_case(
    ty: &str,
    (w, h): (u32, u32),
    series: bool,
    rows: serde_json::Value,
    format: serde_json::Value,
) -> serde_json::Value {
    let mut cols =
        vec![serde_json::json!({"name": "K", "role": "Category", "kind": "column", "data_type": "string"})];
    if series {
        cols.push(
            serde_json::json!({"name": "S", "role": "Series", "kind": "column", "data_type": "string"}),
        );
    }
    cols.push(serde_json::json!({"name": "V", "role": "Y", "kind": "measure", "data_type": "double"}));
    serde_json::json!({"name": "c", "type": ty, "title": "Sales", "x": 0, "y": 0, "width": w, "height": h,
        "format": format, "fields": [{"role": "Y", "kind": "measure", "table": "T", "name": "V"}],
        "data": {"status": "ok", "columns": cols, "rows": rows}})
}

fn texts(drawn: &serde_json::Value) -> Vec<&str> {
    drawn["texts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .collect()
}

/// A chart says what it shows and gives its first rows as a table, for a reader that does not see it
/// (as `crates/render/src/told.rs` does in a PDF).
#[test]
fn a_chart_is_told_and_gives_its_values_as_a_table() {
    let rows: Vec<serde_json::Value> = (0..150)
        .map(|i| serde_json::json!([format!("R{i}"), (i * 7) % 150]))
        .collect();
    let mut v = small_case(
        "clusteredColumnChart",
        (400, 300),
        false,
        serde_json::json!(rows),
        serde_json::json!({}),
    );
    v["data"]["total_rows"] = serde_json::json!(700);
    let Some(out) = draw_with_node(&serde_json::json!([{"told": v}])) else {
        return;
    };
    let t = &out[0];
    let said = t["said"].as_str().unwrap();
    assert!(
        said.contains("highest R107 (149)") && said.contains("lowest R0 (0)"),
        "{said}"
    );
    let caption = t["caption"].as_str().unwrap();
    assert!(
        caption.contains("Sales") && caption.ends_with("of 700"),
        "{caption}"
    );
    let cells = t["cells"].as_array().unwrap();
    assert_eq!(
        cells[..4],
        [
            serde_json::json!(["th", "col", "K"]),
            serde_json::json!(["th", "col", "V"]),
            serde_json::json!(["th", "row", "R0"]),
            serde_json::json!(["td", "", "0"]),
        ]
    );
    assert!(cells.len() < 2 * 150, "{}", cells.len());
}

/// The data points drawn: the shapes with a tooltip that are filled.
fn points(drawn: &serde_json::Value) -> usize {
    drawn["tips"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["fill"] != "transparent")
        .count()
}

/// What is told is what is drawn: each value has its own dynamic format (`data.formats`) in the sentence
/// and in the table.
#[test]
fn a_told_charts_values_have_their_own_formats() {
    let mut v = small_case(
        "clusteredColumnChart",
        (400, 300),
        false,
        serde_json::json!([["a", 0.5], ["b", 1200.0]]),
        serde_json::json!({}),
    );
    v["data"]["formats"] = serde_json::json!({"texts": ["0.0%", "#,0 \"km\""],
        "columns": [{"c": 1, "rows": [0, 1], "total": null}]});
    let Some(out) = draw_with_node(&serde_json::json!([{"told": v}])) else {
        return;
    };
    let said = out[0]["said"].as_str().unwrap();
    assert!(
        said.contains("highest b (1,200 km)") && said.contains("lowest a (50.0%)"),
        "{said}"
    );
    let cells = out[0]["cells"].to_string();
    assert!(
        cells.contains("\"50.0%\"") && cells.contains("\"1,200 km\""),
        "{cells}"
    );
}

/// Each value is written with its own dynamic format (`data.formats`, G345), as the renderer writes it:
/// every number under every format below, in two cultures.
#[test]
fn a_tables_values_have_their_own_formats() {
    let formats = [
        "#,0",
        "0.00",
        "$#,0.00",
        "#,0, \"k€\"",
        "#,0,,.0\"M€\"",
        "#,0.0,,\"M\"",
        "0 \"h\"",
        "\"about \"0.0",
        "\"2.0 h\"",
        "0.0%",
        "0.0 %",
        "#,0.00;(#,0.00)",
        "\\x0",
        "#.#\"a;b\"",
        "00000\"p\"",
        "+0.0\"°\";-0.0\"°\";\"zero\"",
        "",
    ];
    let numbers = [0.0, 0.5, 7.0, -3.25, 999.95, 1234.5, -1_234_567.891, 2_600_000.0];
    let mut rows = Vec::new();
    let mut places = Vec::new();
    for (i, _) in formats.iter().enumerate() {
        for x in numbers {
            rows.push(serde_json::json!([format!("r{}", rows.len()), x]));
            places.push(i);
        }
    }
    let cultures = ["en-US", "fr-FR"];
    let cases: Vec<serde_json::Value> = cultures
        .iter()
        .map(|culture| {
            let mut v = small_case(
                "tableEx",
                (400, 9000),
                false,
                serde_json::json!(rows),
                serde_json::json!({}),
            );
            v["data"]["formats"] =
                serde_json::json!({"texts": formats, "columns": [{"c": 1, "rows": places, "total": null}]});
            serde_json::json!({"kind": "table", "visual": v, "culture": culture})
        })
        .collect();
    let Some(out) = draw_with_node(&serde_json::json!(cases)) else {
        return;
    };
    let plain = |s: &str| s.replace(['\u{a0}', '\u{202f}'], " ");
    let mut errors = Vec::new();
    for (culture, drawn) in cultures.iter().zip(&out) {
        let texts = texts(drawn);
        for (k, (row, place)) in rows.iter().zip(&places).enumerate() {
            let name = format!("r{k}");
            let at = texts.iter().position(|t| *t == name).expect("a row of the table");
            let got = plain(texts.get(at + 1).copied().unwrap_or_default());
            let want = bicraft_render::value_text(&row[1], formats[*place], "measure", "double", culture);
            if got != plain(&want) {
                errors.push(format!(
                    "{} under {:?} in {culture}: {got:?}, not {want:?}",
                    row[1], formats[*place]
                ));
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

/// The labels, tooltips, totals and subtotals of the page's other visuals take their own formats; an
/// axis the whole visual's when the values' agree with it, else none; a format that could not be
/// evaluated is said.
#[test]
fn dynamic_formats_reach_every_visual_of_the_page() {
    let texts_of = serde_json::json!(["#,0, \"k€\"", "#,0,,.0 \"M€\""]);
    let rows = serde_json::json!([["a", 250_000], ["b", 2_500_000]]);
    let labels = serde_json::json!({"labels": {"show": true, "display_units": 1}});
    let formats = serde_json::json!({"texts": texts_of, "columns": [{"c": 1, "rows": [0, 1], "total": 1}]});
    let kinds = [
        ("columnChart", "col"),
        ("barChart", "bar"),
        ("lineChart", "line"),
        ("pieChart", "pie"),
        ("funnel", "funnel"),
        ("treemap", "treemap"),
        ("waterfallChart", "waterfall"),
        ("multiRowCard", "multiRow"),
        ("tableEx", "table"),
    ];
    let mut cases = Vec::new();
    for (ty, kind) in kinds {
        let mut f = labels.clone();
        f["data_labels"] = serde_json::json!(true);
        if kind == "pie" {
            f["labels"]["label_style"] = serde_json::json!("Data");
        }
        let mut v = small_case(ty, (700, 420), false, rows.clone(), f);
        v["data"]["formats"] = formats.clone();
        v["data"]["totals"] = serde_json::json!([null, 2_750_000]);
        cases.push(serde_json::json!({"kind": kind, "visual": v}));
    }
    // a card's one value; two rows of one category added up
    let mut card = small_case(
        "card",
        (300, 200),
        false,
        serde_json::json!([[null, 250_000]]),
        serde_json::json!({}),
    );
    card["data"]["formats"] =
        serde_json::json!({"texts": ["#,0 \"€\""], "columns": [{"c": 1, "rows": [0], "total": 0}]});
    cases.push(serde_json::json!({"kind": "card", "visual": card}));
    let mut said = small_case(
        "columnChart",
        (700, 420),
        false,
        serde_json::json!([["a", 1], ["a", 2]]),
        labels,
    );
    said["data"]["formats"] =
        serde_json::json!({"texts": ["0 \"x\""], "columns": [{"c": 1, "rows": [0, 0], "total": 0}]});
    cases.push(serde_json::json!({"kind": "col", "visual": said, "format_string": "0.00"}));
    let Some(out) = draw_with_node(&serde_json::json!(cases)) else {
        return;
    };
    let has = |d: &serde_json::Value, t: &str| texts(d).iter().any(|x| x.replace('\u{a0}', " ").contains(t));
    for ((ty, kind), d) in kinds.iter().zip(&out) {
        for t in ["250 k€", "2.5 M€"] {
            assert!(has(d, t), "{ty}: {t} in {:?}", texts(d));
        }
        if *kind != "multiRow" && *kind != "table" {
            let told = d["tips"].to_string();
            assert!(told.contains("250 k€") && told.contains("2.5 M€"), "{ty}: {told}");
        }
        // the axis of values whose formats differ writes plain numbers
        let ticks = texts(d)
            .iter()
            .filter(|t| t.contains("k€") || t.contains("M€"))
            .count();
        assert!(
            !matches!(*kind, "col" | "bar" | "line") || ticks == 2,
            "{ty}: {:?}",
            texts(d)
        );
    }
    // a table's total and a waterfall's, in the whole visual's format
    assert!(
        has(&out[8], "2.8 M€") && has(&out[6], "2.8 M€"),
        "{:?}",
        texts(&out[8])
    );
    // a card shortens its number and keeps the currency, as the renderer's
    assert!(has(&out[9], "250K €"), "{:?}", texts(&out[9]));
    // two values added up have no format of their own: the measure's
    assert!(has(&out[10], "3.00"), "{:?}", texts(&out[10]));
    // the page says what was left in its static format, as the renderer does
    assert!(script().contains("d.formats_reason"));
}

/// G315: a legend too long for its room scrolls, by a bar of its own, to its last entry, and "+n"
/// says how many are out of view and names them.
#[test]
fn a_long_legend_scrolls_in_the_page() {
    let names: Vec<String> = (0..12)
        .map(|i| format!("Name {} of a long item", char::from(b'A' + i)))
        .collect();
    let rows: Vec<serde_json::Value> = names.iter().map(|n| serde_json::json!(["a", n, 10])).collect();
    let places = ["top", "bottom", "right", "left"];
    let cases: Vec<serde_json::Value> = places
        .iter()
        .flat_map(|pos| {
            let v = small_case(
                "columnChart",
                (300, 220),
                true,
                serde_json::json!(rows),
                serde_json::json!({"legend": {"show": true, "position": pos}}),
            );
            [0, 999].map(|at| serde_json::json!({"kind": "colS", "visual": v, "legend": at}))
        })
        .collect();
    let Some(out) = draw_with_node(&serde_json::json!(cases)) else {
        return;
    };
    for (k, pos) in places.iter().enumerate() {
        let (top, end) = (&out[2 * k], &out[2 * k + 1]);
        let seen = |d: &serde_json::Value| texts(d).iter().filter(|t| t.starts_with("Name")).count();
        for d in [top, end] {
            let mark = format!("+{}", 12 - seen(d));
            assert!(
                seen(d) > 0 && texts(d).contains(&mark.as_str()),
                "{pos}: {:?}",
                texts(d)
            );
            let bar = &d["bars"][0];
            let label = bar["aria-label"].as_str().unwrap_or_default();
            assert!(
                label.contains("legend") && label.contains("Sales"),
                "{pos}: {bar}"
            );
        }
        assert!(texts(top).iter().any(|t| t.starts_with("Name A")), "{pos}");
        assert!(
            texts(end).iter().any(|t| t.starts_with("Name L")),
            "{pos}: {:?}",
            texts(end)
        );
        assert!(!texts(end).iter().any(|t| t.starts_with("Name A")), "{pos}");
        assert_eq!(
            end["bars"][0]["aria-valuenow"], end["bars"][0]["aria-valuemax"],
            "{pos}"
        );
        // the mark's tooltip names the entries out of view
        let told = top["tips"].as_array().into_iter().flatten().any(|t| {
            t["says"]
                .as_array()
                .is_some_and(|s| s.len() > 1 && s.last() == Some(&serde_json::json!(names[11])))
        });
        assert!(told, "{pos}: {}", top["tips"]);
        // no series is left out of the stack
        assert_eq!(points(top), 12, "{pos}");
    }
}

/// A line chart is read from anywhere in its plot, a legend beside it or not.
#[test]
fn a_line_chart_beside_its_legend_is_read_where_it_is_drawn() {
    let rows: Vec<serde_json::Value> = ["a", "b", "c"]
        .iter()
        .flat_map(|k| ["North", "South"].map(|s| serde_json::json!([k, s, 10])))
        .collect();
    let places = ["top", "right", "left"];
    let cases: Vec<serde_json::Value> = places
        .iter()
        .map(|pos| {
            let v = small_case(
                "lineChart",
                (400, 260),
                true,
                serde_json::json!(rows),
                serde_json::json!({"legend": {"show": true, "position": pos}}),
            );
            serde_json::json!({"kind": "line", "visual": v})
        })
        .collect();
    let Some(out) = draw_with_node(&serde_json::json!(cases)) else {
        return;
    };
    let read = |d: &serde_json::Value| {
        let p = &d["plots"][0];
        let stops: Vec<f64> = p["stops"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_f64())
            .collect();
        assert_eq!(stops.len(), 3, "{d}");
        (
            p["area"][0].as_f64().unwrap(),
            p["area"][2].as_f64().unwrap(),
            stops,
        )
    };
    let (_, wide, _) = read(&out[0]);
    let (x, right, stops) = read(&out[1]);
    let (moved, left, after) = read(&out[2]);
    assert!(
        right < wide && (left - right).abs() < 0.5,
        "{wide} {right} {left}"
    );
    // the legend's room at the left moves the plot and all it reads
    assert!(moved > x + 20.0, "{x} {moved}");
    for (a, b) in stops.iter().zip(&after) {
        assert!((b - a - (moved - x)).abs() < 0.5, "{stops:?} {after:?}");
    }
}

#[test]
fn the_page_draws_every_series_and_says_the_negative_values_it_leaves_out() {
    let stack: Vec<serde_json::Value> = (0..20)
        .map(|i| serde_json::json!(["a", format!("s{i:02}"), 10]))
        .collect();
    let signs = serde_json::json!([["a", 40], ["b", -5], ["c", 30], ["d", -2]]);
    let none = serde_json::json!({});
    let mut cases = vec![serde_json::json!({"kind": "colS",
        "visual": small_case("columnChart", (300, 400), true, serde_json::json!(stack), none.clone())})];
    let parts = [
        ("pieChart", "pie"),
        ("donutChart", "donut"),
        ("funnel", "funnel"),
        ("treemap", "treemap"),
    ];
    for (ty, kind) in parts {
        cases.push(serde_json::json!({"kind": kind,
            "visual": small_case(ty, (300, 220), false, signs.clone(), none.clone())}));
    }
    // 100 % columns with a negative share
    cases.push(
        serde_json::json!({"kind": "colP", "visual": small_case("hundredPercentStackedColumnChart",
        (300, 220), true, serde_json::json!([["a", "x", 10], ["a", "y", -30]]), none)}),
    );
    let Some(out) = draw_with_node(&serde_json::json!(cases)) else {
        return;
    };
    assert_eq!(points(&out[0]), 20);
    for (d, (_, kind)) in out[1..].iter().zip(parts) {
        assert!(
            texts(d).contains(&"Negative values not drawn: 2"),
            "{kind}: {:?}",
            texts(d)
        );
        assert_eq!(points(d), 2, "{kind}");
    }
    assert!(texts(&out[5]).contains(&"-100%"), "{:?}", texts(&out[5]));
}

#[test]
fn the_page_says_when_it_shows_the_first_rows_only() {
    let rows: Vec<serde_json::Value> = (0..40)
        .map(|i| serde_json::json!([format!("k{i:02}"), i]))
        .collect();
    let part = |ty: &str, kind: &str, total: serde_json::Value, truncated: bool| {
        let mut v = small_case(
            ty,
            (300, 220),
            false,
            serde_json::json!(rows),
            serde_json::json!({}),
        );
        v["data"]["total_rows"] = total;
        v["data"]["truncated"] = serde_json::json!(truncated);
        serde_json::json!({"kind": kind, "visual": v})
    };
    let slicer = |mode: &str| {
        let mut c = part("slicer", "slicer", serde_json::json!(5_000), true);
        c["visual"]["slicer"] = serde_json::json!({"mode": mode});
        c
    };
    let cases = serde_json::json!([
        part("tableEx", "table", serde_json::json!(6_000_000), true),
        part("clusteredColumnChart", "col", serde_json::json!(null), true),
        part("tableEx", "table", serde_json::json!(40), false),
        slicer("dropdown"),
        slicer("list"),
    ]);
    let Some(out) = draw_with_node(&cases) else {
        return;
    };
    assert!(
        texts(&out[0]).contains(&"First rows only: 40 / 6,000,000"),
        "{:?}",
        texts(&out[0])
    );
    assert!(
        texts(&out[1]).contains(&"First rows only: 40"),
        "{:?}",
        texts(&out[1])
    );
    assert!(
        texts(&out[4]).contains(&"First rows only: 40 / 5,000"),
        "{:?}",
        texts(&out[4])
    );
    // every row there, or no row listed
    for d in [&out[2], &out[3]] {
        assert!(
            !texts(d).iter().any(|t| t.contains("First rows")),
            "{:?}",
            texts(d)
        );
    }
}

/// The thousandth row of a column of whole numbers read `1…`, its column being as wide as the
/// first 201 rows ask (G556).
#[test]
fn a_scrolled_table_of_the_page_keeps_its_longest_values_whole() {
    let rows: Vec<serde_json::Value> = (0..1000)
        .map(|i| serde_json::json!(["x", if i == 700 { 1_234_567 } else { i % 10 }]))
        .collect();
    let mut v = small_case(
        "tableEx",
        (90, 220),
        false,
        serde_json::json!(rows),
        serde_json::json!({}),
    );
    // a column of the model has no total, whose width would do
    v["data"]["columns"][1] =
        serde_json::json!({"name": "V", "role": "Values", "kind": "column", "data_type": "int64"});
    v["fields"] = serde_json::json!([]);
    let cases = [0, 700].map(|at| serde_json::json!({"kind": "table", "visual": v, "scroll": at}));
    let Some(out) = draw_with_node(&serde_json::json!(cases)) else {
        return;
    };
    assert!(
        !texts(&out[0]).iter().any(|t| t.contains('…')),
        "{:?}",
        texts(&out[0])
    );
    let there = texts(&out[1]);
    assert!(there.iter().any(|t| t.replace(',', "") == "1234567"), "{there:?}");
}

/// A pie draws the first rows, a chart its first 60 series, a matrix its first 60 column members
/// and 2,000 rows: the page says what is left out (docs/dev/render.md, "Limits of the built-in charts").
#[test]
fn the_page_says_what_its_limits_leave_out() {
    let none = serde_json::json!({});
    let slices: Vec<serde_json::Value> = (0..40).map(|i| serde_json::json!([format!("k{i}"), 1])).collect();
    let mut pie = small_case(
        "pieChart",
        (300, 220),
        false,
        serde_json::json!(slices),
        none.clone(),
    );
    pie["data"]["truncated"] = serde_json::json!(true);
    pie["data"]["total_rows"] = serde_json::json!(5_000);
    let series: Vec<serde_json::Value> = (0..75)
        .map(|s| serde_json::json!(["a", format!("s{s:02}"), 1]))
        .collect();
    let column = |name: &str, role: &str| serde_json::json!({"name": name, "role": role, "kind": "column", "data_type": "string"});
    let matrix = |rows: usize, cols: usize| {
        let cells: Vec<serde_json::Value> = (0..rows)
            .flat_map(|r| {
                (0..cols).map(move |c| serde_json::json!([format!("r{r:04}"), format!("c{c:03}"), 1]))
            })
            .collect();
        serde_json::json!({"kind": "matrix", "visual": {"name": "m", "type": "pivotTable", "width": 400, "height": 300,
            "fields": [{"role": "Values", "kind": "measure", "name": "V"}],
            "data": {"status": "ok", "columns": [column("R", "Rows"), column("C", "Columns"),
                {"name": "V", "role": "Values", "kind": "measure"}], "rows": cells}}})
    };
    let cases = serde_json::json!([
        {"kind": "pie", "visual": pie},
        {"kind": "colS", "visual": small_case("columnChart", (400, 300), true, serde_json::json!(series), none)},
        matrix(1, 70),
        matrix(2_100, 1),
        matrix(5, 5),
    ]);
    let Some(out) = draw_with_node(&cases) else {
        return;
    };
    for (d, says) in out.iter().zip([
        "First rows only: 40 / 5,000",
        "Series not drawn: 15",
        "Columns not drawn: 10",
        "First rows only: 2,000 / 2,100",
    ]) {
        assert!(texts(d).contains(&says), "{says}: {:?}", texts(d));
    }
    let whole = texts(&out[4]);
    assert!(
        !whole
            .iter()
            .any(|t| t.contains("only") || t.contains("not drawn")),
        "{whole:?}"
    );
}

/// `data.cut_short`: what a visual lacks for want of time, rows or memory, on a line under it; what is not
/// known is left out, and a visual that lacks nothing says nothing.
#[test]
fn the_page_says_what_a_visual_lacks() {
    let none = serde_json::json!({});
    let rows = serde_json::json!([["a", 2], ["b", 1]]);
    let mut lacking = small_case("pieChart", (600, 220), false, rows.clone(), none.clone());
    let why = "the measures take longer than the preview allows";
    lacking["data"]["cut_short"] = serde_json::json!([
        {"what": "order", "why": why}, {"what": "totals", "why": why}, {"what": "constructor", "why": why}, 7
    ]);
    let whole = small_case("pieChart", (300, 220), false, rows, none);
    // (narrower than the words: cut, never the sign alone)
    let mut narrow = lacking.clone();
    narrow["width"] = serde_json::json!(200);
    let cases = [lacking, whole, narrow].map(|v| serde_json::json!({"kind": "pie", "visual": v}));
    let Some(out) = draw_with_node(&serde_json::json!(cases)) else {
        return;
    };
    let said = "⚠ Not sorted as asked · Totals not computed";
    assert!(texts(&out[0]).contains(&said), "{:?}", texts(&out[0]));
    assert!(
        !texts(&out[1]).iter().any(|t| t.contains('⚠')),
        "{:?}",
        texts(&out[1])
    );
    let cut = |t: &&str| t.starts_with("⚠ Not sorted") && t.ends_with('…');
    assert!(texts(&out[2]).iter().any(cut), "{:?}", texts(&out[2]));
}

#[test]
fn a_funnel_of_many_stages_scrolls_in_the_page() {
    let rows: Vec<serde_json::Value> = (0..90)
        .map(|i| serde_json::json!([format!("stage {i:02}"), 900 - i]))
        .collect();
    let v = small_case(
        "funnel",
        (300, 220),
        false,
        serde_json::json!(rows),
        serde_json::json!({}),
    );
    let cases = [0, 999].map(|at| serde_json::json!({"kind": "funnel", "visual": v, "scroll": at}));
    let Some(out) = draw_with_node(&serde_json::json!(cases)) else {
        return;
    };
    assert!(texts(&out[0]).contains(&"stage 00") && !texts(&out[0]).contains(&"stage 89"));
    assert!(texts(&out[1]).contains(&"stage 89") && texts(&out[1]).contains(&"811"));
    assert_eq!(
        out[1]["bars"][0]["aria-valuenow"],
        out[1]["bars"][0]["aria-valuemax"]
    );
}

/// A chart too low or too narrow gives up its axes rather than draw nothing; a waterfall writes its
/// data labels; a gauge without a value does not say 0; small multiples have their one legend.
#[test]
fn the_page_keeps_charts_readable_when_room_or_data_run_short() {
    let months = serde_json::json!([["January", 5], ["February", 9], ["March", 7]]);
    let axes =
        serde_json::json!({"title": {"show": false}, "x_axis": {"title": true}, "y_axis": {"title": true}});
    let small = [
        ("clusteredColumnChart", "col"),
        ("clusteredBarChart", "bar"),
        ("lineChart", "line"),
        ("waterfallChart", "waterfall"),
    ];
    let mut cases = Vec::new();
    for (ty, kind) in small {
        for size in [(200, 54), (60, 200)] {
            cases.push(serde_json::json!({"kind": kind,
                "visual": small_case(ty, size, false, months.clone(), axes.clone())}));
        }
    }
    let falls = serde_json::json!([["a", 1200], ["b", -300], ["c", -15]]);
    cases.push(
        serde_json::json!({"kind": "waterfall", "visual": small_case("waterfallChart", (300, 260), false,
        falls, serde_json::json!({"labels": {"show": true}}))}),
    );
    cases.push(serde_json::json!({"kind": "gauge", "visual": {"name": "g", "type": "gauge", "width": 300, "height": 140,
        "fields": [{"role": "Y", "kind": "measure", "name": "V"}],
        "data": {"status": "ok", "columns": [{"name": "V", "role": "Y", "kind": "measure"}], "rows": [[null]]}}}));
    let mut sum = small_case(
        "clusteredColumnChart",
        (300, 220),
        false,
        serde_json::json!([["a", -40], ["b", 60]]),
        serde_json::json!({"labels": {"show": true}}),
    );
    sum["fields"][0] = serde_json::json!({"role": "Y", "kind": "measure", "table": "T", "name": "V"});
    cases.push(serde_json::json!({"kind": "col", "visual": sum, "format_string": "$#,0"}));
    cases.push(serde_json::json!({"kind": "colS", "visual": {"name": "m", "type": "columnChart", "width": 500, "height": 300,
        "fields": [{"role": "Y", "kind": "measure", "name": "V"}],
        "format": {"small_multiples": {"column": 1, "rows": 1, "columns": 2}},
        "data": {"status": "ok", "columns": [
            {"name": "K", "role": "Category", "kind": "column", "data_type": "string"},
            {"name": "P", "role": "Rows", "kind": "column", "data_type": "string"},
            {"name": "S", "role": "Series", "kind": "column", "data_type": "string"},
            {"name": "V", "role": "Y", "kind": "measure"}],
            "rows": [["a", "p1", "red", 5], ["a", "p1", "sea", 6], ["a", "p2", "sea", 7]]}}}));
    let Some(out) = draw_with_node(&serde_json::json!(cases)) else {
        return;
    };
    for (k, d) in out[..8].iter().enumerate() {
        assert!(
            d["tips"].as_array().is_some_and(|t| !t.is_empty()),
            "{:?}",
            small[k / 2]
        );
    }
    for t in ["1.2K", "-300", "-15", "885"] {
        assert!(texts(&out[8]).contains(&t), "{t}: {:?}", texts(&out[8]));
    }
    assert!(texts(&out[9]).contains(&"(Blank)"), "{:?}", texts(&out[9]));
    // the sign before the currency
    assert!(texts(&out[10]).contains(&"-$40"), "{:?}", texts(&out[10]));
    let multiples = &out[11];
    for t in ["red", "sea"] {
        assert_eq!(texts(multiples).iter().filter(|x| **x == t).count(), 1, "{t}");
    }
    // the series keeps its colour in the panel that lacks the first one
    let sea: Vec<&serde_json::Value> = multiples["tips"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["says"][1] == "sea")
        .map(|t| &t["fill"])
        .collect();
    assert_eq!(sea.len(), 2, "{}", multiples["tips"]);
    assert_eq!(sea[0], sea[1]);
}

/// A chart of 80 categories `C00`…`C79` titled "Sales", the values falling from 80 to 1.
fn many_categories(ty: &str) -> serde_json::Value {
    let rows: Vec<serde_json::Value> = (0..80)
        .map(|i| serde_json::json!([format!("C{i:02}"), 80 - i]))
        .collect();
    serde_json::json!({"name": "c", "type": ty, "title": "Sales", "x": 0, "y": 0, "width": 400, "height": 300,
        "data": {"status": "ok", "columns": [
            {"name": "Category", "role": "Category", "kind": "column", "data_type": "string"},
            {"name": "Amount", "role": "Y", "kind": "measure", "data_type": "double"}], "rows": rows},
        "fields": [{"role": "Category", "kind": "column", "table": "T", "name": "Category"},
            {"role": "Y", "kind": "measure", "table": "T", "name": "Amount"}]})
}

/// The category labels (`C..`) a drawing shows, in order.
fn categories(drawn: &serde_json::Value) -> Vec<String> {
    drawn["texts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t.as_str())
        .filter(|t| t.len() == 3 && t.starts_with('C'))
        .map(str::to_string)
        .collect()
}

fn attr(drawn: &serde_json::Value, list: &str, key: &str) -> f64 {
    drawn[list][0][key]
        .as_str()
        .and_then(|x| x.parse().ok())
        .unwrap_or(f64::NAN)
}

#[test]
fn column_bar_and_combo_charts_scroll_to_their_last_category() {
    let kinds = [
        ("clusteredColumnChart", "col"),
        ("clusteredBarChart", "bar"),
        ("lineClusteredColumnComboChart", "combo"),
    ];
    let cases: Vec<serde_json::Value> = kinds
        .iter()
        .flat_map(|(ty, kind)| {
            [0, 1_000_000].map(
                |scroll| serde_json::json!({"kind": kind, "visual": many_categories(ty), "scroll": scroll}),
            )
        })
        .collect();
    let Some(out) = draw_with_node(&serde_json::Value::Array(cases)) else {
        return;
    };
    for (k, (_, kind)) in kinds.iter().enumerate() {
        let (top, end) = (&out[2 * k], &out[2 * k + 1]);
        let (first, last) = (categories(top), categories(end));
        assert_eq!(
            first.first().map(String::as_str),
            Some("C00"),
            "{kind}: {first:?}"
        );
        assert!(
            !first.contains(&"C79".to_string()),
            "{kind} shows every category: {first:?}"
        );
        // scrolled to the end: the last categories, the last one at the end
        assert_eq!(last.last().map(String::as_str), Some("C79"), "{kind}: {last:?}");
        assert!(!last.contains(&"C00".to_string()), "{kind}: {last:?}");
        // the scroll bar: its role, named after the chart, its value at its end
        let bar = &end["bars"][0];
        assert!(
            bar["aria-label"].as_str().unwrap_or_default().contains("Sales"),
            "{kind}: {bar}"
        );
        assert_eq!(bar["aria-valuenow"], bar["aria-valuemax"], "{kind}: {bar}");
        assert_ne!(bar["aria-valuenow"], top["bars"][0]["aria-valuenow"], "{kind}");
        // the value axis keeps the range of every category read: the largest value (80, the first
        // category's) still fits under the top tick when only the small ones show
        let ticks = |d: &serde_json::Value| -> f64 {
            d["texts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|t| t.as_str()?.parse::<f64>().ok())
                .fold(f64::NAN, f64::max)
        };
        assert!(
            ticks(end) >= 80.0 && ticks(end) == ticks(top),
            "{kind}: {} vs {}",
            ticks(end),
            ticks(top)
        );
    }
}

/// The page draws the analysis lines at the values the data gives (`data.lines`, made from every
/// row), not at those of the points it holds (G309).
#[test]
fn analysis_lines_take_their_values_from_the_data() {
    let line = |ty: &str, kind: &str, format: serde_json::Value, given: serde_json::Value| {
        let mut v = many_categories(ty);
        v["format"] = serde_json::json!({"reference_lines": [format]});
        v["data"]["lines"] = given;
        serde_json::json!({"kind": kind, "visual": v})
    };
    let formats = [
        serde_json::json!({"kind": "average", "column": 1, "color": "#ff00ff"}),
        serde_json::json!({"kind": "percentile", "percentile": 90, "column": 1, "color": "#ff00ff"}),
        serde_json::json!({"kind": "trend", "color": "#ff00ff"}),
    ];
    let given = |v: f64| {
        serde_json::json!([{"column": 1, "average": v, "percentiles": [[90.0, v]],
            "trend": {"order": {"at": 0, "value": v, "slope": 0}}}])
    };
    let kinds = [("lineChart", "line"), ("clusteredColumnChart", "col")];
    let mut cases = Vec::new();
    for (ty, kind) in kinds {
        for f in &formats {
            for g in [given(20.0), given(40.0), given(60.0), serde_json::Value::Null] {
                cases.push(line(ty, kind, f.clone(), g));
            }
        }
    }
    let Some(out) = draw_with_node(&serde_json::Value::Array(cases)) else {
        return;
    };
    let ends = |d: &serde_json::Value| -> (f64, f64) {
        let l = d["lines"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|l| l["stroke"] == "#ff00ff")
            .unwrap_or_else(|| panic!("no line in {}", d["lines"]));
        let y = |k: &str| l[k].as_str().and_then(|x| x.parse().ok()).unwrap_or(f64::NAN);
        (y("y1"), y("y2"))
    };
    for (n, four) in out.chunks(4).enumerate() {
        let ys: Vec<(f64, f64)> = four.iter().map(ends).collect();
        let [a, b, c, own] = ys.as_slice() else {
            panic!("case {n}: {ys:?}");
        };
        assert_eq!(a.0, a.1, "case {n}: level");
        // 20, 40 and 60 at even steps up; without values given, the points' own
        assert!(a.0 - b.0 > 10.0, "case {n}: {ys:?}");
        assert!(((a.0 - b.0) - (b.0 - c.0)).abs() < 1.0, "case {n}: {ys:?}");
        assert!([a, b, c].iter().all(|x| *x != own), "case {n}: {ys:?}");
    }
}

/// G246: the page drawn by the server (high contrast) shows an older position until its next image
/// comes: every move made meanwhile counts from the position held, and the thumb is drawn there.
#[test]
fn moves_over_an_older_image_add_up() {
    // 100 rows of 10 px, 10 in view; the thumb 20 px of a 100 px strip, at the top
    let scroll = serde_json::json!({"visual": "c", "key": "c", "unit": "rows", "first": 0, "shown": 10,
        "count": 100, "all": 100, "step": 10, "per": 1, "thumb_at": 0, "thumb_len": 20,
        "area_x": -90, "area_y": 0, "area_w": 100, "area_h": 100});
    let case = |moves: serde_json::Value| {
        serde_json::json!({"name": "", "width": 100, "height": 100, "moves": moves,
            "drawing": {"asset": "a", "hits": [{"shape": {"rect": [90, 0, 10, 100]}, "scroll": scroll}]}})
    };
    let cases = serde_json::json!([
        case(serde_json::json!([
            ["wheel", 3],
            ["wheel", 3],
            ["key", "PageDown"],
            ["wheel", -1]
        ])),
        // the thumb: 80 px of free track for 90 rows
        case(serde_json::json!([
            ["down", 5],
            ["move", 25],
            ["move", 45],
            ["up", 0],
            ["wheel", 1]
        ])),
        // a second drag, from where the first one left the thumb (40 px down)
        case(serde_json::json!([["down", 5], ["move", 45], ["up", 0]])),
    ]);
    let Some(out) = draw_with_node(&cases) else { return };
    assert_eq!(out[0]["at"], serde_json::json!([3, 6, 16, 15]), "{}", out[0]);
    assert_eq!(out[0]["now"], 15, "{}", out[0]);
    let at = |k: usize| out[1]["at"][k].as_u64().unwrap_or(0);
    assert!(at(1) > 0 && at(1) < at(2), "{}", out[1]);
    assert_eq!(at(4), at(2) + 1, "{}", out[1]);
    // the thumb is drawn where the pointer left it
    let thumb = out[2]["thumb"].as_f64().unwrap_or(f64::NAN);
    assert!((thumb - 40.0).abs() < 1.0, "{}", out[2]);
}

/// A map's places are reached by the keyboard over its picture: named by their tooltips, moved
/// between by the arrows, chosen by Enter; an area of several rings is one shape.
#[test]
fn a_maps_places_are_reached_by_the_keyboard() {
    let select = |name: &str| serde_json::json!({"action": "select", "page": "p1", "visual": "m", "point": [{"c": 0, "v": name}]});
    let map = serde_json::json!({"name": "m", "type": "filledMap", "title": "Sales", "width": 100, "height": 100,
        "interaction": {"selected": {"points": [[{"c": 0, "v": "Peru"}]]}},
        "drawing": {"asset": "a", "hits": [
            {"shape": {"poly": [[-20, 10], [30, 10], [30, 40]], "rings": [[[60, 60], [70, 60], [70, 70]]]},
             "action": select("Chile"), "ctrl": true, "tip": [["Country", "Chile"], ["Total", "5"]]},
            {"shape": {"circle": [50, 50, 5]}, "action": select("Peru"), "ctrl": true, "tip": [["Country", "Peru"]]},
            {"shape": {"circle": [60, 50, 5]}, "same": true},
            {"shape": {"rect": [0, 90, 40, 10]}, "action": null, "ctrl": false, "tip": [["Nowhere", "not found"]]}]}});
    let keys = serde_json::json!([[0, "ArrowRight"], [0, "Enter"], [1, " ", true]]);
    let Some(out) = draw_with_node(&serde_json::json!([{"map": map, "keys": keys}])) else {
        return;
    };
    let d = &out[0];
    // the count of places not found is no place
    let item = |k: usize, of: &str| d["items"][k][of].clone();
    assert_eq!(d["items"].as_array().map(Vec::len), Some(2), "{d}");
    assert_eq!(item(0, "label"), "Country Chile, Total 5");
    assert_eq!(
        (item(0, "checked"), item(1, "checked")),
        ("false".into(), "true".into())
    );
    // the part of the area in the visual
    assert_eq!((item(0, "left"), item(0, "width")), ("0px".into(), "70px".into()));
    assert!(
        d["group"]["aria-label"]
            .as_str()
            .is_some_and(|l| l.contains("Sales"))
    );
    assert_eq!(d["reached"], 1, "the arrow goes to the next place: {d}");
    assert_eq!(d["sent"][0]["point"][0]["v"], "Chile", "{d}");
    assert_eq!(d["sent"][0]["ctrl"], false);
    assert_eq!(
        (&d["sent"][1]["point"][0]["v"], &d["sent"][1]["ctrl"]),
        (&"Peru".into(), &true.into())
    );
    let area = d["areas"][0]["d"].as_str().unwrap_or_default();
    assert_eq!(area.matches('M').count(), 2, "both rings: {d}");
    assert_eq!(d["areas"][0]["tip"][0][1], "Chile");
    // one more piece of a place says what the place says, and is no place of its own
    assert_eq!(
        d["areas"][2]["tip"],
        serde_json::json!([["Country", "Peru"]]),
        "{d}"
    );
}

/// G256: the sideways bar of a visual read from right to left starts at its right; the left key, a drag
/// to the left and a press on the track at its left go on.
#[test]
fn a_bar_read_from_right_to_left_goes_on_to_the_left() {
    let scroll = serde_json::json!({"visual": "c", "key": "c", "unit": "columns", "across": true, "reversed": true,
        "first": 0, "shown": 10, "count": 100, "all": 100, "step": 10, "per": 1, "thumb_at": 80, "thumb_len": 20,
        "area_x": 0, "area_y": -90, "area_w": 100, "area_h": 100});
    let case = |moves: serde_json::Value| {
        serde_json::json!({"name": "", "width": 100, "height": 100, "moves": moves,
            "drawing": {"asset": "a", "hits": [{"shape": {"rect": [0, 90, 100, 10]}, "scroll": scroll}]}})
    };
    let cases = serde_json::json!([
        case(serde_json::json!([
            ["key", "ArrowLeft"],
            ["key", "ArrowLeft"],
            ["key", "ArrowRight"]
        ])),
        case(serde_json::json!([["down", 85], ["move", 45], ["up", 0]])),
        case(serde_json::json!([["down", 5]])),
    ]);
    let Some(out) = draw_with_node(&cases) else { return };
    assert_eq!(out[0]["at"], serde_json::json!([1, 2, 1]), "{}", out[0]);
    assert!(out[1]["now"].as_u64().unwrap_or(0) > 0, "{}", out[1]);
    // 40 px to the left of where it was
    let thumb = out[1]["thumb"].as_f64().unwrap_or(f64::NAN);
    assert!((thumb - 40.0).abs() < 1.0, "{}", out[1]);
    assert!(out[2]["now"].as_u64().unwrap_or(0) > 0, "{}", out[2]);
}

#[test]
fn a_waterfalls_breakdown_scrolls_to_its_last_step() {
    // 30 months × 3 regions: each month after the first steps by the regions' changes
    let mut rows = Vec::new();
    for m in 0..30 {
        for (k, region) in ["North", "South", "East"].iter().enumerate() {
            rows.push(serde_json::json!([
                format!("M{m:02}"),
                region,
                (m * 7 + k * 5) % 17 + m
            ]));
        }
    }
    let visual = serde_json::json!({"name": "w", "type": "waterfallChart", "title": "Bridge", "x": 0, "y": 0, "width": 500, "height": 300,
        "data": {"status": "ok", "columns": [
            {"name": "Month", "role": "Category", "kind": "column", "data_type": "string"},
            {"name": "Region", "role": "Breakdown", "kind": "column", "data_type": "string"},
            {"name": "Amount", "role": "Y", "kind": "measure", "data_type": "double"}], "rows": rows}, "fields": []});
    let cases = serde_json::json!([{"kind": "waterfall", "visual": visual, "scroll": 0}, {"kind": "waterfall", "visual": visual, "scroll": 1_000_000}]);
    let Some(out) = draw_with_node(&cases) else { return };
    let months = |d: &serde_json::Value| -> Vec<String> {
        d["texts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t.as_str())
            .filter(|t| t.len() == 3 && t.starts_with('M'))
            .map(str::to_string)
            .collect()
    };
    let (top, end) = (months(&out[0]), months(&out[1]));
    assert_eq!(top.first().map(String::as_str), Some("M00"), "{top:?}");
    assert!(!top.contains(&"M29".to_string()), "every step shows: {top:?}");
    // the last step drawn is the last month's own column
    assert_eq!(end.last().map(String::as_str), Some("M29"), "{end:?}");
    assert!(!end.contains(&"M00".to_string()), "{end:?}");
    let bar = &out[1]["bars"][0];
    assert!(
        bar["aria-label"].as_str().unwrap_or_default().contains("Bridge"),
        "{bar}"
    );
    assert_eq!(bar["aria-valuenow"], bar["aria-valuemax"], "{bar}");
}

#[test]
fn a_charts_thumb_follows_the_category_range() {
    let cases: Vec<serde_json::Value> = [0, 30, 1_000_000]
        .iter()
        .map(|scroll| serde_json::json!({"kind": "col", "visual": many_categories("clusteredColumnChart"), "scroll": scroll}))
        .collect();
    let Some(out) = draw_with_node(&serde_json::Value::Array(cases)) else {
        return;
    };
    let x = |k: usize| attr(&out[k], "thumbs", "x");
    let (start, track, w) = (
        attr(&out[0], "tracks", "x"),
        attr(&out[0], "tracks", "width"),
        attr(&out[0], "thumbs", "width"),
    );
    // the thumb's length is the share of the categories shown, of all 80
    let shown = categories(&out[0]).len() as f64;
    assert!(
        (w - track * shown / 80.0).abs() < 1.0,
        "thumb {w} on {track}, {shown} shown"
    );
    // it starts at the track's start, moves with the reader's place and ends at the track's end
    assert!(
        (x(0) - start).abs() < 0.5 && x(0) < x(1) && x(1) < x(2),
        "{} {} {}",
        x(0),
        x(1),
        x(2)
    );
    assert!(
        (x(2) + w - (start + track)).abs() < 0.5,
        "thumb ends at {}, track at {}",
        x(2) + w,
        start + track
    );
}

/// A waterfall over months `M00`… with a breakdown by region, `months` × 3 rows, named `names`.
fn waterfall(months: usize, names: &dyn Fn(usize) -> String, regions: [&str; 3]) -> serde_json::Value {
    let mut rows = Vec::new();
    for m in 0..months {
        for (k, region) in regions.iter().enumerate() {
            rows.push(serde_json::json!([names(m), region, (m * 7 + k * 5) % 17 + m]));
        }
    }
    serde_json::json!({"name": "w", "type": "waterfallChart", "title": "Bridge", "x": 0, "y": 0, "width": 500, "height": 300,
        "data": {"status": "ok", "columns": [
            {"name": "Month", "role": "Category", "kind": "column", "data_type": "string"},
            {"name": "Region", "role": "Breakdown", "kind": "column", "data_type": "string"},
            {"name": "Amount", "role": "Y", "kind": "measure", "data_type": "double"}], "rows": rows}, "fields": []})
}

#[test]
fn a_waterfalls_breakdown_scrolls_over_the_fluent_2_bar() {
    // under Fluent 2 the breakdown's scroll bar is the renderer's thinner, translucent one
    // (axes.rs `stepped_scroll_bar`): 8 px, its track #e1e1e1 at 0.5 and its thumb black at 0.24;
    // the classic look keeps the opaque 9 px bar
    let visual = waterfall(30, &|m| format!("M{m:02}"), ["North", "South", "East"]);
    let cases = serde_json::json!([
        {"kind": "waterfall", "visual": visual, "scroll": 0, "theme": {"fluent2": true}},
        {"kind": "waterfall", "visual": visual, "scroll": 0}]);
    let Some(out) = draw_with_node(&cases) else { return };
    let (fluent, classic) = (&out[0], &out[1]);
    let rect = |d: &serde_json::Value, fill: &str| -> Option<serde_json::Value> {
        d["rects"].as_array()?.iter().find(|r| r["fill"] == fill).cloned()
    };
    let (track, thumb) = (rect(fluent, "#e1e1e1"), rect(fluent, "#000000"));
    let (track, thumb) = (track.unwrap_or_default(), thumb.unwrap_or_default());
    assert_eq!(track["height"], "8", "{track}");
    assert_eq!(track["fill-opacity"], "0.5", "{track}");
    assert_eq!(thumb["height"], "8", "{thumb}");
    assert_eq!(thumb["fill-opacity"], "0.24", "{thumb}");
    assert!(
        fluent["thumbs"].as_array().is_some_and(Vec::is_empty),
        "{}",
        fluent["thumbs"]
    );
    // the scroll bar control lies over the thinner bar, and still scrolls the steps
    assert_eq!(
        fluent["bars"].as_array().map(Vec::len),
        Some(1),
        "{}",
        fluent["bars"]
    );
    assert_eq!(attr(classic, "thumbs", "height"), 9.0);
    assert!(rect(classic, "#000000").is_none());
}

#[test]
fn a_waterfalls_first_turned_label_moves_its_plot_right() {
    // a breakdown that fits turns its labels 35°; a first label too long to fit left of its bar
    // moves the plot right, as the renderer does (charts.rs `turned_plot_left`): 53.23 px from
    // the body's left instead of the value axis' width
    let long = waterfall(4, &|m| format!("Central metropolitan area {m}"), ["N", "S", "E"]);
    let short = waterfall(4, &|m| format!("A{m}"), ["N", "S", "E"]);
    let cases = serde_json::json!([{"kind": "waterfall", "visual": long, "scroll": 0},
        {"kind": "waterfall", "visual": short, "scroll": 0}]);
    let Some(out) = draw_with_node(&cases) else { return };
    let left = |d: &serde_json::Value| -> f64 {
        d["rects"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r["x"].as_str()?.parse::<f64>().ok())
            .fold(f64::INFINITY, f64::min)
    };
    assert!(
        out[0]["bars"].as_array().is_some_and(Vec::is_empty),
        "the steps fit"
    );
    let (moved, kept) = (left(&out[0]), left(&out[1]));
    assert!(moved >= 53.23 && moved > kept + 15.0, "{moved} vs {kept}");
}

/// A column chart split into small multiples `M0000`… over the rows of multiples `from..to` (3
/// categories each, listed from the last multiple, so the grid orders them itself), the snapshot
/// saying whether more rows follow.
fn multiples(from: usize, to: usize, truncated: bool) -> serde_json::Value {
    let rows: Vec<serde_json::Value> = (from..to)
        .rev()
        .flat_map(|m| (0..3).map(move |c| serde_json::json!([format!("M{m:04}"), format!("C{c}"), m + c])))
        .collect();
    serde_json::json!({"name": "m", "type": "clusteredColumnChart", "title": "Split", "x": 0, "y": 0, "width": 600, "height": 400,
        "format": {"small_multiples": {"column": 0}},
        "data": {"status": "ok", "truncated": truncated, "columns": [
            {"name": "Region", "role": "Rows", "kind": "column", "data_type": "string"},
            {"name": "Category", "role": "Category", "kind": "column", "data_type": "string"},
            {"name": "Amount", "role": "Y", "kind": "measure", "data_type": "double"}], "rows": rows}, "fields": []})
}

#[test]
fn small_multiples_scroll_through_every_multiple() {
    // 100 multiples: the grid shows 36 in their values' order and scrolls by rows of panels to the
    // last, as the renderer's grid does
    let v = multiples(0, 100, false);
    let cases = serde_json::json!([{"kind": "col", "visual": v, "scroll": 0},
        {"kind": "col", "visual": v, "scroll": 1_000_000}]);
    let Some(out) = draw_with_node(&cases) else { return };
    let titles = |d: &serde_json::Value| -> Vec<String> {
        d["titles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t.as_str().map(str::to_string))
            .collect()
    };
    let (top, end) = (titles(&out[0]), titles(&out[1]));
    assert_eq!(top.first().map(String::as_str), Some("M0000"), "{top:?}");
    assert!(top.len() >= 36 && top.len() < 100, "{top:?}");
    assert_eq!(end.last().map(String::as_str), Some("M0099"), "{end:?}");
    assert!(!end.contains(&"M0000".to_string()), "{end:?}");
    let bar = &out[1]["bars"][0];
    assert!(
        bar["aria-label"]
            .as_str()
            .unwrap_or_default()
            .contains("small multiples"),
        "{bar}"
    );
    assert_eq!(bar["aria-valuenow"], bar["aria-valuemax"], "{bar}");
}

#[test]
fn small_multiples_read_their_window_past_the_snapshot() {
    // the snapshot holds the first 334 of 3,000 multiples; the window the view's `rows` gave
    // (`data.multiples`) puts its multiples at their place: scrolled to the end, the last one
    let snap = multiples(0, 334, true);
    let mut window = multiples(2964, 3000, false)["data"].clone();
    window["multiples"] = serde_json::json!({"all": 3000, "offset": 2964, "count": 36});
    let cases = serde_json::json!([
        {"kind": "col", "visual": snap, "scroll": 1_000_000, "window": window, "asked": 2964},
        {"kind": "col", "visual": snap, "scroll": 1_000_000}]);
    let Some(out) = draw_with_node(&cases) else { return };
    let titles: Vec<String> = out[0]["titles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t.as_str().map(str::to_string))
        .collect();
    assert_eq!(titles.last().map(String::as_str), Some("M2999"), "{titles:?}");
    let bar = &out[0]["bars"][0];
    let max: usize = bar["aria-valuemax"]
        .as_str()
        .and_then(|x| x.parse().ok())
        .unwrap_or(0);
    assert!(max > 2900, "the range spans every multiple: {bar}");
    assert_eq!(bar["aria-valuenow"], bar["aria-valuemax"], "{bar}");
    // without the window, the panels past the snapshot's are blank, the range already the snapshot's
    let blank: Vec<String> = out[1]["titles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t.as_str().map(str::to_string))
        .collect();
    assert!(!blank.contains(&"M2999".to_string()), "{blank:?}");
}

/// Two values the model's language keeps apart by case are two on the page: one ticked in a slicer,
/// one marked by a click, one coloured (G293). The engine names a value as the rows spell it.
#[test]
fn the_page_keeps_apart_values_that_differ_by_case() {
    let rows = serde_json::json!([["ILIK", 2], ["ilik", 1]]);
    let category =
        serde_json::json!({"name": "W", "role": "Category", "kind": "column", "data_type": "string"});
    let amount = serde_json::json!({"name": "N", "role": "Y", "kind": "measure", "data_type": "double"});
    let visual = |ty: &str, columns: serde_json::Value, rows: &serde_json::Value| {
        serde_json::json!({"name": "c", "type": ty, "title": "V", "x": 0, "y": 0, "width": 600, "height": 400,
            "data": {"status": "ok", "columns": columns, "rows": rows}, "fields": []})
    };
    let mut slicer = visual(
        "slicer",
        serde_json::json!([category]),
        &serde_json::json!([["ILIK"], ["ilik"]]),
    );
    slicer["slicer"] = serde_json::json!({"mode": "list", "selected": ["ILIK"]});
    let mut chart = visual(
        "clusteredColumnChart",
        serde_json::json!([category, amount]),
        &rows,
    );
    chart["format"] =
        serde_json::json!({"series_colors": [{"column": 0, "value": "ILIK", "color": "#010203"}]});
    chart["interaction"] =
        serde_json::json!({"selected": {"points": [[{"c": 0, "v": "ILIK"}]], "rows": [0]}});
    let cases = serde_json::json!([{"kind": "slicer", "visual": slicer}, {"kind": "col", "visual": chart}]);
    let Some(out) = draw_with_node(&cases) else {
        return;
    };
    assert_eq!(
        out[0]["checks"],
        serde_json::json!([["ILIK", "true"], ["ilik", "false"]]),
        "{}",
        out[0]
    );
    let rects = out[1]["rects"].as_array().unwrap();
    let coloured = rects.iter().filter(|r| r["fill"] == "#010203").count();
    let faded = rects.iter().filter(|r| r["opacity"] == "0.4").count();
    assert_eq!((coloured, faded), (1, 1), "{}", out[1]);
}

/// Texts are listed in the order the engine gives with a column (`data.columns[].order`: its
/// language's and its sort-by column's), not in the browser's: a legend, a matrix's columns, small
/// multiples, and a slicer's selected values that no row holds.
#[test]
fn the_page_lists_texts_in_the_engines_order() {
    let col = |name: &str, role: &str, order: Option<serde_json::Value>| {
        let mut c = serde_json::json!({"name": name, "role": role, "kind": "column", "data_type": "string"});
        if let Some(o) = order {
            c["order"] = o;
        }
        c
    };
    let visual = |ty: &str, columns: Vec<serde_json::Value>, rows: serde_json::Value| {
        serde_json::json!({"name": "c", "type": ty, "title": "V", "x": 0, "y": 0, "width": 600, "height": 400,
            "data": {"status": "ok", "columns": columns, "rows": rows}, "fields": []})
    };
    let amount =
        |role: &str| serde_json::json!({"name": "N", "role": role, "kind": "measure", "data_type": "double"});
    // Turkish: ILIK, ışık, ilik
    let turkish = serde_json::json!([["x", "ilik", 1], ["x", "ILIK", 2], ["x", "ışık", 3]]);
    let mut slicer = visual(
        "slicer",
        vec![col("W", "Values", Some("rows".into()))],
        serde_json::json!([["ILIK"], ["ilik"]]),
    );
    slicer["slicer"] = serde_json::json!({"mode": "list", "selected": ["ışık"], "missing": [["ışık", 1]]});
    let cases = serde_json::json!([
        {"kind": "col", "visual": visual("clusteredColumnChart",
            vec![col("C", "Category", None), col("W", "Series", Some(serde_json::json!([1, 2, 0]))), amount("Y")], turkish.clone())},
        {"kind": "matrix", "visual": visual("pivotTable",
            vec![col("C", "Rows", None), col("W", "Columns", Some(serde_json::json!([1, 2, 0]))), amount("Values")], turkish.clone())},
        // (the rows come in the order)
        {"kind": "matrix", "visual": visual("pivotTable",
            vec![col("C", "Rows", None), col("W", "Columns", Some("rows".into())), amount("Values")], turkish)},
        {"kind": "slicer", "visual": slicer},
    ]);
    let Some(out) = draw_with_node(&cases) else {
        return;
    };
    let words = |drawn: &serde_json::Value| -> Vec<String> {
        let mut all: Vec<String> = drawn["texts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t.as_str())
            .filter(|t| ["ILIK", "ışık", "ilik"].contains(t))
            .map(str::to_string)
            .collect();
        all.dedup();
        all
    };
    let want = ["ILIK", "ışık", "ilik"];
    assert_eq!(words(&out[0]), want, "a legend: {}", out[0]);
    assert_eq!(words(&out[1]), want, "a matrix: {}", out[1]);
    assert_eq!(
        words(&out[2]),
        ["ilik", "ILIK", "ışık"],
        "as the rows: {}",
        out[2]
    );
    assert_eq!(words(&out[3]), want, "a slicer: {}", out[3]);
}

// --- what the page draws as the renderer does (G315, G165) --------------------------------------

/// The size of the text `t` drawn (0: not drawn).
fn size_of(drawn: &serde_json::Value, t: &str) -> f64 {
    drawn["spans"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|s| s["text"] == t)
        .and_then(|s| s["px"].as_f64())
        .unwrap_or(0.0)
}

/// A visual of type `ty` over `cols` (`name`, `role`, a measure or not) and `rows`.
fn case_of(
    ty: &str,
    (w, h): (u32, u32),
    cols: &[(&str, &str, bool)],
    rows: serde_json::Value,
    format: serde_json::Value,
) -> serde_json::Value {
    let cols: Vec<serde_json::Value> = cols
        .iter()
        .map(|(n, role, measure)| {
            let (kind, ty) = if *measure {
                ("measure", "double")
            } else {
                ("column", "string")
            };
            serde_json::json!({"name": n, "role": role, "kind": kind, "data_type": ty})
        })
        .collect();
    let fields: Vec<serde_json::Value> = cols
        .iter()
        .map(|c| serde_json::json!({"role": c["role"], "kind": c["kind"], "table": "T", "name": c["name"]}))
        .collect();
    serde_json::json!({"name": "c", "type": ty, "x": 0, "y": 0, "width": w, "height": h, "format": format,
        "fields": fields, "data": {"status": "ok", "columns": cols, "rows": rows}})
}

const FLUENT2: &str = r##"{"fluent2": true, "foreground": "#242424", "background": "#FFFFFF"}"##;

fn fluent2() -> serde_json::Value {
    serde_json::from_str(FLUENT2).unwrap()
}

#[test]
fn a_treemaps_details_sit_in_their_groups_blocks() {
    let rows = serde_json::json!([
        ["North", "Oslo", 40],
        ["South", "Rome", 70],
        ["North", "Bergen", 20],
        ["South", "Bari", 30]
    ]);
    let cols = [
        ("Region", "Group", false),
        ("City", "Details", false),
        ("V", "Values", true),
    ];
    let format = serde_json::json!({"legend": {"show": true, "position": "bottom"}});
    let v = case_of("treemap", (500, 400), &cols, rows, format);
    let Some(out) = draw_with_node(&serde_json::json!([{"kind": "treemap", "visual": v}])) else {
        return;
    };
    let d = &out[0];
    for t in ["Oslo", "Rome", "Bergen", "Bari"] {
        assert_eq!(
            texts(d).iter().filter(|x| **x == t).count(),
            1,
            "{t}: {:?}",
            texts(d)
        );
    }
    // each group: its block's name and its legend entry
    for t in ["North", "South"] {
        assert_eq!(
            texts(d).iter().filter(|x| **x == t).count(),
            2,
            "{t}: {:?}",
            texts(d)
        );
    }
    // a colour a group, the larger group's first
    let tiles: Vec<(&str, &str)> = d["tips"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["tag"] == "rect" && t["says"].as_array().is_some_and(|s| s.len() == 2))
        .map(|t| (t["says"][0].as_str().unwrap(), t["fill"].as_str().unwrap()))
        .collect();
    let of = |name: &str| {
        tiles
            .iter()
            .find(|t| t.0 == name)
            .unwrap_or_else(|| panic!("{name}: {tiles:?}"))
            .1
    };
    assert_eq!(tiles.len(), 4, "{tiles:?}");
    assert_eq!(of("South Rome"), of("South Bari"));
    assert_eq!(of("North Oslo"), of("North Bergen"));
    assert_ne!(of("South Rome"), of("North Oslo"));
}

#[test]
fn a_donuts_hole_says_its_total_under_fluent_2() {
    let rows = serde_json::json!([["a", 400], ["b", 235]]);
    let donut = |size| small_case("donutChart", size, false, rows.clone(), serde_json::json!({}));
    let Some(out) = draw_with_node(&serde_json::json!([
        {"kind": "donut", "visual": donut((400, 400)), "theme": fluent2()},
        {"kind": "donut", "visual": donut((400, 400))},
        {"kind": "donut", "visual": donut((110, 110)), "theme": fluent2()},
        {"kind": "pie", "visual": donut((400, 400)), "theme": fluent2()}
    ])) else {
        return;
    };
    assert!(size_of(&out[0], "635") > 20.0, "{:?}", texts(&out[0]));
    for d in &out[1..] {
        assert!(!texts(d).contains(&"635"), "{:?}", texts(d));
    }
}

#[test]
fn a_scatters_points_are_named_apart() {
    let rows: Vec<serde_json::Value> = (0..14)
        .map(|i| serde_json::json!([format!("City {i}"), i % 7, (i * 5) % 9]))
        .collect();
    let cols = [("City", "Category", false), ("A", "X", true), ("B", "Y", true)];
    let v = |show: bool| {
        let format = serde_json::json!({"scatter": {"category_labels": {"show": show}}});
        case_of("scatterChart", (420, 320), &cols, serde_json::json!(rows), format)
    };
    let Some(out) = draw_with_node(&serde_json::json!([
        {"kind": "scatter", "visual": v(true)}, {"kind": "scatter", "visual": v(false)}
    ])) else {
        return;
    };
    let named: Vec<(f64, f64)> = out[0]["spans"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["text"].as_str().is_some_and(|t| t.starts_with("City ")))
        .map(|s| (s["x"].as_f64().unwrap(), s["y"].as_f64().unwrap()))
        .collect();
    assert!(named.len() > 7, "{:?}", texts(&out[0]));
    for (i, a) in named.iter().enumerate() {
        for b in named.iter().skip(i + 1) {
            assert!((a.0 - b.0).abs() > 20.0 || (a.1 - b.1).abs() > 9.0, "{a:?} {b:?}");
        }
    }
    assert!(!texts(&out[1]).iter().any(|t| t.starts_with("City ")));
}

#[test]
fn a_ribbon_chart_has_its_ribbons_and_ranks_its_columns() {
    let rows = serde_json::json!([
        ["Northern", "x", 10],
        ["Northern", "y", 30],
        ["Southern", "x", 40],
        ["Southern", "y", 20],
        ["Western", "x", 15],
        ["Western", "y", 25]
    ]);
    let v = |w: u32, format| small_case("ribbonChart", (w, 260), true, rows.clone(), format);
    let off = serde_json::json!({"ribbon": {"show": false}, "legend": {"show": false}});
    let Some(out) = draw_with_node(&serde_json::json!([
        {"kind": "ribbon", "visual": v(420, serde_json::json!({}))},
        {"kind": "ribbon", "visual": v(420, off.clone())},
        {"kind": "ribbon", "visual": v(90, off)}
    ])) else {
        return;
    };
    // a ribbon per series between two columns, see-through
    let ribbons = |d: &serde_json::Value| {
        d["paths"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["fill-opacity"].as_str().is_some_and(|o| o != "1"))
            .count()
    };
    assert_eq!((ribbons(&out[0]), ribbons(&out[1])), (4, 0));
    assert_eq!(points(&out[0]), 6);
    // the larger series is on top, whichever it is
    let tops: Vec<(String, f64)> = out[0]["tips"]
        .as_array()
        .unwrap()
        .iter()
        .zip(
            out[0]["rects"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r["fill"].as_str().is_some_and(|f| f.starts_with('#'))),
        )
        .map(|(t, r)| {
            let says = format!(
                "{} {}",
                t["says"][0].as_str().unwrap(),
                t["says"][1].as_str().unwrap()
            );
            (says, r["y"].as_str().unwrap().parse().unwrap())
        })
        .collect();
    let y = |n: &str| {
        tops.iter()
            .find(|t| t.0 == n)
            .unwrap_or_else(|| panic!("{n}: {tops:?}"))
            .1
    };
    assert!(
        y("Northern y") < y("Northern x") && y("Southern x") < y("Southern y"),
        "{tops:?}"
    );
    // a narrow one keeps its first name whole
    assert!(texts(&out[2]).contains(&"Northern"), "{:?}", texts(&out[2]));
}

#[test]
fn lines_join_their_points_as_their_style_says() {
    let rows = serde_json::json!([["a", 10], ["b", 40], ["c", 15], ["d", 30]]);
    let cases: Vec<serde_json::Value> = ["linear", "smooth", "step"]
        .iter()
        .map(|c| {
            let f = serde_json::json!({"lines": {"chart_type": c}});
            serde_json::json!({"kind": "area", "visual": small_case("areaChart", (400, 260), false, rows.clone(), f)})
        })
        .collect();
    let Some(out) = draw_with_node(&serde_json::json!(cases)) else {
        return;
    };
    // the line and its area alike
    let count = |d: &serde_json::Value, c: char| -> Vec<usize> {
        d["paths"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["d"].as_str().unwrap_or("").matches(c).count())
            .collect()
    };
    assert_eq!(count(&out[0], 'C'), [0, 0]);
    assert_eq!(count(&out[1], 'C'), [3, 3]);
    let (straight, steps) = (count(&out[0], 'L'), count(&out[2], 'L'));
    assert!(
        steps.iter().zip(&straight).all(|(s, l)| s > l),
        "{steps:?} {straight:?}"
    );
}

#[test]
fn fluent_2_titles_cards_and_kpis_take_the_renderers_sizes() {
    let headed = serde_json::json!({"title": {"show": true}, "subtitle": {"show": true}});
    let cat = [("Region", "Category", false), ("Sales", "Y", true)];
    let rows = serde_json::json!([["a", 10], ["b", 20]]);
    let column = case_of("columnChart", (400, 260), &cat, rows, headed.clone());
    let gauge = case_of(
        "gauge",
        (300, 260),
        &[("Sales", "Y", true)],
        serde_json::json!([[10]]),
        headed,
    );
    let tiles = [("Sales", "Data", true), ("Cost", "Data", true)];
    let card = case_of(
        "cardVisual",
        (200, 300),
        &tiles,
        serde_json::json!([[12, 34]]),
        serde_json::json!({}),
    );
    let trend = [
        ("Month", "TrendLine", false),
        ("Sales", "Indicator", true),
        ("Target", "Goal", true),
    ];
    let kpi = case_of(
        "kpi",
        (400, 300),
        &trend,
        serde_json::json!([["a", 70, 100], ["b", 87, 100]]),
        serde_json::json!({}),
    );
    let Some(out) = draw_with_node(&serde_json::json!([
        {"kind": "colS", "visual": column, "theme": fluent2()},
        {"kind": "gauge", "visual": gauge, "theme": fluent2()},
        {"kind": "cardNew", "visual": card, "theme": fluent2()},
        {"kind": "cardNew", "visual": card, "theme": {}},
        {"kind": "kpi", "visual": kpi, "theme": fluent2()},
        {"kind": "kpi", "visual": kpi, "theme": {}}
    ])) else {
        return;
    };
    let head: Vec<&str> = out[0]["heads"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t.as_str())
        .collect();
    assert_eq!(head, ["Sales", "by Region"]);
    // without a "by" part, no subtitle
    assert_eq!(out[1]["heads"], serde_json::json!(["Sales"]));
    // two tiles beside each other in a tall card, where the themed look stacks them
    let at = |d: &serde_json::Value, t: &str, k: &str| {
        d["spans"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["text"] == t)
            .unwrap()[k]
            .as_f64()
            .unwrap()
    };
    assert!(at(&out[2], "34", "x") > at(&out[2], "12", "x"));
    assert_eq!(at(&out[3], "34", "x"), at(&out[3], "12", "x"));
    assert!(size_of(&out[2], "12") < size_of(&out[3], "12"));
    // a smaller value over a larger goal than the themed look's
    let goal = |d: &serde_json::Value| {
        let t = texts(d)
            .into_iter()
            .find(|t| t.starts_with("Goal"))
            .unwrap()
            .to_string();
        size_of(d, &t)
    };
    assert!(
        size_of(&out[4], "87") < size_of(&out[5], "87"),
        "{:?}",
        texts(&out[4])
    );
    assert!(goal(&out[4]) > goal(&out[5]));
}

#[test]
fn panels_share_one_value_scale_and_draw_every_category() {
    let rows: Vec<serde_json::Value> = (0..4)
        .flat_map(|p| {
            (0..12).map(move |i| serde_json::json!([format!("k{i:02}"), format!("p{p}"), (p + 1) * (10 + i)]))
        })
        .collect();
    let cols = [("K", "Category", false), ("P", "Rows", false), ("V", "Y", true)];
    let format = serde_json::json!({"small_multiples": {"column": 1, "rows": 2, "columns": 2}});
    let case = |ty: &str, kind: &str| serde_json::json!({"kind": kind, "visual": case_of(ty, (420, 400), &cols, serde_json::json!(rows), format.clone())});
    let Some(out) = draw_with_node(&serde_json::json!([
        case("clusteredBarChart", "bar"),
        case("clusteredColumnChart", "col")
    ])) else {
        return;
    };
    for (d, bars) in out.iter().zip([true, false]) {
        // no category left out behind a bar no one can use
        assert_eq!(points(d), rows.len());
        assert_eq!(d["thumbs"], serde_json::json!([]));
        // the largest mark of a panel is as long as its values are, against the other panels'
        let k = if bars { "width" } else { "height" };
        let longest: Vec<f64> = d["rects"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["fill"].as_str().is_some_and(|f| f.starts_with('#')))
            .map(|r| r[k].as_str().unwrap().parse::<f64>().unwrap())
            .collect::<Vec<_>>()
            .chunks(12)
            .map(|c| c.iter().copied().fold(0.0, f64::max))
            .collect();
        assert_eq!(longest.len(), 4);
        assert!(longest.windows(2).all(|w| w[1] > w[0] * 1.15), "{longest:?}");
        // the scale's labels once for two panels
        let zeros = texts(d).iter().filter(|t| **t == "0").count();
        assert_eq!(zeros, 2, "{:?}", texts(d));
    }
}

/// The panels of a small multiple write each value with its own dynamic format, as the whole chart
/// does.
#[test]
fn a_panels_values_keep_their_own_formats() {
    let mut v = multiples(0, 2, false);
    v["data"]["rows"] = serde_json::json!([["M0", "C0", 250_000], ["M1", "C0", 2_500_000]]);
    v["data"]["formats"] = serde_json::json!({"texts": ["#,0, \"k€\"", "#,0,,.0 \"M€\""],
        "columns": [{"c": 2, "rows": [0, 1], "total": 1}]});
    v["format"]["data_labels"] = serde_json::json!(true);
    v["format"]["labels"] = serde_json::json!({"show": true, "display_units": 1});
    let cases = serde_json::json!([{"kind": "col", "visual": v}]);
    let Some(out) = draw_with_node(&cases) else { return };
    let told = out[0]["tips"].to_string().replace('\u{a0}', " ");
    for t in ["250 k€", "2.5 M€"] {
        assert!(told.contains(t), "{t} in {told}");
        let drawn = texts(&out[0]).iter().any(|x| x.replace('\u{a0}', " ") == t);
        assert!(drawn, "{t} in {:?}", texts(&out[0]));
    }
}

/// A field hidden in the visual (a visual calculation's input) stays in the data and is not drawn, as
/// in the renderer.
#[test]
fn a_hidden_field_is_not_drawn() {
    let mut cases = Vec::new();
    for (ty, kind) in [("clusteredColumnChart", "col"), ("tableEx", "table")] {
        let mut v = small_case(
            ty,
            (500, 300),
            false,
            serde_json::json!([]),
            serde_json::json!({}),
        );
        let cols = v["data"]["columns"].as_array_mut().unwrap();
        cols.insert(
            1,
            serde_json::json!({"name": "Input", "role": "Y", "kind": "measure", "data_type": "double", "hidden": true}),
        );
        v["data"]["rows"] = serde_json::json!([["a", 777, 2], ["b", 888, 3]]);
        v["data"]["totals"] = serde_json::json!([null, 1665, 5]);
        v["data"]["cell_styles"] = serde_json::json!([{"r": 0, "c": 2, "bg": "#FF00FF", "fill": "#FF00FF"}]);
        v["data"]["formats"] =
            serde_json::json!({"texts": ["0 \"kg\""], "columns": [{"c": 2, "rows": [0, 0], "total": 0}]});
        cases.push(serde_json::json!({"kind": kind, "visual": v}));
    }
    let Some(out) = draw_with_node(&serde_json::json!(cases)) else {
        return;
    };
    for d in &out {
        let all = d.to_string();
        for hidden in ["Input", "777", "888", "1665", "1,665"] {
            assert!(!all.contains(hidden), "{hidden} in {all}");
        }
        assert!(all.contains("2 kg") && all.contains("#ff00ff"), "{all}");
    }
}

/// A total that was not computed says so in its place, in a table and in a matrix: the page adds the rows up only for
/// the columns that do not say so (`total_missing`).
#[test]
fn a_total_not_computed_is_said_in_its_place() {
    let table = serde_json::json!({"name": "t", "type": "tableEx", "width": 400, "height": 240, "data": {"status": "ok",
        "rows": [["a", 7.5, 1], ["b", 3.25, 2], ["c", 9, 4]], "columns": [
            {"name": "K", "role": "Values", "kind": "column", "data_type": "string"},
            {"name": "Average", "role": "Values", "kind": "measure", "data_type": "double", "total_missing": [[0, 0]]},
            {"name": "Units", "role": "Values", "kind": "measure", "data_type": "double"}]}});
    let matrix = serde_json::json!({"name": "m", "type": "pivotTable", "width": 500, "height": 240, "data": {"status": "ok",
        "rows": [["a", "x", 7.5], ["a", "y", 3.25], ["b", "x", 9]], "columns": [
            {"name": "K", "role": "Rows", "kind": "column", "data_type": "string"},
            {"name": "C", "role": "Columns", "kind": "column", "data_type": "string"},
            {"name": "Average", "role": "Values", "kind": "measure", "data_type": "double",
             "total_missing": [[0, 0], [0, 1], [1, 0]]}]}});
    let Some(out) = draw_with_node(&serde_json::json!([
        {"kind": "table", "visual": table}, {"kind": "matrix", "visual": matrix}]))
    else {
        return;
    };
    let not = |d: &serde_json::Value| texts(d).iter().filter(|t| **t == "Not computed").count();
    assert_eq!((not(&out[0]), not(&out[1])), (1, 5), "{out:?}");
    assert!(texts(&out[0]).contains(&"7"), "{:?}", texts(&out[0]));
    for t in ["19.75", "10.75", "16.5", "9.00"] {
        assert!(!out.iter().any(|d| texts(d).contains(&t)), "{t}: {out:?}");
    }
}

/// The parts of a whole, the ribbon's columns, the trends and the KPI read every category or series,
/// as the renderer's.
#[test]
fn the_page_counts_every_category_and_series() {
    let many: Vec<serde_json::Value> = (0..100)
        .map(|i| serde_json::json!([format!("k{i:03}"), 10]))
        .collect();
    let by: Vec<serde_json::Value> = (0..100)
        .map(|i| serde_json::json!([format!("k{i:03}"), "x", 10]))
        .collect();
    let days: Vec<serde_json::Value> = (0..365)
        .map(|i| serde_json::json!([format!("d{i:03}"), 1000 + i]))
        .collect();
    let series: Vec<serde_json::Value> = (0..3)
        .flat_map(|k| {
            (0..20).map(move |s| serde_json::json!([format!("k{k}"), format!("s{s:02}"), 10 * s + k]))
        })
        .collect();
    let none = serde_json::json!({"legend": {"show": false}});
    let trend = serde_json::json!({"legend": {"show": false},
        "reference_lines": [{"kind": "trend", "color": "#FF00FF"}]});
    let mut kpi = small_case("kpi", (300, 200), false, serde_json::json!(days), none.clone());
    kpi["data"]["columns"][0]["role"] = serde_json::json!("TrendLine");
    kpi["data"]["columns"][1]["role"] = serde_json::json!("Indicator");
    kpi["data"]["columns"][1]["format_string"] = serde_json::json!("0");
    let size = (700, 420);
    let cases = serde_json::json!([
        {"kind": "pie", "visual": small_case("pieChart", size, false, serde_json::json!(many), none.clone())},
        {"kind": "treemap", "visual": small_case("treemap", size, false, serde_json::json!(many), none.clone())},
        {"kind": "ribbon", "visual": small_case("ribbonChart", size, true, serde_json::json!(by), none.clone())},
        {"kind": "kpi", "visual": kpi},
        {"kind": "line", "visual": small_case("lineChart", size, true, serde_json::json!(series), trend)},
    ]);
    let Some(out) = draw_with_node(&cases) else { return };
    for d in &out[..3] {
        assert_eq!(points(d), 100);
    }
    // the last day's value with the column's own format, which has no decimals to scale it with
    assert!(texts(&out[3]).contains(&"1364"), "{:?}", texts(&out[3]));
    let all = |k: &str| out[4][k].as_array().cloned().unwrap_or_default();
    let trends = all("paths").into_iter().chain(all("lines"));
    let trends = trends.filter(|p| {
        p["stroke"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("#FF00FF"))
    });
    assert_eq!(trends.count(), 20);
}

/// The first percentile is near the smallest value, not at the largest.
#[test]
fn a_percentile_is_out_of_a_hundred() {
    let f = serde_json::json!({"y_axis": {"min": 0, "max": 100}, "reference_lines":
        [{"kind": "percentile", "percentile": 1, "column": 1, "color": "#FF00FF"}]});
    let rows = serde_json::json!([["a", 10], ["b", 50], ["c", 90]]);
    let v = small_case("lineChart", (300, 300), false, rows, f);
    let Some(out) = draw_with_node(&serde_json::json!([{"kind": "line", "visual": v}])) else {
        return;
    };
    let lines = out[0]["lines"].as_array().unwrap();
    let line = lines.iter().find(|l| {
        l["stroke"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("#FF00FF"))
    });
    let y: f64 = line.and_then(|l| l["y1"].as_str()).unwrap().parse().unwrap();
    assert!(y > 150.0, "{y}");
}

/// A thin column beside a legend at the left is read from near where it is drawn, not from where it
/// would be without the legend.
#[test]
fn a_small_mark_beside_its_legend_is_read_where_it_is_drawn() {
    let rows: Vec<serde_json::Value> = (0..12)
        .flat_map(|k| ["North", "South"].map(|s| serde_json::json!([format!("k{k:02}"), s, 10])))
        .collect();
    let cases = ["right", "left"].map(|pos| {
        let f = serde_json::json!({"legend": {"show": true, "position": pos}});
        let v = small_case(
            "clusteredColumnChart",
            (400, 260),
            true,
            serde_json::json!(rows),
            f,
        );
        serde_json::json!({"kind": "col", "visual": v})
    });
    let Some(out) = draw_with_node(&serde_json::json!(cases)) else {
        return;
    };
    let first = |d: &serde_json::Value| {
        let l = d["small"].as_array().unwrap();
        assert_eq!(l.len(), rows.len(), "{d}");
        l.iter()
            .filter_map(|q| q[0].as_f64())
            .fold(f64::INFINITY, f64::min)
    };
    let (right, left) = (first(&out[0]), first(&out[1]));
    assert!(left > right + 20.0, "{right} {left}");
}

/// G315: a scatter takes the report's colours by legend value, draws no title the report turns off,
/// and its constant lines on both axes.
#[test]
fn a_scatter_takes_its_colours_titles_and_lines_from_the_report() {
    let cols = [
        ("City", "Category", false),
        ("Kind", "Series", false),
        ("A", "X", true),
        ("B", "Y", true),
    ];
    let rows = serde_json::json!([["a", "red", 1, 2], ["b", "sea", 5, 9], ["c", "sea", 7, 4]]);
    let format = serde_json::json!({"x_axis": {"title": false}, "y_axis": {"title": false},
        "series_colors": [{"value": "red", "color": "#AA0000"}, {"value": "sea", "color": "#0000AA"}],
        "reference_lines": [{"kind": "constant", "axis": "x", "value": 4, "color": "#123456"},
            {"kind": "average", "column": 3, "color": "#654321"}]});
    let case = |f: &serde_json::Value| {
        serde_json::json!({"kind": "scatter",
        "visual": case_of("scatterChart", (400, 300), &cols, rows.clone(), f.clone())})
    };
    let Some(out) = draw_with_node(&serde_json::json!([case(&format), case(&serde_json::json!({}))])) else {
        return;
    };
    let fills: Vec<&str> = out[0]["tips"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["fill"].as_str())
        .filter(|f| *f != "transparent")
        .collect();
    assert_eq!(fills, ["#aa0000", "#0000aa", "#0000aa"]);
    for t in ["A", "B"] {
        assert!(!texts(&out[0]).contains(&t), "{t}: {:?}", texts(&out[0]));
        assert!(texts(&out[1]).contains(&t), "{t}: {:?}", texts(&out[1]));
    }
    let line = |c: &str| {
        let all = out[0]["lines"].as_array().unwrap();
        let l = all
            .iter()
            .find(|l| l["stroke"] == c)
            .unwrap_or_else(|| panic!("no line {c}"));
        (l["x1"] == l["x2"], l["y1"] == l["y2"])
    };
    assert_eq!(line("#123456"), (true, false), "upright");
    assert_eq!(line("#654321"), (false, true), "across");
}

/// G315: under Fluent 2 the clustered bars of a category are apart, edge to edge in the other looks.
#[test]
fn fluent_2_parts_the_bars_of_a_category() {
    let cols = [("K", "Category", false), ("V", "Y", true), ("W", "Y", true)];
    let visual = case_of(
        "clusteredColumnChart",
        (400, 300),
        &cols,
        serde_json::json!([["a", 4, 5], ["b", 6, 7]]),
        serde_json::json!({"legend": {"show": false}}),
    );
    let case =
        |theme: serde_json::Value| serde_json::json!({"kind": "col", "visual": visual, "theme": theme});
    let Some(out) = draw_with_node(&serde_json::json!([case(fluent2()), case(serde_json::json!({}))])) else {
        return;
    };
    let gap = |d: &serde_json::Value| {
        let n = |r: &serde_json::Value, k: &str| r[k].as_str().unwrap().parse::<f64>().unwrap();
        let bars: Vec<_> = d["rects"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| n(r, "height") > 20.0)
            .collect();
        n(bars[1], "x") - n(bars[0], "x") - n(bars[0], "width")
    };
    assert!(gap(&out[0]) > 1.0, "{}", gap(&out[0]));
    assert!(gap(&out[1]).abs() < 0.2, "{}", gap(&out[1]));
}

/// G315: a pie's values share one display unit, its largest slice's.
#[test]
fn a_pies_values_share_the_unit_of_the_largest() {
    let visual = case_of(
        "pieChart",
        (400, 300),
        &[("K", "Category", false), ("V", "Y", true)],
        serde_json::json!([["a", 2001], ["b", 400]]),
        serde_json::json!({"labels": {"label_style": "Data", "show": true}}),
    );
    let Some(out) = draw_with_node(
        &serde_json::json!([{"kind": "pie", "visual": visual, "theme": fluent2(), "format_string": "#,0.0"}]),
    ) else {
        return;
    };
    for t in ["2K", "0.4K"] {
        assert!(texts(&out[0]).contains(&t), "{t}: {:?}", texts(&out[0]));
    }
}

/// A line chart of months with a legend or not, its analysis lines `lines` and what the data says of them.
fn analysed(ty: &str, lines: serde_json::Value, more: serde_json::Value) -> serde_json::Value {
    let mut v = case_of(
        ty,
        (400, 300),
        &[("Month", "Category", false), ("Sales", "Y", true)],
        serde_json::json!([["2025-01-01", 10], ["2025-02-01", 30], ["2025-03-01", 20]]),
        serde_json::json!({"reference_lines": lines}),
    );
    v["data"]["columns"][0]["data_type"] = serde_json::json!("dateTime");
    for (k, x) in more.as_object().unwrap() {
        v["data"][k] = x.clone();
    }
    v
}

/// The forecast, the anomaly, the average and the error bars of [`analysed`].
fn with_analysis() -> serde_json::Value {
    analysed(
        "lineChart",
        serde_json::json!([{"kind": "average", "column": 1}, {"kind": "forecast", "column": 1},
            {"kind": "anomaly_detection", "column": 1}, {"kind": "error_bars", "column": 1}]),
        serde_json::json!({
            "error_bars": [{"column": 1, "upper": [12, 33, null], "lower": [8, 27, 18]}],
            "anomalies": {"column": 1, "expected": [10, 15, 20], "low": [5, 11, 16], "high": [14, 19, 24], "anomaly": [false, true, false]},
            "forecast": {"column": 1, "series": [{"legend": null, "from": {"at": "2025-03-01", "value": 20},
                "steps": [{"at": "2025-04-01", "value": 25, "low": 21, "high": 29}, {"at": "2025-05-01", "value": 26, "low": 17, "high": 35}]}]}
        }),
    )
}

/// G315: the keys reach every point of a chart and what its analysis shows, in words, where each is drawn.
#[test]
fn the_keys_read_a_charts_points_and_its_analysis() {
    let multiples = {
        let mut v = case_of(
            "clusteredColumnChart",
            (500, 300),
            &[
                ("K", "Category", false),
                ("Region", "Rows", false),
                ("V", "Y", true),
            ],
            serde_json::json!([
                ["a", "East", 4],
                ["b", "East", 6],
                ["a", "West", 5],
                ["b", "West", 3]
            ]),
            serde_json::json!({"small_multiples": {"column": 1}, "reference_lines": [{"kind": "constant", "value": 2}]}),
        );
        v["data"]["error_bars"] = serde_json::json!([]);
        v
    };
    let Some(out) = draw_with_node(&serde_json::json!([{"reads": with_analysis()}, {"reads": multiples}]))
    else {
        return;
    };
    let said = |d: &serde_json::Value| -> Vec<String> {
        d.as_array()
            .unwrap()
            .iter()
            .map(|p| p["text"].as_str().unwrap().to_string())
            .collect()
    };
    let one = said(&out[0]);
    // a category's value with its bounds, the missing one left out
    let has = |parts: &[&str]| one.iter().any(|t| parts.iter().all(|p| t.contains(p)));
    assert!(
        has(&["Feb 2025", "Sales: 30", "Upper bound: 33", "Lower bound: 27"]),
        "{one:?}"
    );
    assert!(
        one.iter()
            .any(|t| t.contains("Mar 2025") && t.contains("Lower bound: 18") && !t.contains("Upper")),
        "{one:?}"
    );
    assert!(has(&["Average line: 20"]), "{one:?}");
    assert!(
        has(&["Apr 2025", "Forecast", "25", "Confidence interval: 21 – 29"]),
        "{one:?}"
    );
    assert_eq!(one.iter().filter(|t| t.contains("Anomaly")).count(), 1, "{one:?}");
    assert!(has(&["Feb 2025", "Anomaly, expected range: 11 – 19"]), "{one:?}");
    // the forecast lies past the last month, and a point can be chosen, a forecast not
    let at = |t: &str| {
        out[0]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["text"].as_str().unwrap().contains(t))
            .unwrap()
    };
    assert!(at("Apr 2025")["x"].as_f64() > at("Mar 2025")["x"].as_f64());
    assert!(at("Mar 2025")["act"].is_array() && at("Apr 2025")["act"].is_null());
    // each small multiple's points say which it is, and a choice has the multiple's value too
    let two = said(&out[1]);
    assert_eq!(two.len(), 6, "{two:?}");
    assert!(
        two[..3].iter().all(|t| t.starts_with("East")) && two[3..].iter().all(|t| t.starts_with("West")),
        "{two:?}"
    );
    assert!(out[1][3]["act"].to_string().contains("West"), "{}", out[1][3]);
}

/// G315: a chart's description says its lines, where its forecast ends, its anomalies and whose estimate they
/// are; its table has the error bars' bounds.
#[test]
fn a_charts_analysis_is_in_its_description_and_table() {
    let mut cut = analysed(
        "lineChart",
        serde_json::json!([{"kind": "forecast"}]),
        serde_json::json!({}),
    );
    cut["data"]["analytics_limits"] =
        serde_json::json!([{"kind": "forecast", "drawn": false, "text": "Too few values to forecast."}]);
    let Some(out) = draw_with_node(&serde_json::json!([{"told": with_analysis()}, {"told": cut}])) else {
        return;
    };
    let said = out[0]["said"].as_str().unwrap();
    for t in [
        "Average line: 20",
        "Forecast · Sales: 26",
        "17 – 35",
        "Anomalies: 1 (Feb 2025",
        "BIcraft's own estimate",
    ] {
        let found = said.contains(t) || t.starts_with("Anomalies") && said.contains("Anomalies: 1 (");
        assert!(found, "{t}: {said}");
    }
    let cells: Vec<&str> = out[0]["cells"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c[2].as_str().unwrap())
        .collect();
    assert_eq!(
        cells[..4],
        ["Month", "Sales", "Sales · Upper bound", "Sales · Lower bound"]
    );
    assert_eq!(cells[13..16], ["20", "", "18"], "{cells:?}");
    // what is not drawn is said, and nobody's estimate
    let said = out[1]["said"].as_str().unwrap();
    assert!(
        said.contains("Too few values to forecast") && !said.contains("estimate"),
        "{said}"
    );
}

#[path = "../../../testsupport/empty_cases.rs"]
mod empty_cases;

/// No visual of the page is an empty box without a word, in the cases the renderer's
/// `empty_box_tests` draw: it shows a value, or says why it does not in the same words.
#[test]
fn every_visual_of_the_page_draws_or_says_something_in_every_case() {
    let kinds = [
        ("card", "card"),
        ("cardVisual", "cardNew"),
        ("multiRowCard", "multiRow"),
        ("clusteredColumnChart", "col"),
        ("columnChart", "colS"),
        ("hundredPercentStackedColumnChart", "colP"),
        ("clusteredBarChart", "bar"),
        ("barChart", "barS"),
        ("hundredPercentStackedBarChart", "barP"),
        ("lineChart", "line"),
        ("areaChart", "area"),
        ("stackedAreaChart", "areaS"),
        ("hundredPercentStackedAreaChart", "areaP"),
        ("lineClusteredColumnComboChart", "combo"),
        ("lineStackedColumnComboChart", "comboS"),
        ("ribbonChart", "ribbon"),
        ("waterfallChart", "waterfall"),
        ("funnel", "funnel"),
        ("scatterChart", "scatter"),
        ("pieChart", "pie"),
        ("donutChart", "donut"),
        ("treemap", "treemap"),
        ("gauge", "gauge"),
        ("kpi", "kpi"),
        ("tableEx", "table"),
        ("pivotTable", "matrix"),
        ("slicer", "slicer"),
        ("listSlicer", "slicerList"),
        ("advancedSlicerVisual", "slicerTiles"),
    ];
    let mut names = Vec::new();
    let mut cases = Vec::new();
    for (ty, kind) in kinds {
        for case in empty_cases::CASES {
            for (w, h) in [(240.0, 160.0), (120.0, 80.0)] {
                let v = empty_cases::visual(ty, false, case, w, h);
                names.push((ty, case, format!("{ty} {w}x{h}, {case}")));
                cases.push(serde_json::json!({"kind": kind, "visual": v}));
            }
        }
    }
    let Some(drawn) = draw_with_node(&serde_json::json!(cases)) else {
        return;
    };
    let fields = "Add fields to show data in this visual";
    let words = [
        "No values to draw.",
        "No value above zero to draw.",
        "No item",
        "(Blank)",
        fields,
        "This visual can't show its data",
    ];
    let mut errors = Vec::new();
    for ((ty, case, name), d) in names.iter().zip(&drawn) {
        let all = texts(d).join(" ");
        // (nothing measures the texts here: a small visual may cut its last words)
        let said: Vec<&str> = words
            .into_iter()
            .filter(|w| all.contains(w) || (all.contains('…') && all.contains(&w[..5])))
            .collect();
        let marks = d["tips"].as_array().map_or(0, Vec::len);
        let valued = ["40", "-40", "-66", "51", "0", "Item"]
            .iter()
            .any(|x| all.split(' ').any(|t| t == *x))
            || *case == "infinite" && all.contains("Infin");
        let good = match *case {
            "no field" => said == [fields],
            "field gone" | "refused" | "in error" | "hidden by a role" => {
                said == ["This visual can't show its data"]
            }
            "no row" => said.len() == 1,
            "only blanks" if ty.ends_with("Chart") || *ty == "treemap" => said == ["No values to draw."],
            // (over the line that counts them)
            "all negative" if matches!(*ty, "pieChart" | "donutChart" | "treemap") => {
                said == ["No value above zero to draw."]
                    && (all.contains("not drawn: 5") || all.contains("< 0: 5"))
            }
            _ => !said.is_empty() || marks > 0 || valued,
        };
        if !good {
            errors.push(format!("{name}: {marks} marks, `{all}`"));
        }
    }
    assert!(errors.is_empty(), "{} errors: {errors:#?}", errors.len());
}

/// The labels of a line, a ribbon chart and a treemap have the size and the units the report gives them,
/// as the renderer draws them.
#[test]
fn data_labels_take_their_own_size() {
    let rows = serde_json::json!([["North", 1200.0], ["South", 1800.0]]);
    let by_year = serde_json::json!([["North", "a", 1200.0], ["South", "a", 1800.0]]);
    for (ty, kind, series, rows) in [
        ("lineChart", "line", false, &rows),
        ("treemap", "treemap", false, &rows),
        ("ribbonChart", "ribbon", true, &by_year),
    ] {
        let case = |size: u32| {
            let format = serde_json::json!({"data_labels": true, "y_axis": {"show": false},
                "labels": {"font_size": size, "display_units": 1}});
            let mut v = small_case(ty, (500, 340), series, rows.clone(), format);
            if kind == "treemap" {
                v["data"]["columns"][0]["role"] = serde_json::json!("Group");
                v["data"]["columns"][1]["role"] = serde_json::json!("Values");
            }
            serde_json::json!({"visual": v, "kind": kind})
        };
        let Some(out) = draw_with_node(&serde_json::json!([case(9), case(18)])) else {
            return;
        };
        let size = |drawn: &serde_json::Value| {
            let spans = drawn["spans"].as_array().unwrap();
            let of = spans.iter().find(|s| s["text"] == "1,800");
            of.unwrap_or_else(|| panic!("{ty}: {spans:?}"))["px"].as_f64()
        };
        assert!(size(&out[1]) > size(&out[0]), "{ty}");
    }
}
