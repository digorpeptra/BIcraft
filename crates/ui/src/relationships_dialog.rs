//! Modeling › Manage relationships (Power BI Desktop's dialog, as Microsoft Learn's "Create and
//! manage relationships in Power BI Desktop" describes it): the list of the model's relationships
//! with their active check box, from and to columns, cardinality and cross filter direction;
//! New, Autodetect, Edit and Delete. Its headers sort it, two lists keep one cardinality or one
//! direction, and a row's menu holds Edit, Make active or inactive and Delete (view state, but
//! for the menu's commands). The Create / Edit relationship window picks a table for each
//! end, shows a preview of its first rows (`table.rows`, the Data view's read) and takes the column
//! from a click on the preview's header; cardinality, cross filter direction, "Make this
//! relationship active", "Assume referential integrity" and "Apply security filter in both
//! directions" below. Each change runs `relationship.add` / `relationship.set` with `check: true`
//! (nothing changes): the review's errors and warnings show at once, and a change of columns takes
//! the cardinality, direction and activity the data suggests. OK runs the same command without
//! `check` (one undo step).
//!
//! Every button runs an engine command: `relationship.list` (the list, read again at each new
//! snapshot revision), `relationship.add`, `relationship.set`, `relationship.remove`,
//! `relationship.autodetect` (its own dialog, [`crate::autodetect`]).

use egui::{RichText, Ui};
use serde_json::{Map, Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::Then;
use crate::i18n::Lang;
use crate::theme::{self, Tokens};
use crate::widgets::{self, Why};

/// Rows each preview shows.
const PREVIEW_ROWS: usize = 5;
/// Most relationships the list shows.
const MAX_LISTED: usize = 2_000;
/// Characters of a preview cell.
const CELL_CHARS: usize = 24;

/// What an answer is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// `relationship.list`.
    List,
    /// `table.rows` of the table picked for end `side` (0 or 1).
    Preview { side: usize, table: String },
    /// A review (`check: true`), by its sequence number.
    Check(u64),
    /// OK (`relationship.add` / `relationship.set`).
    Apply,
    /// A row's Active box or Delete.
    Change,
}

/// One relationship of the list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub from_table: String,
    pub from_column: String,
    pub to_table: String,
    pub to_column: String,
    pub active: bool,
    pub from_card: String,
    pub to_card: String,
    pub both: bool,
    pub security_both: bool,
    pub rely: bool,
}

impl Row {
    /// How the `relationship.*` commands name it.
    fn reference(&self) -> Value {
        if self.name.is_empty() {
            json!({
                "from": format!("{}[{}]", self.from_table, self.from_column),
                "to": format!("{}[{}]", self.to_table, self.to_column),
            })
        } else {
            json!({"name": self.name})
        }
    }
    fn card(&self) -> Card {
        match (self.from_card.as_str(), self.to_card.as_str()) {
            ("one", "one") => Card::OneToOne,
            ("many", "many") => Card::ManyToMany,
            ("one", "many") => Card::OneToMany,
            _ => Card::ManyToOne,
        }
    }
}

/// The Manage relationships list while it is open.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Manage {
    /// `None` while the list is read.
    pub rows: Option<Vec<Row>>,
    /// The model's relationships, those past the ones listed too.
    pub total: usize,
    /// The selected row.
    pub sel: Option<usize>,
    /// The snapshot revision the list was read at.
    pub rev: Option<u64>,
    pub error: Option<String>,
    /// Only the relationships of this cardinality.
    pub card: Option<Card>,
    /// Only those that filter both ways (`true`) or one way.
    pub both: Option<bool>,
    /// The column the list is sorted by, and whether from the last to the first; `None`: the
    /// model's order.
    pub sort: Option<(Head, bool)>,
}

impl Manage {
    /// Whether the filters keep `r`.
    fn keeps(&self, r: &Row) -> bool {
        self.card.is_none_or(|c| c == r.card()) && self.both.is_none_or(|b| b == r.both)
    }

    /// The rows shown, by their index in `rows`: those the filters keep, sorted.
    fn shown(&self, rows: &[Row]) -> Vec<usize> {
        let mut v: Vec<(usize, &Row)> = rows.iter().enumerate().filter(|(_, r)| self.keeps(r)).collect();
        if let Some((head, desc)) = self.sort {
            v.sort_by_cached_key(|(_, r)| head.key(r));
            if desc {
                v.reverse();
            }
        }
        v.into_iter().map(|(i, _)| i).collect()
    }

    /// A click on a header: its column from the first to the last, then from the last, then the
    /// model's order.
    fn sort_by(&mut self, head: Head) {
        self.sort = match self.sort {
            Some((h, false)) if h == head => Some((head, true)),
            Some((h, true)) if h == head => None,
            _ => Some((head, false)),
        };
    }
}

/// The list's columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Head {
    Active,
    From,
    To,
    Card,
    Direction,
}

impl Head {
    const ALL: [Head; 5] = [Head::Active, Head::From, Head::To, Head::Card, Head::Direction];

    fn label(self, l: Lang) -> &'static str {
        match self {
            Head::Active => l.t("Active", "Active"),
            Head::From => l.t("From: Table (Column)", "De : Table (Colonne)"),
            Head::To => l.t("To: Table (Column)", "Vers : Table (Colonne)"),
            Head::Card => l.t("Cardinality", "Cardinalité"),
            Head::Direction => l.t("Cross filter", "Filtrage croisé"),
        }
    }

    /// What the rows are sorted by: the active ones first, names ignoring case, the
    /// cardinalities in the order the list of them has.
    fn key(self, r: &Row) -> (usize, String, String) {
        let name = |t: &str, c: &str| (0, t.to_lowercase(), c.to_lowercase());
        let rank = |n: usize| (n, String::new(), String::new());
        match self {
            Head::Active => rank(usize::from(!r.active)),
            Head::From => name(&r.from_table, &r.from_column),
            Head::To => name(&r.to_table, &r.to_column),
            Head::Card => rank(Card::ALL.iter().position(|c| *c == r.card()).unwrap_or(0)),
            Head::Direction => rank(usize::from(r.both)),
        }
    }
}

