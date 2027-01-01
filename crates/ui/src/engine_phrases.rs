//! The engine's messages that the window says in its language ([`crate::engine_words`]), each with
//! its French; the other languages are in `crates/ui/lang/`. First the ones people meet when they open,
//! save and refresh a file, name a field, write a formula and sign in.
//!
//! Role: list error text

/// English, as the engine writes it with its parameters by name, and French.
pub(crate) const SAID: &[(&str, &str)] = &[
    // Another program's changes that cannot come in beside the unsaved ones.
    (
        "both changed the same thing: {name}",
        "les deux ont modifié la même chose : {name}",
    ),
    ("both changed the {name}", "les deux ont modifié : {name}"),
    (
        "together they would not hold: {name}",
        "ensemble, elles ne tiendraient pas : {name}",
    ),
    // Undo beside another editor, and what changed since it was read.
    (
        "cannot undo `{name}`: {why}",
        "impossible d'annuler “{name}” : {why}",
    ),
    (
        "cannot redo `{name}`: {why}",
        "impossible de rétablir “{name}” : {why}",
    ),
    (
        "another editor changed the same thing since: {name}",
        "une autre personne a modifié la même chose depuis : {name}",
    ),
    (
        "it would break what another editor did since: {name}",
        "cela casserait ce qu'une autre personne a fait depuis : {name}",
    ),
    (
        "nothing was changed, read it again: {why}",
        "rien n'a été modifié, rouvrez-le : {why}",
    ),
    // What a check of the contrast did not judge.
    (
        "page '{page}', {kind} {visual}: not judged ({detail})",
        "page “{page}”, {kind} {visual} : non jugé ({detail})",
    ),
    ("no field bound", "aucun champ associé"),
    (
        "a visual BIcraft does not draw",
        "un visuel que BIcraft ne dessine pas",
    ),
    (
        "page '{page}', {kind} {visual}: without data, only what it draws empty is judged",
        "page “{page}”, {kind} {visual} : sans données, seul ce qu'il dessine à vide est jugé",
    ),
    (
        "page '{page}', {kind} {visual}: {n} axis texts not judged, in the grey BIcraft draws them whatever their colour is set to",
        "page “{page}”, {kind} {visual} : {n} textes d'axe non jugés, dans le gris où BIcraft les dessine quelle que soit la couleur choisie",
    ),
    (
        "page '{page}': {n} texts, the first {max} judged",
        "page “{page}” : {n} textes, les {max} premiers jugés",
    ),
    (
        "the theme's background `{color}` is not a hexadecimal colour: the theme is not judged",
        "le fond du thème, “{color}”, n'est pas une couleur hexadécimale : le thème n'est pas jugé",
    ),
    (
        "the theme's {part} `{color}` is not a hexadecimal colour: not judged",
        "la valeur {part} du thème, “{color}”, n'est pas une couleur hexadécimale : non jugée",
    ),
    // Why a measure is slow.
    (
        "FILTER reads the whole table {table} row by row and filters by all its columns: a condition given to {name} reads only the columns it names",
        "FILTER lit toute la table {table} ligne par ligne et filtre par toutes ses colonnes : une condition donnée à {name} ne lit que les colonnes qu'elle nomme",
    ),
    (
        "FILTER reads the whole table {table} row by row and filters by all its columns: a condition given to {name} reads only the columns it names; here the figure can change, as the whole table also keeps the filters of the tables it is related to: try it and compare",
        "FILTER lit toute la table {table} ligne par ligne et filtre par toutes ses colonnes : une condition donnée à {name} ne lit que les colonnes qu'elle nomme ; ici le résultat peut changer, car la table entière garde aussi les filtres des tables auxquelles elle est liée : essayez et comparez",
    ),
    (
        "FILTER makes a copy of the rows of {table} that {name} then goes through: a condition given to CALCULATE reads only the columns it names",
        "FILTER copie les lignes de {table}, que {name} parcourt ensuite : une condition donnée à CALCULATE ne lit que les colonnes qu'elle nomme",
    ),
    (
        "{name} goes through {table} row by row for one column: {other} reads the column alone",
        "{name} parcourt {table} ligne par ligne pour une seule colonne : {other} ne lit que la colonne",
    ),
    (
        "{name} is computed again for each row of {table}, with all its columns as filters: go through the values it depends on instead, as VALUES of a column or SUMMARIZE of a few",
        "{name} est recalculé à chaque ligne de {table}, avec toutes ses colonnes comme filtres : parcourez plutôt les valeurs dont il dépend, par VALUES d'une colonne ou SUMMARIZE de quelques-unes",
    ),
    ("nothing to undo", "rien à annuler"),
    ("nothing to redo", "rien à rétablir"),
    (
        "nothing of yours to undo: the steps left are another editor's",
        "rien de vous à annuler : les étapes qui restent sont d'une autre personne",
    ),
    (
        "nothing of yours to redo: the steps left are another editor's",
        "rien de vous à rétablir : les étapes qui restent sont d'une autre personne",
    ),
    (
        "{why} changed since it was read (expected_expression): nothing was changed, read it again",
        "{why} a changé depuis sa lecture : rien n'a été modifié, relisez-la",
    ),
    ("the measure's formula", "la formule de la mesure"),
    ("the column's formula", "la formule de la colonne"),
    ("the table's source", "la source de la table"),
    ("query `{name}`", "la requête “{name}”"),
    ("{why} Did you mean `{name}`?", "{why} Vouliez-vous dire {name} ?"),
    // Names, relationships, date tables and properties.
    (
        "table `{table}` has a measure named `{name}`; a column cannot share its name with a measure of its table",
        "la table “{table}” a une mesure nommée “{name}” ; une colonne ne peut pas porter le nom d'une mesure de sa table",
    ),
    (
        "no relationship from {from} to {to}",
        "aucune relation de {from} vers {to}",
    ),
    (
        "a relationship named `{name}` already exists",
        "une relation nommée “{name}” existe déjà",
    ),
    (
        "autodetect found no relationship to add",
        "la détection automatique n'a trouvé aucune relation à ajouter",
    ),
    (
        "measure.set needs at least one property to change",
        "changez d'abord une propriété de la mesure",
    ),
    (
        "column.set needs at least one property to change",
        "changez d'abord une propriété de la colonne",
    ),
    (
        "the values of {column} are not loaded, so they cannot be checked: refresh the table first (model.refresh)",
        "les valeurs de {column} ne sont pas chargées, elles ne peuvent donc pas être vérifiées : actualisez d'abord la table",
    ),
    // Pages, visuals and filters.
    (
        "{field} is already bound to role {role}",
        "{field} est déjà associé au rôle {role}",
    ),
    (
        "{field} is a measure: only columns are summarized",
        "{field} est une mesure : seules les colonnes sont agrégées",
    ),
    (
        "distributing needs at least three visuals",
        "il faut au moins trois visuels pour les répartir",
    ),
    (
        "grouping needs at least two visuals",
        "il faut au moins deux visuels pour les grouper",
    ),
    (
        "the filter on {field} is hidden from readers",
        "le filtre sur {field} est masqué aux lecteurs",
    ),
    (
        "the filter on {field} is locked: readers cannot change it",
        "le filtre sur {field} est verrouillé : les lecteurs ne peuvent pas le modifier",
    ),
    // A PBIX whose files moved, and a server that takes no change from an address.
    (
        "nothing was changed: the tables of this PBIX are loaded again from their new place, and {why}",
        "rien n'a été modifié : les tables de ce PBIX sont rechargées depuis leur nouvel emplacement, et {why}",
    ),
    // A calculated table's new expression gives fewer columns.
    (
        "the report still uses columns the table no longer has, in {n} place(s): report.validate names them",
        "le rapport utilise encore, à {n} endroit(s), des colonnes que la table n'a plus : report.validate les nomme",
    ),
    // Around another message.
    (
        "{why}; did you mean `{name}`?",
        "{why} ; vouliez-vous dire “{name}” ?",
    ),
    ("{why} (tables: {names})", "{why} (tables : {names})"),
    ("{why} (columns: {names})", "{why} (colonnes : {names})"),
    ("{why} (measures: {names})", "{why} (mesures : {names})"),
    (
        "{why} (columns and measures: {names})",
        "{why} (colonnes et mesures : {names})",
    ),
    ("{why} (pages: {names})", "{why} (pages : {names})"),
    ("{why} (roles: {names})", "{why} (rôles : {names})"),
    ("{why} (bookmarks: {names})", "{why} (signets : {names})"),
    ("{why} (queries: {names})", "{why} (requêtes : {names})"),
    ("{why} (partitions: {names})", "{why} (partitions : {names})"),
    ("{why} (hierarchies: {names})", "{why} (hiérarchies : {names})"),
    (
        "{why} (there are no tables)",
        "{why} (le modèle n'a aucune table)",
    ),
    (
        "{why} (there are no measures)",
        "{why} (le modèle n'a aucune mesure)",
    ),
    ("{why} (there are no roles)", "{why} (le modèle n'a aucun rôle)"),
    (
        "{why} (there are no bookmarks)",
        "{why} (le rapport n'a aucun signet)",
    ),
    (
        "{why} (there are no hierarchies)",
        "{why} (la table n'a aucune hiérarchie)",
    ),
    (
        "{why} (there are no perspectives)",
        "{why} (le modèle n'a aucune perspective)",
    ),
    (
        "{why} (there are no shared expressions)",
        "{why} (le modèle n'a aucune expression partagée)",
    ),
    ("{why} (fails when evaluated)", "{why} (échoue à l'évaluation)"),
    (
        "{why} (pass \"force\": true to bind it anyway)",
        "{why} (avec \"force\": true, il est lié quand même)",
    ),
    (
        "{why} (pass \"force\": true to bind anyway)",
        "{why} (avec \"force\": true, le champ est lié quand même)",
    ),
    ("table '{table}': {detail}", "table “{table}” : {detail}"),
    ("table `{table}`: {detail}", "la table “{table}” : {detail}"),
    (
        "{why}; table '{table}': {detail}",
        "{why} ; table “{table}” : {detail}",
    ),
    (
        "internal error in `{command}`: a fault of BIcraft, not of your file; the open document is as it was before, so save it, then report this with what `about.diagnostics` gives (in the app: File › About, Copy diagnostics)",
        "erreur interne dans “{command}” : c'est un défaut de BIcraft, pas de votre fichier ; le document ouvert est resté comme avant : enregistrez-le, puis signalez l'erreur avec ce que donne Fichier › À propos, Copier les diagnostics",
    ),
    (
        "internal error in `{command}` ({detail}): a fault of BIcraft, not of your file; the open document is as it was before, so save it, then report this with what `about.diagnostics` gives (in the app: File › About, Copy diagnostics)",
        "erreur interne dans “{command}” ({detail}) : c'est un défaut de BIcraft, pas de votre fichier ; le document ouvert est resté comme avant : enregistrez-le, puis signalez l'erreur avec ce que donne Fichier › À propos, Copier les diagnostics",
    ),
    // The system's errors, as `bicraft_env::files` words them.
    ("no such file or folder", "ce fichier ou ce dossier n'existe pas"),
    // The reports of a server (crates/mcp/src/http/reports.rs).
    (
        "no such report in this workspace",
        "aucun rapport de ce nom dans cet espace de travail",
    ),
    (
        "the file of this report cannot be read",
        "le fichier de ce rapport ne peut pas être lu",
    ),
    (
        "the reports of this workspace cannot be read",
        "les rapports de cet espace de travail ne peuvent pas être lus",
    ),
    ("it already exists", "il existe déjà"),
    ("it is a folder, not a file", "c'est un dossier, pas un fichier"),
    (
        "a part of the path is a file, not a folder",
        "une partie du chemin est un fichier, pas un dossier",
    ),
    (
        "the name is too long or has a character the disk refuses",
        "le nom est trop long ou contient un caractère que le disque refuse",
    ),
    (
        "nothing answers at this address: check the server's name and port, and that it is running",
        "rien ne répond à cette adresse : vérifiez le nom et le port du serveur, et qu'il est démarré",
    ),
    (
        "the connection was closed by the other side: try again",
        "la connexion a été fermée par l'autre côté : réessayez",
    ),
    (
        "the network does not lead to this address: check the connection, the VPN and the server's name",
        "le réseau ne mène pas à cette adresse : vérifiez la connexion, le VPN et le nom du serveur",
    ),
    (
        "no answer in time: check the address and the network, then try again",
        "pas de réponse à temps : vérifiez l'adresse et le réseau, puis réessayez",
    ),
    (
        "another BIcraft process is writing it; try again once it is done",
        "un autre BIcraft est en train de l'écrire ; réessayez quand il aura fini",
    ),
    // Opening.
    (
        "cannot open {path}: {detail}",
        "impossible d'ouvrir {path} : {detail}",
    ),
    ("cannot read {path}: {why}", "impossible de lire {path} : {why}"),
    (
        "cannot create {path}: {why}",
        "impossible de créer {path} : {why}",
    ),
    (
        "not a valid package: it has no list of its parts, so it is no ZIP package or was cut short",
        "ce n'est pas un paquet valide : la liste de ses parties manque, ce n'est donc pas un paquet ZIP, ou il est incomplet",
    ),
    ("{why}; the file is empty", "{why} ; le fichier est vide"),
    (
        "{why}; the file starts as a package and is damaged or cut short: copy or download it again",
        "{why} ; le fichier commence comme un paquet et il est abîmé ou incomplet : copiez-le ou téléchargez-le de nouveau",
    ),
    (
        "{why}; whatever its name says, the file is no .pbix, .pbit or .xlsx",
        "{why} ; quoi qu'en dise son nom, le fichier n'est pas un .pbix, un .pbit ni un .xlsx",
    ),
    (
        "expected a .pbix, .pbit, .pbip, model.bim, project folder, or an Excel workbook (.xlsx, .xlsm) with a Power Pivot data model (or .vpax, .pbids, .pq, .m, .pqt, model.json)",
        "ce type de fichier ne s'ouvre pas : il faut un .pbix, .pbit, .pbip, model.bim, un dossier de projet ou un classeur Excel (.xlsx, .xlsm) avec un modèle de données Power Pivot (ou .vpax, .pbids, .pq, .m, .pqt, model.json)",
    ),
    (
        "the file's data model cannot be read, it is damaged or of a form BIcraft does not know: take another copy, or open it in Power BI Desktop and save it again ({technical})",
        "le modèle de données du fichier est illisible, abîmé ou d'une forme que BIcraft ne connaît pas : prenez une autre copie, ou ouvrez-le dans Power BI Desktop et enregistrez-le de nouveau ({technical})",
    ),
    (
        "no `*.SemanticModel` folder found next to {path}",
        "aucun dossier “*.SemanticModel” à côté de {path}",
    ),
    (
        "no `*.Report` folder with a report found in {path}",
        "aucun dossier “*.Report” contenant un rapport dans {path}",
    ),
    (
        "the open file has no readable model: {detail}",
        "le fichier ouvert n'a pas de modèle lisible : {detail}",
    ),
    (
        "the open file's model cannot be read: {detail}",
        "le modèle du fichier ouvert est illisible : {detail}",
    ),
    (
        "the open file has no readable report: {detail}",
        "le fichier ouvert n'a pas de rapport lisible : {detail}",
    ),
    (
        "no model is open (run file.open or model.new first)",
        "aucun modèle n'est ouvert : ouvrez un fichier ou créez un modèle",
    ),
    // Saving.
    (
        "the project could not be written (nothing was kept): {why}",
        "le projet n'a pas pu être écrit (rien n'a été gardé) : {why}",
    ),
    (
        "the project was not created: {why}",
        "le projet n'a pas été créé : {why}",
    ),
    (
        "{path} already exists; refusing to overwrite an existing project",
        "{path} existe déjà : un projet existant n'est jamais écrasé",
    ),
    (
        "{path} already exists; open that project and use file.save, or pick another name",
        "{path} existe déjà : ouvrez ce projet et enregistrez-le, ou choisissez un autre nom",
    ),
    (
        "{path} already exists; pass \"overwrite\": true to replace it",
        "{path} existe déjà ; avec \"overwrite\": true, il est remplacé",
    ),
    ("{path} is a folder", "{path} est un dossier"),
    (
        "`out` is a folder ({path}): give a .pdf file",
        "{path} est un dossier : donnez un fichier .pdf",
    ),
    (
        "cannot tell the format of `.{extension}`: use a .pbip or .bim path, or pass `format`",
        "le format “.{extension}” est inconnu : donnez un nom en .pbip ou .bim",
    ),
    (
        "`{name}` cannot be a project name: it becomes file names, so it must be a valid file name on Windows and Linux",
        "“{name}” ne peut pas nommer un projet : ce nom devient celui de fichiers, il doit donc être un nom de fichier valide sous Windows et Linux",
    ),
    ("{why}; nothing was saved", "{why} ; rien n'a été enregistré"),
    (
        "{path} is not there any more: the project was moved, renamed or deleted since it was opened. Nothing was saved, and your edits are still in this session: save them with file.save_as",
        "{path} n'est plus là : le projet a été déplacé, renommé ou supprimé depuis son ouverture. Rien n'a été enregistré et vos modifications sont toujours dans cette session : utilisez Enregistrer sous",
    ),
    (
        "the project has no .pbi/cache.abf: Power BI Desktop opens it without data until it is refreshed",
        "le projet n'a pas de .pbi/cache.abf : Power BI Desktop l'ouvre sans données jusqu'à son actualisation",
    ),
    (
        "a PBIT holds the model without its data: Power BI Desktop loads the data when the template is opened",
        "un PBIT contient le modèle sans ses données : Power BI Desktop les charge à l'ouverture",
    ),
    // Refreshing.
    (
        "nothing was refreshed (every import table must load): {detail}",
        "rien n'a été actualisé (toutes les tables importées doivent se charger) : {detail}",
    ),
    (
        "nothing was refreshed, the file is unchanged: {detail}",
        "rien n'a été actualisé, le fichier est inchangé : {detail}",
    ),
    (
        "a PBIT holds no data: model.refresh refreshes a PBIX or a PBIP project (save the template as a .pbix in Power BI Desktop, or convert it with file.convert)",
        "un PBIT ne contient pas de données : l'actualisation concerne un PBIX ou un projet PBIP (enregistrez le modèle en .pbix dans Power BI Desktop, ou convertissez-le)",
    ),
    (
        "the project has no semantic model folder",
        "le projet n'a pas de dossier de modèle sémantique",
    ),
    (
        "nothing to refresh: no import or calculated table",
        "rien à actualiser : aucune table importée ni table calculée",
    ),
    (
        "the model has unsaved edits: save them first (file.save), or pass force: true to refresh the file's saved model and keep the edits unsaved",
        "le modèle a des modifications non enregistrées : enregistrez-les d'abord ; avec force: true, le modèle enregistré est actualisé et vos modifications restent à enregistrer",
    ),
    (
        "not tried after another table's failure",
        "non essayée après l'échec d'une autre table",
    ),
    // Names and objects of the model and the report.
    ("no table named `{name}`", "aucune table ne s'appelle “{name}”"),
    (
        "table `{table}` has no column `{name}`",
        "la table “{table}” n'a pas de colonne “{name}”",
    ),
    (
        "table `{table}` has no column or measure `{name}`",
        "la table “{table}” n'a ni colonne ni mesure “{name}”",
    ),
    ("no measure named `{name}`", "aucune mesure ne s'appelle “{name}”"),
    (
        "the report has no bookmark named `{name}`",
        "le rapport n'a pas de signet “{name}”",
    ),
    (
        "table `{table}` has no hierarchy named `{name}`",
        "la table “{table}” n'a pas de hiérarchie “{name}”",
    ),
    (
        "table `{table}` has no partition named `{name}`",
        "la table “{table}” n'a pas de partition “{name}”",
    ),
    (
        "the model has no user-defined function `{name}`",
        "le modèle n'a pas de fonction définie par l'utilisateur “{name}”",
    ),
    (
        "no relationship named `{name}` (relationship.list gives the names; `from` and `to` also say which one)",
        "aucune relation ne s'appelle “{name}”",
    ),
    ("no role named `{name}`", "aucun rôle ne s'appelle “{name}”"),
    (
        "the model has no query `{name}`",
        "le modèle n'a pas de requête “{name}”",
    ),
    ("no page named `{name}`", "aucune page ne s'appelle “{name}”"),
    (
        "no visual `{name}` on page `{page}`",
        "aucun visuel “{name}” sur la page “{page}”",
    ),
    (
        "no perspective named `{name}`",
        "aucune perspective ne s'appelle “{name}”",
    ),
    (
        "no shared expression named `{name}`",
        "aucune expression partagée ne s'appelle “{name}”",
    ),
    (
        "a report is already open; edit it with page.* and visual.* commands",
        "un rapport est déjà ouvert : modifiez ses pages et ses visuels plutôt que d'en créer un",
    ),
    (
        "unknown data_type `{name}` (expected {names})",
        "type de données “{name}” inconnu (possibles : {names})",
    ),
    (
        "the model now discourages implicit measures (discourageImplicitMeasures), as calculation groups require",
        "le modèle déconseille maintenant les mesures implicites (discourageImplicitMeasures), comme l'exigent les groupes de calcul",
    ),
    (
        "page `{page}` has no visual named `{name}` (report.summary lists them)",
        "la page “{page}” n'a pas de visuel “{name}”",
    ),
    (
        "a table named `{name}` already exists",
        "une table “{name}” existe déjà",
    ),
    (
        "a table named `{name}` already exists; pass \"replace\": true (or use table.set_data) to give it new data",
        "une table “{name}” existe déjà ; avec \"replace\": true, elle reçoit les nouvelles données",
    ),
    (
        "table `{table}` already has a column named `{name}`",
        "la table “{table}” a déjà une colonne “{name}”",
    ),
    (
        "table `{table}` has a column named `{name}`; a measure cannot share its name with a column of its table",
        "la table “{table}” a une colonne “{name}” ; une mesure ne peut pas porter le nom d'une colonne de sa table",
    ),
    (
        "a measure named `{name}` already exists (in table `{table}`); measure names are unique in the model",
        "une mesure “{name}” existe déjà (dans la table “{table}”) ; un nom de mesure est unique dans le modèle",
    ),
    (
        "a role named `{name}` already exists",
        "un rôle “{name}” existe déjà",
    ),
    (
        "a page called `{name}` already exists ({id}); page display names must be unique",
        "une page “{name}” existe déjà ({id}) ; deux pages ne peuvent pas porter le même nom",
    ),
    ("table name must not be empty", "donnez un nom à la table"),
    ("column name must not be empty", "donnez un nom à la colonne"),
    ("measure name must not be empty", "donnez un nom à la mesure"),
    ("page name must not be empty", "donnez un nom à la page"),
    ("role name must not be empty", "donnez un nom au rôle"),
    (
        "parameter `{name}` must not be empty",
        "le paramètre “{name}” ne peut pas être vide",
    ),
    (
        "missing string parameter `{name}`",
        "il manque le paramètre “{name}” (un texte)",
    ),
    (
        "missing number parameter `{name}`",
        "il manque le paramètre “{name}” (un nombre)",
    ),
    (
        "{column} cannot be sorted by itself",
        "{column} ne peut pas être triée par elle-même",
    ),
    (
        "column {column} is used by {n} DAX expression(s): {names}. Nothing was removed; pass \"force\": true to remove it anyway (those expressions are left as they are and no longer validate)",
        "la colonne {column} est utilisée par des expressions DAX ({n}) : {names}. Rien n'a été supprimé ; avec \"force\": true, elle est supprimée quand même et ces expressions ne sont plus valides",
    ),
    (
        "a relationship needs two different tables (both ends are in `{table}`)",
        "une relation joint deux tables différentes (ses deux bouts sont dans “{table}”)",
    ),
    (
        "relationship `{name}` already links {from} to {to}",
        "la relation “{name}” lie déjà {from} à {to}",
    ),
    (
        "relationship `{name}` is already the active one between `{from}` and `{to}`; make it inactive first",
        "la relation “{name}” est déjà la relation active entre “{from}” et “{to}” ; rendez-la d'abord inactive",
    ),
    (
        "the relationship is made inactive: {why}",
        "la relation est créée inactive : {why}",
    ),
    (
        "the relationship makes filter paths ambiguous: a filter could go from {path} by two different active paths (make another relationship inactive or single-direction first)",
        "la relation rend ambigu le chemin des filtres : un filtre irait de {path} par deux chemins actifs différents (rendez d'abord une autre relation inactive ou à sens unique)",
    ),
    (
        "the columns have different data types ({from} and {to})",
        "les colonnes ont des types de données différents ({from} et {to})",
    ),
    (
        "a many-to-many relationship: use it only when neither column holds unique values, knowing that it filters differently from a many-to-one relationship",
        "une relation plusieurs à plusieurs : à réserver au cas où aucune des deux colonnes n'a de valeurs uniques ; elle ne filtre pas comme une relation plusieurs à un",
    ),
    (
        "one of the columns must have unique values: neither column does (choose many-to-many, or relate a table of the distinct keys)",
        "une des colonnes doit avoir des valeurs uniques, et aucune n'en a (choisissez plusieurs à plusieurs, ou reliez une table des clés distinctes)",
    ),
    (
        "a report needs at least one page: add another page before removing this one",
        "un rapport a au moins une page : ajoutez une autre page avant de supprimer celle-ci",
    ),
    (
        "`{kind}` has no data role `{role}` (its roles: {names})",
        "le visuel “{kind}” n'a pas de rôle de données “{role}” (ses rôles : {names})",
    ),
    (
        "`{kind}` is not a built-in visual type; it must be a custom visual installed in the report",
        "“{kind}” n'est pas un type de visuel intégré ; ce doit être un visuel personnalisé installé dans le rapport",
    ),
    (
        "the visual overlaps visual `{name}` ({size} px)",
        "le visuel recouvre le visuel “{name}” ({size} px)",
    ),
    ("circular dependency: {path}", "dépendance circulaire : {path}"),
    (
        "{path}: the theme is not valid JSON: {technical}",
        "{path} : le thème n'est pas du JSON valide : {technical}",
    ),
    // DAX.
    (
        "invalid DAX, nothing was changed: {place_detail}: {at}: {why} (pass \"force\": true to apply anyway)",
        "DAX non valide, rien n'a été modifié : {place_detail}, {at} : {why} (avec \"force\": true, il est appliqué quand même)",
    ),
    (
        "the query is not valid: {at}: {why}",
        "la requête n'est pas valide : {at} : {why}",
    ),
    ("the expression is empty", "l'expression est vide"),
    (
        "the query is empty: it needs at least one EVALUATE statement",
        "la requête est vide : il lui faut au moins une instruction EVALUATE",
    ),
    (
        "EVALUATE needs a table expression; wrap a scalar in a table constructor { … } or ROW(\"Name\", …)",
        "EVALUATE attend une expression de table ; mettez une valeur seule dans un constructeur { … } ou ROW(\"Nom\", …)",
    ),
    ("measure [{name}]", "mesure [{name}]"),
    ("calculated column {name}", "colonne calculée {name}"),
    (
        "row filter of role `{role}` on {table}",
        "filtre de lignes du rôle “{role}” sur {table}",
    ),
    ("unknown table `{name}`", "table “{name}” inconnue"),
    (
        "unknown table or variable `{name}`",
        "table ou variable “{name}” inconnue",
    ),
    (
        "`[{name}]` is not a measure or a column of any table",
        "[{name}] n'est ni une mesure ni une colonne d'une table",
    ),
    (
        "`{name}` is not a DAX function, nor a user-defined function of the model",
        "“{name}” n'est ni une fonction DAX ni une fonction définie par l'utilisateur dans le modèle",
    ),
    (
        "{function} takes {n} argument(s), got {n2}",
        "{function} attend {n} argument(s), et en a reçu {n2}",
    ),
    (
        "{function} takes {n} to {max} argument(s), got {n2}",
        "{function} attend de {n} à {max} arguments, et en a reçu {n2}",
    ),
    (
        "{function} takes at least {n} argument(s), got {n2}",
        "{function} attend au moins {n} argument(s), et en a reçu {n2}",
    ),
    (
        "unexpected {found_detail} after the end of the expression",
        "{found_detail} en trop après la fin de l'expression",
    ),
    (
        "`{name}` is a reserved word in DAX and cannot qualify a column without quotes (quote the table name: '{quoted}'[…])",
        "“{name}” est un mot réservé de DAX : devant une colonne, mettez le nom de la table entre apostrophes, '{quoted}'[…]",
    ),
    (
        "`{name}` is a reserved word in DAX and cannot be an unquoted table reference (quote the table name: '{quoted}')",
        "“{name}” est un mot réservé de DAX : pour nommer une table, mettez-le entre apostrophes, '{quoted}'",
    ),
    (
        "expected {what_detail}, found {found_detail}",
        "attendu : {what_detail} ; trouvé : {found_detail}",
    ),
    ("an expression", "une expression"),
    ("the end of the expression", "la fin de l'expression"),
    (
        "an operator or the end of the expression",
        "un opérateur ou la fin de l'expression",
    ),
    (
        "`,` or `)` to close {function}(",
        "“,” ou “)” pour fermer {function}(",
    ),
    ("VAR or RETURN", "VAR ou RETURN"),
    ("DEFINE or EVALUATE", "DEFINE ou EVALUATE"),
    ("a string", "un texte"),
    (
        "unterminated string literal",
        "un texte n'est pas fermé : il manque le guillemet \" de la fin",
    ),
    (
        "unterminated 'table name'",
        "un nom de table n'est pas fermé : il manque l'apostrophe de la fin",
    ),
    (
        "unterminated [name]",
        "un nom entre crochets n'est pas fermé : il manque ]",
    ),
    (
        "unterminated /* comment",
        "un commentaire /* n'est pas fermé : il manque */",
    ),
    (
        "unexpected character `;`: DAX separates arguments with a comma (`,`) and writes decimals with a point (`.`)",
        "caractère “;” inattendu : ici, DAX sépare les arguments par une virgule (,) et écrit les décimales avec un point (.)",
    ),
    (
        "unexpected character `{character}`",
        "caractère “{character}” inattendu",
    ),
    (
        "a boolean filter expression cannot reference the measure [{name}]; compute it in a variable first or use FILTER",
        "une expression de filtre vrai/faux ne peut pas citer la mesure [{name}] ; calculez-la d'abord dans une variable, ou utilisez FILTER",
    ),
    (
        "a single value for column {column} cannot be determined: there is no row context here (aggregate it, e.g. {example}, or use it inside an iterator such as SUMX or FILTER)",
        "impossible de choisir une seule valeur de la colonne {column} : il n'y a pas de contexte de ligne ici (agrégez-la, par exemple {example}, ou utilisez-la dans un itérateur comme SUMX ou FILTER)",
    ),
    (
        "RELATED needs a row context: use it inside an iterator (SUMX, FILTER…) or in a calculated column",
        "RELATED a besoin d'un contexte de ligne : utilisez-la dans un itérateur (SUMX, FILTER…) ou dans une colonne calculée",
    ),
    (
        "{function} expects a table expression here, got a scalar value",
        "{function} attend ici une expression de table, pas une valeur seule",
    ),
    (
        "{function} expects a column reference (Table[Column]) here, got {found_detail}",
        "{function} attend ici une colonne (Table[Colonne]), pas {found_detail}",
    ),
    ("a measure", "une mesure"),
    ("a table", "une table"),
    ("a constant", "une constante"),
    (
        "{function} needs a single value here, but this table expression has {n} columns; multiple columns cannot be converted to a scalar value",
        "{function} attend ici une valeur seule, et cette expression de table a {n} colonnes : plusieurs colonnes ne font pas une valeur",
    ),
    (
        "a table of multiple values was supplied where a single value was expected",
        "une table de plusieurs valeurs a été donnée là où une seule était attendue",
    ),
    (
        "{function} needs a column of dates; {column} is of type {type}",
        "{function} attend une colonne de dates ; {column} est de type {type}",
    ),
    (
        "the dates argument of {function} must be a date column or a one-column table of dates",
        "l'argument des dates de {function} doit être une colonne de dates ou une table de dates à une colonne",
    ),
    (
        "{function} cannot work with values of type {type}",
        "{function} ne s'applique pas à des valeurs de type {type}",
    ),
    (
        "an arithmetic operator: the text \"{value}\" cannot be converted to a number",
        "un calcul : le texte \"{value}\" ne se convertit pas en nombre",
    ),
    (
        "a comparison cannot compare a {from} value with a {to} value; convert one side with VALUE or FORMAT",
        "une valeur {from} ne se compare pas à une valeur {to} ; convertissez l'une des deux avec VALUE ou FORMAT",
    ),
    (
        "cannot convert value '{value}' of type {from} to type {to}",
        "la valeur '{value}' de type {from} ne se convertit pas en {to}",
    ),
    // Power Query and its sources.
    (
        "M syntax error at line {line}, column {column}: {detail}",
        "erreur de syntaxe M à la ligne {line}, colonne {column} : {detail}",
    ),
    ("m: {why}", "dans la requête : {why}"),
    ("unexpected keyword `{word}`", "mot-clé “{word}” inattendu"),
    (
        "unexpected end of input",
        "le texte s'arrête trop tôt : il manque la suite",
    ),
    ("end of input", "la fin du texte"),
    (
        "unterminated text literal",
        "un texte n'est pas fermé : il manque le guillemet de la fin",
    ),
    (
        "M evaluation error: Expression.Error: {detail}",
        "erreur dans la requête (Expression.Error) : {detail}",
    ),
    (
        "M evaluation error: DataFormat.Error: {detail}",
        "erreur dans la requête (DataFormat.Error) : {detail}",
    ),
    (
        "M evaluation error: DataSource.Error: {detail}",
        "erreur de la source (DataSource.Error) : {detail}",
    ),
    ("{why} Details: {value}", "{why} Détails : {value}"),
    (
        "The column '{name}' of the table wasn't found.",
        "La table n'a pas de colonne “{name}”.",
    ),
    (
        "The field '{name}' of the record wasn't found.",
        "L'enregistrement n'a pas de champ “{name}”.",
    ),
    (
        "The field '{name}' already exists in the record.",
        "Le champ “{name}” existe déjà dans l'enregistrement.",
    ),
    (
        "The import {name} matches no exports. Did you miss a module reference?",
        "Le nom “{name}” ne désigne ni une requête ni une fonction : vérifiez son orthographe.",
    ),
    (
        "There weren't enough elements in the enumeration to complete the operation.",
        "La liste ou la table n'a pas assez d'éléments pour cette opération.",
    ),
    (
        "We couldn't convert to {type}.",
        "La valeur ne se convertit pas en {type}.",
    ),
    (
        "We couldn't parse the input provided as a {type} value.",
        "La valeur donnée ne se lit pas comme une valeur {type}.",
    ),
    (
        "We cannot apply operator {operator} to types {from} and {to}.",
        "L'opérateur {operator} ne s'applique pas aux types {from} et {to}.",
    ),
    (
        "We cannot convert the value {value} to type {type}.",
        "La valeur {value} ne se convertit pas en type {type}.",
    ),
    (
        "Could not find '{path}': {why}.",
        "{path} est introuvable : {why}.",
    ),
    (
        "Could not read file '{path}': {why}.",
        "{path} est illisible : {why}.",
    ),
    (
        "We found an error while parsing the JSON: {technical}",
        "Le JSON n'est pas valide : {technical}",
    ),
    (
        "The file is not a valid PDF file: {technical}",
        "Le fichier n'est pas un PDF valide : {technical}",
    ),
    (
        "The file is not a valid Parquet file: {technical}",
        "Le fichier n'est pas un Parquet valide : {technical}",
    ),
    (
        "The file is not a valid Excel workbook.",
        "Le fichier n'est pas un classeur Excel valide.",
    ),
    ("— at step `{name}`", "— à l'étape “{name}”"),
    (
        "— the step's M (line {line}): {formula}",
        "— le code M de l'étape (ligne {line}) : {formula}",
    ),
    ("— suggestion: {detail}", "— conseil : {detail}"),
    (
        "No column `{name}` reaches this step: an earlier step or the source renamed or removed it. Use a column that exists, or change the step that renamed or removed it.",
        "Aucune colonne “{name}” n'arrive à cette étape : une étape précédente ou la source l'a renommée ou supprimée. Utilisez une colonne qui existe, ou modifiez l'étape qui l'a renommée ou supprimée.",
    ),
    (
        "No column `{name}` reaches this step: an earlier step or the source renamed or removed it. The closest column is `{closest}`: use that name here, or change the step that renamed or removed it. The columns are {names}.",
        "Aucune colonne “{name}” n'arrive à cette étape : une étape précédente ou la source l'a renommée ou supprimée. La colonne la plus proche est “{closest}” : utilisez ce nom ici, ou modifiez l'étape qui l'a renommée ou supprimée. Les colonnes sont {names}.",
    ),
    (
        "The record has no field `{name}`: check the name, or that the field was not renamed or removed upstream.",
        "L'enregistrement n'a pas de champ “{name}” : vérifiez le nom, ou que le champ n'a pas été renommé ou supprimé plus haut.",
    ),
    (
        "No row of the table matches the key this step looks up (a sheet, table or item name, for example): check that the name still exists in the source, or pick the item again in the navigation step.",
        "Aucune ligne de la table ne correspond à la clé que cherche cette étape (le nom d'une feuille, d'une table ou d'un élément, par exemple) : vérifiez que ce nom existe encore dans la source, ou choisissez de nouveau l'élément dans l'étape de navigation.",
    ),
    (
        "The step changes a column's type, but the value is not a {type}. Correct the value in the source, keep the column as text, or replace or remove the errors in this column after the step.",
        "L'étape change le type d'une colonne, mais la valeur n'est pas de type {type}. Corrigez la valeur dans la source, gardez la colonne en texte, ou remplacez ou supprimez les erreurs de cette colonne après l'étape.",
    ),
    (
        "The file or folder `{path}` cannot be read: check that it exists and that the path is right, or change the source (Data source settings; sources.rebase {from, to} moves a file or a folder).",
        "Le fichier ou le dossier {path} est illisible : vérifiez qu'il existe et que le chemin est juste, ou changez la source dans Paramètres de source de données.",
    ),
    (
        "unsupported source: {detail}",
        "source non prise en charge : {detail}",
    ),
    (
        "M function `{name}` is not supported by bicraft",
        "BIcraft ne prend pas en charge la fonction M “{name}”",
    ),
    (
        "a text file named as a workbook; open it as a text/CSV file",
        "un fichier texte qui porte le nom d'un classeur ; ouvrez-le comme un fichier texte/CSV",
    ),
    ("path `{path}`: {why}", "{path} : {why}"),
    (
        "`{path}`: pass `kind` (excel, csv, json, xml, parquet, access, sqlite, duckdb, pdf, zip or folder); the extension does not say",
        "{path} : l'extension ne dit pas de quel type de fichier il s'agit ; choisissez la source qui convient (Excel, CSV, JSON, XML, Parquet, Access, SQLite, DuckDB, PDF, ZIP ou dossier)",
    ),
    (
        "`url` must be an http:// or https:// address of at most {n} bytes",
        "l'adresse doit commencer par http:// ou https:// (au plus {n} octets)",
    ),
    (
        "the source could not be read: {detail}",
        "la source n'a pas pu être lue : {detail}",
    ),
    (
        "the request to {url} failed: {detail}",
        "la demande à {url} a échoué : {detail}",
    ),
    ("io: {detail}", "réseau : {detail}"),
    (
        "{product}: cannot connect to {server} ({detail})",
        "{product} : connexion impossible à {server} ({detail})",
    ),
    (
        "{product}: no server named `{server}` is found on the network: check the name, the connection and the VPN",
        "{product} : aucun serveur “{server}” sur le réseau : vérifiez le nom, la connexion et le VPN",
    ),
    (
        "no {product} credentials for `{server}`: enter them in Get data › {place} (source.credentials), or set {user} and {password} in the shell that runs bicraft; they are kept in memory only, never stored",
        "il manque les informations d'identification {product} de “{server}” : saisissez-les dans Obtenir des données › {place}, ou définissez les variables {user} et {password} avant de lancer BIcraft ; elles restent en mémoire et ne sont jamais enregistrées",
    ),
    (
        "no Snowflake token: set the environment variable {variable} (a programmatic access token), or {file} to a file that holds it, in the shell that runs bicraft; it is read at refresh time and never stored",
        "il manque un jeton Snowflake : donnez un jeton d'accès par programme dans la variable d'environnement {variable}, ou dans {file} le chemin d'un fichier qui le contient, avant de lancer BIcraft ; il est lu à l'actualisation et jamais enregistré",
    ),
    (
        "no Databricks token: set the environment variable {variable} (a personal access token) in the shell that runs bicraft; it is read at refresh time and never stored",
        "il manque un jeton Databricks : donnez un jeton d'accès personnel dans la variable d'environnement {variable} avant de lancer BIcraft ; il est lu à l'actualisation et jamais enregistré",
    ),
    (
        "Databricks {host}: the result is over the 25 MB the workspace sends in its own answers. Allow large results through its cloud storage (external_links): the rows then come from there, by links that hold a few minutes",
        "Databricks {host} : le résultat dépasse les 25 Mo que l'espace de travail envoie dans ses propres réponses. Autorisez les grands résultats par son stockage cloud (external_links) : les lignes viennent alors de là, par des liens valables quelques minutes",
    ),
    (
        "external source, not evaluated: `{function}` reads {what_detail}; BIcraft connects to a source only when the refresh allows its connector (allow_connectors of model.refresh), and not every source has one (the query is kept as written)",
        "source externe, non lue : “{function}” lit {what_detail} ; BIcraft ne se connecte à une source que si l'actualisation l'autorise, et toutes les sources n'ont pas de connecteur (la requête est gardée telle quelle)",
    ),
    (
        "{why} (pass allow_connectors, e.g. [\"databricks\"], to let bicraft run it)",
        "{why} (avec allow_connectors, par exemple [\"databricks\"], BIcraft peut la lire)",
    ),
    (
        "{why}; this query reads local files: pass `data_root` (the folder they are in, or a parent) to allow it (`--data-root DIR` on the command line)",
        "{why} ; cette requête lit des fichiers de l'ordinateur : autorisez le dossier qui les contient",
    ),
    (
        "a web service or online store",
        "un service web ou un magasin en ligne de données",
    ),
    (
        "`{source}` is outside the allowed file roots (`{path}`)",
        "{source} est hors des dossiers autorisés ({path})",
    ),
    (
        "`{source}`: file access is disabled (no file root was given)",
        "{source} : la lecture de fichiers n'est pas autorisée, aucun dossier n'a été donné",
    ),
    (
        "Web.Contents: '{url}' refused the request ({status}). Set its credentials in Data source settings (source.credentials)",
        "{url} a refusé la demande ({status}). Donnez ses informations d'identification dans Paramètres de source de données",
    ),
    (
        "this page is at {origin}, an address from which this server takes no change: whoever runs it adds --allow-origin {origin}",
        "cette page est à l'adresse {origin}, d'où ce serveur n'accepte aucune modification : la personne qui l'administre ajoute --allow-origin {origin}",
    ),
    // Signing in.
    ("the sign-in was cancelled", "la connexion a été annulée"),
    (
        "the sign-in did not finish",
        "la connexion n'est pas allée au bout",
    ),
    (
        "the sign-in timed out: the browser did not come back to bicraft",
        "la connexion a pris trop de temps : le navigateur n'est pas revenu à BIcraft",
    ),
    (
        "the device code expired before the sign-in completed",
        "le code a expiré avant la fin de la connexion",
    ),
    (
        "cannot reach the sign-in provider ({detail})",
        "le service de connexion est injoignable ({detail})",
    ),
    (
        "the sign-in to {source} is not finished: complete it in the browser, or sign in again",
        "la connexion à {source} n'est pas terminée : finissez-la dans le navigateur, ou connectez-vous de nouveau",
    ),
    (
        "the sign-in to {source} has expired: sign in again (Data source settings)",
        "la connexion à {source} a expiré : connectez-vous de nouveau dans Paramètres de source de données",
    ),
    (
        "the sign-in to {source} has expired and could not be renewed ({detail}): sign in again (Data source settings)",
        "la connexion à {source} a expiré et n'a pas pu être renouvelée ({detail}) : connectez-vous de nouveau dans Paramètres de source de données",
    ),
    (
        "the sign-in to {source} failed ({detail}): sign in again (Data source settings)",
        "la connexion à {source} a échoué ({detail}) : connectez-vous de nouveau dans Paramètres de source de données",
    ),
    // Combine files: what its files do not have in common.
    (
        "the column `{column}` of `{file}` is left out: the example file does not have it",
        "la colonne “{column}” de “{file}” est laissée de côté : le fichier d'exemple ne l'a pas",
    ),
    (
        "the column `{column}` of `{file}` and {n} more is left out: the example file does not have it",
        "la colonne “{column}” de “{file}” (et autres fichiers : {n}) est laissée de côté : le fichier d'exemple ne l'a pas",
    ),
    (
        "the column `{column}` is blank for the rows of `{file}`, which does not have it",
        "la colonne “{column}” est vide pour les lignes de “{file}”, qui ne l'a pas",
    ),
    (
        "the column `{column}` is blank for the rows of `{file}` and {n} more, which does not have it",
        "la colonne “{column}” est vide pour les lignes de “{file}” (et autres fichiers : {n}), qui ne l'ont pas",
    ),
    (
        "{n} more columns are not in every file",
        "d'autres colonnes ne sont pas dans tous les fichiers : {n}",
    ),
    (
        "the columns of {n} more files were not compared with the example's: a column only they have is left out",
        "les colonnes d'autres fichiers ({n}) n'ont pas été comparées à celles de l'exemple : une colonne qu'ils sont seuls à avoir est laissée de côté",
    ),
    (
        "the columns of the other files were not compared with the example's: {detail}",
        "les colonnes des autres fichiers n'ont pas été comparées à celles de l'exemple : {detail}",
    ),
    // What a chart's analytics do not show, under its card (`bicraft_render::limits`).
    (
        "This line reads the first rows only: the result was cut before a visual calculation or \"Show value as\" was applied.",
        "Cette ligne ne lit que les premières lignes : le résultat a été coupé avant d'appliquer un calcul visuel ou « Afficher la valeur comme ».",
    ),
    (
        "Anomalies are not found on a line chart with a legend: remove the Legend field.",
        "Les anomalies ne sont pas recherchées sur un graphique en courbes avec légende : retirez le champ Légende.",
    ),
    (
        "Anomalies are found on a line chart with one value and no secondary value.",
        "Les anomalies sont recherchées sur un graphique en courbes à une seule valeur, sans valeur secondaire.",
    ),
    (
        "Anomalies are not found in small multiples.",
        "Les anomalies ne sont pas recherchées dans les petits multiples.",
    ),
    (
        "Too few values to find anomalies: at least four are needed.",
        "Trop peu de valeurs pour rechercher les anomalies : il en faut au moins quatre.",
    ),
    (
        "Too many points to find anomalies (over 100,000): use a coarser axis.",
        "Trop de points pour rechercher les anomalies (plus de 100 000) : choisissez un axe moins fin.",
    ),
    (
        "Anomalies are estimated from the first rows only: the result was cut.",
        "Les anomalies sont estimées sur les premières lignes seulement : le résultat a été coupé.",
    ),
    (
        "No forecast in small multiples.",
        "Pas de prévision dans les petits multiples.",
    ),
    (
        "A forecast needs one date or number field on a continuous X axis.",
        "Une prévision demande un seul champ date ou nombre sur un axe X continu.",
    ),
    (
        "No forecast: only a length in points is supported, and the file sets another unit.",
        "Pas de prévision : seule une durée en points est prise en charge, et le fichier utilise une autre unité.",
    ),
    (
        "No forecast: its settings in the file are not ones BIcraft reads.",
        "Pas de prévision : ses réglages dans le fichier ne sont pas de ceux que BIcraft lit.",
    ),
    (
        "Too few values to forecast: five, or two whole seasons and five more than a season.",
        "Trop peu de valeurs pour une prévision : il en faut cinq, ou deux saisons entières et cinq de plus qu'une saison.",
    ),
    (
        "Too many points to forecast (over 100,000): use a coarser axis.",
        "Trop de points pour une prévision (plus de 100 000) : choisissez un axe moins fin.",
    ),
    (
        "No forecast: the X axis' values are not at even steps, or too many are missing.",
        "Pas de prévision : les valeurs de l'axe X ne sont pas à pas réguliers, ou il en manque trop.",
    ),
    (
        "No forecast: the result was cut before its last rows.",
        "Pas de prévision : le résultat a été coupé avant ses dernières lignes.",
    ),
    (
        "Some legend series have no forecast: too few values, or values not at even steps.",
        "Certaines séries de la légende n'ont pas de prévision : trop peu de valeurs, ou des valeurs à pas irréguliers.",
    ),
    (
        "Only the first 12 legend series have a forecast.",
        "Seules les 12 premières séries de la légende ont une prévision.",
    ),
    (
        "The forecast stops at 1,000 points.",
        "La prévision s'arrête à 1 000 points.",
    ),
    (
        "No error bars on stacked bars in small multiples.",
        "Pas de barres d'erreur sur des barres empilées dans les petits multiples.",
    ),
    (
        "Error bars left out: their bounds could not be evaluated.",
        "Barres d'erreur omises : leurs bornes n'ont pas pu être évaluées.",
    ),
    (
        "No trend line on stacked bars, columns and areas.",
        "Pas de courbe de tendance sur des barres, colonnes ou aires empilées.",
    ),
    (
        "A constant line on the value axis is not drawn on a 100% chart.",
        "Une ligne constante sur l'axe des valeurs n'est pas dessinée sur un graphique 100 %.",
    ),
    (
        "A constant line on the X axis is drawn on a scatter chart, or on a line, area or column chart with a continuous number axis.",
        "Une ligne constante sur l'axe X est dessinée sur un nuage de points, ou sur des courbes, aires ou colonnes à axe numérique continu.",
    ),
];
