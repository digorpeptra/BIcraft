//! Home › Data source settings (Power Query's *Data source settings*, Microsoft Learn, *Privacy
//! levels in Power Query*): the button runs `source.settings`; the dialog lists the model's data
//! sources and those the session holds a setting for, each with its credential kind and privacy
//! level, both as an icon and a word. Edit Permissions opens a source's credential (web sources:
//! anonymous, basic, Web API key, bearer token; SQL Server: a login or Windows authentication; PostgreSQL: a user and password;
//! Snowflake and Databricks: an access token; an Azure Storage account: its kind, shown, and an
//! account key, an organizational account's token, a shared access signature or anonymous access;
//! an Azure Cosmos DB account: its key; Azure Resource Graph: an access token; an Amazon Athena
//! DSN: an AWS access key; a Delta Sharing server: a bearer token; an OpenSearch cluster:
//! anonymous access, a user name and password or an AWS access key; an Elasticsearch cluster:
//! anonymous access or a user name and password; an AtScale endpoint: a user name and password or
//! an API token; an Analysis Services endpoint: a user name and password, an access token or
//! anonymous access)
//! and privacy level; OK runs `source.credentials` and `source.privacy`, Clear Permissions runs
//! `source.credentials {clear}` (or `source.sign_out`) and `source.privacy {clear}`, then the list is
//! read again. Sign in… signs a web, SQL Server, Azure Data Explorer, Azure Storage, Azure Resource Graph, FHIR or Analysis Services source in with an organizational account
//! (`source.sign_in`: the browser opens on the answer's page, or the device code is shown), the
//! list is read again every second while the sign-in is pending; Sign out runs `source.sign_out`.
//! A refresh refused for want of a credential opens the dialog on its source, and runs again once
//! the credential is given ([`refused`]). Secrets are emptied from the form once sent. Privacy levels are the user's, never saved with
//! the file (the desktop keeps them in its settings, [`crate::prefs::PrivacyLevel`]); the privacy
//! firewall enforces them and refuses to combine a source without one (the dialog says so).

use egui::{RichText, Ui};
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::{Then, clip};
use crate::get_data::{CubeAuth, SearchAuth, Secret, Source, StorageAuth, WebAuth, WebMethod};
use crate::i18n::Lang;
use crate::icons::{self, Icon};
use crate::theme::{self, Tokens};
use crate::widgets::{self, Why};

pub const LIST: &str = "source.settings";
pub const CREDENTIALS: &str = "source.credentials";
pub const PRIVACY: &str = "source.privacy";
pub const SIGN_IN: &str = "source.sign_in";
pub const SIGN_OUT: &str = "source.sign_out";
/// The commands the dialog runs (the coverage test reads it).
pub const COMMANDS: &[&str] = &[LIST, CREDENTIALS, PRIVACY, SIGN_IN, SIGN_OUT];
/// While a sign-in is pending the list is read again this often (seconds).
const POLL_SECS: f64 = 1.0;
/// Most sources listed.
const MAX_LISTED: usize = 500;
/// The privacy levels, as `source.privacy` names them.
pub const LEVELS: [&str; 4] = ["none", "public", "organizational", "private"];

/// A data source of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub kind: String,
    pub source: String,
    pub functions: Vec<String>,
    pub credential: Option<String>,
    pub privacy: Option<String>,
    /// An organizational account's sign-in (`source.sign_in`).
    pub sign_in: Option<SignInRow>,
    /// Databricks: whether large results come through the workspace's cloud storage.
    pub links: Option<bool>,
}

/// A source's sign-in, as `source.settings` lists it (never a token).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SignInRow {
    /// `pending`, `signed_in` or `failed`.
    pub state: String,
    pub account: Option<String>,
    pub user_code: Option<String>,
    pub verification_uri: Option<String>,
    pub error: Option<String>,
}

/// How a SQL Server source logs in, in Edit Permissions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SqlAuth {
    /// A SQL Server login and password.
    #[default]
    Login,
    /// Windows authentication as the signed-in Windows user.
    WindowsCurrent,
    /// Windows authentication with another account.
    WindowsAccount,
}

impl SqlAuth {
    pub const ALL: [SqlAuth; 3] = [SqlAuth::Login, SqlAuth::WindowsCurrent, SqlAuth::WindowsAccount];

    pub fn text(self, l: Lang) -> &'static str {
        match self {
            SqlAuth::Login => l.t(
                "Database (SQL Server login)",
                "Base de données (connexion SQL Server)",
            ),
            SqlAuth::WindowsCurrent => l.t(
                "Windows: use my current credentials",
                "Windows : utiliser mes informations d'identification actuelles",
            ),
            SqlAuth::WindowsAccount => l.t(
                "Windows: use alternate credentials",
                "Windows : utiliser d'autres informations d'identification",
            ),
        }
    }
}

/// Edit Permissions of one source.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Edit {
    pub row: usize,
    pub auth: WebAuth,
    pub sql_auth: SqlAuth,
    /// A SQL Server login, or a Windows account (DOMAIN\user).
    pub sql_user: String,
    pub sql_password: Secret,
    /// The file of a private certificate authority ([`crate::get_data::has_authority`]).
    pub ca_file: String,
    /// A Snowflake or Databricks access token; an Azure Storage account's key, token or shared
    /// access signature.
    pub token: Secret,
    /// Databricks: large results through the workspace's cloud storage ([`crate::large_results`]).
    pub links: bool,
    /// How an Azure Storage account authenticates.
    pub storage_auth: StorageAuth,
    /// How an OpenSearch cluster signs in.
    pub search_auth: SearchAuth,
    /// How an AtScale or Analysis Services endpoint signs in.
    pub cube_auth: CubeAuth,
    /// An AWS session token (Amazon Athena, OpenSearch).
    pub session_token: Secret,
    /// The AWS region an OpenSearch key signs for; empty: the one the host names.
    pub region: String,
    /// The level picked (`None`: not set).
    pub privacy: Option<&'static str>,
    /// Its first box takes the focus at the next frame.
    pub focus: bool,
}

/// Sign in… of one source: an organizational account (Microsoft Entra ID).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInForm {
    pub row: usize,
    /// Device code instead of the browser.
    pub device: bool,
    /// The application (client) id registered in the tenant; empty: the environment's.
    pub client_id: String,
    /// Tenant id or domain; empty: the environment's, else any organization.
    pub tenant: String,
    /// The authority; empty: the environment's, else Microsoft Entra's public cloud.
    pub authority: String,
    /// The loopback port of the redirect (a Salesforce connected app's callback URL); empty: any
    /// free port.
    pub redirect_port: String,
    pub remember: bool,
}

/// The dialog while it is open (pure view state).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dialog {
    /// `None` while the list is read.
    pub rows: Option<Vec<Row>>,
    pub selected: Option<usize>,
    pub edit: Option<Edit>,
    pub sign_in: Option<SignInForm>,
    /// The settings of the last sign-in sent, offered again by the next Sign in….
    pub last_sign_in: Option<SignInForm>,
    /// The sign-in page to open in the system browser at the next frame.
    pub open_url: Option<String>,
    /// The last sign-in page opened (shown with a link, should the browser not open).
    pub opened: Option<String>,
    /// When the list was last read (`egui` time), to read it again while a sign-in is pending.
    pub listed_at: f64,
    pub error: Option<String>,
    /// Commands sent whose answers are awaited.
    pub pending: usize,
    /// The source a refresh had no credential for: opened for editing once listed.
    pub wanted: Option<String>,
    /// That refresh, run again once the credential is given.
    pub refresh: Option<Value>,
}

/// What an answer is for ([`Then::SourceSettings`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    List,
    Saved,
    /// `source.sign_in`'s answer: the page to open, then the list.
    SignIn,
}

/// The button (or the palette) opens the dialog.
pub fn intercept(app: &mut App, id: &str, _: &Value) -> bool {
    if id != LIST {
        return false;
    }
    open(app);
    true
}

pub fn open(app: &mut App) {
    app.cmd.source_settings = Some(Dialog::default());
    list(app);
}

/// Opens the dialog on the source a refresh had no credential for, as the engine names it (``no
/// PostgreSQL credentials for `server` ``); false: `answer` is shown as any other.
pub fn refused(app: &mut App, id: &str, answer: &Result<Value, String>) -> bool {
    let Err(e) = answer else { return false };
    if id != "model.refresh" || crate::ribbon::state(app, LIST).is_err() {
        return false;
    }
    let Some(source) = without_credential(e) else {
        return false;
    };
    app.cmd.result = None;
    let refresh = std::mem::take(&mut app.cmd.refreshed);
    open(app);
    if let Some(d) = app.cmd.source_settings.as_mut() {
        d.wanted = Some(source);
        d.refresh = Some(refresh);
    }
    true
}

/// How the engine's message about a missing user name and password starts.
pub const NO_CREDENTIAL: &str = "the source could not be read: no ";

/// The source of the engine's message about a missing user name and password.
fn without_credential(error: &str) -> Option<String> {
    let (_, rest) = error.split_once(" credentials for `")?;
    error.contains(NO_CREDENTIAL).then_some(())?;
    let (source, _) = rest.split_once('`')?;
    (!source.is_empty()).then(|| source.to_string())
}

fn list(app: &mut App) {
    if let Some(d) = app.cmd.source_settings.as_mut() {
        d.pending = d.pending.saturating_add(1);
    }
    app.run(
        Call {
            id: LIST,
            params: json!({}),
        },
        Then::SourceSettings(Step::List),
    );
}

