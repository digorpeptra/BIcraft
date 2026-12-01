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

/// Whether data read from a source at level `from` may be sent to a *different* source at level
/// `to` (`None`: no level set, read as [`Level::None`]).
pub fn may_send(from: Option<Level>, to: Option<Level>) -> bool {
    match from.unwrap_or(Level::None) {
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
    /// source that covers it, else its own normalized name with no level.
    pub fn level_of(&self, kind: &str, name: &str) -> (String, Option<Level>) {
        let n = normalize(kind, name);
        self.levels
            .iter()
            .filter(|l| l.kind == kind && covers(kind, &l.source, &n))
            .max_by_key(|l| l.source.len())
            .map_or((n.clone(), None), |l| (l.source.clone(), Some(l.level)))
    }
}

/// A data source's name as levels are keyed: URLs with the scheme and host in lower case, the
/// path as written, without query, fragment or trailing `/`; servers in lower case; paths with
/// `/` separators and no trailing separator.
pub fn normalize(kind: &str, source: &str) -> String {
    let t = source.trim();
    match kind {
        "web" => {
            let path = t.split(['?', '#']).next().unwrap_or(t);
            let (scheme, rest) = path.split_once("://").unwrap_or(("", path));
            let (host, tail) = match rest.find('/') {
                Some(i) => (rest.get(..i).unwrap_or(rest), rest.get(i..).unwrap_or("")),
                None => (rest, ""),
            };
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
        _ => t.to_ascii_lowercase(),
    }
}

/// Whether the set source `key` covers the source `name` (both normalized): equal, or for URLs
/// and paths a parent (whole path segments).
fn covers(kind: &str, key: &str, name: &str) -> bool {
    if name == key {
        return true;
    }
    match kind {
        "web" | "file" => {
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

        let all = [
            None,
            Some(Level::None),
            Some(Level::Public),
            Some(Level::Organizational),
            Some(Level::Private),
        ];
        for to in all {
            assert!(may_send(None, to));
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
