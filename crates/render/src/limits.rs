//! What a chart's analytics do not show, and why, in words for the reader: the Analytics pane,
//! `visual.analytics`' answer, the snapshot (`data.analytics_limits`) and the render note give
//! the same sentence. The engine finds the limits, this module words them (English, French).
//!
//! Role: format visual warning

use serde_json::{Value, json};

/// One limit of a chart's analytics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    /// The analytics kind it is about (`visual.analytics` `kind`).
    pub kind: &'static str,
    pub code: &'static str,
    /// Whether that kind is still drawn: the limit then qualifies what is shown.
    pub drawn: bool,
}

/// What is said of an analysis line that could not read every row (English, French).
const LINE_ROWS: (&str, &str) = (
    "This line reads the first rows only: the result was cut before a visual calculation or \"Show value as\" was applied.",
    "Cette ligne ne lit que les premières lignes : le résultat a été coupé avant d'appliquer un calcul visuel ou « Afficher la valeur comme ».",
);

/// Every limit: kind, code, whether the kind is still drawn, English, French.
const LIMITS: &[(&str, &str, bool, &str, &str)] = &[
    (
        "anomaly_detection",
        "anomaly_legend",
        false,
        "Anomalies are not found on a line chart with a legend: remove the Legend field.",
        "Les anomalies ne sont pas recherchées sur un graphique en courbes avec légende : retirez le champ Légende.",
    ),
    (
        "anomaly_detection",
        "anomaly_values",
        false,
        "Anomalies are found on a line chart with one value and no secondary value.",
        "Les anomalies sont recherchées sur un graphique en courbes à une seule valeur, sans valeur secondaire.",
    ),
    (
        "anomaly_detection",
        "anomaly_multiples",
        false,
        "Anomalies are not found in small multiples.",
        "Les anomalies ne sont pas recherchées dans les petits multiples.",
    ),
    (
        "anomaly_detection",
        "anomaly_few",
        false,
        "Too few values to find anomalies: at least four are needed.",
        "Trop peu de valeurs pour rechercher les anomalies : il en faut au moins quatre.",
    ),
    (
        "anomaly_detection",
        "anomaly_many",
        false,
        "Too many points to find anomalies (over 100,000): use a coarser axis.",
        "Trop de points pour rechercher les anomalies (plus de 100 000) : choisissez un axe moins fin.",
    ),
    (
        "anomaly_detection",
        "anomaly_rows",
        true,
        "Anomalies are estimated from the first rows only: the result was cut.",
        "Les anomalies sont estimées sur les premières lignes seulement : le résultat a été coupé.",
    ),
    (
        "forecast",
        "forecast_multiples",
        false,
        "No forecast in small multiples.",
        "Pas de prévision dans les petits multiples.",
    ),
    (
        "forecast",
        "forecast_axis",
        false,
        "A forecast needs one date or number field on a continuous X axis.",
        "Une prévision demande un seul champ date ou nombre sur un axe X continu.",
    ),
    (
        "forecast",
        "forecast_unit",
        false,
        "No forecast: only a length in points is supported, and the file sets another unit.",
        "Pas de prévision : seule une durée en points est prise en charge, et le fichier utilise une autre unité.",
    ),
    (
        "forecast",
        "forecast_settings",
        false,
        "No forecast: its settings in the file are not ones BIcraft reads.",
        "Pas de prévision : ses réglages dans le fichier ne sont pas de ceux que BIcraft lit.",
    ),
    (
        "forecast",
        "forecast_few",
        false,
        "Too few values to forecast: five, or two whole seasons and five more than a season.",
        "Trop peu de valeurs pour une prévision : il en faut cinq, ou deux saisons entières et cinq de plus qu'une saison.",
    ),
    (
        "forecast",
        "forecast_many",
        false,
        "Too many points to forecast (over 100,000): use a coarser axis.",
        "Trop de points pour une prévision (plus de 100 000) : choisissez un axe moins fin.",
    ),
    (
        "forecast",
        "forecast_uneven",
        false,
        "No forecast: the X axis' values are not at even steps, or too many are missing.",
        "Pas de prévision : les valeurs de l'axe X ne sont pas à pas réguliers, ou il en manque trop.",
    ),
    (
        "forecast",
        "forecast_rows",
        false,
        "No forecast: the result was cut before its last rows.",
        "Pas de prévision : le résultat a été coupé avant ses dernières lignes.",
    ),
    (
        "forecast",
        "forecast_some",
        true,
        "Some legend series have no forecast: too few values, or values not at even steps.",
        "Certaines séries de la légende n'ont pas de prévision : trop peu de valeurs, ou des valeurs à pas irréguliers.",
    ),
    (
        "forecast",
        "forecast_series",
        true,
        "Only the first 12 legend series have a forecast.",
        "Seules les 12 premières séries de la légende ont une prévision.",
    ),
    (
        "forecast",
        "forecast_length",
        true,
        "The forecast stops at 1,000 points.",
        "La prévision s'arrête à 1 000 points.",
    ),
    (
        "error_bars",
        "error_multiples",
        false,
        "No error bars on stacked bars in small multiples.",
        "Pas de barres d'erreur sur des barres empilées dans les petits multiples.",
    ),
    (
        "error_bars",
        "error_bounds",
        false,
        "Error bars left out: their bounds could not be evaluated.",
        "Barres d'erreur omises : leurs bornes n'ont pas pu être évaluées.",
    ),
    (
        "trend",
        "trend_stacked",
        false,
        "No trend line on stacked bars, columns and areas.",
        "Pas de courbe de tendance sur des barres, colonnes ou aires empilées.",
    ),
    (
        "constant",
        "constant_percent",
        false,
        "A constant line on the value axis is not drawn on a 100% chart.",
        "Une ligne constante sur l'axe des valeurs n'est pas dessinée sur un graphique 100 %.",
    ),
    (
        "constant",
        "constant_x",
        false,
        "A constant line on the X axis is drawn on a scatter chart, or on a line, area or column chart with a continuous number axis.",
        "Une ligne constante sur l'axe X est dessinée sur un nuage de points, ou sur des courbes, aires ou colonnes à axe numérique continu.",
    ),
    ("average", "average_rows", true, LINE_ROWS.0, LINE_ROWS.1),
    ("min", "min_rows", true, LINE_ROWS.0, LINE_ROWS.1),
    ("max", "max_rows", true, LINE_ROWS.0, LINE_ROWS.1),
    ("median", "median_rows", true, LINE_ROWS.0, LINE_ROWS.1),
    ("percentile", "percentile_rows", true, LINE_ROWS.0, LINE_ROWS.1),
    ("trend", "trend_rows", true, LINE_ROWS.0, LINE_ROWS.1),
    ("ratio_line", "ratio_rows", true, LINE_ROWS.0, LINE_ROWS.1),
];

