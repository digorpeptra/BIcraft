//! What the status bar says about the last command: the change in words ("Page added"), in
//! English and French (the other languages are the catalogue's). Commands that change nothing
//! the user sees are [`SILENT`].
//!
//! Role: describe command (ui)

use serde_json::Value;

use crate::i18n::Lang;
use crate::registry::{self, Effect};
use crate::source::Origin;

/// The words for command `id` done, in `l`; `None` for a silent or unknown one.
pub fn done(id: &str, l: Lang) -> Option<&'static str> {
    DONE.iter().find(|d| d.0 == id).map(|d| l.t(d.1, d.2))
}

/// Changing commands that say nothing: view state, recordings and drafts; and the privacy levels
/// kept in the settings, applied again each time a file opens.
pub const SILENT: &[&str] = &[
    "source.privacy",
    "view.kept",
    "macro.list",
    "macro.get",
    "macro.check",
    "view.set_language",
    "view.set_culture",
    "view.set_as_of",
    "view.set_direct_query",
    "view.interact",
    "view.keep_drill",
    "visual.expand",
    "visual.toggle_node",
    "visual.refresh",
    "diagram.move",
    "dax.set_queries",
    "tmdl.set_scripts",
    "report.pause_visuals",
    "perf.results",
    "perf.start",
    "perf.refresh",
    "perf.measures",
    "perf.stop",
    "perf.clear",
    "perf.render",
    "query.start_diagnostics",
    "query.stop_diagnostics",
    "query.diagnostics",
];

