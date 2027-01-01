//! `OData.Feed` as real services answer it, through bicraft's M evaluator against the in-process
//! test server: feeds that redirect, links written with another scheme or host, errors after a
//! success status, entities and values at a URL, open types, `$count`, Atom structured values,
//! and the privacy firewall before the feed's first request. The shapes follow the OData
//! documents docs/formats/odata.md cites; every name and value is made up here.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use bicraft_data::connect::Connectors;
use bicraft_data::privacy::{Level, Privacy, SourceLevel, normalize};
use bicraft_data::retry::Retry;
use bicraft_data::{CellValue, Error, SourceOptions, TableData};
use bicraft_webdata::fake::{self, FakeHttp, Framing, Reply, Request};
use bicraft_webdata::{ODataConnector, Settings, WebConnector};

const METADATA: &str = r#"<edmx:Edmx Version="4.0" xmlns:edmx="http://docs.oasis-open.org/odata/ns/edmx"><edmx:DataServices>
<Schema Namespace="P" xmlns="http://docs.oasis-open.org/odata/ns/edm">
 <ComplexType Name="Spot"><Property Name="City" Type="Edm.String"/></ComplexType>
 <EnumType Name="Mood"><Member Name="Calm"/><Member Name="Busy"/></EnumType>
 <EntityType Name="Person" OpenType="true"><Key><PropertyRef Name="Id"/></Key>
  <Property Name="Id" Type="Edm.String" Nullable="false"/><Property Name="Age" Type="Edm.Int32"/>
  <Property Name="Mood" Type="P.Mood"/><Property Name="Home" Type="P.Spot"/>
  <Property Name="Tags" Type="Collection(Edm.String)"/>
  <NavigationProperty Name="Friends" Type="Collection(P.Person)"/>
 </EntityType>
 <EntityType Name="Boss" BaseType="P.Person"><Property Name="Since" Type="Edm.Date"/></EntityType>
 <EntityType Name="Room"><Key><PropertyRef Name="Id"/></Key><Property Name="Id" Type="Edm.Int32"/></EntityType>
 <EntityContainer Name="C"><EntitySet Name="People" EntityType="P.Person"/><EntitySet Name="Rooms" EntityType="P.Room"/>
  <Singleton Name="Me" Type="P.Person"/></EntityContainer>
</Schema></edmx:DataServices></edmx:Edmx>"#;

const SERVICE: &str = r##"{"@odata.context":"$metadata","value":[{"name":"People","kind":"EntitySet","url":"People"},
{"name":"Rooms","kind":"EntitySet","url":"Rooms"},{"name":"Me","kind":"Singleton","url":"Me"}]}"##;

fn options(levels: Vec<SourceLevel>) -> SourceOptions {
    let settings = Settings {
        web_retry: Retry {
            max_wait: Duration::from_millis(5),
            first_backoff: Duration::from_millis(1),
            ..Settings::default().web_retry
        },
        ..Settings::default()
    };
    let mut connectors = Connectors::new();
    connectors.push(Arc::new(WebConnector::new(settings.clone())));
    connectors.push(Arc::new(ODataConnector::new(settings)));
    SourceOptions {
        connectors,
        privacy: Privacy {
            enforce: !levels.is_empty(),
            levels,
            query: "Q".into(),
        },
        ..SourceOptions::default()
    }
}

fn load(srv: &FakeHttp, m: &str) -> Result<TableData, Error> {
    bicraft_data::m::load_m_with(&m.replace('@', &srv.url("")), &options(Vec::new()))
}

/// The text the M expression `m` gives.
fn text(srv: &FakeHttp, m: &str) -> Result<String, Error> {
    // an error of the cell would load as null: raised instead
    let t = load(
        srv,
        &format!(
            "let R = try ({m}) in if R[HasError] then error R[Error] \
             else #table(type table [r = text], {{{{R[Value]}}}})"
        ),
    )?;
    match t.columns()[0].values.first() {
        Some(CellValue::Text(t)) => Ok(t.clone()),
        other => panic!("{other:?}"),
    }
}

/// A service at `/s/` whose other answers `f` gives (`None`: 404).
fn service(f: impl Fn(&Request, &str) -> Option<Reply> + Send + Sync + 'static) -> FakeHttp {
    fake::start(Arc::new(move |r, base| {
        if let Some(reply) = f(r, base) {
            return reply;
        }
        match r.path() {
            "/s/" => Reply::json(SERVICE),
            "/s/$metadata" => Reply::new(200, "application/xml", METADATA),
            _ => Reply::status(404),
        }
    }))
    .unwrap()
}

const PEOPLE: &str = "OData.Feed(\"@/s/\"){[Name=\"People\"]}[Data]";

fn ids(t: &TableData) -> Vec<String> {
    t.column("Id")
        .unwrap()
        .values
        .iter()
        .map(|v| match v {
            CellValue::Text(t) => t.clone(),
            other => panic!("{other:?}"),
        })
        .collect()
}

