//! The answers of the read commands that have a list to read, in words: History, Where used,
//! Unused objects, Best practices' model findings, the checks, Aggregations, Memory budget and
//! Licences. The window keeps the answer as it came (grid, tree, JSON) behind Details.
//!
//! Role: describe command (ui)

use egui::{RichText, Ui};
use serde_json::{Map, Value, json};

use crate::actions::Call;
use crate::app::{App, Then};
use crate::i18n::Lang;
use crate::problems_pane::Check;
use crate::theme::Tokens;

/// Rows of one list; the rest is in Details.
const MAX_ROWS: usize = 200;

/// What a row's button does.
#[derive(Debug, Clone, PartialEq)]
pub enum Go {
    /// Undo this many steps.
    Undo(usize),
    /// Redo this many steps.
    Redo(usize),
    /// Show the object at this location (a Problems pane finding's, `problems_pane::go`).
    At(Value),
}

/// A line of the answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    Head(String),
    Text(String),
    Note(String),
    Row {
        /// `error`, `warning` or `info`.
        severity: Option<&'static str>,
        text: String,
        detail: String,
        go: Option<Go>,
    },
    /// A long text, folded unless `open`.
    Long {
        title: String,
        text: String,
        open: bool,
    },
}

fn row(text: String, detail: String, go: Option<Go>) -> Line {
    Line::Row {
        severity: None,
        text,
        detail,
        go,
    }
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or_default()
}

fn n(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(Value::as_u64).unwrap_or(0)
}

fn flag(v: &Value, k: &str) -> bool {
    v.get(k).and_then(Value::as_bool).unwrap_or(false)
}

fn list<'a>(v: &'a Value, path: &str) -> &'a [Value] {
    v.pointer(path)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn count(x: u64, l: Lang) -> String {
    crate::answer::count(usize::try_from(x).unwrap_or(usize::MAX), l)
}

fn bytes(x: u64, l: Lang) -> String {
    crate::backstage::fmt_bytes(x, l)
}

/// Adds `rows` to `out`, at most [`MAX_ROWS`].
fn rows(out: &mut Vec<Line>, mut rows: impl ExactSizeIterator<Item = Line>, l: Lang) {
    let over = rows.len().saturating_sub(MAX_ROWS);
    out.extend(rows.by_ref().take(MAX_ROWS));
    if over > 0 {
        out.push(Line::Note(crate::tr!(
            l,
            "and {over} more (see Details)",
            "et {over} de plus (voir Détails)",
            over
        )));
    }
}

/// The lines for `v`, the answer of command `id`; `None` for a command shown as it came.
pub fn of(app: &App, id: &str, v: &Value) -> Option<Vec<Line>> {
    let l = app.lang;
    let snap = app.loaded.as_ref().map(|x| &*x.snap);
    Some(match id {
        "edit.history" => history(v, l),
        "model.usage" => usage(app, v),
        "function.references" => references(app, v),
        "model.unused" => unused(v, l),
        "model.analyze" => model_findings(app, v),
        "model.validate" => checks(app, Check::Model, v, snap),
        "report.validate" => checks(app, Check::Report, v, snap),
        "report.contrast" => contrast(v, l),
        "dax.aggregations" => aggregations(v, l),
        "dax.memory" => memory(v, l),
        "about.licenses" => licences(v, l),
        _ => return None,
    })
}

/// A history entry in words.
fn step(e: &Value, l: Lang) -> String {
    let commands = list(e, "/commands");
    let last = commands.last().and_then(Value::as_str).unwrap_or_default();
    let words = crate::action_words::done(last, l)
        .or_else(|| crate::registry::find(last).map(|c| c.text(l)))
        .map_or_else(|| s(e, "label").to_string(), str::to_string);
    match commands.len() {
        0 | 1 => words,
        k => crate::tr!(
            l,
            "{words} ({k} changes)",
            "{words} ({k} modifications)",
            words,
            k
        ),
    }
}