fn text(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// The answer of one of the dialog's commands.
pub fn answer(app: &mut App, step: Step, r: Result<Value, String>) {
    let l = app.lang;
    let Some(d) = app.cmd.source_settings.as_mut() else {
        return;
    };
    d.pending = d.pending.saturating_sub(1);
    match (step, r) {
        (_, Err(e)) => {
            d.error = Some(clip(&e, 600));
            if d.rows.is_none() {
                d.rows = Some(Vec::new());
            }
        }
        (Step::List, Ok(v)) => {
            let rows: Vec<Row> = v
                .get("sources")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .take(MAX_LISTED)
                .map(|s| Row {
                    kind: text(s, "kind").unwrap_or_default(),
                    source: text(s, "source").unwrap_or_default(),
                    functions: s
                        .get("functions")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect(),
                    credential: text(s, "credential"),
                    privacy: text(s, "privacy"),
                    links: s.get("external_links").and_then(Value::as_bool),
                    sign_in: s.get("sign_in").filter(|v| v.is_object()).map(|v| SignInRow {
                        state: text(v, "state").unwrap_or_default(),
                        account: text(v, "account"),
                        user_code: text(v, "user_code"),
                        verification_uri: text(v, "verification_uri"),
                        error: text(v, "error").map(|e| crate::engine_words::said(l, &e).into_owned()),
                    }),
                })
                .collect();
            if d.selected.is_some_and(|i| i >= rows.len()) {
                d.selected = None;
            }
            let wanted = d.wanted.take();
            let at = wanted.and_then(|w| rows.iter().position(|r| names(&r.source, &w)));
            d.rows = Some(rows);
            if let Some(i) = at {
                start_edit(app, i);
            }
        }
        (Step::Saved, Ok(_)) => {
            d.error = None;
            if d.pending == 0
                && let Some(params) = d.refresh.take()
            {
                app.cmd.source_settings = None;
                if let Some(c) = crate::registry::find("model.refresh") {
                    crate::ribbon::send(app, c, params);
                }
                return;
            }
            list(app);
        }
        (Step::SignIn, Ok(v)) => {
            d.error = v
                .get("error")
                .and_then(Value::as_str)
                .map(|e| clip(&crate::engine_words::said(l, e), 600));
            if let Some(u) = v.get("authorize_url").and_then(Value::as_str) {
                d.open_url = Some(u.to_string());
                d.opened = Some(u.to_string());
            }
            list(app);
        }
    }
}

/// Whether the row `listed` is the source a message calls `named`: the message may add the port.
fn names(listed: &str, named: &str) -> bool {
    let named = named.to_lowercase();
    let listed = listed.to_lowercase();
    named == listed
        || named
            .strip_prefix(&listed)
            .is_some_and(|port| port.starts_with(':'))
}

/// Whether a listed sign-in is still pending.
fn any_pending(d: &Dialog) -> bool {
    d.rows
        .iter()
        .flatten()
        .any(|r| r.sign_in.as_ref().is_some_and(|s| s.state == "pending"))
}

/// A credential kind in the window's language.
pub fn credential_text(c: Option<&str>, l: Lang) -> &'static str {
    match c {
        None => l.t("Not set", "Non défini"),
        Some("anonymous") => l.t("Anonymous", "Anonyme"),
        Some("basic") => l.t("Basic", "De base"),
        Some("key") => l.t("Web API key", "Clé d'API web"),
        Some("bearer") | Some("token") => l.t("Access token", "Jeton d'accès"),
        Some("database") => l.t("Database", "Base de données"),
        Some("windows") => "Windows",
        Some("organizational") => l.t("Organizational account", "Compte professionnel"),
        Some(_) => l.t("Other", "Autre"),
    }
}

/// A row's credential kind in the window's language: an Azure Storage account's own kinds (its
/// account key, its shared access signature), else [`credential_text`].
pub fn row_credential_text(r: &Row, l: Lang) -> &'static str {
    match (r.kind.as_str(), r.credential.as_deref()) {
        ("azurestorage" | "cosmosdb", Some("key")) => StorageAuth::Key.text(l),
        ("azurestorage", Some("sas")) => StorageAuth::Sas.text(l),
        ("amazons3" | "amazonathena", Some("key")) | ("opensearch", Some("aws_sigv4")) => {
            SearchAuth::Aws.text(l)
        }
        (_, c) => credential_text(c, l),
    }
}

/// A privacy level in the window's language.
pub fn privacy_text(p: Option<&str>, l: Lang) -> &'static str {
    match p {
        None => l.t("Not set", "Non défini"),
        Some("none") => l.t("None", "Aucun"),
        Some("public") => l.t("Public", "Public"),
        Some("organizational") => l.t("Organizational", "Organisationnel"),
        Some("private") => l.t("Private", "Privé"),
        Some(_) => l.t("Other", "Autre"),
    }
}

fn kind_text(kind: &str, l: Lang) -> &'static str {
    match kind {
        "web" => "Web",
        "sqlserver" => "SQL Server",
        "postgresql" => "PostgreSQL",
        "mysql" => "MySQL",
        "mariadb" => "MariaDB",
        "vertica" => "Vertica",
        "datavirtuality" => "Data Virtuality",
        "clickhouse" => "ClickHouse",
        "kusto" => "Azure Data Explorer",
        "azurestorage" => "Azure Storage",
        "cosmosdb" => "Azure Cosmos DB",
        "resourcegraph" => "Azure Resource Graph",
        "costmanagement" => "Azure Cost Management",
        "synapse" => "Azure Synapse Analytics workspace",
        "amazons3" => "Amazon S3",
        "amazonathena" => "Amazon Athena",
        "deltasharing" => "Delta Sharing",
        "fhir" => "FHIR",
        "analysisservices" => "Analysis Services",
        "atscale" => "AtScale",
        "db2" => "Db2",
        "informix" => "Informix",
        "saphana" => "SAP HANA",
        "exasol" => "Exasol",
        "netezza" => "IBM Netezza",
        "oracle" => "Oracle",
        "starburst" => "Starburst",
        "opensearch" => "OpenSearch",
        "elasticsearch" => "Elasticsearch",
        "spark" => "Spark",
        "impala" => "Impala",
        "hivellap" => "Hive LLAP",
        "azurehivellap" => "Azure HDInsight Interactive Query",
        "snowflake" => "Snowflake",
        "databricks" => "Databricks",
        "bigquery" => "Google BigQuery",
        "googlesheets" => "Google Sheets",
        "googleanalytics" => "Google Analytics",
        "smartsheet" => "Smartsheet",
        "salesforce" => "Salesforce",
        _ => l.t("File", "Fichier"),
    }
}

fn kind_icon(kind: &str) -> Icon {
    match kind {
        "web" => Icon::Language,
        "sqlserver" => Icon::Server,
        "postgresql" | "mysql" | "mariadb" | "vertica" | "datavirtuality" | "db2" | "informix"
        | "saphana" | "clickhouse" | "exasol" | "netezza" | "oracle" | "starburst" | "opensearch"
        | "elasticsearch" | "spark" | "impala" | "hivellap" | "azurehivellap" | "snowflake"
        | "databricks" | "kusto" | "analysisservices" | "atscale" | "bigquery" | "googlesheets"
        | "googleanalytics" | "smartsheet" | "salesforce" | "cosmosdb" | "resourcegraph"
        | "costmanagement" | "synapse" | "amazonathena" | "deltasharing" | "fhir" => Icon::Server,
        "azurestorage" | "amazons3" => Icon::Folder,
        _ => Icon::File,
    }
}

enum Act {
    Edit(usize),
    Clear(usize),
    Ok,
    Cancel,
    SignIn(usize),
    SignInGo,
    SignOut(usize),
}

/// Whether a row's source can sign in with an organizational account or a Salesforce account.
fn can_sign_in(r: &Row) -> bool {
    matches!(
        r.kind.as_str(),
        "web"
            | "sqlserver"
            | "kusto"
            | "azurestorage"
            | "salesforce"
            | "resourcegraph"
            | "fhir"
            | "analysisservices"
    )
}

/// Whether a row's source has a sign-in to sign out of.
fn signed_in(r: &Row) -> bool {
    r.sign_in.is_some() || r.credential.as_deref() == Some("organizational")
}

