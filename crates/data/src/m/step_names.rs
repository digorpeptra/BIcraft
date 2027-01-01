//! The language of the step names the Power Query editor writes (gap G67): English, the names
//! of queries saved by Power BI Desktop in English (`transform.rs`), or French: the names Power BI
//! Desktop 2.161.851.0's French editor gave the same actions (2026-12-19, corpus
//! `crates/engine/tests/desktop/pq_step_names_fr.json`, docs/formats/locales.md "Power Query step
//! names"), and BIcraft's own French, from the meaning of the English, for the steps not observed
//! (the actions that ask values in a dialog, most added columns). A step name is only a name.

use super::transform::Transform;
use super::transform_more::{Arithmetic, ColumnOp, More, Stat};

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
        Transform::ChangeType(_, None) => "Type modifié".into(),
        Transform::ChangeType(_, Some(_)) => "Type modifié avec paramètres régionaux".into(),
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
        Transform::Unpivot { other: true, .. } => {
            "Supprimer le tableau croisé dynamique des autres colonnes".into()
        }
        Transform::Unpivot { other: false, .. } => {
            "Seules les colonnes sélectionnées ont été supprimées du tableau croisé dynamique".into()
        }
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
        More::CountRows => "Lignes comptées".into(),
        More::ToList(column) => column.clone(),
        More::SplitLength { .. } | More::SplitPositions { .. } => "Colonne fractionnée par position".into(),
        More::SplitTransition { .. } => "Colonne fractionnée par transition de caractère".into(),
        More::RemoveTopRows(_) => "Premières lignes supprimées".into(),
        More::RemoveBottomRows(_) => "Dernières lignes supprimées".into(),
        More::KeepTopRows(_) => "Premières lignes conservées".into(),
        More::KeepBottomRows(_) => "Dernières lignes conservées".into(),
        More::KeepRange { .. } => "Plage de lignes conservée".into(),
        More::RemoveAlternateRows { .. } => "Lignes alternées supprimées".into(),
        More::RemoveBlankRows => "Lignes vides supprimées".into(),
        More::RemoveErrors(_) => "Erreurs supprimées".into(),
        More::KeepErrors(_) => "Conserver les erreurs".into(),
        More::ReplaceErrors { .. } => "Erreurs remplacées".into(),
        More::FillDown(_) => "Rempli vers le bas".into(),
        More::FillUp(_) => "Rempli vers le haut".into(),
        More::ReverseRows => "Lignes inversées".into(),
        More::Transpose => "Table transposée".into(),
        More::DemoteHeaders => "En-têtes rétrogradés".into(),
        More::ReorderColumns(_) => "Colonnes permutées".into(),
        More::DuplicateColumn { .. } => "Duplication de la colonne".into(),
        More::AddIndex { .. } => "Index ajouté".into(),
        More::MergeColumns { add: false, .. } => "Colonnes fusionnées".into(),
        More::MergeColumns { add: true, .. } => inserted("Colonnes fusionnées"),
        More::ConditionalColumn { .. } => "Colonne conditionnelle ajoutée".into(),
        More::ColumnOp { op, add: false, .. } => column_op(op).into(),
        // the one added column observed in Desktop
        More::ColumnOp {
            op: ColumnOp::Upper,
            add: true,
            ..
        } => "Texte en majuscules inséré".into(),
        More::ColumnOp { op, add: true, .. } => inserted(column_op(op)),
        More::Statistics { stat, add: false, .. } => stat_step(*stat).into(),
        More::Statistics { stat, add: true, .. } => inserted(stat_step(*stat)),
        More::ColumnArithmetic { op, .. } => match op {
            Arithmetic::Add => "Addition insérée",
            Arithmetic::Multiply => "Multiplication insérée",
            Arithmetic::Subtract => "Soustraction insérée",
            Arithmetic::Divide => "Division insérée",
            Arithmetic::IntegerDivide => "Division entière insérée",
            Arithmetic::Modulo => "Modulo inséré",
            Arithmetic::Percentage => "Pourcentage inséré",
            Arithmetic::PercentOf => "Pourcentage de inséré",
        }
        .into(),
        More::InvokeFunction { .. } => "Fonction personnalisée appelée".into(),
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
        Stat::Count => "Total calculé",
        Stat::CountDistinct => "Total d'éléments distincts calculé",
    }
}

