//! M10.2: the user-interface language of the generated visual text (auto titles, implicit-measure
//! names, "(Blank)", "Total", slicer "All" / "Multiple selections", …), like Power BI Desktop,
//! which writes them in its own UI language (`docs/dev/interface.md`, "Language of the texts in a visual").
//!
//! The phrases below are BIcraft's own wording per language. The English and French texts Desktop
//! also draws on a visual (auto titles, implicit-measure names, "(Blank)", "Total", slicer
//! texts) were compared with what Desktop shows (`docs/dev/interface.md`, "Language of the texts in a visual"); the
//! prompts (empty
//! visual, no active filter, the open button) are BIcraft's own; the German, Spanish, Italian,
//! Dutch, Portuguese, Japanese and Simplified Chinese ones are BIcraft's own translations of the English, not
//! compared with Desktop (`docs/formats/locales.md`, "UI phrases").

use bicraft_report::{FieldRef, Visual};
use serde_json::{Map, Value, json};

/// Longest accepted language tag.
const MAX_TAG: usize = 35;
/// Most fields named in one auto title (values / categories), like the viewer.
const TITLE_VALUES: usize = 3;
/// Longest generated label or title, in characters: a name (at most 1,024) with the words around it, as
/// an export writes it whole.
const MAX_LABEL: usize = 1_200;

/// Languages with a phrase table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Lang {
    #[default]
    En,
    Fr,
    De,
    Es,
    It,
    Nl,
    Pt,
    Ja,
    /// Chinese in simplified characters.
    Zh,
}

/// The words of a table's buttons and of the slicers that show a period or take a text, in the order of
/// [`Lang`] (BIcraft's own wording; the English and the French are those the renderer falls back to):
/// `period_…` after "Last" and "Next", `this_…` after "This".
const CONTROL_WORDS: &[(&str, [&str; 9])] = &[
    (
        "filter",
        [
            "Filter",
            "Filtrer",
            "Filtern",
            "Filtrar",
            "Filtra",
            "Filteren",
            "Filtrar",
            "フィルター",
            "筛选",
        ],
    ),
    (
        "sort",
        [
            "Sort",
            "Trier",
            "Sortieren",
            "Ordenar",
            "Ordina",
            "Sorteren",
            "Classificar",
            "並べ替え",
            "排序",
        ],
    ),
    (
        "relative_last",
        [
            "Last", "Dernier", "Letzte", "Últimos", "Ultimi", "Laatste", "Últimos", "過去", "过去",
        ],
    ),
    (
        "relative_next",
        [
            "Next",
            "Suivant",
            "Nächste",
            "Próximos",
            "Prossimi",
            "Volgende",
            "Próximos",
            "今後",
            "未来",
        ],
    ),
    (
        "relative_this",
        [
            "This",
            "Ce",
            "Diese",
            "Este",
            "Questo",
            "Deze",
            "Este",
            "現在の",
            "本",
        ],
    ),
    (
        "relative_select",
        [
            "Select",
            "Sélectionner",
            "Auswählen",
            "Seleccionar",
            "Seleziona",
            "Selecteren",
            "Selecionar",
            "選択",
            "选择",
        ],
    ),
    (
        "text_slicer_enter",
        [
            "Enter", "Entrée", "Eingabe", "Enter", "Invio", "Enter", "Enter", "Enter", "Enter",
        ],
    ),
    (
        "period_minutes",
        [
            "Minutes", "Minutes", "Minuten", "Minutos", "Minuti", "Minuten", "Minutos", "分", "分钟",
        ],
    ),
    (
        "period_hours",
        [
            "Hours", "Heures", "Stunden", "Horas", "Ore", "Uren", "Horas", "時間", "小时",
        ],
    ),
    (
        "period_days",
        [
            "Days", "Jours", "Tage", "Días", "Giorni", "Dagen", "Dias", "日", "天",
        ],
    ),
    (
        "period_weeks",
        [
            "Weeks",
            "Semaines",
            "Wochen",
            "Semanas",
            "Settimane",
            "Weken",
            "Semanas",
            "週間",
            "周",
        ],
    ),
    (
        "period_calendarweeks",
        [
            "Weeks (Calendar)",
            "Semaines (calendaires)",
            "Wochen (Kalender)",
            "Semanas (naturales)",
            "Settimane (di calendario)",
            "Weken (kalender)",
            "Semanas (do calendário)",
            "週（暦）",
            "周（日历）",
        ],
    ),
    (
        "period_months",
        [
            "Months", "Mois", "Monate", "Meses", "Mesi", "Maanden", "Meses", "か月", "个月",
        ],
    ),
    (
        "period_calendarmonths",
        [
            "Months (Calendar)",
            "Mois (calendaires)",
            "Monate (Kalender)",
            "Meses (naturales)",
            "Mesi (di calendario)",
            "Maanden (kalender)",
            "Meses (do calendário)",
            "か月（暦）",
            "月（日历）",
        ],
    ),
    (
        "period_years",
        [
            "Years", "Années", "Jahre", "Años", "Anni", "Jaren", "Anos", "年", "年",
        ],
    ),
    (
        "period_calendaryears",
        [
            "Years (Calendar)",
            "Années (calendaires)",
            "Jahre (Kalender)",
            "Años (naturales)",
            "Anni (di calendario)",
            "Jaren (kalender)",
            "Anos (do calendário)",
            "年（暦）",
            "年（日历）",
        ],
    ),
    (
        "this_minutes",
        [
            "Minute", "Minute", "Minute", "Minuto", "Minuto", "Minuut", "Minuto", "分", "分钟",
        ],
    ),
    (
        "this_hours",
        [
            "Hour", "Heure", "Stunde", "Hora", "Ora", "Uur", "Hora", "時間", "小时",
        ],
    ),
    (
        "this_days",
        ["Day", "Jour", "Tag", "Día", "Giorno", "Dag", "Dia", "日", "天"],
    ),
    (
        "this_weeks",
        [
            "Week",
            "Semaine",
            "Woche",
            "Semana",
            "Settimana",
            "Week",
            "Semana",
            "週",
            "周",
        ],
    ),
    (
        "this_months",
        [
            "Month", "Mois", "Monat", "Mes", "Mese", "Maand", "Mês", "月", "月",
        ],
    ),
    (
        "this_years",
        ["Year", "Année", "Jahr", "Año", "Anno", "Jaar", "Ano", "年", "年"],
    ),
];