/// Draws the open dialog.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.cmd.source_settings.take() else {
        return;
    };
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let mut open = true;
    let mut close = false;
    let mut acts = Vec::new();
    let (remembered, mut forget) = (crate::data_age::remembered(app), false);
    // Enter in a box of the form is its OK
    let enter = d.edit.is_some()
        && ctx.text_edit_focused()
        && ctx.input(|i| i.key_pressed(egui::Key::Enter) && i.modifiers.is_none());
    egui::Window::new(l.t("Data source settings", "Paramètres de source de données"))
        .id(egui::Id::unique("bicraft-source-settings"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 640.0);
            widgets::dialog_body(ui, "bicraft-source-settings-body", |ui| {
                body(ui, &mut d, l, &t, &mut acts);
                if remembered {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(l.t(
                            "This report refreshes without asking: you allowed its sources.",
                            "Ce rapport s'actualise sans demander : vous avez autorisé ses sources.",
                        ));
                        forget = ui.button(l.t("Ask again", "Redemander")).clicked();
                    });
                }
            });
            footer(ui, &d, l, &mut acts, &mut close);
        });
    if forget {
        crate::data_age::forget(app);
    }
    if crate::keyboard::escape(ctx) {
        close = true;
    }
    if enter && acts.is_empty() {
        acts.push(Act::Ok);
    }
    // the sign-in page opens in the system browser
    if let Some(u) = d.open_url.take() {
        ctx.open_url(egui::OpenUrl::new_tab(u));
    }
    let now = ctx.input(|i| i.time);
    let poll = open && !close && any_pending(&d) && d.pending == 0;
    if poll {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(POLL_SECS));
    }
    let due = poll && now - d.listed_at >= POLL_SECS;
    if due {
        d.listed_at = now;
    }
    app.cmd.source_settings = (open && !close).then_some(d);
    if due {
        list(app);
    }
    for a in acts {
        match a {
            Act::Edit(i) => start_edit(app, i),
            Act::Clear(i) => clear(app, i),
            Act::Ok => save(app),
            Act::Cancel => {
                if let Some(d) = app.cmd.source_settings.as_mut() {
                    d.edit = None;
                    d.sign_in = None;
                    d.refresh = None;
                }
            }
            Act::SignIn(i) => {
                if let Some(d) = app.cmd.source_settings.as_mut() {
                    d.edit = None;
                    d.selected = Some(i);
                    // the last application id and tenant typed stay for the next source
                    let last = d.sign_in.take().or_else(|| d.last_sign_in.clone());
                    d.sign_in = Some(SignInForm {
                        row: i,
                        device: last.as_ref().is_some_and(|f| f.device),
                        client_id: last.as_ref().map(|f| f.client_id.clone()).unwrap_or_default(),
                        tenant: last.as_ref().map(|f| f.tenant.clone()).unwrap_or_default(),
                        authority: last.as_ref().map(|f| f.authority.clone()).unwrap_or_default(),
                        redirect_port: last.as_ref().map(|f| f.redirect_port.clone()).unwrap_or_default(),
                        remember: last.as_ref().is_none_or(|f| f.remember),
                    });
                }
            }
            Act::SignInGo => sign_in(app),
            Act::SignOut(i) => sign_out(app, i),
        }
    }
}

/// The `kind` and source parameter of a row for `source.sign_in` / `source.sign_out`.
fn source_params(r: &Row) -> Value {
    match r.kind.as_str() {
        "sqlserver" => json!({"kind": "sqlserver", "server": r.source}),
        "kusto" => json!({"kind": "kusto", "server": r.source}),
        "azurestorage" => json!({"kind": "azurestorage", "account": r.source}),
        "salesforce" => json!({"kind": "salesforce", "url": r.source}),
        "fhir" => json!({"kind": "fhir", "url": r.source}),
        "analysisservices" => json!({"kind": "analysisservices", "server": r.source}),
        // one source per session: the call names none
        "resourcegraph" => json!({"kind": "resourcegraph"}),
        _ => json!({"kind": "web", "url": r.source}),
    }
}

/// Sign in: `source.sign_in` with the form's settings (the empty ones left to the environment).
fn sign_in(app: &mut App) {
    let Some(d) = app.cmd.source_settings.as_mut() else {
        return;
    };
    let Some(f) = d.sign_in.take() else { return };
    let Some(r) = d.rows.as_ref().and_then(|rows| rows.get(f.row)).cloned() else {
        return;
    };
    let mut p = source_params(&r);
    let salesforce = r.kind == "salesforce";
    p["flow"] = json!(if f.device && !salesforce {
        "device"
    } else {
        "browser"
    });
    p["remember"] = json!(f.remember);
    let entra: &[(&str, &String)] = if salesforce {
        &[("client_id", &f.client_id)]
    } else {
        &[
            ("client_id", &f.client_id),
            ("tenant", &f.tenant),
            ("authority", &f.authority),
        ]
    };
    for (k, v) in entra {
        if !v.trim().is_empty() {
            p[*k] = json!(v.trim());
        }
    }
    // a port that is not a number goes as typed: the command says why it is refused
    if salesforce && !f.redirect_port.trim().is_empty() {
        let port = f.redirect_port.trim();
        p["redirect_port"] = port.parse::<u64>().map_or_else(|_| json!(port), |n| json!(n));
    }
    // the form closes; its settings stay for the next Sign in…
    d.last_sign_in = Some(f);
    d.pending = d.pending.saturating_add(1);
    app.run(
        Call {
            id: SIGN_IN,
            params: p,
        },
        Then::SourceSettings(Step::SignIn),
    );
}

/// Sign out: `source.sign_out`.
fn sign_out(app: &mut App, i: usize) {
    let Some(r) = app
        .cmd
        .source_settings
        .as_ref()
        .and_then(|d| d.rows.as_ref())
        .and_then(|rows| rows.get(i))
        .cloned()
    else {
        return;
    };
    send(app, SIGN_OUT, source_params(&r));
}

/// The open form's own buttons (Sign in or OK, then Cancel), else Close.
fn footer(ui: &mut Ui, d: &Dialog, l: Lang, acts: &mut Vec<Act>, close: &mut bool) {
    let row = |i: usize| d.rows.as_ref().is_some_and(|r| r.get(i).is_some());
    let signing = d.sign_in.as_ref().is_some_and(|f| row(f.row));
    let editing = d.edit.as_ref().is_some_and(|e| row(e.row));
    let primary = (signing || editing).then(|| widgets::Primary {
        label: if signing {
            l.t("Sign in", "Se connecter")
        } else {
            "OK"
        },
        enabled: true,
        why: "",
    });
    let cancel = if signing || editing {
        l.t("Cancel", "Annuler")
    } else {
        l.t("Close", "Fermer")
    };
    let footer = widgets::dialog_footer(ui, primary, cancel, |_| {});
    if footer.ok() {
        acts.push(if signing { Act::SignInGo } else { Act::Ok });
    }
    if footer.cancel.clicked() {
        if signing || editing {
            acts.push(Act::Cancel);
        } else {
            *close = true;
        }
    }
}

fn body(ui: &mut Ui, d: &mut Dialog, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    ui.label(RichText::new(l.t(
        "Manage the credentials and privacy levels of the data sources this file uses. Credentials are kept in memory for this session only, never in the file; privacy levels are yours, kept in this app's settings, never in the file.",
        "Gérez les informations d'identification et les niveaux de confidentialité des sources de données de ce fichier. Les informations d'identification ne sont gardées qu'en mémoire, pour cette session, jamais dans le fichier ; les niveaux de confidentialité sont les vôtres, gardés dans les paramètres de l'application, jamais dans le fichier.",
    ))
    .color(t.text_dim));
    ui.add_space(6.0);
    let Some(rows) = d.rows.clone() else {
        ui.spinner();
        return;
    };
    if rows.is_empty() {
        ui.label(l.t(
            "The model names no data source with a literal address, server or path.",
            "Le modèle ne nomme aucune source de données par une adresse, un serveur ou un chemin littéral.",
        ));
    }
    egui::ScrollArea::vertical()
        .id_salt("bicraft-source-settings-list")
        .max_height(200.0)
        .show(ui, |ui| {
            egui::Grid::new("bicraft-source-settings-grid")
                .num_columns(3)
                .striped(true)
                .spacing([12.0, 4.0])
                .show(ui, |ui| {
                    ui.label(RichText::new(l.t("Data source", "Source de données")).font(theme::bold(13.0)));
                    ui.label(
                        RichText::new(l.t("Credentials", "Informations d'identification"))
                            .font(theme::bold(13.0)),
                    );
                    ui.label(
                        RichText::new(l.t("Privacy level", "Niveau de confidentialité"))
                            .font(theme::bold(13.0)),
                    );
                    ui.end_row();
                    for (i, r) in rows.iter().enumerate() {
                        let on = d.selected == Some(i);
                        let resp = ui
                            .horizontal(|ui| {
                                let (rect, _) =
                                    ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                                icons::paint(ui.painter(), rect, kind_icon(&r.kind), t.text, false);
                                ui.selectable_label(
                                    on,
                                    format!("{} · {}", kind_text(&r.kind, l), clip(&r.source, 56)),
                                )
                            })
                            .inner
                            .on_hover_text(if r.functions.is_empty() {
                                r.source.clone()
                            } else {
                                format!("{}\n{}", r.source, r.functions.join(", "))
                            });
                        if resp.clicked() {
                            d.selected = Some(i);
                        }
                        if resp.double_clicked() {
                            acts.push(Act::Edit(i));
                        }
                        ui.horizontal(|ui| {
                            let (rect, _) =
                                ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                            if r.credential.is_some() {
                                icons::paint(ui.painter(), rect, Icon::Lock, t.text, false);
                            }
                            ui.label(row_credential_text(r, l));
                        });
                        ui.label(privacy_text(r.privacy.as_deref(), l));
                        ui.end_row();
                    }
                });
        });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let sel = d.selected.filter(|_| d.edit.is_none() && d.sign_in.is_none());
        if widgets::primary(
            ui,
            l.t("Edit Permissions…", "Modifier les autorisations…"),
            sel.is_some(),
            if d.edit.is_some() || d.sign_in.is_some() {
                l.t(
                    "Finish the change above first.",
                    "Terminez d'abord la modification ci-dessus.",
                )
            } else {
                l.t("Select a source first.", "Sélectionnez d'abord une source.")
            },
        )
        .clicked()
            && let Some(i) = sel
        {
            acts.push(Act::Edit(i));
        }
        let clearable = sel
            .and_then(|i| rows.get(i))
            .is_some_and(|r| r.credential.is_some() || r.privacy.is_some());
        if ui
            .add_enabled(
                clearable,
                egui::Button::new(l.t("Clear Permissions", "Effacer les autorisations")),
            )
            .why(
                clearable,
                if sel.is_none() {
                    l.t("Select a source first.", "Sélectionnez d'abord une source.")
                } else {
                    l.t(
                        "Nothing is kept for this source.",
                        "Rien n'est gardé pour cette source.",
                    )
                },
            )
            .clicked()
            && let Some(i) = sel
        {
            acts.push(Act::Clear(i));
        }
        let row = sel.and_then(|i| rows.get(i));
        if ui
            .add_enabled(
                row.is_some_and(can_sign_in),
                egui::Button::new(l.t("Sign in…", "Se connecter…")),
            )
            .on_hover_text(l.t(
                "Sign in with an organizational account (Microsoft Entra ID)",
                "Se connecter avec un compte professionnel (Microsoft Entra ID)",
            ))
            .clicked()
            && let Some(i) = sel
        {
            acts.push(Act::SignIn(i));
        }
        if ui
            .add_enabled(
                row.is_some_and(signed_in),
                egui::Button::new(l.t("Sign out", "Se déconnecter")),
            )
            .why(
                row.is_some_and(signed_in),
                if row.is_none() {
                    l.t("Select a source first.", "Sélectionnez d'abord une source.")
                } else {
                    l.t(
                        "Not signed in to this source.",
                        "Pas de connexion à cette source.",
                    )
                },
            )
            .clicked()
            && let Some(i) = sel
        {
            acts.push(Act::SignOut(i));
        }
        if d.pending > 0 {
            ui.spinner();
        }
    });
    if let Some(s) = d
        .selected
        .and_then(|i| rows.get(i))
        .and_then(|r| r.sign_in.as_ref())
    {
        ui.add_space(4.0);
        sign_in_status(ui, s, d.opened.as_deref(), l, t);
    }
    if let Some(e) = d.edit.as_mut()
        && let Some(r) = rows.get(e.row)
    {
        ui.separator();
        edit_ui(ui, e, r, l, t);
    }
    if let Some(f) = d.sign_in.as_mut()
        && let Some(r) = rows.get(f.row)
    {
        ui.separator();
        sign_in_ui(ui, f, r, l, t);
    }
    if let Some(e) = &d.error {
        ui.add_space(4.0);
        ui.label(RichText::new(format!("⚠ {e}")).color(t.warn));
    }
}