fn page(ids: &[&str], more: &str) -> Reply {
    let rows: Vec<String> = ids.iter().map(|i| format!("{{\"Id\":\"{i}\"}}")).collect();
    Reply::json(format!(
        "{{\"@odata.context\":\"$metadata#People\",\"value\":[{}]{more}}}",
        rows.join(",")
    ))
}

/// A page's next link: relative to the query, with the default port or the scheme a proxy left
/// behind. One that leaves the feed's host is an error, never the end of the rows, also in a
/// navigation property.
#[test]
fn every_page_is_read_or_the_read_fails() {
    let srv = service(|r, _| match (r.path(), r.query("p").as_deref()) {
        ("/s/People", None) => Some(page(&["a"], ",\"@odata.nextLink\":\"?p=2 é\"")),
        ("/s/People", Some("2 é")) => Some(page(&["b"], ",\"@nextLink\":\"/s/./x/../People?p=3\"")),
        ("/s/People", Some("3")) => Some(page(&["c"], "")),
        ("/s/People('a')/Friends", _) => Some(page(
            &["f"],
            ",\"@odata.nextLink\":\"http://elsewhere.example/x\"",
        )),
        ("/s/Rooms", _) => Some(Reply::json(
            "{\"@odata.context\":\"$metadata#Rooms\",\"value\":[{\"Id\":1}],\"@odata.nextLink\":\"Rooms?again\"}",
        )),
        _ => None,
    });
    assert_eq!(ids(&load(&srv, PEOPLE).unwrap()), ["a", "b", "c"]);
    let e = load(&srv, &format!("{PEOPLE}{{0}}[Friends]")).unwrap_err();
    assert!(e.to_string().contains("another host"), "{e}");
    let e = load(&srv, "OData.Feed(\"@/s/\"){[Name=\"Rooms\"]}[Data]").unwrap_err();
    assert!(matches!(e, Error::LimitExceeded(_)), "{e}");
    assert!(srv.seen().iter().filter(|r| r.path() == "/s/Rooms").count() < 5);
}

/// The feed moves to another place, whose links then follow from there.
#[test]
fn a_feed_lives_where_it_redirects_to() {
    let new = service(|r, base| {
        (r.path() == "/s/")
            .then(|| Reply::json(SERVICE.replace("$metadata", &format!("{base}/s/$metadata"))))
            .or_else(|| (r.path() == "/s/People").then(|| page(&["n"], "")))
    });
    let to = new.url("/s/");
    let old = fake::start(Arc::new(move |_, _| Reply::new(301, "text/plain", to.clone()))).unwrap();
    let t = load(&old, "OData.Feed(\"@/old/\"){[Name=\"People\"]}[Data]").unwrap();
    assert_eq!(ids(&t), ["n"]);
    // the entity sets are asked where the service is, not through the redirect again
    assert_eq!(old.seen().len(), 1);
}

/// The `Authorization` header a query writes for a feed's host does not go to the host it redirects to,
/// nor to that host's metadata and entity sets.
#[test]
fn a_redirect_to_another_host_leaves_the_credentials_behind() {
    let new = service(|r, base| {
        (r.path() == "/s/")
            .then(|| Reply::json(SERVICE.replace("$metadata", &format!("{base}/s/$metadata"))))
            .or_else(|| (r.path() == "/s/People").then(|| page(&["n"], "")))
    });
    let to = new.url("/s/");
    let old = fake::start(Arc::new(move |_, _| Reply::new(301, "text/plain", to.clone()))).unwrap();
    let feed = "OData.Feed(\"@/old/\", [Authorization = \"Bearer T0\", Cookie = \"c=T0\", Tenant = \"t\"])";
    let t = load(&old, &format!("{feed}{{[Name=\"People\"]}}[Data]")).unwrap();
    assert_eq!(ids(&t), ["n"]);
    assert!(old.seen().iter().all(|r| r.header("authorization").is_some()));
    let seen = new.seen();
    assert!(seen.len() >= 3, "{}", seen.len());
    for r in &seen {
        assert_eq!(
            (
                r.header("authorization"),
                r.header("cookie"),
                r.header("tenant").is_some()
            ),
            (None, None, true),
            "{}",
            r.path()
        );
    }
    // on its own host, the headers follow
    let same = service(|r, _| match r.path() {
        "/old/" => Some(Reply::new(301, "text/plain", "/s/")),
        "/s/People" => Some(page(&["n"], "")),
        _ => None,
    });
    load(&same, &format!("{feed}{{[Name=\"People\"]}}[Data]")).unwrap();
    assert!(same.seen().iter().all(|r| r.header("authorization").is_some()));
}

