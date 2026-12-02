//! The language of the step names the Power Query editor writes (gap G67): English, the names
//! of queries saved by Power BI Desktop in English (`transform.rs`), or French, BIcraft's own
//! French names, translated from the meaning of the English ones. Desktop's French step names
//! were not observed (docs/formats/locales.md, "Power Query step names"), so a French name may
//! differ from the one a French Desktop writes; a step name is only a name, the M reads the same.

use super::transform::Transform;
use super::transform_more::{ColumnOp, More, Stat};

/// The language of the step names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StepLanguage {
    #[default]
    English,
    French,
}

impl StepLanguage {
    /// French for a `fr` tag (`fr`, `fr-FR`, `fr_CA`, any case), English otherwise.
    pub fn from_tag(tag: &str) -> Self {
        let primary = tag.trim().split(['-', '_']).next().unwrap_or("");
        if primary.eq_ignore_ascii_case("fr") {
            StepLanguage::French
        } else {
            StepLanguage::English
        }
    }
}

/// The name the editor gives transform `t`'s step in language `lang`.
pub fn step_name(t: &Transform, lang: StepLanguage) -> String {
    match lang {
        StepLanguage::English => t.step_name(),
        StepLanguage::French => french(t),
    }
}

fn french(t: &Transform) -> String {
    match t {
        Transform::FilterRows { .. } | Transform::FilterValues { .. } => "Lignes filtrées".into(),
        Transform::RemoveColumns(_) => "Colonnes supprimées".into(),
        Transform::KeepColumns(_) => "Autres colonnes supprimées".into(),
        Transform::RenameColumns(_) => "Colonnes renommées".into(),
        Transform::ChangeType(_) => "Type modifié".into(),
        Transform::PromoteHeaders => "En-têtes promus".into(),
        Transform::Sort(_) => "Lignes triées".into(),
        Transform::RemoveDuplicates(_) => "Doublons supprimés".into(),
        Transform::ReplaceValues { .. } => "Valeur remplacée".into(),
        Transform::GroupBy { .. } => "Lignes regroupées".into(),
        Transform::Merge { .. } => "Requêtes fusionnées".into(),
        Transform::Expand { column, .. } => format!("{column} développé"),
        Transform::Append(_) => "Requête ajoutée".into(),
        Transform::AddColumn { .. } => "Colonne personnalisée ajoutée".into(),
        Transform::SplitColumn { .. } => "Colonne fractionnée par délimiteur".into(),
        Transform::Unpivot { other: true, .. } => "Autres colonnes dépivotées".into(),
        Transform::Unpivot { other: false, .. } => "Colonnes dépivotées".into(),
        Transform::Pivot { .. } => "Colonne pivotée".into(),
        Transform::Custom => "Personnalisé".into(),
        Transform::More(x) => french_more(x),
    }
}

/// A step that adds a column instead of changing one in place.
fn inserted(name: &str) -> String {
    format!("{name} (colonne insérée)")
}

fn french_more(m: &More) -> String {
    match m {
        More::RemoveTopRows(_) => "Premières lignes supprimées".into(),
        More::RemoveBottomRows(_) => "Dernières lignes supprimées".into(),
        More::KeepTopRows(_) => "Premières lignes conservées".into(),
        More::KeepBottomRows(_) => "Dernières lignes conservées".into(),
        More::KeepRange { .. } => "Plage de lignes conservée".into(),
        More::RemoveAlternateRows { .. } => "Lignes alternées supprimées".into(),
        More::RemoveBlankRows => "Lignes vides supprimées".into(),
        More::RemoveErrors(_) => "Erreurs supprimées".into(),
        More::KeepErrors(_) => "Erreurs conservées".into(),
        More::ReplaceErrors { .. } => "Erreurs remplacées".into(),
        More::FillDown(_) => "Rempli vers le bas".into(),
        More::FillUp(_) => "Rempli vers le haut".into(),
        More::ReverseRows => "Lignes inversées".into(),
        More::Transpose => "Table transposée".into(),
        More::DemoteHeaders => "En-têtes rétrogradés".into(),
        More::ReorderColumns(_) => "Colonnes réordonnées".into(),
        More::DuplicateColumn { .. } => "Colonne dupliquée".into(),
        More::AddIndex { .. } => "Index ajouté".into(),
        More::MergeColumns { add: false, .. } => "Colonnes fusionnées".into(),
        More::MergeColumns { add: true, .. } => inserted("Colonnes fusionnées"),
        More::ConditionalColumn { .. } => "Colonne conditionnelle ajoutée".into(),
        More::ColumnOp { op, add: false, .. } => column_op(op).into(),
        More::ColumnOp { op, add: true, .. } => inserted(column_op(op)),
        More::Statistics { stat, add: false, .. } => stat_step(*stat).into(),
        More::Statistics { stat, add: true, .. } => inserted(stat_step(*stat)),
    }
}

fn stat_step(s: Stat) -> &'static str {
    match s {
        Stat::Sum => "Somme calculée",
        Stat::Min => "Minimum calculé",
        Stat::Max => "Maximum calculé",
        Stat::Median => "Médiane calculée",
        Stat::Average => "Moyenne calculée",
        Stat::StandardDeviation => "Écart type calculé",
        Stat::Count => "Valeurs comptées",
        Stat::CountDistinct => "Valeurs distinctes comptées",
    }
}

