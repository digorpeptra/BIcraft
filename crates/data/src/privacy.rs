//! Privacy levels of data sources and the options of the data privacy firewall the M evaluator
//! applies ([`SourceOptions::privacy`](crate::SourceOptions)).
//!
//! Power Query's documentation (Microsoft Learn, *Privacy levels in Power Query* and *Behind the
//! scenes of the Data Privacy Firewall*) describes four levels and which other sources a source's
//! data may be folded into: a public source's data may go to any source, an organizational
//! source's data only to organizational and private sources, a private source's data to no other
//! source. BIcraft's reading of the rest (a source without a level, which data a request
//! carries) is in `docs/formats/data-sources.md`, *Privacy levels and the firewall*; the
//! evaluator's side is `m/firewall.rs`.

/// A privacy level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// No protection: the source's data may go anywhere, and it receives as a public source.
    None,
    Public,
    Organizational,
    Private,
}

impl Level {
    pub const ALL: [Level; 4] = [Level::None, Level::Public, Level::Organizational, Level::Private];

    pub fn name(self) -> &'static str {
        match self {
            Level::None => "none",
            Level::Public => "public",
            Level::Organizational => "organizational",
            Level::Private => "private",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|l| l.name().eq_ignore_ascii_case(s.trim()))
    }

    /// Whether the evaluator must follow this source's data (it may not go everywhere).
    pub fn protected(self) -> bool {
        matches!(self, Level::Organizational | Level::Private)
    }
}

/// Whether the evaluator follows the data of a source at `level`: a protected one, or one
/// without a level (its data may go nowhere else until the user sets one).
pub fn followed(level: Option<Level>) -> bool {
    level.is_none_or(Level::protected)
}

/// Whether data read from a source at level `from` may be sent to a *different* source at level
/// `to` (`None`: no level set). The data of a source without a level goes nowhere else: the user
/// must set its level first.
pub fn may_send(from: Option<Level>, to: Option<Level>) -> bool {
    let Some(from) = from else {
        return false;
    };
    match from {
        Level::None | Level::Public => true,
        Level::Organizational => matches!(to, Some(Level::Organizational | Level::Private)),
        Level::Private => false,
    }
}

/// The level set for one data source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceLevel {
    /// `web` (Web, OData, SharePoint URLs), `sqlserver` (a server), `file` (a file or folder
    /// path), or another connector's name.
    pub kind: String,
    /// The source as [`normalize`] writes it; for `web` and `file` it covers every URL or path
    /// below it.
    pub source: String,
    pub level: Level,
}

/// The firewall's options for one evaluation.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Privacy {
    /// Whether the firewall runs. False (the default): levels are ignored, as with Power BI's
    /// *Ignore the Privacy Levels* option.
    pub enforce: bool,
    /// The levels set; sources without one have no level.
    pub levels: Vec<SourceLevel>,
    /// The query's name, shown in the firewall's errors.
    pub query: String,
}

impl Privacy {
    /// The key and level of the source `kind`/`name` (a URL, a server, a path): the longest set
    /// source that covers it, else its [`place`] with no level.
    pub fn level_of(&self, kind: &str, name: &str) -> (String, Option<Level>) {
        let n = normalize(kind, name);
        self.levels
            .iter()
            .filter(|l| l.kind == kind && covers(kind, &l.source, &n))
            .max_by_key(|l| l.source.len())
            .map_or_else(|| (place(kind, &n), None), |l| (l.source.clone(), Some(l.level)))
    }
}

/// The key of a source without a level (`name` normalized): a URL's scheme and host, a path's
/// drive, share (`//server/share`) or root, a server's name. Requests to one place count as one
/// source, and a level set for that key covers them all.
pub fn place(kind: &str, name: &str) -> String {
    match kind {
        "web" => match name.split_once("://") {
            Some((scheme, rest)) => {
                let host = rest.split('/').next().unwrap_or(rest);
                format!("{scheme}://{host}")
            }
            None => name.to_string(),
        },
        "file" => {
            if let Some(unc) = name.strip_prefix("//") {
                let mut parts = unc.split('/');
                let server = parts.next().unwrap_or("");
                let share = parts.next().unwrap_or("");
                format!("//{server}/{share}").to_ascii_lowercase()
            } else if name.as_bytes().get(1) == Some(&b':') {
                name.get(..2).unwrap_or(name).to_ascii_uppercase()
            } else if name.starts_with('/') {
                "/".to_string()
            } else {
                name.to_string()
            }
        }
        _ => name.to_string(),
    }
}