/// (command id, English, French).
#[rustfmt::skip]
const DONE: &[(&str, &str, &str)] = &[
    ("macro.record", "Recording a macro", "Enregistrement d'une macro"),
    ("macro.stop", "Recording stopped", "Enregistrement arrêté"),
    ("macro.run", "Macro played", "Macro jouée"),
    ("macro.save", "Macro kept", "Macro gardée"),
    ("macro.edit", "Macro changed", "Macro modifiée"),
    ("macro.remove", "Macro deleted", "Macro supprimée"),
    ("file.open", "File opened", "Fichier ouvert"),
    ("file.save", "Saved", "Enregistré"),
    ("file.save_as", "Saved", "Enregistré"),
    ("file.redact", "Redacted copy written", "Copie anonymisée écrite"),
    ("file.convert", "File converted", "Fichier converti"),
    ("file.set_cache_abf", "Data cache file set", "Fichier de cache défini"),
    ("file.take_changes", "The other program's changes brought in", "Modifications de l'autre programme intégrées"),
    ("file.open_in_desktop", "Opened in Desktop", "Ouvert dans Desktop"),
    ("objects.import", "Objects imported", "Objets importés"),
    ("project.new", "Project created", "Projet créé"),
    ("model.new", "Model created", "Modèle créé"),
    ("template.new", "Report created", "Rapport créé"),
    ("report.new", "Report created", "Rapport créé"),
    ("model.set", "Model changed", "Modèle modifié"),
    ("model.set_annotation", "Model changed", "Modèle modifié"),
    ("model.set_properties", "Properties changed", "Propriétés modifiées"),
    ("table.add", "Table added", "Table ajoutée"),
    ("table.enter_data", "Table added", "Table ajoutée"),
    ("table.import", "Table added", "Table ajoutée"),
    ("table.add_refresh_info", "Table added", "Table ajoutée"),
    ("table.set", "Table changed", "Table modifiée"),
    ("table.set_annotation", "Table changed", "Table modifiée"),
    ("table.set_data", "Table changed", "Table modifiée"),
    ("table.set_storage_mode", "Table changed", "Table modifiée"),
    ("table.set_refresh_policy", "Table changed", "Table modifiée"),
    ("table.remove_refresh_policy", "Table changed", "Table modifiée"),
    ("table.set_aggregations", "Table changed", "Table modifiée"),
    ("table.set_partition", "Table changed", "Table modifiée"),
    ("table.remove", "Table deleted", "Table supprimée"),
    ("table.rename", "Table renamed", "Table renommée"),
    ("column.add", "Column added", "Colonne ajoutée"),
    ("column.group", "Groups added", "Groupes ajoutés"),
    ("column.set", "Column changed", "Colonne modifiée"),
    ("column.set_annotation", "Column changed", "Colonne modifiée"),
    ("column.set_value_styles", "Column changed", "Colonne modifiée"),
    ("column.remove_variation", "Column changed", "Colonne modifiée"),
    ("column.rename", "Column renamed", "Colonne renommée"),
    ("column.remove", "Column deleted", "Colonne supprimée"),
    ("measure.add", "Measure added", "Mesure ajoutée"),
    ("measure.quick", "Measure added", "Mesure ajoutée"),
    ("measure.from_template", "Measures added", "Mesures ajoutées"),
    ("measure.set", "Measure changed", "Mesure modifiée"),
    ("measure.set_annotation", "Measure changed", "Mesure modifiée"),
    ("measure.move", "Measure moved", "Mesure déplacée"),
    ("measure.rename", "Measure renamed", "Mesure renommée"),
    ("measure.remove", "Measure deleted", "Mesure supprimée"),
    ("model.apply_value_styles", "Value styles applied", "Styles des valeurs appliqués"),
    ("model.export_vpax", "VPAX file written", "Fichier VPAX écrit"),
    ("model.remove_unused", "Unused objects removed", "Objets inutilisés supprimés"),
    ("model.add_date_table", "Date table added", "Table de dates ajoutée"),
    ("model.replace_dax", "DAX replaced", "DAX remplacé"),
    ("model.refresh", "Data refreshed", "Données actualisées"),
    ("model.refresh_schema", "Schema refreshed", "Schéma actualisé"),
    ("model.forget_data", "Kept data removed", "Données gardées supprimées"),
    ("query.apply", "Queries applied", "Requêtes appliquées"),
    ("query.export_template", "Power Query template written", "Modèle Power Query écrit"),
    ("source.export_pbids", "Data source file written", "Fichier de source de données écrit"),
    ("query.export", "Query results exported", "Résultats de la requête exportés"),
    ("query_group.add", "Query group added", "Groupe de requêtes ajouté"),
    ("query_group.rename", "Query group renamed", "Groupe de requêtes renommé"),
    ("query_group.remove", "Query group deleted", "Groupe de requêtes supprimé"),
    ("query_group.order", "Query changed", "Requête modifiée"),
    ("query.set_group", "Query changed", "Requête modifiée"),
    ("query.move", "Query changed", "Requête modifiée"),
    ("query.set_load", "Query changed", "Requête modifiée"),
    ("query.set_refresh", "Query changed", "Requête modifiée"),
    ("expression.add", "Query added", "Requête ajoutée"),
    ("expression.set", "Query changed", "Requête modifiée"),
    ("expression.rename", "Query renamed", "Requête renommée"),
    ("expression.remove", "Query deleted", "Requête supprimée"),
    ("function.add", "Function added", "Fonction ajoutée"),
    ("function.set", "Function changed", "Fonction modifiée"),
    ("function.rename", "Function renamed", "Fonction renommée"),
    ("function.rename_parameter", "Parameter renamed", "Paramètre renommé"),
    ("function.remove", "Function deleted", "Fonction supprimée"),
    ("partition.add", "Partition added", "Partition ajoutée"),
    ("partition.set", "Partition changed", "Partition modifiée"),
    ("partition.remove", "Partition deleted", "Partition supprimée"),
    ("tmdl.apply", "Script applied", "Script appliqué"),
    ("sources.rebase", "Sources changed", "Sources modifiées"),
    ("env.apply", "Environment applied", "Environnement appliqué"),
    ("source.load", "Data loaded", "Données chargées"),
    ("source.credentials", "Credentials saved", "Informations d'identification enregistrées"),
    ("source.firewall", "Privacy level changed", "Niveau de confidentialité modifié"),
    ("source.sign_in", "Signed in", "Connecté"),
    ("source.sign_out", "Signed out", "Déconnecté"),
    ("source.proxy", "Proxy set", "Proxy défini"),
    ("parameter.what_if", "Parameter added", "Paramètre ajouté"),
    ("parameter.fields", "Parameter added", "Paramètre ajouté"),
    ("parameter.fix_field", "Parameter changed", "Paramètre modifié"),
    ("parameter.set", "Parameter changed", "Paramètre modifié"),
    ("hierarchy.add", "Hierarchy added", "Hiérarchie ajoutée"),
    ("hierarchy.set", "Hierarchy changed", "Hiérarchie modifiée"),
    ("hierarchy.remove", "Hierarchy deleted", "Hiérarchie supprimée"),
    ("calculation_group.add", "Calculation group added", "Groupe de calcul ajouté"),
    ("calculation_group.set", "Calculation group changed", "Groupe de calcul modifié"),
    ("calculation_group.remove", "Calculation group deleted", "Groupe de calcul supprimé"),
    ("calculation_item.add", "Calculation item added", "Élément de calcul ajouté"),
    ("calculation_item.set", "Calculation item changed", "Élément de calcul modifié"),
    ("calculation_item.remove", "Calculation item deleted", "Élément de calcul supprimé"),
    ("relationship.add", "Relationship added", "Relation ajoutée"),
    ("relationship.set", "Relationship changed", "Relation modifiée"),
    ("relationship.remove", "Relationship deleted", "Relation supprimée"),
    ("relationship.autodetect", "Relationships detected", "Relations détectées"),
    ("diagram.add", "Layout added", "Disposition ajoutée"),
    ("diagram.rename", "Layout renamed", "Disposition renommée"),
    ("diagram.remove", "Layout deleted", "Disposition supprimée"),
    ("diagram.remove_tables", "Layout changed", "Disposition modifiée"),
    ("diagram.set", "Layout changed", "Disposition modifiée"),
    ("role.add", "Role added", "Rôle ajouté"),
    ("role.set", "Role changed", "Rôle modifié"),
    ("role.set_filter", "Role changed", "Rôle modifié"),
    ("role.set_permission", "Role changed", "Rôle modifié"),
    ("role.rename", "Role renamed", "Rôle renommé"),
    ("role.duplicate", "Role duplicated", "Rôle dupliqué"),
    ("role.remove", "Role deleted", "Rôle supprimé"),
    ("perspective.add", "Perspective added", "Perspective ajoutée"),
    ("perspective.set", "Perspective changed", "Perspective modifiée"),
    ("perspective.remove", "Perspective deleted", "Perspective supprimée"),
    ("culture.add", "Culture added", "Culture ajoutée"),
    ("culture.remove", "Culture deleted", "Culture supprimée"),
    ("culture.rename", "Culture renamed", "Culture renommée"),
    ("translation.set", "Translation saved", "Traduction enregistrée"),
    ("translations.import", "Translations imported", "Traductions importées"),
    ("visual.import_custom", "Visual imported", "Visuel importé"),
    ("visual.remove_custom", "Custom visual removed", "Visuel personnalisé retiré"),
    ("visual.scaffold", "Visual project created", "Projet de visuel créé"),
    ("visual.build", "Visual compiled", "Visuel compilé"),
    ("visual.pack", "Visual packaged", "Visuel empaqueté"),
    ("report.update_visuals", "BIcraft's visuals updated", "Visuels BIcraft mis à jour"),
    ("visual.export_bicraft_visual", "Visual exported", "Visuel exporté"),
    ("report.repair", "Report repaired", "Rapport réparé"),
    ("report.rebind", "Field reconnected", "Champ relié"),
    ("report.remove_reference", "Reference removed", "Référence retirée"),
    ("visual.fix_query_refs", "Report repaired", "Rapport réparé"),
    ("report_measure.add", "Report measure added", "Mesure du rapport ajoutée"),
    ("report_measure.set", "Report measure changed", "Mesure du rapport modifiée"),
    ("report_measure.remove", "Report measure deleted", "Mesure du rapport supprimée"),
    ("report.apply", "Specification applied", "Spécification appliquée"),
    ("report.print", "Sent to print", "Envoyé à l'impression"),
    ("report.settings", "Report settings saved", "Paramètres du rapport enregistrés"),
    ("report.live_refresh", "Live refresh changed", "Actualisation en direct modifiée"),
    ("report.query_reduction", "Report settings saved", "Paramètres du rapport enregistrés"),
    ("report.refresh_visuals", "Visuals refreshed", "Visuels actualisés"),
    ("page.add", "Page added", "Page ajoutée"),
    ("page.remove", "Page deleted", "Page supprimée"),
    ("page.rename", "Page renamed", "Page renommée"),
    ("page.move", "Page moved", "Page déplacée"),
    ("page.set_active", "Page changed", "Page modifiée"),
    ("page.set_landing", "Page changed", "Page modifiée"),
    ("page.set_display_option", "Page changed", "Page modifiée"),
    ("report.turn_for_desktop", "Turning for Power BI Desktop changed", "Retournement pour Power BI Desktop modifié"),
    ("page.set_direction", "Reading direction changed", "Sens de lecture modifié"),
    ("page.format", "Page changed", "Page modifiée"),
    ("page.format_filter_pane", "Page changed", "Page modifiée"),
    ("page.arrange", "Visuals arranged", "Visuels organisés"),
    ("page.set_type", "Page changed", "Page modifiée"),
    ("page.interactions", "Interactions changed", "Interactions modifiées"),
    ("visual.add", "Visual added", "Visuel ajouté"),
    ("textbox.add", "Visual added", "Visuel ajouté"),
    ("image.add", "Visual added", "Visuel ajouté"),
    ("button.add", "Visual added", "Visuel ajouté"),
    ("shape.add", "Visual added", "Visuel ajouté"),
    ("icon.add", "Visual added", "Visuel ajouté"),
    ("report.add_apply_all_slicers", "Visual added", "Visuel ajouté"),
    ("visual.add_analysis", "Visual added", "Visuel ajouté"),
    ("textbox.set", "Visual changed", "Visuel modifié"),
    ("image.set", "Visual changed", "Visuel modifié"),
    ("icon.set", "Visual changed", "Visuel modifié"),
    ("shape_map.set_map", "Visual changed", "Visuel modifié"),
    ("visual.set_spec", "Visual changed", "Visuel modifié"),
    ("visual.set_bicraft_visual", "Visual changed", "Visuel modifié"),
    ("visual.bind", "Visual changed", "Visuel modifié"),
    ("visual.unbind", "Visual changed", "Visuel modifié"),
    ("visual.move_field", "Visual changed", "Visuel modifié"),
    ("visual.set_aggregation", "Visual changed", "Visuel modifié"),
    ("visual.heat_grid", "Heat grid ready", "Grille de chaleur prête"),
    ("visual.set_type", "Visual changed", "Visuel modifié"),
    ("visual.rename_field", "Visual changed", "Visuel modifié"),
    ("visual.show_value_as", "Visual changed", "Visuel modifié"),
    ("visual.show_items_no_data", "Visual changed", "Visuel modifié"),
    ("visual.set_data_format", "Visual changed", "Visuel modifié"),
    ("visual.add_sparkline", "Visual changed", "Visuel modifié"),
    ("visual.edit_sparkline", "Visual changed", "Visuel modifié"),
    ("visual.calculation.add", "Visual changed", "Visuel modifié"),
    ("visual.calculation.set", "Visual changed", "Visuel modifié"),
    ("visual.calculation.remove", "Visual changed", "Visuel modifié"),
    ("visual.bind_hierarchy", "Visual changed", "Visuel modifié"),
    ("visual.set_action", "Visual changed", "Visuel modifié"),
    ("visual.set_events", "Visual changed", "Visuel modifié"),
    ("visual.add_event", "Event added", "Événement ajouté"),
    ("visual.edit_event", "Event changed", "Événement modifié"),
    ("visual.remove_event", "Event removed", "Événement supprimé"),
    ("visual.set_title", "Visual changed", "Visuel modifié"),
    ("visual.set_sort", "Visual changed", "Visuel modifié"),
    ("visual.format", "Visual changed", "Visuel modifié"),
    ("visual.axis", "Visual changed", "Visuel modifié"),
    ("visual.analytics", "Visual changed", "Visuel modifié"),
    ("visual.small_multiples", "Visual changed", "Visuel modifié"),
    ("visual.tooltip_page", "Visual changed", "Visuel modifié"),
    ("visual.series", "Visual changed", "Visuel modifié"),
    ("visual.conditional", "Visual changed", "Visuel modifié"),
    ("visual.group_dates", "Visual changed", "Visuel modifié"),
    ("visual.group_points", "Visual changed", "Visuel modifié"),
    ("visual.include", "Visual changed", "Visuel modifié"),
    ("visual.exclude", "Visual changed", "Visuel modifié"),
    ("visual.drill_filter", "Visual changed", "Visuel modifié"),
    ("visual.mobile", "Phone layout changed", "Disposition mobile modifiée"),
    ("visual.mobile_format", "Phone layout changed", "Disposition mobile modifiée"),
    ("visual.mobile_auto", "Phone layout changed", "Disposition mobile modifiée"),
    ("visual.mobile_remove_all", "Phone layout changed", "Disposition mobile modifiée"),
    ("visual.set_position", "Visual moved", "Visuel déplacé"),
    ("visual.place", "Visual moved", "Visuel déplacé"),
    ("visual.move", "Visual moved", "Visuel déplacé"),
    ("visual.align", "Visual moved", "Visuel déplacé"),
    ("visual.order", "Layer order changed", "Ordre des calques modifié"),
    ("visual.set_hidden", "Visibility changed", "Visibilité modifiée"),
    ("visual.tab_order", "Tab order changed", "Ordre de tabulation modifié"),
    ("visual.group", "Visuals grouped", "Visuels groupés"),
    ("visual.ungroup", "Visuals ungrouped", "Visuels dissociés"),
    ("visual.rename_group", "Group renamed", "Groupe renommé"),
    ("visual.remove", "Visual deleted", "Visuel supprimé"),
    ("visual.cut", "Visual cut", "Visuel coupé"),
    ("visual.paste", "Visual pasted", "Visuel collé"),
    ("visual.replace_fields", "Fields replaced", "Champs remplacés"),
    ("visual.duplicate", "Visual duplicated", "Visuel dupliqué"),
    ("visual.copy_format", "Formatting copied", "Mise en forme copiée"),
    ("visual.filter", "Filter applied", "Filtre appliqué"),
    ("page.filter", "Filter applied", "Filtre appliqué"),
    ("report.filter", "Filter applied", "Filtre appliqué"),
    ("visual.clear_filters", "Filters cleared", "Filtres effacés"),
    ("page.clear_filters", "Filters cleared", "Filtres effacés"),
    ("report.clear_filters", "Filters cleared", "Filtres effacés"),
    ("filter.order", "Filters reordered", "Filtres réordonnés"),
    ("filter.move", "Filter moved", "Filtre déplacé"),
    ("slicer.set_sync", "Slicer sync changed", "Synchronisation des segments modifiée"),
    ("bookmark.capture", "Bookmark added", "Signet ajouté"),
    ("bookmark.update", "Bookmark updated", "Signet mis à jour"),
    ("bookmark.set", "Bookmark updated", "Signet mis à jour"),
    ("bookmark.rename_group", "Bookmark updated", "Signet mis à jour"),
    ("bookmark.remove", "Bookmark deleted", "Signet supprimé"),
    ("bookmark.group", "Bookmarks grouped", "Signets groupés"),
    ("bookmark.ungroup", "Bookmarks ungrouped", "Signets dissociés"),
    ("bookmark.apply", "Bookmark shown", "Signet affiché"),
    ("identity.apply", "Visual identity applied", "Identité visuelle appliquée"),
    ("visual.icons", "Icons of the values set", "Icônes des valeurs posées"),
    ("zones.same", "Zones copied", "Zones copiées"),
    ("zones.align", "Charts lined up", "Graphiques alignés"),
    ("identity.save", "Identity saved in the report", "Identité enregistrée dans le rapport"),
    ("identity.import", "Identity kept in the report", "Identité gardée dans le rapport"),
    ("identity.delete", "Identity deleted", "Identité supprimée"),
    ("identity.export", "Identity saved to a file", "Identité enregistrée dans un fichier"),
    ("theme.set", "Theme changed", "Thème modifié"),
    ("theme.import", "Theme changed", "Thème modifié"),
    ("theme.remove", "Theme changed", "Thème modifié"),
    ("theme.set_colors", "Theme changed", "Thème modifié"),
    ("theme.set_text_classes", "Theme changed", "Thème modifié"),
    ("theme.set_visual_style", "Theme changed", "Thème modifié"),
    ("theme.customize", "Theme changed", "Thème modifié"),
    ("theme.from_visual", "Theme changed", "Thème modifié"),
    ("theme.export", "Theme saved to a file", "Thème enregistré dans un fichier"),
    ("dax.apply_define", "Model updated", "Modèle mis à jour"),
    ("dax.clear_cache", "Cache cleared", "Cache vidé"),
    ("perf.export", "Recording exported", "Enregistrement exporté"),
    ("edit.undo", "Undone", "Annulé"),
    ("edit.redo", "Redone", "Rétabli"),
    ("recovery.apply", "Changes recovered", "Modifications récupérées"),
    ("recovery.discard", "Recovered changes discarded", "Modifications récupérées abandonnées"),
];