fn column_op(op: &ColumnOp) -> &'static str {
    match op {
        ColumnOp::Lower => "Texte en minuscules",
        ColumnOp::Upper => "Texte en majuscules",
        ColumnOp::Proper => "Chaque mot en majuscule",
        ColumnOp::Trim => "Texte découpé",
        ColumnOp::Clean => "Texte nettoyé",
        ColumnOp::Prefix(_) => "Préfixe ajouté",
        ColumnOp::Suffix(_) => "Suffixe ajouté",
        ColumnOp::Length => "Longueur du texte calculée",
        ColumnOp::FirstChars(_) => "Premiers caractères extraits",
        ColumnOp::LastChars(_) => "Derniers caractères extraits",
        ColumnOp::TextRange { .. } => "Plage de texte extraite",
        ColumnOp::BeforeDelimiter(_) => "Texte avant le délimiteur extrait",
        ColumnOp::AfterDelimiter(_) => "Texte après le délimiteur extrait",
        ColumnOp::BetweenDelimiters(..) => "Texte entre les délimiteurs extrait",
        ColumnOp::Year => "Année extraite",
        ColumnOp::Month => "Mois extrait",
        ColumnOp::Day => "Jour extrait",
        ColumnOp::Quarter => "Trimestre extrait",
        ColumnOp::MonthName => "Nom du mois extrait",
        ColumnOp::DayName => "Nom du jour extrait",
        ColumnOp::DayOfWeek => "Jour de la semaine extrait",
        ColumnOp::WeekOfYear => "Semaine de l'année extraite",
        ColumnOp::DayOfYear => "Jour de l'année extrait",
        ColumnOp::WeekOfMonth => "Semaine du mois extraite",
        ColumnOp::StartOfMonth => "Début du mois calculé",
        ColumnOp::EndOfMonth => "Fin du mois calculée",
        ColumnOp::StartOfYear => "Début de l'année calculé",
        ColumnOp::EndOfYear => "Fin de l'année calculée",
        ColumnOp::StartOfQuarter => "Début du trimestre calculé",
        ColumnOp::EndOfQuarter => "Fin du trimestre calculée",
        ColumnOp::StartOfWeek => "Début de la semaine calculé",
        ColumnOp::EndOfWeek => "Fin de la semaine calculée",
        ColumnOp::StartOfDay => "Début du jour calculé",
        ColumnOp::EndOfDay => "Fin du jour calculée",
        ColumnOp::DaysInMonth => "Jours du mois calculés",
        ColumnOp::Age => "Âge calculé",
        ColumnOp::DateOnly => "Date extraite",
        ColumnOp::TimeOnly => "Heure extraite",
        ColumnOp::Hour => "Heures extraites",
        ColumnOp::Minute => "Minutes extraites",
        ColumnOp::Second => "Secondes extraites",
        ColumnOp::StartOfHour => "Début de l'heure calculé",
        ColumnOp::EndOfHour => "Fin de l'heure calculée",
        ColumnOp::DurationDays => "Jours de la durée extraits",
        ColumnOp::DurationHours => "Heures de la durée extraites",
        ColumnOp::DurationMinutes => "Minutes de la durée extraites",
        ColumnOp::DurationSeconds => "Secondes de la durée extraites",
        ColumnOp::TotalYears => "Total des années calculé",
        ColumnOp::TotalDays => "Total des jours calculé",
        ColumnOp::TotalHours => "Total des heures calculé",
        ColumnOp::TotalMinutes => "Total des minutes calculé",
        ColumnOp::TotalSeconds => "Total des secondes calculé",
        ColumnOp::Round(_) => "Arrondi",
        ColumnOp::RoundUp => "Arrondi au supérieur",
        ColumnOp::RoundDown => "Arrondi à l'inférieur",
        ColumnOp::Abs => "Valeur absolue calculée",
        ColumnOp::Add(_) => "Ajouté à la colonne",
        ColumnOp::Subtract(_) => "Soustrait de la colonne",
        ColumnOp::Multiply(_) => "Colonne multipliée",
        ColumnOp::Divide(_) => "Colonne divisée",
        ColumnOp::IntegerDivide(_) => "Colonne divisée (entier)",
        ColumnOp::Modulo(_) => "Modulo calculé",
        ColumnOp::Percentage(_) => "Pourcentage calculé",
        ColumnOp::PercentOf(_) => "Pourcentage de calculé",
        ColumnOp::Power(_) => "Puissance calculée",
        ColumnOp::SquareRoot => "Racine carrée calculée",
        ColumnOp::Exponent => "Exponentielle calculée",
        ColumnOp::Log10 => "Logarithme décimal calculé",
        ColumnOp::Ln => "Logarithme népérien calculé",
        ColumnOp::Factorial => "Factorielle calculée",
        ColumnOp::Sin => "Sinus calculé",
        ColumnOp::Cos => "Cosinus calculé",
        ColumnOp::Tan => "Tangente calculée",
        ColumnOp::Asin => "Arc sinus calculé",
        ColumnOp::Acos => "Arc cosinus calculé",
        ColumnOp::Atan => "Arc tangente calculée",
        ColumnOp::IsEven => "Est pair calculé",
        ColumnOp::IsOdd => "Est impair calculé",
        ColumnOp::Sign => "Signe calculé",
        ColumnOp::ParseJson => "JSON analysé",
        ColumnOp::ParseXml => "XML analysé",
    }
}