/// An error after a success status is an error with the service's message, whatever shape it
/// left the page in; so is a body cut short.
#[test]
fn an_error_in_the_middle_of_a_page_is_not_its_end() {
    let shapes = [
        "{\"value\":[{\"Id\":\"a\"}],\"error\":{\"code\":\"\",\"message\":\"lost the store\"}}",
        "{\"value\":[{\"Id\":\"a\"},{\"error\":{\"code\":\"\",\"message\":\"lost the store\"}}]}",
        "{\"value\":[{\"Id\":\"a\"},{\"odata.error\":{\"message\":{\"lang\":\"en\",\"value\":\"lost the store\"}}}]}",
        "{\"value\":[{\"Id\":\"a\"},{\"Id\":{\"error\":{\"code\":\"\",\"message\":\"lost the store\"}}",
    ];
    let n = Arc::new(AtomicUsize::new(0));
    let at = Arc::clone(&n);
    let srv = service(move |r, _| {
        let i = at.load(Ordering::SeqCst);
        match r.path() {
            "/s/People" if r.query("p").is_some() => shapes.get(i).map(|s| Reply::json(*s)),
            "/s/People" => Some(page(&["first"], ",\"@odata.nextLink\":\"People?p=2\"")),
            "/s/Rooms" => Some(Reply {
                framing: Framing::CutChunked,
                ..Reply::json("{\"@odata.context\":\"$metadata#Rooms\",\"value\":[{\"Id\":1},{\"Id\":2}]}")
            }),
            _ => None,
        }
    });
    for i in 0..shapes.len() {
        n.store(i, Ordering::SeqCst);
        let e = load(&srv, PEOPLE).unwrap_err();
        assert!(
            matches!(&e, Error::Evaluation { reason, message } if reason == "DataSource.Error"
                && message.contains("lost the store")),
            "{i}: {e}"
        );
    }
    let r = load(&srv, "OData.Feed(\"@/s/\"){[Name=\"Rooms\"]}[Data]");
    assert!(matches!(r, Err(Error::Connector(_))), "{r:?}");
}

/// A feed URL that is one entity, one property or a count is that value.
#[test]
fn a_url_of_one_value_is_that_value() {
    let srv = service(|r, _| {
        Some(match r.path() {
            "/s/People('a')" | "/s/Me" => Reply::json(format!(
                "{{\"@odata.context\":\"$metadata#{}\",\"Id\":\"a\",\"Age\":41,\"Mood\":\"Busy\",\
                 \"Home\":{{\"City\":\"Lyon\"}},\"Tags\":[\"x\",\"y\"]}}",
                if r.path() == "/s/Me" {
                    "Me"
                } else {
                    "People/$entity"
                }
            )),
            // entities that live in another one: its set does not describe them
            "/s/People('a')/Notes" | "/s/People('a')/Many" => Reply::json(format!(
                "{{\"@odata.context\":\"../$metadata#People('a')/Notes\",\"value\":[{{\"Text\":\"hi\"}}]{}}}",
                if r.path().ends_with("Many") {
                    ",\"@odata.nextLink\":\"Many?p=2\""
                } else {
                    ""
                }
            )),
            "/s/People('a')/Friends" => Reply::json(
                "{\"@odata.context\":\"../$metadata#People\",\"value\":[{\"Id\":\"b\"},{\"Id\":\"c\"}]}",
            ),
            "/s/People('a')/Mood" => {
                Reply::json("{\"@odata.context\":\"../$metadata#People('a')/Mood\",\"value\":\"Busy\"}")
            }
            "/s/People/$count" => Reply::new(200, "text/plain", "\u{feff}12"),
            _ => return None,
        })
    });
    for (m, value) in [
        ("OData.Feed(\"@/s/People('a')\")[Home][City]", "Lyon"),
        (
            "Text.Combine(OData.Feed(\"@/s/People('a')\")[Tags], \"+\")",
            "x+y",
        ),
        (
            "Text.Combine(OData.Feed(\"@/s/People('a')\")[Friends][Id], \"+\")",
            "b+c",
        ),
        ("OData.Feed(\"@/s/People('a')/Mood\")", "Busy"),
        ("OData.Feed(\"@/s/Me\")[Home][City]", "Lyon"),
        ("OData.Feed(\"@/s/People('a')/Notes\"){0}[Text]", "hi"),
        ("Text.From(OData.Feed(\"@/s/People/$count\") + 1)", "13"),
    ] {
        assert_eq!(text(&srv, m).unwrap(), value, "{m}");
    }
    let e = text(&srv, "OData.Feed(\"@/s/People('a')/Many\"){0}[Text]").unwrap_err();
    assert!(matches!(e, Error::UnsupportedSource(_)), "{e}");
    // entities of a set reached through another entity are a table
    assert_eq!(
        ids(&load(&srv, "OData.Feed(\"@/s/People('a')/Friends\")").unwrap()),
        ["b", "c"]
    );
}

