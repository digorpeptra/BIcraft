//! `Cds.Entities` (Common Data Service (legacy), a Dataverse environment's Web API) and
//! `Dynamics365BusinessCentral.ApiContentsWithOptions` (Business Central online's API) through
//! bicraft's M evaluator against the in-process test server `bicraft_webdata::fake::dynamics`
//! (loopback only, never Microsoft's services): Microsoft Entra sign-in required, navigation,
//! paging, typed tables, `_display` columns, folding and the refusals; and `IntuneV2.Contents`
//! (the Intune Data Warehouse) against `bicraft_webdata::fake::intune`; `Cognite.Contents` (Cognite
//! Data Fusion (OData)) against `bicraft_webdata::fake::cognite`.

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
    // the navigation properties are left out of the load, unread (G69)
    assert_eq!(t.left_out(), ["Account_ParentAccount", "parentaccountid"]);
    assert!(srv.seen().iter().all(|r| !r.path().contains("accounts(")));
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

    // a label is an annotation: the service cannot compare it, even with null
    let srv = fake::start_dynamics().unwrap();
    bearer(&store, &srv.url("/"), fake::DV_TOKEN);
    let m = format!(
        "Table.SelectRows({}, each [statuscode_display] <> null)",
        accounts(&srv, "null")
    );
    assert_eq!(load(&store, &srv, &m).unwrap().row_count(), 3);
    let asked = srv.seen();
    let mut rows = asked.iter().filter(|r| r.path() == "/api/data/v9.2/accounts");
    assert!(rows.all(|r| r.query("$filter").is_none()));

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
    // (the fake gives two a page)
    assert_eq!(
        column(&companies, "Name"),
        ["CRONUS USA, Inc.", "My Company", "Third Company"]
    );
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
            "Third Company.customers",
            "Third Company.items",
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

fn nav(srv: &FakeHttp, args: &str, steps: &str) -> String {
    format!(
        "let Source = DynamicsNav.Contents(\"{}\"{args}) in {steps}",
        srv.url("/nav/BC/ODataV4/")
    )
}

fn nav_basic(store: &Store, srv: &FakeHttp, key: &str) {
    store.set(
        &srv.url("/nav/"),
        Credential::Basic {
            user: fake::NAV_USER.into(),
            password: Secret::new(key),
        },
    );
}

fn nav_company() -> String {
    format!(", \"{}\"", fake::NAV_COMPANY.replace('"', "\"\""))
}

#[test]
fn dynamics_nav_signs_in_with_basic_only() {
    let srv = fake::start_dynamics().unwrap();
    let store = Store::default();
    let m = nav(&srv, &nav_company(), "Table.RowCount(Source)");
    // anonymous and an Entra token are refused before any request
    let e = load(&store, &srv, &m).unwrap_err().to_string();
    assert!(e.contains("Basic only") && e.contains("anonymous"), "{e}");
    bearer(&store, &srv.url("/nav/"), "a-token");
    let e = load(&store, &srv, &m).unwrap_err().to_string();
    assert!(e.contains("Basic only") && !e.contains("a-token"), "{e}");
    assert!(srv.seen().is_empty());
    // a wrong key reaches the server, which refuses it
    nav_basic(&store, &srv, "wrong-key");
    let e = load(&store, &srv, &m).unwrap_err().to_string();
    assert!(e.contains("401") && !e.contains("wrong-key"), "{e}");
}