/// Where the selected source's sign-in stands: an icon and words, the device code to type, the
/// page that did not open.
pub(crate) fn sign_in_status(ui: &mut Ui, s: &SignInRow, opened: Option<&str>, l: Lang, t: &Tokens) {
    let (icon, text, color) = match s.state.as_str() {
        "signed_in" => (
            Icon::Lock,
            match &s.account {
                Some(a) => crate::tr!(l, "Signed in as {a}", "Connecté en tant que {a}", a = clip(a, 80)),
                None => l.t("Signed in", "Connecté").to_string(),
            },
            t.text,
        ),
        "failed" => (
            Icon::Lock,
            crate::tr!(
                l,
                "⚠ Sign-in failed: {error}",
                "⚠ Échec de la connexion : {error}",
                error = clip(s.error.as_deref().unwrap_or(""), 300)
            ),
            t.warn,
        ),
        _ => (
            Icon::Lock,
            match (&s.user_code, &s.verification_uri) {
                (Some(code), Some(uri)) => crate::tr!(
                    l,
                    "Waiting: open {uri} and enter the code {code}",
                    "En attente : ouvrez {uri} et saisissez le code {code}",
                    uri = clip(uri, 100),
                    code
                ),
                _ => l
                    .t(
                        "Waiting: finish signing in in your browser.",
                        "En attente : terminez la connexion dans votre navigateur.",
                    )
                    .to_string(),
            },
            t.text_dim,
        ),
    };
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
        icons::paint(ui.painter(), rect, icon, color, false);
        ui.add(egui::Label::new(RichText::new(text).color(color)).selectable(true));
    });
    if s.state == "pending"
        && s.user_code.is_none()
        && let Some(u) = opened
    {
        ui.hyperlink_to(
            l.t("Open the sign-in page again", "Rouvrir la page de connexion"),
            u,
        );
    }
}

/// Sign in…: the flow, the application registered in the tenant, the tenant, remember.
/// The sign-in form of a Salesforce org: the connected app's consumer key and its callback port.
fn salesforce_sign_in_ui(ui: &mut Ui, f: &mut SignInForm, l: Lang, t: &Tokens) {
    ui.label(RichText::new(l.t("Salesforce account", "Compte Salesforce")).font(theme::bold(13.0)));
    for (label, hint, value) in [
        (
            l.t("Consumer key", "Clé du consommateur"),
            l.t(
                "Empty: BICRAFT_SALESFORCE_CLIENT_ID. The consumer key of the connected app your org created for BIcraft (OAuth, PKCE, no secret).",
                "Vide : BICRAFT_SALESFORCE_CLIENT_ID. La clé du consommateur de l'application connectée que votre organisation a créée pour BIcraft (OAuth, PKCE, sans secret).",
            ),
            &mut f.client_id,
        ),
        (
            l.t("Callback port", "Port de rappel"),
            l.t(
                "The port of the app's callback URL http://localhost:<port>/. Empty: any free port.",
                "Le port de l'URL de rappel de l'application, http://localhost:<port>/. Vide : un port libre.",
            ),
            &mut f.redirect_port,
        ),
    ] {
        ui.horizontal(|ui| {
            let lb = ui.add_sized([110.0, 20.0], egui::Label::new(label));
            ui.add(crate::text_box::TextEdit::singleline(value).char_limit(512).desired_width(330.0))
                .labelled_by(lb.id)
                .on_hover_text(hint);
        });
    }
    ui.label(
        RichText::new(l.t(
            "The sign-in opens in the browser; BIcraft keeps the refresh token to renew the access token.",
            "La connexion s'ouvre dans le navigateur ; BIcraft garde le jeton d'actualisation pour renouveler le jeton d'accès.",
        ))
        .color(t.text_dim),
    );
}

fn sign_in_ui(ui: &mut Ui, f: &mut SignInForm, r: &Row, l: Lang, t: &Tokens) {
    ui.label(RichText::new(clip(&r.source, 100)).font(theme::bold(14.0)));
    if r.kind == "salesforce" {
        salesforce_sign_in_ui(ui, f, l, t);
    } else {
        entra_sign_in_ui(ui, f, l);
    }
    ui.checkbox(
        &mut f.remember,
        l.t(
            "Stay signed in (kept in this computer's credential store)",
            "Rester connecté (gardé dans le magasin d'informations d'identification de cet ordinateur)",
        ),
    );
}

/// The sign-in form of an organizational account (Microsoft Entra ID).
fn entra_sign_in_ui(ui: &mut Ui, f: &mut SignInForm, l: Lang) {
    ui.label(RichText::new(l.t("Organizational account", "Compte professionnel")).font(theme::bold(13.0)));
    ui.horizontal(|ui| {
        ui.radio_value(&mut f.device, false, l.t("In the browser", "Dans le navigateur"));
        ui.radio_value(
            &mut f.device,
            true,
            l.t("With a device code", "Avec un code d'appareil"),
        );
    });
    for (label, hint, value) in [
        (
            l.t("Application ID", "ID d'application"),
            l.t(
                "Empty: BICRAFT_SIGNIN_CLIENT_ID. The public client your organization registered for BIcraft.",
                "Vide : BICRAFT_SIGNIN_CLIENT_ID. Le client public que votre organisation a inscrit pour BIcraft.",
            ),
            &mut f.client_id,
        ),
        (
            l.t("Tenant", "Locataire"),
            l.t(
                "Empty: BICRAFT_SIGNIN_TENANT, else any organization.",
                "Vide : BICRAFT_SIGNIN_TENANT, sinon toute organisation.",
            ),
            &mut f.tenant,
        ),
        (
            l.t("Authority", "Autorité"),
            l.t(
                "Empty: BICRAFT_SIGNIN_AUTHORITY, else https://login.microsoftonline.com.",
                "Vide : BICRAFT_SIGNIN_AUTHORITY, sinon https://login.microsoftonline.com.",
            ),
            &mut f.authority,
        ),
    ] {
        ui.horizontal(|ui| {
            let lb = ui.add_sized([110.0, 20.0], egui::Label::new(label));
            ui.add(crate::text_box::TextEdit::singleline(value).char_limit(512).desired_width(330.0))
                .labelled_by(lb.id)
                .on_hover_text(hint);
        });
    }
}

