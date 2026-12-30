//! The tooltip of each ribbon button: one sentence, in English and French (the other languages
//! are the catalogue's, `crates/ui/lang`). The engine's own label and parameters doc stay for
//! the palette, the CLI and MCP.
//!
//! Role: describe command (ui)

use crate::i18n::Lang;

/// The sentence of ribbon command `id`, in `l`.
pub fn of(id: &str, l: Lang) -> Option<&'static str> {
    TIPS.iter().find(|t| t.0 == id).map(|t| l.t(t.1, t.2))
}

/// (command id, English, French).
#[rustfmt::skip]
const TIPS: &[(&str, &str, &str)] = &[
    ("macro.record", "Note what you do from now on, to play it again on this report or another", "Noter ce que vous faites maintenant, pour le rejouer sur ce rapport ou un autre"),
    ("macro.stop", "End the recording and see its steps", "Terminer l'enregistrement et voir ses étapes"),
    ("macro.list", "Play, change and keep recorded steps", "Exécuter, modifier et garder des étapes enregistrées"),
    ("file.open", "Open a report, a project or a model", "Ouvrir un rapport, un projet ou un modèle"),
    ("file.inspect", "Show what the open file contains", "Afficher le contenu du fichier ouvert"),
    ("file.take_changes", "Bring in what another program changed in the file, beside your unsaved changes", "Intégrer ce qu'un autre programme a modifié dans le fichier, à côté de vos modifications non enregistrées"),
    ("file.set_cache_abf", "Read this project's data from a cache file you choose", "Lire les données de ce projet dans un fichier de cache choisi"),
    ("file.save", "Save the changes to the open file", "Enregistrer les modifications dans le fichier ouvert"),
    ("file.save_as", "Save under a new name or in another format", "Enregistrer sous un autre nom ou dans un autre format"),
    ("file.redact", "Write a copy without queries and connection details, and list what to read before you share it", "Écrire une copie sans requêtes ni détails de connexion, et indiquer ce qu'il faut lire avant de la partager"),
    ("file.convert", "Convert a file to another format without opening it", "Convertir un fichier dans un autre format sans l'ouvrir"),
    ("file.diff", "Compare two files and list what differs", "Comparer deux fichiers et lister les différences"),
    ("objects.import", "Copy objects from another file into this one", "Copier des objets d'un autre fichier dans celui-ci"),
    ("file.open_in_desktop", "Open the saved file in Power BI Desktop", "Ouvrir le fichier enregistré dans Power BI Desktop"),
    ("project.new", "Create a project folder from the open model and report", "Créer un dossier de projet à partir du modèle et du rapport ouverts"),
    ("model.new", "Start a new, empty model", "Commencer un nouveau modèle vide"),
    ("template.new", "Start from a built-in report template", "Partir d'un modèle de rapport intégré"),
    ("model.set", "Change the model's culture and load options", "Modifier la culture et les options de chargement du modèle"),
    ("column.remove_variation", "Remove a column's automatic date variations", "Retirer les variantes de date automatiques d'une colonne"),
    ("column.set_value_styles", "Give values of a column their own colors", "Donner leurs propres couleurs à des valeurs d'une colonne"),
    ("model.apply_value_styles", "Apply the value colors to the report's visuals", "Appliquer les couleurs des valeurs aux visuels du rapport"),
    ("relationship.list", "See, create and edit the relationships between tables", "Voir, créer et modifier les relations entre les tables"),
    ("model.storage_stats", "See how much room each table and column takes", "Voir la place que prend chaque table et chaque colonne"),
    ("model.export_vpax", "Write the model's storage statistics to a VPAX file", "Écrire les statistiques de stockage du modèle dans un fichier VPAX"),
    ("query.list", "Edit the queries that load the data", "Modifier les requêtes qui chargent les données"),
    ("model.validate", "Check every DAX formula of the model", "Vérifier toutes les formules DAX du modèle"),
    ("model.analyze", "Check the model against best-practice rules", "Vérifier le modèle avec des règles de bonnes pratiques"),
    ("model.document", "Write a data dictionary of the model", "Écrire un dictionnaire des données du modèle"),
    ("model.usage", "Find where a table, column or measure is used", "Trouver où une table, une colonne ou une mesure est utilisée"),
    ("model.unused", "List the objects nothing uses", "Lister les objets que rien n'utilise"),
    ("model.remove_unused", "Delete the objects nothing uses", "Supprimer les objets que rien n'utilise"),
    ("table.add", "Add a table", "Ajouter une table"),
    ("model.add_date_table", "Create a calendar table with year, month and day columns", "Créer une table de calendrier avec les colonnes année, mois et jour"),
    ("source.navigate", "Load data from a file, a folder, the web or a database", "Charger des données d'un fichier, d'un dossier, du web ou d'une base de données"),
    ("source.settings", "Set the credentials and privacy level of each data source", "Régler les informations d'identification et le niveau de confidentialité de chaque source de données"),
    ("table.enter_data", "Type or paste a small table", "Saisir ou coller une petite table"),
    ("table.import", "Add a table from a file, a query or a DAX expression", "Ajouter une table à partir d'un fichier, d'une requête ou d'une expression DAX"),
    ("table.add_refresh_info", "Add a table that says when the data was last refreshed", "Ajouter une table qui indique la dernière actualisation des données"),
    ("parameter.what_if", "Add a slider that changes a value in your measures", "Ajouter un curseur qui change une valeur dans vos mesures"),
    ("parameter.fields", "Let readers choose which fields visuals show", "Laisser les lecteurs choisir les champs que les visuels affichent"),
    ("parameter.fix_field", "Point a field parameter at another column or measure", "Pointer un paramètre de champ vers une autre colonne ou mesure"),
    ("table.set", "Change the table's description, visibility or category", "Modifier la description, la visibilité ou la catégorie de la table"),
    ("model.replace_dax", "Find and replace text in every DAX formula", "Rechercher et remplacer du texte dans toutes les formules DAX"),
    ("measure.from_template", "Create one measure for each chosen measure from a template", "Créer une mesure pour chaque mesure choisie à partir d'un gabarit"),
    ("table.set_storage_mode", "Choose whether the table is imported or queried live", "Choisir si la table est importée ou interrogée en direct"),
    ("tmdl.format", "Tidy up the script's layout", "Remettre en forme le script"),
    ("tmdl.apply", "Apply the script to the model, as one undo step", "Appliquer le script au modèle, en une seule étape d'annulation"),
    ("tmdl.check", "See what the script would change without applying it", "Voir ce que le script changerait sans l'appliquer"),
    ("sources.rebase", "Move the data sources to another folder or server", "Déplacer les sources de données vers un autre dossier ou serveur"),
    ("env.apply", "Apply the parameters and servers of an environment profile", "Appliquer les paramètres et les serveurs d'un profil d'environnement"),
    ("env.check", "See what an environment profile does not cover", "Voir ce qu'un profil d'environnement ne couvre pas"),
    ("parameter.set", "Change the values of the query parameters", "Modifier les valeurs des paramètres de requête"),
    ("column.add", "Add a data column or a calculated column", "Ajouter une colonne de données ou une colonne calculée"),
    ("column.group", "Group the values of a column, or cut them into bins", "Grouper les valeurs d'une colonne, ou les découper en intervalles"),
    ("column.set", "Change the column's name, type, format or summary", "Modifier le nom, le type, le format ou l'agrégation de la colonne"),
    ("measure.add", "Write a new measure", "Écrire une nouvelle mesure"),
    ("measure.quick", "Build a common calculation without writing DAX", "Construire un calcul courant sans écrire de DAX"),
    ("measure.set", "Change the measure's name, format or description", "Modifier le nom, le format ou la description de la mesure"),
    ("measure.move", "Move the measure to another table", "Déplacer la mesure vers une autre table"),
    ("hierarchy.add", "Add a drill-down hierarchy to a table", "Ajouter à une table une hiérarchie à explorer"),
    ("hierarchy.set", "Rename a hierarchy or change its levels", "Renommer une hiérarchie ou changer ses niveaux"),
    ("calculation_group.add", "Add a calculation group", "Ajouter un groupe de calcul"),
    ("calculation_group.set", "Change the calculation group's precedence and description", "Modifier la priorité et la description du groupe de calcul"),
    ("calculation_item.add", "Add an item to a calculation group", "Ajouter un élément à un groupe de calcul"),
    ("calculation_item.set", "Change a calculation item", "Modifier un élément de calcul"),
    ("relationship.add", "Relate two columns", "Relier deux colonnes"),
    ("relationship.set", "Change a relationship's columns, direction or cardinality", "Modifier les colonnes, le sens ou la cardinalité d'une relation"),
    ("diagram.add", "Add a layout tab to the diagram", "Ajouter un onglet de disposition au diagramme"),
    ("role.add", "Add a security role", "Ajouter un rôle de sécurité"),
    ("role.set_filter", "Filter the rows a role can see", "Filtrer les lignes qu'un rôle peut voir"),
    ("role.set_permission", "Hide a table or a column from a role", "Masquer une table ou une colonne à un rôle"),
    ("report.new", "Start a blank report for this model", "Commencer un rapport vide pour ce modèle"),
    ("report.render", "Save the report's pages as pictures", "Enregistrer les pages du rapport en images"),
    ("report.export_pdf", "Save the report's pages as a PDF file", "Enregistrer les pages du rapport dans un fichier PDF"),
    ("report.print", "Print the report's pages", "Imprimer les pages du rapport"),
    ("view.set_language", "Choose the language of the text inside visuals", "Choisir la langue du texte des visuels"),
    ("view.set_culture", "Show the model's translated names", "Afficher les noms traduits du modèle"),
    ("view.set_as_of", "Set the date that relative filters and TODAY() use", "Fixer la date qu'utilisent les filtres relatifs et TODAY()"),
    ("view.set_direct_query", "Let visuals read DirectQuery tables from their source", "Laisser les visuels lire les tables DirectQuery à leur source"),
    ("culture.add", "Add a translation language to the model", "Ajouter au modèle une langue de traduction"),
    ("translation.set", "Translate a name, description or folder", "Traduire un nom, une description ou un dossier"),
    ("translations.export", "Export the translations for translators", "Exporter les traductions pour les traducteurs"),
    ("translations.import", "Import translated texts, after a preview", "Importer des textes traduits, après un aperçu"),
    ("report.custom_visuals", "See the report's custom visuals", "Voir les visuels personnalisés du rapport"),
    ("visual.import_custom", "Add a custom visual from a file", "Ajouter un visuel personnalisé à partir d'un fichier"),
    ("visual.remove_custom", "Remove a custom visual from the report", "Retirer un visuel personnalisé du rapport"),
    ("visual.scaffold", "Create the files of a new custom visual", "Créer les fichiers d'un nouveau visuel personnalisé"),
    ("visual.build", "Compile a custom visual project", "Compiler un projet de visuel personnalisé"),
    ("visual.pack", "Make a .pbiviz file from a visual project", "Faire un fichier .pbiviz d'un projet de visuel"),
    ("visual.export_bicraft_visual", "Save a BIcraft visual as a .pbiviz file", "Enregistrer un visuel BIcraft en fichier .pbiviz"),
    ("visual.set_spec", "Draw the visual from a chart specification", "Dessiner le visuel à partir d'une spécification de graphique"),
    ("visual.set_bicraft_visual", "Turn the visual into one of BIcraft's charts", "Transformer le visuel en l'un des graphiques BIcraft"),
    ("report.validate", "Check the report against its schemas and the model", "Vérifier le rapport par rapport à ses schémas et au modèle"),
    ("report.contrast", "Check that the report's texts and marks stand out from their background", "Vérifier que les textes et les marques du rapport se détachent de leur fond"),
    ("report.repair", "Repair the defects that stop the report from opening", "Réparer les défauts qui empêchent le rapport de s'ouvrir"),
    ("report_measure.add", "Write a measure that lives in the report", "Écrire une mesure propre au rapport"),
    ("report_measure.set", "Change a report measure", "Modifier une mesure du rapport"),
    ("report_measure.remove", "Delete a report measure", "Supprimer une mesure du rapport"),
    ("report.apply", "Make the report match a specification file", "Rendre le rapport conforme à un fichier de spécification"),
    ("report.check", "Compare the report with a specification file", "Comparer le rapport à un fichier de spécification"),
    ("report.extract", "Write the report as a specification file", "Écrire le rapport sous forme de fichier de spécification"),
    ("page.add", "Add a report page", "Ajouter une page au rapport"),
    ("page.set_display_option", "Fit the page, fit its width or show it at actual size", "Ajuster la page, ajuster à la largeur ou afficher en taille réelle"),
    ("visual.add", "Add a visual to the page", "Ajouter un visuel à la page"),
    ("visual.set_position", "Move or resize the visual precisely", "Déplacer ou redimensionner le visuel avec précision"),
    ("visual.place", "Put the visual on a grid cell", "Placer le visuel sur une case de la grille"),
    ("page.arrange", "Lay out the page's visuals automatically", "Disposer automatiquement les visuels de la page"),
    ("visual.bind", "Add a field to the visual", "Ajouter un champ au visuel"),
    ("visual.unbind", "Remove a field from the visual", "Retirer un champ du visuel"),
    ("visual.move_field", "Move a field inside or between the visual's wells", "Déplacer un champ dans ou entre les zones du visuel"),
    ("visual.set_aggregation", "Choose how a column is summarized", "Choisir comment une colonne est synthétisée"),
    ("visual.set_type", "Change the kind of visual", "Changer le type de visuel"),
    ("visual.set_data_format", "Format a field for this visual only", "Mettre en forme un champ pour ce visuel seulement"),
    ("visual.add_sparkline", "Add a small chart in each row of a table or matrix", "Ajouter un petit graphique à chaque ligne d'une table ou d'une matrice"),
    ("textbox.add", "Insert a text box", "Insérer une zone de texte"),
    ("image.add", "Insert a picture", "Insérer une image"),
    ("button.add", "Insert a button or a navigator", "Insérer un bouton ou un navigateur"),
    ("shape.add", "Insert a shape", "Insérer une forme"),
    ("icon.add", "Insert an icon", "Insérer une icône"),
    ("icon.set", "Change this icon or its colour", "Changer cette icône ou sa couleur"),
    ("visual.set_action", "Set what a button, shape or picture does", "Définir ce que fait un bouton, une forme ou une image"),
    ("visual.set_events", "Show the events of a table over the curve", "Afficher les événements d'une table au-dessus de la courbe"),
    ("visual.add_event", "Note what happened that day on the chart", "Noter sur le graphique ce qui s'est passé ce jour-là"),
    ("page.format", "Set the page's background, wallpaper and size", "Régler l'arrière-plan, le papier peint et la taille de la page"),
    ("visual.filter", "Filter the data of this visual", "Filtrer les données de ce visuel"),
    ("visual.clear_filters", "Clear this visual's filters", "Effacer les filtres de ce visuel"),
    ("page.filter", "Filter every visual of the page", "Filtrer tous les visuels de la page"),
    ("page.clear_filters", "Clear the page's filters", "Effacer les filtres de la page"),
    ("report.filter", "Filter every page of the report", "Filtrer toutes les pages du rapport"),
    ("report.clear_filters", "Clear the filters of every page", "Effacer les filtres de toutes les pages"),
    ("visual.format", "Change how the visual looks", "Changer l'apparence du visuel"),
    ("visual.analytics", "Add average, trend and other lines to a chart", "Ajouter à un graphique des lignes de moyenne, de tendance et d'autres"),
    ("visual.small_multiples", "Split the chart into one small chart per value", "Découper le graphique en un petit graphique par valeur"),
    ("page.interactions", "Choose how a selection in one visual affects the others", "Choisir comment une sélection dans un visuel agit sur les autres"),
    ("bookmark.capture", "Save the current view as a bookmark", "Enregistrer la vue actuelle dans un signet"),
    ("bookmark.apply", "Show a bookmark", "Afficher un signet"),
    ("report.settings", "Change the report's interaction and export settings", "Modifier les paramètres d'interaction et d'export du rapport"),
    ("report.pause_visuals", "Pause or resume the queries of the visuals", "Suspendre ou reprendre les requêtes des visuels"),
    ("report.refresh_visuals", "Recalculate every visual once", "Recalculer tous les visuels une fois"),
    ("report.query_reduction", "Choose how often visuals send queries", "Choisir à quelle fréquence les visuels envoient des requêtes"),
    ("report.add_apply_all_slicers", "Add a button that applies all slicers at once", "Ajouter un bouton qui applique tous les segments à la fois"),
    ("visual.drill_filter", "Let drilling in this visual filter the others", "Permettre à l'exploration de ce visuel de filtrer les autres"),
    ("visual.order", "Bring visuals forward or send them back", "Avancer ou reculer des visuels"),
    ("visual.set_hidden", "Show or hide visuals", "Afficher ou masquer des visuels"),
    ("visual.tab_order", "Set the order the Tab key follows", "Définir l'ordre suivi par la touche Tab"),
    ("visual.paste", "Paste the copied visuals", "Coller les visuels copiés"),
    ("visual.copy", "Copy the selected visuals", "Copier les visuels sélectionnés"),
    ("visual.cut", "Cut the selected visuals to paste them elsewhere", "Couper les visuels sélectionnés pour les coller ailleurs"),
    ("visual.copy_format", "Copy one visual's formatting onto others", "Copier la mise en forme d'un visuel sur d'autres"),
    ("visual.align", "Align or space the selected visuals", "Aligner ou espacer les visuels sélectionnés"),
    ("visual.group", "Group the selected visuals", "Grouper les visuels sélectionnés"),
    ("visual.ungroup", "Separate the visuals of a group", "Séparer les visuels d'un groupe"),
    ("visual.mobile", "Put the visual on the phone layout, or remove it", "Placer le visuel sur la disposition mobile, ou l'en retirer"),
    ("visual.mobile_auto", "Build the phone layout from the page", "Construire la disposition mobile à partir de la page"),
    ("visual.mobile_remove_all", "Empty the phone layout", "Vider la disposition mobile"),
    ("identity.apply", "Draw every BIcraft visual of the report in one style", "Dessiner tous les visuels BIcraft du rapport dans un même style"),
    ("identity.save", "Keep a style in the report under a name", "Garder un style dans le rapport sous un nom"),
    ("identity.import", "Bring in a style from a file", "Reprendre un style depuis un fichier"),
    ("identity.export", "Save a style to a file", "Enregistrer un style dans un fichier"),
    ("theme.set", "Change the report's theme", "Changer le thème du rapport"),
    ("theme.import", "Install a theme from a file", "Installer un thème à partir d'un fichier"),
    ("theme.export", "Save the report's theme to a file", "Enregistrer le thème du rapport dans un fichier"),
    ("theme.remove", "Go back to the base theme", "Revenir au thème de base"),
    ("theme.set_colors", "Change the theme's data colors", "Modifier les couleurs de données du thème"),
    ("theme.set_text_classes", "Change the theme's fonts and text sizes", "Modifier les polices et les tailles de texte du thème"),
    ("theme.set_visual_style", "Set a default for every visual of a type", "Définir un réglage par défaut pour tous les visuels d'un type"),
    ("theme.customize", "Change the theme's name, colors, fonts and styles", "Modifier le nom, les couleurs, les polices et les styles du thème"),
    ("dax.evaluate", "Run a DAX query on the data", "Exécuter une requête DAX sur les données"),
    ("dax.apply_define", "Add the query's measures and functions to the model", "Ajouter au modèle les mesures et fonctions de la requête"),
    ("dax.clear_cache", "Forget the results kept from earlier queries", "Oublier les résultats conservés des requêtes précédentes"),
    ("dax.aggregations", "Speed up the report with summaries built for its visuals", "Accélérer le rapport avec des synthèses construites pour ses visuels"),
    ("dax.memory", "Limit the memory that queries keep", "Limiter la mémoire que les requêtes conservent"),
    ("perf.results", "Measure how long each visual takes", "Mesurer le temps de chaque visuel"),
    ("model.refresh", "Reload the data from the sources", "Recharger les données depuis les sources"),
    ("model.refresh_schema", "Update columns and types from the queries, without loading rows", "Mettre à jour les colonnes et les types d'après les requêtes, sans charger de lignes"),
    ("edit.undo", "Undo the last change", "Annuler la dernière modification"),
    ("edit.redo", "Do again the change you undid", "Refaire la modification annulée"),
    ("edit.history", "See the changes you can undo or redo", "Voir les modifications à annuler ou à rétablir"),
    ("project.test", "Run the checks the project defines", "Exécuter les vérifications définies par le projet"),
    ("about.licenses", "Read BIcraft's licence and third-party notices", "Lire la licence de BIcraft et les mentions de tiers"),
    ("about.diagnostics", "Copy what to paste in a bug report", "Copier ce qu'il faut joindre à un rapport de bogue"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{At, COMMANDS};

    /// Every ribbon button has its sentence, and its tooltip says it in the window's language,
    /// with the shortcut and no command id (a developer reads the id too).
    #[test]
    fn every_ribbon_button_has_a_sentence_without_its_id() {
        let os = egui::os::OperatingSystem::Windows;
        for c in COMMANDS.iter().filter(|c| matches!(c.at, At::Ribbon { .. })) {
            assert!(of(c.id, Lang::En).is_some(), "{} has no tooltip", c.id);
            for l in [Lang::En, Lang::Fr] {
                let tip = c.tooltip(l, &Ok(()), false, os, false);
                assert!(!tip.contains(c.id), "{tip}");
                assert!(tip.starts_with(of(c.id, l).unwrap_or_default()), "{tip}");
                assert!(c.tooltip(l, &Ok(()), false, os, true).contains(c.id));
            }
        }
        let save = crate::registry::find("file.save").map(|c| c.tooltip(Lang::Fr, &Ok(()), false, os, false));
        assert_eq!(
            save.as_deref(),
            Some(
                "Enregistrer les modifications dans le fichier ouvert (Ctrl+S)\n\
                 Annuler ne défait pas le fichier écrit"
            )
        );
    }
}
