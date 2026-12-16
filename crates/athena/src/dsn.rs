//! The ODBC data source (DSN) `AmazonAthena.Databases` names, read as the Amazon Athena ODBC
//! driver would find it, without loading a driver manager or a driver: on Windows the user DSN
//! under `HKEY_CURRENT_USER\Software\ODBC\ODBC.INI\<name>`, else the system DSN under
//! `HKEY_LOCAL_MACHINE\SOFTWARE\ODBC\ODBC.INI\<name>` (string values named by keyword); on Linux
//! and macOS the `[<name>]` section of the user's `odbc.ini` (`$ODBCINI`, `~/.odbc.ini`, on macOS
//! `~/Library/ODBC/odbc.ini`), else of the system's (`$ODBCSYSINI/odbc.ini`, `/etc/odbc.ini`, on
//! macOS `/Library/ODBC/odbc.ini`). A file named by the settings replaces all of them.
//!
//! The keys read are the Athena ODBC driver's documented connection parameters (AWS, *Athena ODBC
//! 2.x main connection parameters* and *IAM credentials*): `AwsRegion`, `Catalog` (default
//! `AwsDataCatalog`), `Schema` (default `default`), `Workgroup` (default `primary`),
//! `S3OutputLocation`, `AuthenticationType`, `UID`, `PWD`, `SessionToken`, and `EndpointOverride`
//! for another endpoint. The access key is taken only for `AuthenticationType=IAM Credentials`;
//! the secret and the session token are never shown (`Debug` hides them, errors never quote a
//! value of those keys).
//!
//! Role: read data-source

use std::path::{Path, PathBuf};

use bicraft_sigv4::AccessKey;

/// Largest `odbc.ini` read (bytes).
const MAX_INI: u64 = 1 << 20;
/// Longest DSN name accepted (characters).
const MAX_NAME: usize = 255;
/// Longest value of one key (characters; a session token runs to a few KiB).
const MAX_VALUE: usize = 16 * 1024;

/// The keys of the DSN BIcraft reads, as the driver documents them.
pub const KEYS: &[&str] = &[
    "AwsRegion",
    "Catalog",
    "Schema",
    "Workgroup",
    "S3OutputLocation",
    "AuthenticationType",
    "UID",
    "PWD",
    "SessionToken",
    "EndpointOverride",
];

/// The `AuthenticationType` of an access key.
pub const IAM_CREDENTIALS: &str = "IAM Credentials";

/// What a DSN says.
#[derive(Clone)]
pub struct Dsn {
    pub name: String,
    pub region: String,
    pub catalog: String,
    pub schema: String,
    pub workgroup: String,
    /// `S3OutputLocation`, when the DSN gives one (else the workgroup's).
    pub output_location: Option<String>,
    /// `EndpointOverride`, when the DSN gives one.
    pub endpoint: Option<String>,
    /// The DSN's access key (`IAM Credentials`), or why it has none.
    pub key: Result<AccessKey, String>,
}

impl std::fmt::Debug for Dsn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dsn")
            .field("name", &self.name)
            .field("region", &self.region)
            .field("catalog", &self.catalog)
            .field("schema", &self.schema)
            .field("workgroup", &self.workgroup)
            .field("key", &self.key.as_ref().map(|_| "***"))
            .finish_non_exhaustive()
    }
}

/// A DSN name: 1 to 255 characters, none a control character or one of `[]{}(),;?*=!@\`
/// (ODBC's rule for data source names; `\` would also leave the registry key).
pub fn check_name(name: &str) -> Result<&str, String> {
    let n = name.trim();
    let ok = !n.is_empty()
        && n.chars().count() <= MAX_NAME
        && !n.chars().any(|c| c.is_control() || "[]{}(),;?*=!@\\".contains(c));
    if ok {
        Ok(n)
    } else {
        Err(format!(
            "`{}` is not an ODBC data source name (1 to {MAX_NAME} characters, none of []{{}}(),;?*=!@\\)",
            n.chars().take(80).collect::<String>()
        ))
    }
}

/// The `[name]` section of an `odbc.ini` text: its `key = value` pairs, in order (`None`: no
/// such section). Section names compare without regard to case; `;` and `#` start a comment
/// line; a value keeps its inner spaces.
pub fn ini_section(text: &str, name: &str) -> Option<Vec<(String, String)>> {
    let mut out: Option<Vec<(String, String)>> = None;
    let mut inside = false;
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with(';') || l.starts_with('#') {
            continue;
        }
        if let Some(section) = l.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            if out.is_some() && inside {
                break;
            }
            inside = section.trim().eq_ignore_ascii_case(name);
            if inside {
                out = Some(Vec::new());
            }
            continue;
        }
        if !inside {
            continue;
        }
        if let (Some((k, v)), Some(pairs)) = (l.split_once('='), out.as_mut()) {
            pairs.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    out
}

