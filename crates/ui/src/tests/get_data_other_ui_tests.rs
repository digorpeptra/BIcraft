//! Get data › ODBC, Dynamics NAV, Python script, R script and PDF (G21, G58) through the
//! accessibility tree, on an engine session whose connectors talk to the fakes of
//! `bicraft-postgres` and `bicraft-webdata` (never a real server) or read a PDF file this module
//! writes: each entry writes its function, signs in with its Basic credential (kept out of the
//! history), lists, previews and loads rows; a script runs only once the user allows it.

use std::path::{Path, PathBuf};

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::steps;
use super::get_data_ui_tests::{
    app, app_on, click, count_sent, has_table, item_m, last_sent, listed, pg_answer, preview_rows, previewed,
    session, text_input, type_into, until,
};
use crate::App;

/// The gallery's problem once the dialog is idle again.
fn refused(a: &App) -> bool {
    a.cmd
        .get_data
        .as_ref()
        .is_some_and(|d| !d.busy && d.problem.is_some())
}

/// ODBC (G21, G58): the entry takes a connection string and a Basic credential, which Connect
/// stores through `source.credentials {kind: odbc}` (kept as the PostgreSQL connector's sign-in,
/// the password out of the history), then lists the database through `source.navigate {kind:
/// odbc}`, each item an `Odbc.DataSource` query that previews and loads with the mapped
/// connector allowed.
#[test]
fn the_odbc_entry_signs_in_lists_and_loads_through_the_mapped_connector() {
    use bicraft_postgres::fake;
    let srv = fake::start(fake::Script::new(
        "reader",
        "s3cret!",
        std::sync::Arc::new(pg_answer),
    ))
    .unwrap();
    let mut h = app_on(|| {
        let mut s = session();
        s.pg_settings = Some(bicraft_engine::PgSettings {
            extra_roots: bicraft_postgres::tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..bicraft_engine::PgSettings::default()
        });
        s
    });
    click(&mut h, "Get data");
    click(&mut h, "ODBC");
    assert!(h.get_by_label("Connect").accesskit_node().is_disabled());
    let server = srv.server();
    let (host, port) = server.rsplit_once(':').unwrap();
    let cs = format!("driver={{PostgreSQL Unicode}};server={host};port={port};database=shop");
    type_into(&mut h, "Connection string", &cs);
    h.get_by(|n| n.role() == Role::MultilineTextInput && n.label().as_deref() == Some("SQL statement"));
    type_into(&mut h, "User name", "reader");
    h.get_by(|n| n.role() == Role::PasswordInput && n.label().as_deref() == Some("Password"));
    type_into(&mut h, "Password", "s3cret!");
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the login");
    assert_eq!(
        (
            c["kind"].as_str(),
            c["connection_string"].as_str(),
            c["user"].as_str()
        ),
        (Some("odbc"), Some(cs.as_str()), Some("reader")),
        "{c}"
    );
    assert_eq!(c["password"], Value::Null, "the history keeps no password: {c}");
    let d = h.state().cmd.get_data.clone().unwrap();
    assert!(d.other.password.is_empty() && !format!("{d:?}").contains("s3cret!"));
    until(&mut h, "the items", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p, json!({"kind": "odbc", "connection_string": cs}));
    let m = item_m(h.state(), "public.orders");
    assert!(
        m.contains("Odbc.DataSource(") && m.contains("[Schema=\"public\",Item=\"orders\"]"),
        "{m}"
    );
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("public.orders  (table)"))
        .click();
    steps(&mut h, 3);
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["allow_connectors"], json!(["postgresql"]), "{p}");
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    h.get_by_label("Load public.orders").click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| {
        has_table(a, "public orders")
    });
    assert!(srv.seen().logins.iter().all(|(u, _, _)| u == "reader"));
}