/// One timeline, the newest on top: what was undone, the state now, the steps before it.
fn history(v: &Value, l: Lang) -> Vec<Line> {
    let (undo, redo) = (list(v, "/undo"), list(v, "/redo"));
    if undo.is_empty() && redo.is_empty() {
        return vec![Line::Text(
            l.t("Nothing to undo yet.", "Rien à annuler pour l'instant.")
                .to_string(),
        )];
    }
    let now = l.t("Current state", "État actuel").to_string();
    let undone = l.t("Undone", "Annulé");
    let mut out = Vec::new();
    for (i, e) in redo.iter().enumerate().rev() {
        out.push(row(
            step(e, l),
            undone.to_string(),
            Some(Go::Redo(i.saturating_add(1))),
        ));
    }
    for (i, e) in undo.iter().enumerate().take(MAX_ROWS) {
        out.push(match i {
            0 => row(step(e, l), now.clone(), None),
            _ => row(step(e, l), String::new(), Some(Go::Undo(i))),
        });
    }
    if undo.len() <= MAX_ROWS {
        out.push(row(
            l.t("Before these changes", "Avant ces modifications").to_string(),
            if undo.is_empty() { now } else { String::new() },
            (!undo.is_empty()).then(|| Go::Undo(undo.len())),
        ));
    }
    out
}

/// An object kind, and a usage's, in words.
fn kind_word(kind: &str, l: Lang) -> &str {
    match kind {
        "table" => l.t("Table", "Table"),
        "column" => l.t("Column", "Colonne"),
        "measure" => l.t("Measure", "Mesure"),
        "expression" => l.t("Shared query", "Requête partagée"),
        "calculated column" => l.t("Calculated column", "Colonne calculée"),
        "calculated table" => l.t("Calculated table", "Table calculée"),
        "calculation item" | "calculation item format string" => l.t("Calculation item", "Élément de calcul"),
        "calculation group" | "calculation group (measure named in a string)" => {
            l.t("Calculation group", "Groupe de calcul")
        }
        "row filter" => l.t("Row filter", "Filtre de lignes"),
        "function" | "user-defined function" => l.t("Function", "Fonction"),
        "relationship" => l.t("Relationship", "Relation"),
        "object-level security" => l.t("Object security", "Sécurité des objets"),
        "hierarchy" => l.t("Hierarchy", "Hiérarchie"),
        "sort by" => l.t("Sort by column", "Trier par colonne"),
        "variation" => l.t("Date hierarchy", "Hiérarchie de dates"),
        "aggregation" => l.t("Aggregation", "Agrégation"),
        "group by column" => l.t("Grouping", "Regroupement"),
        "perspective" => l.t("Perspective", "Perspective"),
        "translation" => l.t("Translation", "Traduction"),
        "linguistic schema" => l.t("Linguistic schema", "Schéma linguistique"),
        "M query" => l.t("Table query", "Requête de table"),
        "M expression" => l.t("Shared query", "Requête partagée"),
        "M parameter" => l.t("Parameter", "Paramètre"),
        "key column" => l.t("Key column", "Colonne clé"),
        "default label" => l.t("Default label", "Libellé par défaut"),
        "default image" => l.t("Default image", "Image par défaut"),
        "auto date/time table" => l.t("Automatic date table", "Table de dates automatique"),
        "allow-list" => l.t("Kept by the allow list", "Gardé par la liste d'autorisation"),
        "report measure" => l.t("Report measure", "Mesure de rapport"),
        "visual" => l.t("Visual", "Visuel"),
        "sort" => l.t("Visual sort", "Tri d'un visuel"),
        "formatting" => l.t("Visual formatting", "Mise en forme d'un visuel"),
        "visual filter" => l.t("Visual filter", "Filtre de visuel"),
        "visual property" => l.t("Visual setting", "Réglage d'un visuel"),
        "page filter" => l.t("Page filter", "Filtre de page"),
        "drillthrough" => l.t("Drillthrough", "Extraction"),
        "tooltip page" => l.t("Tooltip page", "Page d'info-bulle"),
        "page formatting" => l.t("Page formatting", "Mise en forme de page"),
        "page property" => l.t("Page setting", "Réglage de page"),
        "report filter" => l.t("Report filter", "Filtre de rapport"),
        "report formatting" => l.t("Report formatting", "Mise en forme du rapport"),
        "report property" => l.t("Report setting", "Réglage du rapport"),
        "bookmark" => l.t("Bookmark", "Signet"),
        _ => kind,
    }
}

