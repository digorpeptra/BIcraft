//! `PowerBI.Datamarts(server?)`, Power Query's Datamarts connector, over a datamart's TDS endpoint.
//!
//! Learn (*Datamarts*): one optional parameter, `server`, a datamart's TDS endpoint (sample
//! `abcyz.xxxx-datamart.pbidedicated.windows.net`), signed in with Microsoft Entra ID. With a
//! server, BIcraft reads the endpoint as `Sql.Databases` reads a server: its databases, then each
//! one's tables, logged in with a Microsoft Entra token only (the Fabric entries' rule, through
//! [`crate::fabric::entra_source`]). Without one, Desktop lists the account's datamarts, which no
//! public API gives with their endpoint, so the call is refused. See `docs/formats/fabric.md`,
//! *Power BI datamarts*.
//!
//! Role: connect connector

use bicraft_data::connect::{Arg, ConnectError, Source};

use crate::fabric::{self, EntraEndpoint};
use crate::{SqlServerConnector, server, unsupported};

/// The M function of the Datamarts connector.
pub const FUNCTION: &str = "PowerBI.Datamarts";
const PRODUCT: &str = "Power BI datamarts";

impl SqlServerConnector {
    /// `PowerBI.Datamarts(server?)`: the databases of the datamart endpoint `server`, then their
    /// tables, as `Sql.Databases(server)` with a Microsoft Entra token only.
    pub(crate) fn open_datamarts(&self, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        if args.len() > 1 {
            return Err(unsupported(format!("{FUNCTION} takes at most 1 argument")));
        }
        let text = match args.first() {
            Some(Arg::Text(t)) if !t.trim().is_empty() => t.trim().to_string(),
            None | Some(Arg::Null) | Some(Arg::Text(_)) => {
                return Err(unsupported(format!(
                    "{FUNCTION}: give the datamart's TDS endpoint (its SQL connection string, \
                     such as abcyz.xxxx-datamart.pbidedicated.windows.net); listing the datamarts you can \
                     reach needs a service bicraft does not call"
                )));
            }
            Some(_) => return Err(unsupported(format!("{FUNCTION}: the server must be text"))),
        };
        if text.contains("://") || text.ends_with('/') {
            return Err(unsupported(format!(
                "{FUNCTION}: give the endpoint's host without https:// or a trailing /"
            )));
        }
        let srv = server::parse(&text).map_err(unsupported)?;
        if srv.instance.is_some() {
            return Err(unsupported(format!(
                "{FUNCTION}: a datamart endpoint has no instance name"
            )));
        }
        let sign_in = text.clone();
        Ok(Box::new(fabric::entra_source(
            EntraEndpoint {
                server: srv,
                text,
                database: None,
                hierarchical: false,
            },
            &self.settings,
            &self.credentials,
            (&self.tls()?, &self.pool, &self.told),
            (PRODUCT, sign_in),
        )))
    }
}