/// `MoreColumns`: the fields an open or derived type adds, in a record; without it they have no
/// column.
#[test]
fn undeclared_fields_are_in_more_columns() {
    let srv = service(|r, _| {
        let rooms = "{\"@odata.context\":\"$metadata#Rooms\",\"value\":[{\"Id\":1}]}";
        if r.path() == "/s/Rooms" {
            return Some(Reply::json(rooms));
        }
        (r.path() == "/s/People").then(|| {
            Reply::json(
                "{\"@odata.context\":\"$metadata#People\",\"value\":[\
                 {\"Id\":\"a\",\"Nick\":\"Al\",\"Born@odata.type\":\"#Date\",\"Born\":\"1990-02-03\",\"Sizes\":[1,2.5]},\
                 {\"@odata.type\":\"#P.Boss\",\"Id\":\"b\",\"Since\":\"2020-01-02\"}]}",
            )
        })
    });
    let more = "OData.Feed(\"@/s/\", null, [MoreColumns = true]){[Name=\"People\"]}[Data]";
    for (m, value) in [
        ("{0}[More Columns][Nick]", "Al"),
        ("{0}[More Columns][Born]", "1990-02-03"),
        ("{0}[More Columns][Sizes]{1}", "2.5"),
        ("{1}[More Columns][Since]", "2020-01-02"),
    ] {
        let m = format!(
            "let V = {more}{m} in if V is date then Date.ToText(V, \"yyyy-MM-dd\") else Text.From(V, \"en-US\")"
        );
        assert_eq!(text(&srv, &m).unwrap(), value, "{m}");
    }
    let names = |m: &str| text(&srv, &format!("Text.Combine(Table.ColumnNames({m}), \" \")")).unwrap();
    assert!(!names(PEOPLE).contains("More"));
    assert!(names(more).ends_with("Friends More Columns"));
    // the rooms' type is closed
    let rooms = "OData.Feed(\"@/s/\", null, [MoreColumns = true]){[Name=\"Rooms\"]}[Data]";
    assert_eq!(names(rooms), "Id");
    // whatever columns are kept beside it, the record holds the undeclared fields alone
    let fields = |columns: &str| {
        let m = format!("Table.SelectColumns({more}, {columns}){{0}}[More Columns]");
        text(&srv, &format!("Text.Combine(Record.FieldNames({m}), \" \")")).unwrap()
    };
    assert_eq!(fields("{\"Id\", \"More Columns\"}"), "Nick Born Sizes");
    assert_eq!(fields("{\"More Columns\"}"), "Nick Born Sizes");
    // the undeclared fields cannot be selected by name: every field is asked for
    load(&srv, &format!("Table.ExpandRecordColumn(Table.SelectColumns({more}, {{\"More Columns\"}}), \"More Columns\", {{\"Nick\"}})")).unwrap();
    assert!(srv.seen().last().unwrap().query("$select").is_none());
    // nor compared with null by the service, which has no such property
    let m = format!("Table.SelectColumns(Table.SelectRows({more}, each [More Columns] <> null), {{\"Id\"}})");
    assert_eq!(ids(&load(&srv, &m).unwrap()), ["a", "b"]);
    assert!(srv.seen().last().unwrap().query("$filter").is_none());
}

/// `Table.RowCount` asks the service, with the filter; a service without `$count` is read.
#[test]
fn rows_are_counted_by_the_service() {
    let counts = Arc::new(AtomicUsize::new(1));
    let c = Arc::clone(&counts);
    let srv = service(move |r, _| match r.path() {
        "/s/People/$count" if c.load(Ordering::SeqCst) == 1 => Some(Reply::new(
            200,
            "text/plain",
            if r.query("$filter").is_some() { "3" } else { "70" },
        )),
        "/s/People" => Some(page(&["a", "b"], "")),
        _ => None,
    });
    let count = |t: &str| text(&srv, &format!("Text.From(Table.RowCount({t}))")).unwrap();
    assert_eq!(count(PEOPLE), "70");
    assert_eq!(
        count(&format!("Table.SelectRows({PEOPLE}, each [Age] > 40)")),
        "3"
    );
    assert_eq!(count(&format!("Table.FirstN({PEOPLE}, 5)")), "5");
    assert!(srv.seen().iter().all(|r| r.path() != "/s/People"));
    counts.store(0, Ordering::SeqCst);
    assert_eq!(count(PEOPLE), "2");
}

