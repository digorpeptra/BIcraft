//! OLE DB connection strings (`OleDb.DataSource`, `OleDb.Query`): their `keyword=value`
//! properties, and the providers whose databases BIcraft reaches through one of its own
//! connectors instead of the provider (docs/formats/oledb.md).
//!
//! Role: map connector
//!
//! The properties follow OLE DB's connection-string syntax (Microsoft Learn, *Connection String
//! Syntax* and `OleDbConnection.ConnectionString`): `keyword=value` pairs split at `;`, a value
//! in double or single quotes keeping its `;` and quotes (the enclosing quote doubled inside), a
//! `==` in a keyword a literal `=`, keywords compared without regard to case, spaces around
//! keywords and unquoted values ignored, and the **last** occurrence of a repeated keyword used.
//! The `Provider` picks BIcraft's connector: the SQL Server providers (`MSOLEDBSQL`,
//! `MSOLEDBSQL19`, `SQLOLEDB`, `SQLNCLI*`) run as `Sql.Database`, the Access providers (ACE, Jet)
//! as `Access.Database(File.Contents(path))`, `MSOLAP` over HTTP(S) as
//! `AnalysisServices.Database`, and `MSDASQL` (the default when no provider is named) hands the
//! other keywords to the ODBC mapping ([`super::odbc_drivers`]). A user name, password or token
//! in the string is refused, and no error repeats a property's value.

use super::odbc_drivers::{Family, Listing, Statement, Target};

/// The longest connection string read, in bytes.
pub const MAX_LEN: usize = 8192;
/// The most properties one connection string may hold.
pub const MAX_PROPERTIES: usize = 128;

/// The properties of an OLE DB connection string, in order (repeated keywords kept: [`get`]
/// reads the last), or why it is malformed. The message names properties by position only,
/// never by their text, which may hold a secret.
pub fn parse(text: &str) -> Result<Vec<(String, String)>, String> {
    if text.len() > MAX_LEN {
        return Err(format!(
            "the OLE DB connection string is longer than {MAX_LEN} bytes"
        ));
    }
    let c: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    let mut out: Vec<(String, String)> = Vec::new();
    loop {
        while c.get(i).is_some_and(|ch| *ch == ';' || ch.is_whitespace()) {
            i += 1;
        }
        if i >= c.len() {
            return Ok(out);
        }
        let n = out.len().saturating_add(1);
        if n > MAX_PROPERTIES {
            return Err(format!(
                "the OLE DB connection string has more than {MAX_PROPERTIES} properties"
            ));
        }
        // the keyword ends at the first single `=`; `==` is an `=` of the keyword
        let mut key = String::new();
        loop {
            match c.get(i) {
                None | Some(';') => {
                    return Err(format!("property {n} of the OLE DB connection string has no `=`"));
                }
                Some('=') if c.get(i + 1) == Some(&'=') => {
                    key.push('=');
                    i += 2;
                }
                Some('=') => {
                    i += 1;
                    break;
                }
                Some(ch) => {
                    key.push(*ch);
                    i += 1;
                }
            }
        }
        let key = key.trim();
        if key.is_empty() {
            return Err(format!(
                "property {n} of the OLE DB connection string has no keyword"
            ));
        }
        while c.get(i).is_some_and(|ch| *ch != ';' && ch.is_whitespace()) {
            i += 1;
        }
        let value = match c.get(i).copied() {
            Some(q @ ('"' | '\'')) => {
                i += 1;
                let mut value = String::new();
                loop {
                    match c.get(i) {
                        None => {
                            return Err(format!(
                                "the quoted value of property {n} of the OLE DB connection string is not closed"
                            ));
                        }
                        Some(ch) if *ch == q => {
                            if c.get(i + 1) == Some(&q) {
                                value.push(q);
                                i += 2;
                            } else {
                                i += 1;
                                break;
                            }
                        }
                        Some(ch) => {
                            value.push(*ch);
                            i += 1;
                        }
                    }
                }
                while c.get(i).is_some_and(|ch| *ch != ';' && ch.is_whitespace()) {
                    i += 1;
                }
                if !matches!(c.get(i), None | Some(';')) {
                    return Err(format!(
                        "property {n} of the OLE DB connection string has text after its quoted value"
                    ));
                }
                value
            }
            _ => {
                let mut value = String::new();
                while let Some(ch) = c.get(i).filter(|ch| **ch != ';') {
                    value.push(*ch);
                    i += 1;
                }
                value.trim_end().to_string()
            }
        };
        out.push((key.to_string(), value));
    }
}

