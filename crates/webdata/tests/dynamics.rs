//! `Cds.Entities` (Common Data Service (legacy), a Dataverse environment's Web API) and
//! `Dynamics365BusinessCentral.ApiContentsWithOptions` (Business Central online's API) through
//! bicraft's M evaluator against the in-process test server `bicraft_webdata::fake::dynamics`
//! (loopback only, never Microsoft's services): Microsoft Entra sign-in required, navigation,
//! paging, typed tables, `_display` columns, folding and the refusals.

use std::sync::Arc;

use bicraft_data::connect::Connectors;
use bicraft_data::{CellValue, Error, SourceOptions, TableData};
use bicraft_webdata::auth::{Credential, Secret, Store};
use bicraft_webdata::fake::{self, FakeHttp};
use bicraft_webdata::{ODataConnector, Settings};

fn opts(store: &Store, srv: &FakeHttp) -> SourceOptions {
    let mut c = Connectors::new();
    c.push(Arc::new(
        ODataConnector::with_credentials(Settings::default(), Some(store.lookup()))
            .with_business_central_root(&srv.url("/bc/v2.0/"))
            .unwrap(),
    ));
    SourceOptions {
        connectors: c,
        ..SourceOptions::default()
    }
}

fn load(store: &Store, srv: &FakeHttp, m: &str) -> Result<TableData, Error> {
    bicraft_data::m::load_m_with(m, &opts(store, srv))
}

fn cell(v: &CellValue) -> String {
    match v {
        CellValue::Null => "null".into(),
        CellValue::Int(i) => i.to_string(),
        CellValue::Real(x) => x.to_string(),
        CellValue::Decimal(d) => (*d as f64 / 10_000.0).to_string(),
        CellValue::Text(t) => t.clone(),
        CellValue::Bool(b) => b.to_string(),
        CellValue::DateTime(d) => format!("d{d}"),
    }
}

fn column(t: &TableData, name: &str) -> Vec<String> {
    t.column(name)
        .map(|c| c.values.iter().map(cell).collect())
        .unwrap_or_default()
}

fn names(t: &TableData) -> Vec<String> {
    t.columns().iter().map(|c| c.name.clone()).collect()
}

fn bearer(store: &Store, url: &str, token: &str) {
    store.set(
        url,
        Credential::Bearer {
            token: Secret::new(token),
        },
    );
}

fn cds(srv: &FakeHttp, options: &str) -> String {
    format!("Cds.Entities(\"{}\", {options})", srv.url("/"))
}

fn accounts(srv: &FakeHttp, options: &str) -> String {
    format!(
        "let Source = {}, entities = Source{{[Group=\"entities\"]}}[Data], \
         accounts = entities{{[EntitySetName=\"accounts\"]}}[Data] in accounts",
        cds(srv, options)
    )
}

#[test]
fn cds_entities_needs_an_entra_sign_in() {
    let srv = fake::start_dynamics().unwrap();
    let store = Store::default();
    let m = accounts(&srv, "null");
    let e = load(&store, &srv, &m).unwrap_err().to_string();
    assert!(
        e.contains("Microsoft Entra") && e.contains("source.sign_in"),
        "{e}"
    );
    // a user name and password are no sign-in either, and nothing is sent
    store.set(
        &srv.url("/"),
        Credential::Basic {
            user: "u".into(),
            password: Secret::new("not-a-token"),
        },
    );
    let e = load(&store, &srv, &m).unwrap_err().to_string();
    assert!(e.contains("Microsoft Entra") && !e.contains("not-a-token"), "{e}");
    assert!(srv.seen().is_empty());
}

#[test]
fn cds_entities_lists_reads_pages_and_adds_display_columns() {
    let srv = fake::start_dynamics().unwrap();
    let store = Store::default();
    bearer(&store, &srv.url("/"), fake::DV_TOKEN);
    let nav = load(
        &store,
        &srv,
        &format!(
            "let Source = {} in Table.RemoveColumns(Source{{[Group=\"entities\"]}}[Data], {{\"Data\"}})",
            cds(&srv, "null")
        ),
    )
    .unwrap();
    assert_eq!(column(&nav, "EntitySetName"), ["accounts", "contacts"]);

    let t = load(
        &store,
        &srv,
        &accounts(&srv, "[ReorderColumns=null, UseFormattedValue=null]"),
    )
    .unwrap();
    // in name order, each choice field followed by its label
    assert_eq!(
        names(&t),
        [
            "_parentaccountid_value",
            "accountid",
            "createdon",
            "industrycode",
            "industrycode_display",
            "name",
            "revenue",
            "statuscode",
            "statuscode_display",
        ]
    );
    assert_eq!(
        column(&t, "name"),
        ["Fourth Coffee", "Litware", "Adventure Works"]
    );
    assert_eq!(column(&t, "statuscode_display"), ["Active", "Inactive", "Active"]);
    assert_eq!(
        column(&t, "industrycode_display"),
        ["Accounting", "Brokers", "Brokers"]
    );
    assert_eq!(column(&t, "revenue"), ["1500.25", "980", "75000.5"]);
    let seen = srv.seen();
    let pages: Vec<_> = seen
        .iter()
        .filter(|r| r.path() == "/api/data/v9.2/accounts")
        .collect();
    // two entities a page: the next link was followed
    assert_eq!(pages.len(), 2);
    let prefer = pages[0].header("Prefer").unwrap_or("");
    assert!(
        prefer.contains("odata.maxpagesize=5000")
            && prefer.contains("OData.Community.Display.V1.FormattedValue"),
        "{prefer}"
    );
    assert!(
        seen.iter()
            .any(|r| r.path() == "/api/data/v9.2/EntityDefinitions")
    );
}