/// The cardinality picker's four choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Card {
    #[default]
    ManyToOne,
    OneToOne,
    OneToMany,
    ManyToMany,
}

impl Card {
    const ALL: [Card; 4] = [Card::ManyToOne, Card::OneToOne, Card::OneToMany, Card::ManyToMany];
    fn label(self, l: Lang) -> &'static str {
        match self {
            Card::ManyToOne => l.t("Many to one (*:1)", "Plusieurs à un (*:1)"),
            Card::OneToOne => l.t("One to one (1:1)", "Un à un (1:1)"),
            Card::OneToMany => l.t("One to many (1:*)", "Un à plusieurs (1:*)"),
            Card::ManyToMany => l.t("Many to many (*:*)", "Plusieurs à plusieurs (*:*)"),
        }
    }
    fn of(code: &str) -> Option<Card> {
        match code {
            "many_to_one" => Some(Card::ManyToOne),
            "one_to_one" => Some(Card::OneToOne),
            "one_to_many" => Some(Card::OneToMany),
            "many_to_many" => Some(Card::ManyToMany),
            _ => None,
        }
    }
}

/// One end's table, column and preview.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Side {
    pub table: String,
    pub column: Option<String>,
    /// The table the preview was asked for.
    pub asked: String,
    /// The preview's rows by column name order of `columns` (`None` while read).
    pub preview: Option<Preview>,
}

/// A table's first rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Preview {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// Why there is no preview (DirectQuery, no data).
    pub note: Option<String>,
}

/// The review of the relationship as it stands.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Verdict {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

/// The Create / Edit relationship window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Editor {
    /// The relationship edited (`None`: a new one).
    pub old: Option<Row>,
    pub sides: [Side; 2],
    pub card: Card,
    /// Cross filter in both directions.
    pub both: bool,
    /// Many to many in one direction: the first table filters the second (else the reverse).
    pub first_filters: bool,
    pub active: bool,
    /// A new relationship's activity is the engine's (active when it can be) until the box is
    /// clicked: `active` is then left out of the calls.
    pub active_auto: bool,
    pub rely: bool,
    pub security_both: bool,
    /// The last review asked, its sequence number and whether its suggestion is taken.
    pub asked: String,
    pub seq: u64,
    pub adopt: bool,
    pub verdict: Option<Verdict>,
    pub error: Option<String>,
}

impl Editor {
    fn new_one() -> Self {
        Self {
            active: true,
            active_auto: true,
            ..Self::default()
        }
    }

    fn of(r: &Row) -> Self {
        let side = |t: &str, c: &str| Side {
            table: t.to_string(),
            column: Some(c.to_string()),
            ..Side::default()
        };
        Self {
            old: Some(r.clone()),
            sides: [
                side(&r.from_table, &r.from_column),
                side(&r.to_table, &r.to_column),
            ],
            card: r.card(),
            both: r.both,
            active: r.active,
            rely: r.rely,
            security_both: r.security_both,
            ..Self::default()
        }
    }

    /// The ends as the commands take them: the "many" side first (one-to-many swaps them).
    fn ends(&self) -> Option<(String, String, &'static str, &'static str)> {
        let refs: Vec<String> = self
            .sides
            .iter()
            .map(|s| s.column.as_ref().map(|c| format!("{}[{c}]", s.table)))
            .collect::<Option<Vec<_>>>()?;
        let (a, b) = (refs.first()?.clone(), refs.get(1)?.clone());
        Some(match self.card {
            Card::ManyToOne => (a, b, "many", "one"),
            Card::OneToMany => (b, a, "many", "one"),
            Card::OneToOne => (a, b, "one", "one"),
            // the "to" end filters the "from" end
            Card::ManyToMany if self.first_filters => (b, a, "many", "many"),
            Card::ManyToMany => (a, b, "many", "many"),
        })
    }

    /// Who filters whom in one direction: the "one" side the "many" side.
    fn one_way(&self, first_filters: bool, l: Lang) -> String {
        let name = |i: usize| self.sides.get(i).map_or("", |s| s.table.as_str());
        let (filters, filtered) = if first_filters { (0, 1) } else { (1, 0) };
        let (a, b) = (name(filters), name(filtered));
        if a.is_empty() || b.is_empty() {
            return l.t("Single", "Unique").to_string();
        }
        let (a, b) = (crate::app::clip(a, 40), crate::app::clip(b, 40));
        crate::tr!(l, "Single: {a} filters {b}", "Unique : {a} filtre {b}", a, b)
    }

    /// The directions offered, each with `both` and `first_filters`.
    fn directions(&self, l: Lang) -> Vec<(String, bool, bool)> {
        let ways: &[bool] = match self.card {
            Card::ManyToMany => &[true, false],
            Card::OneToMany => &[true],
            _ => &[false],
        };
        let one = ways.iter().map(|w| (self.one_way(*w, l), false, *w));
        let both = (l.t("Both", "Les deux").to_string(), true, self.first_filters);
        one.chain([both]).collect()
    }