/// A data source's name as levels are keyed: URLs with the scheme and host in lower case, the
/// path as written, without query, fragment or trailing `/` (Amazon S3 bucket and folder URLs
/// and Delta Sharing and FHIR servers too); servers in lower case; Analysis
/// Services endpoints as their URL without the default port; Azure Data Explorer clusters and
/// Azure Cosmos DB accounts as their host; Azure Storage accounts as their name; paths with `/`
/// separators and no trailing separator.
pub fn normalize(kind: &str, source: &str) -> String {
    let t = source.trim();
    match kind {
        // a Google Sheets URL as a web URL, but no prefix covers it (`covers`)
        "web" | "googlesheets" => {
            let path = t.split(['?', '#']).next().unwrap_or(t);
            let (scheme, rest) = path.split_once("://").unwrap_or(("", path));
            let (host, tail) = match rest.find('/') {
                Some(i) => (rest.get(..i).unwrap_or(rest), rest.get(i..).unwrap_or("")),
                None => (rest, ""),
            };
            // a user name and a password written in a URL name no other source, and the
            // firewall's errors show this text
            let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
            format!(
                "{}://{}{}",
                scheme.to_ascii_lowercase(),
                host.to_ascii_lowercase(),
                tail.trim_end_matches('/')
            )
        }
        "file" => {
            let p = t.replace('\\', "/");
            let trimmed = p.trim_end_matches('/');
            if trimmed.is_empty() {
                p
            } else {
                trimmed.to_string()
            }
        }
        // an Analysis Services HTTP endpoint (the URL of msmdpump.dll) or an AtScale XMLA endpoint: as a
        // web URL, without the scheme's default port (as bicraft_xmla::key)
        "analysisservices" | "atscale" => {
            let url = normalize("web", t);
            match url.split_once("//") {
                Some((scheme, rest)) => {
                    let (host, tail) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
                    let port = if scheme == "https:" { ":443" } else { ":80" };
                    format!("{scheme}//{}{tail}", host.strip_suffix(port).unwrap_or(host))
                }
                None => url,
            }
        }
        // an Amazon S3 bucket or folder URL as a web URL (a level on a bucket covers its folders,
        // `covers`); a call without a URL is the one source `AmazonS3`
        "amazons3" if t.contains("://") => normalize("web", t),
        // a Delta Sharing server: its URL as a web URL (the pre-signed file URLs its tables answer
        // with are fetched by the connector as part of the same source)
        "deltasharing" => normalize("web", t),
        // a FHIR server: its base URL as a web URL (its searches and their next links are on it)
        "fhir" => normalize("web", t),
        // an Elasticsearch cluster: its URL as a web URL
        "elasticsearch" => normalize("web", t),
        // a Salesforce login URL: its origin in lower case, without a trailing `/`
        "salesforce" => t.to_ascii_lowercase().trim_end_matches('/').to_string(),
        // an Azure Data Explorer cluster or an Azure Cosmos DB account, written as a URL or a host:
        // its host, `:port` when not 443
        "kusto" | "cosmosdb" => {
            let l = t.to_ascii_lowercase();
            let host = l
                .split_once("://")
                .map_or(l.as_str(), |(_, r)| r)
                .trim_end_matches('/');
            host.strip_suffix(":443").unwrap_or(host).to_string()
        }
        // an Azure Storage account, written as its name or as a Blob or Data Lake URL: the account
        // name (`host:port/account` on an IP address or localhost, as bicraft_azstorage::key)
        "azurestorage" => {
            let l = t.to_ascii_lowercase();
            let Some((scheme, rest)) = l.split_once("://") else {
                // a name, a host, or a name already normalized in path style (`host:port/account`)
                return if l.contains('/') {
                    l
                } else {
                    l.split('.').next().unwrap_or(&l).to_string()
                };
            };
            let mut parts = rest.split('/').filter(|p| !p.is_empty());
            let authority = parts.next().unwrap_or("");
            let (host, port) = match authority.strip_prefix('[') {
                Some(r) => {
                    let (h, after) = r.split_once(']').unwrap_or((r, ""));
                    (h, after.strip_prefix(':'))
                }
                None => match authority.split_once(':') {
                    Some((h, p)) => (h, Some(p)),
                    None => (authority, None),
                },
            };
            if host == "localhost" || host.parse::<std::net::IpAddr>().is_ok() {
                let port = port.unwrap_or(if scheme == "https" { "443" } else { "80" });
                let shown = if host.contains(':') {
                    format!("[{host}]")
                } else {
                    host.to_string()
                };
                format!("{shown}:{port}/{}", parts.next().unwrap_or(""))
            } else {
                host.split('.').next().unwrap_or(host).to_string()
            }
        }
        _ => t.to_ascii_lowercase(),
    }
}