fn edit_ui(ui: &mut Ui, e: &mut Edit, r: &Row, l: Lang, t: &Tokens) {
    ui.label(RichText::new(clip(&r.source, 100)).font(theme::bold(14.0)));
    ui.add_space(4.0);
    ui.label(RichText::new(l.t("Credentials", "Informations d'identification")).font(theme::bold(13.0)));
    let first = std::mem::take(&mut e.focus);
    if first {
        crate::text_box::focus_next(ui.ctx());
    }
    match r.kind.as_str() {
        "web" => crate::get_data::auth_fields(ui, &mut e.auth, &r.source, "bicraft-source-settings", l, t),
        "sqlserver" => {
            ui.horizontal(|ui| {
                let lb = ui.add_sized(
                    [110.0, 20.0],
                    egui::Label::new(l.t("Authentication", "Authentification")),
                );
                egui::ComboBox::from_id_salt("bicraft-source-settings-sql-auth")
                    .selected_text(e.sql_auth.text(l))
                    .width(330.0)
                    .show_ui(ui, |ui| {
                        for a in SqlAuth::ALL {
                            ui.selectable_value(&mut e.sql_auth, a, a.text(l));
                        }
                    })
                    .response
                    .labelled_by(lb.id);
            });
            if e.sql_auth == SqlAuth::WindowsCurrent {
                ui.label(
                    RichText::new(l.t(
                        "Signs in as you, through Windows (NTLM).",
                        "Connexion en votre nom, par Windows (NTLM).",
                    ))
                    .color(t.text_dim),
                );
            } else {
                ui.horizontal(|ui| {
                    let lb = ui.add_sized(
                        [110.0, 20.0],
                        egui::Label::new(if e.sql_auth == SqlAuth::WindowsAccount {
                            l.t("User (DOMAIN\\user)", "Utilisateur (DOMAINE\\utilisateur)")
                        } else {
                            l.t("User name", "Nom d'utilisateur")
                        }),
                    );
                    ui.add(
                        crate::text_box::TextEdit::singleline(&mut e.sql_user)
                            .char_limit(128)
                            .desired_width(330.0),
                    )
                    .labelled_by(lb.id);
                });
                ui.horizontal(|ui| {
                    let lb = ui.add_sized([110.0, 20.0], egui::Label::new(l.t("Password", "Mot de passe")));
                    ui.add(
                        crate::text_box::TextEdit::singleline(&mut e.sql_password.0)
                            .password(true)
                            .char_limit(128)
                            .desired_width(330.0),
                    )
                    .labelled_by(lb.id);
                });
                ui.label(
                    RichText::new(l.t(
                        "Empty: the credential stays as it is.",
                        "Vide : les informations d'identification restent telles quelles.",
                    ))
                    .color(t.text_dim),
                );
            }
            crate::get_data::authority_row(ui, &mut e.ca_file, false, l);
            ui.label(
                RichText::new(l.t(
                    "An organizational account (Azure SQL): use Sign in….",
                    "Un compte professionnel (Azure SQL) : utilisez Se connecter….",
                ))
                .color(t.text_dim),
            );
        }
        "cosmosdb" => {
            ui.horizontal(|ui| {
                let lb = ui.add_sized(
                    [110.0, 20.0],
                    egui::Label::new(l.t("Account key", "Clé de compte")),
                );
                ui.add(
                    crate::text_box::TextEdit::singleline(&mut e.token.0)
                        .password(true)
                        .char_limit(16 * 1024)
                        .desired_width(330.0),
                )
                .labelled_by(lb.id);
            });
            ui.label(
                RichText::new(l.t(
                    "A primary or secondary key of the account. Empty: the credential stays as it is. The key held is never shown.",
                    "Une clé primaire ou secondaire du compte. Vide : les informations d'identification restent telles quelles. La clé gardée n'est jamais affichée.",
                ))
                .color(t.text_dim),
            );
        }
        "snowflake" | "databricks" | "bigquery" | "googlesheets" | "googleanalytics" | "smartsheet"
        | "kusto" | "salesforce" | "resourcegraph" => {
            ui.horizontal(|ui| {
                let lb = ui.add_sized(
                    [110.0, 20.0],
                    egui::Label::new(l.t("Access token", "Jeton d'accès")),
                );
                ui.add(
                    crate::text_box::TextEdit::singleline(&mut e.token.0)
                        .password(true)
                        .char_limit(16 * 1024)
                        .desired_width(330.0),
                )
                .labelled_by(lb.id);
            });
            ui.label(
                RichText::new(if r.kind == "snowflake" {
                    l.t(
                        "A Snowflake programmatic access token. Empty: the credential stays as it is.",
                        "Un jeton d'accès programmatique Snowflake. Vide : les informations d'identification restent telles quelles.",
                    )
                } else if r.kind == "bigquery" {
                    l.t(
                        "A Google Cloud OAuth access token. Empty: the credential stays as it is.",
                        "Un jeton d'accès OAuth Google Cloud. Vide : les informations d'identification restent telles quelles.",
                    )
                } else if r.kind == "googlesheets" {
                    l.t(
                        "A Google OAuth access token with a Drive read scope, for every spreadsheet. Empty: the credential stays as it is.",
                        "Un jeton d'accès OAuth Google avec un droit de lecture Drive, pour toutes les feuilles de calcul. Vide : les informations d'identification restent telles quelles.",
                    )
                } else if r.kind == "googleanalytics" {
                    l.t(
                        "A Google OAuth access token with the analytics.readonly scope, for every property. Empty: the credential stays as it is.",
                        "Un jeton d'accès OAuth Google avec le droit analytics.readonly, pour toutes les propriétés. Vide : les informations d'identification restent telles quelles.",
                    )
                } else if r.kind == "smartsheet" {
                    l.t(
                        "A Smartsheet API access token, for every sheet and report. Empty: the credential stays as it is.",
                        "Un jeton d'accès à l'API Smartsheet, pour toutes les feuilles et tous les rapports. Vide : les informations d'identification restent telles quelles.",
                    )
                } else if r.kind == "salesforce" {
                    l.t(
                        "A Salesforce OAuth access token for the org, used as given until it expires. Empty: the credential stays as it is. Sign in… signs in and renews the token itself.",
                        "Un jeton d'accès OAuth Salesforce pour l'organisation, utilisé tel quel jusqu'à son expiration. Vide : les informations d'identification restent telles quelles. Se connecter… ouvre la session et renouvelle le jeton lui-même.",
                    )
                } else if r.kind == "kusto" {
                    l.t(
                        "A Microsoft Entra access token for the cluster, used as given until it expires. Empty: the credential stays as it is. Sign in… signs in and renews the token itself.",
                        "Un jeton d'accès Microsoft Entra pour le cluster, utilisé tel quel jusqu'à son expiration. Vide : les informations d'identification restent telles quelles. Se connecter… ouvre la session et renouvelle le jeton lui-même.",
                    )
                } else if r.kind == "resourcegraph" {
                    l.t(
                        "A Microsoft Entra access token for Azure Resource Manager, for every Resource Graph query, used as given until it expires. Empty: the credential stays as it is. Sign in… signs in and renews the token itself.",
                        "Un jeton d'accès Microsoft Entra pour Azure Resource Manager, pour toutes les requêtes Resource Graph, utilisé tel quel jusqu'à son expiration. Vide : les informations d'identification restent telles quelles. Se connecter… ouvre la session et renouvelle le jeton lui-même.",
                    )
                } else {
                    l.t(
                        "A Databricks personal access token. Empty: the credential stays as it is.",
                        "Un jeton d'accès personnel Databricks. Vide : les informations d'identification restent telles quelles.",
                    )
                })
                .color(t.text_dim),
            );
            if r.kind == "databricks" {
                ui.add_space(6.0);
                crate::large_results::switch(ui, &mut e.links, l, t);
            }
        }
        "azurestorage" => storage_ui(ui, e, r, l, t),
        "deltasharing" => {
            secret_line(ui, l.t("Bearer token", "Jeton du porteur"), &mut e.token);
            ui.label(
                RichText::new(l.t(
                    "The bearer token of the provider's profile file. Empty: the credential stays as it is. The token held is never shown.",
                    "Le jeton du porteur du fichier de profil du fournisseur. Vide : les informations d'identification restent telles quelles. Le jeton gardé n'est jamais affiché.",
                ))
                .color(t.text_dim),
            );
        }
        "fhir" => {
            secret_line(ui, l.t("Access token", "Jeton d'accès"), &mut e.token);
            ui.label(
                RichText::new(l.t(
                    "An organizational account's Microsoft Entra access token for the FHIR server, used as given until it expires. Empty: the credential stays as it is. Without a token, the server is read anonymously. The token held is never shown.",
                    "Un jeton d'accès Microsoft Entra d'un compte professionnel pour le serveur FHIR, utilisé tel quel jusqu'à son expiration. Vide : les informations d'identification restent telles quelles. Sans jeton, le serveur est lu de façon anonyme. Le jeton gardé n'est jamais affiché.",
                ))
                .color(t.text_dim),
            );
        }
        "amazonathena" => {
            aws_key_ui(ui, e, l);
            ui.label(
                RichText::new(l.t(
                    "An AWS access key that signs the DSN's requests in place of its own. Empty: the credential stays as it is. The secret held is never shown.",
                    "Une clé d'accès AWS qui signe les requêtes du DSN à la place de la sienne. Vide : les informations d'identification restent telles quelles. Le secret gardé n'est jamais affiché.",
                ))
                .color(t.text_dim),
            );
        }
        "opensearch" => opensearch_ui(ui, e, l, t, true),
        "elasticsearch" => opensearch_ui(ui, e, l, t, false),
        "atscale" | "analysisservices" => cube_ui(ui, e, r, l, t),
        "postgresql" | "mysql" | "mariadb" | "vertica" | "datavirtuality" | "db2" | "informix"
        | "saphana" | "clickhouse" | "exasol" | "netezza" | "oracle" | "starburst" | "spark" | "impala"
        | "hivellap" | "azurehivellap" => {
            let mariadb = r.kind == "mariadb";
            let vertica = r.kind == "vertica";
            let datavirtuality = r.kind == "datavirtuality";
            let my = r.kind == "mysql" || mariadb;
            let informix = r.kind == "informix";
            let db2 = r.kind == "db2" || informix;
            let hana = r.kind == "saphana";
            let clickhouse = r.kind == "clickhouse";
            let starburst = r.kind == "starburst";
            let exasol = r.kind == "exasol";
            let netezza = r.kind == "netezza";
            let oracle = r.kind == "oracle";
            let hive = matches!(r.kind.as_str(), "spark" | "impala" | "hivellap" | "azurehivellap");
            ui.horizontal(|ui| {
                let lb = ui.add_sized(
                    [110.0, 20.0],
                    egui::Label::new(l.t("User name", "Nom d'utilisateur")),
                );
                ui.add(
                    crate::text_box::TextEdit::singleline(&mut e.sql_user)
                        .char_limit(if db2 || hana || hive || clickhouse || starburst {
                            255
                        } else if vertica || datavirtuality || exasol || netezza || oracle {
                            128
                        } else if my {
                            80
                        } else {
                            63
                        })
                        .desired_width(330.0),
                )
                .labelled_by(lb.id);
            });
            ui.horizontal(|ui| {
                let lb = ui.add_sized([110.0, 20.0], egui::Label::new(l.t("Password", "Mot de passe")));
                ui.add(
                    crate::text_box::TextEdit::singleline(&mut e.sql_password.0)
                        .password(true)
                        .char_limit(1024)
                        .desired_width(330.0),
                )
                .labelled_by(lb.id);
            });
            ui.label(
                RichText::new(if informix {
                    l.t(
                        "An Informix user id and password. Empty: the credential stays as it is.",
                        "Un identifiant et un mot de passe Informix. Vide : les informations d'identification restent telles quelles.",
                    )
                } else if db2 {
                    l.t(
                        "A Db2 user id and password. Empty: the credential stays as it is.",
                        "Un identifiant et un mot de passe Db2. Vide : les informations d'identification restent telles quelles.",
                    )
                } else if hana {
                    l.t(
                        "An SAP HANA user and password. Empty: the credential stays as it is.",
                        "Un utilisateur et un mot de passe SAP HANA. Vide : les informations d'identification restent telles quelles.",
                    )
                } else if exasol {
                    l.t(
                        "An Exasol user and password. Empty: the credential stays as it is.",
                        "Un utilisateur et un mot de passe Exasol. Vide : les informations d'identification restent telles quelles.",
                    )
                } else if netezza {
                    l.t(
                        "An IBM Netezza user and password. Empty: the credential stays as it is.",
                        "Un utilisateur et un mot de passe IBM Netezza. Vide : les informations d'identification restent telles quelles.",
                    )
                } else if oracle {
                    l.t(
                        "An Oracle user and password. Empty: the credential stays as it is.",
                        "Un utilisateur et un mot de passe Oracle. Vide : les informations d'identification restent telles quelles.",
                    )
                } else if hive {
                    l.t(
                        "A Spark, Impala or Hive LLAP user and password. Empty: the credential stays as it is.",
                        "Un utilisateur et un mot de passe Spark, Impala ou Hive LLAP. Vide : les informations d'identification restent telles quelles.",
                    )
                } else if clickhouse {
                    l.t(
                        "A ClickHouse user and password. Empty: the credential stays as it is.",
                        "Un utilisateur et un mot de passe ClickHouse. Vide : les informations d'identification restent telles quelles.",
                    )
                } else if starburst {
                    l.t(
                        "A Starburst user and password (or a user alone). Empty: the credential stays as it is.",
                        "Un utilisateur et un mot de passe Starburst (ou un utilisateur seul). Vide : les informations d'identification restent telles quelles.",
                    )
                } else if vertica {
                    l.t(
                        "A Vertica user and password. Empty: the credential stays as it is.",
                        "Un utilisateur et un mot de passe Vertica. Vide : les informations d'identification restent telles quelles.",
                    )
                } else if datavirtuality {
                    l.t(
                        "A Data Virtuality user and password. Empty: the credential stays as it is.",
                        "Un utilisateur et un mot de passe Data Virtuality. Vide : les informations d'identification restent telles quelles.",
                    )
                } else if mariadb {
                    l.t(
                        "A MariaDB user and password. Empty: the credential stays as it is.",
                        "Un utilisateur et un mot de passe MariaDB. Vide : les informations d'identification restent telles quelles.",
                    )
                } else if my {
                    l.t(
                        "A MySQL user and password. Empty: the credential stays as it is.",
                        "Un utilisateur et un mot de passe MySQL. Vide : les informations d'identification restent telles quelles.",
                    )
                } else {
                    l.t(
                        "A PostgreSQL user and password. Empty: the credential stays as it is.",
                        "Un utilisateur et un mot de passe PostgreSQL. Vide : les informations d'identification restent telles quelles.",
                    )
                })
                .color(t.text_dim),
            );
            if crate::get_data::has_authority(&r.kind) {
                crate::get_data::authority_row(ui, &mut e.ca_file, false, l);
            }
        }
        _ => {
            ui.label(
                RichText::new(l.t(
                    "Files are read with this session's own access to them.",
                    "Les fichiers sont lus avec les droits de cette session.",
                ))
                .color(t.text_dim),
            );
        }
    }
    ui.add_space(6.0);
    if first {
        crate::text_box::focus_done(ui.ctx());
    }
    ui.horizontal(|ui| {
        let lb = ui.add_sized(
            [110.0, 20.0],
            egui::Label::new(l.t("Privacy level", "Niveau de confidentialité")),
        );
        egui::ComboBox::from_id_salt("bicraft-source-settings-privacy")
            .selected_text(privacy_text(e.privacy, l))
            .width(330.0)
            .show_ui(ui, |ui| {
                for lv in LEVELS {
                    ui.selectable_value(&mut e.privacy, Some(lv), privacy_text(Some(lv), l));
                }
            })
            .response
            .labelled_by(lb.id);
    });
    ui.label(RichText::new(l.t(
        "When a query combines sources, data of a source without a level is sent to no other source until you set one, data of an organizational source never goes to a public source or one without a level, and data of a private source to no other source, unless you chose to ignore privacy levels for this file (Options, Privacy).",
        "Quand une requête combine des sources, les données d'une source sans niveau ne sont envoyées à aucune autre source tant que vous n'en fixez pas un, celles d'une source d'organisation jamais à une source publique ou sans niveau, ni celles d'une source privée à une autre source, sauf si vous avez choisi d'ignorer les niveaux de confidentialité pour ce fichier (Options, Confidentialité).",
    ))
    .color(t.text_dim));
}

