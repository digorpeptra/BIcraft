//! ODBC connection strings (`Odbc.DataSource`, `Odbc.Query`): their `key=value` attributes, and
//! the drivers whose databases BIcraft reaches through one of its own connectors instead of the
//! driver (docs/formats/odbc.md).
//!
//! Role: map connector
//!
//! The attributes follow the ODBC grammar of `SQLDriverConnect` (Microsoft Learn): `key=value`
//! pairs split at `;`, a value in braces keeping its `;` and `=` (`}}` a literal `}`), keys
//! compared without regard to case, and the first occurrence of a repeated key winning. A
//! driver of [`DRIVERS`] maps the keywords its vendor documents (server, port, database,
//! schema, warehouse, HTTP path, encryption) onto the arguments of the M function of BIcraft's
//! matching connector (`Sql.Database`, `PostgreSQL.Database`, `MySQL.Database`,
//! `MariaDB.Contents`, `Snowflake.Databases`, `ClickHouse.Database`,
//! `DatabricksMultiCloud.Catalogs`, `ApacheSpark.Tables`, `DB2.Database`, `Impala.Database`,
//! `ApacheHiveLLAP.Database`, `Informix.Database`, `Exasol.Database`, `Vertica.Database`,
//! `SapHana.Database`). A user name,
//! password, token or key in the connection string is refused: Desktop's ODBC dialog takes the connection string's
//! non-credential properties and the credentials apart (Microsoft Learn, *ODBC*), and BIcraft
//! signs in with the mapped connector's credentials. No error ever repeats an attribute's value
//! or a fragment that could be part of one.

/// The longest connection string read, in bytes.
pub const MAX_LEN: usize = 8192;
/// The most attributes one connection string may hold.
pub const MAX_ATTRIBUTES: usize = 128;

/// The attributes of an ODBC connection string, in order (repeated keys kept: [`get`] reads the
/// first), or why it is malformed. The message names attributes by position only, never by
/// their text, which may hold a secret.
pub fn parse(text: &str) -> Result<Vec<(String, String)>, String> {
    if text.len() > MAX_LEN {
        return Err(format!(
            "the ODBC connection string is longer than {MAX_LEN} bytes"
        ));
    }
    let mut out: Vec<(String, String)> = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start_matches(|c: char| c == ';' || c.is_whitespace());
        if rest.is_empty() {
            return Ok(out);
        }
        let n = out.len().saturating_add(1);
        if n > MAX_ATTRIBUTES {
            return Err(format!(
                "the ODBC connection string has more than {MAX_ATTRIBUTES} attributes"
            ));
        }
        let eq = rest.find('=');
        let semi = rest.find(';');
        let Some(eq) = eq.filter(|&e| semi.is_none_or(|s| e < s)) else {
            return Err(format!("attribute {n} of the ODBC connection string has no `=`"));
        };
        let key = rest.get(..eq).unwrap_or_default().trim();
        if key.is_empty() {
            return Err(format!(
                "attribute {n} of the ODBC connection string has no keyword"
            ));
        }
        let after = rest.get(eq + 1..).unwrap_or_default().trim_start();
        let (value, next) = if let Some(inner) = after.strip_prefix('{') {
            let mut value = String::new();
            let mut chars = inner.char_indices().peekable();
            let mut end = None;
            while let Some((i, c)) = chars.next() {
                if c == '}' {
                    if chars.peek().map(|&(_, d)| d) == Some('}') {
                        value.push('}');
                        chars.next();
                        continue;
                    }
                    end = Some(i + 1);
                    break;
                }
                value.push(c);
            }
            let Some(end) = end else {
                return Err(format!(
                    "the braced value of attribute {n} of the ODBC connection string is not closed"
                ));
            };
            let tail = inner.get(end..).unwrap_or_default().trim_start();
            if !(tail.is_empty() || tail.starts_with(';')) {
                return Err(format!(
                    "attribute {n} of the ODBC connection string has text after its braced value"
                ));
            }
            (value, tail)
        } else {
            match after.find(';') {
                Some(s) => (
                    after.get(..s).unwrap_or_default().trim_end().to_string(),
                    after.get(s..).unwrap_or_default(),
                ),
                None => (after.trim_end().to_string(), ""),
            }
        };
        out.push((key.to_string(), value));
        rest = next;
    }
}

/// The value of the first attribute named `key` (case ignored), trimmed.
pub fn get<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim())
}

/// The first of `keys` the connection string names, with its value.
fn first_of<'a>(pairs: &'a [(String, String)], keys: &[&str]) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(k, _)| keys.iter().any(|w| k.eq_ignore_ascii_case(w)))
        .map(|(_, v)| v.trim())
}

/// A driver name without the braces a record's value may keep.
fn bare(driver: &str) -> &str {
    driver.trim().trim_start_matches('{').trim_end_matches('}').trim()
}

/// The database family a driver reaches, by BIcraft's connector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    SqlServer,
    PostgreSql,
    MySql,
    MariaDb,
    Snowflake,
    ClickHouse,
    /// A Databricks workspace: the Databricks driver, or the Spark driver given a workspace host.
    Databricks,
    /// A Spark Thrift server: the Spark driver given any other host.
    Spark,
    Db2,
    /// An Impala daemon (`Impala.Database`).
    Impala,
    /// A HiveServer2 (`ApacheHiveLLAP.Database`).
    Hive,
    /// An Informix server's DRDA listener (`Informix.Database`).
    Informix,
    /// An Exasol cluster (`Exasol.Database`).
    Exasol,
    /// A Vertica database (`Vertica.Database`).
    Vertica,
    /// An SAP HANA server (`SapHana.Database`).
    SapHana,
}

/// The drivers BIcraft stands in for, by the names their vendors document (compared without
/// regard to case): Microsoft's ODBC drivers for SQL Server (and the older SQL Server Native
/// Client and `SQL Server` drivers), psqlODBC's PostgreSQL drivers (its documentation shows
/// `PostgreSQL Unicode`; the ANSI and `(x64)` names are those its Windows installer registers),
/// Snowflake's (`Snowflake ODBC` since its 4.x releases, `SnowflakeDSIIDriver` before),
/// ClickHouse's Unicode driver, the Databricks driver and the Simba Spark driver it replaced,
/// IBM's Db2 CLI/ODBC driver, Cloudera's and Simba's Impala and Hive drivers (with the `32-bit`
/// and `64-bit` names their Linux guides register), IBM's Informix driver, Exasol's (`Exasol
/// Driver` and `Exasol`, the names its page's examples write), Vertica's (`Vertica`, its
/// `odbcinst.ini` example), SAP HANA's `HDBODBC` (64-bit) and `HDBODBC32`. MySQL Connector/ODBC's and MariaDB Connector/ODBC's names carry
/// their version (`MySQL ODBC 26.10 Driver`, `MariaDB ODBC 3.1 Driver`): [`family`] matches them
/// by shape.
pub const DRIVERS: &[(&str, Family)] = &[
    ("ODBC Driver 18 for SQL Server", Family::SqlServer),
    ("ODBC Driver 17 for SQL Server", Family::SqlServer),
    ("ODBC Driver 13.1 for SQL Server", Family::SqlServer),
    ("ODBC Driver 13 for SQL Server", Family::SqlServer),
    ("ODBC Driver 11 for SQL Server", Family::SqlServer),
    ("SQL Server Native Client 11.0", Family::SqlServer),
    ("SQL Server Native Client 10.0", Family::SqlServer),
    ("SQL Server", Family::SqlServer),
    ("PostgreSQL Unicode", Family::PostgreSql),
    ("PostgreSQL ANSI", Family::PostgreSql),
    ("PostgreSQL Unicode(x64)", Family::PostgreSql),
    ("PostgreSQL ANSI(x64)", Family::PostgreSql),
    ("Snowflake ODBC", Family::Snowflake),
    ("SnowflakeDSIIDriver", Family::Snowflake),
    ("ClickHouse ODBC Driver (Unicode)", Family::ClickHouse),
    ("Simba Spark ODBC Driver", Family::Spark),
    ("Databricks ODBC Driver", Family::Databricks),
    ("IBM DB2 ODBC DRIVER", Family::Db2),
    ("Cloudera ODBC Driver for Impala", Family::Impala),
    ("Cloudera ODBC Driver for Impala 32-bit", Family::Impala),
    ("Cloudera ODBC Driver for Impala 64-bit", Family::Impala),
    ("Simba Impala ODBC Driver", Family::Impala),
    ("Simba Impala ODBC Driver 32-bit", Family::Impala),
    ("Simba Impala ODBC Driver 64-bit", Family::Impala),
    ("Cloudera ODBC Driver for Apache Hive", Family::Hive),
    ("Cloudera ODBC Driver for Apache Hive 32-bit", Family::Hive),
    ("Cloudera ODBC Driver for Apache Hive 64-bit", Family::Hive),
    ("Simba Apache Hive ODBC Connector", Family::Hive),
    ("Simba Apache Hive ODBC Connector 32-bit", Family::Hive),
    ("Simba Apache Hive ODBC Connector 64-bit", Family::Hive),
    ("IBM INFORMIX ODBC DRIVER", Family::Informix),
    ("Exasol Driver", Family::Exasol),
    ("Exasol", Family::Exasol),
    ("Vertica", Family::Vertica),
    ("HDBODBC", Family::SapHana),
    ("HDBODBC32", Family::SapHana),
];