/// The phrases of one language. `{v}`, `{c}` and `{0}` are placeholders.
struct Phrases {
    /// Auto title with values and categories: `{v}` values, `{c}` categories.
    title_by: &'static str,
    /// Joins the last two field names in a title or axis caption.
    and: &'static str,
    /// Joins the other field names ("A, B and C").
    list_sep: &'static str,
    blank: &'static str,
    /// In place of a value the report names that a server's model roles hide (BIcraft's own
    /// wording).
    unseen_value: &'static str,
    total: &'static str,
    all: &'static str,
    multiple_selections: &'static str,
    select_all: &'static str,
    search: &'static str,
    other: &'static str,
    increase: &'static str,
    decrease: &'static str,
    /// A KPI's goal label.
    goal: &'static str,
    /// The prompt of a visual that binds no field.
    empty_visual: &'static str,
    /// Why a visual draws nothing (BIcraft's own wording, that of its own visuals:
    /// `crates/render/src/visual_words`): no value, none above zero, a slicer without an item, no
    /// room.
    no_values: &'static str,
    no_values_above_zero: &'static str,
    no_items: &'static str,
    no_room: &'static str,
    /// The badges of a picture a format or a bound value of which could not be computed, and of one
    /// whose filters are not applied.
    badge_preview: &'static str,
    badge_filters: &'static str,
    /// A relative-date slicer without a period.
    no_filters_applied: &'static str,
    /// Under a pie, donut, funnel or treemap, before their number (BIcraft's own wording).
    negatives_not_drawn: &'static str,
    /// Under a visual that shows the first rows of its result, before their number (BIcraft's own
    /// wording).
    first_rows_only: &'static str,
    /// Beside an amount past the largest one Power BI holds, and the name of that row in a tooltip.
    past_currency: &'static str,
    note: &'static str,
    /// Under a chart past the series it draws, and a matrix past its columns, before their number
    /// (BIcraft's own wording).
    series_not_drawn: &'static str,
    columns_not_drawn: &'static str,
    /// Under a visual whose answer lacks something for want of time, rows or memory (`data.cut_short`;
    /// BIcraft's own wording): its order, totals, shares, items, sparklines, calculations, highlight.
    lacks_order: &'static str,
    lacks_totals: &'static str,
    lacks_shares: &'static str,
    lacks_items: &'static str,
    lacks_sparklines: &'static str,
    lacks_calculations: &'static str,
    lacks_highlight: &'static str,
    lacks_formatting: &'static str,
    lacks_text: &'static str,
    /// In the place of a total that was not computed (BIcraft's own wording).
    not_computed: &'static str,
    /// An infinite value in a card, a cell or a label (BIcraft's own wording); a minus sign goes
    /// before it where it is a negative one.
    infinity: &'static str,
    /// The live viewer's button that opens the saved file in Power BI Desktop.
    open_in_desktop: &'static str,
    year: &'static str,
    quarter: &'static str,
    month: &'static str,
    day: &'static str,
    /// A Gantt's today line (BIcraft's own marker).
    today: &'static str,
    /// Implicit measures, per aggregation (`{0}` is the column name).
    sum: &'static str,
    average: &'static str,
    min: &'static str,
    max: &'static str,
    /// `Min` and `Max` of a text column (Desktop's "First" and "Last").
    first: &'static str,
    last: &'static str,
    /// `CountNonNull` (Desktop's "Count").
    count: &'static str,
    /// `Count` (Desktop's "Count (Distinct)").
    distinct_count: &'static str,
    median: &'static str,
    std_dev: &'static str,
    variance: &'static str,
    /// A visual whose query fails as a whole (BIcraft's own wording; `data.error`).
    visual_error: &'static str,
    /// The visual calculation `{0}` fails in a cell.
    visual_error_calculation: &'static str,
    /// A chart with a legend and more than one value.
    visual_error_legend: &'static str,
    /// A calculation group applied to sparklines as a whole.
    visual_error_sparkline_group: &'static str,
    /// The measure `{0}` gives an error of DAX's, `{1}`.
    visual_error_measure: &'static str,
    /// The aggregated column `{0}` gives one.
    visual_error_value: &'static str,
    /// Why, for a Currency past its range.
    visual_error_too_large: &'static str,
    /// Why, for a Currency divided by 0 or by a blank.
    visual_error_by_zero: &'static str,
}

const EN: Phrases = Phrases {
    title_by: "{v} by {c}",
    and: " and ",
    list_sep: ", ",
    blank: "(Blank)",
    unseen_value: "(a value you cannot see)",
    total: "Total",
    all: "All",
    multiple_selections: "Multiple selections",
    select_all: "Select all",
    search: "Search",
    other: "Other",
    increase: "Increase",
    decrease: "Decrease",
    goal: "Goal",
    empty_visual: "Add fields to show data in this visual",
    no_values: "No values to draw.",
    no_values_above_zero: "No value above zero to draw.",
    no_items: "No item",
    no_room: "Not enough room to draw.",
    badge_preview: "partly computed",
    badge_filters: "filters ignored",
    no_filters_applied: "No active filter",
    negatives_not_drawn: "Negative values not drawn",
    first_rows_only: "First rows only",
    past_currency: "Past the largest amount Power BI can hold (922 trillion): Power BI Desktop shows another value here",
    note: "Note",
    series_not_drawn: "Series not drawn",
    columns_not_drawn: "Columns not drawn",
    lacks_order: "Not sorted as asked",
    lacks_totals: "Totals not computed",
    lacks_shares: "Values, not percentages",
    lacks_items: "Items missing",
    lacks_sparklines: "Sparklines incomplete",
    lacks_calculations: "Calculations incomplete",
    lacks_highlight: "Highlighting incomplete",
    lacks_formatting: "Conditional formatting not applied",
    lacks_text: "Text cut short",
    not_computed: "Not computed",
    infinity: "Infinity",
    open_in_desktop: "Open in Power BI Desktop",
    year: "Year",
    quarter: "Quarter",
    month: "Month",
    day: "Day",
    today: "Today",
    sum: "Sum of {0}",
    average: "Average of {0}",
    min: "Min of {0}",
    max: "Max of {0}",
    first: "First {0}",
    last: "Last {0}",
    count: "Count of {0}",
    distinct_count: "Count of {0}",
    median: "Median of {0}",
    std_dev: "Standard deviation of {0}",
    variance: "Variance of {0}",
    visual_error: "This visual can't show its data",
    visual_error_calculation: "The visual calculation {0} has an error.",
    visual_error_legend: "With a legend, this chart takes a single value: remove the other values or the legend.",
    visual_error_sparkline_group: "A calculation group applies to these sparklines as a whole: apply it to each point instead.",
    visual_error_measure: "The measure {0} has an error: {1}",
    visual_error_value: "{0} has an error: {1}",
    visual_error_too_large: "a Currency result is too large or too small.",
    visual_error_by_zero: "a Currency is divided by zero.",
};

