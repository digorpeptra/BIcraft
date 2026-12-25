//! A company's own certificate authority (`BICRAFT_CA_FILE`, gap G434) on every client of the
//! workspace that speaks TLS: each one connects to a server on loopback whose certificate the
//! test's own authority signed. With the setting it gets through; without it, or with another
//! authority of the same name, it is refused before it says anything, and its error names the
//! setting. [`the_table_holds_every_client`] fails when a client is not in the table, or is made
//! without the setting.
//!
//! The same clients behind a proxy that wants a sign-in (`BICRAFT_PROXY`, gap G636): those that speak HTTP go
//! through it to a host this machine does not know; the databases' own protocols say that it does not
//! carry them. And with the authority in the system's own store.
//!
//! The variable is the process's, so the clients run in a child of this test, one per setting.

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use bicraft_auth::Authenticator;
use bicraft_data::connect::{Arg, Connector, RemoteQuery};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use serde_json::json;

#[path = "../../../testsupport/ocsp_pki.rs"]
mod ocsp_pki;
#[path = "../../../testsupport/proxy.rs"]
mod proxy;
use crate::tempdir::TempDir;

const CA_FILE: &str = bicraft_env::authority::CA_FILE;
/// The host of the servers behind the proxy.
const FAR: &str = "data.example.test";
/// The child's role: `own`, `none`, `other`, `system`, `system-off` or `proxy`.
const ROLE: &str = "BICRAFT_TEST_OWN_AUTHORITY";
/// Where the child writes the authorities (never read from the setting it tests: the machine may have one of
/// its own there).
const PEM: &str = "BICRAFT_TEST_OWN_AUTHORITY_FILE";

/// What a server says before TLS starts.
#[derive(Clone, Copy)]
enum Before {
    Nothing,
    /// PostgreSQL: `S` to the 8 bytes of an `SSLRequest`.
    Postgres,
    /// MySQL: the greeting, then the client's `SSLRequest`.
    MySql,
}

/// A server on loopback that counts the handshakes its clients finished: a client that refuses the
/// certificate never does.
struct Server {
    host: &'static str,
    port: u16,
    accepted: Arc<AtomicUsize>,
}

impl Server {
    fn start(ca: &ocsp_pki::Key, host: &'static str, before: Before) -> Server {
        let (chain, key) = ocsp_pki::server_named(ca, host);
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from_pem_slice(&chain).unwrap()],
                PrivateKeyDer::from_pem_slice(&key).unwrap(),
            )
            .unwrap();
        let config = Arc::new(config);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepted = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&accepted);
        std::thread::spawn(move || {
            for tcp in listener.incoming().flatten() {
                let (config, count) = (Arc::clone(&config), Arc::clone(&count));
                std::thread::spawn(move || serve(tcp, before, config, &count));
            }
        });
        Server { host, port, accepted }
    }

    fn url(&self) -> String {
        format!("https://{}:{}", self.host, self.port)
    }
}

/// One connection: what comes before TLS, the handshake, then a 404 to whatever is asked.
fn serve(
    mut tcp: TcpStream,
    before: Before,
    config: Arc<rustls::ServerConfig>,
    accepted: &AtomicUsize,
) -> Option<()> {
    tcp.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    match before {
        Before::Nothing => {}
        Before::Postgres => {
            tcp.read_exact(&mut [0; 8]).ok()?;
            tcp.write_all(b"S").ok()?;
        }
        Before::MySql => {
            let greeting = bicraft_mysql::fake::greeting(true, "mysql_native_password");
            tcp.write_all(&[u8::try_from(greeting.len()).ok()?, 0, 0, 0])
                .ok()?;
            tcp.write_all(&greeting).ok()?;
            tcp.read_exact(&mut [0; 36]).ok()?;
        }
    }
    let mut tls = rustls::ServerConnection::new(config).ok()?;
    while tls.is_handshaking() {
        tls.complete_io(&mut tcp).ok()?;
    }
    accepted.fetch_add(1, Ordering::SeqCst);
    let mut tls = rustls::StreamOwned::new(tls, tcp);
    let _ = tls.read(&mut [0; 4096]);
    let _ = tls.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    tls.conn.send_close_notify();
    tls.flush().ok()
}

fn text(t: impl Into<String>) -> Arg {
    Arg::Text(t.into())
}