/// Where a model object is, for `problems_pane::go`.
fn object_location(o: &Value) -> Value {
    let (table, name) = (s(o, "table"), s(o, "name"));
    match s(o, "kind") {
        "table" => json!({"table": name}),
        "column" => json!({"table": table, "column": name}),
        "measure" => json!({"table": table, "measure": name}),
        "expression" => json!({"query": name}),
        _ => json!({}),
    }
}

/// An object as the lists name it: its kind, then `'Table'`, `Table[Column]` or `[Measure]`.
fn object_words(o: &Value, l: Lang) -> String {
    let name = crate::analyze_ui::object_text(o).unwrap_or_else(|| s(o, "name").to_string());
    format!("{} {name}", kind_word(s(o, "kind"), l))
}

/// A usage in words with where it leads.
fn use_words(app: &App, u: &Value) -> (String, Option<Go>) {
    let l = app.lang;
    let kind = s(u, "kind");
    let mut parts = vec![kind_word(kind, l).to_string()];
    let mut at = Map::new();
    // a report usage names its page as shown, and its visual by id
    let page = s(u, "page");
    if !page.is_empty() {
        parts.push(page.to_string());
        let id = app.loaded.as_ref().and_then(|x| {
            crate::problem_rows::page_name(Some(&x.snap), page, s(u, "visual"))
                .or_else(|| {
                    let mut names = list(&x.snap, "/report/pages").iter().map(|p| s(p, "name"));
                    names.find(|n| *n == page)
                })
                .map(str::to_string)
        });
        if let Some(id) = &id {
            at.insert("page_name".into(), id.clone().into());
        }
        let visual = s(u, "visual");
        if !visual.is_empty() {
            let label = id
                .as_deref()
                .and_then(|id| crate::problems_pane::visual_name(app, id, visual));
            parts.push(label.unwrap_or_else(|| visual.to_string()));
            if id.is_some() {
                at.insert("visual".into(), visual.into());
            }
        }
    }
    if !s(u, "bookmark").is_empty() {
        parts.push(s(u, "bookmark").to_string());
    }
    // the model's own objects
    let (table, name) = (s(u, "table"), s(u, "name"));
    let (from, to) = (s(u, "from"), s(u, "to"));
    let column = s(u, "column");
    for x in [s(u, "role"), s(u, "perspective"), s(u, "culture")] {
        // a visual's `role` is the well its field is in
        if !x.is_empty() {
            parts.push(x.to_string());
        }
    }
    if !from.is_empty() && !to.is_empty() {
        parts.push(format!("{from} → {to}"));
    } else if !table.is_empty() {
        let part = [column, name, s(u, "hierarchy")]
            .into_iter()
            .find(|x| !x.is_empty() && *x != table);
        parts.push(match part {
            Some(p) => format!("{table}[{p}]"),
            None => table.to_string(),
        });
    } else if !name.is_empty() {
        parts.push(name.to_string());
    }
    match kind {
        "relationship" => {
            at.insert("relationship".into(), name.into());
        }
        "measure" | "calculated column" if !table.is_empty() => {
            at.insert("table".into(), table.into());
            let k = if kind == "measure" { "measure" } else { "column" };
            at.insert(k.into(), name.into());
        }
        "M expression" => {
            at.insert("query".into(), name.into());
        }
        "M query" => {
            at.insert("query".into(), table.into());
        }
        _ if !table.is_empty() && page.is_empty() => {
            at.insert("table".into(), table.into());
        }
        _ if page.is_empty() && !s(u, "report").is_empty() => {
            at.insert("report".into(), true.into());
        }
        _ => {}
    }
    let go = (!at.is_empty()).then(|| Go::At(json!({"location": at})));
    (parts.join(" · "), go)
}

