//! Show lineage (`model.lineage`, G123): the answer window draws the tree the engine returns as
//! an indented list, from the field, measure or column down to its data source: the DAX objects
//! it reads, the relationships a `RELATED` crosses, the Power Query steps that make or rename
//! each column, and the source. A node with children is a collapsing header (Tab reaches it,
//! Space or Enter opens it); a leaf is a focusable line. Each line starts with its kind in words;
//! a cycle, a repeat and a cut are said in words too, never by colour alone. Copy puts the whole
//! tree as indented text on the clipboard.
//!
//! Role: describe column diagram (ui)
//!
//! Only the view is the UI's; the tree is the engine's.

use egui::{RichText, Sense, Ui};
use serde_json::Value;

use crate::i18n::Lang;
use crate::theme::{self, Tokens};

pub const LINEAGE: &str = "model.lineage";

/// Most lines drawn or copied.
const MAX_LINES: usize = 4_000;
/// Deepest level drawn.
const MAX_DEPTH: usize = 80;
/// Levels open when the window opens.
const OPEN_LEVELS: usize = 8;
/// Longest expression shown under a node, in characters.
const MAX_EXPR: usize = 300;

fn s<'a>(n: &'a Value, k: &str) -> &'a str {
    n.get(k).and_then(Value::as_str).unwrap_or_default()
}

fn flag(n: &Value, k: &str) -> bool {
    n.get(k).and_then(Value::as_bool) == Some(true)
}

fn children(n: &Value) -> &[Value] {
    n.get("children")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// A node's line: its kind in words, then what it is.
pub fn node_text(n: &Value, l: Lang) -> String {
    match s(n, "kind") {
        "visual" => match l {
            Lang::En => format!("Visual {} on page {}", s(n, "visual"), s(n, "page")),
            Lang::Fr => format!("Visuel {} de la page {}", s(n, "visual"), s(n, "page")),
        },
        "field" => match l {
            Lang::En => format!("Field {} ({})", s(n, "field"), s(n, "role")),
            Lang::Fr => format!("Champ {} ({})", s(n, "field"), s(n, "role")),
        },
        "measure" => format!("{} {}", l.t("Measure", "Mesure"), s(n, "label")),
        "column" if flag(n, "calculated") => {
            format!(
                "{} {}",
                l.t("Calculated column", "Colonne calculée"),
                s(n, "label")
            )
        }
        "column" => format!("{} {}", l.t("Column", "Colonne"), s(n, "label")),
        "table" if flag(n, "calculated") => {
            format!("{} {}", l.t("Calculated table", "Table calculée"), s(n, "label"))
        }
        "table" => format!("{} {}", l.t("Table", "Table"), s(n, "label")),
        "relationship" => {
            let inactive = if n.get("active").and_then(Value::as_bool) == Some(false) {
                l.t(", inactive", ", inactive")
            } else {
                ""
            };
            match l {
                Lang::En => format!(
                    "Relationship {} → {} (crossed by {}{inactive})",
                    s(n, "from"),
                    s(n, "to"),
                    s(n, "function")
                ),
                Lang::Fr => format!(
                    "Relation {} → {} (traversée par {}{inactive})",
                    s(n, "from"),
                    s(n, "to"),
                    s(n, "function")
                ),
            }
        }
        "query_column" => match l {
            Lang::En => format!("Query {}, column {}", s(n, "query"), s(n, "column")),
            Lang::Fr => format!("Requête {}, colonne {}", s(n, "query"), s(n, "column")),
        },
        "query" => format!("{} {}", l.t("Query", "Requête"), s(n, "query")),
        "computed" => {
            let reads = n
                .get("reads")
                .and_then(Value::as_array)
                .map(|r| r.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "))
                .unwrap_or_default();
            match l {
                Lang::En => format!(
                    "Computed in step {} ({}), reads: {reads}",
                    s(n, "step"),
                    s(n, "function")
                ),
                Lang::Fr => format!(
                    "Calculée à l'étape {} ({}), lit : {reads}",
                    s(n, "step"),
                    s(n, "function")
                ),
            }
        }
        "source" => {
            let labels = n
                .get("sources")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.get("label").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join("; ")
                })
                .filter(|x| !x.is_empty())
                .unwrap_or_else(|| l.t("entered data", "données saisies").to_string());
            match l {
                Lang::En => format!(
                    "Source {labels}: column {}, step {}",
                    s(n, "column"),
                    s(n, "step")
                ),
                Lang::Fr => format!(
                    "Source {labels} : colonne {}, étape {}",
                    s(n, "column"),
                    s(n, "step")
                ),
            }
        }
        _ => {
            let what = s(n, "label");
            let reason = s(n, "reason");
            let at = s(n, "step");
            let mut t = match l {
                Lang::En => format!("Not known: {reason}"),
                Lang::Fr => format!("Inconnu : {reason}"),
            };
            if !what.is_empty() {
                t = format!("{what}: {t}");
            }
            if !at.is_empty() {
                t.push_str(&match l {
                    Lang::En => format!(" (step {at})"),
                    Lang::Fr => format!(" (étape {at})"),
                });
            }
            t
        }
    }
}