/// An Azure Storage account's credential: its kind (the one held, shown when the dialog opens)
/// and, for an account key, a token or a shared access signature, the secret, never shown back.
fn storage_ui(ui: &mut Ui, e: &mut Edit, r: &Row, l: Lang, t: &Tokens) {
    ui.horizontal(|ui| {
        let lb = ui.add_sized(
            [110.0, 20.0],
            egui::Label::new(l.t("Authentication", "Authentification")),
        );
        egui::ComboBox::from_id_salt("bicraft-source-settings-storage-auth")
            .selected_text(e.storage_auth.text(l))
            .width(330.0)
            .show_ui(ui, |ui| {
                for a in StorageAuth::ALL {
                    ui.selectable_value(&mut e.storage_auth, a, a.text(l));
                }
            })
            .response
            .labelled_by(lb.id);
    });
    let label = match e.storage_auth {
        StorageAuth::Key => Some(l.t("Account key", "Clé de compte")),
        StorageAuth::Organizational => Some(l.t("Access token", "Jeton d'accès")),
        StorageAuth::Sas => Some(l.t("SAS token", "Jeton SAS")),
        StorageAuth::Anonymous => None,
    };
    if let Some(label) = label {
        ui.horizontal(|ui| {
            let lb = ui.add_sized([110.0, 20.0], egui::Label::new(label));
            ui.add(
                crate::text_box::TextEdit::singleline(&mut e.token.0)
                    .password(true)
                    .char_limit(16 * 1024)
                    .desired_width(330.0),
            )
            .labelled_by(lb.id);
        });
    }
    let held = StorageAuth::from_listed(r.credential.as_deref());
    let note = match e.storage_auth {
        StorageAuth::Anonymous => l.t(
            "Anonymous: requests carry no credential (public containers only; Azure Table Storage has no anonymous access).",
            "Anonyme : les requêtes ne portent aucune information d'identification (conteneurs publics seulement ; Azure Table Storage n'a pas d'accès anonyme).",
        ),
        StorageAuth::Organizational => l.t(
            "A Microsoft Entra access token for Azure Storage, used as given until it expires. Empty: the credential stays as it is; Sign in… signs in and renews the token itself.",
            "Un jeton d'accès Microsoft Entra pour Azure Storage, utilisé tel quel jusqu'à son expiration. Vide : les informations d'identification restent telles quelles ; Se connecter… ouvre la session et renouvelle le jeton lui-même.",
        ),
        _ if r.credential.is_some() && e.storage_auth == held => l.t(
            "Empty: the credential stays as it is. The secret held is never shown.",
            "Vide : les informations d'identification restent telles quelles. Le secret gardé n'est jamais affiché.",
        ),
        _ => l.t(
            "Type it to change the credential; nothing changes while it is empty.",
            "Saisissez-le pour changer les informations d'identification ; rien ne change tant qu'il est vide.",
        ),
    };
    ui.label(RichText::new(note).color(t.text_dim));
}

/// A labelled line of text.
fn text_line(ui: &mut Ui, label: &str, value: &mut String, limit: usize) {
    ui.horizontal(|ui| {
        let lb = ui.add_sized([110.0, 20.0], egui::Label::new(label));
        ui.add(
            crate::text_box::TextEdit::singleline(value)
                .char_limit(limit)
                .desired_width(330.0),
        )
        .labelled_by(lb.id);
    });
}

/// A labelled secret, never shown.
fn secret_line(ui: &mut Ui, label: &str, s: &mut Secret) {
    ui.horizontal(|ui| {
        let lb = ui.add_sized([110.0, 20.0], egui::Label::new(label));
        ui.add(
            crate::text_box::TextEdit::singleline(&mut s.0)
                .password(true)
                .char_limit(16 * 1024)
                .desired_width(330.0),
        )
        .labelled_by(lb.id);
    });
}