/// Everything `c` does with `function` until it has to connect; what went wrong.
fn ask(c: &dyn Connector, function: &str, args: &[Arg]) -> String {
    if c.returns_binary(function) {
        return c
            .contents(function, args, 1 << 20)
            .err()
            .map(|e| e.message)
            .unwrap_or_default();
    }
    let mut source = match c.open(function, args) {
        Ok(s) => s,
        Err(e) => return e.message,
    };
    if source.root_is_table() {
        return source
            .fetch(&RemoteQuery::default(), 10)
            .err()
            .map(|e| e.message)
            .unwrap_or_default();
    }
    source.list(&[]).err().map(|e| e.message).unwrap_or_default()
}

/// One client: the source files that make it, what its server says first, and a request to it.
struct Client {
    name: &'static str,
    files: &'static [&'static str],
    before: Before,
    run: fn(&Server, &Path) -> String,
}

const fn https(
    name: &'static str,
    files: &'static [&'static str],
    run: fn(&Server, &Path) -> String,
) -> Client {
    Client {
        name,
        files,
        before: Before::Nothing,
        run,
    }
}

/// The databases' credentials, alike in each crate.
macro_rules! signed_in {
    ($krate:ident) => {
        Arc::new(|_: &str| {
            Ok($krate::Credential {
                user: "reader".into(),
                password: $krate::Password::new("pw"),
            })
        })
    };
}

fn aws_key() -> bicraft_athena::AccessKey {
    bicraft_athena::AccessKey::new(
        "AKIDTESTTESTTEST",
        "secretsecretsecretsecretsecretsecretsecr",
        None,
    )
    .unwrap()
}