/// Find references of a user-defined function, or of its parameter: a row per place.
fn references(app: &App, v: &Value) -> Vec<Line> {
    let l = app.lang;
    let found = list(v, "/references");
    let name = match s(v, "parameter") {
        "" => s(v, "function").to_string(),
        p => format!("{} · {p}", s(v, "function")),
    };
    let n = found.len();
    let mut out = vec![Line::Text(crate::trn!(
        l,
        n,
        ["{name}: {n} reference", "{name}: {n} references"],
        ["{name} : {n} référence", "{name} : {n} références"],
        name
    ))];
    let place = |r: &Value| {
        let (line, column) = (self::n(r, "line"), self::n(r, "column"));
        let at = crate::tr!(
            l,
            "Line {line}, column {column}",
            "Ligne {line}, colonne {column}",
            line,
            column
        );
        let (words, go) = use_words(app, r);
        row(format!("{words} · {at}"), s(r, "text").to_string(), go)
    };
    rows(&mut out, found.iter().map(place), l);
    out
}

/// Where used: one object's uses, or every object with whether anything uses it.
fn usage(app: &App, v: &Value) -> Vec<Line> {
    let l = app.lang;
    let mut out = Vec::new();
    let used = |o: &Value| {
        if flag(o, "used_by_report") {
            l.t("Used by the report", "Utilisé par le rapport")
        } else if flag(o, "used") {
            l.t("Used by the model only", "Utilisé par le modèle seulement")
        } else {
            l.t("Not used", "Non utilisé")
        }
    };
    if let Some(o) = v.get("object") {
        out.push(Line::Head(object_words(o, l)));
        out.push(Line::Text(used(v).to_string()));
        out.push(Line::Head(l.t("Used by", "Utilisé par").to_string()));
        let direct = list(v, "/direct");
        if direct.is_empty() {
            out.push(Line::Note(
                l.t("Nothing uses it directly.", "Rien ne l'utilise directement.")
                    .to_string(),
            ));
        }
        rows(
            &mut out,
            direct.iter().map(|u| {
                let (text, go) = use_words(app, u);
                row(text, String::new(), go)
            }),
            l,
        );
        let indirect = list(v, "/indirect");
        if !indirect.is_empty() {
            out.push(Line::Head(
                l.t("Through other objects", "Par d'autres objets").to_string(),
            ));
            rows(
                &mut out,
                indirect.iter().map(|x| {
                    let (text, go) = use_words(app, x.get("usage").unwrap_or(&Value::Null));
                    let through: Vec<&str> = list(x, "/through").iter().filter_map(Value::as_str).collect();
                    let through = through.join(" → ");
                    let detail = crate::tr!(l, "through {through}", "via {through}", through);
                    row(text, detail, go)
                }),
                l,
            );
        }
        let needs = list(v, "/depends_on");
        if !needs.is_empty() {
            out.push(Line::Head(l.t("Depends on", "Dépend de").to_string()));
            rows(
                &mut out,
                needs.iter().map(|o| {
                    row(
                        object_words(o, l),
                        String::new(),
                        Some(Go::At(json!({"location": object_location(o)}))),
                    )
                }),
                l,
            );
        }
    } else {
        let counts = v.get("counts").unwrap_or(&Value::Null);
        let (used_n, total) = (count(n(counts, "used"), l), count(n(counts, "objects"), l));
        out.push(Line::Text(crate::tr!(
            l,
            "{used_n} of {total} objects are used.",
            "{used_n} objets sur {total} sont utilisés.",
            used_n,
            total
        )));
        rows(
            &mut out,
            list(v, "/objects").iter().map(|x| {
                let o = x.get("object").unwrap_or(&Value::Null);
                let mut detail = used(x).to_string();
                let by = list(x, "/used_by");
                if let Some(first) = by.first() {
                    detail = format!("{detail} · {}", use_words(app, first).0);
                    if by.len() > 1 {
                        detail = format!("{detail} (+{})", by.len() - 1);
                    }
                }
                row(
                    object_words(o, l),
                    detail,
                    Some(Go::At(json!({"location": object_location(o)}))),
                )
            }),
            l,
        );
    }
    out.extend(warnings(v, l));
    out
}