#[test]
fn dynamics_nav_lists_a_company_s_web_services_and_reads_their_pages() {
    let srv = fake::start_dynamics().unwrap();
    let store = Store::default();
    nav_basic(&store, &srv, fake::NAV_KEY);
    let listed = load(
        &store,
        &srv,
        &nav(
            &srv,
            &nav_company(),
            "Table.SelectColumns(Source, {\"Name\", \"Signature\"})",
        ),
    )
    .unwrap();
    // the companies' set is no web service
    assert_eq!(column(&listed, "Name"), ["Customer", "SalesTotals"]);
    assert_eq!(column(&listed, "Signature"), ["table", "table"]);

    let t = load(
        &store,
        &srv,
        &nav(
            &srv,
            &nav_company(),
            "Source{[Name=\"Customer\",Signature=\"table\"]}[Data]",
        ),
    )
    .unwrap();
    assert_eq!(
        names(&t),
        [
            "No",
            "Name",
            "Balance_LCY",
            "Credit_Limit_LCY",
            "Blocked",
            "Last_Date_Modified"
        ]
    );
    assert_eq!(column(&t, "No"), ["10000", "20000", "30000"]);
    assert_eq!(column(&t, "Balance_LCY"), ["4316.92", "0", "120.5"]);
    assert_eq!(column(&t, "Blocked"), ["false", "true", "false"]);
    let dates = column(&t, "Last_Date_Modified");
    assert!(dates[0].starts_with('d') && dates[2] == "null", "{dates:?}");
    // the company's segment, quoted and encoded, and the second page through @odata.nextLink
    let pages: Vec<_> = srv
        .seen()
        .into_iter()
        .filter(|r| {
            r.path()
                .ends_with("/Company('O''Neil%20%2F%20Sons%20Ltd.')/Customer")
        })
        .collect();
    assert_eq!(pages.len(), 2, "{pages:?}");

    // a filter folds into $filter
    let t = load(
        &store,
        &srv,
        &nav(
            &srv,
            &nav_company(),
            "Table.SelectRows(Source{[Name=\"Customer\",Signature=\"table\"]}[Data], each [Credit_Limit_LCY] > 0)",
        ),
    )
    .unwrap();
    assert_eq!(column(&t, "Name"), ["Trey Research"]);
    assert!(
        srv.seen()
            .iter()
            .any(|r| r.query("$filter").as_deref() == Some("Credit_Limit_LCY gt 0")),
        "{:?}",
        srv.seen()
    );
}

#[test]
fn dynamics_nav_refuses_what_it_does_not_run() {
    let srv = fake::start_dynamics().unwrap();
    let store = Store::default();
    nav_basic(&store, &srv, fake::NAV_KEY);
    for (args, why) in [
        ("", "give the company"),
        (", null", "give the company"),
        (", [Company = \"x\"]", "must be text"),
        (", \"x\", null", "takes an OData URL and a company"),
    ] {
        let e = load(&store, &srv, &nav(&srv, args, "Table.RowCount(Source)"))
            .unwrap_err()
            .to_string();
        assert!(e.contains(why), "{args}: {e}");
    }
    let e = load(&store, &srv, "Table.RowCount(DynamicsNav.Contents(null, \"x\"))")
        .unwrap_err()
        .to_string();
    assert!(e.contains("OData URL"), "{e}");
    assert!(srv.seen().is_empty());
    // the companies' set is not a web service; another company is the server's 404
    let e = load(
        &store,
        &srv,
        &nav(
            &srv,
            &nav_company(),
            "Source{[Name=\"Company\",Signature=\"table\"]}[Data]",
        ),
    );
    assert!(e.is_err());
    let e = load(
        &store,
        &srv,
        &nav(
            &srv,
            ", \"Nobody\"",
            "Source{[Name=\"Customer\",Signature=\"table\"]}[Data]",
        ),
    )
    .unwrap_err()
    .to_string();
    assert!(e.contains("404"), "{e}");
}