const CLIENTS: &[Client] = &[
    https("Databricks", &["crates/databricks/src/api.rs"], |s, _| {
        use bicraft_databricks::*;
        let host = "adb-1.2.azuredatabricks.net";
        let c = DatabricksConnector::new(
            Arc::new(|| Token::new("t").ok_or_else(String::new)),
            Settings::default(),
        )
        .with_test_endpoint(host, &s.url())
        .unwrap();
        ask(
            &c,
            "Databricks.Catalogs",
            &[text(host), text("/sql/1.0/warehouses/abc"), Arg::Record(vec![])],
        )
    }),
    https("Snowflake", &["crates/snowflake/src/api.rs"], |s, _| {
        use bicraft_snowflake::*;
        let host = "acme.snowflakecomputing.com";
        let c = SnowflakeConnector::new(
            Arc::new(|| Token::new("t").ok_or_else(String::new)),
            Settings::default(),
        )
        .with_test_endpoint(host, &s.url())
        .unwrap();
        ask(&c, "Snowflake.Databases", &[text(host), text("WH")])
    }),
    https("Salesforce", &["crates/salesforce/src/client.rs"], |s, _| {
        use bicraft_salesforce::*;
        let c = SalesforceConnector::new(Arc::new(|_: &str| Token::new("t")), Settings::default());
        ask(&c, "Salesforce.Data", &[text(s.url())])
    }),
    https("BigQuery", &["crates/bigquery/src/client.rs"], |s, _| {
        use bicraft_bigquery::*;
        let settings = Settings {
            api_root: format!("{}/", s.url()),
            ..Settings::default()
        };
        let c = BigQueryConnector::new(Arc::new(|| Token::new("t").ok_or_else(String::new)), settings);
        ask(&c, FUNCTION, &[])
    }),
    https(
        "BigQuery with Microsoft Entra ID",
        &["crates/bigquery/src/sts.rs"],
        |s, _| {
            use bicraft_bigquery::*;
            let settings = Settings {
                sts_url: format!("{}/v1/token", s.url()),
                ..Settings::default()
            };
            let c = BigQueryConnector::new(Arc::new(|| Err("no Google token".into())), settings)
                .with_entra(Arc::new(|| Token::new("t").ok_or_else(String::new)));
            let audience = "//iam.googleapis.com/locations/global/workforcePools/p/providers/q";
            let options = Arg::Record(vec![("BYOID_AudienceUri".into(), text(audience))]);
            ask(&c, FUNCTION_AAD, &[text("bill-7"), options])
        },
    ),
    https("Fabric", &["crates/sqlserver/src/fabric.rs"], |s, _| {
        use bicraft_sqlserver::*;
        let settings = Settings {
            fabric_api: s.url(),
            ..Settings::default()
        };
        let c = SqlServerConnector::new(
            Arc::new(|_: &str| Ok(Credential::AccessToken(Password::new("t")))),
            settings,
        );
        ask(&c, "Fabric.Warehouse", &[])
    }),
    https("Azure Data Explorer", &["crates/kusto/src/client.rs"], |s, _| {
        use bicraft_kusto::*;
        let c = KustoConnector::new(Arc::new(|_: &str| Token::new("t")), Settings::default());
        ask(&c, "AzureDataExplorer.Databases", &[text(s.url())])
    }),
    https("Analysis Services", &["crates/xmla/src/client.rs"], |s, _| {
        use bicraft_xmla::*;
        let c = XmlaConnector::new(Arc::new(|_: &str| Ok(Credential::Anonymous)), Settings::default());
        let url = format!("{}/olap/msmdpump.dll", s.url());
        ask(&c, "AnalysisServices.Databases", &[text(url)])
    }),
    https("ClickHouse", &["crates/clickhouse/src/client.rs"], |s, _| {
        let c =
            bicraft_clickhouse::ClickHouseConnector::new(signed_in!(bicraft_clickhouse), Default::default());
        ask(
            &c,
            bicraft_clickhouse::FUNCTION,
            &[text(s.host), Arg::Number(s.port.into())],
        )
    }),
    https("Azure Storage", &["crates/azstorage/src/client.rs"], |s, _| {
        use bicraft_azstorage::*;
        let c = AzStorageConnector::new(Arc::new(|_: &str| Ok(Credential::Anonymous)), Settings::default());
        // (a local emulator has the account in the path, an account's own host has not)
        let account = if s.host == FAR { "" } else { "/devstoreaccount1" };
        ask(&c, "AzureStorage.Blobs", &[text(format!("{}{account}", s.url()))])
    }),
    https("Azure Cosmos DB", &["crates/cosmosdb/src/client.rs"], |s, _| {
        use bicraft_cosmosdb::*;
        let c = CosmosDbConnector::new(Arc::new(|_: &str| AccountKey::new("a2V5")), Settings::default());
        ask(&c, "DocumentDB.Contents", &[text(s.url())])
    }),
    https(
        "Azure Resource Graph",
        &["crates/resourcegraph/src/client.rs"],
        |s, _| {
            use bicraft_resourcegraph::*;
            let settings = Settings {
                endpoint: s.url(),
                ..Settings::default()
            };
            let c = ResourceGraphConnector::new(Arc::new(|| Token::new("t")), settings);
            ask(&c, FUNCTION, &[text("Resources")])
        },
    ),
    https("Amazon S3", &["crates/amazons3/src/client.rs"], |s, _| {
        use bicraft_amazons3::*;
        let settings = Settings {
            endpoint: Some(s.url()),
            ..Settings::default()
        };
        let c = AmazonS3Connector::new(Arc::new(|_: &str| Ok(aws_key())), settings);
        ask(&c, FUNCTION, &[])
    }),
    https("Amazon Athena", &["crates/athena/src/client.rs"], |s, dir| {
        use bicraft_athena::*;
        let ini = dir.join("odbc.ini");
        let dsn = format!(
            "[ODBC Data Sources]\nSales=Amazon Athena ODBC (x64)\n\n[Sales]\nAwsRegion=us-east-1\n\
             Workgroup=w\nS3OutputLocation=s3://r/b/\nAuthenticationType=IAM Credentials\n\
             EndpointOverride={}\n",
            s.url()
        );
        std::fs::write(&ini, dsn).unwrap();
        let settings = Settings {
            odbc_ini: Some(ini),
            ..Settings::default()
        };
        let c = AthenaConnector::new(Arc::new(|_: &str| Ok(Some(aws_key()))), settings);
        ask(&c, FUNCTION, &[text("Sales")])
    }),
    https("Delta Sharing", &["crates/deltasharing/src/client.rs"], |s, _| {
        use bicraft_deltasharing::*;
        let c = DeltaSharingConnector::new(
            Arc::new(|_: &str| Token::new("t").ok_or_else(String::new)),
            Settings::default(),
        );
        ask(&c, FUNCTION, &[text(format!("{}/share/", s.url()))])
    }),
    https("FHIR", &["crates/fhir/src/client.rs"], |s, _| {
        use bicraft_fhir::*;
        let c = FhirConnector::new(Arc::new(|_: &str| Ok(Credential::Anonymous)), Settings::default());
        ask(&c, FUNCTION, &[text(format!("{}/fhir", s.url())), Arg::Null])
    }),
    https(
        "OpenSearch and Elasticsearch",
        &["crates/opensearch/src/client.rs"],
        |s, _| {
            use bicraft_opensearch::*;
            let c =
                OpenSearchConnector::new(Arc::new(|_: &str| Ok(Credential::Anonymous)), Settings::default());
            ask(
                &c,
                FUNCTION,
                &[text(s.host), Arg::Number(s.port.into()), Arg::Logical(true)],
            )
        },
    ),
    https("Starburst", &["crates/trino/src/client.rs"], |s, _| {
        let c = bicraft_trino::StarburstConnector::new(signed_in!(bicraft_trino), Default::default());
        ask(
            &c,
            bicraft_trino::FUNCTION,
            &[text(s.host), Arg::Number(s.port.into())],
        )
    }),
    https("Spark over HTTP", &["crates/hive/src/conn.rs"], |s, _| {
        hive(s, 2.0)
    }),
    https(
        "Spark over Thrift",
        &["crates/hive/src/conn.rs", "crates/hive/src/lib.rs"],
        |s, _| hive(s, 0.0),
    ),
    https(
        "Web, OData and their like",
        &["crates/webdata/src/http.rs"],
        |s, _| {
            use bicraft_webdata::http::{Client, Request};
            let request = Request {
                url: format!("{}/rows", s.url()),
                ..Request::default()
            };
            Client::new(bicraft_webdata::Settings::default())
                .send(&request, 1 << 20, true)
                .err()
                .map(|e| e.message)
                .unwrap_or_default()
        },
    ),
    Client {
        name: "PostgreSQL",
        files: &["crates/postgres/src/conn.rs", "crates/postgres/src/lib.rs"],
        before: Before::Postgres,
        run: |s, _| {
            let c =
                bicraft_postgres::PostgresConnector::new(signed_in!(bicraft_postgres), Default::default());
            let server = format!("{}:{}", s.host, s.port);
            ask(&c, bicraft_postgres::FUNCTION, &[text(server), text("sales")])
        },
    },
    https("Netezza", &["crates/postgres/src/nz_conn.rs"], |s, _| {
        use bicraft_postgres::fake::netezza as nz;
        let fake = nz::start(nz::Script::new(
            "reader",
            "pw",
            Arc::new(|_: &str| nz::Reply::Records {
                columns: vec![],
                rows: vec![],
            }),
        ))
        .unwrap();
        let c = bicraft_postgres::netezza::NetezzaConnector::new(
            signed_in!(bicraft_postgres),
            Default::default(),
        );
        ask(
            &c,
            bicraft_postgres::netezza::FUNCTION,
            &[text(format!("{}:{}", s.host, fake.port)), text("sales")],
        )
    }),
    Client {
        name: "MySQL and MariaDB",
        files: &["crates/mysql/src/conn.rs", "crates/mysql/src/lib.rs"],
        before: Before::MySql,
        run: |s, _| {
            let c = bicraft_mysql::MySqlConnector::new(signed_in!(bicraft_mysql), Default::default());
            let server = format!("{}:{}", s.host, s.port);
            ask(&c, bicraft_mysql::FUNCTION, &[text(server), text("shop")])
        },
    },
    https(
        "Db2",
        &["crates/db2/src/conn.rs", "crates/db2/src/lib.rs"],
        |s, _| {
            let c = bicraft_db2::Db2Connector::new(signed_in!(bicraft_db2), Default::default());
            let server = format!("{}:{}", s.host, s.port);
            ask(&c, bicraft_db2::FUNCTION, &[text(server), text("sample")])
        },
    ),
    https(
        "SAP HANA",
        &["crates/hana/src/conn.rs", "crates/hana/src/lib.rs"],
        |s, _| {
            let c = bicraft_hana::HanaConnector::new(signed_in!(bicraft_hana), Default::default());
            let options = Arg::Record(vec![("Implementation".into(), text("2.0"))]);
            let server = format!("{}:{}", s.host, s.port);
            ask(&c, bicraft_hana::FUNCTION, &[text(server), options])
        },
    ),
    https(
        "Exasol",
        &["crates/exasol/src/conn.rs", "crates/exasol/src/lib.rs"],
        |s, _| {
            let c = bicraft_exasol::ExasolConnector::new(signed_in!(bicraft_exasol), Default::default());
            let server = format!("{}:{}", s.host, s.port);
            ask(&c, bicraft_exasol::FUNCTION, &[text(server), text("Yes")])
        },
    ),
    https(
        "Oracle",
        &["crates/oracle/src/conn.rs", "crates/oracle/src/lib.rs"],
        |s, _| {
            let c = bicraft_oracle::OracleConnector::new(signed_in!(bicraft_oracle), Default::default());
            let server = format!("tcps://{}:{}/PDB", s.host, s.port);
            ask(&c, bicraft_oracle::FUNCTION, &[text(server)])
        },
    ),
    https(
        "Active Directory",
        &["crates/ldap/src/conn.rs", "crates/ldap/src/lib.rs"],
        |s, _| {
            let c = bicraft_ldap::ActiveDirectoryConnector::new(signed_in!(bicraft_ldap), Default::default());
            ask(
                &c,
                bicraft_ldap::FUNCTION,
                &[text(format!("{}:{}", s.host, s.port))],
            )
        },
    ),
    https("a sign-in to a source", &["crates/auth/src/signin.rs"], |s, _| {
        use bicraft_auth::signin::{Client, DeviceFlow, Endpoints};
        let at = |p: &str| format!("{}/{p}", s.url());
        let client = Client::new(
            Endpoints {
                authorize: at("authorize"),
                token: at("token"),
                device: Some(at("device")),
            },
            "app",
            vec!["openid".into()],
        )
        .unwrap();
        DeviceFlow::start(&client)
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default()
    }),
    https("an OIDC issuer's keys", &["crates/auth/src/oidc.rs"], |s, dir| {
        let auth = authenticator(dir, json!({"issuer": s.url(), "audiences": ["b"]}));
        auth.prefetch().into_iter().map(|(_, why)| why).collect()
    }),
    https(
        "a token's introspection",
        &["crates/auth/src/introspect.rs"],
        |s, dir| {
            std::fs::write(dir.join("secret"), "s").unwrap();
            let auth = authenticator(
                dir,
                json!({"issuer": s.url(), "audiences": ["b"], "introspection": {
                    "endpoint": format!("{}/introspect", s.url()), "client_id": "b",
                    "client_secret_file": "secret"}}),
            );
            let peer = std::net::Ipv4Addr::LOCALHOST.into();
            let e = auth
                .authenticate(peer, |h| (h == "authorization").then_some("Bearer opaque"), &[])
                .unwrap_err();
            // the caller is not told the reason, which goes to the server's log
            assert!(format!("{e:?}").contains("introspection failed"), "{e:?}");
            auth.take_troubles().concat()
        },
    ),
    https(
        "the controller's Kubernetes API",
        &["crates/controller/src/kube.rs"],
        |s, _| {
            use bicraft_controller::kube::{HttpKube, Kube, Resource};
            HttpKube::with_url(&s.url(), "bicraft.dev", "bi")
                .unwrap()
                .list(Resource::Workspace, None)
                .err()
                .map(|e| e.message)
                .unwrap_or_default()
        },
    ),
    https(
        "`bicraft-cli ui --url`",
        &["apps/bicraft-cli/src/ui_cmd.rs"],
        |s, dir| {
            let control = dir.join("control.json");
            std::fs::write(&control, json!({"kind": "serve", "token": "t"}).to_string()).unwrap();
            let out = Command::new(env!("CARGO_BIN_EXE_bicraft-cli"))
                .args(["ui", "--control"])
                .arg(&control)
                .args(["--url", &format!("{}/w/a/view/", s.url()), "ui.inspect"])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stderr).into_owned()
        },
    ),
];