fn warnings(v: &Value, l: Lang) -> impl Iterator<Item = Line> {
    list(v, "/warnings")
        .iter()
        .filter_map(Value::as_str)
        .map(move |w| Line::Note(format!("⚠ {}", crate::engine_words::said(l, w))))
}

fn unused(v: &Value, l: Lang) -> Vec<Line> {
    let mut out = Vec::new();
    for (key, en, fr) in crate::analyze_ui::KINDS {
        let objects = list(v, &format!("/unused/{key}"));
        if objects.is_empty() {
            continue;
        }
        out.push(Line::Head(l.t(en, fr).to_string()));
        rows(
            &mut out,
            objects.iter().map(|o| {
                let text = crate::analyze_ui::object_text(o).unwrap_or_else(|| s(o, "name").to_string());
                let go = Go::At(json!({"location": object_location(o)}));
                row(text, s(o, "why").to_string(), Some(go))
            }),
            l,
        );
    }
    if out.is_empty() {
        out.push(Line::Text(
            l.t("✓ Every object is used", "✓ Tous les objets sont utilisés")
                .to_string(),
        ));
    }
    out.extend(warnings(v, l));
    out
}

/// A finding of `problems_pane`'s shape as a row.
fn finding(app: &App, f: &Value) -> Line {
    let severity = match s(f, "severity") {
        "error" => "error",
        "warning" => "warning",
        _ => "info",
    };
    Line::Row {
        severity: Some(severity),
        text: crate::engine_words::said(app.lang, crate::problems_pane::message(f)).into_owned(),
        detail: crate::problems_pane::where_text(app, f),
        go: f
            .get("location")
            .filter(|x| x.as_object().is_some_and(|o| !o.is_empty()))
            .map(|x| Go::At(json!({"location": x}))),
    }
}

/// Best practices: the findings on the model (the report's are above, `analyze_ui`).
fn model_findings(app: &App, v: &Value) -> Vec<Line> {
    let l = app.lang;
    let report = crate::analyze_ui::report_findings(v);
    let found: Vec<&Value> = list(v, "/findings")
        .iter()
        .filter(|f| !report.contains(f))
        .collect();
    let mut out = vec![Line::Head(l.t("Model", "Modèle").to_string())];
    let omitted = n(v, "findings_omitted");
    if found.is_empty() && omitted == 0 {
        out.push(Line::Text(
            l.t("✓ No model problem found", "✓ Aucun problème de modèle")
                .to_string(),
        ));
    }
    rows(&mut out, found.iter().map(|f| finding(app, f)), l);
    if omitted > 0 {
        out.push(more(omitted, l));
    }
    // a rule that did not judge everything says why
    let unsure = |r: &&Value| ["partial", "not_evaluated"].contains(&s(r, "status"));
    let judged = list(v, "/rules").iter().filter(unsure).take(MAX_ROWS);
    out.extend(judged.map(|r| {
        let said = |k: &str| crate::engine_words::said(l, s(r, k));
        let (rule, why) = (said("rule_name"), said("reason"));
        Line::Note(crate::tr!(
            l,
            "{rule}: not fully checked. {why}",
            "{rule} : vérification incomplète. {why}",
            rule,
            why
        ))
    }));
    out
}