const FR: Phrases = Phrases {
    title_by: "{v} par {c}",
    and: " et ",
    list_sep: ", ",
    blank: "(Vide)",
    unseen_value: "(une valeur que vous ne voyez pas)",
    total: "Total",
    all: "Tout",
    multiple_selections: "Plusieurs sélections",
    select_all: "Sélectionner tout",
    search: "Rechercher",
    other: "Autre",
    increase: "Augmenter",
    decrease: "Diminuer",
    goal: "Objectif",
    empty_visual: "Ajoutez des champs pour afficher des données dans ce visuel",
    no_values: "Aucune valeur à dessiner.",
    no_values_above_zero: "Aucune valeur au-dessus de zéro à dessiner.",
    no_items: "Aucun élément",
    no_room: "Pas assez de place pour dessiner.",
    badge_preview: "calculé en partie",
    badge_filters: "filtres ignorés",
    no_filters_applied: "Aucun filtre actif",
    negatives_not_drawn: "Valeurs négatives non dessinées",
    first_rows_only: "Premières lignes seulement",
    past_currency: "Au-delà du plus grand montant que contient Power BI (922 billions) : Power BI Desktop affiche ici une autre valeur",
    note: "Remarque",
    series_not_drawn: "Séries non dessinées",
    columns_not_drawn: "Colonnes non dessinées",
    lacks_order: "Tri demandé non appliqué",
    lacks_totals: "Totaux non calculés",
    lacks_shares: "Valeurs, et non pourcentages",
    lacks_items: "Éléments manquants",
    lacks_sparklines: "Graphiques sparkline incomplets",
    lacks_calculations: "Calculs incomplets",
    lacks_highlight: "Mise en évidence incomplète",
    lacks_formatting: "Mise en forme conditionnelle non appliquée",
    lacks_text: "Texte incomplet",
    not_computed: "Non calculé",
    infinity: "Infini",
    open_in_desktop: "Ouvrir dans Power BI Desktop",
    year: "Année",
    quarter: "Trimestre",
    month: "Mois",
    day: "Jour",
    today: "Aujourd'hui",
    sum: "Somme de {0}",
    average: "Moyenne de {0}",
    min: "Min de {0}",
    max: "Max de {0}",
    first: "Premier {0}",
    last: "Dernier {0}",
    count: "Nombre de {0}",
    distinct_count: "Nombre de {0}",
    median: "Médiane de {0}",
    std_dev: "Écart type de {0}",
    variance: "Variance de {0}",
    visual_error: "Ce visuel ne peut pas afficher ses données",
    visual_error_calculation: "Le calcul visuel {0} contient une erreur.",
    visual_error_legend: "Avec une légende, ce graphique ne prend qu'une valeur : retirez les autres valeurs ou la légende.",
    visual_error_sparkline_group: "Un groupe de calcul s'applique à ces graphiques sparkline dans leur ensemble : appliquez-le à chaque point.",
    visual_error_measure: "La mesure {0} contient une erreur : {1}",
    visual_error_value: "{0} contient une erreur : {1}",
    visual_error_too_large: "un résultat de type Devise est trop grand ou trop petit.",
    visual_error_by_zero: "une valeur de type Devise est divisée par zéro.",
};

// The six tables below are BIcraft's own translations, made from the meaning of the English
// table; they were not compared with Desktop. Implicit-measure names put the aggregation after
// the column ("Amount (Summe)"), BIcraft's own form. The visual error phrases show in English
// until they are translated.

const DE: Phrases = Phrases {
    title_by: "{v} nach {c}",
    and: " und ",
    list_sep: ", ",
    blank: "(ohne Wert)",
    unseen_value: "(ein Wert, den Sie nicht sehen)",
    total: "Gesamtsumme",
    all: "Alle",
    multiple_selections: "Mehrere ausgewählt",
    select_all: "Alles auswählen",
    search: "Suche",
    other: "Sonstige",
    increase: "Anstieg",
    decrease: "Rückgang",
    goal: "Zielwert",
    empty_visual: "Felder hinzufügen, damit dieses Visual Daten zeigt",
    no_values: "Keine Werte zum Zeichnen.",
    no_values_above_zero: "Kein Wert über null zum Zeichnen.",
    no_items: "Kein Element",
    no_room: "Nicht genug Platz zum Zeichnen.",
    badge_preview: "teilweise berechnet",
    badge_filters: "Filter ignoriert",
    no_filters_applied: "Kein Filter aktiv",
    negatives_not_drawn: "Negative Werte nicht gezeichnet",
    first_rows_only: "Nur die ersten Zeilen",
    past_currency: "Über dem größten Betrag, den Power BI fasst (922 Billionen): Power BI Desktop zeigt hier einen anderen Wert",
    note: "Hinweis",
    series_not_drawn: "Nicht gezeichnete Reihen",
    columns_not_drawn: "Nicht gezeichnete Spalten",
    lacks_order: "Nicht wie gewünscht sortiert",
    lacks_totals: "Summen nicht berechnet",
    lacks_shares: "Werte statt Prozentwerten",
    lacks_items: "Elemente fehlen",
    lacks_sparklines: "Sparklines unvollständig",
    lacks_calculations: "Berechnungen unvollständig",
    lacks_highlight: "Hervorhebung unvollständig",
    lacks_formatting: "Bedingte Formatierung nicht angewendet",
    lacks_text: "Text unvollständig",
    not_computed: "Nicht berechnet",
    infinity: "Unendlich",
    open_in_desktop: "Mit Power BI Desktop öffnen",
    year: "Jahr",
    quarter: "Quartal",
    month: "Monat",
    day: "Tag",
    today: "Heute",
    sum: "{0} (Summe)",
    average: "{0} (Mittelwert)",
    min: "{0} (Minimum)",
    max: "{0} (Maximum)",
    first: "{0} (Erster)",
    last: "{0} (Letzter)",
    count: "{0} (Anzahl)",
    distinct_count: "{0} (Anzahl)",
    median: "{0} (Median)",
    std_dev: "{0} (Standardabweichung)",
    variance: "{0} (Varianz)",
    visual_error: "Dieses Visual kann seine Daten nicht anzeigen",
    visual_error_calculation: "Die visuelle Berechnung {0} enthält einen Fehler.",
    visual_error_legend: "Mit einer Legende zeigt dieses Diagramm nur einen Wert: Entfernen Sie die anderen Werte oder die Legende.",
    visual_error_sparkline_group: "Eine Berechnungsgruppe wirkt auf diese Sparklines als Ganzes: Wenden Sie sie stattdessen auf jeden Punkt an.",
    visual_error_measure: "Das Measure {0} enthält einen Fehler: {1}",
    visual_error_value: "{0} enthält einen Fehler: {1}",
    visual_error_too_large: "Ein Währungsergebnis ist zu groß oder zu klein.",
    visual_error_by_zero: "Ein Währungsbetrag wird durch null geteilt.",
};

const ES: Phrases = Phrases {
    title_by: "{v} por {c}",
    and: " y ",
    list_sep: ", ",
    blank: "(sin valor)",
    unseen_value: "(un valor que no puede ver)",
    total: "Total general",
    all: "Todos",
    multiple_selections: "Selección múltiple",
    select_all: "Marcar todo",
    search: "Búsqueda",
    other: "Resto",
    increase: "Subida",
    decrease: "Bajada",
    goal: "Meta",
    empty_visual: "Añada campos para que este objeto visual muestre datos",
    no_values: "No hay valores que dibujar.",
    no_values_above_zero: "No hay valores por encima de cero que dibujar.",
    no_items: "Ningún elemento",
    no_room: "No hay espacio suficiente para dibujar.",
    badge_preview: "calculado en parte",
    badge_filters: "filtros omitidos",
    no_filters_applied: "Sin filtro activo",
    negatives_not_drawn: "Valores negativos no dibujados",
    first_rows_only: "Solo las primeras filas",
    past_currency: "Supera el mayor importe que admite Power BI (922 billones): Power BI Desktop muestra aquí otro valor",
    note: "Nota",
    series_not_drawn: "Series sin dibujar",
    columns_not_drawn: "Columnas sin dibujar",
    lacks_order: "Sin el orden solicitado",
    lacks_totals: "Totales no calculados",
    lacks_shares: "Valores, no porcentajes",
    lacks_items: "Faltan elementos",
    lacks_sparklines: "Minigráficos incompletos",
    lacks_calculations: "Cálculos incompletos",
    lacks_highlight: "Resaltado incompleto",
    lacks_formatting: "Formato condicional no aplicado",
    lacks_text: "Texto incompleto",
    not_computed: "No calculado",
    infinity: "Infinito",
    open_in_desktop: "Abrir con Power BI Desktop",
    year: "Año",
    quarter: "Trimestre",
    month: "Mes",
    day: "Día",
    today: "Hoy",
    sum: "{0} (suma)",
    average: "{0} (media)",
    min: "{0} (mínimo)",
    max: "{0} (máximo)",
    first: "{0} (primero)",
    last: "{0} (último)",
    count: "{0} (número)",
    distinct_count: "{0} (número)",
    median: "{0} (mediana)",
    std_dev: "{0} (desviación típica)",
    variance: "{0} (varianza)",
    visual_error: "Este objeto visual no puede mostrar sus datos",
    visual_error_calculation: "El cálculo visual {0} contiene un error.",
    visual_error_legend: "Con una leyenda, este gráfico admite un solo valor: quite los demás valores o la leyenda.",
    visual_error_sparkline_group: "Un grupo de cálculo se aplica a estos minigráficos en su conjunto: aplíquelo a cada punto.",
    visual_error_measure: "La medida {0} contiene un error: {1}",
    visual_error_value: "{0} contiene un error: {1}",
    visual_error_too_large: "un resultado de tipo Moneda es demasiado grande o demasiado pequeño.",
    visual_error_by_zero: "un valor de tipo Moneda se divide por cero.",
};