#[test]
fn cds_entities_folds_a_label_to_its_field_and_honours_its_options() {
    let srv = fake::start_dynamics().unwrap();
    let store = Store::default();
    bearer(&store, &srv.url("/"), fake::DV_TOKEN);
    let m = format!(
        "Table.SelectRows(Table.SelectColumns({}, {{\"name\", \"statuscode\", \"statuscode_display\"}}), each [statuscode] = 1)",
        accounts(&srv, "null")
    );
    let t = load(&store, &srv, &m).unwrap();
    assert_eq!(column(&t, "statuscode_display"), ["Active", "Active"]);
    let sent = srv
        .seen()
        .into_iter()
        .find(|r| r.path() == "/api/data/v9.2/accounts")
        .unwrap();
    assert_eq!(sent.query("$select").as_deref(), Some("name,statuscode"));
    assert_eq!(sent.query("$filter").as_deref(), Some("statuscode eq 1"));

    // without labels and in the metadata's order: no attribute definitions read
    let srv = fake::start_dynamics().unwrap();
    bearer(&store, &srv.url("/"), fake::DV_TOKEN);
    let t = load(
        &store,
        &srv,
        &accounts(&srv, "[ReorderColumns=false, UseFormattedValue=false]"),
    )
    .unwrap();
    assert_eq!(names(&t).first().map(String::as_str), Some("name"));
    assert!(!names(&t).iter().any(|n| n.ends_with("_display")));
    assert!(!srv.seen().iter().any(|r| r.path().contains("EntityDefinitions")));
    assert!(
        srv.seen()
            .iter()
            .all(|r| !r.header("Prefer").unwrap_or("").contains("include-annotations"))
    );
}

#[test]
fn cds_entities_refuses_what_it_does_not_run() {
    let srv = fake::start_dynamics().unwrap();
    let store = Store::default();
    bearer(&store, &srv.url("/"), fake::DV_TOKEN);
    for (m, why) in [
        (
            format!("Cds.Entities(\"{}\")", srv.url("/api/data/v9.2")),
            "without a path",
        ),
        (cds(&srv, "[Query=\"x\"]"), "`Query`"),
        (cds(&srv, "[UseFormattedValue=1]"), "true, false or null"),
        ("Cds.Entities(null)".to_string(), "environment's URL"),
    ] {
        let e = load(&store, &srv, &format!("Table.RowCount({m})"))
            .unwrap_err()
            .to_string();
        assert!(e.contains(why), "{m}: {e}");
    }
    // an entity set the environment does not have
    let m = format!(
        "let Source = {} in Source{{[Group=\"entities\"]}}[Data]{{[EntitySetName=\"nope\"]}}[Data]",
        cds(&srv, "null")
    );
    assert!(load(&store, &srv, &m).is_err());
}

fn business_central(args: &str, steps: &str) -> String {
    format!("let Source = Dynamics365BusinessCentral.ApiContentsWithOptions({args}) in {steps}")
}

/// The names of a navigation table.
fn listed(args: &str, steps: &str) -> String {
    business_central(args, &format!("Table.SelectColumns({steps}, {{\"Name\"}})"))
}