/// The line for the `x` findings an answer counts and does not list.
fn more(x: u64, l: Lang) -> Line {
    let omitted = count(x, l);
    Line::Note(crate::tr!(
        l,
        "{omitted} more not listed",
        "{omitted} de plus non listés",
        omitted
    ))
}

/// What a validation found, as the Problems pane lists it.
fn checks(app: &App, check: Check, v: &Value, snap: Option<&Value>) -> Vec<Line> {
    let l = app.lang;
    let found = crate::problem_rows::collect(vec![(check, Ok(v.clone()))], snap, MAX_ROWS, l);
    let mut out = Vec::new();
    if found.findings.is_empty() {
        out.push(Line::Text(
            l.t("✓ No problem found", "✓ Aucun problème trouvé").to_string(),
        ));
    }
    out.extend(found.findings.iter().map(|f| finding(app, f)));
    if found.omitted > 0 {
        out.push(more(found.omitted, l));
    }
    out
}

/// The colours of the report that lack contrast, each going to its visual, then what was not judged.
fn contrast(v: &Value, l: Lang) -> Vec<Line> {
    let low: Vec<&Value> = list(v, "/pairs").iter().filter(|p| !flag(p, "passes")).collect();
    let checked = count(n(v, "checked"), l);
    let mut out = vec![Line::Text(if flag(v, "passed") {
        crate::tr!(
            l,
            "✓ Enough contrast ({checked} colour pairs checked)",
            "✓ Contraste suffisant ({checked} paires de couleurs vérifiées)",
            checked
        )
    } else {
        let failures = count(n(v, "failures"), l);
        crate::tr!(
            l,
            "Not enough contrast: {failures} of {checked} colour pairs",
            "Contraste insuffisant : {failures} paires de couleurs sur {checked}",
            failures,
            checked
        )
    })];
    let line = |p: &Value| {
        let ratio = |k: &str| p.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let (color, background) = (s(p, "color"), s(p, "background"));
        let (have, want) = (
            l.decimals(format!("{:.2}", ratio("ratio"))),
            l.decimals(ratio("min").to_string()),
        );
        let quoted = match s(p, "text") {
            "" => match s(p, "part") {
                "series" => l.t("A series", "Une série").to_string(),
                "shape" => l.t("A shape", "Une forme").to_string(),
                "mark" => l
                    .t("The palest data point", "Le point de données le plus pâle")
                    .to_string(),
                part => part.to_string(),
            },
            t => t.to_string(),
        };
        Line::Row {
            severity: Some("warning"),
            text: crate::tr!(
                l,
                "{quoted}: {color} on {background}, {have}:1 (at least {want}:1)",
                "{quoted} : {color} sur {background}, {have}:1 (au moins {want}:1)",
                quoted,
                color,
                background,
                have,
                want
            ),
            detail: s(p, "page").to_string(),
            go: (!s(p, "page_name").is_empty()).then(|| {
                Go::At(
                    json!({"location": {"page": s(p, "page"), "page_name": s(p, "page_name"),
                                           "visual": s(p, "visual")}}),
                )
            }),
        }
    };
    rows(&mut out, low.into_iter().map(line), l);
    let omitted = n(v, "omitted");
    if omitted > 0 {
        let omitted = count(omitted, l);
        out.push(Line::Note(crate::tr!(
            l,
            "{omitted} colour pairs not listed",
            "{omitted} paires de couleurs non listées",
            omitted
        )));
    }
    out.extend(
        list(v, "/notes")
            .iter()
            .filter_map(Value::as_str)
            .take(MAX_ROWS)
            .map(|t| Line::Note(crate::engine_words::said(l, t).into_owned())),
    );
    out
}