const IT: Phrases = Phrases {
    title_by: "{v} per {c}",
    and: " e ",
    list_sep: ", ",
    blank: "(senza valore)",
    unseen_value: "(un valore che non puoi vedere)",
    total: "Totale complessivo",
    all: "Tutti",
    multiple_selections: "Più valori selezionati",
    select_all: "Seleziona tutti",
    search: "Ricerca",
    other: "Restanti",
    increase: "Crescita",
    decrease: "Calo",
    goal: "Traguardo",
    empty_visual: "Aggiungere campi perché questo oggetto visivo mostri dati",
    no_values: "Nessun valore da disegnare.",
    no_values_above_zero: "Nessun valore maggiore di zero da disegnare.",
    no_items: "Nessun elemento",
    no_room: "Spazio insufficiente per disegnare.",
    badge_preview: "calcolato in parte",
    badge_filters: "filtri ignorati",
    no_filters_applied: "Nessun filtro attivo",
    negatives_not_drawn: "Valori negativi non disegnati",
    first_rows_only: "Solo le prime righe",
    past_currency: "Oltre l'importo massimo di Power BI (922 bilioni): Power BI Desktop mostra qui un altro valore",
    note: "Nota",
    series_not_drawn: "Serie non disegnate",
    columns_not_drawn: "Colonne non disegnate",
    lacks_order: "Ordinamento richiesto non applicato",
    lacks_totals: "Totali non calcolati",
    lacks_shares: "Valori, non percentuali",
    lacks_items: "Elementi mancanti",
    lacks_sparklines: "Grafici sparkline incompleti",
    lacks_calculations: "Calcoli incompleti",
    lacks_highlight: "Evidenziazione incompleta",
    lacks_formatting: "Formattazione condizionale non applicata",
    lacks_text: "Testo incompleto",
    not_computed: "Non calcolato",
    infinity: "Infinito",
    open_in_desktop: "Apri con Power BI Desktop",
    year: "Anno",
    quarter: "Trimestre",
    month: "Mese",
    day: "Giorno",
    today: "Oggi",
    sum: "{0} (somma)",
    average: "{0} (media)",
    min: "{0} (minimo)",
    max: "{0} (massimo)",
    first: "{0} (primo)",
    last: "{0} (ultimo)",
    count: "{0} (numero)",
    distinct_count: "{0} (numero)",
    median: "{0} (mediana)",
    std_dev: "{0} (scarto quadratico medio)",
    variance: "{0} (varianza)",
    visual_error: "Questo oggetto visivo non può mostrare i suoi dati",
    visual_error_calculation: "Il calcolo visivo {0} contiene un errore.",
    visual_error_legend: "Con una legenda questo grafico accetta un solo valore: rimuovere gli altri valori o la legenda.",
    visual_error_sparkline_group: "Un gruppo di calcolo si applica a questi grafici sparkline nel loro insieme: applicarlo invece a ogni punto.",
    visual_error_measure: "La misura {0} contiene un errore: {1}",
    visual_error_value: "{0} contiene un errore: {1}",
    visual_error_too_large: "un risultato di tipo Valuta è troppo grande o troppo piccolo.",
    visual_error_by_zero: "un valore di tipo Valuta viene diviso per zero.",
};

const NL: Phrases = Phrases {
    title_by: "{v} per {c}",
    and: " en ",
    list_sep: ", ",
    blank: "(zonder waarde)",
    unseen_value: "(een waarde die u niet ziet)",
    total: "Eindtotaal",
    all: "Alles",
    multiple_selections: "Meer dan één gekozen",
    select_all: "Alles aanvinken",
    search: "Zoek",
    other: "Rest",
    increase: "Stijging",
    decrease: "Daling",
    goal: "Streefwaarde",
    empty_visual: "Voeg velden toe zodat deze visual gegevens toont",
    no_values: "Geen waarden om te tekenen.",
    no_values_above_zero: "Geen waarde boven nul om te tekenen.",
    no_items: "Geen item",
    no_room: "Niet genoeg ruimte om te tekenen.",
    badge_preview: "deels berekend",
    badge_filters: "filters genegeerd",
    no_filters_applied: "Geen filter actief",
    negatives_not_drawn: "Negatieve waarden niet getekend",
    first_rows_only: "Alleen de eerste rijen",
    past_currency: "Boven het grootste bedrag van Power BI (922 biljoen): Power BI Desktop toont hier een andere waarde",
    note: "Opmerking",
    series_not_drawn: "Niet-getekende reeksen",
    columns_not_drawn: "Niet-getekende kolommen",
    lacks_order: "Niet gesorteerd zoals gevraagd",
    lacks_totals: "Totalen niet berekend",
    lacks_shares: "Waarden, geen percentages",
    lacks_items: "Items ontbreken",
    lacks_sparklines: "Sparklines onvolledig",
    lacks_calculations: "Berekeningen onvolledig",
    lacks_highlight: "Markering onvolledig",
    lacks_formatting: "Voorwaardelijke opmaak niet toegepast",
    lacks_text: "Tekst onvolledig",
    not_computed: "Niet berekend",
    infinity: "Oneindig",
    open_in_desktop: "Met Power BI Desktop openen",
    year: "Jaar",
    quarter: "Kwartaal",
    month: "Maand",
    day: "Dag",
    today: "Vandaag",
    sum: "{0} (som)",
    average: "{0} (gemiddelde)",
    min: "{0} (minimum)",
    max: "{0} (maximum)",
    first: "{0} (eerste)",
    last: "{0} (laatste)",
    count: "{0} (aantal)",
    distinct_count: "{0} (aantal)",
    median: "{0} (mediaan)",
    std_dev: "{0} (standaarddeviatie)",
    variance: "{0} (variantie)",
    visual_error: "Deze visual kan de gegevens niet tonen",
    visual_error_calculation: "De visuele berekening {0} bevat een fout.",
    visual_error_legend: "Met een legenda toont deze grafiek maar één waarde: verwijder de andere waarden of de legenda.",
    visual_error_sparkline_group: "Een berekeningsgroep geldt voor deze sparklines als geheel: pas de groep in plaats daarvan toe op elk punt.",
    visual_error_measure: "De meting {0} bevat een fout: {1}",
    visual_error_value: "{0} bevat een fout: {1}",
    visual_error_too_large: "een valutaresultaat is te groot of te klein.",
    visual_error_by_zero: "een valutabedrag wordt door nul gedeeld.",
};

