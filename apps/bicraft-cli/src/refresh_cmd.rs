//! `bicraft-cli refresh PATH [--allow-connector databricks]... [--table T]... [--external-links | --no-external-links]
//! [--data-root DIR] [--backup] [--full] [--apply-refresh-policy] [--effective-date yyyy-MM-dd]
//! [--partition NAME]...`: `model.refresh` on a PBIX file (the new rows go into its
//! `DataModel`) or a PBIP project. Exit 1 when it fails, or when a calculated table or column could
//! not be computed (the rows are written, and the result lists it in `not_computed`).
//!
//! The Databricks token comes from `BICRAFT_DATABRICKS_TOKEN`, the Snowflake token from
//! `BICRAFT_SNOWFLAKE_TOKEN` or the file `BICRAFT_SNOWFLAKE_TOKEN_FILE` names; when it is unset
//! and the console is interactive, it is asked for once, masked, when the first request is made.
//! A token is never taken from the command line, printed or written.

use std::io::IsTerminal;
use std::sync::Arc;

use bicraft_engine::{
    DatabricksToken, Session, SnowflakeToken, SnowflakeTokenSource, TokenSource, Writing,
    snowflake_token_from_env, token_from_env,
};
use serde_json::{Value, json};

use super::{Failure, INVALID, OK, open_with, print_json, usage, value};

/// The token of the environment, else a masked prompt on an interactive console.
fn token() -> Result<DatabricksToken, String> {
    match token_from_env() {
        Ok(t) => Ok(t),
        Err(why) if std::io::stdin().is_terminal() && std::io::stderr().is_terminal() => {
            let text = rpassword::prompt_password("Databricks token (input hidden): ")
                .map_err(|e| format!("{why} (the prompt failed: {e})"))?;
            DatabricksToken::new(&text).ok_or(why)
        }
        Err(why) => Err(why),
    }
}

/// The Snowflake token of the environment (variable or file), else a masked prompt on an
/// interactive console.
fn snowflake_token() -> Result<SnowflakeToken, String> {
    match snowflake_token_from_env() {
        Ok(t) => Ok(t),
        Err(why) if std::io::stdin().is_terminal() && std::io::stderr().is_terminal() => {
            let text = rpassword::prompt_password("Snowflake programmatic access token (input hidden): ")
                .map_err(|e| format!("{why} (the prompt failed: {e})"))?;
            SnowflakeToken::new(&text).ok_or(why)
        }
        Err(why) => Err(why),
    }
}

pub(crate) fn refresh(args: &[String]) -> Result<u8, Failure> {
    let mut positional: Vec<String> = Vec::new();
    let mut params = serde_json::Map::new();
    let mut connectors: Vec<Value> = Vec::new();
    let mut tables: Vec<Value> = Vec::new();
    let mut partitions: Vec<Value> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--allow-connector" => connectors.push(json!(value(&mut it, a)?)),
            "--table" => tables.push(json!(value(&mut it, a)?)),
            "--partition" => partitions.push(json!(value(&mut it, a)?)),
            "--apply-refresh-policy" => {
                params.insert("apply_refresh_policy".into(), json!(true));
            }
            "--effective-date" => {
                params.insert("effective_date".into(), json!(value(&mut it, a)?));
            }
            "--backup" => {
                params.insert("backup".into(), json!(true));
            }
            "--full" => {
                params.insert("full".into(), json!(true));
            }
            "--external-links" => {
                params.insert("external_links".into(), json!(true));
            }
            "--no-external-links" => {
                params.insert("external_links".into(), json!(false));
            }
            "--data-root" => {
                params.insert("data_root".into(), json!(value(&mut it, a)?));
            }
            "--token" => {
                return Err(usage(
                    "the token is never passed on the command line: set BICRAFT_DATABRICKS_TOKEN or \
                     BICRAFT_SNOWFLAKE_TOKEN (or let bicraft ask for it)",
                ));
            }
            other if other.starts_with("--") => return Err(usage(format!("unknown option `{other}`"))),
            other => positional.push(other.to_string()),
        }
    }
    let [path] = positional.as_slice() else {
        return Err(usage(
            "refresh needs one PATH (a .pbix file, a .pbip file or a project folder)",
        ));
    };
    if !connectors.is_empty() {
        params.insert("allow_connectors".into(), Value::Array(connectors));
    }
    let named: Vec<String> = tables
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    if !tables.is_empty() {
        params.insert("tables".into(), Value::Array(tables));
    }
    if !partitions.is_empty() {
        params.insert("partitions".into(), Value::Array(partitions));
    }
    let mut session = Session::new();
    session.token_source = Some(TokenSource(Arc::new(token)));
    session.snowflake_token_source = Some(SnowflakeTokenSource(Arc::new(snowflake_token)));
    say_how_far(&mut session);
    open_with(&mut session, path, None)?;
    let v = session
        .execute("model.refresh", &Value::Object(params))
        .map_err(|e| {
            let hinted = named
                .iter()
                .fold(e, |e, t| crate::hints::closest_name(&session, t, e));
            (INVALID, hinted)
        })?;
    print_json(&v);
    // (the rows are written, but a schedule must not take for whole what is not)
    let lacking = v
        .get("not_computed")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    if lacking > 0 {
        eprintln!(
            "bicraft: the refresh is incomplete: {lacking} calculated tables or columns were not computed"
        );
        return Ok(INVALID);
    }
    Ok(OK)
}

/// How often the rows read are said on a terminal.
const ROWS_EVERY: std::time::Duration = std::time::Duration::from_secs(3);

/// Whether [`ROWS_EVERY`] has gone by since `last`, which is then now.
fn is_time(last: &std::sync::Mutex<std::time::Instant>) -> bool {
    let mut last = last.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let is = last.elapsed() >= ROWS_EVERY;
    if is {
        *last = std::time::Instant::now();
    }
    is
}

/// Says what a long save or refresh does, table after table, to who watches the terminal.
pub(crate) fn say_how_far(session: &mut Session) {
    if !std::io::stderr().is_terminal() {
        return;
    }
    let last = std::sync::Mutex::new(std::time::Instant::now());
    session.set_writing(move |now| match now {
        // (a line every few seconds, whatever the tables)
        Writing::Read(..) if !is_time(&last) => {}
        Writing::Loading(table) => eprintln!("loading {table}…"),
        Writing::Read(table, rows) => eprintln!("loading {table}, rows read: {rows}…"),
        Writing::Table(table, rows) => eprintln!("writing {table}, rows: {rows}…"),
        Writing::File => eprintln!("putting the file together…"),
        // (a refresh draws nothing)
        Writing::Drawing(..) => {}
    });
}