/// The value of `key` among `pairs` (the first, keys compared without regard to case), trimmed,
/// empty as none; a value past [`MAX_VALUE`] is an error naming the key only.
fn get<'a>(pairs: &'a [(String, String)], key: &str) -> Result<Option<&'a str>, String> {
    match pairs.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
        Some((_, v)) if v.chars().count() > MAX_VALUE => {
            Err(format!("the DSN's {key} is longer than {MAX_VALUE} characters"))
        }
        Some((_, v)) => Ok(Some(v.trim()).filter(|v| !v.is_empty())),
        None => Ok(None),
    }
}

/// An AWS region name: lower-case letters, digits and hyphens.
pub fn valid_region(r: &str) -> bool {
    (1..=64).contains(&r.len())
        && r.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/// A workgroup name as the API takes it: `[a-zA-Z0-9._-]{1,128}`.
pub fn valid_workgroup(w: &str) -> bool {
    (1..=128).contains(&w.len())
        && w.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

impl Dsn {
    /// The settings of the DSN `name` from its keys `pairs`.
    pub fn from_pairs(name: &str, pairs: &[(String, String)]) -> Result<Self, String> {
        let at = |what: String| format!("the DSN `{name}`: {what}");
        let region = get(pairs, "AwsRegion")
            .map_err(at)?
            .ok_or_else(|| at("AwsRegion is not set (the driver requires it)".into()))?
            .to_ascii_lowercase();
        if !valid_region(&region) {
            return Err(at(format!(
                "AwsRegion `{}` is not an AWS region",
                region.chars().take(64).collect::<String>()
            )));
        }
        let name_of = |key: &str, default: &str, max: usize| -> Result<String, String> {
            let v = get(pairs, key).map_err(at)?.unwrap_or(default);
            if v.chars().count() > max || v.chars().any(char::is_control) {
                return Err(at(format!("{key} must be a name of at most {max} characters")));
            }
            Ok(v.to_string())
        };
        let catalog = name_of("Catalog", "AwsDataCatalog", 256)?;
        let schema = name_of("Schema", "default", 128)?;
        let workgroup = name_of("Workgroup", "primary", 128)?;
        if !valid_workgroup(&workgroup) {
            return Err(at(
                "Workgroup must be 1 to 128 letters, digits, `.`, `_` or `-`".into()
            ));
        }
        let output_location = match get(pairs, "S3OutputLocation").map_err(at)? {
            Some(v) if v.len() <= 1024 && v.to_ascii_lowercase().starts_with("s3://") => Some(v.to_string()),
            Some(_) => {
                return Err(at(
                    "S3OutputLocation must be an s3:// URI of at most 1024 bytes".into()
                ));
            }
            None => None,
        };
        let endpoint = get(pairs, "EndpointOverride").map_err(at)?.map(str::to_string);
        let key = match get(pairs, "AuthenticationType").map_err(at)? {
            Some(t) if t.eq_ignore_ascii_case(IAM_CREDENTIALS) => {
                match (get(pairs, "UID").map_err(at)?, get(pairs, "PWD").map_err(at)?) {
                    (Some(id), Some(secret)) => {
                        AccessKey::new(id, secret, get(pairs, "SessionToken").map_err(at)?).map_err(at)
                    }
                    _ => Err(at("UID and PWD (the access key) are not both set".into())),
                }
            }
            Some(t) => Err(at(format!(
                "AuthenticationType `{}` is not run by BIcraft ({IAM_CREDENTIALS} only)",
                t.chars().take(64).collect::<String>()
            ))),
            None => Err(at("AuthenticationType is not set".into())),
        };
        Ok(Self {
            name: name.to_string(),
            region,
            catalog,
            schema,
            workgroup,
            output_location,
            endpoint,
            key,
        })
    }
}

/// Reads `path` as an `odbc.ini` (`Ok(None)`: no such file).
fn read_file(path: &Path) -> Result<Option<String>, String> {
    use std::io::Read;
    let f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let mut bytes = Vec::new();
    f.take(MAX_INI.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_INI {
        return Err(format!("{} is larger than {MAX_INI} bytes", path.display()));
    }
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

/// The `odbc.ini` files of this system, the user's first (Linux and macOS).
pub fn ini_files() -> Vec<PathBuf> {
    let var = |n: &str| {
        bicraft_env::var_os(n)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let mut out = Vec::new();
    if let Some(p) = var("ODBCINI") {
        out.push(p);
    }
    if let Some(home) = var("HOME") {
        out.push(home.join(".odbc.ini"));
        if cfg!(target_os = "macos") {
            out.push(home.join("Library/ODBC/odbc.ini"));
        }
    }
    if let Some(dir) = var("ODBCSYSINI") {
        out.push(dir.join("odbc.ini"));
    }
    out.push(PathBuf::from("/etc/odbc.ini"));
    if cfg!(target_os = "macos") {
        out.push(PathBuf::from("/Library/ODBC/odbc.ini"));
    }
    out
}

/// The DSN's keys from the first of `files` that has its section.
fn from_files(name: &str, files: &[PathBuf]) -> Result<Option<Vec<(String, String)>>, String> {
    for f in files {
        if let Some(text) = read_file(f)?
            && let Some(pairs) = ini_section(&text, name)
        {
            return Ok(Some(pairs));
        }
    }
    Ok(None)
}

/// The DSN's keys in the registry: the user DSN, else the system DSN.
#[cfg(windows)]
fn from_registry(name: &str) -> Option<Vec<(String, String)>> {
    let read = |root: &windows_registry::Key, path: &str| {
        root.open(format!("{path}\\{name}")).ok().map(|k| {
            KEYS.iter()
                .filter_map(|n| k.get_string(n).ok().map(|v| ((*n).to_string(), v)))
                .collect::<Vec<_>>()
        })
    };
    read(windows_registry::CURRENT_USER, r"Software\ODBC\ODBC.INI")
        .or_else(|| read(windows_registry::LOCAL_MACHINE, r"SOFTWARE\ODBC\ODBC.INI"))
}

/// The DSN `name`: from `file` when given, else from this system's ODBC data sources.
pub fn read(name: &str, file: Option<&Path>) -> Result<Dsn, String> {
    let name = check_name(name)?;
    let pairs = match file {
        Some(f) => from_files(name, &[f.to_path_buf()])?,
        #[cfg(windows)]
        None => from_registry(name),
        #[cfg(not(windows))]
        None => from_files(name, &ini_files())?,
    };
    let where_ = if file.is_some() || !cfg!(windows) {
        "odbc.ini"
    } else {
        "the ODBC data sources of the registry (ODBC.INI, user or system)"
    };
    let pairs = pairs.ok_or_else(|| {
        format!(
            "the ODBC data source `{name}` was not found in {where_}: create it with the Amazon Athena ODBC driver's \
             settings (AwsRegion, S3OutputLocation, AuthenticationType=IAM Credentials, UID, PWD)"
        )
    })?;
    Dsn::from_pairs(name, &pairs)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INI: &str = "[ODBC Data Sources]\nSales=Amazon Athena ODBC (x64)\n\n; a comment\n[sales]\nDriver = /opt/athena/lib.so\nAwsRegion = EU-West-1\nWorkgroup=analysts\nS3OutputLocation=s3://out/results/\nAuthenticationType=IAM Credentials\nUID=AKIAFAKEATHENA00001\nPWD=not-a-real-secret/+=\n[other]\nAwsRegion=us-east-1\n";

    #[test]
    fn a_dsn_from_odbc_ini() {
        let pairs = ini_section(INI, "Sales").unwrap();
        let d = Dsn::from_pairs("Sales", &pairs).unwrap();
        assert_eq!(
            (
                d.region.as_str(),
                d.catalog.as_str(),
                d.schema.as_str(),
                d.workgroup.as_str()
            ),
            ("eu-west-1", "AwsDataCatalog", "default", "analysts")
        );
        assert_eq!(d.output_location.as_deref(), Some("s3://out/results/"));
        assert_eq!(d.key.as_ref().map(|k| k.id()).ok(), Some("AKIAFAKEATHENA00001"));
        assert!(!format!("{d:?}").contains("not-a-real-secret"));
        assert!(ini_section(INI, "missing").is_none());
        // the other section's keys stay out
        assert_eq!(ini_section(INI, "other").unwrap().len(), 1);
    }

    #[test]
    fn bad_dsns_say_why_without_the_secret() {
        let pairs = |extra: &str| ini_section(&format!("[d]\nAwsRegion=us-east-1\n{extra}"), "d").unwrap();
        let d = Dsn::from_pairs("d", &pairs("AuthenticationType=IAM Profile\nPWD=hidden-secret")).unwrap();
        let e = d.key.unwrap_err();
        assert!(e.contains("IAM Profile") && !e.contains("hidden-secret"), "{e}");
        let d = Dsn::from_pairs(
            "d",
            &pairs("AuthenticationType=IAM Credentials\nPWD=hidden-secret"),
        )
        .unwrap();
        assert!(d.key.is_err());
        let e = Dsn::from_pairs(
            "d",
            &pairs("AuthenticationType=IAM Credentials\nUID=short\nPWD=hidden-secret"),
        )
        .unwrap()
        .key
        .unwrap_err();
        assert!(!e.contains("hidden-secret"), "{e}");
        for bad in ["Workgroup=a b", "S3OutputLocation=https://x", "Catalog=a\u{1}b"] {
            assert!(Dsn::from_pairs("d", &pairs(bad)).is_err(), "{bad}");
        }
        assert!(Dsn::from_pairs("d", &[]).is_err());
        for bad in ["", "a\\b", "x;y", "[s]"] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
        assert_eq!(check_name(" Simba Athena ").unwrap(), "Simba Athena");
    }
}