const PT: Phrases = Phrases {
    title_by: "{v} por {c}",
    and: " e ",
    list_sep: ", ",
    blank: "(sem valor)",
    unseen_value: "(um valor que não pode ver)",
    total: "Total geral",
    all: "Todos",
    multiple_selections: "Seleção múltipla",
    select_all: "Marcar todos",
    search: "Busca",
    other: "Restantes",
    increase: "Alta",
    decrease: "Queda",
    goal: "Alvo",
    empty_visual: "Adicione campos para que este visual mostre dados",
    no_values: "Nenhum valor a desenhar.",
    no_values_above_zero: "Nenhum valor acima de zero a desenhar.",
    no_items: "Nenhum item",
    no_room: "Sem espaço suficiente para desenhar.",
    badge_preview: "calculado em parte",
    badge_filters: "filtros ignorados",
    no_filters_applied: "Sem filtro ativo",
    negatives_not_drawn: "Valores negativos não desenhados",
    first_rows_only: "Apenas as primeiras linhas",
    past_currency: "Acima do maior valor que o Power BI comporta (922 trilhões): o Power BI Desktop mostra aqui outro valor",
    note: "Nota",
    series_not_drawn: "Séries não desenhadas",
    columns_not_drawn: "Colunas não desenhadas",
    lacks_order: "Sem a ordem solicitada",
    lacks_totals: "Totais não calculados",
    lacks_shares: "Valores, não percentuais",
    lacks_items: "Itens ausentes",
    lacks_sparklines: "Minigráficos incompletos",
    lacks_calculations: "Cálculos incompletos",
    lacks_highlight: "Realce incompleto",
    lacks_formatting: "Formatação condicional não aplicada",
    lacks_text: "Texto incompleto",
    not_computed: "Não calculado",
    infinity: "Infinito",
    open_in_desktop: "Abrir com o Power BI Desktop",
    year: "Ano",
    quarter: "Trimestre",
    month: "Mês",
    day: "Dia",
    today: "Hoje",
    sum: "{0} (soma)",
    average: "{0} (média)",
    min: "{0} (mínimo)",
    max: "{0} (máximo)",
    first: "{0} (primeiro)",
    last: "{0} (último)",
    count: "{0} (quantidade)",
    distinct_count: "{0} (quantidade)",
    median: "{0} (mediana)",
    std_dev: "{0} (desvio-padrão)",
    variance: "{0} (variância)",
    visual_error: "Este visual não pode mostrar seus dados",
    visual_error_calculation: "O cálculo visual {0} contém um erro.",
    visual_error_legend: "Com uma legenda, este gráfico aceita um único valor: remova os outros valores ou a legenda.",
    visual_error_sparkline_group: "Um grupo de cálculo se aplica a estes minigráficos como um todo: aplique-o a cada ponto.",
    visual_error_measure: "A medida {0} contém um erro: {1}",
    visual_error_value: "{0} contém um erro: {1}",
    visual_error_too_large: "um resultado do tipo Moeda é grande ou pequeno demais.",
    visual_error_by_zero: "um valor do tipo Moeda é dividido por zero.",
};

const JA: Phrases = Phrases {
    title_by: "{c}ごとの{v}",
    and: "と",
    list_sep: "、",
    blank: "(値なし)",
    unseen_value: "(表示できない値)",
    total: "総計",
    all: "全部",
    multiple_selections: "複数の値を選択中",
    select_all: "全部を選択",
    search: "探す",
    other: "残り",
    increase: "上昇",
    decrease: "下降",
    goal: "目標値",
    empty_visual: "フィールドを追加すると、このビジュアルにデータが表示されます",
    no_values: "描く値がありません。",
    no_values_above_zero: "描けるゼロより大きい値がありません。",
    no_items: "項目なし",
    no_room: "描画するには場所が足りません。",
    badge_preview: "一部のみ計算",
    badge_filters: "フィルター未適用",
    no_filters_applied: "有効なフィルターなし",
    negatives_not_drawn: "描画されない負の値",
    first_rows_only: "最初の行のみ",
    past_currency: "Power BI が保持できる最大の金額 (約 922 兆) を超えています: Power BI Desktop ではここに別の値が表示されます",
    note: "注意",
    series_not_drawn: "描かれていない系列",
    columns_not_drawn: "描かれていない列",
    lacks_order: "指定した並べ替えは未適用",
    lacks_totals: "合計は計算されていません",
    lacks_shares: "割合ではなく値を表示",
    lacks_items: "項目が不足しています",
    lacks_sparklines: "スパークラインが不完全です",
    lacks_calculations: "計算が不完全です",
    lacks_highlight: "強調表示が不完全です",
    lacks_formatting: "条件付き書式は適用されていません",
    lacks_text: "テキストが途中までです",
    not_computed: "未計算",
    infinity: "無限大",
    open_in_desktop: "Power BI Desktop で開く",
    year: "年",
    quarter: "四半期",
    month: "月",
    day: "日",
    today: "今日",
    sum: "{0} (合計)",
    average: "{0} (平均)",
    min: "{0} (最小)",
    max: "{0} (最大)",
    first: "{0} (最初)",
    last: "{0} (最後)",
    count: "{0} (件数)",
    distinct_count: "{0} (件数)",
    median: "{0} (中央値)",
    std_dev: "{0} (標準偏差)",
    variance: "{0} (分散)",
    visual_error: "このビジュアルはデータを表示できません",
    visual_error_calculation: "ビジュアル計算 {0} にエラーがあります。",
    visual_error_legend: "凡例がある場合、このグラフに表示できる値は 1 つです。ほかの値か凡例を削除してください。",
    visual_error_sparkline_group: "計算グループがこれらのスパークライン全体に適用されています。各点に適用してください。",
    visual_error_measure: "メジャー {0} にエラーがあります: {1}",
    visual_error_value: "{0} にエラーがあります: {1}",
    visual_error_too_large: "通貨型の結果が大きすぎるか小さすぎます。",
    visual_error_by_zero: "通貨型の値が 0 で除算されています。",
};