/// An AWS access key: its id, its secret and an optional session token.
fn aws_key_ui(ui: &mut Ui, e: &mut Edit, l: Lang) {
    text_line(
        ui,
        l.t("Access key ID", "ID de clé d'accès"),
        &mut e.sql_user,
        128,
    );
    secret_line(
        ui,
        l.t("Secret access key", "Clé d'accès secrète"),
        &mut e.sql_password,
    );
    secret_line(ui, l.t("Session token", "Jeton de session"), &mut e.session_token);
}

/// An OpenSearch cluster's credential: anonymous, a user name and password, or (`aws`) an AWS
/// access key and its region; an Elasticsearch cluster's: the first two.
fn opensearch_ui(ui: &mut Ui, e: &mut Edit, l: Lang, t: &Tokens, aws: bool) {
    ui.horizontal(|ui| {
        let lb = ui.add_sized(
            [110.0, 20.0],
            egui::Label::new(l.t("Authentication", "Authentification")),
        );
        egui::ComboBox::from_id_salt("bicraft-source-settings-search-auth")
            .selected_text(e.search_auth.text(l))
            .width(330.0)
            .show_ui(ui, |ui| {
                for a in SearchAuth::ALL
                    .into_iter()
                    .filter(|a| aws || *a != SearchAuth::Aws)
                {
                    ui.selectable_value(&mut e.search_auth, a, a.text(l));
                }
            })
            .response
            .labelled_by(lb.id);
    });
    let note = match e.search_auth {
        SearchAuth::Anonymous => l.t(
            "Anonymous: requests carry no credential.",
            "Anonyme : les requêtes ne portent aucune information d'identification.",
        ),
        SearchAuth::Basic => {
            text_line(ui, l.t("User name", "Nom d'utilisateur"), &mut e.sql_user, 255);
            secret_line(ui, l.t("Password", "Mot de passe"), &mut e.sql_password);
            l.t(
                "Sent over HTTPS only. Empty: the credential stays as it is.",
                "Envoyé en HTTPS seulement. Vide : les informations d'identification restent telles quelles.",
            )
        }
        SearchAuth::Aws => {
            aws_key_ui(ui, e, l);
            text_line(ui, l.t("Region", "Région"), &mut e.region, 64);
            l.t(
                "Signs each request, over HTTPS only; the region empty: the one the host names. Empty key: the credential stays as it is.",
                "Signe chaque requête, en HTTPS seulement ; région vide : celle que nomme l'hôte. Clé vide : les informations d'identification restent telles quelles.",
            )
        }
    };
    ui.label(RichText::new(note).color(t.text_dim));
}

/// The [`Source`] whose credential kinds an AtScale or Analysis Services row offers.
fn cube_source(kind: &str) -> Source {
    if kind == "atscale" {
        Source::AtScale
    } else {
        Source::AnalysisServices
    }
}

/// An AtScale or Analysis Services endpoint's credential: its kind (the one held, shown when the
/// dialog opens), then a user name and password or a token, never shown back; anonymous access
/// (Analysis Services only) has no field.
fn cube_ui(ui: &mut Ui, e: &mut Edit, r: &Row, l: Lang, t: &Tokens) {
    let source = cube_source(&r.kind);
    let offered = CubeAuth::offered(source);
    if !offered.contains(&e.cube_auth) {
        e.cube_auth = CubeAuth::Basic;
    }
    ui.horizontal(|ui| {
        let lb = ui.add_sized(
            [110.0, 20.0],
            egui::Label::new(l.t("Authentication", "Authentification")),
        );
        egui::ComboBox::from_id_salt("bicraft-source-settings-cube-auth")
            .selected_text(e.cube_auth.text(source, l))
            .width(330.0)
            .show_ui(ui, |ui| {
                for a in offered {
                    ui.selectable_value(&mut e.cube_auth, *a, a.text(source, l));
                }
            })
            .response
            .labelled_by(lb.id);
    });
    let note = match e.cube_auth {
        CubeAuth::Basic => {
            text_line(ui, l.t("User name", "Nom d'utilisateur"), &mut e.sql_user, 255);
            secret_line(ui, l.t("Password", "Mot de passe"), &mut e.sql_password);
            l.t(
                "Sent over HTTPS only. Empty user name: the credential stays as it is. The password held is never shown.",
                "Envoyés en HTTPS seulement. Nom d'utilisateur vide : les informations d'identification restent telles quelles. Le mot de passe gardé n'est jamais affiché.",
            )
        }
        CubeAuth::Token => {
            secret_line(ui, CubeAuth::Token.text(source, l), &mut e.token);
            l.t(
                "Sent over HTTPS only. Empty: the credential stays as it is. The token held is never shown.",
                "Envoyé en HTTPS seulement. Vide : les informations d'identification restent telles quelles. Le jeton gardé n'est jamais affiché.",
            )
        }
        CubeAuth::Anonymous => l.t(
            "Anonymous: requests carry no credential.",
            "Anonyme : les requêtes ne portent aucune information d'identification.",
        ),
    };
    ui.label(RichText::new(note).color(t.text_dim));
}

fn start_edit(app: &mut App, i: usize) {
    let Some(d) = app.cmd.source_settings.as_mut() else {
        return;
    };
    let Some(r) = d.rows.as_ref().and_then(|rows| rows.get(i)) else {
        return;
    };
    d.selected = Some(i);
    d.edit = Some(Edit {
        row: i,
        auth: WebAuth {
            method: WebMethod::from_name(r.credential.as_deref().unwrap_or("anonymous")),
            ..WebAuth::default()
        },
        sql_auth: if r.credential.as_deref() == Some("windows") {
            SqlAuth::WindowsCurrent
        } else {
            SqlAuth::Login
        },
        storage_auth: StorageAuth::from_listed(r.credential.as_deref()),
        search_auth: match r.credential.as_deref() {
            Some("basic") => SearchAuth::Basic,
            Some("aws_sigv4") => SearchAuth::Aws,
            _ => SearchAuth::Anonymous,
        },
        cube_auth: match r.credential.as_deref() {
            Some("token") => CubeAuth::Token,
            Some("anonymous") => CubeAuth::Anonymous,
            _ => CubeAuth::Basic,
        },
        links: r.links.unwrap_or(false),
        privacy: LEVELS.into_iter().find(|lv| r.privacy.as_deref() == Some(*lv)),
        focus: true,
        ..Edit::default()
    });
    d.sign_in = None;
}

/// The `kind` the commands take for a row.
pub(crate) fn command_kind(kind: &str) -> &'static str {
    crate::prefs::PRIVACY_KINDS
        .iter()
        .copied()
        .find(|k| *k == kind)
        .unwrap_or("file")
}

/// An Azure Cosmos DB account's endpoint as `source.credentials` takes it: the list names the
/// account by its host (`:port` when not 443), the key is held by that same host whatever the
/// scheme.
fn cosmos_url(source: &str) -> String {
    if source.contains("://") {
        source.to_string()
    } else {
        format!("https://{source}/")
    }
}

fn send(app: &mut App, id: &'static str, params: Value) {
    if let Some(d) = app.cmd.source_settings.as_mut() {
        d.pending = d.pending.saturating_add(1);
    }
    app.run(Call { id, params }, Then::SourceSettings(Step::Saved));
}