/// The value of the last property named `key` (case ignored).
pub fn get<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    last_of(pairs, &[key])
}

/// The value of the last property named one of `keys` (synonyms, such as `Data Source` and
/// `Server`).
fn last_of<'a>(pairs: &'a [(String, String)], keys: &[&str]) -> Option<&'a str> {
    pairs
        .iter()
        .rev()
        .find(|(k, _)| keys.iter().any(|w| k.trim().eq_ignore_ascii_case(w)))
        .map(|(_, v)| v.as_str())
}

/// The providers BIcraft stands in for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    /// Microsoft's OLE DB Driver for SQL Server, the older SQL Server providers.
    SqlServer,
    /// The Access Database Engine (ACE) and Jet providers.
    Access,
    /// The Analysis Services provider.
    AnalysisServices,
    /// The OLE DB provider for ODBC.
    Odbc,
}

/// `name`, or `name.<version>`: a COM version-dependent ProgID (`SQLOLEDB.1`, `MSOLAP.8`).
fn versioned(provider: &str, name: &str) -> bool {
    match provider.get(..name.len()) {
        Some(head) if head.eq_ignore_ascii_case(name) => match provider.get(name.len()..) {
            Some("") => true,
            Some(rest) => rest
                .strip_prefix('.')
                .is_some_and(|v| !v.is_empty() && v.len() <= 4 && v.bytes().all(|b| b.is_ascii_digit())),
            None => false,
        },
        _ => false,
    }
}

/// The provider a `Provider` value names, when BIcraft stands in for it: `MSOLEDBSQL`,
/// `MSOLEDBSQL19`, `SQLOLEDB`, `SQLNCLI`, `SQLNCLI10`, `SQLNCLI11`; `Microsoft.Jet.OLEDB.4.0` and
/// `Microsoft.ACE.OLEDB.<version>`; `MSOLAP`; `MSDASQL` (each SQL Server, Analysis Services and
/// ODBC name also with a `.<version>` suffix).
pub fn provider(name: &str) -> Option<Provider> {
    let p = name.trim();
    let any = |names: &[&str]| names.iter().any(|n| versioned(p, n));
    if any(&[
        "MSOLEDBSQL",
        "MSOLEDBSQL19",
        "SQLOLEDB",
        "SQLNCLI",
        "SQLNCLI10",
        "SQLNCLI11",
    ]) {
        return Some(Provider::SqlServer);
    }
    if any(&["MSOLAP"]) {
        return Some(Provider::AnalysisServices);
    }
    if any(&["MSDASQL"]) {
        return Some(Provider::Odbc);
    }
    if p.eq_ignore_ascii_case("Microsoft.Jet.OLEDB.4.0") {
        return Some(Provider::Access);
    }
    const ACE: &str = "Microsoft.ACE.OLEDB.";
    if p.get(..ACE.len()).is_some_and(|h| h.eq_ignore_ascii_case(ACE))
        && p.get(ACE.len()..).is_some_and(|v| {
            !v.is_empty()
                && v.len() <= 8
                && v.starts_with(|c: char| c.is_ascii_digit())
                && v.chars().all(|c| c.is_ascii_digit() || c == '.')
        })
    {
        return Some(Provider::Access);
    }
    None
}

/// What an OLE DB connection string reaches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reach {
    /// A SQL Server database, as `Sql.Database` (`Sql.Databases` without a database) reaches it.
    SqlServer(Target),
    /// The provider for ODBC: the ODBC attributes it hands on ([`super::odbc_drivers`]), the last
    /// of each repeated keyword, without the `Provider` and ODBC braces around values.
    Odbc(Vec<(String, String)>),
    /// An Access database file, read as `Access.Database(File.Contents(path))`.
    Access(String),
    /// An Analysis Services endpoint's URL, and the database (`Initial Catalog`) when named.
    AnalysisServices { server: String, catalog: Option<String> },
    /// A connection BIcraft does not make (another provider): why, naming the provider.
    External(String),
}

/// The keywords that carry a credential or a secret, refused whatever the provider: OLE DB's
/// user name and password (and the ODBC spellings the SQL Server and ODBC providers take), the
/// SQL Server driver's access token, the Jet and ACE database passwords, and Analysis Services'
/// local-cube password.
const CREDENTIALS: &[&str] = &[
    "user id",
    "uid",
    "user",
    "username",
    "password",
    "pwd",
    "access token",
    "jet oledb:database password",
    "jet oledb:new database password",
    "encryption password",
];