const ZH: Phrases = Phrases {
    title_by: "{v}（按{c}）",
    and: "和",
    list_sep: "、",
    blank: "(无值)",
    unseen_value: "(您看不到的值)",
    total: "合计",
    all: "所有",
    multiple_selections: "已选多个值",
    select_all: "选择全部",
    search: "查找",
    other: "其余",
    increase: "上升",
    decrease: "下降",
    goal: "目标值",
    empty_visual: "添加字段后，此视觉对象将显示数据",
    no_values: "没有可绘制的值。",
    no_values_above_zero: "没有可绘制的大于零的值。",
    no_items: "没有项",
    no_room: "空间不足，无法绘制。",
    badge_preview: "仅部分计算",
    badge_filters: "未应用筛选器",
    no_filters_applied: "没有生效的筛选器",
    negatives_not_drawn: "未绘制的负值",
    first_rows_only: "仅显示最前面的行",
    past_currency: "超出 Power BI 可容纳的最大金额（约 922 万亿）：Power BI Desktop 在此处显示其他值",
    note: "注意",
    series_not_drawn: "未绘制的系列",
    columns_not_drawn: "未绘制的列",
    lacks_order: "未按要求排序",
    lacks_totals: "总计未计算",
    lacks_shares: "显示的是值，而非百分比",
    lacks_items: "缺少部分项",
    lacks_sparklines: "迷你图不完整",
    lacks_calculations: "计算不完整",
    lacks_highlight: "突出显示不完整",
    lacks_formatting: "未应用条件格式",
    lacks_text: "文本不完整",
    not_computed: "未计算",
    infinity: "无穷大",
    open_in_desktop: "用 Power BI Desktop 打开",
    year: "年",
    quarter: "季度",
    month: "月",
    day: "日",
    today: "今天",
    sum: "{0}（求和）",
    average: "{0}（平均）",
    min: "{0}（最小）",
    max: "{0}（最大）",
    first: "{0}（首个）",
    last: "{0}（末个）",
    count: "{0}（计数）",
    distinct_count: "{0}（计数）",
    median: "{0}（中位数）",
    std_dev: "{0}（标准差）",
    variance: "{0}（方差）",
    visual_error: "此视觉对象无法显示其数据",
    visual_error_calculation: "视觉计算 {0} 有错误。",
    visual_error_legend: "有图例时，此图表只能显示一个值：请删除其他值或图例。",
    visual_error_sparkline_group: "计算组作用于这些迷你图的整体：请改为应用到每个点。",
    visual_error_measure: "度量值 {0} 有错误：{1}",
    visual_error_value: "{0} 有错误：{1}",
    visual_error_too_large: "货币类型的结果过大或过小。",
    visual_error_by_zero: "货币类型的值被零除。",
};

impl Lang {
    /// The table of primary language `p`; `rest`: the tag's other parts (a script, a region).
    fn of(p: &str, rest: &[&str]) -> Option<Self> {
        // Chinese in traditional characters has no table
        let traditional = |part: &&str| {
            ["hant", "tw", "hk", "mo"]
                .iter()
                .any(|t| part.eq_ignore_ascii_case(t))
        };
        Some(match p {
            "zh" if !rest.iter().any(traditional) => Self::Zh,
            "en" => Self::En,
            "fr" => Self::Fr,
            "de" => Self::De,
            "es" => Self::Es,
            "it" => Self::It,
            "nl" => Self::Nl,
            "pt" => Self::Pt,
            "ja" => Self::Ja,
            _ => return None,
        })
    }

    fn phrases(self) -> &'static Phrases {
        match self {
            Self::En => &EN,
            Self::Fr => &FR,
            Self::De => &DE,
            Self::Es => &ES,
            Self::It => &IT,
            Self::Nl => &NL,
            Self::Pt => &PT,
            Self::Ja => &JA,
            Self::Zh => &ZH,
        }
    }

    fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Fr => "fr",
            Self::De => "de",
            Self::Es => "es",
            Self::It => "it",
            Self::Nl => "nl",
            Self::Pt => "pt",
            Self::Ja => "ja",
            Self::Zh => "zh",
        }
    }
}

/// Primary languages with a phrase table.
pub const SUPPORTED_LANGUAGES: &[&str] = &["en", "fr", "de", "es", "it", "nl", "pt", "ja", "zh"];

/// The UI language of the generated visual text: a BCP 47 tag (`fr-FR`) and the phrase table it
/// selects. Languages without a table use English (`fallback`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiLanguage {
    tag: String,
    lang: Lang,
    fallback: bool,
    /// Somebody named it: it is not the language of a session nobody gave one.
    chosen: bool,
}

impl Default for UiLanguage {
    fn default() -> Self {
        Self {
            tag: "en-US".into(),
            lang: Lang::En,
            fallback: false,
            chosen: false,
        }
    }
}

impl UiLanguage {
    /// Parses a language tag (`fr`, `fr-FR`, `pt_BR`, case-insensitive). A well-formed tag of a
    /// language without a phrase table is accepted and uses English.
    pub fn parse(tag: &str) -> Result<Self, String> {
        let t = tag.trim();
        let bad = || {
            format!(
                "`{}` is not a language tag (e.g. en-US, fr-FR, de, ja-JP)",
                t.chars().take(40).collect::<String>()
            )
        };
        if t.is_empty() || t.len() > MAX_TAG {
            return Err(bad());
        }
        let parts: Vec<&str> = t.split(['-', '_']).collect();
        let primary = parts.first().copied().unwrap_or("");
        if !(2..=3).contains(&primary.len()) || !primary.chars().all(|c| c.is_ascii_alphabetic()) {
            return Err(bad());
        }
        let rest_ok = parts
            .iter()
            .skip(1)
            .all(|p| (1..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric()));
        if !rest_ok {
            return Err(bad());
        }
        let primary = primary.to_ascii_lowercase();
        let normalized: Vec<String> = std::iter::once(primary.clone())
            .chain(parts.iter().skip(1).map(|p| match p.len() {
                2 => p.to_ascii_uppercase(),
                4 => {
                    let mut s = p.to_ascii_lowercase();
                    if let Some(f) = s.get_mut(..1) {
                        f.make_ascii_uppercase();
                    }
                    s
                }
                _ => p.to_ascii_lowercase(),
            }))
            .collect();
        let (lang, fallback) = match Lang::of(&primary, parts.get(1..).unwrap_or_default()) {
            Some(l) => (l, false),
            None => (Lang::En, true),
        };
        Ok(Self {
            tag: normalized.join("-"),
            lang,
            fallback,
            chosen: true,
        })
    }

    /// This language where somebody chose it, else that of a document in culture `culture`, where BIcraft has its words.
    pub(crate) fn or_of(&self, culture: Option<&str>) -> Option<Self> {
        let of = || Self::parse(culture?).ok().filter(|l| !l.fallback);
        if self.chosen { None } else { of() }
    }