/// OK: the credential (when one is typed or the kind changed) and the privacy level (when it
/// changed).
fn save(app: &mut App) {
    let Some(d) = app.cmd.source_settings.as_mut() else {
        return;
    };
    let Some(mut e) = d.edit.take() else { return };
    let Some(r) = d.rows.as_ref().and_then(|rows| rows.get(e.row)).cloned() else {
        return;
    };
    let mut calls = Vec::new();
    let mut chosen = None;
    match r.kind.as_str() {
        "web" => {
            let was = WebMethod::from_name(r.credential.as_deref().unwrap_or("anonymous"));
            let typed = !e.auth.password.is_empty() || !e.auth.key.is_empty() || !e.auth.token.is_empty();
            if typed
                || e.auth.method != was
                || (r.credential.is_none() && e.auth.method == WebMethod::Anonymous)
            {
                calls.push((CREDENTIALS, e.auth.take_params(&r.source)));
            }
        }
        // an account key, a token or a signature typed; anonymous access chosen anew
        "azurestorage"
            if !e.token.is_empty()
                || (e.storage_auth == StorageAuth::Anonymous
                    && r.credential.as_deref() != Some("anonymous")) =>
        {
            calls.push((
                CREDENTIALS,
                crate::get_data::storage_credentials(&r.source, e.storage_auth, &mut e.token),
            ));
        }
        "salesforce" if !e.token.is_empty() => {
            let token = std::mem::take(&mut e.token).0;
            calls.push((
                CREDENTIALS,
                json!({"kind": "salesforce", "url": r.source, "token": token.trim()}),
            ));
        }
        "cosmosdb" if !e.token.is_empty() => {
            let key = std::mem::take(&mut e.token).0;
            calls.push((
                CREDENTIALS,
                json!({"kind": "cosmosdb", "url": cosmos_url(&r.source), "key": key.trim()}),
            ));
        }
        "deltasharing" if !e.token.is_empty() => {
            let token = std::mem::take(&mut e.token).0;
            calls.push((
                CREDENTIALS,
                json!({"kind": "deltasharing", "url": r.source, "token": token.trim()}),
            ));
        }
        "fhir" if !e.token.is_empty() => {
            let token = std::mem::take(&mut e.token).0;
            calls.push((
                CREDENTIALS,
                json!({"kind": "fhir", "url": r.source, "authentication": "organizational", "token": token.trim()}),
            ));
        }
        "amazonathena" if !e.sql_user.trim().is_empty() => {
            let mut p = json!({
                "kind": "amazonathena",
                "dsn": r.source,
                "access_key_id": e.sql_user.trim(),
                "secret_access_key": std::mem::take(&mut e.sql_password).0.trim(),
            });
            let session = std::mem::take(&mut e.session_token).0;
            if !session.trim().is_empty() {
                p["session_token"] = json!(session.trim());
            }
            calls.push((CREDENTIALS, p));
        }
        // anonymous access chosen anew; a user name or an access key typed
        "opensearch"
            if (e.search_auth == SearchAuth::Anonymous && r.credential.as_deref() != Some("anonymous"))
                || (e.search_auth != SearchAuth::Anonymous && !e.sql_user.trim().is_empty()) =>
        {
            let mut p =
                json!({"kind": "opensearch", "server": r.source, "authentication": e.search_auth.name()});
            match e.search_auth {
                SearchAuth::Anonymous => {}
                SearchAuth::Basic => {
                    p["user"] = json!(e.sql_user.trim());
                    p["password"] = json!(std::mem::take(&mut e.sql_password).0);
                }
                SearchAuth::Aws => {
                    p["access_key_id"] = json!(e.sql_user.trim());
                    p["secret_access_key"] = json!(std::mem::take(&mut e.sql_password).0.trim());
                    let session = std::mem::take(&mut e.session_token).0;
                    if !session.trim().is_empty() {
                        p["session_token"] = json!(session.trim());
                    }
                    if !e.region.trim().is_empty() {
                        p["region"] = json!(e.region.trim());
                    }
                }
            }
            calls.push((CREDENTIALS, p));
        }
        // anonymous access chosen anew; a user name typed
        "elasticsearch"
            if (e.search_auth == SearchAuth::Anonymous && r.credential.as_deref() != Some("anonymous"))
                || (e.search_auth == SearchAuth::Basic && !e.sql_user.trim().is_empty()) =>
        {
            let mut p =
                json!({"kind": "elasticsearch", "url": r.source, "authentication": e.search_auth.name()});
            if e.search_auth == SearchAuth::Basic {
                p["user"] = json!(e.sql_user.trim());
                p["password"] = json!(std::mem::take(&mut e.sql_password).0);
            }
            calls.push((CREDENTIALS, p));
        }
        // a user name or a token typed; anonymous access chosen anew (Analysis Services)
        "atscale" | "analysisservices" => {
            let mut p = json!({"kind": r.kind, "server": r.source, "authentication": "basic"});
            match e.cube_auth {
                CubeAuth::Basic if !e.sql_user.trim().is_empty() => {
                    p["user"] = json!(e.sql_user.trim());
                    p["password"] = json!(std::mem::take(&mut e.sql_password).0);
                    calls.push((CREDENTIALS, p));
                }
                CubeAuth::Token if !e.token.is_empty() => {
                    p["authentication"] = json!("token");
                    p["token"] = json!(std::mem::take(&mut e.token).0.trim());
                    calls.push((CREDENTIALS, p));
                }
                CubeAuth::Anonymous
                    if r.kind == "analysisservices" && r.credential.as_deref() != Some("anonymous") =>
                {
                    p["authentication"] = json!("anonymous");
                    calls.push((CREDENTIALS, p));
                }
                _ => {}
            }
        }
        "resourcegraph" if !e.token.is_empty() => {
            let token = std::mem::take(&mut e.token).0;
            calls.push((
                CREDENTIALS,
                json!({"kind": "resourcegraph", "token": token.trim()}),
            ));
        }
        "databricks" if !e.token.is_empty() || r.links.is_some_and(|on| on != e.links) => {
            let token = std::mem::take(&mut e.token).0;
            let mut p = json!({"kind": "databricks", "server": r.source});
            if !token.trim().is_empty() {
                p["token"] = json!(token.trim());
            }
            if r.links != Some(e.links) {
                p["external_links"] = json!(e.links);
                chosen = Some((r.source.to_lowercase(), e.links));
            }
            calls.push((CREDENTIALS, p));
        }
        "snowflake" | "bigquery" | "googlesheets" | "googleanalytics" | "smartsheet" | "kusto"
            if !e.token.is_empty() =>
        {
            let token = std::mem::take(&mut e.token).0;
            calls.push((
                CREDENTIALS,
                json!({"kind": r.kind, "server": r.source, "token": token.trim()}),
            ));
        }
        "postgresql" | "mysql" | "mariadb" | "vertica" | "datavirtuality" | "db2" | "informix"
        | "saphana" | "clickhouse" | "exasol" | "netezza" | "oracle" | "starburst" | "spark" | "impala"
        | "hivellap" | "azurehivellap"
            if !e.sql_user.trim().is_empty() =>
        {
            let mut p = json!({
                "kind": r.kind,
                "server": r.source,
                "user": e.sql_user.trim(),
                "password": std::mem::take(&mut e.sql_password).0,
            });
            if crate::get_data::has_authority(&r.kind) && !e.ca_file.trim().is_empty() {
                p["ca_file"] = json!(e.ca_file.trim());
            }
            calls.push((CREDENTIALS, p));
        }
        "sqlserver" if e.sql_auth == SqlAuth::WindowsCurrent || !e.sql_user.trim().is_empty() => {
            let mut p = json!({"kind": "sqlserver", "server": r.source});
            if e.sql_auth != SqlAuth::Login {
                p["authentication"] = json!("windows");
            }
            if e.sql_auth != SqlAuth::WindowsCurrent {
                p["user"] = json!(e.sql_user.trim());
                p["password"] = json!(std::mem::take(&mut e.sql_password).0);
            }
            if !e.ca_file.trim().is_empty() {
                p["ca_file"] = json!(e.ca_file.trim());
            }
            calls.push((CREDENTIALS, p));
        }
        _ => {}
    }
    if e.privacy
        != r.privacy
            .as_deref()
            .and_then(|p| LEVELS.into_iter().find(|lv| *lv == p))
    {
        match e.privacy {
            Some(lv) => calls.push((
                PRIVACY,
                json!({"kind": command_kind(&r.kind), "source": r.source, "level": lv}),
            )),
            None => calls.push((
                PRIVACY,
                json!({"kind": command_kind(&r.kind), "source": r.source, "clear": true}),
            )),
        }
    }
    if let Some((workspace, on)) = chosen {
        app.cmd.workspace_links.insert(workspace, on);
    }
    for (id, p) in calls {
        send(app, id, p);
    }
}

/// Clear Permissions: the source's credential and privacy level.
fn clear(app: &mut App, i: usize) {
    let Some(r) = app
        .cmd
        .source_settings
        .as_ref()
        .and_then(|d| d.rows.as_ref())
        .and_then(|rows| rows.get(i))
        .cloned()
    else {
        return;
    };
    if let Some(d) = app.cmd.source_settings.as_mut() {
        d.edit = None;
    }
    if signed_in(&r) {
        send(app, SIGN_OUT, source_params(&r));
    } else if r.credential.is_some() {
        let p = match r.kind.as_str() {
            "sqlserver" => json!({"kind": "sqlserver", "server": r.source, "clear": true}),
            "postgresql" => json!({"kind": "postgresql", "server": r.source, "clear": true}),
            "mysql" => json!({"kind": "mysql", "server": r.source, "clear": true}),
            "mariadb" => json!({"kind": "mariadb", "server": r.source, "clear": true}),
            "vertica" => json!({"kind": "vertica", "server": r.source, "clear": true}),
            "datavirtuality" => json!({"kind": "datavirtuality", "server": r.source, "clear": true}),
            "db2" => json!({"kind": "db2", "server": r.source, "clear": true}),
            "informix" => json!({"kind": "informix", "server": r.source, "clear": true}),
            "saphana" => json!({"kind": "saphana", "server": r.source, "clear": true}),
            "clickhouse" => json!({"kind": "clickhouse", "server": r.source, "clear": true}),
            "exasol" => json!({"kind": "exasol", "server": r.source, "clear": true}),
            "netezza" => json!({"kind": "netezza", "server": r.source, "clear": true}),
            "oracle" => json!({"kind": "oracle", "server": r.source, "clear": true}),
            "starburst" => json!({"kind": "starburst", "server": r.source, "clear": true}),
            "opensearch" => json!({"kind": "opensearch", "server": r.source, "clear": true}),
            "elasticsearch" => json!({"kind": "elasticsearch", "url": r.source, "clear": true}),
            "spark" | "impala" | "hivellap" | "azurehivellap" => {
                json!({"kind": r.kind, "server": r.source, "clear": true})
            }
            "snowflake" | "databricks" | "bigquery" | "googlesheets" | "googleanalytics" | "smartsheet"
            | "kusto" => {
                json!({"kind": r.kind, "server": r.source, "clear": true})
            }
            "azurestorage" => json!({"kind": "azurestorage", "account": r.source, "clear": true}),
            "salesforce" => json!({"kind": "salesforce", "url": r.source, "clear": true}),
            "cosmosdb" => json!({"kind": "cosmosdb", "url": cosmos_url(&r.source), "clear": true}),
            "resourcegraph" => json!({"kind": "resourcegraph", "clear": true}),
            "amazonathena" => json!({"kind": "amazonathena", "dsn": r.source, "clear": true}),
            "deltasharing" => json!({"kind": "deltasharing", "url": r.source, "clear": true}),
            "fhir" => json!({"kind": "fhir", "url": r.source, "clear": true}),
            "atscale" | "analysisservices" => json!({"kind": r.kind, "server": r.source, "clear": true}),
            _ => json!({"kind": "web", "url": r.source, "clear": true}),
        };
        send(app, CREDENTIALS, p);
    }
    if r.privacy.is_some() {
        send(
            app,
            PRIVACY,
            json!({"kind": command_kind(&r.kind), "source": r.source, "clear": true}),
        );
    }
}