fn aggregations(v: &Value, l: Lang) -> Vec<Line> {
    let state = if flag(v, "enabled") {
        l.t(
            "Aggregations are on for this session.",
            "Les agrégations sont activées pour cette session.",
        )
    } else {
        l.t(
            "Aggregations are off for this session.",
            "Les agrégations sont désactivées pour cette session.",
        )
    };
    let mut out = vec![Line::Text(state.to_string())];
    let facts = list(v, "/facts");
    if facts.is_empty() {
        out.push(Line::Note(
            l.t(
                "None built: they are built at the first query over a large fact table.",
                "Aucune pour l'instant : elles sont créées à la première requête sur une grande table de faits.",
            )
            .to_string(),
        ));
    }
    for fact in facts {
        let table = s(fact, "table");
        let size = crate::answer::rows_text(usize::try_from(n(fact, "rows")).unwrap_or(0), l);
        out.push(Line::Head(format!("{table} ({size})")));
        let uncovered = usize::try_from(n(fact, "uncovered")).unwrap_or(usize::MAX);
        if uncovered > 0 {
            out.push(Line::Note(crate::trn!(
                l,
                uncovered,
                [
                    "{n} visual reads the table itself.",
                    "{n} visuals read the table itself."
                ],
                [
                    "{n} visuel lit la table elle-même.",
                    "{n} visuels lisent la table elle-même."
                ],
                n = count(uncovered as u64, l)
            )));
        }
        out.extend(
            list(fact, "/notes")
                .iter()
                .filter_map(Value::as_str)
                .map(|x| Line::Note(x.to_string())),
        );
        rows(
            &mut out,
            list(fact, "/aggregations").iter().map(|a| {
                let grain: Vec<&str> = list(a, "/grain").iter().map(|g| s(g, "column")).collect();
                let rows_n = crate::answer::rows_text(usize::try_from(n(a, "rows")).unwrap_or(0), l);
                let size = bytes(n(a, "bytes"), l);
                let covers = usize::try_from(n(a, "covers")).unwrap_or(0);
                let covers = crate::trn!(
                    l,
                    covers,
                    ["{n} visual", "{n} visuals"],
                    ["{n} visuel", "{n} visuels"],
                    n = count(covers as u64, l)
                );
                let detail = format!("{rows_n}, {size}, {covers}");
                row(grain.join(", "), detail, None)
            }),
            l,
        );
    }
    out
}

fn memory(v: &Value, l: Lang) -> Vec<Line> {
    let budget = match v.get("budget").and_then(Value::as_u64) {
        Some(b) if b > 0 => bytes(b, l),
        _ => l.t("none", "aucun").to_string(),
    };
    let held = bytes(n(v, "counted_bytes"), l);
    let peak = bytes(n(v, "peak_counted_bytes"), l);
    let columns = count(n(v, "columns"), l);
    let data = bytes(n(v, "column_bytes"), l);
    let cache = bytes(n(v, "storage_cache_bytes"), l);
    let mut out = vec![
        Line::Text(crate::tr!(l, "Budget: {budget}", "Budget : {budget}", budget)),
        Line::Text(crate::tr!(
            l,
            "Held now: {held} (most: {peak})",
            "Occupé : {held} (maximum : {peak})",
            held,
            peak
        )),
        Line::Text(crate::tr!(
            l,
            "Columns decoded: {columns} ({data})",
            "Colonnes décodées : {columns} ({data})",
            columns,
            data
        )),
        Line::Text(crate::tr!(
            l,
            "Query caches: {cache}",
            "Caches de requêtes : {cache}",
            cache
        )),
    ];
    let refused = n(v, "refused");
    if refused > 0 {
        let refused = count(refused, l);
        out.push(Line::Text(crate::tr!(
            l,
            "Refused for the budget: {refused}",
            "Refusés à cause du budget : {refused}",
            refused
        )));
    }
    let spill = s(v, "spill_error");
    if !spill.is_empty() {
        out.push(Line::Note(format!("⚠ {spill}")));
    }
    out
}