/// A property at its own URL has the type the metadata gives it: a complex value its fields, a number the
/// service sends as a text (`IEEE754Compatible`) a number, a date a date. An entity that lives in
/// another one is not read as that one.
#[test]
fn a_property_at_a_url_has_its_type() {
    let metadata = METADATA
        .replace(
            "<Property Name=\"City\" Type=\"Edm.String\"/>",
            "<Property Name=\"City\" Type=\"Edm.String\"/><Property Name=\"Rent\" Type=\"Edm.Decimal\"/>",
        )
        .replace(
            "<Property Name=\"Age\" Type=\"Edm.Int32\"/>",
            "<Property Name=\"Age\" Type=\"Edm.Int32\"/><Property Name=\"Born\" Type=\"Edm.Date\"/>\
             <Property Name=\"Steps\" Type=\"Collection(Edm.Int64)\"/>\
             <NavigationProperty Name=\"Desk\" Type=\"P.Room\" ContainsTarget=\"true\"/>\
             <NavigationProperty Name=\"Desks\" Type=\"Collection(P.Room)\" ContainsTarget=\"true\"/>",
        )
        .replace(
            "<Property Name=\"Id\" Type=\"Edm.Int32\"/></EntityType>",
            "<Property Name=\"Id\" Type=\"Edm.Int32\"/><Property Name=\"Area\" Type=\"Edm.Decimal\"/></EntityType>",
        );
    let srv = service(move |r, _| {
        let context = |of: &str| format!("\"@odata.context\":\"{}$metadata#{of}\"", "/s/");
        Some(match r.path() {
            "/s/$metadata" => Reply::new(200, "application/xml", metadata.clone()),
            "/s/People('a')/Home" | "/s/Me/Home" => {
                let of = r.path().trim_start_matches("/s/").to_string();
                Reply::json(format!(
                    "{{{},\"City\":\"Lyon\",\"Rent\":\"12.50\"}}",
                    context(&of)
                ))
            }
            "/s/People('a')/Home/Rent" => Reply::json(format!(
                "{{{},\"value\":\"12.50\"}}",
                context("People('a')/Home/Rent")
            )),
            "/s/People('a')/Born" => Reply::json(format!(
                "{{{},\"value\":\"1990-02-03\"}}",
                context("People('a')/Born")
            )),
            "/s/People('a')/Steps" => Reply::json(format!(
                "{{{},\"value\":[\"7\",\"8\"]}}",
                context("People('a')/Steps")
            )),
            "/s/Total()" => Reply::json(format!("{{{},\"value\":\"19.90\"}}", context("Edm.Decimal"))),
            "/s/People('a')/Desk" => {
                Reply::json(format!("{{{},\"Id\":4}}", context("People('a')/Desk/$entity")))
            }
            "/s/People('a')/Desks(5)" => {
                Reply::json(format!("{{{},\"Id\":5}}", context("People('a')/Desks/$entity")))
            }
            "/s/People('a')/Desks" => Reply::json(format!(
                "{{{},\"value\":[{{\"Id\":5,\"Area\":\"7.50\",\"Note\":\"8\"}},{{\"Id\":6,\"Area\":\"0.50\"}}]}}",
                context("People('a')/Desks")
            )),
            "/s/People('a')/P.Boss" => Reply::json(format!(
                "{{{},\"Id\":\"a\",\"Age\":41}}",
                context("People/P.Boss/$entity")
            )),
            _ => return None,
        })
    });
    for (m, value) in [
        ("OData.Feed(\"@/s/People('a')/Home\")[City]", "Lyon"),
        ("OData.Feed(\"@/s/Me/Home\")[City]", "Lyon"),
        (
            "Text.From(OData.Feed(\"@/s/People('a')/Home\")[Rent] * 2, \"en-US\")",
            "25",
        ),
        (
            "Text.From(OData.Feed(\"@/s/People('a')/Home/Rent\") * 2, \"en-US\")",
            "25",
        ),
        (
            "Text.From(Date.Year(OData.Feed(\"@/s/People('a')/Born\")))",
            "1990",
        ),
        ("Text.From(List.Sum(OData.Feed(\"@/s/People('a')/Steps\")))", "15"),
        ("Text.From(OData.Feed(\"@/s/Total()\") * 2, \"en-US\")", "39.8"),
        ("Text.From(OData.Feed(\"@/s/People('a')/Desk\")[Id] + 1)", "5"),
        ("Text.From(OData.Feed(\"@/s/People('a')/Desks(5)\")[Id] + 1)", "6"),
        (
            "Text.From(List.Sum(List.Transform(OData.Feed(\"@/s/People('a')/Desks\"), each [Area])), \"en-US\")",
            "8",
        ),
        // a field the metadata does not describe is as it was sent
        ("OData.Feed(\"@/s/People('a')/Desks\"){0}[Note]", "8"),
        ("Text.From(OData.Feed(\"@/s/People('a')/P.Boss\")[Age] + 1)", "42"),
    ] {
        match text(&srv, m) {
            Ok(t) => assert_eq!(t, value, "{m}"),
            Err(e) => panic!("{m}: {e}"),
        }
    }
}