/// Get data's Navigator of a NAV server instance: each web service's query loads.
#[test]
fn dynamics_nav_navigator_items_load() {
    let srv = fake::start_dynamics().unwrap();
    let store = Store::default();
    nav_basic(&store, &srv, fake::NAV_KEY);
    let o = opts(&store, &srv);
    let url = srv.url("/nav/BC/ODataV4/");
    let items = bicraft_data::m::navigate::dynamics_nav(&url, fake::NAV_COMPANY, &o).unwrap();
    assert_eq!(
        items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(),
        ["Customer", "SalesTotals"]
    );
    assert!(
        items[1]
            .m
            .contains(r#"SalesTotals_table = Source{[Name="SalesTotals",Signature="table"]}[Data]"#),
        "{}",
        items[1].m
    );
    assert_eq!(
        bicraft_data::m::load_m_with(&items[0].m, &o).unwrap().row_count(),
        3
    );
}

/// Business Central on premises' own connector reads the same OData V4 service as Dynamics NAV's:
/// Basic only (refused before any request otherwise, the token never shown), the company's web
/// services listed, a table read and the Navigator's queries loading.
#[test]
fn bc_on_premises_lists_and_loads_with_basic_only() {
    let srv = fake::start_dynamics().unwrap();
    let store = Store::default();
    let url = srv.url("/nav/BC/ODataV4/");
    let m = |steps: &str| {
        format!(
            "let Source = Dynamics365BusinessCentralOnPremises.Contents(\"{url}\"{}) in {steps}",
            nav_company()
        )
    };
    bearer(&store, &srv.url("/nav/"), "a-token");
    let e = load(&store, &srv, &m("Table.RowCount(Source)"))
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("Dynamics365BusinessCentralOnPremises.Contents signs in with Basic only")
            && e.contains("Windows sign-in is not sent")
            && !e.contains("a-token"),
        "{e}"
    );
    assert!(srv.seen().is_empty());
    nav_basic(&store, &srv, fake::NAV_KEY);
    let listed = load(&store, &srv, &m("Table.SelectColumns(Source, {\"Name\"})")).unwrap();
    assert_eq!(column(&listed, "Name"), ["Customer", "SalesTotals"]);
    let t = load(
        &store,
        &srv,
        &m("Source{[Name=\"Customer\",Signature=\"table\"]}[Data]"),
    )
    .unwrap();
    assert_eq!(column(&t, "No"), ["10000", "20000", "30000"]);
    // Learn's company is nullable, but what the connector lists without one is not documented
    let e = load(
        &store,
        &srv,
        &format!("Table.RowCount(Dynamics365BusinessCentralOnPremises.Contents(\"{url}\", null))"),
    )
    .unwrap_err()
    .to_string();
    assert!(e.contains("give the company"), "{e}");

    let o = opts(&store, &srv);
    let items = bicraft_data::m::navigate::bc_on_premises(&url, fake::NAV_COMPANY, &o).unwrap();
    assert_eq!(
        items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(),
        ["Customer", "SalesTotals"]
    );
    assert!(
        items[0]
            .m
            .contains("Dynamics365BusinessCentralOnPremises.Contents("),
        "{}",
        items[0].m
    );
    assert_eq!(
        bicraft_data::m::load_m_with(&items[0].m, &o).unwrap().row_count(),
        3
    );
}

// ---------------------------------------------------------------------------------------------
// IntuneV2.Contents, against `fake::intune`

/// The feed URL as the Intune admin center gives it.
fn intune_url(srv: &FakeHttp) -> String {
    srv.url(&format!("{}?api-version=v1.0", fake::INTUNE_FEED))
}

fn intune(url: &str, options: &str, steps: &str) -> String {
    format!("let Source = IntuneV2.Contents(\"{url}\"{options}) in {steps}")
}

fn intune_bearer(store: &Store, srv: &FakeHttp, token: &str) {
    bearer(store, &srv.url(fake::INTUNE_FEED), token);
}

#[test]
fn intune_needs_an_entra_sign_in() {
    let srv = fake::start_intune().unwrap();
    let store = Store::default();
    let m = intune(&intune_url(&srv), "", "Table.RowCount(Source)");
    let e = load(&store, &srv, &m).unwrap_err().to_string();
    assert!(
        e.contains("Microsoft Entra") && e.contains("source.sign_in"),
        "{e}"
    );
    store.set(
        &srv.url(fake::INTUNE_FEED),
        Credential::Basic {
            user: "u".into(),
            password: Secret::new("not-a-token"),
        },
    );
    let e = load(&store, &srv, &m).unwrap_err().to_string();
    assert!(e.contains("Microsoft Entra") && !e.contains("not-a-token"), "{e}");
    assert!(srv.seen().is_empty());
    // a token the warehouse refuses is a credentials error that never shows the token
    intune_bearer(&store, &srv, "wrong-secret-token");
    let e = load(&store, &srv, &m).unwrap_err().to_string();
    assert!(e.contains("401") && !e.contains("wrong-secret-token"), "{e}");
}