/// How long the words of a command stay in the status bar.
pub const SHOWN_SECS: f64 = 6.0;

/// The command the status bar is telling about: the snapshot's `last_command` when it says
/// something, until its time is up. A silent one leaves the words shown as they are, and the one
/// already there when the document's first snapshot arrives is not news.
#[derive(Debug, Default)]
pub struct Said {
    /// The document whose commands are told.
    doc: Option<Origin>,
    /// The newest command seen (`at_ms`).
    at_ms: u64,
    id: String,
    ok: bool,
    /// It kept a formula that has a mistake.
    mistake: bool,
    /// When the command told about ran (`at_ms`) and why it failed.
    ran: (u64, String),
    until: f64,
    /// How many times something was told: a command that follows at once with the same words is
    /// not told again (one gesture may run several).
    told: u64,
    /// The last command told about ran at this time (seconds).
    told_at: f64,
}

/// Commands of the same words closer than this, in seconds, are one gesture's.
const ONE_GESTURE: f64 = 0.5;

/// A command this much older than the last one told is not late: the computer's clock went back.
const CLOCK_SET_BACK_MS: u64 = 60_000;

/// When command `last` (a snapshot's `last_command`) ran, in milliseconds since 1970 (0:
/// unknown), and why it failed (empty: it did not).
pub fn when_and_why(last: Option<&Value>) -> (u64, String) {
    let at = last.and_then(|c| c.get("at_ms")?.as_u64()).unwrap_or(0);
    let why = last.and_then(|c| c.get("error")?.as_str()).unwrap_or("");
    (at, crate::app::clip(why, 600))
}