/// Dynamics NAV (G21, G58): Connect waits for the URL and the company, stores the Basic
/// credential typed for the URL (`source.credentials {kind: web, authentication: basic}`, the
/// key out of the history), then lists the company's web services through `source.navigate
/// {kind: dynamics_nav}`; a service previews and loads through the OData connector.
#[test]
fn the_dynamics_nav_entry_signs_in_with_basic_and_loads_a_web_service() {
    use bicraft_webdata::fake;
    let srv = fake::start_dynamics().unwrap();
    let url = srv.url("/nav/BC/ODataV4/");
    let mut h = app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "Dynamics NAV");
    type_into(&mut h, "URL", &url);
    assert!(
        h.get_by_label("Connect").accesskit_node().is_disabled(),
        "a company is needed"
    );
    type_into(&mut h, "Company", fake::NAV_COMPANY);
    type_into(&mut h, "User name", fake::NAV_USER);
    type_into(&mut h, "Password", fake::NAV_KEY);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the credential");
    assert_eq!(
        (
            c["kind"].as_str(),
            c["authentication"].as_str(),
            c["url"].as_str()
        ),
        (Some("web"), Some("basic"), Some(url.as_str())),
        "{c}"
    );
    assert_eq!(c["password"], Value::Null, "the history keeps no key: {c}");
    until(&mut h, "the web services", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(
        p,
        json!({"kind": "dynamics_nav", "url": url, "company": fake::NAV_COMPANY})
    );
    assert!(item_m(h.state(), "Customer").contains("DynamicsNav.Contents("));
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Customer  (table)"))
        .click();
    steps(&mut h, 3);
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["allow_connectors"], json!(["odata"]), "{p}");
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 3);
    h.get_by_label("Load Customer").click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "Customer"));
}

/// Whether Python with pandas runs here (the interpreter the engine would start without
/// `BICRAFT_PYTHON_HOME`); prints a note when not.
fn python_with_pandas() -> bool {
    if std::env::var_os("BICRAFT_PYTHON_HOME").is_some_and(|h| !h.is_empty()) {
        eprintln!("note: BICRAFT_PYTHON_HOME is set; the Python script run is skipped");
        return false;
    }
    let exe = if cfg!(windows) { "python" } else { "python3" };
    let ok = std::process::Command::new(exe)
        .args(["-c", "import pandas"])
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("note: no Python with pandas on the PATH; the Python script run is skipped");
    }
    ok
}

/// Python script and R script (G21, G58): the entry says the script runs in the user's own
/// interpreter and keeps Connect off until the user allows it; nothing is sent before. Allowed,
/// Connect sends the allowance (`allow_connectors: ["python"]`); with Python and pandas on this
/// machine the script's data frame lists, previews and loads.
#[test]
fn the_script_entries_run_only_with_the_users_allowance() {
    let mut h = app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "R script");
    h.get_by(|n| {
        n.role() == Role::CheckBox && n.label().as_deref() == Some("Run this script in my R interpreter")
    });
    click(&mut h, "Python script");
    assert!(
        h.query_all_by_label_contains("in your own Python interpreter, with your rights")
            .count()
            >= 1
    );
    let script = "import pandas as pd\nsales = pd.DataFrame({'item': ['Pen', 'Ink'], 'qty': [2, 7]})";
    type_into(&mut h, "Script", script);
    let allow = "Run this script in my Python interpreter";
    let check = h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some(allow));
    assert_eq!(
        check.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::False)
    );
    assert!(h.get_by_label("Connect").accesskit_node().is_disabled());
    // nothing ran before the allowance
    assert_eq!(count_sent(&h, "source.navigate"), 0);
    click(&mut h, allow);
    assert!(!h.get_by_label("Connect").accesskit_node().is_disabled());
    click(&mut h, "Connect");
    let p = last_sent(&h, "source.navigate").expect("Connect runs source.navigate once allowed");
    assert_eq!(
        p,
        json!({"kind": "python", "script": script, "allow_connectors": ["python"]})
    );
    if !python_with_pandas() {
        until(&mut h, "the answer", |a| {
            refused(a) || a.cmd.get_data.as_ref().is_some_and(|d| d.nav.is_some())
        });
        return;
    }
    until(&mut h, "the data frame", |a| listed(a, 1));
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["allow_connectors"], json!(["python"]), "{p}");
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    click(&mut h, "Load");
    let p = last_sent(&h, "source.load").unwrap();
    assert_eq!(p["allow_connectors"], json!(["python"]), "{p}");
    until(&mut h, "the table is in the model", |a| has_table(a, "sales"));
}