/// The links of a service whose URL is given without its last `/` are under it.
#[test]
fn links_are_under_a_service_named_without_its_slash() {
    let srv = service(|r, _| match r.path() {
        "/s" => Some(Reply::json(SERVICE.replace("$metadata", "/s/$metadata"))),
        "/s/Me" => Some(Reply::json(
            "{\"@odata.context\":\"$metadata#Me\",\"Id\":\"m\",\"Friends@odata.navigationLink\":\"Me/Pals\"}",
        )),
        "/s/Me/Pals" => Some(page(&["p"], "")),
        _ => None,
    });
    let me = "OData.Feed(\"@/s\"){[Name=\"Me\"]}[Data]";
    assert_eq!(text(&srv, &format!("{me}[Friends]{{0}}[Id]")).unwrap(), "p");
}

/// A `/` in a text given to a function, as the key of what it is bound to or as a parameter, is part of
/// the text, not of the path.
#[test]
fn a_slash_in_a_functions_argument_is_escaped() {
    let functions = "<Function Name=\"Pals\" IsBound=\"true\"><Parameter Name=\"of\" Type=\"P.Person\"/>\
         <Parameter Name=\"like\" Type=\"Edm.String\"/><ReturnType Type=\"Edm.Int32\"/></Function>\
         <EntityContainer Name=\"C\">";
    let metadata = METADATA.replace("<EntityContainer Name=\"C\">", functions);
    let srv = service(move |r, _| match r.path() {
        "/s/$metadata" => Some(Reply::new(200, "application/xml", metadata.clone())),
        p if p.contains("P.Pals(") => Some(Reply::json("{\"value\":3}")),
        _ => None,
    });
    let call = "OData.Feed(\"@/s/\"){[Name=\"People/P.Pals\"]}[Data](\"a/b\", \"c/d\")";
    assert_eq!(text(&srv, &format!("Text.From({call})")).unwrap(), "3");
    assert_eq!(
        srv.seen().last().unwrap().target,
        "/s/People('a%2Fb')/P.Pals(like='c%2Fd')"
    );
}

/// The overloads of a function, each an entry of its own or one function for all, which calls the one that takes
/// what it was given.
#[test]
fn overloads_are_one_function_when_asked() {
    let functions = "<Function Name=\"Sum\"><Parameter Name=\"a\" Type=\"Edm.Int32\"/><ReturnType Type=\"Edm.Int32\"/></Function>\
         <Function Name=\"Sum\"><Parameter Name=\"b\" Type=\"Edm.Int32\"/><Parameter Name=\"a\" Type=\"Edm.Int32\"/>\
         <ReturnType Type=\"Edm.Int32\"/></Function>\
         <EntityContainer Name=\"C\"><FunctionImport Name=\"Sum\" Function=\"P.Sum\"/>";
    let metadata = METADATA.replace("<EntityContainer Name=\"C\">", functions);
    let srv = service(move |r, _| match r.path() {
        "/s/$metadata" => Some(Reply::new(200, "application/xml", metadata.clone())),
        p if p.starts_with("/s/Sum(") => Some(Reply::json("{\"value\":3}")),
        _ => None,
    });
    let listed = |options: &str| {
        let feed = format!("OData.Feed(\"@/s/\", null, [{options}])");
        let rows = format!("Table.SelectRows({feed}, each [Name] = \"Sum\")");
        text(&srv, &format!("Text.Combine({rows}[Signature], \"; \")")).unwrap()
    };
    let apart = "function (a as nullable number) as number; function (b as nullable number, a as nullable number) as number";
    assert_eq!(listed(""), apart);
    assert_eq!(listed("FunctionOverloads = true"), apart);
    assert_eq!(
        listed("FunctionOverloads = false"),
        "function (a as nullable number, optional b as nullable number) as number"
    );
    let call = |args: &str| {
        let feed = "OData.Feed(\"@/s/\", null, [FunctionOverloads = false])";
        let m = format!("Text.From({feed}{{[Name=\"Sum\"]}}[Data]({args}))");
        text(&srv, &m).map(|_| srv.seen().last().unwrap().target.clone())
    };
    assert_eq!(call("1").unwrap(), "/s/Sum(a=1)");
    assert_eq!(call("1, 2").unwrap(), "/s/Sum(b=2,a=1)");
}

/// A record and a list go to a function in JSON, by an alias in the query.
#[test]
fn records_and_lists_are_given_to_functions() {
    let functions = "<Function Name=\"Near\"><Parameter Name=\"spot\" Type=\"P.Spot\"/>\
         <Parameter Name=\"days\" Type=\"Collection(Edm.Date)\"/><ReturnType Type=\"Edm.Int32\"/></Function>\
         <EntityContainer Name=\"C\"><FunctionImport Name=\"Near\" Function=\"P.Near\"/>";
    let metadata = METADATA.replace("<EntityContainer Name=\"C\">", functions);
    let srv = service(move |r, _| match r.path() {
        "/s/$metadata" => Some(Reply::new(200, "application/xml", metadata.clone())),
        p if p.starts_with("/s/Near(") => Some(Reply::json("{\"value\":3}")),
        _ => None,
    });
    let near = "OData.Feed(\"@/s/\"){[Name=\"Near\"]}[Data]";
    let args = "[City = \"L'Aquila & co\", Zip = null], {#date(2026, 1, 5)}";
    assert_eq!(text(&srv, &format!("Text.From({near}({args}))")).unwrap(), "3");
    let seen = srv.seen();
    let r = seen.last().unwrap();
    assert_eq!(r.path(), "/s/Near(spot=@spot,days=@days)");
    assert_eq!(
        r.query("@spot").as_deref(),
        Some("{\"City\":\"L'Aquila & co\",\"Zip\":null}")
    );
    assert_eq!(r.query("@days").as_deref(), Some("[\"2026-01-05\"]"));
}