impl Said {
    /// At time `now` (seconds), for the `last_command` of a snapshot of `doc`: the words to show,
    /// whether it succeeded, and the seconds they have left. See also [`Said::mistake`].
    pub fn words(
        &mut self,
        doc: &Origin,
        last: Option<&Value>,
        now: f64,
        l: Lang,
    ) -> Option<(String, bool, f64)> {
        if self.doc.as_ref() != Some(doc) {
            self.doc = Some(doc.clone());
            self.at_ms = last.and_then(|c| c.get("at_ms")?.as_u64()).unwrap_or_default();
            self.until = 0.0;
            return None;
        }
        if let Some(last) = last
            && let Some(id) = last.get("id").and_then(Value::as_str)
        {
            let at_ms = last.get("at_ms").and_then(Value::as_u64).unwrap_or(0);
            let ok = last.get("ok").and_then(Value::as_bool).unwrap_or(true);
            // a preview or a check did nothing: there is nothing to say
            let mistake = last.get("mistake").and_then(Value::as_bool).unwrap_or(false);
            let dry = last.get("dry").and_then(Value::as_bool).unwrap_or(false);
            // (a clock set back: the times start again from there)
            if at_ms > self.at_ms || self.at_ms - at_ms > CLOCK_SET_BACK_MS {
                self.at_ms = at_ms;
                if let Some(words) = text(id, ok, mistake, l).filter(|_| !dry) {
                    let same = ok && self.ok && text(&self.id, self.ok, self.mistake, l) == Some(words);
                    if !same || now - self.told_at > ONE_GESTURE {
                        self.told = self.told.wrapping_add(1);
                    }
                    self.told_at = now;
                    self.id = id.to_string();
                    self.ok = ok;
                    self.mistake = mistake;
                    self.ran = when_and_why(Some(last));
                    self.until = now + SHOWN_SECS;
                }
            }
        }
        let left = self.until - now;
        (left > 0.0)
            .then(|| text(&self.id, self.ok, self.mistake, l).map(|words| (words, self.ok, left)))
            .flatten()
    }