fn licences(v: &Value, l: Lang) -> Vec<Line> {
    let long = |title: String, text: &str, open: bool| Line::Long {
        title,
        text: text.to_string(),
        open,
    };
    let mut out = vec![
        long(
            l.t("BIcraft's licence", "Licence de BIcraft").to_string(),
            s(v, "license"),
            true,
        ),
        long(
            l.t("Third-party notices", "Mentions des tiers").to_string(),
            s(v, "third_party_notices"),
            false,
        ),
    ];
    out.extend(
        list(v, "/files")
            .iter()
            .map(|f| long(s(f, "name").to_string(), s(f, "text"), false)),
    );
    out
}

/// Draws `lines`; returns the button clicked.
pub fn show(ui: &mut Ui, lines: &[Line], l: Lang, t: &Tokens) -> Option<Go> {
    let mut picked = None;
    for (i, line) in lines.iter().enumerate() {
        ui.push_id(("readable", i), |ui| match line {
            Line::Head(x) => {
                ui.add_space(4.0);
                ui.label(RichText::new(x).font(crate::theme::bold(14.0)).color(t.text));
            }
            Line::Text(x) => {
                ui.label(RichText::new(x).color(t.text));
            }
            Line::Note(x) => {
                ui.label(RichText::new(x).color(t.text_dim));
            }
            Line::Row {
                severity,
                text,
                detail,
                go,
            } => {
                // the words on the left, wrapped in the room the button leaves
                egui::Sides::new().shrink_left().wrap().show(
                    ui,
                    |ui| {
                        ui.vertical(|ui| {
                            ui.horizontal_wrapped(|ui| {
                                if let Some(sev) = severity {
                                    let (mark, word, color) = match *sev {
                                        "error" => ("✖", l.t("Error", "Erreur"), t.err),
                                        "warning" => ("⚠", l.t("Warning", "Avertissement"), t.warn),
                                        _ => ("ℹ", l.t("Info", "Info"), t.text_dim),
                                    };
                                    let mark = format!("{mark} {word}");
                                    ui.label(RichText::new(mark).color(color).strong());
                                }
                                ui.label(RichText::new(text).color(t.text));
                            });
                            if !detail.is_empty() {
                                ui.label(RichText::new(detail).color(t.text_dim));
                            }
                        });
                    },
                    |ui| {
                        if let Some(go) = go {
                            let label = match go {
                                Go::Undo(_) => l.t("Go back to here", "Revenir ici"),
                                Go::Redo(_) => l.t("Redo to here", "Rétablir jusqu'ici"),
                                Go::At(_) => l.t("Go to", "Aller à"),
                            };
                            let r = ui.button(label);
                            crate::widgets::about(&r, &format!("{text} {detail}"));
                            ui.ctx()
                                .accesskit_node_builder(r.id, |n| n.set_position_in_set(i));
                            if r.clicked() {
                                picked = Some(go.clone());
                            }
                        }
                    },
                );
                ui.separator();
            }
            Line::Long { title, text, open } => {
                egui::CollapsingHeader::new(title)
                    .default_open(*open)
                    .show(ui, |ui| ui.label(RichText::new(text).color(t.text)));
            }
        });
    }
    picked
}

/// Does what a row's button asks; the answer window closes.
pub fn apply(app: &mut App, go: Go) {
    let history = |app: &mut App, id: &'static str, steps: usize| {
        app.run(
            Call {
                id,
                params: json!({"steps": steps}),
            },
            Then::Nothing,
        );
    };
    match go {
        Go::Undo(k) => history(app, "edit.undo", k),
        Go::Redo(k) => history(app, "edit.redo", k),
        Go::At(f) => crate::problems_pane::go(app, &f),
    }
}