    /// What stands for a value a server's model roles hide (`role_values.rs`).
    pub(crate) fn unseen_value(&self) -> &'static str {
        self.lang.phrases().unseen_value
    }

    /// The normalized tag (`fr-FR`).
    pub fn tag(&self) -> &str {
        &self.tag
    }

    fn p(&self) -> &'static Phrases {
        self.lang.phrases()
    }

    /// What to say when the language asked for has no phrases, so that English is used.
    pub fn not_translated(&self) -> Option<String> {
        self.fallback.then(|| {
            format!(
                "`{}` is not a language BIcraft writes in ({}): automatic titles, (Blank) and Total are in English",
                self.tag,
                SUPPORTED_LANGUAGES.join(", ")
            )
        })
    }

    /// What a blank value is called: `(Blank)`, `(Vide)`…
    pub(crate) fn blank(&self) -> &'static str {
        self.p().blank
    }

    /// The snapshot's `ui` object: `{language, strings_language, fallback?, strings}`.
    pub(crate) fn snapshot_json(&self) -> Value {
        let p = self.p();
        let mut o = Map::new();
        o.insert("language".into(), json!(self.tag));
        o.insert("strings_language".into(), json!(self.lang.code()));
        if self.fallback {
            o.insert("fallback".into(), json!(true));
        }
        let whys = json!({
            "no_values": p.no_values,
            "no_values_above_zero": p.no_values_above_zero,
            "no_items": p.no_items,
            "no_room": p.no_room,
            "badge_preview": p.badge_preview,
            "badge_filters": p.badge_filters,
            "lacks_order": p.lacks_order,
            "lacks_totals": p.lacks_totals,
            "lacks_shares": p.lacks_shares,
            "lacks_items": p.lacks_items,
            "lacks_sparklines": p.lacks_sparklines,
            "lacks_calculations": p.lacks_calculations,
            "lacks_highlight": p.lacks_highlight,
            "lacks_formatting": p.lacks_formatting,
            "lacks_text": p.lacks_text,
            "not_computed": p.not_computed,
            "infinity": p.infinity,
            "visual_error": p.visual_error,
            "visual_error_calculation": p.visual_error_calculation,
            "visual_error_legend": p.visual_error_legend,
            "visual_error_sparkline_group": p.visual_error_sparkline_group,
            "visual_error_measure": p.visual_error_measure,
            "visual_error_value": p.visual_error_value,
            "visual_error_too_large": p.visual_error_too_large,
            "visual_error_by_zero": p.visual_error_by_zero,
        });
        let mut strings = json!({
            "title_by": p.title_by,
            "and": p.and,
            "list_separator": p.list_sep,
            "blank": p.blank,
            "total": p.total,
            "all": p.all,
            "multiple_selections": p.multiple_selections,
            "select_all": p.select_all,
            "search": p.search,
            "other": p.other,
            "increase": p.increase,
            "decrease": p.decrease,
            "goal": p.goal,
            "empty_visual": p.empty_visual,
            "no_filters_applied": p.no_filters_applied,
            "negatives_not_drawn": p.negatives_not_drawn,
            "first_rows_only": p.first_rows_only,
            "past_currency": p.past_currency,
            "note": p.note,
            "series_not_drawn": p.series_not_drawn,
            "columns_not_drawn": p.columns_not_drawn,
            "open_in_desktop": p.open_in_desktop,
            "year": p.year,
            "quarter": p.quarter,
            "month": p.month,
            "day": p.day,
            "today": p.today,
            "aggregations": {
                "sum": p.sum,
                "avg": p.average,
                "min": p.min,
                "max": p.max,
                "countnonnull": p.count,
                "count": p.distinct_count,
                "median": p.median,
                "standarddeviation": p.std_dev,
                "variance": p.variance,
            },
        });
        if let (Some(all), Value::Object(whys)) = (strings.as_object_mut(), whys) {
            all.extend(whys);
            let causes = bicraft_render::without::strings(self.lang.code());
            all.extend(causes.map(|(k, words)| (k.to_string(), json!(words))));
            let at = self.lang as usize;
            let controls = CONTROL_WORDS.iter();
            all.extend(controls.filter_map(|(k, words)| Some((k.to_string(), json!(words.get(at)?)))));
        }
        o.insert("strings".into(), strings);
        Value::Object(o)
    }

    /// The implicit-measure name Desktop shows for `function` over `column` (`Sum of Amount`), a
    /// text column's `Min` and `Max` as its first and last (`First Category`); `None` for an
    /// unknown aggregation.
    pub(crate) fn aggregation(&self, function: &str, column: &str, text: bool) -> Option<String> {
        let p = self.p();
        let template = match function.to_ascii_lowercase().as_str() {
            "sum" => p.sum,
            "avg" | "average" => p.average,
            "min" if text => p.first,
            "max" if text => p.last,
            "min" => p.min,
            "max" => p.max,
            "countnonnull" => p.count,
            "count" | "distinctcount" => p.distinct_count,
            "median" => p.median,
            "standarddeviation" | "stdev" | "stddev" => p.std_dev,
            "variance" | "var" => p.variance,
            _ => return None,
        };
        Some(template.replace("{0}", column))
    }

    /// Joins names like Desktop: "A and B", "A, B and C".
    pub(crate) fn join_and(&self, names: &[String]) -> String {
        let p = self.p();
        match names.split_last() {
            None => String::new(),
            Some((last, [])) => last.clone(),
            Some((last, rest)) => format!("{}{}{last}", rest.join(p.list_sep), p.and),
        }
    }

    /// Desktop's title for a visual without one: `values by categories`, or the categories alone
    /// (comma-separated) when there are no values. Empty when the visual binds nothing.
    #[cfg(test)]
    pub(crate) fn auto_title(&self, values: &[String], categories: &[String]) -> String {
        self.auto_title_with(values, categories, TITLE_VALUES)
    }

    /// [`Self::auto_title`] naming at most `max_values` values (a gauge names its value, minimum,
    /// maximum and target: four) and every category: each level an axis shows ("Total by Year, Quarter
    /// and Month", docs/formats/drill-desktop.md).
    fn auto_title_with(&self, values: &[String], categories: &[String], max_values: usize) -> String {
        let vals: Vec<String> = values.iter().take(max_values).cloned().collect();
        let t = if vals.is_empty() {
            categories.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
        } else if categories.is_empty() {
            self.join_and(&vals)
        } else {
            self.p()
                .title_by
                .replace("{v}", &self.join_and(&vals))
                .replace("{c}", &self.join_and(categories))
        };
        cap(&t)
    }
}

fn cap(s: &str) -> String {
    s.chars().take(MAX_LABEL).collect()
}

/// Role classes for the auto title, like the viewer's `roleClass`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RoleClass {
    Value,
    Category,
    Other,
}

fn role_class(role: &str) -> RoleClass {
    let r: String = role
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '_')
        .flat_map(char::to_lowercase)
        .collect();
    match r.as_str() {
        "category" | "axis" | "row" | "rows" | "group" | "details" | "location" | "xaxis" | "columns"
        | "column" | "legend" | "series" => RoleClass::Category,
        "y" | "y2" | "value" | "values" | "size" | "indicator" | "data" | "measure" | "measures"
        | "field" | "fields" | "linevalues" | "secondaryy" | "minvalue" | "maxvalue" | "targetvalue"
        | "goal" => RoleClass::Value,
        // a KPI's trend axis: "Total and Goal by Month"; a waterfall's breakdown after its
        // category, "Total by Region and Category" (Power BI Desktop 2.161.732.0)
        "trendline" | "breakdown" => RoleClass::Category,
        _ => RoleClass::Other,
    }
}

/// Order of a value role in an auto title: the value first, then a gauge's minimum, maximum and
/// target (a KPI's goal).
fn value_rank(role: &str) -> u8 {
    match role.to_ascii_lowercase().as_str() {
        "minvalue" => 1,
        "maxvalue" => 2,
        "targetvalue" | "goal" => 3,
        _ => 0,
    }
}

/// Order of a scatter chart's measure roles in its auto title: X, then Y, then the size.
fn scatter_rank(role: &str) -> Option<u8> {
    match role.to_ascii_lowercase().as_str() {
        "x" => Some(0),
        "y" => Some(1),
        "size" => Some(2),
        _ => None,
    }
}

/// The name each field of the visual is renamed to (its projection's `displayName`), in
/// `Visual::fields` order.
fn projection_names(v: &Visual) -> Vec<Option<String>> {
    v.fields
        .iter()
        .map(|b| b.display_name.as_deref().filter(|s| !s.is_empty()).map(cap))
        .collect()
}