#[test]
fn business_central_lists_companies_and_reads_a_company_s_entities() {
    let srv = fake::start_dynamics().unwrap();
    let store = Store::default();
    // the sign-in covers the API root
    let e = load(
        &store,
        &srv,
        &business_central("\"Production\", null, null, null", "Source"),
    )
    .unwrap_err()
    .to_string();
    assert!(e.contains("Microsoft Entra"), "{e}");
    bearer(&store, &srv.url("/bc/"), fake::BC_TOKEN);

    let companies = load(
        &store,
        &srv,
        &listed("\"Production\", null, null, null", "Source"),
    )
    .unwrap();
    assert_eq!(column(&companies, "Name"), ["CRONUS USA, Inc.", "My Company"]);
    let routes = load(
        &store,
        &srv,
        &listed(
            "\"Production\", null, null, null",
            "Source{[Name=\"My Company\"]}[Data]",
        ),
    )
    .unwrap();
    assert_eq!(column(&routes, "Name"), ["v2.0"]);

    let sets = load(
        &store,
        &srv,
        &listed(
            "\"Production\", \"CRONUS USA, Inc.\", \"v2.0\", [UseReadOnlyReplica = null]",
            "Source",
        ),
    )
    .unwrap();
    assert_eq!(column(&sets, "Name"), ["customers", "items"]);

    let t = load(
        &store,
        &srv,
        &business_central(
            "\"Production\", null, null, [UseReadOnlyReplica = true, ODataMaxPageSize = 100]",
            "Source{[Name=\"CRONUS USA, Inc.\"]}[Data]{[Name=\"v2.0\"]}[Data]{[Name=\"customers\",Signature=\"table\"]}[Data]",
        ),
    )
    .unwrap();
    assert_eq!(column(&t, "number"), ["10000", "20000", "30000"]);
    assert_eq!(column(&t, "balanceDue"), ["4316.92", "0", "120.5"]);
    let path = format!(
        "/bc/v2.0/Production/api/v2.0/companies({})/customers",
        fake::BC_CRONUS
    );
    let seen = srv.seen();
    let pages: Vec<_> = seen.iter().filter(|r| r.path() == path).collect();
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0].header("Prefer"), Some("odata.maxpagesize=100"));

    // the other company's rows come from its own URL
    let t = load(
        &store,
        &srv,
        &business_central(
            "\"Production\", \"My Company\", \"v2.0\"",
            "Table.SelectRows(Source{[Name=\"customers\",Signature=\"table\"]}[Data], each [balanceDue] > 0)",
        ),
    )
    .unwrap();
    assert_eq!(column(&t, "displayName"), ["My Company customer"]);
}

#[test]
fn business_central_refuses_what_it_does_not_run() {
    let srv = fake::start_dynamics().unwrap();
    let store = Store::default();
    bearer(&store, &srv.url("/bc/"), fake::BC_TOKEN);
    for (args, why) in [
        ("null, null, null, null", "administration service"),
        ("", "administration service"),
        ("\"Prod/../x\"", "not an environment name"),
        ("\"Production\", null, \"x/y\"", "not an API route"),
        ("\"Production\", null, null, [Tenant = \"x\"]", "`Tenant`"),
        (
            "\"Production\", null, null, [ODataMaxPageSize = 0]",
            "whole number",
        ),
    ] {
        let e = load(&store, &srv, &business_central(args, "Table.RowCount(Source)"))
            .unwrap_err()
            .to_string();
        assert!(e.contains(why), "{args}: {e}");
    }
    let e = load(
        &store,
        &srv,
        &business_central("\"Production\", \"Nobody\", \"v2.0\"", "Source"),
    )
    .unwrap_err()
    .to_string();
    assert!(e.contains("no company"), "{e}");
    let e = load(
        &store,
        &srv,
        &business_central("\"Sandbox\", null, null", "Source"),
    )
    .unwrap_err()
    .to_string();
    assert!(e.contains("404"), "{e}");
}

/// The Navigators Get data shows (`bicraft_data::m::navigate`): each item's query loads.
#[test]
fn navigator_items_load() {
    let srv = fake::start_dynamics().unwrap();
    let store = Store::default();
    bearer(&store, &srv.url("/"), fake::DV_TOKEN);
    bearer(&store, &srv.url("/bc/"), fake::BC_TOKEN);
    let o = opts(&store, &srv);
    let items = bicraft_data::m::navigate::cds_entities(&srv.url("/"), &o).unwrap();
    assert_eq!(
        items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(),
        ["accounts", "contacts"]
    );
    assert_eq!(
        bicraft_data::m::load_m_with(&items[1].m, &o).unwrap().row_count(),
        1
    );

    let (items, truncated) = bicraft_data::m::navigate::business_central("Production", None, &o).unwrap();
    assert!(!truncated);
    let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "CRONUS USA, Inc..customers",
            "CRONUS USA, Inc..items",
            "My Company.customers",
            "My Company.items",
        ]
    );
    assert!(
        items[0]
            .m
            .contains(r#"#"v2.0" = #"CRONUS USA, Inc."{[Name="v2.0"]}[Data]"#),
        "{}",
        items[0].m
    );
    assert_eq!(
        bicraft_data::m::load_m_with(&items[0].m, &o).unwrap().row_count(),
        3
    );
    let (items, _) =
        bicraft_data::m::navigate::business_central("Production", Some("My Company"), &o).unwrap();
    assert_eq!(items.len(), 2);
    assert!(
        items[0].m.contains(r#""Production", "My Company", null"#),
        "{}",
        items[0].m
    );
    assert_eq!(
        bicraft_data::m::load_m_with(&items[0].m, &o).unwrap().row_count(),
        1
    );
}