/// The clients [`CLIENTS`] cannot run, with where their own test is.
const ELSEWHERE: &[(&str, &str)] = &[
    // SQL Server runs TLS inside its own packets: its scripted server, below
    ("crates/sqlserver/src/lib.rs", "sql_server"),
    // `apps/bicraft-desktop/src/remote.rs`, the test beside it
    (
        "apps/bicraft-desktop/src/remote.rs",
        "a_companys_own_authority_is_trusted",
    ),
];

fn hive(s: &Server, protocol: f64) -> String {
    use bicraft_hive::*;
    let c = HiveConnector::new(
        Flavor::Spark,
        Arc::new(|_: &str| {
            Ok(Some(Credential {
                user: "reader".into(),
                password: Password::new("pw"),
            }))
        }),
        Settings::default(),
    );
    let server = match protocol {
        2.0 => format!("{}/cliservice", s.url()),
        _ => format!("{}:{}", s.host, s.port),
    };
    ask(&c, SPARK_FUNCTION, &[text(server), Arg::Number(protocol)])
}

fn authenticator(dir: &Path, issuer: serde_json::Value) -> Authenticator {
    let config = dir.join("auth.json");
    std::fs::write(
        &config,
        json!({"oidc": [issuer], "acl": [{"subject": "*", "workspaces": "*"}]}).to_string(),
    )
    .unwrap();
    Authenticator::new(bicraft_auth::AuthConfig::from_file(&config).unwrap()).unwrap()
}