#[test]
fn intune_lists_collections_and_reads_every_page_with_the_api_version() {
    let srv = fake::start_intune().unwrap();
    let store = Store::default();
    intune_bearer(&store, &srv, fake::INTUNE_TOKEN);
    let url = intune_url(&srv);
    let listed = load(
        &store,
        &srv,
        &intune(&url, "", "Table.SelectColumns(Source, {\"Name\"})"),
    )
    .unwrap();
    assert_eq!(column(&listed, "Name"), ["dates", "devices"]);
    let dates = intune(&url, "", "Source{[Name=\"dates\",Signature=\"table\"]}[Data]");
    let t = load(&store, &srv, &dates).unwrap();
    assert_eq!(names(&t), ["dateKey", "fullDate", "dayOfWeek"]);
    // five days, two a page: three pages
    assert_eq!(
        column(&t, "dateKey"),
        ["20250101", "20250102", "20250103", "20250104", "20250105"]
    );
    let seen = srv.seen();
    assert!(seen.iter().any(|r| r.path().ends_with("/$metadata")));
    assert!(seen.iter().filter(|r| r.path().ends_with("/dates")).count() >= 3);
    for r in &seen {
        assert_eq!(r.query("api-version").as_deref(), Some("v1.0"), "{}", r.target);
        assert_eq!(
            r.header("Authorization"),
            Some(format!("Bearer {}", fake::INTUNE_TOKEN).as_str())
        );
    }

    // maxHistoryDays goes with the requests; a URL without api-version gets v1.0
    let bare = srv.url(fake::INTUNE_FEED);
    let t = load(
        &store,
        &srv,
        &intune(
            &bare,
            ", [maxHistoryDays = 2]",
            "Source{[Name=\"dates\",Signature=\"table\"]}[Data]",
        ),
    )
    .unwrap();
    assert_eq!(column(&t, "dateKey"), ["20250104", "20250105"]);

    let o = opts(&store, &srv);
    let items = bicraft_data::m::navigate::intune(&url, Some(7), &o).unwrap();
    assert_eq!(
        items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(),
        ["dates", "devices"]
    );
    assert!(items[1].m.contains("[maxHistoryDays = 7]"), "{}", items[1].m);
    assert_eq!(
        bicraft_data::m::load_m_with(&items[1].m, &o).unwrap().row_count(),
        3
    );
}

#[test]
fn intune_refuses_what_it_does_not_run() {
    let srv = fake::start_intune().unwrap();
    let store = Store::default();
    intune_bearer(&store, &srv, fake::INTUNE_TOKEN);
    let url = intune_url(&srv);
    for (options, want) in [
        (", [maxHistoryDays = 8]", "maxHistoryDays"),
        (", [maxHistoryDays = \"7\"]", "maxHistoryDays"),
        (", [Timeout = #duration(0,0,1,0)]", "not supported"),
        (", 7", "must be a record"),
    ] {
        let e = load(&store, &srv, &intune(&url, options, "Table.RowCount(Source)"))
            .unwrap_err()
            .to_string();
        assert!(e.contains(want), "{options}: {e}");
    }
    let e = load(
        &store,
        &srv,
        &intune(&format!("{url}&$top=1"), "", "Table.RowCount(Source)"),
    )
    .unwrap_err()
    .to_string();
    assert!(e.contains("not a custom query option"), "{e}");
    assert!(srv.seen().is_empty());
}