/// A version: digits and dots, starting with a digit, at most 8 characters.
fn is_version(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 8
        && v.starts_with(|c: char| c.is_ascii_digit())
        && v.chars().all(|c| c.is_ascii_digit() || c == '.')
}

/// The family of a driver name (braces allowed), when BIcraft stands in for it.
pub fn family(driver: &str) -> Option<Family> {
    let d = bare(driver);
    if let Some((_, f)) = DRIVERS.iter().find(|(n, _)| n.eq_ignore_ascii_case(d)) {
        return Some(*f);
    }
    let lower = d.to_ascii_lowercase();
    // MySQL ODBC <version> [Unicode |ANSI ]Driver
    if let Some(rest) = lower
        .strip_prefix("mysql odbc ")
        .and_then(|r| r.strip_suffix(" driver"))
    {
        let version = rest
            .strip_suffix(" unicode")
            .or_else(|| rest.strip_suffix(" ansi"))
            .unwrap_or(rest);
        return is_version(version).then_some(Family::MySql);
    }
    // MariaDB ODBC <version> Driver
    if let Some(version) = lower
        .strip_prefix("mariadb odbc ")
        .and_then(|r| r.strip_suffix(" driver"))
    {
        return is_version(version).then_some(Family::MariaDb);
    }
    None
}

/// An argument of the mapped M function, after the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Param {
    Text(String),
    Number(u16),
    Null,
}

/// How `Odbc.Query` runs its statement over the mapped connector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Statement {
    /// As `Value.NativeQuery` on the node the connection string names.
    Native,
    /// As the function's `Query` option (`DB2.Database`, `Informix.Database`, `SapHana.Database`).
    QueryOption,
    /// Not run: why.
    Refused(String),
}

/// The connector call an ODBC connection string stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// The family of its database (for the Spark driver, Spark or Databricks by the host).
    pub family: Family,
    /// BIcraft's connector, and the credential kind its sign-in is kept under (`sqlserver`,
    /// `postgresql`, `mysql`, `mariadb`, `snowflake`, `clickhouse`, `databricks`, `spark`, `db2`,
    /// `impala`, `hivellap`, `informix`, `exasol`, `vertica`, `saphana`).
    pub kind: &'static str,
    /// The M function the call runs as: `Sql.Database` (`Sql.Databases` without a database),
    /// `PostgreSQL.Database`, `MySQL.Database`, `MariaDB.Contents`, `Snowflake.Databases`,
    /// `ClickHouse.Database`, `DatabricksMultiCloud.Catalogs` (`Databricks.Catalogs` for Azure),
    /// `ApacheSpark.Tables`, `DB2.Database`, `Impala.Database`, `ApacheHiveLLAP.Database`,
    /// `Informix.Database`, `Exasol.Database`, `Vertica.Database`, `SapHana.Database`.
    pub function: &'static str,
    /// The server, the function's first argument and the key of its credentials (`host,port`
    /// for SQL Server, `host:port` for most others, the host alone for Snowflake, ClickHouse and
    /// Databricks, Exasol's host list and SAP HANA's serverNode as written).
    pub server: String,
    pub database: Option<String>,
    /// The function's arguments after the server, before its options record.
    pub args: Vec<Param>,
    /// Fields of the options record the connection string sets (Snowflake's `Role`,
    /// ClickHouse's `SSLMode` and `Timeout`).
    pub options: Vec<(&'static str, String)>,
    /// Whether the function takes an options record (`MariaDB.Contents` and `Exasol.Database` do
    /// not).
    pub takes_options: bool,
    /// The steps from the function's navigation root to the node the connection string names
    /// (`Name`, `Kind`): Snowflake's database and schema, Databricks' catalog and schema,
    /// ClickHouse's database.
    pub path: Vec<(String, &'static str)>,
    /// How Get data's ODBC listing reads that node.
    pub listing: Listing,
    /// How `Odbc.Query` runs over it.
    pub statement: Statement,
}

/// How Get data lists the tables of the node an ODBC connection string reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listing {
    /// A flat list of tables (`Name`, `Schema`, `Item`, `Kind`), reached by `Schema` and `Item`.
    Flat,
    /// Levels reached by `Name` and `Kind`, of these kinds in order (none: the node lists its
    /// tables and views by `Name` and `Kind`).
    Tree(&'static [&'static str]),
    /// Not listed (`Sql.Databases`: a database is named in the connection string instead).
    Unlisted,
}

/// What an ODBC connection string reaches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reach {
    /// A driver BIcraft stands in for.
    Mapped(Target),
    /// A connection BIcraft does not make (a DSN, another driver): why, naming the DSN or driver.
    External(String),
}

/// The keywords that carry a credential or a secret (or name a file holding one), refused in the
/// connection string whatever the driver: user names and passwords; Snowflake's token,
/// passcode, key-pair and OAuth keywords; the Databricks and Spark drivers' OAuth, JWT, token
/// cache and proxy secrets; MariaDB's and ClickHouse's client keys; Db2's key store password;
/// the Impala driver's JWT and the Hive driver's client key and its password; Exasol's user and
/// password keywords; Vertica's OAuth tokens and client key; SAP HANA's key store, X.509 key,
/// client-side encryption and proxy secrets (its proxy user name may hold a JWT).
const CREDENTIALS: &[&str] = &[
    "uid",
    "pwd",
    "user",
    "username",
    "password",
    "user id",
    "token",
    "token_file_path",
    "passcode",
    "priv_key_file",
    "priv_key_file_pwd",
    "priv_key_base64",
    "priv_key_pwd",
    "oauth_client_secret",
    "auth_accesstoken",
    "auth_refreshtoken",
    "auth_client_secret",
    "auth_jwt_key_file",
    "auth_jwt_key_passphrase",
    "auth_jwt_passphrase",
    "tokencachepassphrase",
    "proxypwd",
    "sslkey",
    "tlskeypwd",
    "privatekeyfile",
    "sslclientkeystoredbpassword",
    "sslclientkeystash",
    "jwtstring",
    "clientprivatekey",
    "clientprivatekeypassword",
    "userid",
    "exauid",
    "exapwd",
    "oauthaccesstoken",
    "oauthrefreshtoken",
    "oauthclientsecret",
    "sslkeyfile",
    "sslkeystore",
    "sslkeystorepassword",
    "authenticationx509",
    "authenticationx509password",
    "csekeystorepassword",
    "clientside_encryption_keystore_password",
    "proxypassword",
    "proxy_password",
    "proxyusername",
    "proxy_userid",
];

/// The keywords each family maps (besides `driver`), and those that change nothing in the rows
/// read.
struct Words {
    family: Family,
    what: &'static str,
    mapped: &'static [&'static str],
    ignored: &'static [&'static str],
}

/// The Spark and Databricks drivers' keywords.
const SPARK_MAPPED: &[&str] = &[
    "host",
    "port",
    "httppath",
    "ssl",
    "thrifttransport",
    "authmech",
    "catalog",
    "schema",
];

