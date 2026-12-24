//! The words of the parameters form (`form.rs`): a label for each field of the forms a ribbon
//! button or menu item opens, and the verb of its button. A field only the palette's forms have
//! keeps its parameter's name.
//!
//! Role: describe command (ui)

use crate::i18n::Lang;
use crate::registry::{Cmd, Effect};

/// The label of the field `name`: its words, else the name with spaces.
pub fn label(name: &str, l: Lang) -> String {
    LABELS
        .iter()
        .find(|x| x.0 == name)
        .map_or_else(|| name.replace('_', " "), |x| l.t(x.1, x.2).to_string())
}

/// The verb of the form's button: what running command `c` does.
pub fn verb(c: &Cmd, l: Lang) -> &'static str {
    let action = c.id.split_once('.').map_or(c.id, |x| x.1);
    match action.split('_').next().unwrap_or_default() {
        "add" => l.t("Add", "Ajouter"),
        "new" | "scaffold" | "create" => l.t("Create", "Créer"),
        "remove" => l.t("Delete", "Supprimer"),
        "import" => l.t("Import", "Importer"),
        "export" => l.t("Export", "Exporter"),
        "move" | "place" => l.t("Move", "Déplacer"),
        "arrange" => l.t("Arrange", "Disposer"),
        "align" => l.t("Align", "Aligner"),
        "build" | "pack" => l.t("Build", "Générer"),
        "check" | "test" => l.t("Check", "Vérifier"),
        "rename" => l.t("Rename", "Renommer"),
        "open" => l.t("Open", "Ouvrir"),
        "save" => l.t("Save", "Enregistrer"),
        "convert" => l.t("Convert", "Convertir"),
        _ if c.effect == Effect::ReadOnly => l.t("Show", "Afficher"),
        _ => l.t("Apply", "Appliquer"),
    }
}