/// The words after a node that was not expanded here.
pub fn marks(n: &Value, l: Lang) -> Option<&'static str> {
    if flag(n, "cycle") {
        Some(l.t("cycle: already on this path", "cycle : déjà sur ce chemin"))
    } else if flag(n, "repeated") {
        Some(l.t("shown above", "déjà montré plus haut"))
    } else if flag(n, "truncated") {
        Some(l.t("cut: limit reached", "coupé : limite atteinte"))
    } else {
        None
    }
}

/// One applied step of a query column, in words.
pub fn step_text(h: &Value, l: Lang) -> String {
    let (from, detail) = (s(h, "from"), s(h, "detail"));
    let what = match (s(h, "action"), l) {
        ("renamed", Lang::En) => format!("renamed from {from}"),
        ("renamed", Lang::Fr) => format!("renommée depuis {from}"),
        ("type", _) => l.t("type changed", "type modifié").to_string(),
        ("transformed", _) => l.t("transformed", "transformée").to_string(),
        ("replaced", _) => l.t("values replaced", "valeurs remplacées").to_string(),
        ("duplicated", Lang::En) => format!("duplicated from {from}"),
        ("duplicated", Lang::Fr) => format!("dupliquée depuis {from}"),
        ("expanded", Lang::En) => format!("expanded: {detail}"),
        ("expanded", Lang::Fr) => format!("développée : {detail}"),
        ("merged", Lang::En) => format!("merged {detail}"),
        ("merged", Lang::Fr) => format!("fusionnée {detail}"),
        ("navigated", Lang::En) => format!("navigation {detail}"),
        ("navigated", Lang::Fr) => format!("navigation {detail}"),
        ("promoted_headers", _) => l
            .t(
                "headers promoted from the first row",
                "en-têtes promus depuis la première ligne",
            )
            .to_string(),
        _ => l.t("named by the step", "nommée par l'étape").to_string(),
    };
    match l {
        Lang::En => format!("Step {}: {what}", s(h, "step")),
        Lang::Fr => format!("Étape {} : {what}", s(h, "step")),
    }
}

/// The detail lines under a node: its expression, its query steps.
fn details(n: &Value, l: Lang) -> Vec<String> {
    let mut out = Vec::new();
    let e = s(n, "expression");
    if !e.is_empty() {
        let one: String = e.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut cut: String = one.chars().take(MAX_EXPR).collect();
        if one.chars().count() > MAX_EXPR {
            cut.push('…');
        }
        out.push(format!("= {cut}"));
    }
    for h in n.get("steps").and_then(Value::as_array).into_iter().flatten() {
        out.push(step_text(h, l));
    }
    out
}