/// A v3 service's functions bound to an entity or to a set are called on them; its overloads are one function
/// unless told apart, and what has effects is not called.
#[test]
fn the_bound_functions_of_v3_are_called_on_what_they_are_bound_to() {
    let metadata = r#"<edmx:Edmx Version="1.0" xmlns:edmx="http://schemas.microsoft.com/ado/2007/06/edmx"><edmx:DataServices>
<Schema Namespace="S" xmlns="http://schemas.microsoft.com/ado/2009/11/edm">
 <EntityType Name="Shop"><Key><PropertyRef Name="Id"/></Key><Property Name="Id" Type="Edm.Int32" Nullable="false"/></EntityType>
 <EntityContainer Name="All"><EntitySet Name="Shops" EntityType="S.Shop"/>
  <FunctionImport Name="Till" IsBindable="true" IsSideEffecting="false" ReturnType="Edm.Int32">
   <Parameter Name="shop" Type="S.Shop"/><Parameter Name="day" Type="Edm.String"/></FunctionImport>
  <FunctionImport Name="Best" IsBindable="true" IsSideEffecting="false" ReturnType="Edm.Int32">
   <Parameter Name="shops" Type="Collection(S.Shop)"/></FunctionImport>
  <FunctionImport Name="Close" IsBindable="true"><Parameter Name="shop" Type="S.Shop"/></FunctionImport>
 </EntityContainer></Schema></edmx:DataServices></edmx:Edmx>"#;
    let srv = fake::start(Arc::new(move |r: &Request, _: &str| match r.path() {
        "/s/" => Reply::json(
            "{\"odata.metadata\":\"$metadata\",\"value\":[{\"name\":\"Shops\",\"url\":\"Shops\"}]}",
        ),
        "/s/$metadata" => Reply::new(200, "application/xml", metadata.to_string()),
        _ => Reply::json("{\"odata.metadata\":\"$metadata#Edm.Int32\",\"value\":3}"),
    }))
    .unwrap();
    let call = |name: &str, args: &str| {
        let m = format!("Text.From(OData.Feed(\"@/s/\"){{[Name=\"{name}\"]}}[Data]({args}))");
        text(&srv, &m).map(|v| (v, srv.seen().last().unwrap().target.clone()))
    };
    assert_eq!(
        call("Shops/All.Till", "7, \"mon\"").unwrap(),
        ("3".into(), "/s/Shops(7)/All.Till()?day='mon'".into())
    );
    assert_eq!(
        call("Shops/All.Best", "").unwrap(),
        ("3".into(), "/s/Shops/All.Best()".into())
    );
    let e = call("Shops/All.Close", "7").unwrap_err();
    assert!(e.to_string().contains("an action changes"), "{e}");
}

/// The service is told that it may leave the nulls out, and what it leaves out is null.
#[test]
fn a_service_may_leave_the_nulls_out() {
    let srv = service(|r, _| {
        (r.path() == "/s/People").then(|| {
            let omits = r
                .header("prefer")
                .is_some_and(|p| p.contains("omit-values=nulls"));
            let age = if omits { "" } else { ",\"Age\":4" };
            Reply::json(format!(
                "{{\"@odata.context\":\"$metadata#People\",\"value\":[{{\"Id\":\"a\"{age}}}]}}"
            ))
        })
    });
    let age = |options: &str| {
        let feed = format!("OData.Feed(\"@/s/\", null, [{options}])");
        let m = format!("Text.From({feed}{{[Name=\"People\"]}}[Data]{{0}}[Age] ?? \"none\")");
        text(&srv, &m).unwrap()
    };
    assert_eq!(age(""), "4");
    assert_eq!(age("OmitValues = ODataOmitValues.Nulls"), "none");
}

/// What is not a count is no answer, however long: the rows are read.
#[test]
fn a_long_answer_instead_of_a_count_is_not_a_count() {
    for status in [200, 404] {
        let srv = service(move |r, _| match r.path() {
            "/s/People/$count" => Some(Reply::new(status, "text/html", "x".repeat(100_000))),
            "/s/People" => Some(page(&["a", "b"], "")),
            _ => None,
        });
        assert_eq!(
            text(&srv, &format!("Text.From(Table.RowCount({PEOPLE}))")).unwrap(),
            "2"
        );
    }
}