    /// The command and parameters OK runs (`check` adds `check: true`).
    pub fn call(&self, check: bool) -> Option<Call> {
        let (from, to, fc, tc) = self.ends()?;
        let both = self.both || self.card == Card::OneToOne;
        let mut p = Map::new();
        let id = match &self.old {
            None => {
                p.insert("from".into(), json!(from));
                p.insert("to".into(), json!(to));
                if self.security_both && both {
                    p.insert("security_filtering".into(), json!("both"));
                }
                if self.rely {
                    p.insert("assume_referential_integrity".into(), json!(true));
                }
                "relationship.add"
            }
            Some(old) => {
                if let Value::Object(r) = old.reference() {
                    p.extend(r);
                }
                p.insert("new_from".into(), json!(from));
                p.insert("new_to".into(), json!(to));
                let sec = self.security_both && both;
                if sec != old.security_both {
                    p.insert(
                        "security_filtering".into(),
                        json!(if sec { "both" } else { "single" }),
                    );
                }
                if self.rely != old.rely {
                    p.insert("assume_referential_integrity".into(), json!(self.rely));
                }
                "relationship.set"
            }
        };
        p.insert("from_cardinality".into(), json!(fc));
        p.insert("to_cardinality".into(), json!(tc));
        p.insert("cross_filter".into(), json!(if both { "both" } else { "single" }));
        if !(self.old.is_none() && self.active_auto) {
            p.insert("active".into(), json!(self.active));
        }
        if check {
            p.insert("check".into(), json!(true));
        }
        Some(Call {
            id,
            params: Value::Object(p),
        })
    }
}