const WORDS: &[Words] = &[
    Words {
        family: Family::SqlServer,
        what: "SQL Server",
        mapped: &[
            "server",
            "address",
            "addr",
            "database",
            "encrypt",
            "trustservercertificate",
            "trusted_connection",
            "authentication",
        ],
        ignored: &[
            "app",
            "wsid",
            "description",
            "multisubnetfailover",
            "applicationintent",
            "connectretrycount",
            "connectretryinterval",
        ],
    },
    Words {
        family: Family::PostgreSql,
        what: "PostgreSQL",
        mapped: &["server", "servername", "port", "database", "sslmode"],
        ignored: &["description"],
    },
    Words {
        family: Family::MySql,
        what: "MySQL",
        mapped: &["server", "port", "database", "sslmode"],
        ignored: &["description"],
    },
    Words {
        family: Family::MariaDb,
        what: "MariaDB",
        mapped: &[
            "server",
            "servername",
            "port",
            "database",
            "db",
            "forcetls",
            "sslverify",
        ],
        ignored: &["description", "no_prompt"],
    },
    Words {
        family: Family::Snowflake,
        what: "Snowflake",
        mapped: &[
            "server",
            "port",
            "warehouse",
            "database",
            "schema",
            "role",
            "authenticator",
        ],
        ignored: &["description", "tracing", "application", "login_timeout"],
    },
    Words {
        family: Family::ClickHouse,
        what: "ClickHouse",
        mapped: &[
            "host", "server", "port", "database", "proto", "sslmode", "timeout",
        ],
        ignored: &["description"],
    },
    Words {
        family: Family::Databricks,
        what: "Databricks",
        mapped: SPARK_MAPPED,
        ignored: &["description", "useragententry"],
    },
    Words {
        family: Family::Spark,
        what: "Spark",
        mapped: SPARK_MAPPED,
        ignored: &["description", "useragententry"],
    },
    Words {
        family: Family::Db2,
        what: "Db2",
        mapped: &["hostname", "port", "database", "protocol", "security"],
        ignored: &["description"],
    },
    Words {
        family: Family::Impala,
        what: "Impala",
        mapped: &[
            "host",
            "server",
            "port",
            "schema",
            "authmech",
            "transportmode",
            "httppath",
            "ssl",
        ],
        ignored: &["description"],
    },
    Words {
        family: Family::Hive,
        what: "Hive",
        mapped: &[
            "host",
            "port",
            "schema",
            "hiveservertype",
            "thrifttransport",
            "httppath",
            "authmech",
            "ssl",
        ],
        ignored: &["description"],
    },
    Words {
        family: Family::Exasol,
        what: "Exasol",
        mapped: &["exahost", "exaschema", "sslcertificate"],
        ignored: &["description"],
    },
    Words {
        family: Family::Vertica,
        what: "Vertica",
        mapped: &["servername", "server", "host", "port", "database", "sslmode"],
        ignored: &["description", "label", "sessionlabel"],
    },
    Words {
        family: Family::SapHana,
        what: "SAP HANA",
        mapped: &[
            "servernode",
            "databasename",
            "currentschema",
            "encrypt",
            "sslvalidatecertificate",
        ],
        ignored: &["description"],
    },
    Words {
        family: Family::Informix,
        what: "Informix",
        mapped: &["host", "service", "serv", "database", "db"],
        ignored: &["description", "desc", "server", "srvr"],
    },
];

fn words(f: Family) -> Option<&'static Words> {
    WORDS.iter().find(|w| w.family == f)
}

/// What the attributes of an ODBC connection string reach: a connector call, a connection
/// BIcraft does not make, or (`Err`) why a driver BIcraft stands in for cannot run it. A DSN
/// named before the driver wins, as `SQLDriverConnect` reads them.
pub fn reach(pairs: &[(String, String)]) -> Result<Reach, String> {
    let first = pairs.iter().find(|(k, _)| {
        ["dsn", "filedsn", "driver"]
            .iter()
            .any(|w| k.eq_ignore_ascii_case(w))
    });
    let driver = match first {
        None => {
            return Ok(Reach::External(
                "the ODBC connection string names no driver".into(),
            ));
        }
        Some((k, v)) if !k.eq_ignore_ascii_case("driver") => {
            return Ok(Reach::External(format!(
                "the ODBC connection string names the data source `{}` ({}=…): BIcraft reads no \
                 ODBC data source names; give the driver and its keywords instead (driver={{…}};server=…)",
                v.trim(),
                k.to_ascii_lowercase()
            )));
        }
        Some((_, v)) => bare(v),
    };
    let Some(family) = family(driver) else {
        return Ok(Reach::External(format!(
            "BIcraft has no stand-in for the ODBC driver `{driver}`: it runs ODBC connections \
             through its own connectors for the SQLite, SQL Server, PostgreSQL, MySQL, MariaDB, \
             Snowflake, ClickHouse, Spark, Databricks, IBM Db2, Impala, Hive, IBM Informix, Exasol, \
             Vertica and SAP HANA drivers only"
        )));
    };
    target(family, pairs).map(Reach::Mapped)
}

/// The value of `key`, when the connection string gives a non-empty one.
fn given<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    get(pairs, key).filter(|v| !v.is_empty())
}

/// The value of the first of `keys`, or the error naming the first as missing.
fn required<'a>(pairs: &'a [(String, String)], keys: &[&str], what: &str) -> Result<&'a str, String> {
    match first_of(pairs, keys).filter(|v| !v.is_empty()) {
        Some(v) => Ok(v),
        None => Err(format!(
            "the {what} ODBC connection string names no {} ({}=…)",
            match keys.first().copied().unwrap_or_default() {
                "server" | "servername" | "host" | "hostname" | "servernode" | "exahost" => "server",
                "httppath" => "HTTP path",
                k => k,
            },
            keys.first().copied().unwrap_or_default()
        )),
    }
}

/// The `port` keyword: none, or a number from 1 to 65535.
fn port(pairs: &[(String, String)], what: &str) -> Result<Option<u16>, String> {
    match given(pairs, "port") {
        None => Ok(None),
        Some(p) => match p.parse::<u16>() {
            Ok(p) if p > 0 => Ok(Some(p)),
            _ => Err(format!("the {what} ODBC port must be a number from 1 to 65535")),
        },
    }
}

/// `server`, with `:port` when a port is given.
fn with_port(server: &str, port: Option<u16>) -> String {
    match port {
        Some(p) => format!("{server}:{p}"),
        None => server.to_string(),
    }
}