/// A provider's name as given, when it looks like one (letters, digits, `.`, `_`, `-`, at most
/// 64), so an error can name it without repeating arbitrary text.
fn shown(provider: &str) -> Option<&str> {
    let p = provider.trim();
    (!p.is_empty()
        && p.len() <= 64
        && p.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
    .then_some(p)
}

/// What the properties of an OLE DB connection string reach: a connector call, a connection
/// BIcraft does not make, or (`Err`) why a provider BIcraft stands in for cannot run it. Without
/// a `Provider`, the provider for ODBC, as OLE DB reads such a string.
pub fn reach(pairs: &[(String, String)]) -> Result<Reach, String> {
    let named = get(pairs, "provider").map(str::trim);
    let provider = match named {
        None | Some("") => Provider::Odbc,
        Some(p) => match provider(p) {
            Some(p) => p,
            None => {
                return Ok(Reach::External(match shown(p) {
                    Some(p) => format!(
                        "BIcraft has no stand-in for the OLE DB provider `{p}`: it runs OLE DB \
                         connections through its own connectors for the SQL Server (MSOLEDBSQL, \
                         SQLOLEDB, SQLNCLI), Access (ACE, Jet), Analysis Services (MSOLAP) and \
                         ODBC (MSDASQL) providers only"
                    ),
                    None => "the OLE DB connection string names a provider BIcraft does not know".into(),
                }));
            }
        },
    };
    if let Some((k, _)) = pairs
        .iter()
        .find(|(k, _)| CREDENTIALS.iter().any(|c| k.trim().eq_ignore_ascii_case(c)))
    {
        return Err(format!(
            "the OLE DB connection string holds a credential (`{}`): BIcraft takes the user name \
             and password from the data source's credentials (source.credentials), not from the \
             connection string",
            k.trim().to_ascii_lowercase()
        ));
    }
    match provider {
        Provider::SqlServer => sql_server(pairs).map(Reach::SqlServer),
        Provider::Access => access(pairs).map(Reach::Access),
        Provider::AnalysisServices => analysis_services(pairs),
        Provider::Odbc => Ok(Reach::Odbc(odbc(pairs))),
    }
}

/// Refuses a keyword that is neither `mapped` nor `ignored` (both lower case), by name.
fn known(pairs: &[(String, String)], what: &str, mapped: &[&str], ignored: &[&str]) -> Result<(), String> {
    for (k, _) in pairs {
        let k = k.trim().to_ascii_lowercase();
        if k != "provider" && !mapped.contains(&k.as_str()) && !ignored.contains(&k.as_str()) {
            return Err(format!(
                "the {what} OLE DB keyword `{k}` is not supported by BIcraft"
            ));
        }
    }
    Ok(())
}

/// A logical value as the SQL Server providers spell it, lower case.
fn flag(pairs: &[(String, String)], keys: &[&str]) -> Option<String> {
    last_of(pairs, keys).map(|v| v.trim().to_ascii_lowercase())
}

/// The SQL Server providers: `Sql.Database(server, database)`, or `Sql.Databases(server)`
/// without a database, under the connector's own sign-in and encryption.
fn sql_server(pairs: &[(String, String)]) -> Result<Target, String> {
    const WHAT: &str = "SQL Server";
    known(
        pairs,
        WHAT,
        &[
            "data source",
            "server",
            "initial catalog",
            "database",
            "use encryption for data",
            "encrypt",
            "trust server certificate",
            "trustservercertificate",
            "integrated security",
            "trusted_connection",
            "authentication",
        ],
        &[
            "application name",
            "app",
            "workstation id",
            "wsid",
            "application intent",
            "applicationintent",
            "multisubnetfailover",
            "connect retry count",
            "connectretrycount",
            "connect retry interval",
            "connectretryinterval",
            "connect timeout",
            "persist security info",
            "auto translate",
            "packet size",
            "mars connection",
            "transparentnetworkipresolution",
        ],
    )?;
    let server = last_of(pairs, &["data source", "server"])
        .map(str::trim)
        .unwrap_or_default();
    if server.is_empty() {
        return Err("the SQL Server OLE DB connection string names no server (Data Source=…)".into());
    }
    // BIcraft always encrypts its SQL Server connections (TLS, the certificate checked)
    match flag(pairs, &["use encryption for data", "encrypt"]).as_deref() {
        None | Some("" | "yes" | "no" | "true" | "false" | "mandatory" | "optional") => {}
        Some("strict") => {
            return Err("Use Encryption for Data=Strict (TDS 8.0) is not supported by BIcraft".into());
        }
        Some(_) => {
            return Err("Use Encryption for Data must be Optional, Mandatory, true or false".into());
        }
    }
    if matches!(
        flag(pairs, &["trust server certificate", "trustservercertificate"]).as_deref(),
        Some(v) if !matches!(v, "" | "no" | "false")
    ) {
        return Err(
            "Trust Server Certificate=true is not taken from the connection string: BIcraft \
             checks the server's certificate unless BICRAFT_SQLSERVER_TRUST_SERVER_CERTIFICATE \
             says otherwise (or BICRAFT_SQLSERVER_CA_FILE names its CA)"
                .into(),
        );
    }
    // the sign-in (SQL Server, Windows or Microsoft Entra) is the credentials' kind, whatever
    // these keywords ask for
    for k in ["integrated security", "trusted_connection"] {
        if let Some(v) = flag(pairs, &[k])
            && !matches!(v.as_str(), "" | "sspi" | "true" | "yes" | "false" | "no")
        {
            return Err(format!("{k} must be SSPI, true or false"));
        }
    }
    if let Some(a) = flag(pairs, &["authentication"]).filter(|a| {
        !matches!(
            a.as_str(),
            "" | "sqlpassword" | "activedirectoryintegrated" | "activedirectoryinteractive"
        )
    }) {
        return Err(format!(
            "Authentication={a} is not supported by BIcraft: it signs in to SQL Server with the \
             credentials of source.credentials {{kind: sqlserver}} (a SQL Server login, Windows or \
             a Microsoft Entra token), so SqlPassword, ActiveDirectoryIntegrated and \
             ActiveDirectoryInteractive only"
        ));
    }
    let database = last_of(pairs, &["initial catalog", "database"])
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(str::to_string);
    let has_database = database.is_some();
    Ok(Target {
        family: Family::SqlServer,
        kind: "sqlserver",
        function: if has_database {
            "Sql.Database"
        } else {
            "Sql.Databases"
        },
        server: server.to_string(),
        args: database
            .iter()
            .map(|d| super::odbc_drivers::Param::Text(d.clone()))
            .collect(),
        database,
        options: Vec::new(),
        takes_options: true,
        path: Vec::new(),
        // OleDb.DataSource navigates hierarchically by default (Learn): schemas, then tables
        listing: if has_database {
            Listing::Tree(&["Schema"])
        } else {
            Listing::Unlisted
        },
        statement: if has_database {
            Statement::Native
        } else {
            Statement::Refused(
                "the SQL Server OLE DB connection string names no database (Initial Catalog=…) to \
                 run the statement in"
                    .into(),
            )
        },
    })
}

/// The Access providers: the database file `Data Source` names, an `.accdb` or `.mdb` file.
fn access(pairs: &[(String, String)]) -> Result<String, String> {
    known(
        pairs,
        "Access",
        &["data source"],
        &["persist security info", "mode", "jet oledb:engine type"],
    )?;
    let path = get(pairs, "data source").map(str::trim).unwrap_or_default();
    if path.is_empty() {
        return Err("the Access OLE DB connection string names no database file (Data Source=…)".into());
    }
    let lower = path.to_ascii_lowercase();
    if !(lower.ends_with(".accdb") || lower.ends_with(".mdb")) {
        return Err(
            "BIcraft reads only Access database files (.accdb, .mdb) through the ACE and Jet \
             OLE DB providers: open a workbook or a text file with its own function \
             (Excel.Workbook, Csv.Document)"
                .into(),
        );
    }
    Ok(path.to_string())
}

/// The Analysis Services provider: an HTTP(S) endpoint, `AnalysisServices.Databases(url)`, or
/// `AnalysisServices.Database(url, catalog)` with an `Initial Catalog`.
fn analysis_services(pairs: &[(String, String)]) -> Result<Reach, String> {
    known(
        pairs,
        "Analysis Services",
        &["data source", "initial catalog", "integrated security"],
        &[
            "persist security info",
            "application name",
            "connect timeout",
            "timeout",
        ],
    )?;
    if let Some(v) = get(pairs, "integrated security").map(str::trim)
        && !(v.is_empty() || v.eq_ignore_ascii_case("basic"))
    {
        return Err(
            "the Analysis Services OLE DB Integrated Security must be Basic or empty: BIcraft \
             signs in to an HTTP endpoint with the credentials of source.credentials {kind: \
             analysisservices} (a user name and password, a token, or anonymously)"
                .into(),
        );
    }
    let server = get(pairs, "data source").map(str::trim).unwrap_or_default();
    if server.is_empty() {
        return Err("the Analysis Services OLE DB connection string names no server (Data Source=…)".into());
    }
    let lower = server.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return Err(
            "BIcraft reaches Analysis Services through a server's HTTP(S) endpoint only \
             (Data Source=https://…/msmdpump.dll): a server name, asazure://, powerbi:// and \
             link:// are not reached"
                .into(),
        );
    }
    let catalog = get(pairs, "initial catalog")
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(str::to_string);
    Ok(Reach::AnalysisServices {
        server: server.to_string(),
        catalog,
    })
}