fn text(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn row_of(v: &Value) -> Row {
    let lower = |k: &str| text(v, k).to_ascii_lowercase();
    Row {
        name: text(v, "name"),
        from_table: text(v, "from_table"),
        from_column: text(v, "from_column"),
        to_table: text(v, "to_table"),
        to_column: text(v, "to_column"),
        active: v.get("is_active").and_then(Value::as_bool) != Some(false),
        from_card: lower("from_cardinality"),
        to_card: lower("to_cardinality"),
        both: lower("cross_filter") == "both",
        security_both: lower("security_filtering_behavior") == "bothdirections",
        rely: v.get("rely_on_referential_integrity").and_then(Value::as_bool) == Some(true),
    }
}

/// The snapshot's model.
fn model(app: &App) -> Option<&Value> {
    app.loaded.as_ref().and_then(|l| l.snap.get("model"))
}

fn revision(app: &App) -> Option<u64> {
    app.loaded
        .as_ref()
        .and_then(|l| l.snap.get("revision").and_then(Value::as_u64))
}

/// The model's tables: (name, columns, queried live).
fn tables(app: &App) -> Vec<(String, Vec<String>, bool)> {
    let Some(ts) = model(app).and_then(|m| m.get("tables")).and_then(Value::as_array) else {
        return Vec::new();
    };
    ts.iter()
        .filter_map(|t| {
            let name = t.get("name").and_then(Value::as_str)?.to_string();
            let columns = t
                .get("columns")
                .and_then(Value::as_array)
                .map(|cs| {
                    cs.iter()
                        .filter_map(|c| c.get("name").and_then(Value::as_str))
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let live = matches!(
                t.get("storage_mode").and_then(Value::as_str),
                Some("directQuery" | "dual")
            );
            Some((name, columns, live))
        })
        .collect()
}

/// Manage relationships, New relationship and Edit relationship without the values to write open
/// the dialogs.
pub fn intercept(app: &mut App, id: &str, params: &Value) -> bool {
    let given = |k: &str| params.get(k).is_some_and(|v| !v.is_null() && v != "");
    match id {
        "relationship.list" if !given("table") => {
            open(app);
            true
        }
        "relationship.add" if !(given("from") && given("to")) => {
            app.cmd.rel_edit = Some(Editor::new_one());
            true
        }
        "relationship.set" => {
            const CHANGES: [&str; 10] = [
                "new_name",
                "new_from",
                "new_to",
                "active",
                "cross_filter",
                "from_cardinality",
                "to_cardinality",
                "security_filtering",
                "assume_referential_integrity",
                "check",
            ];
            if CHANGES.iter().any(|k| given(k)) {
                return false;
            }
            edit(app, params);
            true
        }
        _ => false,
    }
}

/// Opens the Manage relationships list.
pub fn open(app: &mut App) {
    app.cmd.rels = Some(Manage::default());
    list(app);
}

fn list(app: &mut App) {
    let rev = revision(app);
    if let Some(m) = app.cmd.rels.as_mut() {
        m.rev = rev;
    }
    app.run(
        Call {
            id: "relationship.list",
            params: json!({}),
        },
        Then::Rels(Step::List),
    );
}

/// Opens the New relationship window with a column (table, name) picked at each end: its review
/// says why they do not relate as they are and suggests the cardinality.
pub fn open_new(app: &mut App, ends: [(String, String); 2]) {
    let looked_up = |t: &str| {
        let rels = model(app).and_then(|m| m.get("relationships"));
        let mut rels = rels.and_then(Value::as_array).into_iter().flatten();
        rels.any(|r| text(r, "to_table").eq_ignore_ascii_case(t))
    };
    // many to many: a table that already filters another (products) filters one that does not (targets)
    let [first, second] = [&ends[0].0, &ends[1].0].map(|t| looked_up(t));
    app.cmd.rel_edit = Some(Editor {
        first_filters: first && !second,
        sides: ends.map(|(table, column)| Side {
            table,
            column: Some(column),
            ..Side::default()
        }),
        adopt: true,
        ..Editor::new_one()
    });
}

/// Opens the Edit relationship window on the relationship `r` names (`{name}` or `{from, to}`),
/// as a double click on a relationship line does. Unknown: the Manage list opens instead.
pub fn edit(app: &mut App, r: &Value) {
    let Some(rels) = model(app)
        .and_then(|m| m.get("relationships"))
        .and_then(Value::as_array)
    else {
        open(app);
        return;
    };
    let name = text(r, "name");
    let (from, to) = (text(r, "from"), text(r, "to"));
    let found = rels.iter().find(|x| {
        if name.is_empty() {
            format!("{}[{}]", text(x, "from_table"), text(x, "from_column")) == from
                && format!("{}[{}]", text(x, "to_table"), text(x, "to_column")) == to
        } else {
            text(x, "name") == name
        }
    });
    match found {
        Some(x) => {
            // the snapshot names the flags as the list does
            let mut row = row_of(x);
            row.active = x.get("active").and_then(Value::as_bool) != Some(false);
            row.security_both = text(x, "security_filtering").eq_ignore_ascii_case("both");
            row.both = text(x, "cross_filter") == "both";
            row.rely = x.get("assume_referential_integrity").and_then(Value::as_bool) == Some(true);
            app.cmd.rel_edit = Some(Editor::of(&row));
        }
        None => open(app),
    }
}

/// The answers of the dialogs' commands.
pub fn answer(app: &mut App, step: Step, r: Result<Value, String>) {
    let l = app.lang;
    match step {
        Step::List => {
            let Some(m) = app.cmd.rels.as_mut() else {
                return;
            };
            match r {
                Ok(v) => {
                    let rows: Vec<Row> = v
                        .get("relationships")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .take(MAX_LISTED)
                        .map(row_of)
                        .collect();
                    if m.sel.is_some_and(|i| i >= rows.len()) {
                        m.sel = None;
                    }
                    let total = v.get("count").and_then(Value::as_u64).unwrap_or(0);
                    m.total = usize::try_from(total).unwrap_or(usize::MAX).max(rows.len());
                    m.rows = Some(rows);
                }
                Err(e) => {
                    m.error = Some(crate::app::clip(&e, 600));
                    m.rows.get_or_insert_with(Vec::new);
                }
            }
        }
        Step::Change => {
            if let Err(e) = r {
                match app.cmd.rels.as_mut() {
                    Some(m) => m.error = Some(crate::app::clip(&e, 600)),
                    None => app.error = Some(e),
                }
            }
        }
        Step::Preview { side, table } => {
            let Some(s) = app.cmd.rel_edit.as_mut().and_then(|e| e.sides.get_mut(side)) else {
                return;
            };
            if s.asked != table {
                return;
            }
            s.preview = Some(match r {
                Ok(v) => preview_of(&v, l),
                Err(e) => Preview {
                    note: Some(crate::app::clip(&e, 200)),
                    ..Preview::default()
                },
            });
        }
        Step::Check(seq) => {
            let Some(e) = app.cmd.rel_edit.as_mut() else {
                return;
            };
            if seq != e.seq {
                return;
            }
            match r {
                Ok(v) => {
                    let msgs = |k: &str| -> Vec<String> {
                        v.get(k)
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .map(|f| {
                                crate::app::clip(&crate::engine_words::said(l, &text(f, "message")), 400)
                            })
                            .collect()
                    };
                    if std::mem::take(&mut e.adopt) {
                        if let Some(c) = v
                            .pointer("/suggested/cardinality")
                            .and_then(Value::as_str)
                            .and_then(Card::of)
                        {
                            e.card = c;
                        }
                        if let Some(c) = v.pointer("/suggested/cross_filter").and_then(Value::as_str) {
                            e.both = c == "both";
                        }
                        if let Some(a) = v.get("can_be_active").and_then(Value::as_bool)
                            && !e.active_auto
                        {
                            e.active = a;
                        }
                    }
                    if e.active_auto
                        && let Some(a) = v.get("active").and_then(Value::as_bool)
                    {
                        e.active = a;
                    }
                    e.verdict = Some(Verdict {
                        errors: msgs("errors"),
                        warnings: msgs("warnings"),
                    });
                }
                Err(err) => {
                    e.verdict = Some(Verdict {
                        errors: vec![crate::app::clip(&err, 400)],
                        warnings: Vec::new(),
                    })
                }
            }
        }
        Step::Apply => match r {
            Ok(_) => {
                app.cmd.rel_edit = None;
                app.status = l.t("Relationship saved", "Relation enregistrée").to_string();
            }
            Err(err) => {
                if let Some(e) = app.cmd.rel_edit.as_mut() {
                    e.error = Some(crate::app::clip(&err, 600));
                } else {
                    app.error = Some(err);
                }
            }
        },
    }
}

fn cell(v: &Value) -> String {
    let s = match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    if s.chars().count() > CELL_CHARS {
        let mut t: String = s.chars().take(CELL_CHARS.saturating_sub(1)).collect();
        t.push('…');
        t
    } else {
        s
    }
}

fn preview_of(v: &Value, l: Lang) -> Preview {
    let columns: Vec<String> = v
        .get("columns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|c| text(c, "name"))
        .collect();
    let rows: Vec<Vec<String>> = v
        .get("rows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(PREVIEW_ROWS)
        .map(|r| {
            r.as_array()
                .map(|r| r.iter().map(cell).collect())
                .unwrap_or_default()
        })
        .collect();
    let note = (v.get("available") == Some(&Value::Bool(false))).then(|| {
        let why = text(v, "reason");
        if why.is_empty() {
            l.t(
                "No preview: the session holds no rows of this table.",
                "Pas d'aperçu : la session ne contient aucune ligne de cette table.",
            )
            .to_string()
        } else {
            crate::app::clip(&why, 200)
        }
    });
    Preview { columns, rows, note }
}

/// Draws the open dialogs, reads the list again at a new revision, asks the previews and the
/// reviews the window needs.
pub fn show(app: &mut App, ctx: &egui::Context) {
    if app.cmd.rels.is_none() && app.cmd.rel_edit.is_none() {
        return;
    }
    let l = app.lang;
    let all = tables(app);
    // the list follows every change (its own, Autodetect's, undo)
    if app.cmd.rels.as_ref().is_some_and(|m| m.rev != revision(app)) {
        list(app);
    }
    let mut calls: Vec<(Call, Step)> = Vec::new();
    if let Some(mut m) = app.cmd.rels.take() {
        let mut open = true;
        let mut close = false;
        let mut new = false;
        let mut autodetect = false;
        let mut edit_row = None;
        egui::Window::new(l.t("Manage relationships", "Gérer les relations"))
            .id(egui::Id::unique("bicraft-manage-relationships"))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                widgets::dialog_width(ui, 720.0);
                widgets::dialog_body(ui, "bicraft-manage-relationships-body", |ui| {
                    manage_body(ui, &mut m, l, &mut calls, &mut edit_row)
                });
                manage_footer(
                    ui,
                    &mut m,
                    l,
                    &mut calls,
                    &mut new,
                    &mut autodetect,
                    &mut edit_row,
                    &mut close,
                );
            });
        let editing = app.cmd.rel_edit.is_some();
        if !editing && crate::keyboard::escape(ctx) {
            close = true;
        }
        app.cmd.rels = (open && !close).then_some(m);
        if new {
            app.cmd.rel_edit = Some(Editor::new_one());
        }
        if let Some(r) = edit_row {
            app.cmd.rel_edit = Some(Editor::of(&r));
        }
        if autodetect {
            crate::ribbon::invoke(app, crate::autodetect::COMMAND, json!({}));
        }
    }
    if let Some(mut e) = app.cmd.rel_edit.take() {
        let mut open = true;
        let mut close = false;
        let mut ok = None;
        let title = if e.old.is_some() {
            l.t("Edit relationship", "Modifier la relation")
        } else {
            l.t("New relationship", "Nouvelle relation")
        };
        egui::Window::new(title)
            .id(egui::Id::unique("bicraft-edit-relationship"))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                widgets::dialog_width(ui, 720.0);
                widgets::dialog_body(ui, "bicraft-edit-relationship-body", |ui| {
                    editor_body(ui, &mut e, &all, l)
                });
                ok = editor_footer(ui, &e, l, &mut close);
            });
        if crate::keyboard::escape(ctx) {
            close = true;
        }
        // the previews of the tables picked
        for (i, s) in e.sides.iter_mut().enumerate() {
            if !s.table.is_empty() && s.asked != s.table {
                s.asked = s.table.clone();
                s.preview = None;
                calls.push((
                    Call {
                        id: "table.rows",
                        params: json!({"table": s.table, "limit": PREVIEW_ROWS}),
                    },
                    Step::Preview {
                        side: i,
                        table: s.table.clone(),
                    },
                ));
            }
        }
        // the review of the relationship as it stands
        match e.call(true) {
            Some(c) => {
                let key = c.params.to_string();
                if key != e.asked {
                    e.asked = key;
                    e.seq = e.seq.saturating_add(1);
                    calls.push((c, Step::Check(e.seq)));
                }
            }
            None => {
                e.asked.clear();
                e.verdict = None;
            }
        }
        if let Some(c) = ok {
            e.error = None;
            calls.push((c, Step::Apply));
        }
        app.cmd.rel_edit = (open && !close).then_some(e);
    }
    for (c, step) in calls {
        app.run(c, Then::Rels(step));
    }
}

fn manage_body(
    ui: &mut Ui,
    m: &mut Manage,
    l: Lang,
    calls: &mut Vec<(Call, Step)>,
    edit_row: &mut Option<Row>,
) {
    let t = Tokens::get(ui.ctx());
    let Some(rows) = m.rows.clone() else {
        ui.label(l.t("Reading the relationships…", "Lecture des relations…"));
        return;
    };
    let one = |c: &str| if c == "one" { "1" } else { "*" };
    if !rows.is_empty() {
        filters(ui, m, l);
    }
    let shown = m.shown(&rows);
    if !rows.is_empty() {
        let count = crate::tr!(
            l,
            "{shown} of {total} relationships",
            "{shown} relations sur {total}",
            shown = shown.len(),
            total = m.total
        );
        let r = ui.label(RichText::new(&count).color(t.text_dim));
        crate::keyboard::live_region(ui.ctx(), r.id, &count);
        // a relationship the filters hide is not the one Edit and Delete act on
        if m.sel.is_some_and(|i| !shown.contains(&i)) {
            m.sel = None;
        }
    }
    egui::ScrollArea::vertical()
        .id_salt("bicraft-relationships-list")
        .max_height(300.0)
        .show(ui, |ui| {
            if rows.is_empty() {
                ui.label(
                    RichText::new(l.t(
                        "No relationship yet: New creates one, Autodetect looks for them.",
                        "Aucune relation pour l'instant : Nouvelle en crée une, Détecter les cherche.",
                    ))
                    .color(t.text_dim),
                );
                return;
            }
            egui::Grid::new("bicraft-relationships-grid")
                .num_columns(5)
                .striped(true)
                .spacing(egui::vec2(14.0, 6.0))
                .show(ui, |ui| {
                    for h in Head::ALL {
                        header(ui, m, h, l);
                    }
                    ui.end_row();
                    for (i, r) in shown.iter().filter_map(|i| Some((*i, rows.get(*i)?))) {
                        let from = format!("{} ({})", r.from_table, r.from_column);
                        let to = format!("{} ({})", r.to_table, r.to_column);
                        let mut a = r.active;
                        let label =
                            crate::tr!(l, "Active: {from} → {to}", "Active : {from} → {to}", from, to);
                        let resp = ui.checkbox(&mut a, "");
                        resp.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::CheckBox, true, a, &label)
                        });
                        if resp.changed() {
                            m.error = None;
                            calls.push(set_active(r, a));
                        }
                        let s = ui.selectable_label(m.sel == Some(i), &from);
                        if s.clicked() {
                            m.sel = Some(i);
                        }
                        if s.double_clicked() {
                            *edit_row = Some(r.clone());
                        }
                        if s.secondary_clicked() {
                            m.sel = Some(i);
                        }
                        crate::keyboard::context_menu(&s, |ui| {
                            row_menu(ui, m, r, l, calls, edit_row);
                        });
                        ui.label(&to);
                        ui.label(format!("{}:{}", one(&r.from_card), one(&r.to_card)));
                        ui.label(direction(r.both, l));
                        ui.end_row();
                    }
                });
        });
    if let Some(e) = &m.error {
        ui.label(RichText::new(format!("⚠ {e}")).color(t.warn));
    }
}