/// The warehouse filters on `DateKey` and `RowLastModifiedDateTimeUTC` only (`lt le eq ge gt`,
/// `and`), and `fake::intune` refuses any other `$filter` as it does: a filter on the date key is
/// sent; one on another column, mixed with one, or another operator is not sent but applied once
/// the rows are read; a sort is not sent either.
#[test]
fn intune_sends_only_the_filters_the_warehouse_accepts() {
    let srv = fake::start_intune().unwrap();
    let store = Store::default();
    intune_bearer(&store, &srv, fake::INTUNE_TOKEN);
    let url = intune_url(&srv);
    let table = |set: &str, step: &str| {
        intune(
            &url,
            "",
            &format!("let t = Source{{[Name=\"{set}\",Signature=\"table\"]}}[Data] in {step}"),
        )
    };
    // the requests of one load, and its rows
    let run = |m: &str, col: &str| {
        let before = srv.seen().len();
        let t = load(&store, &srv, m).unwrap_or_else(|e| panic!("{m}: {e}"));
        let sent: Vec<String> = srv.seen()[before..]
            .iter()
            .filter(|r| r.path().ends_with("/dates") || r.path().ends_with("/devices"))
            .map(|r| r.target.clone())
            .collect();
        assert!(!sent.is_empty(), "{m}");
        (column(&t, col), sent)
    };
    let filter_of = |sent: &[String]| -> Vec<String> {
        sent.iter()
            .filter_map(|t| {
                let q = t.split_once('?')?.1;
                q.split('&')
                    .find_map(|kv| {
                        kv.strip_prefix("$filter=")
                            .or_else(|| kv.strip_prefix("%24filter="))
                    })
                    .map(str::to_string)
            })
            .collect()
    };

    let (rows, sent) = run(
        &table(
            "dates",
            "Table.SelectRows(t, each [dateKey] >= 20250103 and [dateKey] < 20250105)",
        ),
        "dateKey",
    );
    assert_eq!(rows, ["20250103", "20250104"]);
    let f = filter_of(&sent);
    assert!(
        !f.is_empty()
            && f.iter()
                .all(|f| f.contains("dateKey") && f.contains("ge") && f.contains("lt")),
        "the date key's filter is sent: {sent:?}"
    );

    for (step, col, want) in [
        (
            "Table.SelectRows(t, each [dayOfWeek] = 0)",
            "dateKey",
            vec!["20250105"],
        ),
        (
            "Table.SelectRows(t, each [dateKey] >= 20250102 and [dayOfWeek] > 4)",
            "dateKey",
            vec!["20250103", "20250104"],
        ),
        (
            "Table.SelectRows(t, each [dateKey] <> 20250103)",
            "dateKey",
            vec!["20250101", "20250102", "20250104", "20250105"],
        ),
        (
            "Table.Sort(t, {{\"dateKey\", Order.Descending}})",
            "dateKey",
            vec!["20250105", "20250104", "20250103", "20250102", "20250101"],
        ),
    ] {
        let (rows, sent) = run(&table("dates", step), col);
        assert_eq!(rows, want, "{step}");
        assert!(filter_of(&sent).is_empty(), "{step}: {sent:?}");
        assert!(sent.iter().all(|t| !t.contains("orderby")), "{step}: {sent:?}");
    }
    let (rows, sent) = run(
        &table("devices", "Table.SelectRows(t, each [isDeleted] = true)"),
        "deviceName",
    );
    assert_eq!(rows, ["PHONE-02"]);
    assert!(filter_of(&sent).is_empty(), "{sent:?}");
}