/// A row may have a property named `error`, declared or not: only an object that is nothing else is the
/// service's error.
#[test]
fn a_property_named_error_is_not_the_services_error() {
    let srv = service(|r, _| {
        let error = "\"error\":{\"code\":\"E1\",\"message\":\"disk full\"}";
        match r.path() {
            "/s/People" => Some(Reply::json(format!(
                "{{\"@odata.context\":\"$metadata#People\",\"value\":[{{\"Id\":\"a\"}},{{\"Id\":\"b\",{error}}}]}}"
            ))),
            "/s/People('b')" => Some(Reply::json(format!(
                "{{\"@odata.context\":\"$metadata#People/$entity\",\"Id\":\"b\",{error}}}"
            ))),
            _ => None,
        }
    });
    assert_eq!(ids(&load(&srv, PEOPLE).unwrap()), ["a", "b"]);
    assert_eq!(text(&srv, "OData.Feed(\"@/s/People('b')\")[Id]").unwrap(), "b");
}

/// A service that is busy for a moment is asked again.
#[test]
fn a_throttled_page_is_asked_again() {
    let n = Arc::new(AtomicUsize::new(0));
    let c = Arc::clone(&n);
    let srv = service(move |r, _| {
        (r.path() == "/s/People").then(|| {
            if c.fetch_add(1, Ordering::SeqCst) < 2 {
                Reply::status(429).with("Retry-After", "1")
            } else {
                page(&["a"], "")
            }
        })
    });
    assert_eq!(ids(&load(&srv, PEOPLE).unwrap()), ["a"]);
}

/// An Atom entry's complex values, collections and expanded entries read as JSON's do.
#[test]
fn atom_structured_values_have_their_values() {
    let srv = service(|r, base| {
        Some(match r.path() {
            "/s/" => Reply::new(
                200,
                "application/atomsvc+xml",
                format!(
                    "<service xml:base=\"{base}/s/\" xmlns=\"http://www.w3.org/2007/app\" xmlns:atom=\"http://www.w3.org/2005/Atom\">\
                     <workspace><collection href=\"People\"><atom:title>People</atom:title></collection></workspace></service>"
                ),
            ),
            "/s/People" => Reply::new(
                200,
                "application/atom+xml",
                format!(
                    "<feed xml:base=\"{base}/s/\" xmlns=\"http://www.w3.org/2005/Atom\" \
                     xmlns:d=\"http://schemas.microsoft.com/ado/2007/08/dataservices\" \
                     xmlns:m=\"http://schemas.microsoft.com/ado/2007/08/dataservices/metadata\"><entry>\
                     <link rel=\"edit\" href=\"People('a')\"/>\
                     <link rel=\"http://schemas.microsoft.com/ado/2007/08/dataservices/related/Friends\" \
                     type=\"application/atom+xml;type=feed\" href=\"People('a')/Friends\"><m:inline><feed><entry><content>\
                     <m:properties><d:Id>z</d:Id></m:properties></content></entry></feed></m:inline></link>\
                     <content><m:properties><d:Id>a</d:Id><d:Home m:type=\"P.Spot\"><d:City>Nice</d:City></d:Home>\
                     <d:Tags m:type=\"Collection(Edm.String)\"><d:element>x</d:element><d:element>y</d:element></d:Tags>\
                     </m:properties></content></entry></feed>"
                ),
            ),
            _ => return None,
        })
    });
    let row = format!("{PEOPLE}{{0}}");
    for (m, value) in [
        ("[Home][City]", "Nice"),
        ("[Tags]{1}", "y"),
        ("[Friends]{0}[Id]", "z"),
    ] {
        assert_eq!(text(&srv, &format!("{row}{m}")).unwrap(), value, "{m}");
    }
}

/// The firewall checks the feed's first request, which `OData.Feed` sends before anything reads
/// the feed: a private value in its URL never leaves.
#[test]
fn a_private_value_does_not_reach_a_feed() {
    let private = fake::start(Arc::new(|_, _| Reply::new(200, "text/plain", "SECRET42"))).unwrap();
    let feed = service(|r, _| (r.path() == "/s/People").then(|| page(&["a"], "")));
    let level = |url: String, level| SourceLevel {
        kind: "web".into(),
        source: normalize("web", &url),
        level,
    };
    let m = format!(
        "let K = Text.FromBinary(Web.Contents(\"{}\")), F = OData.Feed(\"{}?k=\" & K) in F",
        private.url("/"),
        feed.url("/s/People")
    );
    let with = |to| {
        options(vec![
            level(private.url(""), Level::Private),
            level(feed.url(""), to),
        ])
    };
    let e = bicraft_data::m::load_m_with(&m, &with(Level::Public)).unwrap_err();
    assert!(
        matches!(&e, Error::Evaluation { reason, .. } if reason == "Formula.Firewall"),
        "{e}"
    );
    assert!(feed.seen().is_empty(), "{:?}", feed.seen());
}
