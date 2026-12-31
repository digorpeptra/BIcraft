//! What the Power Query editor does with the columns picked in its preview: the ways Split column
//! cuts a text (Microsoft Learn, "Split columns by delimiter", "… by positions"), Copy on a
//! column's header, and how the View tab's switches show the preview's texts.
//!
//! Role: edit column query

use egui::Ui;
use serde_json::{Value, json};

use crate::get_data::Preview;
use crate::i18n::Lang;
use crate::pq_editor::{Editor, Field, FieldKind, Form};
use crate::pq_tabs::TabAct;
use crate::widgets::Why;

/// The View tab's switches of how the window looks, kept with the preferences.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Look {
    /// The pane of the applied steps.
    pub settings: bool,
    pub formula_bar: bool,
    /// The preview's values in a font whose characters have one width.
    pub monospaced: bool,
    /// Spaces that are easily missed, tabs and line breaks are drawn as marks.
    pub whitespace: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            settings: true,
            formula_bar: true,
            monospaced: false,
            whitespace: false,
        }
    }
}

impl Look {
    pub fn from_json(v: Option<&Value>) -> Self {
        let was = Self::default();
        let on = |key: &str, was: bool| v.and_then(|v| v.get(key)).and_then(Value::as_bool).unwrap_or(was);
        Self {
            settings: on("settings", was.settings),
            formula_bar: on("formula_bar", was.formula_bar),
            monospaced: on("monospaced", was.monospaced),
            whitespace: on("whitespace", was.whitespace),
        }
    }

    pub fn to_json(self) -> Value {
        json!({"settings": self.settings, "formula_bar": self.formula_bar,
            "monospaced": self.monospaced, "whitespace": self.whitespace})
    }
}

/// `text` with marks for what does not show: spaces at its ends or beside another one, no-break
/// spaces, tabs and line breaks.
pub fn marked(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let blank = |i: Option<usize>| i.and_then(|i| chars.get(i)).is_none_or(|c| c.is_whitespace());
    let mut out = String::with_capacity(text.len());
    for (i, c) in chars.iter().enumerate() {
        match c {
            ' ' if blank(i.checked_sub(1)) || blank(i.checked_add(1)) => out.push('·'),
            '\u{a0}' | '\u{202f}' => out.push('°'),
            '\t' => out.push('→'),
            '\n' => out.push('↵'),
            // (one mark for the two characters of a Windows line break)
            '\r' if chars.get(i.saturating_add(1)) == Some(&'\n') => {}
            '\r' => out.push('↵'),
            c => out.push(*c),
        }
    }
    out
}

/// The kinds of characters Split column cuts between: `transition`, English, French.
const TRANSITIONS: [(&str, &str, &str); 4] = [
    (
        "lower_to_upper",
        "Lowercase to uppercase",
        "Minuscule à majuscule",
    ),
    (
        "upper_to_lower",
        "Uppercase to lowercase",
        "Majuscule à minuscule",
    ),
    (
        "digit_to_non_digit",
        "Digit to non-digit",
        "Chiffre à autre caractère",
    ),
    (
        "non_digit_to_digit",
        "Non-digit to digit",
        "Autre caractère à chiffre",
    ),
];

/// Whether a text is cut between `a` and the character `b` after it.
fn cut(transition: &str, a: char, b: char) -> bool {
    match transition {
        "lower_to_upper" => a.is_ascii_lowercase() && b.is_ascii_uppercase(),
        "upper_to_lower" => a.is_ascii_uppercase() && b.is_ascii_lowercase(),
        "digit_to_non_digit" => a.is_ascii_digit() && !b.is_ascii_digit(),
        "non_digit_to_digit" => !a.is_ascii_digit() && b.is_ascii_digit(),
        _ => false,
    }
}

/// The most parts a text of `column` has among the rows shown, two at least.
fn parts(p: &Preview, column: &str, transition: &str) -> usize {
    let Some(at) = p.columns.iter().position(|(n, _)| n == column) else {
        return 2;
    };
    p.rows
        .iter()
        .filter_map(|r| r.get(at).and_then(Value::as_str))
        .map(|t| {
            let cuts = t
                .chars()
                .zip(t.chars().skip(1))
                .filter(|(a, b)| cut(transition, *a, *b));
            cuts.count().saturating_add(1)
        })
        .max()
        .unwrap_or(2)
        .max(2)
}

fn title(l: Lang) -> &'static str {
    l.t(
        "Split column by positions",
        "Fractionner la colonne par positions",
    )
}

fn position_fields() -> Vec<Field> {
    vec![
        Field {
            key: "positions",
            en: "Positions (from 0, separated by commas)",
            fr: "Positions (à partir de 0, séparées par des virgules)",
            kind: FieldKind::Positions,
            value: "0, 2".into(),
        },
        crate::pq_tabs::split_into_field(),
    ]
}

fn part_fields(parts: usize) -> Vec<Field> {
    vec![
        Field {
            key: "parts",
            en: "Number of columns",
            fr: "Nombre de colonnes",
            kind: FieldKind::Count,
            value: parts.to_string(),
        },
        crate::pq_tabs::split_into_field(),
    ]
}

/// The positions typed, such as `0, 6, 14`: whole numbers going up.
pub fn positions(text: &str) -> Option<Vec<u64>> {
    let at: Vec<u64> = text
        .split([',', ';'])
        .map(|x| x.trim().parse().ok())
        .collect::<Option<_>>()?;
    at.windows(2).all(|w| matches!(w, [a, b] if a < b)).then_some(at)
}