/// The two lists that keep one cardinality, one direction.
fn filters(ui: &mut Ui, m: &mut Manage, l: Lang) {
    ui.horizontal(|ui| {
        let all = l.t("All", "Toutes");
        let label = l.t("Cardinality", "Cardinalité");
        ui.label(label);
        let choices: Vec<String> = std::iter::once(all)
            .chain(Card::ALL.map(|c| c.label(l)))
            .map(str::to_string)
            .collect();
        let current = m.card.map_or(all, |c| c.label(l));
        let name = l.t("Cardinality shown", "Cardinalité affichée");
        if let Some(i) = combo(ui, "bicraft-rels-card", name, current, &choices, None, 200.0) {
            m.card = i.checked_sub(1).and_then(|i| Card::ALL.get(i)).copied();
        }
        ui.add_space(12.0);
        ui.label(l.t("Cross filter", "Filtrage croisé"));
        let choices = [all, direction(false, l), direction(true, l)].map(str::to_string);
        let current = m.both.map_or(all, |b| direction(b, l));
        let name = l.t("Cross filter shown", "Filtrage croisé affiché");
        if let Some(i) = combo(ui, "bicraft-rels-both", name, current, &choices, None, 120.0) {
            m.both = i.checked_sub(1).map(|i| i == 1);
        }
    });
}