/// The clients of a database's own protocol.
const DATABASES: &[&str] = &[
    "Spark over Thrift",
    "PostgreSQL",
    "Netezza",
    "MySQL and MariaDB",
    "Db2",
    "SAP HANA",
    "Exasol",
    "Oracle",
    "Active Directory",
];

/// The child's work behind the proxy that `BICRAFT_PROXY` names.
fn run_behind_a_proxy() {
    let dir = TempDir::new("own-authority-proxy");
    let (ca, der) = ocsp_pki::ca();
    std::fs::write(std::env::var_os(PEM).unwrap(), ocsp_pki::pem("CERTIFICATE", &der)).unwrap();
    let mut wrong = Vec::new();
    // (these take their service's own hosts, or a test address on this machine, which goes to no proxy)
    let far = |c: &&Client| !["Databricks", "Snowflake", "Salesforce", "Amazon S3"].contains(&c.name);
    for c in CLIENTS.iter().filter(far) {
        let server = Server::start(&ca, FAR, c.before);
        let said = (c.run)(&server, dir.path());
        let through = server.accepted.load(Ordering::SeqCst) > 0;
        let database = DATABASES.contains(&c.name);
        if through == database || said.contains("not a database's own protocol") != database {
            wrong.push(format!("{}: got through: {through}; said: {said}", c.name));
        }
        assert!(!said.contains("hunter2"), "{}: {said}", c.name);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The child's work: `role` says whose authority the file of `BICRAFT_CA_FILE` holds.
fn run_clients(role: &str) {
    if role == "proxy" {
        return run_behind_a_proxy();
    }
    let dir = TempDir::new("own-authority-child");
    let (ca, der) = ocsp_pki::ca();
    let trusted = ["own", "system"].contains(&role);
    let named = role != "other";
    let mut pem = ocsp_pki::pem("CERTIFICATE", &if named { der } else { ocsp_pki::ca().1 });
    if named {
        // a file of several authorities, as a company's often is
        pem.extend_from_slice(bicraft_sqlserver::fake::CA_PEM);
        pem.extend_from_slice(bicraft_postgres::fake::CA_PEM);
    }
    std::fs::write(std::env::var_os(PEM).unwrap(), pem).unwrap();
    let mut wrong = Vec::new();
    for c in CLIENTS {
        let server = Server::start(&ca, "localhost", c.before);
        let said = (c.run)(&server, dir.path());
        let through = match c.name {
            "Netezza" => !said.contains("TLS connection failed"),
            _ => server.accepted.load(Ordering::SeqCst) > 0,
        };
        let told = said.contains(CA_FILE);
        if through != trusted || told == trusted {
            wrong.push(format!("{}: got through: {through}; said: {said}", c.name));
        }
    }
    let fake = bicraft_sqlserver::fake::start(bicraft_sqlserver::fake::Script::new(
        "reader",
        "pw",
        Arc::new(|_: &str| None),
    ))
    .unwrap();
    let c = bicraft_sqlserver::SqlServerConnector::new(
        Arc::new(|_: &str| {
            Ok(bicraft_sqlserver::Credential::Sql {
                user: "reader".into(),
                password: bicraft_sqlserver::Password::new("pw"),
            })
        }),
        Default::default(),
    );
    let said = ask(&c, "Sql.Databases", &[text(fake.server())]);
    if fake.seen().logins.is_empty() == trusted || said.contains(CA_FILE) == trusted {
        wrong.push(format!("SQL Server: {said}"));
    }
    assert!(wrong.is_empty(), "with `{role}`:\n{}", wrong.join("\n"));
}

#[test]
fn every_client_trusts_the_companys_authority_when_it_is_named_and_only_then() {
    if let Ok(role) = std::env::var(ROLE) {
        return run_clients(&role);
    }
    let dir = TempDir::new("own-authority");
    let proxy = proxy::Proxy::start(Some("Basic amFuZTpodW50ZXIy"));
    let runs: Vec<_> = ["own", "none", "other", "system", "system-off", "proxy"]
        .map(|role| {
            let mut c = Command::new(std::env::current_exe().unwrap());
            c.args([
                "own_authority::every_client_trusts_the_companys_authority_when_it_is_named_and_only_then",
                "--exact",
                "--nocapture",
            ])
            .env(ROLE, role)
            .env_remove(CA_FILE)
            .env_remove("SSL_CERT_FILE")
            .env_remove("SSL_CERT_DIR");
            let file = dir.path().join(format!("{role}.pem"));
            c.env(PEM, &file);
            match role {
                "none" => &mut c,
                "system" => c.env("SSL_CERT_FILE", file),
                "system-off" => c
                    .env("SSL_CERT_FILE", file)
                    .env("BICRAFT_SYSTEM_CERTIFICATES", "0"),
                "proxy" => c
                    .env(CA_FILE, file)
                    .env("BICRAFT_PROXY", proxy.url())
                    .env("BICRAFT_PROXY_USER", "jane")
                    .env("BICRAFT_PROXY_PASSWORD", "hunter2"),
                _ => c.env(CA_FILE, file),
            };
            c.stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());
            c.spawn().unwrap()
        })
        .into_iter()
        .map(|c| c.wait_with_output().unwrap())
        .collect();
    for out in runs {
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr) + String::from_utf8_lossy(&out.stdout)
        );
    }
}