/// The connector call of a connection string whose driver is of `family`.
fn target(family: Family, pairs: &[(String, String)]) -> Result<Target, String> {
    let Some(w) = words(family) else {
        return Err("BIcraft has no keyword table for this ODBC driver".into());
    };
    let what = w.what;
    if let Some((k, _)) = pairs
        .iter()
        .find(|(k, _)| CREDENTIALS.iter().any(|c| k.trim().eq_ignore_ascii_case(c)))
    {
        return Err(format!(
            "the ODBC connection string holds a credential (`{}`): BIcraft takes the user name and \
             password from the data source's credentials (source.credentials {{kind: {}}}), not \
             from the connection string",
            k.trim().to_ascii_lowercase(),
            kind_of(family)
        ));
    }
    for (k, _) in pairs {
        let k = k.trim().to_ascii_lowercase();
        if k != "driver" && !w.mapped.contains(&k.as_str()) && !w.ignored.contains(&k.as_str()) {
            return Err(format!(
                "the {what} ODBC keyword `{k}` is not supported by BIcraft"
            ));
        }
    }
    let base = |function: &'static str, server: String, database: Option<String>| Target {
        family,
        kind: kind_of(family),
        function,
        server,
        args: database.iter().map(|d| Param::Text(d.clone())).collect(),
        database,
        options: Vec::new(),
        takes_options: true,
        path: Vec::new(),
        listing: Listing::Flat,
        statement: Statement::Native,
    };
    match family {
        Family::SqlServer | Family::PostgreSql | Family::MySql => part_one(family, what, pairs, base),
        Family::MariaDb => {
            let server = required(pairs, &["server", "servername"], what)?;
            if server.contains(';') {
                // MariaDB.Contents reads `server;database`
                return Err("the MariaDB ODBC server must not hold a `;`".into());
            }
            for k in ["forcetls", "sslverify"] {
                if given(pairs, k).is_some_and(|v| v != "1") {
                    return Err(format!(
                        "{k}=0 is not supported by BIcraft: its MariaDB connector encrypts and checks \
                         the server's certificate as its own settings say (BICRAFT_MYSQL_ENCRYPT)"
                    ));
                }
            }
            let database = first_of(pairs, &["database", "db"])
                .filter(|d| !d.is_empty())
                .map(str::to_string);
            let mut t = base(
                "MariaDB.Contents",
                with_port(server, port(pairs, what)?),
                database,
            );
            t.takes_options = false;
            t.listing = Listing::Tree(if t.database.is_some() { &[] } else { &["Database"] });
            if t.database.is_none() {
                t.statement = no_database(what, "database");
            }
            Ok(t)
        }
        Family::Snowflake => {
            let server = required(pairs, &["server"], what)?;
            let warehouse = required(pairs, &["warehouse"], what)?;
            if port(pairs, what)?.is_some_and(|p| p != 443) {
                return Err("the Snowflake ODBC port must be 443 (HTTPS)".into());
            }
            if let Some(a) = given(pairs, "authenticator")
                && !a.eq_ignore_ascii_case("snowflake")
            {
                return Err(
                    "Snowflake's ODBC authenticator must be `snowflake`: BIcraft signs in to Snowflake \
                     with the token of its own credentials, not by a browser, key pair, OAuth or Okta"
                        .into(),
                );
            }
            let mut t = base("Snowflake.Databases", server.to_string(), None);
            t.args = vec![Param::Text(warehouse.to_string())];
            if let Some(r) = given(pairs, "role") {
                t.options.push(("Role", r.to_string()));
            }
            t.path = path(pairs, "database", "schema", what)?;
            t.database = given(pairs, "database").map(str::to_string);
            t.listing = below(t.path.len());
            if t.database.is_none() {
                t.statement = no_database(what, "database");
            }
            Ok(t)
        }
        Family::ClickHouse => {
            let host = required(pairs, &["host", "server"], what)?;
            let Some(port) = port(pairs, what)? else {
                return Err(
                    "the ClickHouse ODBC connection string names no port (port=…: 8443 for HTTPS)".into(),
                );
            };
            let database = given(pairs, "database").map(str::to_string);
            let mut t = base("ClickHouse.Database", host.to_string(), None);
            t.args = vec![
                Param::Number(port),
                database.clone().map_or(Param::Null, Param::Text),
            ];
            if given(pairs, "proto").is_some_and(|p| !p.eq_ignore_ascii_case("https")) {
                return Err(
                    "Proto must be https: BIcraft's ClickHouse connector encrypts as its own settings \
                     say (BICRAFT_CLICKHOUSE_ENCRYPT)"
                        .into(),
                );
            }
            match given(pairs, "sslmode").map(str::to_ascii_lowercase).as_deref() {
                None | Some("allow" | "prefer") => {}
                Some("require") => t.options.push(("SSLMode", "require".into())),
                Some(_) => {
                    return Err(
                        "SSLMode must be require, prefer or allow: BIcraft's ClickHouse connector \
                         encrypts as its own settings say (BICRAFT_CLICKHOUSE_ENCRYPT)"
                            .into(),
                    );
                }
            }
            if let Some(s) = given(pairs, "timeout") {
                t.options.push(("Timeout", s.to_string()));
            }
            t.path = database.iter().map(|d| (d.clone(), "Database")).collect();
            t.database = database;
            t.listing = Listing::Tree(if t.path.is_empty() { &["Database"] } else { &[] });
            t.statement = Statement::Refused(
                "BIcraft's ClickHouse connector runs no native SQL statement (nor Value.NativeQuery \
                 over ClickHouse.Database)"
                    .into(),
            );
            Ok(t)
        }
        Family::Spark | Family::Databricks => spark(family, pairs, base),
        Family::Impala | Family::Hive => hadoop(family, what, pairs, base),
        Family::Exasol | Family::Vertica | Family::SapHana => part_three(family, what, pairs, base),
        Family::Informix => {
            let host = required(pairs, &["host"], what)?;
            let Some(service) = first_of(pairs, &["service", "serv"]).filter(|s| !s.is_empty()) else {
                return Err(
                    "the Informix ODBC connection string names no service (service=…: the port of \
                     the server's DRDA listener)"
                        .into(),
                );
            };
            let port = match service.parse::<u16>() {
                Ok(p) if p > 0 => p,
                _ => {
                    return Err(
                        "the Informix ODBC service must be a port number (BIcraft resolves no \
                         service names)"
                            .into(),
                    );
                }
            };
            let database = required(pairs, &["database", "db"], what)?;
            let mut t = base(
                "Informix.Database",
                with_port(host, Some(port)),
                Some(database.to_string()),
            );
            t.statement = Statement::QueryOption;
            Ok(t)
        }
        Family::Db2 => {
            let host = required(pairs, &["hostname"], what)?;
            let database = required(pairs, &["database"], what)?;
            if given(pairs, "protocol").is_some_and(|p| {
                !["tcpip", "tcpip4", "tcpip6"]
                    .iter()
                    .any(|w| p.eq_ignore_ascii_case(w))
            }) {
                return Err("the Db2 ODBC protocol must be TCPIP, TCPIP4 or TCPIP6".into());
            }
            if given(pairs, "security").is_some_and(|s| !s.eq_ignore_ascii_case("ssl")) {
                return Err("the Db2 ODBC Security keyword must be SSL (BIcraft always encrypts)".into());
            }
            let mut t = base(
                "DB2.Database",
                with_port(host, port(pairs, what)?),
                Some(database.to_string()),
            );
            t.statement = Statement::QueryOption;
            Ok(t)
        }
    }
}