fn direction(both: bool, l: Lang) -> &'static str {
    if both {
        l.t("Both", "Les deux")
    } else {
        l.t("Single", "Unique")
    }
}

/// A column's header: a click sorts the list by it.
fn header(ui: &mut Ui, m: &mut Manage, head: Head, l: Lang) {
    let text = head.label(l);
    let sorted = m.sort.filter(|(h, _)| *h == head).map(|(_, desc)| desc);
    let name = match sorted {
        None => text.to_string(),
        Some(false) => format!("{text}, {}", l.t("sorted ascending", "tri croissant")),
        Some(true) => format!("{text}, {}", l.t("sorted descending", "tri décroissant")),
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let r = ui.add(egui::Button::new(RichText::new(text).font(theme::bold(12.0))).frame(false));
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, sorted.is_some(), &name));
        // the mark's room is kept, so that a sort moves no column
        let (mark, _) = ui.allocate_exact_size(egui::vec2(8.0, 12.0), egui::Sense::hover());
        if let Some(desc) = sorted {
            let ink = Tokens::get(ui.ctx()).text;
            crate::answer::triangle(ui, mark.center(), !desc, ink);
        }
        if r.clicked() {
            m.sort_by(head);
        }
    });
}

/// A row's menu: Edit, Make active or inactive, Delete.
fn row_menu(
    ui: &mut Ui,
    m: &mut Manage,
    r: &Row,
    l: Lang,
    calls: &mut Vec<(Call, Step)>,
    edit_row: &mut Option<Row>,
) {
    ui.set_min_width(180.0);
    if ui.button(l.t("Edit…", "Modifier…")).clicked() {
        *edit_row = Some(r.clone());
    }
    let active = if r.active {
        l.t("Make inactive", "Rendre inactive")
    } else {
        l.t("Make active", "Rendre active")
    };
    if ui.button(active).clicked() {
        m.error = None;
        calls.push(set_active(r, !r.active));
    }
    if ui.button(l.t("Delete", "Supprimer")).clicked() {
        remove(m, r, calls);
    }
}

fn set_active(r: &Row, active: bool) -> (Call, Step) {
    let mut params = r.reference();
    if let Value::Object(o) = &mut params {
        o.insert("active".into(), json!(active));
    }
    let id = "relationship.set";
    (Call { id, params }, Step::Change)
}

fn remove(m: &mut Manage, r: &Row, calls: &mut Vec<(Call, Step)>) {
    m.sel = None;
    m.error = None;
    calls.push((
        Call {
            id: "relationship.remove",
            params: r.reference(),
        },
        Step::Change,
    ));
}