/// The level name of a hierarchy-level field (`{"HierarchyLevel": {…, "Level": "Year"}}`).
fn hierarchy_level(raw: &Value) -> Option<String> {
    raw.get("HierarchyLevel")?.get("Level")?.as_str().map(cap)
}

/// Whether a table's column holds text, for the implicit-measure names of its aggregations.
pub(crate) type TextColumn<'a> = &'a dyn Fn(&str, &str) -> bool;

/// The caption of a bound field: the visual's rename, else the measure / column name, the
/// implicit-measure name for an aggregation, or a hierarchy level's name.
fn field_label(
    lang: &UiLanguage,
    f: &FieldRef,
    rename: Option<&String>,
    text: TextColumn<'_>,
) -> Option<String> {
    if let Some(r) = rename {
        return Some(r.clone());
    }
    match f {
        FieldRef::Column { column, .. } => Some(cap(column)),
        FieldRef::Measure { measure, .. } => Some(cap(measure)),
        FieldRef::Aggregation {
            table,
            column,
            function,
        } => Some(cap(&lang
            .aggregation(function, column, text(table, column))
            .unwrap_or_else(|| format!("{function}({column})")))),
        FieldRef::Other { raw } => hierarchy_level(raw)
            // Desktop's Group data field: its group column's name
            .or_else(|| bicraft_report::query::group_ref(raw).map(|(_, c)| cap(&c)))
            .or_else(|| bicraft_report::query::visual_calc(f).map(|c| c.name))
            .or_else(|| {
                // a sparkline: "Sum of Amount by Date", in the UI language
                let s = bicraft_report::query::sparkline(f)?;
                let y = field_label(lang, &s.measure, None, text)?;
                let x: Vec<String> = s
                    .groupings
                    .iter()
                    .filter_map(|g| field_label(lang, g, None, text))
                    .collect();
                Some(lang.auto_title_with(&[y], &x, 1))
            }),
    }
}

/// The localized label of every field (`None` when unknown), in `Visual::fields` order.
pub(crate) fn field_labels(lang: &UiLanguage, v: &Visual, text: TextColumn<'_>) -> Vec<Option<String>> {
    let renames = projection_names(v);
    v.fields
        .iter()
        .enumerate()
        .map(|(i, b)| field_label(lang, &b.field, renames.get(i).and_then(Option::as_ref), text))
        .collect()
}

/// The visual's auto title from its labels (`None` when it binds nothing titled).
pub(crate) fn visual_auto_title(lang: &UiLanguage, v: &Visual, labels: &[Option<String>]) -> Option<String> {
    if let Some(b) = v.visual_type.as_deref().and_then(crate::builtin_visuals::find) {
        return bicraft_visual_title(lang, v, labels, &b.roles());
    }
    let mut values = Vec::new();
    let mut cats = Vec::new();
    // a scatter chart names its X, Y and size measures in that order ("Units, Total and Margin %
    // by Region", Power BI Desktop 2.161.732.0)
    let scatter = v.visual_type.as_deref() == Some("scatterChart");
    for (b, l) in v.fields.iter().zip(labels).take(40) {
        let Some(l) = l else { continue };
        // a sparkline's label already names its measure and axis
        if bicraft_report::query::sparkline(&b.field).is_some() {
            continue;
        }
        if scatter && let Some(rank) = scatter_rank(&b.role) {
            values.push((rank, l.clone()));
            continue;
        }
        match role_class(&b.role) {
            RoleClass::Value => values.push((value_rank(&b.role), l.clone())),
            RoleClass::Category => cats.push(l.clone()),
            RoleClass::Other => {}
        }
    }
    // Desktop names a gauge's value, minimum, maximum and target in that order ("Total, Low,
    // High and Goal"), and a KPI's indicator before its goal ("Total and Goal by Month").
    values.sort_by_key(|(rank, _)| *rank);
    let values: Vec<String> = values.into_iter().map(|(_, l)| l).collect();
    let max_values = if v.visual_type.as_deref() == Some("gauge") {
        TITLE_VALUES + 1
    } else {
        TITLE_VALUES
    };
    let t = lang.auto_title_with(&values, &cats, max_values);
    (!t.is_empty()).then_some(t)
}

/// The auto title of one of BIcraft's visuals (`crate::builtin_visuals`), as Power BI Desktop
/// 2.159.1231.0 titles them (2026-11-24): the fields of its measure roles by those of its grouping
/// roles, each list in the order of the visual's roles ("Total and Goal by Dept", "Total by Id,
/// Parent and Name"), or the grouping fields alone ("Id and Skill").
fn bicraft_visual_title(
    lang: &UiLanguage,
    v: &Visual,
    labels: &[Option<String>],
    roles: &[(&'static str, bicraft_visuals::RoleKind, usize)],
) -> Option<String> {
    let mut values = Vec::new();
    let mut cats = Vec::new();
    for (i, (b, l)) in v.fields.iter().zip(labels).enumerate().take(40) {
        let Some(l) = l else { continue };
        let Some(at) = roles.iter().position(|r| r.0.eq_ignore_ascii_case(&b.role)) else {
            continue;
        };
        match roles.get(at).map(|r| r.1) {
            Some(bicraft_visuals::RoleKind::Grouping) => cats.push((at, i, l.clone())),
            _ => values.push((at, i, l.clone())),
        }
    }
    values.sort();
    cats.sort();
    // every measure field, not the first three (Desktop 2.160.1151.0, 2026-12-01: a Gauge / KPI+
    // of six measures is titled with all six)
    let values: Vec<String> = values.into_iter().map(|x| x.2).collect();
    let cats: Vec<String> = cats.into_iter().map(|x| x.2).collect();
    let t = if values.is_empty() {
        lang.join_and(&cats)
    } else if cats.is_empty() {
        lang.join_and(&values)
    } else {
        lang.p()
            .title_by
            .replace("{v}", &lang.join_and(&values))
            .replace("{c}", &lang.join_and(&cats))
    };
    let t = cap(&t);
    (!t.is_empty()).then_some(t)
}

/// `{ui_language: "fr-FR"}` → the language (`Ok(None)` when absent).
pub(crate) fn param(p: &Value) -> Result<Option<UiLanguage>, String> {
    match p.get("ui_language") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => UiLanguage::parse(s).map(Some),
        Some(_) => Err("`ui_language` must be a language tag string (e.g. \"fr-FR\")".into()),
    }
}

/// `view.set_language {ui_language}`: the language of the generated visual text in the viewer
/// snapshot and `report.render`.
pub(crate) fn view_set_language(s: &mut crate::Session, p: &Value) -> Result<Value, String> {
    crate::params::allow(p, &["ui_language"])?;
    let lang = param(p)?.ok_or("`ui_language` is required (e.g. \"fr-FR\")")?;
    let previous = std::mem::replace(&mut s.ui_language, lang);
    Ok(json!({
        "ui_language": s.ui_language.tag(),
        "previous": previous.tag(),
        "strings_language": s.ui_language.lang.code(),
        "fallback": s.ui_language.fallback,
        "supported": SUPPORTED_LANGUAGES,
    }))
}

#[cfg(test)]
#[path = "ui_lang_tests.rs"]
mod tests;