    /// Whether the command [`Said::words`] tells about was done but kept a formula with a mistake: neither a success
    /// nor a failure.
    pub fn mistake(&self) -> bool {
        self.ok && self.mistake
    }

    /// Changes each time there is something new to tell, the same words said again included.
    pub fn told(&self) -> u64 {
        self.told
    }

    /// [`when_and_why`] of the command [`Said::words`] tells about.
    pub fn when_and_why(&self) -> (u64, String) {
        self.ran.clone()
    }
}

/// What the status bar says of command `id`: the change, or "Failed: …" for a command that would
/// have changed something; a formula kept with a mistake is said with the change.
fn text(id: &str, ok: bool, mistake: bool, l: Lang) -> Option<String> {
    if ok {
        let done = done(id, l)?;
        return Some(if mistake {
            crate::tr!(
                l,
                "{done}, with a mistake in the formula",
                "{done}, avec une erreur dans la formule",
                done
            )
        } else {
            done.to_string()
        });
    }
    let c = registry::find(id).filter(|c| c.effect != Effect::ReadOnly && !SILENT.contains(&c.id))?;
    Some(crate::tr!(
        l,
        "Failed: {name}",
        "Échec : {name}",
        name = c.text(l)
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::registry::COMMANDS;

    /// Every command that changes something says what it did in words, or is silent on purpose.
    #[test]
    fn every_changing_command_has_words_or_is_silent() {
        let missing: Vec<&str> = COMMANDS
            .iter()
            .filter(|c| c.effect != Effect::ReadOnly)
            .map(|c| c.id)
            .filter(|id| done(id, Lang::En).is_none() && !SILENT.contains(id))
            .collect();
        assert_eq!(missing, Vec::<&str>::new());
    }

    /// The words show for their seconds; a silent or reading command leaves them; a failed
    /// change says which; an old `last_command` (another document's) is not shown again.
    #[test]
    fn words_show_for_a_while() {
        let mut said = Said::default();
        let ran = |id: &str, ok: bool, at: u64| json!({"id": id, "ok": ok, "at_ms": at});
        let doc = |name: &str| Origin::Local {
            path: name.into(),
            lang: "en-US".into(),
        };
        let (a, b) = (doc("a.pbip"), doc("b.pbip"));
        // the command already there when a document arrives is not news
        assert!(
            said.words(&a, Some(&ran("report.new", true, 1)), 1.0, Lang::En)
                .is_none()
        );
        assert!(
            said.words(&b, Some(&ran("page.add", true, 2)), 1.0, Lang::En)
                .is_none()
        );
        let mut words = |last: Value, now: f64| said.words(&b, Some(&last), now, Lang::En).map(|w| w.0);
        assert_eq!(
            words(ran("page.add", true, 3), 10.0).as_deref(),
            Some("Page added")
        );
        assert_eq!(
            words(ran("model.validate", true, 4), 12.0).as_deref(),
            Some("Page added")
        );
        assert_eq!(words(ran("view.interact", false, 5), 17.0), None);
        assert_eq!(
            words(ran("measure.add", false, 6), 20.0).as_deref(),
            Some("Failed: New measure")
        );
        assert_eq!(words(ran("page.add", true, 4), 30.0), None);
    }

    /// The computer's clock is set back an hour: the next command is still told.
    #[test]
    fn a_clock_set_back_does_not_silence_the_commands() {
        let mut said = Said::default();
        let doc = Origin::Local {
            path: "a.pbip".into(),
            lang: "en-US".into(),
        };
        let at = |ms: u64| json!({"id": "page.add", "ok": true, "at_ms": ms});
        said.words(&doc, Some(&at(9_000_000)), 1.0, Lang::En);
        assert!(said.words(&doc, Some(&at(5_400_000)), 2.0, Lang::En).is_some());
        assert_eq!(
            said.words(&doc, Some(&at(5_400_000)), 60.0, Lang::En),
            None,
            "told once"
        );
        assert!(said.words(&doc, Some(&at(5_401_000)), 61.0, Lang::En).is_some());
    }

    /// A preview or a check changed nothing: nothing is said to be done.
    #[test]
    fn a_dry_run_is_not_told_as_done() {
        let mut said = Said::default();
        let doc = Origin::Local {
            path: "a.pbip".into(),
            lang: "en-US".into(),
        };
        let at = |ms: u64, dry: bool| json!({"id": "page.arrange", "ok": true, "at_ms": ms, "dry": dry});
        said.words(&doc, Some(&at(1, false)), 1.0, Lang::En);
        assert_eq!(said.words(&doc, Some(&at(2, true)), 2.0, Lang::En), None);
        assert!(said.words(&doc, Some(&at(3, false)), 3.0, Lang::En).is_some());
    }
}