/// The shipped Rust of `dir`, by path from the workspace's root, without whitespace, comments nor
/// test modules.
fn sources(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        if name.contains("test") || name.contains("fake") {
            continue;
        }
        if p.is_dir() {
            sources(root, &p, out);
        } else if name.ends_with(".rs") {
            let text = std::fs::read_to_string(&p).unwrap();
            let shipped = text.split("#[cfg(test)]").next().unwrap_or_default();
            let code: String = shipped
                .lines()
                .filter(|l| !l.trim_start().starts_with("//"))
                .flat_map(str::split_whitespace)
                .collect();
            let path = p.strip_prefix(root).unwrap().to_string_lossy();
            out.push((path.replace('\\', "/"), code));
        }
    }
}

#[test]
fn the_table_holds_every_client() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    for group in ["crates", "apps"] {
        for e in std::fs::read_dir(root.join(group)).unwrap() {
            let src = e.unwrap().path().join("src");
            if src.is_dir() {
                sources(&root, &src, &mut files);
            }
        }
    }
    // where the setting itself is read, and what carries it to the connectors
    let carriers = [
        "crates/env/src/authority.rs",
        "crates/env/src/authority/route.rs",
        "crates/data/src/reach.rs",
        "crates/data/src/wire/tls.rs",
    ];
    let mut clients = BTreeSet::new();
    for (path, code) in &files {
        if carriers.contains(&path.as_str()) {
            continue;
        }
        let made = code.matches("config_builder()").count();
        let trusting = code.matches("http_agent(").count() + code.matches("direct_agent(").count();
        assert!(
            made <= trusting,
            "{path}: an HTTP client made without bicraft_env::authority::http_agent"
        );
        // (ureq reads the variables by itself otherwise, and not as curl does)
        assert_eq!(
            made,
            code.matches(".proxy(None)").count(),
            "{path}: an HTTP client that chooses its own proxy"
        );
        for bare in [
            "Agent::new",
            ".new_agent(",
            "Agent::with_parts(",
            "ureq::get(",
            "ureq::post(",
            "TLS_SERVER_ROOTS",
        ] {
            assert!(
                !code.contains(bare),
                "{path}: {bare} knows the bundled roots only"
            );
        }
        // one certificate, by its fingerprint: Exasol's drivers do the same
        let pinned = path == "crates/exasol/src/tls.rs" && code.matches("ClientConfig::builder").count() == 1;
        assert!(
            pinned || !code.contains("ClientConfig::builder"),
            "{path}: a TLS client made without wire::tls::Product"
        );
        if made > 0 || code.contains(".cached_config(") || code.contains(".handshake(") {
            clients.insert(path.as_str());
        }
    }
    // the server's own side of TLS
    clients.remove("crates/http/src/tls.rs");
    let listed: BTreeSet<&str> = CLIENTS
        .iter()
        .flat_map(|c| c.files.iter().copied())
        .chain(ELSEWHERE.iter().map(|(f, _)| *f))
        .collect();
    assert_eq!(clients, listed, "a client without its row in this test");
}

