//! What a session was told of its sources, for another one that shows the same file: a server's readers read the
//! saved file on a session of its own while an editor changes it, and its live tables must still be read.
//!
//! Role: copy credential session (server)
//!
//! The stores of credentials are shared, not copied: one that is taken back is gone from both. Nothing of it is
//! written anywhere, and its `Debug` text says nothing.

use std::hash::{DefaultHasher, Hash, Hasher};

use crate::Session;

/// The connectors a session may ask live, and its credentials and settings of each ([`Session::share_sources`]).
pub struct SharedSources(Box<Session>);

impl std::fmt::Debug for SharedSources {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SharedSources")
    }
}

/// `$do!` of every field of a session that says how its sources are reached. The pools of open connections are
/// each session's own.
macro_rules! of_each_source {
    ($do:ident) => {
        $do!(
            token_source,
            snowflake_token_source,
            cloud_tokens,
            sql_credentials,
            web_credentials,
            privacy,
            sign_ins,
            sql_settings,
            pg_credentials,
            pg_settings,
            mysql_credentials,
            mysql_settings,
            mariadb_credentials,
            vertica_credentials,
            datavirtuality_credentials,
            db2_credentials,
            db2_settings,
            informix_credentials,
            hana_credentials,
            hana_settings,
            clickhouse_credentials,
            clickhouse_settings,
            bigquery_credentials,
            bigquery_settings,
            google_sheets_credentials,
            google_sheets_api_root,
            google_analytics_credentials,
            google_analytics_roots,
            smartsheet_credentials,
            smartsheet_roots,
            kusto_tokens,
            kusto_settings,
            xmla_credentials,
            xmla_settings,
            atscale_credentials,
            salesforce_tokens,
            salesforce_settings,
            azstorage_credentials,
            azstorage_settings,
            cosmosdb_credentials,
            cosmosdb_settings,
            activedirectory_credentials,
            activedirectory_settings,
            resourcegraph_tokens,
            resourcegraph_settings,
            graph_root,
            amazons3_credentials,
            amazons3_settings,
            amazonathena_credentials,
            amazonathena_settings,
            deltasharing_tokens,
            deltasharing_settings,
            fhir_tokens,
            fhir_settings,
            opensearch_credentials,
            opensearch_settings,
            elasticsearch_credentials,
            elasticsearch_settings,
            exasol_credentials,
            exasol_settings,
            netezza_credentials,
            oracle_credentials,
            oracle_settings,
            starburst_credentials,
            starburst_settings,
            hive_credentials,
            hive_settings,
            hive_authorities
        )
    };
}

/// Gives `to` the sources of `from`.
fn give(from: &Session, to: &mut Session) {
    macro_rules! each {
        ($($field:ident),*) => {
            $(to.$field = from.$field.clone();)*
        };
    }
    of_each_source!(each);
    let told = &from.direct_query;
    to.direct_query.allow = told.allow.clone();
    to.direct_query.max_rows = told.max_rows;
    to.direct_query.links = told.links;
    to.direct_query.max_age = told.max_age;
}

impl Session {
    /// What changes each time the session is told something else of its live sources, or to read them again; `None`:
    /// it asks none.
    pub fn sources_version(&self) -> Option<u64> {
        if !self.queries_live() {
            return None;
        }
        let mut h = DefaultHasher::new();
        let told = &self.direct_query;
        (&told.allow, told.max_rows, told.links, told.max_age, told.epoch).hash(&mut h);
        self.sign_ins.ended().hash(&mut h);
        Some(h.finish())
    }

    /// What this session was told of its sources.
    pub fn share_sources(&self) -> SharedSources {
        let mut held = Session::default();
        give(self, &mut held);
        SharedSources(Box::new(held))
    }

    /// Reads its live tables as the session that [`Session::share_sources`] gave `told`, from now on; with `None`, as
    /// one that was told nothing. What it kept of them is read again.
    pub fn take_sources(&mut self, told: Option<&SharedSources>) {
        match told {
            Some(told) => give(&told.0, self),
            None => give(&Session::default(), self),
        }
        self.renew_due(crate::direct_query::Due::All);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    /// A credential given or taken back after the sources were shared is given to, and taken from, both.
    #[test]
    fn credentials_are_shared_and_not_copied() {
        let (mut first, mut other) = (Session::default(), Session::default());
        let web = |p: serde_json::Value| {
            let mut all = json!({"kind": "web", "url": "https://data.example.com/"});
            all.as_object_mut()
                .unwrap()
                .extend(p.as_object().unwrap().clone());
            all
        };
        first
            .execute("view.set_direct_query", &json!({"allow_connectors": ["web"]}))
            .unwrap();
        let before = first.sources_version();
        other.take_sources(Some(&first.share_sources()));
        assert!(other.queries_live());
        let given = web(json!({"authentication": "bearer", "token": "made-up"}));
        first.execute("source.credentials", &given).unwrap();
        assert_ne!(
            first.sources_version(),
            before,
            "another account may see other rows"
        );
        assert_eq!(other.web_credentials.list().len(), 1);
        first
            .execute("source.credentials", &web(json!({"clear": true})))
            .unwrap();
        assert!(other.web_credentials.list().is_empty());
        other.take_sources(None);
        assert!(!other.queries_live() && first.queries_live());
    }

    /// A connector added to the session later is shared too, or a reader of a live report loses its figures.
    #[test]
    fn every_source_of_a_session_is_shared() {
        let all = include_str!("lib.rs");
        let session = all.split_once("pub struct Session {").unwrap().1;
        let session = session.split_once("\n}").unwrap().0;
        macro_rules! names {
            ($($field:ident),*) => {
                [$(stringify!($field)),*]
            };
        }
        let shared = of_each_source!(names);
        for line in session.lines().filter(|l| !l.trim_start().starts_with("//")) {
            let Some((name, _)) = line.split_once(": ") else {
                continue;
            };
            let name = name.rsplit(' ').next().unwrap();
            // (the options of the editor, and what they say of a file)
            let of_a_source = [
                "_credentials",
                "_tokens",
                "_settings",
                "_token_source",
                "_authorities",
            ]
            .iter()
            .any(|end| name.ends_with(end));
            if of_a_source && name != "editor_settings" {
                assert!(shared.contains(&name), "{name} is not shared");
            }
        }
    }
}