/// A PDF file of our own: one page with a title and a two-column table (Helvetica, every glyph
/// 500 units wide), with a classic cross-reference table.
fn pdf_file(dir: &Path) -> PathBuf {
    let lines = [
        (72, 760, "Fruit list"),
        (72, 700, "Name"),
        (200, 700, "Amount"),
        (72, 686, "Apple"),
        (200, 686, "12"),
        (72, 672, "Pear tree"),
        (200, 672, "3"),
    ];
    let content: String = lines
        .iter()
        .map(|(x, y, t)| format!("BT /F1 10 Tf {x} {y} Td ({t}) Tj ET\n"))
        .collect();
    let widths = vec!["500"; 224].join(" ");
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>".to_string(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
        format!(
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding /FirstChar 32 /LastChar 255 /Widths [{widths}] >>"
        ),
    ];
    let mut out = String::from("%PDF-1.7\n");
    let mut offsets = Vec::new();
    for (i, body) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.push_str(&format!("{} 0 obj\n{body}\nendobj\n", i + 1));
    }
    let xref = out.len();
    out.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1));
    for o in offsets {
        out.push_str(&format!("{o:010} 00000 n \n"));
    }
    out.push_str(&format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
        objs.len() + 1
    ));
    let path = dir.join("fruit.pdf");
    std::fs::write(&path, out).unwrap();
    path
}

/// PDF (G58): the file entry lists the page and the table found in it through `source.navigate
/// {kind: pdf}`, each a `Pdf.Tables` query; the table previews with its header row promoted and
/// loads.
#[test]
fn the_pdf_entry_lists_pages_and_tables_and_loads_one() {
    let dir = crate::tempdir::TempDir::new("ui-get-data-pdf");
    let file = pdf_file(&dir).display().to_string();
    let mut h = app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "PDF");
    type_into(&mut h, "File path", &file);
    click(&mut h, "Connect");
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p, json!({"path": file, "kind": "pdf"}));
    until(&mut h, "the page and the table", |a| listed(a, 2));
    assert!(item_m(h.state(), "Table001").contains("Pdf.Tables(File.Contents("));
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Page001  (page)"));
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Table001  (table)"))
        .click();
    steps(&mut h, 3);
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    h.get_by_label("Amount");
    h.get_by_label("Load Table001").click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "Table001"));
}

/// A ZIP archive (G714): the file entry lists the files in it through `source.navigate {kind: zip}`, and
/// one of them loads.
#[test]
fn the_archive_entry_lists_its_files_and_loads_one() {
    let dir = crate::tempdir::TempDir::new("ui-get-data-zip");
    let mut zip = bicraft_opc::Package::default();
    zip.put("sales.csv", b"Day,Amount\n2024-01-05,3\n".to_vec(), false);
    zip.put("photo.jpg", vec![0; 9], false);
    let path = dir.join("shop.zip");
    std::fs::write(&path, zip.to_bytes().unwrap()).unwrap();
    let file = path.display().to_string();
    let mut h = app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "ZIP archive");
    type_into(&mut h, "File path", &file);
    click(&mut h, "Connect");
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p, json!({"path": file, "kind": "zip"}));
    until(&mut h, "the files", |a| listed(a, 2));
    h.get_by_label("Load sales").click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "sales"));
}

/// The new entries' names and fields in French.
#[test]
fn the_odbc_nav_script_and_pdf_entries_speak_french() {
    let mut h = app("fr-FR");
    click(&mut h, "Obtenir des données");
    click(&mut h, "ODBC");
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Chaîne de connexion"));
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Instruction SQL"));
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Nom d'utilisateur"));
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Mot de passe"));
    click(&mut h, "Dynamics NAV");
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Société"));
    click(&mut h, "Script Python");
    h.get_by(|n| {
        n.role() == Role::CheckBox
            && n.label().as_deref() == Some("Exécuter ce script dans mon interpréteur Python")
    });
    click(&mut h, "Script R");
    assert!(
        h.query_all_by_label_contains("votre propre interpréteur R, avec vos droits")
            .count()
            >= 1
    );
    click(&mut h, "PDF");
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Chemin du fichier"));
}

/// Without the allowance no script is sent to run even if Connect were reached another way: the
/// gallery says why, and `source.navigate` carries no `allow_connectors`.
#[test]
fn a_script_without_the_allowance_is_never_sent_to_run() {
    let mut h = app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "R script");
    type_into(&mut h, "Script", "df <- data.frame(a = 1)");
    crate::get_data::connect(h.state_mut());
    steps(&mut h, 3);
    let d = h.state().cmd.get_data.clone().unwrap();
    assert!(d.problem.is_some_and(|p| p.contains("Allow the script")));
    assert_eq!(count_sent(&h, "source.navigate"), 0);
}