impl Limit {
    /// Every limit.
    pub fn all() -> impl Iterator<Item = Limit> {
        LIMITS.iter().filter_map(|l| Limit::of(l.1))
    }

    /// The limit of a code; `None` for a code that is not one.
    pub fn of(code: &str) -> Option<Limit> {
        LIMITS
            .iter()
            .find(|l| l.1 == code)
            .map(|(kind, code, drawn, ..)| Limit {
                kind,
                code,
                drawn: *drawn,
            })
    }

    /// That a line of kind `kind` reads the first rows only.
    pub fn of_rows(kind: &str) -> Option<Limit> {
        LIMITS
            .iter()
            .find(|l| l.0 == kind && l.3 == LINE_ROWS.0)
            .and_then(|l| Limit::of(l.1))
    }

    /// The sentence, in French when `fr`.
    pub fn text(self, fr: bool) -> &'static str {
        LIMITS
            .iter()
            .find(|l| l.1 == self.code)
            .map_or("", |l| if fr { l.4 } else { l.3 })
    }

    /// `{kind, code, drawn, text}`, as the snapshot and the commands give it.
    pub fn json(self) -> Value {
        json!({"kind": self.kind, "code": self.code, "drawn": self.drawn, "text": self.text(false)})
    }
}

/// The limits of data `d` (`analytics_limits`).
pub fn of_data(d: &Value) -> Vec<Limit> {
    d.get("analytics_limits")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(LIMITS.len())
        .filter_map(|l| Limit::of(l.get("code")?.as_str()?))
        .collect()
}