/// A filter comparing `RowLastModifiedDateTimeUTC` (an `Edm.DateTimeOffset`) with a
/// `datetimezone` is sent as a `dateTimeOffset` literal in `$filter` (the warehouse's other
/// property) and keeps the rows the same filter keeps once every row is read; a `datetime` or a
/// `date`, which M never finds equal to a `datetimezone`, is not sent.
#[test]
fn intune_sends_a_last_modified_filter_as_a_date_time_offset() {
    let srv = fake::start_intune().unwrap();
    let store = Store::default();
    intune_bearer(&store, &srv, fake::INTUNE_TOKEN);
    let url = intune_url(&srv);
    let devices = |step: &str| {
        intune(
            &url,
            "",
            &format!("let t = Source{{[Name=\"devices\",Signature=\"table\"]}}[Data] in {step}"),
        )
    };
    // the decoded `$filter`s the loads of `m` sent, and its device names
    let run = |m: &str| {
        let before = srv.seen().len();
        let t = load(&store, &srv, m).unwrap_or_else(|e| panic!("{m}: {e}"));
        let filters: Vec<String> = srv.seen()[before..]
            .iter()
            .filter(|r| r.path().ends_with("/devices"))
            .filter_map(|r| r.query("$filter"))
            .collect();
        (column(&t, "deviceName"), filters)
    };
    for (cond, sent) in [
        (
            "[rowLastModifiedDateTimeUTC] >= #datetimezone(2025, 1, 3, 0, 0, 0, 0, 0)",
            "rowLastModifiedDateTimeUTC ge 2025-01-03T00:00:00Z",
        ),
        // 2025-01-04T23:15:00.5Z written with its offset, to the millisecond
        (
            "[rowLastModifiedDateTimeUTC] < #datetimezone(2025, 1, 5, 1, 15, 0.5, 2, 0)",
            "rowLastModifiedDateTimeUTC lt 2025-01-05T01:15:00.500+02:00",
        ),
        (
            "#datetimezone(2025, 1, 2, 3, 30, 0, -5, 0) = [rowLastModifiedDateTimeUTC]",
            "rowLastModifiedDateTimeUTC eq 2025-01-02T03:30:00-05:00",
        ),
    ] {
        let (folded, filters) = run(&devices(&format!("Table.SelectRows(t, each {cond})")));
        assert!(
            !filters.is_empty() && filters.iter().all(|f| f == sent),
            "{cond}: {filters:?}"
        );
        let (local, none) = run(&devices(&format!(
            "Table.SelectRows(Table.FromRecords(Table.ToRecords(t)), each {cond})"
        )));
        assert!(none.is_empty(), "{cond}: {none:?}");
        assert!(!local.is_empty(), "{cond}");
        assert_eq!(folded, local, "{cond}");
    }
    for cond in [
        "[rowLastModifiedDateTimeUTC] = #datetime(2025, 1, 2, 8, 30, 0)",
        "[rowLastModifiedDateTimeUTC] = #date(2025, 1, 2)",
    ] {
        let (rows, filters) = run(&devices(&format!("Table.SelectRows(t, each {cond})")));
        assert!(rows.is_empty(), "{cond}: {rows:?}");
        assert!(filters.is_empty(), "{cond}: {filters:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// Cognite.Contents, against `fake::cognite`

fn cognite(args: &str, steps: &str) -> String {
    format!("let Source = Cognite.Contents({args}) in {steps}")
}

/// The project and the fake's own URL as the CDF API URL.
fn cognite_args(srv: &FakeHttp, environment_path: &str) -> String {
    format!("\"{}\", \"{}\"", fake::COGNITE_PROJECT, srv.url(environment_path))
}

#[test]
fn cognite_needs_an_entra_sign_in() {
    let srv = fake::start_cognite().unwrap();
    let store = Store::default();
    let m = cognite(&cognite_args(&srv, ""), "Table.RowCount(Source)");
    let e = load(&store, &srv, &m).unwrap_err().to_string();
    assert!(
        e.contains("Microsoft Entra") && e.contains("source.sign_in"),
        "{e}"
    );
    store.set(
        &srv.url("/odata"),
        Credential::Basic {
            user: "u".into(),
            password: Secret::new("not-a-token"),
        },
    );
    let e = load(&store, &srv, &m).unwrap_err().to_string();
    assert!(e.contains("Microsoft Entra") && !e.contains("not-a-token"), "{e}");
    assert!(srv.seen().is_empty());
    // a token the service refuses is a credentials error that never shows the token
    bearer(&store, &srv.url("/odata"), "wrong-secret-token");
    let e = load(&store, &srv, &m).unwrap_err().to_string();
    assert!(e.contains("401") && !e.contains("wrong-secret-token"), "{e}");
}

#[test]
fn cognite_lists_entity_sets_and_reads_every_page_at_the_built_url() {
    let srv = fake::start_cognite().unwrap();
    let store = Store::default();
    bearer(&store, &srv.url("/odata"), fake::COGNITE_TOKEN);
    let args = cognite_args(&srv, "");
    let listed = load(
        &store,
        &srv,
        &cognite(&args, "Table.SelectColumns(Source, {\"Name\"})"),
    )
    .unwrap();
    assert_eq!(column(&listed, "Name"), ["Assets", "Events"]);
    let assets = cognite(&args, "Source{[Name=\"Assets\",Signature=\"table\"]}[Data]");
    let t = load(&store, &srv, &assets).unwrap();
    assert_eq!(names(&t), ["Id", "Name", "ParentId"]);
    // three assets, two a page
    assert_eq!(column(&t, "Name"), ["Plant", "Pump 1", "Pump 2"]);
    let seen = srv.seen();
    assert!(seen.iter().filter(|r| r.path().ends_with("/Assets")).count() >= 2);
    for r in &seen {
        assert!(
            r.path().starts_with("/odata/v1/projects/publicdata"),
            "{}",
            r.target
        );
        assert_eq!(
            r.header("Authorization"),
            Some(format!("Bearer {}", fake::COGNITE_TOKEN).as_str())
        );
    }

    // the API version after the CDF API URL, and a data model's URL as the identifier
    let t = load(
        &store,
        &srv,
        &cognite(
            &cognite_args(&srv, "/20230821/"),
            "Source{[Name=\"Events\",Signature=\"table\"]}[Data]",
        ),
    )
    .unwrap();
    assert_eq!(column(&t, "Type"), ["maintenance"]);
    assert!(
        srv.seen()
            .iter()
            .any(|r| r.path() == "/odata/20230821/projects/publicdata/Events")
    );
    let model = srv.url(&format!(
        "/odata/20230821/projects/{}{}",
        fake::COGNITE_PROJECT,
        fake::COGNITE_MODEL
    ));
    let t = load(
        &store,
        &srv,
        &cognite(
            &format!("\"{model}?tenantId=contoso\""),
            "Source{[Name=\"City\",Signature=\"table\"]}[Data]",
        ),
    )
    .unwrap();
    assert_eq!(column(&t, "name"), ["Oslo", "Bergen"]);

    let o = opts(&store, &srv);
    let env = srv.url("");
    let items = bicraft_data::m::navigate::cognite(fake::COGNITE_PROJECT, Some(&env), &o).unwrap();
    assert_eq!(
        items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(),
        ["Assets", "Events"]
    );
    assert!(items[0].m.contains("Cognite.Contents("), "{}", items[0].m);
    assert_eq!(
        bicraft_data::m::load_m_with(&items[0].m, &o).unwrap().row_count(),
        3
    );
}

#[test]
fn cognite_refuses_custom_queries_before_any_request() {
    let srv = fake::start_cognite().unwrap();
    let store = Store::default();
    bearer(&store, &srv.url("/odata"), fake::COGNITE_TOKEN);
    let env = srv.url("");
    for (args, want) in [
        (
            format!("\"publicdata?$filter=Name eq 'x'\", \"{env}\""),
            "custom OData queries",
        ),
        (
            format!("\"publicdata\", \"{env}/a/b\""),
            "at most the API version",
        ),
        ("\"publicdata\", 1".to_string(), "text or null"),
    ] {
        let e = load(&store, &srv, &cognite(&args, "Table.RowCount(Source)"))
            .unwrap_err()
            .to_string();
        assert!(e.contains(want), "{args}: {e}");
    }
    assert!(srv.seen().is_empty());
}