/// New, Autodetect, Edit and Delete at the left, Close at the right.
#[allow(clippy::too_many_arguments)]
fn manage_footer(
    ui: &mut Ui,
    m: &mut Manage,
    l: Lang,
    calls: &mut Vec<(Call, Step)>,
    new: &mut bool,
    autodetect: &mut bool,
    edit_row: &mut Option<Row>,
    close: &mut bool,
) {
    let footer = widgets::dialog_footer(ui, None, l.t("Close", "Fermer"), |ui| {
        let Some(rows) = &m.rows else {
            return;
        };
        let selected = m.sel.and_then(|i| rows.get(i)).cloned();
        let why = l.t("Select a relationship first", "Sélectionnez d'abord une relation");
        if ui.button(l.t("New…", "Nouvelle…")).clicked() {
            *new = true;
        }
        if ui.button(l.t("Autodetect…", "Détecter…")).clicked() {
            *autodetect = true;
        }
        let r = ui
            .add_enabled(selected.is_some(), egui::Button::new(l.t("Edit…", "Modifier…")))
            .why_disabled(why);
        if r.clicked() {
            *edit_row = selected.clone();
        }
        let r = ui
            .add_enabled(selected.is_some(), egui::Button::new(l.t("Delete", "Supprimer")))
            .why_disabled(why);
        if r.clicked()
            && let Some(row) = &selected
        {
            remove(m, row, calls);
        }
    });
    *close |= footer.cancel.clicked();
}

/// A labelled combo box of choices; returns the index picked.
fn combo(
    ui: &mut Ui,
    id: &str,
    label: &str,
    current: &str,
    choices: &[String],
    why: Option<&str>,
    width: f32,
) -> Option<usize> {
    let enabled = why.is_none();
    let mut picked = None;
    ui.add_enabled_ui(enabled, |ui| {
        let r = egui::ComboBox::from_id_salt(id)
            .selected_text(widgets::choice(ui, current, width))
            .width(width)
            .show_ui(ui, |ui| {
                for (i, c) in choices.iter().enumerate() {
                    if ui.selectable_label(c == current, c).clicked() {
                        picked = Some(i);
                    }
                }
            });
        r.response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, label));
        r.response.why(enabled, why.unwrap_or_default());
    });
    picked
}

fn editor_body(ui: &mut Ui, e: &mut Editor, all: &[(String, Vec<String>, bool)], l: Lang) {
    let t = Tokens::get(ui.ctx());
    ui.label(
        RichText::new(l.t(
            "Pick a table for each end, then click the column in its preview.",
            "Choisissez une table pour chaque extrémité, puis cliquez sur la colonne dans son aperçu.",
        ))
        .color(t.text_dim),
    );
    let names: Vec<String> = all.iter().map(|(n, _, _)| n.clone()).collect();
    let mut changed_columns = false;
    for side in 0..2 {
        ui.add_space(6.0);
        let label = if side == 0 {
            l.t("First table", "Première table")
        } else {
            l.t("Second table", "Deuxième table")
        };
        let Some(s) = e.sides.get_mut(side) else {
            continue;
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(label).font(theme::bold(13.0)));
            let shown = if s.table.is_empty() {
                l.t("Select a table", "Sélectionnez une table").to_string()
            } else {
                s.table.clone()
            };
            if let Some(i) = combo(
                ui,
                &format!("bicraft-rel-table-{side}"),
                label,
                &shown,
                &names,
                None,
                260.0,
            ) && let Some(n) = names.get(i)
                && *n != s.table
            {
                s.table = n.clone();
                s.column = None;
                changed_columns = true;
            }
        });
        let columns = all
            .iter()
            .find(|(n, _, _)| *n == s.table)
            .map(|(_, c, _)| c.clone())
            .unwrap_or_default();
        if !s.table.is_empty() && preview_grid(ui, side, s, &columns, l) {
            changed_columns = true;
        }
    }
    if changed_columns {
        e.adopt = true;
    }
    ui.add_space(8.0);
    let live = |side: usize| {
        e.sides
            .get(side)
            .and_then(|s| all.iter().find(|(n, _, _)| *n == s.table))
            .is_some_and(|(_, _, live)| *live)
    };
    let rely_ok = live(0) && live(1) && e.card != Card::ManyToMany;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(l.t("Cardinality", "Cardinalité")).font(theme::bold(12.0)));
            let labels: Vec<String> = Card::ALL.iter().map(|c| c.label(l).to_string()).collect();
            if let Some(i) = combo(
                ui,
                "bicraft-rel-card",
                l.t("Cardinality", "Cardinalité"),
                e.card.label(l),
                &labels,
                None,
                260.0,
            ) && let Some(c) = Card::ALL.get(i)
            {
                e.card = *c;
                if *c == Card::OneToOne {
                    e.both = true;
                }
            }
        });
        ui.add_space(16.0);
        ui.vertical(|ui| {
            ui.label(
                RichText::new(l.t("Cross-filter direction", "Direction du filtrage croisé"))
                    .font(theme::bold(12.0)),
            );
            let ways = e.directions(l);
            let labels: Vec<String> = ways.iter().map(|w| w.0.clone()).collect();
            let both = e.both || e.card == Card::OneToOne;
            let cur = ways
                .iter()
                .position(|w| w.1 == both && (both || e.card != Card::ManyToMany || w.2 == e.first_filters));
            let shown = cur.and_then(|i| labels.get(i)).cloned().unwrap_or_default();
            if let Some(i) = combo(
                ui,
                "bicraft-rel-cross",
                l.t("Cross-filter direction", "Direction du filtrage croisé"),
                &shown,
                &labels,
                (e.card == Card::OneToOne).then(|| {
                    l.t(
                        "One to one always filters in both directions.",
                        "Un à un filtre toujours dans les deux sens.",
                    )
                }),
                260.0,
            ) && let Some((_, both, first)) = ways.get(i)
            {
                e.both = *both;
                e.first_filters = *first;
            }
        });
    });
    ui.add_space(6.0);
    if ui
        .checkbox(
            &mut e.active,
            l.t("Make this relationship active", "Rendre cette relation active"),
        )
        .changed()
    {
        e.active_auto = false;
    }
    ui.add_enabled_ui(rely_ok, |ui| {
        let r = ui.checkbox(
            &mut e.rely,
            l.t(
                "Assume referential integrity",
                "Supposer l'intégrité référentielle",
            ),
        );
        if !rely_ok {
            r.why_disabled(l.t(
                "For DirectQuery or Dual tables, not many-to-many",
                "Pour des tables DirectQuery ou Double, hors plusieurs à plusieurs",
            ));
        }
    });
    if !rely_ok {
        e.rely = false;
    }
    let both = e.both || e.card == Card::OneToOne;
    ui.add_enabled_ui(both, |ui| {
        let r = ui.checkbox(
            &mut e.security_both,
            l.t(
                "Apply security filter in both directions",
                "Appliquer le filtre de sécurité dans les deux sens",
            ),
        );
        if !both {
            r.why_disabled(l.t(
                "Needs cross filtering in both directions",
                "Nécessite un filtrage croisé dans les deux sens",
            ));
        }
    });
    if !both {
        e.security_both = false;
    }
    // the review
    ui.add_space(6.0);
    let ready = e.ends().is_some();
    match (&e.verdict, ready) {
        (_, false) => {
            ui.label(
                RichText::new(l.t(
                    "Select a column in each table.",
                    "Sélectionnez une colonne dans chaque table.",
                ))
                .color(t.text_dim),
            );
        }
        (None, true) => {
            ui.label(
                RichText::new(l.t("Checking the relationship…", "Vérification de la relation…"))
                    .color(t.text_dim),
            );
        }
        (Some(v), true) => {
            for m in &v.errors {
                ui.label(RichText::new(crate::tr!(l, "✕ Error: {m}", "✕ Erreur : {m}", m)).color(t.err_text));
            }
            for m in &v.warnings {
                ui.label(
                    RichText::new(crate::tr!(l, "⚠ Warning: {m}", "⚠ Avertissement : {m}", m)).color(t.warn),
                );
            }
        }
    }
    if let Some(err) = &e.error {
        ui.label(RichText::new(format!("✕ {err}")).color(t.err_text));
    }
}

