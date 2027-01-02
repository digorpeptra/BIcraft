//! One `AzureResourceGraph.Query` call: a table, read once (see the crate's documentation and
//! docs/formats/resource-graph.md).
//!
//! With `resultTruncated` true (the default) the call reads one page, the first
//! [`crate::PAGE_ROWS`] records; with false it follows `$skipToken` to the last page, at most
//! [`crate::Settings::max_pages`] pages of [`crate::Settings::max_page_bytes`] each and the
//! evaluator's row cap. A skip token sent back twice in a row is an error, and so is an answer
//! the service marks truncated without a skip token while it counts more records than it
//! returned (a query Resource Graph cannot page): the rows are never cut silently. A throttled
//! request is retried after the wait the service names (else after a backoff), at most
//! [`crate::Settings::max_retries`] times, only when the wait is at most
//! [`crate::Settings::max_throttle_wait`] and for at most that wait times the retries in all
//! ([`bicraft_data::retry`], the policy the web connectors share).
//!
//! Role: read table (import-mode)

use bicraft_data::connect::{
    ConnectError, ConnectErrorKind, NavEntry, RemoteColumn, RemoteQuery, RemoteRows, RemoteValue, Source,
};

use bicraft_data::retry::{Retry, Throttle};

use crate::answer::{self, Page};
use crate::client::{self, Client, Outcome, PRODUCT};
use crate::{Query, Settings, Token, TokenProvider};

pub(crate) struct Call {
    client: Client,
    token: TokenProvider,
    query: Query,
    max_pages: usize,
    max_page_bytes: u64,
    retry: Retry,
    columns: Option<Vec<RemoteColumn>>,
    rows: Option<RemoteRows>,
    /// What those rows lack.
    cut: Option<String>,
}

fn limit_rows(max: usize) -> ConnectError {
    client::limit(format!("{PRODUCT}: more than {max} rows"))
}

fn data_source(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::DataSource, message.into())
}

impl Call {
    pub(crate) fn new(client: Client, token: TokenProvider, settings: &Settings, query: Query) -> Self {
        Self {
            client,
            token,
            query,
            max_pages: settings.max_pages,
            max_page_bytes: settings.max_page_bytes,
            retry: Retry {
                max_retries: settings.max_retries,
                max_wait: settings.max_throttle_wait,
                max_total: settings.max_throttle_wait.saturating_mul(settings.max_retries),
                ..Retry::default()
            },
            columns: None,
            rows: None,
            cut: None,
        }
    }

    fn token(&self) -> Result<Token, ConnectError> {
        (self.token)().map_err(|m| ConnectError::new(ConnectErrorKind::Credentials, m))
    }

    /// One page from `skip`, at most `left` rows (more is the error of the row cap `cap`),
    /// throttled requests retried while `throttle` allows.
    fn page(
        &self,
        token: &Token,
        skip: Option<&str>,
        (left, cap): (usize, usize),
        throttle: &mut Throttle,
    ) -> Result<Page, ConnectError> {
        let body = crate::request_body(&self.query, skip);
        loop {
            match self.client.send(token, &body, self.max_page_bytes)? {
                Outcome::Done(bytes) => {
                    return answer::read_page(&bytes, left).map_err(|m| {
                        if m.starts_with("more than") && m.ends_with("rows") {
                            limit_rows(cap)
                        } else {
                            client::net(format!("{PRODUCT}: {m}"))
                        }
                    });
                }
                Outcome::Throttled { wait, error } => {
                    if !throttle.wait(wait) {
                        return Err(error);
                    }
                }
            }
        }
    }