/// A value without the ODBC braces around it (`{a}}b}` is `a}b`).
fn unbrace(v: &str) -> String {
    let t = v.trim();
    match t.strip_prefix('{').and_then(|r| r.strip_suffix('}')) {
        Some(inner) => inner.replace("}}", "}"),
        None => t.to_string(),
    }
}

/// The ODBC attributes the provider for ODBC hands to the driver manager: every property but
/// `Provider` and `Persist Security Info`, the last of a repeated keyword at the place of its
/// first.
fn odbc(pairs: &[(String, String)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (k, v) in pairs {
        let k = k.trim();
        if k.eq_ignore_ascii_case("provider") || k.eq_ignore_ascii_case("persist security info") {
            continue;
        }
        let v = unbrace(v);
        match out.iter_mut().find(|(o, _)| o.eq_ignore_ascii_case(k)) {
            Some(slot) => slot.1 = v,
            None => out.push((k.to_string(), v)),
        }
    }
    out
}

/// The credential kind and source an OLE DB connection string's sign-in and privacy level are
/// kept under, when BIcraft runs it: the mapped connector's kind and server (`sqlserver`,
/// `analysisservices`, or the ODBC mapping's), or `file` and the path of an Access database or
/// of the SQLite or DuckDB file an ODBC connection names.
pub fn source_of(connection: &str) -> Option<(&'static str, String)> {
    match reach(&parse(connection).ok()?).ok()? {
        Reach::SqlServer(t) => Some((t.kind, t.server)),
        Reach::Access(path) => Some(("file", path)),
        Reach::AnalysisServices { server, .. } => Some(("analysisservices", server)),
        Reach::Odbc(pairs) => match super::sources::odbc_file_of(&pairs) {
            Some(f) => Some(("file", f.path)),
            None => match super::odbc_drivers::reach(&pairs).ok()? {
                super::odbc_drivers::Reach::Mapped(t) => Some((t.kind, t.server)),
                super::odbc_drivers::Reach::External(_) => None,
            },
        },
        Reach::External(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Vec<(String, String)> {
        parse(s).unwrap()
    }

    #[test]
    fn properties_follow_the_ole_db_grammar() {
        let a = p(
            " Provider = MSOLEDBSQL ; Data Source=db,1433;;Initial Catalog=\"a;b='c'\";\
             Application Name='say \"hi\"; ok' ;Verification==Security=True",
        );
        assert_eq!(get(&a, "PROVIDER"), Some("MSOLEDBSQL"));
        assert_eq!(get(&a, "data source"), Some("db,1433"));
        assert_eq!(get(&a, "initial catalog"), Some("a;b='c'"));
        assert_eq!(get(&a, "application name"), Some("say \"hi\"; ok"));
        // `==` is an `=` of the keyword
        assert_eq!(get(&a, "verification=security"), Some("True"));
        // the enclosing quote doubled inside the value
        let a = p("x=\"\"\"Company's \"\"new\"\" customer\"\"\"; y='it''s'");
        assert_eq!(get(&a, "x"), Some("\"Company's \"new\" customer\""));
        assert_eq!(get(&a, "y"), Some("it's"));
        // spaces kept only inside quotes
        assert_eq!(get(&p("k=  ' padded '  "), "k"), Some(" padded "));
        assert_eq!(get(&p("k=  bare value  ;"), "k"), Some("bare value"));
        // malformed strings are refused without repeating their text
        for bad in [
            "provider=x;secretfragment",
            "=x",
            "pwd=\"open",
            "pwd='x'tail",
            "secretkey",
        ] {
            let e = parse(bad).unwrap_err();
            assert!(
                !e.contains("secret") && !e.contains("open") && !e.contains("tail"),
                "{e}"
            );
        }
        assert!(parse(&"a=b;".repeat(MAX_PROPERTIES + 1)).is_err());
        assert!(parse(&"x".repeat(MAX_LEN + 1)).is_err());
        assert_eq!(parse(" ; ").unwrap(), Vec::new());
    }

    /// A repeated keyword: the last occurrence is used (OLE DB's rule; ODBC's is the first),
    /// for the provider, a property and its synonyms.
    #[test]
    fn the_last_occurrence_of_a_keyword_wins() {
        let a = p("database=first;DATABASE=second");
        assert_eq!(get(&a, "Database"), Some("second"));
        assert_eq!(a.len(), 2);
        let t = |s: &str| match reach(&p(s)) {
            Ok(Reach::SqlServer(t)) => (t.server, t.database),
            other => panic!("{s}: {other:?}"),
        };
        assert_eq!(
            t("Provider=MSOLEDBSQL;Data Source=a;Initial Catalog=x;Data Source=b;Database=y"),
            ("b".into(), Some("y".into()))
        );
        // the last provider decides
        assert!(matches!(
            reach(&p("Provider=MSDASQL;Provider=SQLOLEDB;Data Source=a")),
            Ok(Reach::SqlServer(_))
        ));
        assert!(matches!(
            reach(&p("Provider=SQLOLEDB;Provider=Other.Provider;Data Source=a")),
            Ok(Reach::External(_))
        ));
        // handed to ODBC: the last value, at the first's place
        match reach(&p(
            "Provider=MSDASQL;Driver={PostgreSQL Unicode};Server=a;Database=x;Server=b",
        )) {
            Ok(Reach::Odbc(o)) => assert_eq!(
                o,
                [
                    ("Driver".to_string(), "PostgreSQL Unicode".to_string()),
                    ("Server".to_string(), "b".to_string()),
                    ("Database".to_string(), "x".to_string()),
                ]
            ),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn providers_map_to_their_connectors() {
        for name in [
            "MSOLEDBSQL",
            "msoledbsql19",
            "SQLOLEDB",
            "SQLOLEDB.1",
            "SQLNCLI11",
            "SQLNCLI10.1",
        ] {
            assert_eq!(provider(name), Some(Provider::SqlServer), "{name}");
        }
        for (name, p) in [
            ("Microsoft.ACE.OLEDB.12.0", Provider::Access),
            ("microsoft.ace.oledb.16.0", Provider::Access),
            ("Microsoft.Jet.OLEDB.4.0", Provider::Access),
            ("MSOLAP", Provider::AnalysisServices),
            ("MSOLAP.8", Provider::AnalysisServices),
            ("MSDASQL.1", Provider::Odbc),
        ] {
            assert_eq!(provider(name), Some(p), "{name}");
        }
        for name in [
            "MSOLEDBSQLX",
            "SQLOLEDB.",
            "SQLOLEDB.x",
            "Microsoft.ACE.OLEDB.",
            "OraOLEDB.Oracle",
        ] {
            assert_eq!(provider(name), None, "{name}");
        }
        let sql = reach(&p(
            "Provider=MSOLEDBSQL19;Data Source=tcp:db,1433;Initial Catalog=Sales;\
             Use Encryption for Data=Mandatory;Integrated Security=SSPI;Application Name=x",
        ));
        match sql {
            Ok(Reach::SqlServer(t)) => {
                assert_eq!((t.function, t.kind), ("Sql.Database", "sqlserver"));
                assert_eq!(t.server, "tcp:db,1433");
                assert_eq!(t.listing, Listing::Tree(&["Schema"]));
                assert_eq!(t.statement, Statement::Native);
            }
            other => panic!("{other:?}"),
        }
        match reach(&p("Provider=SQLOLEDB;Server=db")) {
            Ok(Reach::SqlServer(t)) => {
                assert_eq!(t.function, "Sql.Databases");
                assert!(matches!(t.statement, Statement::Refused(_)));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            reach(&p(
                "Provider=Microsoft.ACE.OLEDB.12.0;Data Source=C:\\data\\Shop.ACCDB;Mode=Read"
            )),
            Ok(Reach::Access("C:\\data\\Shop.ACCDB".into()))
        );
        assert_eq!(
            reach(&p(
                "Provider=MSOLAP.8;Data Source=https://olap.example/olap/msmdpump.dll;Initial Catalog=Sales"
            )),
            Ok(Reach::AnalysisServices {
                server: "https://olap.example/olap/msmdpump.dll".into(),
                catalog: Some("Sales".into())
            })
        );
        // no provider: the provider for ODBC
        assert!(matches!(
            reach(&p("Driver={ODBC Driver 18 for SQL Server};Server=db;Database=x")),
            Ok(Reach::Odbc(_))
        ));
        assert_eq!(
            source_of("Provider=MSDASQL;Driver={ODBC Driver 18 for SQL Server};Server=db;Database=x"),
            Some(("sqlserver", "db".into()))
        );
        assert_eq!(
            source_of("Provider=Microsoft.Jet.OLEDB.4.0;Data Source=old.mdb"),
            Some(("file", "old.mdb".into()))
        );
    }

    /// Each provider's refusals name what is refused and why; another provider is an external
    /// source named by its provider.
    #[test]
    fn refusals_name_the_provider_or_keyword() {
        let refused = |s: &str| reach(&p(s)).unwrap_err();
        assert!(matches!(
            reach(&p("Provider=OraOLEDB.Oracle;Data Source=orcl")),
            Ok(Reach::External(why)) if why.contains("`OraOLEDB.Oracle`")
        ));
        assert!(matches!(
            reach(&p("Provider=\"not a provider\";Data Source=x")),
            Ok(Reach::External(why)) if !why.contains("not a provider")
        ));
        for (s, says) in [
            ("Provider=MSOLEDBSQL;Initial Catalog=x", "no server"),
            (
                "Provider=MSOLEDBSQL;Data Source=db;Use Encryption for Data=Strict",
                "Strict",
            ),
            (
                "Provider=MSOLEDBSQL;Data Source=db;Trust Server Certificate=true",
                "BICRAFT_SQLSERVER",
            ),
            (
                "Provider=MSOLEDBSQL;Data Source=db;Authentication=ActiveDirectoryMSI",
                "activedirectorymsi",
            ),
            (
                "Provider=MSOLEDBSQL;Data Source=db;Network Library=dbmssocn",
                "`network library`",
            ),
            (
                "Provider=Microsoft.ACE.OLEDB.16.0;Data Source=book.xlsx",
                ".accdb",
            ),
            (
                "Provider=Microsoft.ACE.OLEDB.16.0;Data Source=a.accdb;Jet OLEDB:System Database=s.mdw",
                "`jet oledb:system database`",
            ),
            (
                "Provider=MSOLAP;Data Source=asazure://westus.asazure.windows.net/x",
                "HTTP(S)",
            ),
            (
                "Provider=MSOLAP;Data Source=https://h/olap/msmdpump.dll;Integrated Security=SSPI",
                "Basic",
            ),
            (
                "Provider=MSOLAP;Data Source=https://h/olap/msmdpump.dll;Roles=r",
                "`roles`",
            ),
        ] {
            let e = refused(s);
            assert!(e.contains(says), "{s}: {e}");
        }
    }

    /// A user name, password or token is refused by its keyword, never repeated.
    #[test]
    fn secrets_are_never_in_errors() {
        for s in [
            "Provider=MSOLEDBSQL;Data Source=db;User ID=sa;Password=Hunter2",
            "Provider=SQLOLEDB;Data Source=db;uid=sa;pwd=\"Hunter2;x\"",
            "Provider=MSOLEDBSQL19;Data Source=db;Access Token=Hunter2",
            "Provider=Microsoft.ACE.OLEDB.12.0;Data Source=a.accdb;Jet OLEDB:Database Password=Hunter2",
            "Provider=MSOLAP;Data Source=https://h/x;Password=Hunter2",
            "Driver={SQL Server};Server=db;PWD={Hunter2}",
        ] {
            let e = reach(&p(s)).unwrap_err();
            assert!(e.contains("credential") && !e.contains("Hunter2"), "{s}: {e}");
            assert_eq!(source_of(s), None);
        }
        // a malformed string that holds one: refused by position only
        let e = parse("Provider=SQLOLEDB;Password=\"Hunter2").unwrap_err();
        assert!(!e.contains("Hunter2"), "{e}");
    }
}
