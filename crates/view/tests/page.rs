//! Static checks of the embedded viewer page (crates/view/src/page.html): it must stay one
//! self-contained, offline, XSS-safe file. The page's behaviour is checked in a browser.

const PAGE: &str = include_str!("../src/page.html");

fn script() -> &'static str {
    let start = PAGE.find("<script>").expect("inline script") + "<script>".len();
    let end = PAGE.rfind("</script>").expect("script end");
    &PAGE[start..end]
}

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
    for needle in ["Rendu", "Maquette", "store.set('mode'", "aperçu sans données"] {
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
    assert!(js.contains("divider: { show: dv.show === true, color: hexColor(dv.color, ctx.grid), width: clamp(num(dv.width, 1), 1, 12)"));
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
    for needle in [
        "isObj(st.range) || (numeric && vals.length > 1 && b.h >= 60) ? 'between' : b.h < 50 ? 'dropdown' : 'list'",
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
    assert!(function(js, "blankVisual").contains("tx(34 - ox, 22 - oy,"));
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
    // auto axis units from 10 000 (K) and 100 000 (M)
    assert!(js.contains(": m >= 1e11 ? 4 : m >= 1e8 ? 3 : m >= 1e5 ? 2 : m >= 1e4 ? 1 : 0;"));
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
    assert!(js.contains("const deg = w < px * 1.9 ? 90 : 35"));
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
        "let b = ax && ax.max != null ? hi : Math.ceil(hi / sd - 1e-9) * sd;",
        "const st = Math.max(d3Increment(b - a, m < 4 ? 2 : m < 6 ? 3 : 5), sd);",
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
    assert!(function(js, "mkBands").contains("Math.floor(len / minW - pad) - (fluent2 ? 0 : 1)"));
}

#[test]
fn data_labels_follow_the_renderer() {
    // crates/render/src/axes.rs `label_text` / fmt.rs `fmt_label`: auto labels take the value
    // axis' unit with two decimals; `labels.display_units` / `precision` and per-series
    // `series_labels` win; 100 % charts write shares with two decimals ("19,60%")
    let js = script();
    let text = function(js, "labelText");
    assert!(
        text.contains("return unit > 1 ? fmtLabel(x, col, ctx, unit, 2) : fmtLabel(x, col, ctx, 1, null);")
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
    // inside labels stay legible; backgrounds are drawn behind the text
    assert!(js.contains(
        "const insideColor = (set, bar) => set && Math.abs(lum(set) - lum(bar)) >= 0.35 ? set : onColor(bar);"
    ));
    assert!(function(js, "drawLabels").contains("rx: 3, fill: l.bg.c"));
    // line labels sit 9 px over their point (plus half the marker)
    assert!(function(js, "lineChart").contains("y: Y(x) - 9 - (ls.marker || 0) * 0.5"));
}

#[test]
fn date_axes_read_as_months() {
    // first-of-month dates of a categorical date axis read "Jan 2025" (the culture's month names)
    let js = script();
    let cd = function(js, "chartData");
    assert!(cd.contains("const monthCat = ci >= 0 && /date|time/i.test(cols[ci].type);"));
    assert!(cd.contains("mo && mo[3] === '01' ? monthName(clamp(+mo[2] - 1, 0, 11), ctx) + ' ' + mo[1]"));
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
    assert!(ticks.contains("if (dd < ca.gap * 0.9 || (tb - ta) / dd > MAX_TICKS) continue;"));
    // the charts place categories at their values; lines join them in value order
    let line = function(js, "lineChart");
    assert!(
        line.contains("const X = i => cont ? l + tm[0] + (ca.at(i) - ca.lo) * tm[1] : l + bands.mid(i);")
    );
    assert!(line.contains("for (const i of order) {"));
    let bar = function(js, "barChart");
    assert!(bar.contains(
        "bands = ca ? contBands(ca, r - l, ip) : scrolledBands(mkBands(n, r - l, ip, minw, ctx.fluent2));"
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
    assert!(ctx.contains("colors.length ? colors : classic ? CLASSIC_COLORS : DEFAULT_COLORS"));
    assert!(ctx.contains("muted: classic ? '#777777'") && ctx.contains("grid: classic ? '#eaeaea'"));
    let fmt = function(js, "visFormat");
    assert!(fmt.contains("(ctx.classic ? CLASSIC_TITLE_PX : 14)"));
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
        "F.legend.show === true ? placeLegend(",
        "(ctx.classic ? '' : 'Category, percent of total')",
        "['inside', 'insidecenter', 'preferinside']",
        "cy + si * r * 1.13",
        "p2[0] + dir * 13",
        "const lineC = ctx.classic ? '#666666' : ctx.muted;",
    ] {
        assert!(pie.contains(needle), "pieChart lacks {needle}");
    }
    let st = function(js, "sliceText");
    assert!(st.contains(
        "case 'category, data value, percent of total': return [x.name, val() + ' (' + pct() + ')'];"
    ));
    let fun = function(js, "funnelChart");
    for needle in [
        "Math.max(vh / (n + 2), 22.7)",
        "gh = band * 0.89",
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
    let sm = function(script(), "smallMultiples");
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
        "Math.max(w - 26.6, 4)",
        "const gap = ctx.classic ? 8 : 2;",
        "top + 1.33 * first + gap + 1.06 * second",
    ] {
        assert!(tile.contains(needle), "cardTile lacks {needle}");
    }
    let nc = function(js, "cardNewBody");
    for needle in [
        "lpx: pt(lo, ctx.classic ? 24 : 16), vpx: pt(vo, ctx.classic ? 24 : 28 * PT)",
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
        "const gcol = ds.cols[gi] || se.col;",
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
        "nRows > fitN && (classic || lay.rowPad != null)",
        "clamp(Math.ceil(room / rowH), 0, 201)",
        "Math.max(box.w - (classic ? THUMB_W : SCROLL_W), 1)",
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
    assert!(d.contains("totals: Array.isArray(d.totals)") && d.contains("rowLevels: nat(d.row_levels)"));
    assert!(d.contains("Math.min(d.total_rows, 1e6)"));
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
        "const expandedIn = (e, p, n) => p.length > 0 && p.length < n && (e.open[p.length - 1] === true) !== e.toggled.has(pathKey(p));"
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
        "return gridTable(box, ctx, heads, body, total, tops, true, lay);",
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
        "if (btns && (d < nr || (d === nr && moreLevels))) row[0].btn = { open: kind === 'open', path: p.slice(),",
        "const MAX_MATRIX_ROWS = 500, MAX_MATRIX_COLUMNS = 60, MAX_MATRIX_LEVELS = 8;",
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
    assert!(js.contains("ctxMenu(r.left + 8, r.top + 24, box.dataset.ixp, v, oneSelected(v), null, box);"));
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
    assert!(ask.contains("ixSend({ action: 'tooltip', page: pk, visual: name, point }"));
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
fn kpis_follow_the_renderer() {
    // crates/render/src/fmt.rs `fmt_kpi` and parts.rs `kpi_chart` (Desktop 2.158, `oracle-gen kpis`)
    let js = script();
    let f = function(js, "fmtKpi");
    for needle in [
        "if (finite(units) && units >= 1) u = units >= 1000 ? units : null;",
        "else if (Math.abs(n) >= 1000 && (general || (p.max || 0) >= 2)) u = DIV[unitOf(Math.abs(n))];",
        "general && !Number.isInteger(n) ? numText(ctx, n, 2, 2, true) : fmtVal(n, col, ctx, false)",
        "precision != null ? [precision, precision] : !general && (p.max || 0) >= 2 ? [p.min || 0, p.max] : [2, 2]",
        "pre + numText(ctx, n / DIV[i], min, Math.max(min, max), general || p.group) + UNITS[i - 1] + post",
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
        "ctx.classic ? KPI_VALUE_PX : clamp(Math.min(box.h * 0.19, box.w * 0.8 / per), 6, 72)",
        "box.h * 0.519 - 1.7",
        "goal != null ? mid - vpx * 0.12 : mid",
        "box.w / 2 - vpx * 0.097",
        "pRect(P, bx - bw / 2, iy + gh * 0.32, bw, bw, color);",
        "y = vc + vpx * 0.57",
        "pText(P, x0 + tw(head + ' ', px, 600), y, dist, px, ctx.fg, { wt: 600 });",
        "fmtKpi(value, se.col, ctx, finite(ind.display_units) ? ind.display_units : null, prec)",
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
    assert!(s.contains("fetch('api/state' + VQ,"));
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
    for want in [
        "es.close()",
        "clearTimeout(retryTimer)",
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
    let sm = function(js, "smallMultiples");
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

/// A minimal DOM for the page's drawing code, and a driver that draws each case's visual
/// (`buildRendered`) with the reader's scroll position set, then reports the text drawn (in
/// order), the scroll bars (their attributes), and the thumbs and tracks drawn (their rects).
const DRAW_HARNESS: &str = r#"
const fs = require('fs');
class Node { constructor() { this.childNodes = []; this.parentNode = null; }
  append(...k) { for (const c of k) { const n = typeof c === 'string' ? new Text(c) : c; n.parentNode = this; this.childNodes.push(n); } }
  get textContent() { return this.childNodes.map(c => c.textContent).join(''); }
  remove() { const p = this.parentNode; if (p) p.childNodes = p.childNodes.filter(c => c !== this); this.parentNode = null; } }
class Text extends Node { constructor(t) { super(); this.t = String(t); } get textContent() { return this.t; } }
class Element extends Node {
  constructor(tag) { super(); this.tagName = tag; this.attrs = {}; this.style = { setProperty(k, v) { this[k] = v; } }; this.dataset = {};
    this.classList = { add() {}, remove() {}, toggle() {}, contains: () => false }; }
  setAttribute(k, v) { this.attrs[k] = String(v); } getAttribute(k) { return k in this.attrs ? this.attrs[k] : null; } removeAttribute(k) { delete this.attrs[k]; }
  get attributes() { return Object.entries(this.attrs).map(([name, value]) => ({ name, value })); }
  addEventListener() {} replaceChildren(...k) { this.childNodes = []; this.append(...k); }
  all() { const out = []; const walk = n => { for (const c of n.childNodes) if (c instanceof Element) { out.push(c); walk(c); } }; walk(this); return out; }
  querySelectorAll(sel) { const m = sel.split(',').map(s => s.trim()); return this.all().filter(e => m.some(s => s === e.tagName || (s.startsWith('.') && (e.attrs.class || '').split(' ').includes(s.slice(1))))); }
  querySelector(sel) { return this.querySelectorAll(sel)[0] || null; }
  getBoundingClientRect() { return { left: 0, top: 0, width: 0, height: 0 }; } focus() {} contains() { return false; } }
class SVGElement extends Element {}
const document = { createElement: t => new Element(t), createElementNS: (ns, t) => new SVGElement(t), createTextNode: t => new Text(t),
  addEventListener() {}, getElementById: () => null, querySelector: () => null, querySelectorAll: () => [],
  body: new Element('body'), documentElement: new Element('html'), activeElement: null };
const WINDOW = {}, window = { addEventListener(k, f) { WINDOW[k] = f; }, matchMedia: () => ({ matches: false, addEventListener() {} }), location: { search: '', pathname: '/', href: 'http://localhost/' } };
Object.assign(globalThis, { Node, Text, Element, SVGElement, document, window, location: window.location, matchMedia: window.matchMedia, requestAnimationFrame: () => 0 });
Object.defineProperty(globalThis, 'navigator', { value: { language: 'en-US' }, configurable: true });
eval(fs.readFileSync(process.argv[2], 'utf8'));
const out = [];
for (const c of JSON.parse(fs.readFileSync(process.argv[3], 'utf8'))) {
  // the scroll bar over a server's image, moved while that image stays: the position after each move
  if (c.drawing) {
    P.S.snap = { revision: 1, report: { pages: [{ name: 'p1', visuals: [] }] } };
    P.SCROLLED.clear();
    const root = P.ownDrawing(c, 'p1'), bar = root.all().find(e => e.attrs.role === 'scrollbar'), at = [], ev = { button: 0, preventDefault() {}, stopPropagation() {} };
    for (const [kind, x] of c.moves) {
      if (kind === 'wheel') root.onwheel.call(root, { ...ev, clientX: 5, clientY: 5, deltaX: 0, deltaY: x, deltaMode: 1 });
      if (kind === 'key') bar.onkeydown({ ...ev, key: x });
      if (kind === 'down') bar.onpointerdown({ ...ev, clientX: 0, clientY: x });
      if (kind === 'move') WINDOW.pointermove({ clientX: 0, clientY: x });
      if (kind === 'up') WINDOW.pointerup();
      at.push(P.SCROLLED.get('p1/c') || 0);
    }
    const again = P.ownDrawing(c, 'p1').all(), thumb = again.find(e => e.attrs.class === 'sct');
    out.push({ at, now: Number(again.find(e => e.attrs.role === 'scrollbar').attrs['aria-valuenow']), thumb: thumb ? parseFloat(thumb.style.top) : null });
    continue;
  }
  P.S.snap = { revision: 1, model: { culture: 'en-US', tables: [] }, report: { theme: c.theme || null, pages: [{ name: 'p1', visuals: [c.visual] }] } };
  P.SCROLLED.clear();
  if (c.scroll) P.SCROLLED.set('p1/' + c.visual.name, c.scroll);
  // a window of small multiples read past the snapshot's (the view's `rows` answer)
  P.SM_WIN.clear();
  if (c.window) P.SM_WIN.set('p1/' + c.visual.name, { data: c.window, asked: c.asked || 0, of: c.visual.data });
  const el = P.buildRendered(c.visual, c.kind, P.renderCtx(), 'p1').el, all = el.all();
  out.push({ texts: all.filter(e => e.tagName === 'span').map(e => e.textContent),
    bars: all.filter(e => e.attrs.role === 'scrollbar').map(e => e.attrs),
    thumbs: all.filter(e => e.tagName === 'rect' && e.attrs.fill === '#c4c4c4').map(e => e.attrs),
    tracks: all.filter(e => e.tagName === 'rect' && e.attrs.fill === '#f4f4f4').map(e => e.attrs),
    rects: all.filter(e => e.tagName === 'rect').map(e => e.attrs),
    titles: all.filter(e => e.attrs.class === 'smt').map(e => e.textContent) });
}
fs.writeFileSync(process.argv[4], JSON.stringify(out));
"#;

/// Draws each case (`{kind, visual, scroll, theme?, window?, asked?}`) with the page's own code under node; `None` (and a
/// note) when node is not on the PATH.
fn draw_with_node(cases: &serde_json::Value) -> Option<Vec<serde_json::Value>> {
    let node = std::process::Command::new("node").arg("--version").output();
    if !node.is_ok_and(|o| o.status.success()) {
        eprintln!("note: node is not on the PATH; the page's charts are not drawn (development check)");
        return None;
    }
    let anchor = "render();\nconnect();";
    assert_eq!(
        script().matches(anchor).count(),
        1,
        "the page no longer starts with {anchor:?}"
    );
    let js = script().replace(
        anchor,
        "globalThis.P = { S, buildRendered, renderCtx, SCROLLED, SM_WIN, ownDrawing };",
    );
    let dir = std::env::temp_dir().join(format!(
        "bicraft-view-page-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let (page, harness, input, output) = (
        dir.join("page.js"),
        dir.join("draw.js"),
        dir.join("cases.json"),
        dir.join("out.json"),
    );
    std::fs::write(&page, js).unwrap();
    std::fs::write(&harness, DRAW_HARNESS).unwrap();
    std::fs::write(&input, cases.to_string()).unwrap();
    let o = std::process::Command::new("node")
        .arg(&harness)
        .arg(&page)
        .arg(&input)
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let out: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&output).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    Some(out.as_array().cloned().unwrap_or_default())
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
