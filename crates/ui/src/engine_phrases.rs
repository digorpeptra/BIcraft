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
    // What a service left out of its answer.
    ("table '{table}': {why}", "table “{table}” : {why}"),
    (
        "Salesforce gave only the first {n} rows of the report `{name}`: filter the report in Salesforce, or read its object with Salesforce Objects, to have them all",
        "Salesforce n'a donné que les {n} premières lignes du rapport “{name}” : filtrez le rapport dans Salesforce, ou lisez son objet avec Salesforce Objects, pour les avoir toutes",
    ),
    (
        "Delta Sharing: the table `{table}` is read up to the call's row limit, {n} rows, and may hold more: raise rowLimitHint in the options of {function} to have them all",
        "Delta Sharing : la table “{table}” est lue jusqu'à la limite de lignes de l'appel, {n} lignes, et peut en avoir d'autres : augmentez rowLimitHint dans les options de {function} pour les avoir toutes",
    ),
    (
        "{product} gave {n} of {n2} records, as the query asks with resultTruncated: set it to false to have them all",
        "{product} a donné {n} enregistrements sur {n2}, comme la requête le demande par resultTruncated : mettez-le à false pour les avoir tous",
    ),
    (
        "{product} gave the first {n} records, as the query asks with resultTruncated: set it to false to have them all",
        "{product} a donné les {n} premiers enregistrements, comme la requête le demande par resultTruncated : mettez-le à false pour les avoir tous",
    ),
    (
        "Google Analytics gathers rows of the report of property {name} under `(other)`: choose fewer dimensions or fewer days to have them apart",
        "Google Analytics regroupe des lignes du rapport de la propriété {name} sous “(other)” : choisissez moins de dimensions ou moins de jours pour les avoir séparées",
    ),
    (
        "Google Analytics made the report of property {name} from a sample, {n} of {n2} events: ask for fewer days to have them all",
        "Google Analytics a fait le rapport de la propriété {name} d'après un échantillon, {n} événements sur {n2} : demandez moins de jours pour les avoir tous",
    ),
    (
        "Google Analytics made the report of property {name} from a sample of its events: ask for fewer days to have them all",
        "Google Analytics a fait le rapport de la propriété {name} d'après un échantillon de ses événements : demandez moins de jours pour les avoir tous",
    ),
    (
        "Google Analytics may leave out of the report of property {name} the rows of too few users: choose fewer dimensions or more days to have them counted",
        "Google Analytics peut laisser de côté, dans le rapport de la propriété {name}, les lignes de trop peu d'utilisateurs : choisissez moins de dimensions ou plus de jours pour qu'elles comptent",
    ),
    (
        "Google Analytics does not give every day of the report of property {name}: {detail}",
        "Google Analytics ne donne pas tous les jours du rapport de la propriété {name} : {detail}",
    ),
    (
        "Google Analytics restricts the metric `{field}` of property {name} for this account: its values may be missing from the report",
        "Google Analytics restreint la métrique “{field}” de la propriété {name} pour ce compte : ses valeurs peuvent manquer dans le rapport",
    ),
    (
        "{product}: the server warns about the search of {name}: {detail}",
        "{product} : le serveur avertit, pour la recherche de {name} : {detail}",
    ),
    // What an exported file lacks, or has otherwise than shown.
    (
        "the visual's values took more than {n} s to compute; the {type} file holds its first {n2} rows",
        "le calcul des valeurs du visuel a pris plus de {n} s ; le fichier {type} contient ses {n2} premières lignes",
    ),
    (
        "the visual has {n} rows; the {type} file holds the first {n2} (Power BI's limit)",
        "le visuel a {n} lignes ; le fichier {type} contient les {n2} premières (la limite de Power BI)",
    ),
    (
        "the visual has more than {n} rows; the {type} file holds the first {n2} (Power BI's limit)",
        "le visuel a plus de {n} lignes ; le fichier {type} contient les {n2} premières (la limite de Power BI)",
    ),
    (
        "rows equal in every column are written once: of the {n} rows behind the visual, {n2} are left",
        "les lignes égales dans toutes les colonnes ne sont écrites qu'une fois : des {n} lignes derrière le visuel, il en reste {n2}",
    ),
    (
        "rows equal in every column are written once",
        "les lignes égales dans toutes les colonnes ne sont écrites qu'une fois",
    ),
    (
        "the matrix has {n} rows; the file holds the first {n2} of them, {max} values at most (Power BI's limit)",
        "la matrice a {n} lignes ; le fichier contient les {n2} premières, {max} valeurs au plus (la limite de Power BI)",
    ),
    (
        "the rows are in the order of their own values, not of the visual's axis: {detail}",
        "les lignes sont dans l'ordre de leurs propres valeurs, et non de l'axe du visuel : {detail}",
    ),
    (
        "the rows or the columns are not in the order of the matrix: {detail}",
        "les lignes ou les colonnes ne sont pas dans l'ordre de la matrice : {detail}",
    ),
    (
        "the file holds the first {n} columns at most",
        "le fichier contient les {n} premières colonnes au plus",
    ),
    (
        "{n} column groups of the matrix were left out: a worksheet has at most {max} columns",
        "{n} groupes de colonnes de la matrice ont été laissés de côté : une feuille de calcul a au plus {max} colonnes",
    ),
    (
        "{n} text(s) were cut: a cell holds at most {max} characters (a CSV file holds them whole)",
        "{n} texte(s) coupé(s) : une cellule contient au plus {max} caractères (un fichier CSV les contient entiers)",
    ),
    (
        "some filters were not applied: {detail}",
        "certains filtres n'ont pas été appliqués : {detail}",
    ),
    (
        "{n} error(s) of the column `{column}` are written as empty cells",
        "{n} erreur(s) de la colonne “{column}” écrite(s) en cellules vides",
    ),
    (
        "the rows are not in the order asked: {detail}",
        "les lignes ne sont pas dans l'ordre demandé : {detail}",
    ),
    (
        "the values are given, not their share of the total: {detail}",
        "les valeurs sont données, et non leur part du total : {detail}",
    ),
    (
        "the items with no data are not all listed: {detail}",
        "les éléments sans données ne sont pas tous listés : {detail}",
    ),
    (
        "the sparklines are not whole: {detail}",
        "les graphiques sparkline ne sont pas entiers : {detail}",
    ),
    (
        "the visual calculations did not read everything: {detail}",
        "les calculs visuels n'ont pas tout lu : {detail}",
    ),
    (
        "the text is not whole: {detail}",
        "le texte n'est pas entier : {detail}",
    ),
    // Undo beside another editor, and what changed since it was read.
    (
        "cannot undo `{name}`: {why}",
        "impossible d'annuler “{name}” : {why}",
    ),
    (
        "Back without their rows, which a save or a refresh replaced and nothing kept: {names}. A refresh loads them from their source",
        "De retour sans leurs lignes, qu'un enregistrement ou une actualisation a remplacées et que rien n'a gardées : {names}. Une actualisation les charge depuis leur source",
    ),
    (
        "Back without their rows, which a save or a refresh replaced and nothing kept: {names}. A refresh loads them from their source; {path} is the file of before the last save",
        "De retour sans leurs lignes, qu'un enregistrement ou une actualisation a remplacées et que rien n'a gardées : {names}. Une actualisation les charge depuis leur source ; {path} est le fichier d'avant le dernier enregistrement",
    ),
    (
        "Back without their rows, which are in the file this one was saved from: {names}. A refresh loads them from their source; {path} is that file",
        "De retour sans leurs lignes, qui sont dans le fichier dont celui-ci est l'enregistrement : {names}. Une actualisation les charge depuis leur source ; {path} est ce fichier",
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
    // A tab of the browser whose view the server closed (apps/bicraft-web/src/protocol.rs).
    (
        "the file is not open again on the server yet: nothing was done, try again",
        "le fichier n'est pas encore rouvert sur le serveur : rien n'a été fait, réessayez",
    ),
    (
        "the server closed this file, which is open again as it was last saved: nothing was done; recover the edits that were not saved, then do this again",
        "le serveur avait fermé ce fichier, rouvert tel qu'il a été enregistré : rien n'a été fait ; récupérez les modifications non enregistrées, puis recommencez",
    ),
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
        "no Snowflake token: set the environment variable {variable} (a programmatic access token), or {file} to a file that holds it, or {user} and {key} to a user and the file of their private key, in the shell that runs bicraft; it is read at refresh time and never stored",
        "il manque un jeton Snowflake : donnez un jeton d'accès par programme dans la variable d'environnement {variable}, ou dans {file} le chemin d'un fichier qui le contient, ou dans {user} et {key} un utilisateur et le fichier de sa clé privée, avant de lancer BIcraft ; il est lu à l'actualisation et jamais enregistré",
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
    // The names of the checks of a model and a report: Microsoft's best-practice rules, after their kind, then BIcraft's.
    ("[Performance] {why}", "[Performances] {why}"),
    ("[DAX Expressions] {why}", "[Expressions DAX] {why}"),
    ("[Error Prevention] {why}", "[Prévention des erreurs] {why}"),
    ("[Maintenance] {why}", "[Entretien] {why}"),
    ("[Naming Conventions] {why}", "[Noms] {why}"),
    ("[Formatting] {why}", "[Mise en forme] {why}"),
    (
        "Do not use floating point data types",
        "N'utilisez pas de types à virgule flottante",
    ),
    (
        "Set IsAvailableInMdx to false on non-attribute columns",
        "Mettez IsAvailableInMdx à false sur les colonnes qui ne servent pas d'attribut",
    ),
    (
        "Avoid bi-directional relationships against high-cardinality columns",
        "Évitez les relations dans les deux sens sur des colonnes de nombreuses valeurs différentes",
    ),
    (
        "Reduce usage of long-length columns with high cardinality",
        "Limitez les colonnes de longs textes à forte cardinalité",
    ),
    ("Split date and time", "Séparez la date et l'heure"),
    (
        "Large tables should be partitioned",
        "Une grande table devrait avoir plusieurs partitions",
    ),
    (
        "Reduce usage of calculated columns that use the RELATED function",
        "Limitez les colonnes calculées qui utilisent la fonction RELATED",
    ),
    (
        "Consider a star-schema instead of a snowflake architecture",
        "Préférez un schéma en étoile à un schéma en flocon",
    ),
    (
        "Model should have a date table",
        "Le modèle devrait avoir une table de dates",
    ),
    (
        "Date/calendar tables should be marked as a date table",
        "Une table de dates devrait être marquée comme telle",
    ),
    ("Remove auto-date table", "Retirez la table de dates automatique"),
    (
        "Avoid excessive bi-directional or many-to-many relationships",
        "Évitez trop de relations dans les deux sens ou plusieurs à plusieurs",
    ),
    (
        "Limit row level security (RLS) logic",
        "Simplifiez la sécurité au niveau des lignes (RLS)",
    ),
    (
        "Consider using aggregations if using Direct Query in Power BI",
        "Avec des requêtes directes (DirectQuery) dans Power BI, pensez aux agrégations",
    ),
    (
        "Minimize Power Query transformations",
        "Réduisez les transformations Power Query",
    ),
    (
        "Avoid using many-to-many relationships on tables used for dynamic row level security",
        "Évitez les relations plusieurs à plusieurs sur les tables de la sécurité dynamique au niveau des lignes",
    ),
    (
        "Unpivot pivoted (month) data",
        "Dépivotez les données qui ont une colonne par mois",
    ),
    (
        "Many-to-many relationships should be single-direction",
        "Une relation plusieurs à plusieurs devrait filtrer dans un seul sens",
    ),
    (
        "Reduce usage of calculated tables",
        "Limitez les tables calculées",
    ),
    (
        "Remove redundant columns in related tables",
        "Retirez les colonnes répétées dans des tables liées",
    ),
    (
        "Measures using time intelligence and model is using Direct Query",
        "Des mesures comparent des périodes alors que le modèle fait des requêtes directes (DirectQuery)",
    ),
    (
        "Reduce number of calculated columns",
        "Réduisez le nombre de colonnes calculées",
    ),
    (
        "Check if bi-directional and many-to-many relationships are valid",
        "Vérifiez les relations dans les deux sens et plusieurs à plusieurs",
    ),
    (
        "Check if dynamic row level security (RLS) is necessary",
        "Vérifiez que la sécurité dynamique au niveau des lignes (RLS) est nécessaire",
    ),
    (
        "Column references should be fully qualified",
        "Nommez une colonne avec sa table",
    ),
    (
        "Measure references should be unqualified",
        "Nommez une mesure sans sa table",
    ),
    (
        "No two measures should have the same definition",
        "Deux mesures ne devraient pas avoir la même définition",
    ),
    (
        "Use the TREATAS function instead of INTERSECT for virtual relationships",
        "Pour une relation virtuelle, préférez la fonction TREATAS à INTERSECT",
    ),
    (
        "Use the DIVIDE function for division",
        "Pour diviser, utilisez la fonction DIVIDE",
    ),
    ("Avoid using the IFERROR function", "Évitez la fonction IFERROR"),
    (
        "Measures should not be direct references of other measures",
        "Une mesure ne devrait pas seulement reprendre une autre mesure",
    ),
    (
        "Filter column values with proper syntax",
        "Filtrez les valeurs d'une colonne par une condition sur la colonne",
    ),
    (
        "Filter measure values by columns, not tables",
        "Filtrez les valeurs d'une mesure par des colonnes, pas par une table",
    ),
    (
        "Inactive relationships that are never activated",
        "Relations inactives qu'aucune formule n'active",
    ),
    ("Avoid using '1-(x/y)' syntax", "Évitez l'écriture '1-(x/y)'"),
    (
        "The EVALUATEANDLOG function should not be used in production models",
        "La fonction EVALUATEANDLOG n'a pas sa place dans un modèle publié",
    ),
    (
        "Data columns must have a source column",
        "Une colonne de données doit avoir une colonne source",
    ),
    (
        "Expression-reliant objects must have an expression",
        "Un objet calculé doit avoir une expression",
    ),
    (
        "Avoid structured data sources with provider partitions",
        "Évitez les sources de données structurées avec des partitions de fournisseur",
    ),
    (
        "Avoid the USERELATIONSHIP function and RLS against the same table",
        "N'utilisez pas la fonction USERELATIONSHIP sur une table soumise à la RLS",
    ),
    (
        "Relationship columns should be of the same data type",
        "Les colonnes d'une relation devraient être du même type de données",
    ),
    (
        "Avoid invalid characters in names",
        "Évitez les caractères non valides dans les noms",
    ),
    (
        "Avoid invalid characters in descriptions",
        "Évitez les caractères non valides dans les descriptions",
    ),
    (
        "Set IsAvailableInMdx to true on necessary columns",
        "Mettez IsAvailableInMdx à true sur les colonnes qui en ont besoin",
    ),
    ("Remove unnecessary columns", "Retirez les colonnes inutiles"),
    ("Remove unnecessary measures", "Retirez les mesures inutiles"),
    (
        "Fix referential integrity violations",
        "Corrigez les clés qui n'ont pas de ligne dans la table liée",
    ),
    (
        "Remove data sources not referenced by any partitions",
        "Retirez les sources de données qu'aucune partition n'utilise",
    ),
    ("Remove roles with no members", "Retirez les rôles sans membre"),
    (
        "Ensure tables have relationships",
        "Vérifiez que chaque table a une relation",
    ),
    (
        "Visible objects with no description",
        "Objets visibles sans description",
    ),
    ("Perspectives with no objects", "Perspectives sans objet"),
    (
        "Calculation groups with no calculation items",
        "Groupes de calcul sans élément de calcul",
    ),
    (
        "Partition name should match table name for single partition tables",
        "La partition unique d'une table devrait porter le nom de la table",
    ),
    (
        "Object names must not contain special characters",
        "Un nom d'objet ne doit pas contenir de caractères spéciaux",
    ),
    (
        "Trim object names",
        "Retirez les espaces au début et à la fin des noms",
    ),
    (
        "Format flag columns as Yes/No value strings",
        "Écrivez les colonnes d'indicateurs en Oui/Non",
    ),
    (
        "Objects should not start or end with a space",
        "Un nom ne devrait ni commencer ni finir par une espace",
    ),
    (
        "Provide format string for \"Date\" columns",
        "Donnez un format aux colonnes de dates",
    ),
    (
        "Provide format string for \"Month\" columns",
        "Donnez un format aux colonnes de mois",
    ),
    (
        "Provide format string for measures",
        "Donnez un format aux mesures",
    ),
    (
        "Do not summarize numeric columns",
        "Ne résumez pas les colonnes de nombres",
    ),
    (
        "Percentages should be formatted with thousands separators and 1 decimal",
        "Un pourcentage devrait avoir des séparateurs de milliers et une décimale",
    ),
    (
        "Whole numbers should be formatted with thousands separators and no decimals",
        "Un nombre entier devrait avoir des séparateurs de milliers et aucune décimale",
    ),
    (
        "Relationship columns should be of integer data type",
        "Les colonnes d'une relation devraient être des nombres entiers",
    ),
    (
        "Add data category for columns",
        "Donnez une catégorie de données aux colonnes",
    ),
    ("Hide foreign keys", "Masquez les clés étrangères"),
    ("Mark primary keys", "Marquez les clés primaires"),
    (
        "Hide fact table columns",
        "Masquez les colonnes des tables de faits",
    ),
    (
        "First letter of objects must be capitalized",
        "Le nom d'un objet doit commencer par une majuscule",
    ),
    (
        "Month (as a string) must be sorted",
        "Une colonne de noms de mois doit avoir un ordre de tri",
    ),
    (
        "A visual's field or sort is missing from the model",
        "Un champ ou le tri d'un visuel manque au modèle",
    ),
    (
        "A visual, page or report filter is on a field missing from the model",
        "Un filtre de visuel, de page ou de rapport porte sur un champ absent du modèle",
    ),
    (
        "A drillthrough or tooltip page is bound to a field missing from the model",
        "Une page d'extraction ou d'info-bulle dépend d'un champ absent du modèle",
    ),
    (
        "Conditional formatting uses a field missing from the model",
        "Une mise en forme conditionnelle utilise un champ absent du modèle",
    ),
    (
        "A field parameter lists a field missing from the model",
        "Un paramètre de champs cite un champ absent du modèle",
    ),
    (
        "A bookmark refers to a field missing from the model",
        "Un signet cite un champ absent du modèle",
    ),
    (
        "A report, page or visual property refers to a field missing from the model",
        "Une propriété du rapport, d'une page ou d'un visuel cite un champ absent du modèle",
    ),
    (
        "A visual names a field by a queryRef of another field",
        "Un visuel nomme un champ par la référence (queryRef) d'un autre",
    ),
    (
        "Formatting is keyed to a queryRef no field of the visual has",
        "Une mise en forme vise une référence (queryRef) qu'aucun champ du visuel n'a",
    ),
    (
        "A visual interaction names a visual that is not on the page",
        "Une interaction cite un visuel qui n'est pas sur la page",
    ),
    (
        "A bookmark holds the state of other pages than its own",
        "Un signet garde l'état d'autres pages que la sienne",
    ),
    (
        "Two active relationships between the same tables",
        "Deux relations actives entre les mêmes tables",
    ),
    (
        "A filter reaches a table by two paths of active relationships",
        "Un filtre atteint une table par deux chemins de relations actives",
    ),
    (
        "A relationship's key columns have different data types",
        "Les colonnes d'une relation ont des types de données différents",
    ),
    (
        "A column is sorted by itself or by a cycle of sort-by columns",
        "Une colonne est triée par elle-même, ou par des colonnes qui se trient l'une l'autre",
    ),
    (
        "A sort-by column has more than one value for one value of the column it sorts",
        "Une colonne de tri a plusieurs valeurs pour une même valeur de la colonne triée",
    ),
    (
        "A measure has both a static and a dynamic format string",
        "Une mesure a un format fixe et un format dynamique",
    ),
    (
        "A visible measure is in a hidden table",
        "Une mesure visible est dans une table masquée",
    ),
    (
        "The one side of a relationship has a value twice or a blank",
        "Le côté un d'une relation a une valeur en double ou un vide",
    ),
    (
        "The two columns of a relationship have no value in common",
        "Les deux colonnes d'une relation n'ont aucune valeur en commun",
    ),
    (
        "DAX compares a column with a text it does not hold",
        "Une formule DAX compare une colonne à un texte qu'elle ne contient pas",
    ),
    (
        "A calculated table or column shows a role what it filters elsewhere",
        "Une table calculée ou une colonne calculée montre à un rôle ce qui lui est filtré ailleurs",
    ),
    (
        "A query names a step, query or parameter that does not exist",
        "Une requête cite une étape, une requête ou un paramètre qui n'existe pas",
    ),
    (
        "Two pages have the same name or display name",
        "Deux pages ont le même nom",
    ),
    (
        "Two visuals of a page have the same name",
        "Deux visuels d'une page ont le même nom",
    ),
    ("A visual lies outside its page", "Un visuel est hors de sa page"),
    ("A visual has no size", "Un visuel n'a pas de taille"),
    // The errors of DAX while it is computed, in a visual too.
    ("measure [{name}]: {why}", "mesure [{name}] : {why}"),
    ("unknown measure [{name}]", "mesure [{name}] inconnue"),
    (
        "unknown column '{table}'[{name}]",
        "colonne '{table}'[{name}] inconnue",
    ),
    (
        "[{name}] is neither a measure nor a column in row context",
        "[{name}] n'est ni une mesure ni une colonne de la ligne lue",
    ),
    (
        "circular dependency: {detail}",
        "dépendance circulaire : {detail}",
    ),
    (
        "the expression nests too deeply",
        "l'expression a trop de niveaux imbriqués",
    ),
    (
        "measure references nest too deeply",
        "les mesures s'appellent sur trop de niveaux",
    ),
    (
        "the expression does not parse: {detail}",
        "l'expression ne se lit pas : {detail}",
    ),
    (
        "{function}() is not evaluated by the preview",
        "{function}() n'est pas calculée par l'aperçu de BIcraft",
    ),
    (
        "{function}(): the date is out of range",
        "{function}() : la date est hors limites",
    ),
    ("date out of range", "date hors limites"),
    (
        "an argument of DATE() is out of range",
        "un argument de DATE() est hors limites",
    ),
    (
        "{function}(): the result is not a number",
        "{function}() : le résultat n'est pas un nombre",
    ),
    (
        "{function}(): the text was not found",
        "{function}() : le texte n'a pas été trouvé",
    ),
    (
        "{function}(): the percentile is out of range",
        "{function}() : le centile est hors limites",
    ),
    ("{function}() of text values", "{function}() sur des textes"),
    (
        "{function}() of a number that is not positive",
        "{function}() d'un nombre qui n'est pas positif",
    ),
    (
        "{function}() with a missing argument",
        "il manque un argument à {function}()",
    ),
    (
        "{function}() of something other than a column",
        "{function}() attend une colonne",
    ),
    (
        "{function}() cannot work with values of type Boolean: count with IF(<condition>, 1, 0)",
        "{function}() n'accepte pas les valeurs vrai/faux : comptez avec IF(<condition>, 1, 0)",
    ),
    (
        "{function}() needs a calendar: week functions only work with calendar-based time intelligence",
        "{function}() a besoin d'un calendrier : les fonctions de semaine ne marchent qu'avec un calendrier du modèle",
    ),
    (
        "{function}() builds more than {n} rows",
        "{function}() fait plus de {n} lignes",
    ),
    (
        "cannot convert value '{value}' of type Text to type Number",
        "impossible de convertir en nombre le texte '{value}'",
    ),
    (
        "cannot convert a text value to True/False",
        "impossible de convertir un texte en vrai/faux",
    ),
    (
        "cannot compare a text value with a number",
        "impossible de comparer un texte à un nombre",
    ),
    (
        "cannot compare True/False with a number",
        "impossible de comparer vrai/faux à un nombre",
    ),
    (
        "a single value for column {column} cannot be determined (no row context)",
        "la colonne {column} a plusieurs valeurs ici : agrégez-la",
    ),
    ("SQRT() of a negative number", "SQRT() d'un nombre négatif"),
    ("MOD(): division by zero", "MOD() : division par zéro"),
    (
        "RANDBETWEEN(): the smallest number is above the largest",
        "RANDBETWEEN() : le plus petit nombre dépasse le plus grand",
    ),
    (
        "GENERATESERIES(): the increment must be a positive number",
        "GENERATESERIES() : le pas doit être un nombre positif",
    ),
    (
        "RATE() does not converge: try another guess",
        "RATE() ne trouve pas de taux : essayez une autre estimation de départ",
    ),
    (
        "XIRR(): no rate makes these cash flows worth 0",
        "XIRR() : aucun taux n'annule ces flux",
    ),
    (
        "RELATED({name}) needs a row context of a related table",
        "RELATED({name}) doit être dans une formule qui lit les lignes d'une table liée",
    ),
    (
        "USERELATIONSHIP cannot be used under a role that limits the rows of the table it leads to",
        "USERELATIONSHIP ne s'utilise pas sous un rôle qui limite les lignes de la table visée",
    ),
    (
        "there is no measure reference in the current context to be applied as SELECTEDMEASURE",
        "SELECTEDMEASURE n'a ici aucune mesure à reprendre",
    ),
    (
        "a text value longer than {n} bytes",
        "un texte de plus de {n} octets",
    ),
    (
        "it refers to a visual calculation that has no value",
        "elle dépend d'un calcul visuel sans valeur",
    ),
    (
        "the calendar '{name}' has no category",
        "le calendrier '{name}' n'a pas de catégorie",
    ),
    (
        "the filter does not parse: {detail}",
        "le filtre ne se lit pas : {detail}",
    ),
    // What the engine refuses, met from the window: nothing open, a name, a file; and what the check of a report says.
    (
        "no report is open (open a PBIX, PBIT or PBIP project with file.open, or run report.new)",
        "aucun rapport n'est ouvert : ouvrez un fichier PBIX, PBIT ou PBIP, ou créez un rapport",
    ),
    (
        "no file is open (run file.open first)",
        "aucun fichier n'est ouvert",
    ),
    (
        "`{name}` is not a field like Sales[Amount], [Total Sales] or Sum(Sales[Amount])",
        "“{name}” n'est pas un champ comme Sales[Amount], [Total Sales] ou Sum(Sales[Amount])",
    ),
    (
        "{path}: no such file or folder",
        "{path} : ce fichier ou ce dossier n'existe pas",
    ),
    ("{path}: not a file", "{path} : ce n'est pas un fichier"),
    (
        "cannot write {path}: it is a folder, not a file",
        "impossible d'écrire {path} : c'est un dossier, pas un fichier",
    ),
    (
        "`{name}` is not an http or https URL",
        "“{name}” n'est pas une adresse http ou https",
    ),
    (
        "the model has no culture `{name}` (cultures: {names}; add one with culture.add)",
        "le modèle n'a pas la culture “{name}” (cultures : {names})",
    ),
    (
        "the model already has the culture `{name}`",
        "le modèle a déjà la culture “{name}”",
    ),
    (
        "not an image BIcraft reads (PNG, JPEG, GIF, WebP, BMP or SVG, by its content)",
        "BIcraft ne lit pas cette image : il lit PNG, JPEG, GIF, WebP, BMP et SVG, selon le contenu du fichier",
    ),
    ("the image is empty", "l'image est vide"),
    ("no data point is given", "aucun point de données n'est choisi"),
    (
        "`{name}`: a function name has only letters, digits, underscores and periods (no spaces)",
        "“{name}” : un nom de fonction n'a que des lettres, des chiffres, des traits de soulignement et des points, sans espace",
    ),
    (
        "`{name}`: a function name cannot start with a digit",
        "“{name}” : un nom de fonction ne commence pas par un chiffre",
    ),
    ("a function name must not be empty", "donnez un nom à la fonction"),
    ("`{name}` is a reserved word", "“{name}” est un mot réservé"),
    (
        "the source gives a table without columns (an empty sheet or file): there is nothing to load",
        "la source donne une table sans colonne (une feuille ou un fichier vide) : il n'y a rien à charger",
    ),
    (
        "the query defines no measure or function (DEFINE MEASURE Table[Name] = …, DEFINE FUNCTION Name = ( … ) => …)",
        "la requête ne définit ni mesure ni fonction (DEFINE MEASURE, DEFINE FUNCTION)",
    ),
    (
        "a layout's name must not be empty",
        "donnez un nom à la disposition",
    ),
    (
        "a layout named `{name}` already exists",
        "une disposition “{name}” existe déjà",
    ),
    (
        "a shared expression named `{name}` already exists",
        "une expression partagée “{name}” existe déjà",
    ),
    (
        "calculation group `{table}` already has an item named `{name}`",
        "le groupe de calcul “{table}” a déjà un élément “{name}”",
    ),
    (
        "a macro is being recorded already: macro.stop ends it",
        "une macro est déjà en cours d'enregistrement : arrêtez-la d'abord",
    ),
    (
        "no macro is being recorded: macro.record starts one",
        "aucune macro n'est en cours d'enregistrement",
    ),
    (
        "a macro's name has 1 to {max} characters, on one line",
        "le nom d'une macro a de 1 à {max} caractères, sur une ligne",
    ),
    (
        "an identity's name has 1 to {max} characters, without control characters",
        "le nom d'une identité a de 1 à {max} caractères",
    ),
    (
        "nothing is saved yet: save the session as a .pbix or .pbip file first (file.save_as)",
        "rien n'est encore enregistré : enregistrez d'abord un fichier .pbix ou .pbip",
    ),
    (
        "auto-recovery is off for this session",
        "la récupération automatique est désactivée",
    ),
    (
        "annotation name must not be empty",
        "donnez un nom à l'annotation",
    ),
    ("bookmark name must not be empty", "donnez un nom au signet"),
    (
        "bookmark group name must not be empty",
        "donnez un nom au groupe de signets",
    ),
    (
        "calculation item name must not be empty",
        "donnez un nom à l'élément de calcul",
    ),
    (
        "hierarchy name must not be empty",
        "donnez un nom à la hiérarchie",
    ),
    ("level name must not be empty", "donnez un nom au niveau"),
    (
        "perspective name must not be empty",
        "donnez un nom à la perspective",
    ),
    ("query name must not be empty", "donnez un nom à la requête"),
    (
        "query group name must not be empty",
        "donnez un nom au groupe de requêtes",
    ),
    (
        "shared expression name must not be empty",
        "donnez un nom à l'expression partagée",
    ),
    ("model name must not be empty", "donnez un nom au modèle"),
    (
        "the report has no page; Power BI needs at least one",
        "le rapport n'a pas de page ; il en faut au moins une à Power BI",
    ),
    ("duplicate page name `{name}`", "deux pages ont le nom “{name}”"),
    (
        "duplicate visual name `{name}`",
        "deux visuels ont le nom “{name}”",
    ),
    ("the page has no size", "la page n'a pas de taille"),
    ("the visual has no size", "le visuel n'a pas de taille"),
    (
        "the visual lies entirely outside the page",
        "le visuel est tout entier hors de la page",
    ),
    (
        "its group `{name}` is not on the page",
        "son groupe “{name}” n'est pas sur la page",
    ),
    (
        "the active page `{name}` does not exist",
        "la page active “{name}” n'existe pas",
    ),
    // No report beside a model.
    (
        "no report is open: run report.new to start one",
        "aucun rapport n'est ouvert : créez-en un",
    ),
];