fn column_op(op: &ColumnOp) -> &'static str {
    match op {
        ColumnOp::Lower => "Texte en minuscules",
        ColumnOp::Upper => "Texte en majuscules",
        ColumnOp::Proper => "Majuscule à chaque mot",
        ColumnOp::Trim => "Espaces supprimés",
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
        ColumnOp::Quarter => "Trimestre calculé",
        ColumnOp::MonthName => "Nom du mois extrait",
        ColumnOp::DayName => "Nom du jour extrait",
        ColumnOp::DayOfWeek => "Jour de la semaine calculé",
        ColumnOp::WeekOfYear => "Semaine de l'année calculée",
        ColumnOp::DayOfYear => "Jour de l'année calculé",
        ColumnOp::WeekOfMonth => "Semaine du mois calculée",
        ColumnOp::StartOfMonth => "Début de mois calculé",
        ColumnOp::EndOfMonth => "Fin du mois calculée",
        ColumnOp::StartOfYear => "Début d'année calculé",
        ColumnOp::EndOfYear => "Fin d'année calculée",
        ColumnOp::StartOfQuarter => "Début de trimestre calculé",
        ColumnOp::EndOfQuarter => "Fin du trimestre calculée",
        ColumnOp::StartOfWeek => "Début de semaine calculé",
        ColumnOp::EndOfWeek => "Fin de semaine calculée",
        ColumnOp::StartOfDay(_) => "Début de journée calculé",
        ColumnOp::EndOfDay(_) => "Fin de journée calculée",
        ColumnOp::DaysInMonth => "Jours calculés du mois",
        ColumnOp::Age => "Âge calculé",
        ColumnOp::DateOnly => "Date extraite",
        ColumnOp::TimeOnly => "Heure extraite",
        ColumnOp::Hour => "Heure extraite",
        ColumnOp::Minute => "Minute extraite",
        ColumnOp::Second => "Seconde extraite",
        ColumnOp::StartOfHour(_) => "Début de l'heure calculé",
        ColumnOp::EndOfHour(_) => "Fin de l'heure calculée",
        ColumnOp::DurationDays => "Jours extraits",
        ColumnOp::DurationHours => "Heures extraites",
        ColumnOp::DurationMinutes => "Minutes extraites",
        ColumnOp::DurationSeconds => "Secondes extraites",
        ColumnOp::TotalYears => "Total calculé des années",
        ColumnOp::TotalDays => "Total calculé des jours",
        ColumnOp::TotalHours => "Total calculé des heures",
        ColumnOp::TotalMinutes => "Total calculé des minutes",
        ColumnOp::TotalSeconds => "Total calculé des secondes",
        ColumnOp::Round(_) => "Arrondi",
        ColumnOp::RoundUp => "Arrondi à l'entier supérieur",
        ColumnOp::RoundDown => "Arrondi à l'entier inférieur",
        ColumnOp::Abs => "Valeur absolue calculée",
        ColumnOp::Add(_) => "Ajouté à la colonne",
        ColumnOp::Subtract(_) => "Soustrait de la colonne",
        ColumnOp::Multiply(_) => "Colonne multipliée",
        ColumnOp::Divide(_) => "Colonne divisée",
        ColumnOp::IntegerDivide(_) => "Colonne divisée (entier)",
        ColumnOp::Modulo(_) => "Modulo calculé",
        ColumnOp::Percentage(_) => "Pourcentage calculé",
        ColumnOp::PercentOf(_) => "Pourcentage de calculé",
        ColumnOp::Power(p) if (p - 2.0).abs() < f64::EPSILON => "Carré calculé",
        ColumnOp::Power(p) if (p - 3.0).abs() < f64::EPSILON => "Cube calculé",
        ColumnOp::Power(_) => "Puissance calculée",
        ColumnOp::SquareRoot => "Racine carrée calculée",
        ColumnOp::Exponent => "Exposant calculé",
        ColumnOp::Log10 => "Logarithme de base 10 calculé",
        ColumnOp::Ln => "Logarithme naturel calculé",
        ColumnOp::Factorial => "Factorielle calculée",
        ColumnOp::Sin => "Sinus calculé",
        ColumnOp::Cos => "Cosinus calculé",
        ColumnOp::Tan => "Tangente calculée",
        ColumnOp::Asin => "Arc sinus calculé",
        ColumnOp::Acos => "Arc cosinus calculé",
        ColumnOp::Atan => "Arc tangente calculée",
        ColumnOp::IsEven => "Élément sélectionné est pair",
        ColumnOp::IsOdd => "Élément sélectionné est impair",
        ColumnOp::Sign => "Signe extrait",
        ColumnOp::ParseJson => "JSON analysé",
        ColumnOp::ParseXml => "XML analysé",
    }
}