/// (parameter, English, French).
#[rustfmt::skip]
const LABELS: &[(&str, &str, &str)] = &[
    ("allow_connectors", "Allowed connectors", "Connecteurs autorisés"),
    ("apply_calculation_group_to", "Calculation group applies to", "Le groupe de calcul s'applique à"),
    ("apply_to", "Apply to", "Appliquer à"),
    ("as_of", "As of date", "À la date du"),
    ("author", "Author", "Auteur"),
    ("base_dir", "Base folder", "Dossier de base"),
    ("builtin", "Built-in theme", "Thème intégré"),
    ("chart_type", "Chart type", "Type de graphique"),
    ("clear", "Clear", "Effacer"),
    ("col", "Column of the grid", "Colonne de la grille"),
    ("col_span", "Columns spanned", "Colonnes occupées"),
    ("color", "Color", "Couleur"),
    ("column", "Column", "Colonne"),
    ("csv", "CSV file", "Fichier CSV"),
    ("culture", "Culture", "Culture"),
    ("data", "Data", "Données"),
    ("data_category", "Data category", "Catégorie de données"),
    ("data_roles", "Data roles", "Rôles de données"),
    ("data_root", "Data folder", "Dossier des données"),
    ("data_type", "Data type", "Type de données"),
    ("databases", "Databases", "Bases de données"),
    ("dax", "DAX expression", "Expression DAX"),
    ("delimiter", "Delimiter", "Séparateur"),
    ("description", "Description", "Description"),
    ("direction", "Direction", "Sens"),
    ("display_folder", "Display folder", "Dossier d'affichage"),
    ("display_name", "Display name", "Nom affiché"),
    ("display_option", "Page view", "Affichage de la page"),
    ("dry_run", "Preview only", "Aperçu seulement"),
    ("env_file", "Environment file", "Fichier d'environnements"),
    ("expression", "Expression", "Expression"),
    ("fail_on", "Fail on", "Échouer à partir de"),
    ("field", "Field", "Champ"),
    ("folder", "Folder", "Dossier"),
    ("force", "Continue despite errors", "Continuer malgré les erreurs"),
    ("format", "Format", "Format"),
    ("format_options", "Format options", "Options de mise en forme"),
    ("format_string", "Format string", "Chaîne de format"),
    ("format_string_definition", "Dynamic format (DAX)", "Format dynamique (DAX)"),
    ("from", "From", "De"),
    ("grid", "Grid", "Grille"),
    ("guid", "Visual identifier", "Identifiant du visuel"),
    ("height", "Height", "Hauteur"),
    ("hidden", "Hidden", "Masqué"),
    ("hosts", "Hosts", "Hôtes"),
    ("http_paths", "HTTP paths", "Chemins HTTP"),
    ("is_available_in_mdx", "Available in Excel", "Disponible dans Excel"),
    ("is_key", "Key column", "Colonne clé"),
    ("key_column", "Key column", "Colonne clé"),
    ("kind", "Kind", "Genre"),
    ("layout", "Layout", "Disposition"),
    ("then", "Then by", "Puis par"),
    ("m", "Power Query (M)", "Power Query (M)"),
    ("marker_color", "Marker color", "Couleur des marqueurs"),
    ("marker_shape", "Marker shape", "Forme des marqueurs"),
    ("marker_size", "Marker size", "Taille des marqueurs"),
    ("markers", "Markers", "Marqueurs"),
    ("max_rows", "Most rows", "Nombre maximal de lignes"),
    ("minify", "Smaller files", "Fichiers plus petits"),
    ("name", "Name", "Nom"),
    ("new_name", "New name", "Nouveau nom"),
    ("object", "Object", "Objet"),
    ("options", "Options", "Options"),
    ("out", "Save to", "Enregistrer dans"),
    ("overwrite", "Replace the file", "Remplacer le fichier"),
    ("page", "Page", "Page"),
    ("param", "Parameter", "Paramètre"),
    ("partition", "Source", "Source"),
    ("path", "File", "Fichier"),
    ("precedence", "Precedence", "Priorité"),
    ("profile", "Profile", "Profil"),
    ("property", "Property", "Propriété"),
    ("replace", "Replace the table", "Remplacer la table"),
    ("row", "Row of the grid", "Ligne de la grille"),
    ("row_label", "Row label", "Étiquette de ligne"),
    ("row_span", "Rows spanned", "Lignes occupées"),
    ("rules", "Rules", "Règles"),
    ("servers", "Servers", "Serveurs"),
    ("shape", "Shape", "Forme"),
    ("sort_by_column", "Sort by column", "Trier par colonne"),
    ("source_column", "Source column", "Colonne source"),
    ("source_map", "Add a source map", "Ajouter une carte des sources"),
    ("spec", "Specification", "Spécification"),
    ("summarization", "Summarization", "Synthèse"),
    ("summarize_by", "Summarize by", "Synthétiser par"),
    ("table", "Table", "Table"),
    ("template", "Template", "Modèle de départ"),
    ("tests", "Test file", "Fichier de tests"),
    ("theme", "Theme", "Thème"),
    ("to", "To", "Vers"),
    ("to_table", "Destination table", "Table de destination"),
    ("types", "Column types", "Types des colonnes"),
    ("ui_language", "Interface language", "Langue de l'interface"),
    ("update_dax", "Update DAX references", "Mettre à jour les références DAX"),
    ("update_report", "Update the report", "Mettre à jour le rapport"),
    ("urls", "URLs", "URL"),
    ("value", "Value", "Valeur"),
    ("variation", "Date hierarchy", "Hiérarchie de dates"),
    ("visual", "Visual", "Visuel"),
    ("visuals", "Visuals", "Visuels"),
    ("width", "Width", "Largeur"),
    ("x", "X", "X"),
    ("y", "Y", "Y"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry;

    /// The forms a button opens keep no parameter name, and no button says Run.
    #[test]
    fn a_buttons_form_is_in_words() {
        for id in [
            "table.set",
            "measure.set",
            "column.set",
            "table.import",
            "page.arrange",
        ] {
            let c = registry::find(id).unwrap();
            for f in c.form {
                assert!(LABELS.iter().any(|x| x.0 == f.name), "{id}: {}", f.name);
            }
            for l in [Lang::En, Lang::Fr] {
                assert_ne!(verb(c, l), l.t("Run", "Exécuter"), "{id}");
            }
        }
    }
}