    fn read(&mut self, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if let Some(r) = &self.rows {
            if r.rows.len() > max_rows {
                return Err(limit_rows(max_rows));
            }
            return Ok(r.clone());
        }
        let token = self.token()?;
        let mut throttle = Throttle::new(self.retry);
        let mut skip: Option<String> = None;
        let mut columns: Option<Vec<answer::Column>> = None;
        let mut rows: Vec<Vec<RemoteValue>> = Vec::new();
        for _ in 0..self.max_pages {
            let left = max_rows.saturating_sub(rows.len());
            let page = self.page(&token, skip.as_deref(), (left, max_rows), &mut throttle)?;
            match &columns {
                None => columns = Some(page.columns.clone()),
                Some(c) if *c == page.columns || page.rows.is_empty() => {}
                Some(_) => {
                    return Err(client::net(format!(
                        "{PRODUCT}: the pages of the answer do not have the same columns"
                    )));
                }
            }
            let types: Vec<_> = page.columns.iter().map(|c| answer::remote_type(&c.ty)).collect();
            for r in page.rows {
                let row = r
                    .into_iter()
                    .zip(&types)
                    .map(|(v, ty)| answer::cell(v, *ty))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|m| data_source(format!("{PRODUCT}: {m}")))?;
                rows.push(row);
            }
            if self.query.truncated {
                let got = u64::try_from(rows.len()).unwrap_or(u64::MAX);
                self.cut = match page.total_records {
                    Some(total) if total > got => Some(format!(
                        "{PRODUCT} gave {got} of {total} records, as the query asks with resultTruncated: set it to \
                         false to have them all"
                    )),
                    _ if page.skip_token.is_some() => Some(format!(
                        "{PRODUCT} gave the first {got} records, as the query asks with resultTruncated: set it to \
                         false to have them all"
                    )),
                    _ => None,
                };
                return Ok(self.keep(columns, rows));
            }
            match page.skip_token {
                Some(t) if skip.as_deref() == Some(t.as_str()) => {
                    return Err(client::net(format!(
                        "{PRODUCT}: the service gave the same skip token twice"
                    )));
                }
                Some(t) => skip = Some(t),
                None => {
                    let got = u64::try_from(rows.len()).unwrap_or(u64::MAX);
                    if let Some(total) = page.total_records.filter(|t| page.truncated && *t > got) {
                        return Err(data_source(format!(
                            "{PRODUCT}: the service returned {got} of {total} records and cannot page this query \
                             (paging needs a result column that is not dynamic, and no limit, take or sample \
                             operator); add `| project id, …` or keep resultTruncated true for the first {} records",
                            crate::PAGE_ROWS
                        )));
                    }
                    return Ok(self.keep(columns, rows));
                }
            }
        }
        Err(client::limit(format!(
            "{PRODUCT}: the answer has more than {} pages",
            self.max_pages
        )))
    }

    fn keep(&mut self, columns: Option<Vec<answer::Column>>, rows: Vec<Vec<RemoteValue>>) -> RemoteRows {
        let r = RemoteRows {
            columns: columns.unwrap_or_default().iter().map(answer::column).collect(),
            rows,
        };
        self.columns = Some(r.columns.clone());
        self.rows = Some(r.clone());
        r
    }
}

impl Source for Call {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }

    fn list(&mut self, _: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Err(ConnectError::new(
            ConnectErrorKind::Unsupported,
            "AzureResourceGraph.Query returns a table, not a navigation table",
        ))
    }

    /// The columns of the first page (one request when the rows are not read yet).
    fn columns(&mut self, _: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        if let Some(c) = &self.columns {
            return Ok(c.clone());
        }
        let token = self.token()?;
        let mut throttle = Throttle::new(self.retry);
        let page = self.page(&token, None, (crate::PAGE_ROWS, crate::PAGE_ROWS), &mut throttle)?;
        let c: Vec<RemoteColumn> = page.columns.iter().map(answer::column).collect();
        self.columns = Some(c.clone());
        Ok(c)
    }

    fn fetch(&mut self, _: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        self.read(max_rows)
    }

    fn cut(&mut self) -> Vec<String> {
        self.cut.iter().cloned().collect()
    }

    fn root_is_table(&self) -> bool {
        true
    }
}