/// A server never starts on a setting it cannot use.
/// A handshake in memory with a server on `localhost` that shows `der`, by a client that asks for `host` and
/// was given `named`.
fn handshake(der: &[u8], key: &ocsp_pki::Key, host: &str, named: &[Vec<u8>]) -> Result<(), rustls::Error> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let pem = ocsp_pki::pem("PRIVATE KEY", &key.pkcs8);
    let server = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(der.to_vec())],
            PrivateKeyDer::from_pem_slice(&pem).unwrap(),
        )?;
    let mut server = rustls::ServerConnection::new(Arc::new(server))?;
    let config = bicraft_env::authority::client_config(named).unwrap();
    let mut client = rustls::ClientConnection::new(config, host.to_string().try_into().unwrap())?;
    while client.is_handshaking() {
        let mut wire = Vec::new();
        client.write_tls(&mut wire).unwrap();
        server.read_tls(&mut wire.as_slice()).unwrap();
        server.process_new_packets()?;
        wire.clear();
        server.write_tls(&mut wire).unwrap();
        client.read_tls(&mut wire.as_slice()).unwrap();
        client.process_new_packets()?;
    }
    Ok(())
}

/// A server that signed its certificate itself is told apart and, once that certificate is named, reached:
/// for its own host, while it is valid, and no other certificate of its key's.
#[test]
fn a_server_signed_by_itself_is_trusted_when_its_certificate_is_named() {
    const LATER: &str = "491231235959Z";
    for ca in [true, false] {
        let (der, key) = ocsp_pki::self_signed(ca, LATER);
        let e = handshake(&der, &key, "localhost", &[]).unwrap_err();
        assert!(bicraft_env::authority::self_signed(&e), "{e}");
        let what = bicraft_env::authority::hint(&e).unwrap();
        assert!(what.contains(CA_FILE), "{what}");
        let product = bicraft_data::wire::tls::Product {
            name: "PostgreSQL",
            env: "BICRAFT_POSTGRESQL",
        };
        let said = product.tls_error(&e).message;
        assert!(
            said.contains("BICRAFT_POSTGRESQL_CA_FILE") && said.contains(CA_FILE),
            "{said}"
        );

        let named = [der.clone()];
        handshake(&der, &key, "localhost", &named).unwrap();
        assert!(handshake(&der, &key, "elsewhere.example", &named).is_err());
        let (other, other_key) = ocsp_pki::self_signed(ca, LATER);
        assert!(handshake(&other, &other_key, "localhost", &named).is_err());
        let (old, old_key) = ocsp_pki::self_signed(ca, "210101000000Z");
        assert!(handshake(&old, &old_key, "localhost", std::slice::from_ref(&old)).is_err());
    }
}

#[test]
fn serve_refuses_a_file_that_holds_no_authority() {
    let dir = TempDir::new("own-authority-serve");
    let file = dir.path().join("ca.pem");
    std::fs::write(&file, "not a certificate").unwrap();
    for named in [file, dir.path().join("missing.pem")] {
        let out = Command::new(env!("CARGO_BIN_EXE_bicraft-cli"))
            .args(["serve", "--listen", "127.0.0.1:0", "--root"])
            .arg(dir.path())
            .env(CA_FILE, named)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && said.contains(CA_FILE), "{said}");
    }
}