/// Split column's ways of cutting, but by delimiter and by number of characters: the items of its
/// menu on the ribbon and on a header.
pub fn split_items(ui: &mut Ui, e: &Editor, column: &str, l: Lang, acts: &mut Vec<TabAct>) {
    let Some(Ok(p)) = &e.preview else { return };
    let ty = p
        .columns
        .iter()
        .find(|(n, _)| n == column)
        .map(|(_, t)| t.as_str());
    let ok = ty.is_none_or(|t| t == "string");
    let why = l.t(
        "Only text is cut there: change the column's type to text first.",
        "Seul un texte est coupé ainsi : donnez d'abord le type texte à la colonne.",
    );
    let mut item = |ui: &mut Ui, label: &str, title: &str, step: Value, fields: Vec<Field>| {
        let r = ui.add_enabled(ok, egui::Button::new(label)).why_disabled(why);
        if r.clicked() {
            acts.push(TabAct::Form(Form::Params {
                title: title.to_string(),
                step,
                fields,
            }));
            ui.close();
        }
    };
    item(
        ui,
        l.t("By positions", "Par positions"),
        title(l),
        json!({"kind": "split_positions", "column": column}),
        position_fields(),
    );
    for (transition, en, fr) in TRANSITIONS {
        let label = l.t(en, fr);
        item(
            ui,
            label,
            label,
            json!({"kind": "split_transition", "column": column, "transition": transition}),
            part_fields(parts(p, column, transition)),
        );
    }
}

/// The step settings gear of a split of this module.
pub fn settings_form(v: &Value, l: Lang) -> Option<Form> {
    let (title, mut fields) = match v.get("kind")?.as_str()? {
        "split_positions" => (title(l), position_fields()),
        "split_transition" => {
            let of = v.get("transition")?.as_str()?;
            let (_, en, fr) = TRANSITIONS.into_iter().find(|t| t.0 == of)?;
            (l.t(en, fr), part_fields(2))
        }
        _ => return None,
    };
    for f in &mut fields {
        let one = |v: &Value| v.as_u64().map(|n| n.to_string());
        // (into rows: no number of columns)
        let Some(v) = v.get(f.key) else { continue };
        f.value = match v {
            Value::Bool(b) => b.to_string(),
            Value::Array(all) => all.iter().map(one).collect::<Option<Vec<_>>>()?.join(", "),
            v => one(v)?,
        };
    }
    Some(Form::Params {
        title: title.to_string(),
        step: v.clone(),
        fields,
    })
}

/// The item of a type menu that asks the culture the texts are written in; true: clicked.
pub fn using_locale(ui: &mut Ui, l: Lang) -> bool {
    ui.separator();
    let hit = ui
        .button(l.t("Using locale…", "Avec les paramètres régionaux…"))
        .clicked();
    if hit {
        ui.close();
    }
    hit
}

/// Change type with a culture, its type the one a text of the first of `columns` shown looks like.
pub fn locale_form(e: &Editor, columns: &[String]) -> Form {
    let first = e.preview.as_ref().and_then(|p| {
        let p = p.as_ref().ok()?;
        let at = p.columns.iter().position(|(n, _)| columns.first() == Some(n))?;
        p.rows.iter().find_map(|r| r.get(at)?.as_str())
    });
    let digits = first.map_or(0, |t| t.chars().filter(char::is_ascii_digit).count());
    let like = match first {
        Some(t) if digits >= 6 && t.matches(['/', '.', '-']).count() == 2 && t.contains(':') => "datetime",
        Some(t) if digits >= 4 && t.matches(['/', '.', '-']).count() == 2 && !t.contains(',') => "date",
        Some(t) if t.contains(':') => "time",
        _ => "decimal",
    };
    Form::ChangeType {
        ty: crate::pq_editor::TYPES
            .iter()
            .position(|x| x.0 == like)
            .unwrap_or(0),
        culture: Some("en-US".into()),
    }
}

/// A value as a cell of a spreadsheet takes it from the clipboard: between quotes when it holds a
/// tab, a line break or a quote at its start.
fn pasted(text: String) -> String {
    if text.contains(['\t', '\n', '\r']) || text.starts_with('"') {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text
    }
}

/// The columns `names` of the rows shown, in the table's order: a line of their names, then a line
/// for each row, tabs between the values (nothing for null). `None` when none is shown.
pub fn copied(p: &Preview, names: &[String]) -> Option<String> {
    let at: Vec<usize> = (0..p.columns.len())
        .filter(|i| p.columns.get(*i).is_some_and(|(n, _)| names.contains(n)))
        .collect();
    if at.is_empty() {
        return None;
    }
    let line = |cells: Vec<String>| cells.into_iter().map(pasted).collect::<Vec<_>>().join("\t");
    let head = at
        .iter()
        .filter_map(|i| p.columns.get(*i))
        .map(|(n, _)| n.clone());
    let mut lines = vec![line(head.collect())];
    for r in &p.rows {
        let value = |i: &usize| r.get(*i).map(crate::pq_editor::value_text).unwrap_or_default();
        lines.push(line(at.iter().map(value).collect()));
    }
    Some(lines.join("\r\n"))
}

/// What was copied, in words: only the rows shown are, which it says when there are more.
pub fn copied_text(p: &Preview, l: Lang) -> String {
    let rows = p.rows.len();
    if p.truncated {
        crate::tr!(
            l,
            "Copied: the first {rows} rows, those shown. Export results writes every row.",
            "Copié : les {rows} premières lignes, celles affichées. Exporter les résultats écrit toutes les lignes.",
            rows
        )
    } else {
        crate::tr!(l, "Copied: {rows} rows.", "Copié : {rows} lignes.", rows)
    }
}