/// The tree as indented lines (two spaces a level), for Copy and the tests.
pub fn lines(v: &Value, l: Lang) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(tree) = v.get("tree") {
        walk(tree, 0, l, &mut out);
    }
    out
}

fn walk(n: &Value, depth: usize, l: Lang, out: &mut Vec<String>) {
    if out.len() >= MAX_LINES || depth > MAX_DEPTH {
        return;
    }
    let pad = "  ".repeat(depth);
    let mut line = format!("{pad}{}", node_text(n, l));
    if let Some(m) = marks(n, l) {
        line.push_str(&format!(" [{m}]"));
    }
    out.push(line);
    for d in details(n, l) {
        out.push(format!("{pad}    {d}"));
    }
    for c in children(n) {
        walk(c, depth.saturating_add(1), l, out);
    }
}

/// Draws the answer of `model.lineage`.
pub fn show(ui: &mut Ui, v: &Value, l: Lang, t: &Tokens) {
    let count = v.get("nodes").and_then(Value::as_u64).unwrap_or(0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(match l {
            Lang::En => format!("{count} steps from the field to its sources"),
            Lang::Fr => format!("{count} étapes du champ jusqu'à ses sources"),
        }));
        if ui.button(l.t("Copy as text", "Copier en texte")).clicked() {
            ui.ctx().copy_text(lines(v, l).join("\n"));
        }
    });
    if flag(v, "truncated") {
        ui.label(
            RichText::new(format!(
                "⚠ {}",
                l.t(
                    "The tree was cut at the depth or size limit: open the cut objects' own lineage to see further.",
                    "L'arbre a été coupé à la limite de profondeur ou de taille : ouvrez le lignage des objets coupés pour aller plus loin.",
                )
            ))
            .color(t.warn),
        );
    }
    ui.label(
        RichText::new(l.t(
            "Each object is opened once; Tab moves between lines, Space or Enter opens one.",
            "Chaque objet est ouvert une fois ; Tab passe d'une ligne à l'autre, Espace ou Entrée en ouvre une.",
        ))
        .color(t.text_dim),
    );
    let Some(tree) = v.get("tree") else {
        return;
    };
    let h = (ui.available_height() - 8.0).max(160.0);
    let mut shown = 0usize;
    egui::ScrollArea::vertical()
        .id_salt("bicraft-lineage")
        .max_height(h)
        .auto_shrink([false, true])
        .show(ui, |ui| draw(ui, tree, 0, "0".into(), l, t, &mut shown));
}

fn draw(ui: &mut Ui, n: &Value, depth: usize, id: String, l: Lang, t: &Tokens, shown: &mut usize) {
    if *shown >= MAX_LINES || depth > MAX_DEPTH {
        return;
    }
    *shown = shown.saturating_add(1);
    let mut text = node_text(n, l);
    if let Some(m) = marks(n, l) {
        text.push_str(&format!("  [{m}]"));
    }
    let unknown = s(n, "kind") == "unknown";
    let rich = |x: String| {
        let r = RichText::new(x).font(theme::font(13.0));
        if unknown || marks(n, l).is_some() {
            r.color(t.text_dim)
        } else {
            r.color(t.text)
        }
    };
    let kids = children(n);
    let details = details(n, l);
    if kids.is_empty() && details.is_empty() {
        ui.add(egui::Label::new(rich(text)).sense(Sense::click()));
        return;
    }
    egui::CollapsingHeader::new(rich(text))
        .id_salt(("bicraft-lineage-node", &id))
        .default_open(depth < OPEN_LEVELS)
        .show(ui, |ui| {
            for d in details {
                ui.add(
                    egui::Label::new(
                        RichText::new(d)
                            .font(egui::FontId::monospace(12.0))
                            .color(t.text_dim),
                    )
                    .sense(Sense::click()),
                );
            }
            for (i, c) in kids.iter().enumerate() {
                draw(ui, c, depth.saturating_add(1), format!("{id}.{i}"), l, t, shown);
            }
        });
}