/// The SQL Server, PostgreSQL and MySQL drivers.
fn part_one(
    family: Family,
    what: &str,
    pairs: &[(String, String)],
    base: impl Fn(&'static str, String, Option<String>) -> Target,
) -> Result<Target, String> {
    let flag = |k: &str| get(pairs, k).map(str::to_ascii_lowercase);
    let database = given(pairs, "database").map(str::to_string);
    let server = match family {
        Family::SqlServer => first_of(pairs, &["server", "address", "addr"]),
        Family::PostgreSql => first_of(pairs, &["server", "servername"]),
        _ => get(pairs, "server"),
    }
    .unwrap_or_default();
    if server.is_empty() {
        return Err(format!(
            "the {what} ODBC connection string names no server (server=…)"
        ));
    }
    let server = if family == Family::SqlServer {
        // BIcraft always encrypts its SQL Server connections (TLS, the certificate checked)
        match flag("encrypt").as_deref() {
            None | Some("yes" | "no" | "true" | "false" | "mandatory" | "optional") => {}
            Some("strict") => {
                return Err("Encrypt=strict (TDS 8.0) is not supported by BIcraft".into());
            }
            Some(_) => return Err("Encrypt must be yes, no, mandatory or optional".into()),
        }
        if matches!(flag("trustservercertificate").as_deref(), Some(v) if v != "no" && v != "false") {
            return Err(
                "TrustServerCertificate=yes is not taken from the connection string: BIcraft \
                 checks the server's certificate unless BICRAFT_SQLSERVER_TRUST_SERVER_CERTIFICATE \
                 says otherwise (or BICRAFT_SQLSERVER_CA_FILE names its CA)"
                    .into(),
            );
        }
        if matches!(flag("trusted_connection").as_deref(), Some(v) if v != "no" && v != "false") {
            return Err(
                "Trusted_Connection=yes (Windows sign-in) is not supported by BIcraft: it signs in \
                 to SQL Server with a user name and password"
                    .into(),
            );
        }
        if let Some(a) = flag("authentication").filter(|a| a != "sqlpassword") {
            return Err(format!(
                "Authentication={a} is not supported by BIcraft (SqlPassword only)"
            ));
        }
        server.to_string()
    } else {
        let postgres = family == Family::PostgreSql;
        let modes: &[&str] = if postgres {
            &["prefer", "require", "verify-ca", "verify-full"]
        } else {
            &["preferred", "required", "verify_ca", "verify_identity"]
        };
        if let Some(m) = flag("sslmode").filter(|m| !modes.contains(&m.as_str())) {
            return Err(format!(
                "SSLMode={m} is not supported by BIcraft: its {what} connector encrypts as its \
                 own settings say ({}), not as the connection string asks",
                if postgres {
                    "BICRAFT_POSTGRESQL_ENCRYPT"
                } else {
                    "BICRAFT_MYSQL_ENCRYPT"
                }
            ));
        }
        with_port(server, port(pairs, what)?)
    };
    let function = match family {
        Family::SqlServer if database.is_none() => "Sql.Databases",
        Family::SqlServer => "Sql.Database",
        Family::PostgreSql => "PostgreSQL.Database",
        _ => "MySQL.Database",
    };
    if database.is_none() && family != Family::SqlServer {
        return Err(format!(
            "the {what} ODBC connection string names no database (database=…)"
        ));
    }
    let mut t = base(function, server, database);
    if t.database.is_none() {
        // Sql.Databases: the server's databases
        t.listing = Listing::Unlisted;
        t.statement = no_database(what, "database");
    }
    Ok(t)
}

/// The Spark driver (or Databricks'): a Databricks workspace's SQL warehouse or cluster over
/// HTTP when the host is a workspace's, else a Spark Thrift server.
fn spark(
    family: Family,
    pairs: &[(String, String)],
    base: impl Fn(&'static str, String, Option<String>) -> Target,
) -> Result<Target, String> {
    let named = if family == Family::Databricks {
        "Databricks"
    } else {
        "Spark"
    };
    let host = required(pairs, &["host"], named)?;
    let h = host.to_ascii_lowercase();
    let workspace = [
        ".databricks.com",
        ".azuredatabricks.net",
        ".databricks.azure.cn",
        ".databricks.azure.us",
    ]
    .iter()
    .any(|s| h.ends_with(s));
    let family = if family == Family::Databricks || workspace {
        Family::Databricks
    } else {
        Family::Spark
    };
    let what = if family == Family::Databricks {
        "Databricks"
    } else {
        "Spark"
    };
    if given(pairs, "ssl").is_some_and(|s| s != "1") {
        return Err(format!(
            "SSL=0 is not supported by BIcraft: its {what} connector always encrypts"
        ));
    }
    if given(pairs, "authmech").is_some_and(|a| a != "3") {
        return Err(format!(
            "the {what} ODBC AuthMech must be 3 (a user name and password, or a personal access \
             token): BIcraft signs in with its own credentials, not by Kerberos, OAuth or anonymously"
        ));
    }
    let transport = given(pairs, "thrifttransport");
    let port = port(pairs, what)?;
    let mut t = if family == Family::Databricks {
        if transport.is_some_and(|t| t != "2") {
            return Err("Databricks is reached over HTTP only (ThriftTransport=2)".into());
        }
        let http_path = required(pairs, &["httppath"], what)?;
        let server = with_port(host, port.filter(|&p| p != 443));
        let function = if h.ends_with(".azuredatabricks.net") {
            "Databricks.Catalogs"
        } else {
            "DatabricksMultiCloud.Catalogs"
        };
        let mut t = base(function, server, None);
        t.args = vec![Param::Text(http_path.to_string())];
        t.path = path(pairs, "catalog", "schema", what)?;
        t.database = given(pairs, "catalog").map(str::to_string);
        t.listing = below(t.path.len());
        if t.database.is_none() {
            t.statement = no_database(what, "catalog");
        }
        t
    } else {
        if transport.is_some_and(|t| t != "0" && t != "1") || given(pairs, "httppath").is_some() {
            return Err(
                "the Spark ODBC HTTP transport (ThriftTransport=2, HTTPPath) is run only for a \
                 Databricks workspace host"
                    .into(),
            );
        }
        if let Some(k) = ["catalog", "schema"]
            .into_iter()
            .find(|k| given(pairs, k).is_some())
        {
            return Err(format!(
                "the Spark ODBC keyword `{k}` sets the default database of unqualified names, \
                 which BIcraft's Spark connector does not take: qualify the tables \
                 (database.table) instead"
            ));
        }
        let mut t = base("ApacheSpark.Tables", with_port(host, port), None);
        // SparkProtocol.Standard
        t.args = vec![Param::Number(0)];
        t
    };
    t.family = family;
    t.kind = kind_of(family);
    Ok(t)
}

/// The Exasol, Vertica and SAP HANA drivers.
fn part_three(
    family: Family,
    what: &str,
    pairs: &[(String, String)],
    base: impl Fn(&'static str, String, Option<String>) -> Target,
) -> Result<Target, String> {
    // the keywords that set a session's default schema, which none of the three functions takes
    for k in ["exaschema", "currentschema"] {
        if given(pairs, k).is_some() {
            return Err(format!(
                "the {what} ODBC keyword `{k}` sets the default schema of unqualified names, which \
                 BIcraft's {what} connector does not take: qualify the tables (schema.table) instead"
            ));
        }
    }
    match family {
        Family::Exasol => {
            let server = required(pairs, &["exahost"], what)?;
            match given(pairs, "sslcertificate")
                .map(str::to_ascii_uppercase)
                .as_deref()
            {
                None | Some("SSL_VERIFY_SERVER") => {}
                Some("SSL_VERIFY_NONE") => {
                    return Err(
                        "SSLCertificate=SSL_VERIFY_NONE is not taken from the connection string: \
                         BIcraft checks Exasol's certificate unless \
                         BICRAFT_EXASOL_TRUST_SERVER_CERTIFICATE says otherwise (or a fingerprint \
                         in EXAHOST names it)"
                            .into(),
                    );
                }
                Some(_) => {
                    return Err(
                        "the Exasol ODBC SSLCertificate must be SSL_VERIFY_SERVER: BIcraft reads a \
                         certificate file from BICRAFT_EXASOL_CA_FILE, not from the connection string"
                            .into(),
                    );
                }
            }
            // TLS is the driver's default and the only connection Exasol 8.19 accepts
            let mut t = base("Exasol.Database", server.to_string(), None);
            t.args = vec![Param::Text("Yes".into())];
            t.takes_options = false;
            t.listing = Listing::Tree(&["Schema"]);
            Ok(t)
        }
        Family::Vertica => {
            let server = required(pairs, &["servername", "server", "host"], what)?;
            let database = required(pairs, &["database"], what)?;
            if let Some(m) = given(pairs, "sslmode").map(str::to_ascii_lowercase)
                && !["require", "prefer", "verify-ca", "verify-full"].contains(&m.as_str())
            {
                return Err(format!(
                    "SSLMode={m} is not supported by BIcraft: its Vertica connector encrypts as its \
                     own settings say (BICRAFT_POSTGRESQL_ENCRYPT), not as the connection string asks"
                ));
            }
            let mut t = base(
                "Vertica.Database",
                with_port(server, port(pairs, what)?),
                Some(database.to_string()),
            );
            t.listing = Listing::Tree(&["Schema"]);
            t.statement = Statement::Refused(
                "Microsoft Learn documents no native query for Vertica.Database, and BIcraft's \
                 Vertica connector runs none"
                    .into(),
            );
            Ok(t)
        }
        _ => {
            let server = required(pairs, &["servernode"], what)?;
            if server.contains(',') {
                return Err(
                    "the SAP HANA ODBC serverNode names several hosts: BIcraft connects to the one \
                     host:port named"
                        .into(),
                );
            }
            if given(pairs, "databasename").is_some() {
                return Err(
                    "the SAP HANA ODBC keyword `databasename` (a tenant reached through the system \
                     database) is not supported by BIcraft: name the tenant's own SQL port in \
                     serverNode instead"
                        .into(),
                );
            }
            let off = |k: &str| {
                given(pairs, k).is_some_and(|v| {
                    ["0", "false", "no", "off"]
                        .iter()
                        .any(|w| v.eq_ignore_ascii_case(w))
                })
            };
            if off("encrypt") {
                return Err(
                    "encrypt=false is not supported by BIcraft: its SAP HANA connector encrypts as \
                     its own settings say (BICRAFT_SAPHANA_ENCRYPT)"
                        .into(),
                );
            }
            if off("sslvalidatecertificate") {
                return Err(
                    "sslValidateCertificate=false is not taken from the connection string: BIcraft \
                     checks SAP HANA's certificate unless BICRAFT_SAPHANA_TRUST_SERVER_CERTIFICATE \
                     says otherwise"
                        .into(),
                );
            }
            let mut t = base("SapHana.Database", server.to_string(), None);
            t.statement = Statement::QueryOption;
            Ok(t)
        }
    }
}

/// The Impala and Hive drivers (Cloudera's and Simba's): `Impala.Database(host:port)`, whose
/// root lists the databases, or `ApacheHiveLLAP.Database(server, schema, transport)`, whose
/// session opens in the database `Schema` names (`default`, the driver's default, otherwise).
fn hadoop(
    family: Family,
    what: &str,
    pairs: &[(String, String)],
    base: impl Fn(&'static str, String, Option<String>) -> Target,
) -> Result<Target, String> {
    let impala = family == Family::Impala;
    let host = if impala {
        required(pairs, &["host", "server"], what)?
    } else {
        required(pairs, &["host"], what)?
    };
    if given(pairs, "ssl").is_some_and(|s| s != "1") {
        return Err(format!(
            "SSL=0 is not supported by BIcraft: its {what} connector encrypts as its own settings \
             say (BICRAFT_{}_ENCRYPT)",
            if impala { "IMPALA" } else { "HIVELLAP" }
        ));
    }
    // 0 no authentication (Impala's anonymous access), 3 a user name and password: BIcraft's
    // credentials decide which; Kerberos, a SASL user name alone, JWT, OAuth, SAML are not made
    let mech = given(pairs, "authmech").map(str::to_ascii_lowercase);
    let mech_ok = match mech.as_deref() {
        None => true,
        Some("3" | "user name and password") => true,
        Some("0" | "no authentication") => impala,
        Some(_) => false,
    };
    if !mech_ok {
        return Err(format!(
            "the {what} ODBC AuthMech must be {}: BIcraft signs in with its own credentials, not \
             by Kerberos, a user name alone, a token or SAML",
            if impala {
                "0 (no authentication) or 3 (a user name and password)"
            } else {
                "3 (a user name and password)"
            }
        ));
    }
    let port = port(pairs, what)?;
    if impala {
        let transport = given(pairs, "transportmode").map(str::to_ascii_lowercase);
        if transport.is_some_and(|t| !["0", "1", "binary", "sasl"].contains(&t.as_str()))
            || given(pairs, "httppath").is_some()
        {
            return Err(
                "the Impala ODBC HTTP transport (TransportMode=2, HTTPPath) is not run: \
                 Impala.Database connects over TCP"
                    .into(),
            );
        }
        if given(pairs, "schema").is_some() {
            return Err(
                "the Impala ODBC keyword `schema` sets the default database of unqualified names, \
                 which Impala.Database does not take: qualify the tables (database.table) instead"
                    .into(),
            );
        }
        let mut t = base("Impala.Database", with_port(host, port), None);
        t.listing = Listing::Tree(&["Schema"]);
        return Ok(t);
    }
    if given(pairs, "hiveservertype").is_some_and(|v| v != "2") {
        return Err("the Hive ODBC HiveServerType must be 2 (HiveServer2)".into());
    }
    // the driver's default port, whatever the transport
    let port = port.unwrap_or(10000);
    let (server, transport) = match given(pairs, "thrifttransport") {
        None | Some("1") => {
            if given(pairs, "httppath").is_some() {
                return Err("the Hive ODBC keyword `httppath` needs ThriftTransport=2 (HTTP)".into());
            }
            (with_port(host, Some(port)), 1)
        }
        Some("2") => {
            let path = required(pairs, &["httppath"], what)?;
            let slash = if path.starts_with('/') { "" } else { "/" };
            (format!("{}{slash}{path}", with_port(host, Some(port))), 2)
        }
        Some(_) => {
            return Err(
                "the Hive ODBC ThriftTransport must be 1 (SASL) or 2 (HTTP): BIcraft signs in to \
                 HiveServer2 over SASL or HTTP, not over the binary transport without SASL"
                    .into(),
            );
        }
    };
    let database = given(pairs, "schema").unwrap_or("default").to_string();
    let mut t = base("ApacheHiveLLAP.Database", server, Some(database));
    t.args.push(Param::Number(transport));
    t.listing = Listing::Tree(&[]);
    Ok(t)
}

/// The navigation steps a database (or catalog) keyword and a schema keyword name.
fn path(
    pairs: &[(String, String)],
    database: &str,
    schema: &str,
    what: &str,
) -> Result<Vec<(String, &'static str)>, String> {
    match (given(pairs, database), given(pairs, schema)) {
        (None, None) => Ok(Vec::new()),
        (None, Some(_)) => Err(format!(
            "the {what} ODBC keyword `{schema}` needs `{database}` too"
        )),
        (Some(d), s) => Ok(std::iter::once((d.to_string(), "Database"))
            .chain(s.map(|s| (s.to_string(), "Schema")))
            .collect()),
    }
}

/// The listing of a database (or catalog) → schema → table tree, `depth` levels down from its
/// root.
fn below(depth: usize) -> Listing {
    Listing::Tree(match depth {
        0 => &["Database", "Schema"],
        1 => &["Schema"],
        _ => &[],
    })
}

/// `Odbc.Query` refused for want of a database to run the statement in.
fn no_database(what: &str, keyword: &str) -> Statement {
    Statement::Refused(format!(
        "the {what} ODBC connection string names no {keyword} ({keyword}=…) to run the statement in"
    ))
}

fn kind_of(family: Family) -> &'static str {
    match family {
        Family::SqlServer => "sqlserver",
        Family::PostgreSql => "postgresql",
        Family::MySql => "mysql",
        Family::MariaDb => "mariadb",
        Family::Snowflake => "snowflake",
        Family::ClickHouse => "clickhouse",
        Family::Databricks => "databricks",
        Family::Spark => "spark",
        Family::Db2 => "db2",
        Family::Impala => "impala",
        Family::Hive => "hivellap",
        Family::Informix => "informix",
        Family::Exasol => "exasol",
        Family::Vertica => "vertica",
        Family::SapHana => "saphana",
    }
}

/// The connector call of an ODBC connection string, when its driver is one BIcraft stands in
/// for and BIcraft runs it (`source.settings` lists it as that connector's source).
pub fn target_of(connection: &str) -> Option<Target> {
    match reach(&parse(connection).ok()?) {
        Ok(Reach::Mapped(t)) => Some(t),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Vec<(String, String)> {
        parse(s).unwrap()
    }

    #[test]
    fn attributes_follow_the_odbc_grammar() {
        let a = p(" Driver = {ODBC Driver 18 for SQL Server} ; Server=db,1433;;Database={a;b=c}}d};");
        assert_eq!(get(&a, "DRIVER"), Some("ODBC Driver 18 for SQL Server"));
        assert_eq!(get(&a, "server"), Some("db,1433"));
        assert_eq!(get(&a, "database"), Some("a;b=c}d"));
        // a repeated keyword: the first occurrence wins
        let a = p("database=first;DATABASE=second");
        assert_eq!(get(&a, "Database"), Some("first"));
        assert_eq!(a.len(), 2);
        // malformed strings are refused without repeating their text
        for bad in ["driver=x;secretfragment", "=x", "pwd={open", "pwd={x}tail"] {
            let e = parse(bad).unwrap_err();
            assert!(
                !e.contains("secret") && !e.contains("open") && !e.contains("tail"),
                "{e}"
            );
        }
        assert!(parse(&"a=b;".repeat(MAX_ATTRIBUTES + 1)).is_err());
        assert!(parse(&"x".repeat(MAX_LEN + 1)).is_err());
        assert_eq!(parse(" ; ").unwrap(), Vec::new());
    }

    #[test]
    fn drivers_map_to_their_connectors() {
        let t = |s: &str| match reach(&p(s)) {
            Ok(Reach::Mapped(t)) => (t.function, t.server, t.database),
            other => panic!("{s}: {other:?}"),
        };
        assert_eq!(
            t("driver={ODBC Driver 18 for SQL Server};server=tcp:db,1433;database=shop;encrypt=yes"),
            ("Sql.Database", "tcp:db,1433".into(), Some("shop".into()))
        );
        assert_eq!(t("Driver={SQL Server};Server=db").0, "Sql.Databases");
        assert_eq!(
            t("driver={PostgreSQL Unicode(x64)};servername=pg;port=5433;database=shop;sslmode=require"),
            ("PostgreSQL.Database", "pg:5433".into(), Some("shop".into()))
        );
        assert_eq!(
            t("DRIVER={MySQL ODBC 8.0 Unicode Driver};SERVER=my;DATABASE=shop"),
            ("MySQL.Database", "my".into(), Some("shop".into()))
        );
        assert_eq!(family("{MySQL ODBC 9.1 ANSI Driver}"), Some(Family::MySql));
        assert_eq!(family("MySQL ODBC 26.10 Driver"), Some(Family::MySql));
        assert_eq!(family("MySQL ODBC x Unicode Driver"), None);
        // a DSN, a DSN before the driver, another driver: not made, the name said
        for (s, named) in [
            ("dsn=Shop", "Shop"),
            ("DSN=Shop;driver={SQL Server};server=x", "Shop"),
            (
                "driver={Oracle in OraClient19Home1};dbq=x",
                "Oracle in OraClient19Home1",
            ),
        ] {
            match reach(&p(s)) {
                Ok(Reach::External(why)) => assert!(why.contains(named), "{why}"),
                other => panic!("{s}: {other:?}"),
            }
        }
    }

    /// The drivers of part 2 (MariaDB, Snowflake, ClickHouse, Spark and Databricks, Db2): their
    /// names, and each keyword onto the argument, option or navigation step it sets.
    #[test]
    fn more_drivers_map_their_keywords() {
        let t = |s: &str| match reach(&p(s)) {
            Ok(Reach::Mapped(t)) => t,
            other => panic!("{s}: {other:?}"),
        };
        let m = t("Driver={MariaDB ODBC 3.1 Driver};Server=maria;Port=3307;DB=shop;ForceTls=1");
        assert_eq!(
            (
                m.function,
                m.kind,
                m.server.as_str(),
                m.args.clone(),
                m.takes_options
            ),
            (
                "MariaDB.Contents",
                "mariadb",
                "maria:3307",
                vec![Param::Text("shop".into())],
                false
            )
        );
        assert_eq!(m.statement, Statement::Native);
        assert!(matches!(
            t("driver={MariaDB ODBC 3.2 Driver};server=maria").statement,
            Statement::Refused(_)
        ));
        let sf = t(
            "Driver=SnowflakeDSIIDriver;Server=acct.snowflakecomputing.com;Warehouse=WH;\
             Database=SALES;Schema=PUBLIC;Role=ANALYST;Authenticator=snowflake;tracing=0",
        );
        assert_eq!(
            (sf.function, sf.server.as_str(), sf.args.clone()),
            (
                "Snowflake.Databases",
                "acct.snowflakecomputing.com",
                vec![Param::Text("WH".into())]
            )
        );
        assert_eq!(sf.options, [("Role", "ANALYST".to_string())]);
        assert_eq!(
            sf.path,
            [
                ("SALES".to_string(), "Database"),
                ("PUBLIC".to_string(), "Schema")
            ]
        );
        let ch =
            t("Driver={ClickHouse ODBC Driver (Unicode)};Host=ch;Port=8443;Database=shop;SSLMode=require");
        assert_eq!(
            (ch.function, ch.server.as_str(), ch.args.clone()),
            (
                "ClickHouse.Database",
                "ch",
                vec![Param::Number(8443), Param::Text("shop".into())]
            )
        );
        assert_eq!(ch.options, [("SSLMode", "require".to_string())]);
        assert_eq!(ch.path, [("shop".to_string(), "Database")]);
        assert!(matches!(ch.statement, Statement::Refused(_)));
        // the Spark driver: Databricks for a workspace host, a Spark server otherwise
        let dbx = t(
            "Driver=Simba Spark ODBC Driver;Host=dbc-1.cloud.databricks.com;Port=443;\
             HTTPPath=/sql/1.0/warehouses/abc;SSL=1;ThriftTransport=2;AuthMech=3;Catalog=main;Schema=sales",
        );
        assert_eq!(
            (dbx.function, dbx.kind, dbx.server.as_str(), dbx.args.clone()),
            (
                "DatabricksMultiCloud.Catalogs",
                "databricks",
                "dbc-1.cloud.databricks.com",
                vec![Param::Text("/sql/1.0/warehouses/abc".into())]
            )
        );
        assert_eq!(dbx.path.len(), 2);
        assert_eq!(
            t("Driver={Databricks ODBC Driver};Host=adb-1.2.azuredatabricks.net;HTTPPath=/p").function,
            "Databricks.Catalogs"
        );
        let spark = t("Driver={Simba Spark ODBC Driver};Host=spark;Port=10001;ThriftTransport=1;SSL=1");
        assert_eq!(
            (
                spark.function,
                spark.kind,
                spark.server.as_str(),
                spark.args.clone()
            ),
            (
                "ApacheSpark.Tables",
                "spark",
                "spark:10001",
                vec![Param::Number(0)]
            )
        );
        let db2 = t(
            "DRIVER={IBM DB2 ODBC DRIVER};Hostname=db2;Port=50001;Database=SAMPLE;\
             Protocol=TCPIP;Security=SSL",
        );
        assert_eq!(
            (
                db2.function,
                db2.server.as_str(),
                db2.args.clone(),
                db2.statement.clone()
            ),
            (
                "DB2.Database",
                "db2:50001",
                vec![Param::Text("SAMPLE".into())],
                Statement::QueryOption
            )
        );
        for (name, f) in [
            ("{MariaDB ODBC 3.0 Driver}", Some(Family::MariaDb)),
            ("MariaDB ODBC x Driver", None),
            ("ibm db2 odbc driver", Some(Family::Db2)),
            ("{Snowflake ODBC}", Some(Family::Snowflake)),
            ("snowflakedsiidriver", Some(Family::Snowflake)),
        ] {
            assert_eq!(family(name), f, "{name}");
        }
    }

    /// A required keyword missing is named; the part-2 credentials (tokens, key files) are
    /// refused like passwords, never with their value.
    #[test]
    fn more_drivers_refuse_by_keyword() {
        for s in [
            "Driver=SnowflakeDSIIDriver;Server=a.snowflakecomputing.com;Warehouse=W;priv_key_file_pwd=Hunter2",
            "Driver=SnowflakeDSIIDriver;Server=a.snowflakecomputing.com;Warehouse=W;Token=Hunter2",
            "Driver=Simba Spark ODBC Driver;Host=dbc-1.cloud.databricks.com;HTTPPath=/p;AuthMech=3;UID=token;PWD=Hunter2",
            "Driver=Databricks ODBC Driver;Host=h.databricks.com;HTTPPath=/p;Auth_Client_Secret={Hunter2}",
            "Driver={ClickHouse ODBC Driver (Unicode)};Host=ch;Port=8443;Password=Hunter2",
            "Driver={IBM DB2 ODBC DRIVER};Hostname=h;Database=D;PWD=Hunter2",
            "Driver={MariaDB ODBC 3.1 Driver};Server=m;Database=d;PASSWORD=Hunter2",
        ] {
            let e = reach(&p(s)).unwrap_err();
            assert!(e.contains("credential") && !e.contains("Hunter2"), "{s}: {e}");
        }
        for (s, says) in [
            (
                "Driver=SnowflakeDSIIDriver;Server=a.snowflakecomputing.com",
                "warehouse=…",
            ),
            ("Driver=SnowflakeDSIIDriver;Warehouse=W", "server=…"),
            (
                "Driver=SnowflakeDSIIDriver;Server=a.snowflakecomputing.com;Warehouse=W;Schema=S",
                "needs `database`",
            ),
            (
                "Driver=SnowflakeDSIIDriver;Server=a.snowflakecomputing.com;Warehouse=W;Authenticator=externalbrowser",
                "authenticator",
            ),
            ("Driver={ClickHouse ODBC Driver (Unicode)};Host=ch", "port=…"),
            (
                "Driver={ClickHouse ODBC Driver (Unicode)};Host=ch;Port=8443;SSLMode=disable",
                "SSLMode",
            ),
            (
                "Driver={ClickHouse ODBC Driver (Unicode)};Url=http://ch:8123",
                "`url`",
            ),
            (
                "Driver={ClickHouse ODBC Driver (Unicode)};Host=ch;Port=8123;Proto=http",
                "Proto",
            ),
            (
                "Driver=Simba Spark ODBC Driver;Host=dbc-1.cloud.databricks.com",
                "httppath=…",
            ),
            (
                "Driver=Simba Spark ODBC Driver;Host=spark;Schema=sales",
                "`schema`",
            ),
            (
                "Driver=Simba Spark ODBC Driver;Host=spark;ThriftTransport=2;HTTPPath=/x",
                "Databricks",
            ),
            ("Driver=Simba Spark ODBC Driver;Host=spark;SSL=0", "SSL=0"),
            ("Driver=Simba Spark ODBC Driver;Host=spark;AuthMech=1", "AuthMech"),
            ("Driver={IBM DB2 ODBC DRIVER};Database=D", "server (hostname=…)"),
            ("Driver={IBM DB2 ODBC DRIVER};Hostname=h", "database=…"),
            (
                "Driver={IBM DB2 ODBC DRIVER};Hostname=h;Database=D;CurrentSchema=S",
                "`currentschema`",
            ),
            ("Driver={MariaDB ODBC 3.1 Driver};Server={m;x}", "`;`"),
            ("Driver={MariaDB ODBC 3.1 Driver};Server=m;ForceTls=0", "forcetls"),
        ] {
            let e = reach(&p(s)).unwrap_err();
            assert!(e.contains(says), "{s}: {e}");
        }
    }

    /// The drivers of part 3 (Impala, Hive, Informix, Exasol, Vertica, SAP HANA): their names,
    /// each keyword onto the argument it sets, the statement and the Get data listing.
    #[test]
    fn part_three_drivers_map_their_keywords() {
        let t = |s: &str| match reach(&p(s)) {
            Ok(Reach::Mapped(t)) => (t.function, t.kind, t.server, t.args, t.statement, t.listing),
            other => panic!("{s}: {other:?}"),
        };
        let (f, kind, server, args, statement, listing) =
            t("Driver={Simba Impala ODBC Driver};Host=imp;Port=21051;AuthMech=3;SSL=1;TransportMode=sasl");
        assert_eq!(
            (f, kind, server.as_str(), args, statement, listing),
            (
                "Impala.Database",
                "impala",
                "imp:21051",
                vec![],
                Statement::Native,
                Listing::Tree(&["Schema"])
            )
        );
        // Hive: the driver's port 10000 written out, the database `Schema` names (else
        // `default`), HiveProtocol.Standard or .HTTP with the path
        let (f, kind, server, args, _, listing) =
            t("Driver={Cloudera ODBC Driver for Apache Hive 64-bit};Host=hs2");
        assert_eq!(
            (f, kind, server.as_str(), args, listing),
            (
                "ApacheHiveLLAP.Database",
                "hivellap",
                "hs2:10000",
                vec![Param::Text("default".into()), Param::Number(1)],
                Listing::Tree(&[])
            )
        );
        let (_, _, server, args, ..) = t(
            "Driver={Simba Apache Hive ODBC Connector};Host=hs2;Port=10001;Schema=shop;ThriftTransport=2;HTTPPath=cliservice",
        );
        assert_eq!(
            (server.as_str(), args),
            (
                "hs2:10001/cliservice",
                vec![Param::Text("shop".into()), Param::Number(2)]
            )
        );
        let (f, kind, server, args, statement, listing) =
            t("DRIVER={IBM INFORMIX ODBC DRIVER};HOST=ifx;SERV=9089;SRVR=ol_ifx;DB=stores");
        assert_eq!(
            (f, kind, server.as_str(), args, statement, listing),
            (
                "Informix.Database",
                "informix",
                "ifx:9089",
                vec![Param::Text("stores".into())],
                Statement::QueryOption,
                Listing::Flat
            )
        );
        let (f, kind, server, args, statement, listing) =
            t("DRIVER={Exasol Driver};EXAHOST=exa1..3/0a1b:8563;SSLCertificate=SSL_VERIFY_SERVER");
        assert_eq!(
            (f, kind, server.as_str(), args, statement, listing),
            (
                "Exasol.Database",
                "exasol",
                "exa1..3/0a1b:8563",
                vec![Param::Text("Yes".into())],
                Statement::Native,
                Listing::Tree(&["Schema"])
            )
        );
        let (f, kind, server, args, statement, listing) =
            t("Driver=Vertica;Servername=vt;Port=5434;Database=shop;SSLMode=require;Label=x");
        assert_eq!(
            (f, kind, server.as_str(), args, listing),
            (
                "Vertica.Database",
                "vertica",
                "vt:5434",
                vec![Param::Text("shop".into())],
                Listing::Tree(&["Schema"])
            )
        );
        assert!(matches!(statement, Statement::Refused(_)));
        let (f, kind, server, args, statement, listing) =
            t("driver={HDBODBC};serverNode=hana:30015;encrypt=TRUE;sslValidateCertificate=1");
        assert_eq!(
            (f, kind, server.as_str(), args, statement, listing),
            (
                "SapHana.Database",
                "saphana",
                "hana:30015",
                vec![],
                Statement::QueryOption,
                Listing::Flat
            )
        );
        for (name, f) in [
            ("{Cloudera ODBC Driver for Impala 32-bit}", Some(Family::Impala)),
            ("Exasol", Some(Family::Exasol)),
            ("hdbodbc32", Some(Family::SapHana)),
            ("Simba Hive ODBC Driver", None),
            ("Vertica ODBC", None),
        ] {
            assert_eq!(family(name), f, "{name}");
        }
    }

    /// Part 3's credentials are refused without their value; a required keyword missing, a
    /// session default schema and an encryption or sign-in BIcraft does not make are named.
    #[test]
    fn part_three_drivers_refuse_by_keyword() {
        for s in [
            "Driver={Exasol Driver};EXAHOST=e:8563;EXAPWD=Hunter2",
            "Driver={Exasol Driver};EXAHOST=e:8563;EXAUID=Hunter2",
            "Driver=Vertica;Servername=v;Database=d;OAuthAccessToken=Hunter2",
            "driver={HDBODBC};serverNode=h:30015;sslKeyStorePassword=Hunter2",
            "driver={HDBODBC};serverNode=h:30015;UserID=u;PWD=Hunter2",
            "Driver={Cloudera ODBC Driver for Impala};Host=i;JWTString=Hunter2",
            "Driver={Cloudera ODBC Driver for Apache Hive};Host=h;ClientPrivateKeyPassword=Hunter2",
            "DRIVER={IBM INFORMIX ODBC DRIVER};HOST=i;SERVICE=1;DATABASE=d;UID=u;PWD=Hunter2",
        ] {
            let e = reach(&p(s)).unwrap_err();
            assert!(e.contains("credential") && !e.contains("Hunter2"), "{s}: {e}");
        }
        for (s, says) in [
            ("Driver={Exasol Driver};Description=x", "server (exahost=…)"),
            ("Driver={Exasol Driver};EXAHOST=e;EXASCHEMA=SHOP", "`exaschema`"),
            (
                "Driver={Exasol Driver};EXAHOST=e;SSLCertificate=SSL_VERIFY_NONE",
                "BICRAFT_EXASOL_TRUST_SERVER_CERTIFICATE",
            ),
            (
                "Driver={Exasol Driver};EXAHOST=e;AUTHMETHOD=accesstoken",
                "`authmethod`",
            ),
            ("Driver=Vertica;Servername=v", "database=…"),
            ("Driver=Vertica;Database=d", "server (servername=…)"),
            (
                "Driver=Vertica;Servername=v;Database=d;SSLMode=disable",
                "SSLMode=disable",
            ),
            ("driver={HDBODBC};databaseName=T1", "server (servernode=…)"),
            (
                "driver={HDBODBC};serverNode=h:30013;databaseName=T1",
                "`databasename`",
            ),
            ("driver={HDBODBC};serverNode={h1:30015,h2:30015}", "several hosts"),
            (
                "driver={HDBODBC};serverNode=h:30015;currentSchema=S",
                "`currentschema`",
            ),
            (
                "driver={HDBODBC};serverNode=h:30015;encrypt=FALSE",
                "BICRAFT_SAPHANA_ENCRYPT",
            ),
            (
                "driver={HDBODBC};serverNode=h:30015;sslValidateCertificate=off",
                "BICRAFT_SAPHANA_TRUST_SERVER_CERTIFICATE",
            ),
            (
                "Driver={Cloudera ODBC Driver for Impala};Host=i;SSL=0",
                "BICRAFT_IMPALA_ENCRYPT",
            ),
            (
                "Driver={Cloudera ODBC Driver for Impala};Host=i;TransportMode=http",
                "HTTP",
            ),
            (
                "Driver={Cloudera ODBC Driver for Impala};Host=i;AuthMech=Kerberos",
                "AuthMech",
            ),
            (
                "Driver={Cloudera ODBC Driver for Apache Hive};Host=h;AuthMech=0",
                "AuthMech",
            ),
            (
                "Driver={Cloudera ODBC Driver for Apache Hive};Host=h;ThriftTransport=0",
                "SASL",
            ),
            (
                "Driver={Cloudera ODBC Driver for Apache Hive};Host=h;HiveServerType=1",
                "HiveServer2",
            ),
            (
                "Driver={Cloudera ODBC Driver for Apache Hive};Host=h;HTTPPath=/x",
                "ThriftTransport=2",
            ),
            (
                "Driver={Cloudera ODBC Driver for Apache Hive};Host=h;SSL=0",
                "BICRAFT_HIVELLAP_ENCRYPT",
            ),
            (
                "DRIVER={IBM INFORMIX ODBC DRIVER};SERVICE=1;DATABASE=d",
                "server (host=…)",
            ),
            (
                "DRIVER={IBM INFORMIX ODBC DRIVER};HOST=i;SERVICE=1;DATABASE=d;CLIENT_LOCALE=x",
                "`client_locale`",
            ),
        ] {
            let e = reach(&p(s)).unwrap_err();
            assert!(e.contains(says), "{s}: {e}");
        }
    }

    #[test]
    fn credentials_and_unsupported_keywords_are_refused_without_their_values() {
        for s in [
            "driver={ODBC Driver 17 for SQL Server};server=x;database=y;UID=sa;PWD={Hunter2;x}",
            "driver={PostgreSQL ANSI};server=x;database=y;Password=Hunter2",
            "driver={MySQL ODBC 8.0 ANSI Driver};server=x;database=y;user=u;pwd=Hunter2",
        ] {
            let e = reach(&p(s)).unwrap_err();
            assert!(e.contains("credential") && !e.contains("Hunter2"), "{e}");
        }
        for (s, says) in [
            ("driver={SQL Server};server=x;Trusted_Connection=yes", "Windows"),
            (
                "driver={SQL Server};server=x;TrustServerCertificate=yes",
                "BICRAFT_SQLSERVER",
            ),
            ("driver={SQL Server};server=x;Encrypt=strict", "strict"),
            ("driver={SQL Server};server=x;Packet Size=4096", "packet size"),
            (
                "driver={PostgreSQL Unicode};server=x;database=y;sslmode=disable",
                "disable",
            ),
            ("driver={PostgreSQL Unicode};server=x", "no database"),
            (
                "driver={PostgreSQL Unicode};server=x;database=y;port=99999",
                "port",
            ),
            ("driver={MySQL ODBC 8.0 ANSI Driver};database=y", "no server"),
        ] {
            let e = reach(&p(s)).unwrap_err();
            assert!(e.contains(says), "{s}: {e}");
        }
    }
}