/// OK (greyed until the relationship is valid) and Cancel; the call of an OK.
fn editor_footer(ui: &mut Ui, e: &Editor, l: Lang, close: &mut bool) -> Option<Call> {
    let valid = e.verdict.as_ref().is_some_and(|v| v.errors.is_empty());
    let call = e.call(false).filter(|_| valid);
    let primary = widgets::Primary {
        label: l.t("OK", "OK"),
        enabled: call.is_some(),
        why: if e.ends().is_some() {
            l.t("Fix the errors first", "Corrigez d'abord les erreurs")
        } else {
            l.t(
                "Select a column in each table",
                "Sélectionnez une colonne dans chaque table",
            )
        },
    };
    let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |_| {});
    *close |= footer.cancel.clicked();
    call.filter(|_| footer.ok())
}

/// A table's preview: the header's buttons pick the column. Returns whether the column changed.
fn preview_grid(ui: &mut Ui, side: usize, s: &mut Side, columns: &[String], l: Lang) -> bool {
    let t = Tokens::get(ui.ctx());
    let mut changed = false;
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0, t.border))
        .corner_radius(egui::CornerRadius::same(4))
        .inner_margin(egui::Margin::same(6))
        .show(ui, |ui| {
            ui.set_min_width(700.0);
            egui::ScrollArea::horizontal()
                .id_salt(("bicraft-rel-preview", side))
                .show(ui, |ui| {
                    egui::Grid::new(("bicraft-rel-preview-grid", side))
                        .striped(true)
                        .spacing(egui::vec2(12.0, 3.0))
                        .show(ui, |ui| {
                            for c in columns {
                                let on = s.column.as_deref() == Some(c.as_str());
                                let label = format!("{}[{c}]", s.table);
                                let r = ui.selectable_label(on, RichText::new(c).font(theme::bold(12.0)));
                                r.widget_info(|| {
                                    egui::WidgetInfo::selected(egui::Role::Button, true, on, &label)
                                });
                                if r.clicked() && !on {
                                    s.column = Some(c.clone());
                                    changed = true;
                                }
                            }
                            ui.end_row();
                            if let Some(p) = &s.preview {
                                for row in &p.rows {
                                    for c in columns {
                                        let v = p
                                            .columns
                                            .iter()
                                            .position(|x| x == c)
                                            .and_then(|i| row.get(i))
                                            .cloned()
                                            .unwrap_or_default();
                                        let on = s.column.as_deref() == Some(c.as_str());
                                        let text =
                                            RichText::new(v).color(if on { t.text } else { t.text_dim });
                                        ui.label(text);
                                    }
                                    ui.end_row();
                                }
                            }
                        });
                });
            match &s.preview {
                None => {
                    ui.label(
                        RichText::new(l.t("Reading the first rows…", "Lecture des premières lignes…"))
                            .color(t.text_dim),
                    );
                }
                Some(p) => {
                    if let Some(n) = &p.note {
                        ui.label(RichText::new(n).color(t.text_dim));
                    }
                }
            }
        });
    changed
}