/// Whether the set source `key` covers the source `name` (both normalized): equal, or for URLs
/// (Amazon S3's included) and paths a parent (whole path segments).
fn covers(kind: &str, key: &str, name: &str) -> bool {
    if name == key {
        return true;
    }
    match kind {
        "web" | "file" | "amazons3" => {
            name.starts_with(key) && (key.ends_with('/') || name.as_bytes().get(key.len()) == Some(&b'/'))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_cover_their_paths_and_send_by_the_documented_rules() {
        let p = Privacy {
            enforce: true,
            levels: vec![
                SourceLevel {
                    kind: "web".into(),
                    source: normalize("web", "https://Api.example.com/v1/"),
                    level: Level::Organizational,
                },
                SourceLevel {
                    kind: "web".into(),
                    source: normalize("web", "https://api.example.com/v1/open"),
                    level: Level::Public,
                },
                SourceLevel {
                    kind: "file".into(),
                    source: normalize("file", "C:\\data\\"),
                    level: Level::Private,
                },
            ],
            query: "Q".into(),
        };
        assert_eq!(
            p.level_of("web", "https://API.example.com/v1/items?x=1").1,
            Some(Level::Organizational)
        );
        assert_eq!(
            p.level_of("web", "https://api.example.com/v1/open/a").1,
            Some(Level::Public)
        );
        // a sibling that only shares a prefix of a segment is not covered
        assert_eq!(p.level_of("web", "https://api.example.com/v10").1, None);
        assert_eq!(p.level_of("file", "C:/data/a.csv").1, Some(Level::Private));
        assert_eq!(p.level_of("file", "C:\\database\\a.csv").1, None);
        assert_eq!(p.level_of("sqlserver", "SRV").1, None);
        // a source without a level is keyed by its place
        assert_eq!(
            p.level_of("web", "https://Other.example.com:8080/a/b?x").0,
            "https://other.example.com:8080"
        );
        assert_eq!(
            p.level_of("web", "https://alice:hunter2@Other.example.com/a").0,
            "https://other.example.com"
        );
        assert_eq!(p.level_of("file", "D:\\x\\y.csv").0, "D:");
        assert_eq!(p.level_of("file", "\\\\Srv\\Share\\a.csv").0, "//srv/share");
        assert_eq!(p.level_of("file", "/home/a.csv").0, "/");

        let all = [
            None,
            Some(Level::None),
            Some(Level::Public),
            Some(Level::Organizational),
            Some(Level::Private),
        ];
        for to in all {
            assert!(!may_send(None, to));
            assert!(may_send(Some(Level::None), to));
            assert!(may_send(Some(Level::Public), to));
            assert!(!may_send(Some(Level::Private), to));
        }
        let org = Some(Level::Organizational);
        assert!(may_send(org, org));
        assert!(may_send(org, Some(Level::Private)));
        assert!(!may_send(org, Some(Level::Public)));
        assert!(!may_send(org, Some(Level::None)));
        assert!(!may_send(org, None));
    }
}
