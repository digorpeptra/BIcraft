//! One connection: TCP, `PRELOGIN`, the TLS handshake, `LOGIN7`, then SQL batches whose first
//! result set is read. Each batch must be answered within the command timeout, and the login
//! within the connect and command timeouts, however slowly the server sends
//! ([`wire::Timed`]).

use std::collections::{HashMap, HashSet};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{
    ColumnChunks, ConnectError, ConnectErrorKind, RemoteColumn, RemoteValue, ValueWriter,
};
use rustls::{ClientConfig, ClientConnection, StreamOwned};

use crate::login::{self, ENCRYPT_NOT_SUP, ENCRYPT_OFF, ENCRYPT_ON, ENCRYPT_REQ, Login, LoginAuth};
use crate::packet::{self, ATTENTION, LOGIN7, PRELOGIN, REPLY, SQL_BATCH, SSPI_MESSAGE};
use crate::sspi::Context;
use crate::token::{Column, ServerMessage, Token, Tokens};
use bicraft_data::wire::{self, Timed, network};

use crate::wire::{PRODUCT, io_error, protocol};

/// Server error numbers of a refused login ([MS-TDS] leaves them to the server; these are SQL
/// Server's documented login failures).
const LOGIN_FAILED: &[i32] = &[18452, 18456, 18470, 18486, 18487, 18488];

/// What [`open`] needs.
pub struct Target<'a> {
    pub host: &'a str,
    pub port: u16,
    pub auth: Auth<'a>,
    pub database: &'a str,
    pub tls: Arc<ClientConfig>,
    pub connect_timeout: Duration,
    pub command_timeout: Duration,
    pub max_value: usize,
}

/// How [`open`] logs in.
pub enum Auth<'a> {
    /// SQL Server authentication.
    Sql { user: &'a str, password: &'a str },
    /// A Microsoft Entra access token (`FEDAUTH`).
    Token(&'a str),
    /// Windows authentication: a fresh NTLM context for each attempt.
    Windows(&'a dyn Fn(&str, u16) -> Result<Context, ConnectError>),
}

/// Most SSPI round trips of one login.
const MAX_SSPI_ROUNDS: usize = 4;

/// An open, logged-in connection.
pub struct Conn {
    stream: StreamOwned<ClientConnection, Timed<TcpStream>>,
    packet_size: usize,
    max_value: usize,
    /// How long a read or a write waits, outside a liveness check.
    command_timeout: Duration,
    /// The last answer was read to its end without an error and nothing was sent since: the
    /// connection waits for a batch and may be reused (`bicraft_data::pool`).
    idle: bool,
    /// A transaction was begun and not ended (`ENVCHANGE`).
    in_transaction: bool,
}

/// The batch that checks an idle connection still answers.
pub const PING: &str = "SELECT 1";

/// The connection, or where the server sends the client instead (Azure SQL's redirect).
pub enum Opened {
    Conn(Box<Conn>),
    Routed { host: String, port: u16 },
}

/// The first result set of a batch.
#[derive(Debug, Default)]
pub struct ResultSet {
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<RemoteValue>>,
}

/// A server error as the M error Power Query shows (`DataSource.Error`, "Microsoft SQL: …").
pub fn server_error(m: &ServerMessage) -> ConnectError {
    let kind = if LOGIN_FAILED.contains(&m.number) {
        ConnectErrorKind::Credentials
    } else {
        ConnectErrorKind::DataSource
    };
    ConnectError::new(kind, format!("Microsoft SQL: {}", m.text))
}

/// `columns` with a name of its own each, as a table needs: an expression without an alias is
/// `Column1`, `Column2`, … by its place, a repeated name gets `_1`, `_2`, …
fn named(mut columns: Vec<Column>) -> Vec<Column> {
    let mut taken: HashSet<String> = columns.iter().map(|c| c.name.clone()).collect();
    let mut seen: HashSet<String> = HashSet::with_capacity(columns.len());
    let mut next: HashMap<String, usize> = HashMap::new();
    for (i, c) in columns.iter_mut().enumerate() {
        if c.name.is_empty() {
            c.name = format!("Column{}", i.saturating_add(1));
            if taken.insert(c.name.clone()) {
                seen.insert(c.name.clone());
                continue;
            }
        } else if seen.insert(c.name.clone()) {
            continue;
        }
        let n = next.entry(c.name.clone()).or_insert(0);
        // at most one step per column: every name tried is another column's
        loop {
            *n = n.saturating_add(1);
            let name = format!("{}_{n}", c.name);
            if taken.insert(name.clone()) {
                seen.insert(name.clone());
                c.name = name;
                break;
            }
        }
    }
    columns
}

/// Connects and logs in.
pub fn open(t: &Target<'_>) -> Result<Opened, ConnectError> {
    let tcp = wire::tcp(PRODUCT, t.host, t.port, t.connect_timeout)?;
    let _ = tcp.set_nodelay(true);
    tcp.set_read_timeout(Some(t.connect_timeout))
        .and_then(|()| tcp.set_write_timeout(Some(t.connect_timeout)))
        .map_err(|e| io_error(&e))?;
    let mut tcp = Timed::new(tcp);
    tcp.start(t.connect_timeout.saturating_add(t.command_timeout));
    let fedauth = matches!(t.auth, Auth::Token(_));
    packet::write_message(&mut tcp, PRELOGIN, &login::prelogin(fedauth), 4096).map_err(|e| io_error(&e))?;
    let mut answer = Vec::new();
    std::io::Read::read_to_end(&mut packet::Message::new(&mut tcp, &[REPLY], 65_536), &mut answer)
        .map_err(|e| io_error(&e))?;
    let enc = login::prelogin_encryption(&answer)?;
    match enc {
        ENCRYPT_ON | ENCRYPT_REQ => {}
        ENCRYPT_OFF | ENCRYPT_NOT_SUP => {
            return Err(network(
                "SQL Server: the server does not offer an encrypted connection; bicraft connects \
                 only with encryption (configure a certificate on the server)",
            ));
        }
        other => {
            return Err(network(format!(
                "SQL Server: unknown PRELOGIN encryption answer {other:#04x}"
            )));
        }
    }
    // FEDAUTH: echo the server's FEDAUTHREQUIRED, and return its nonce (32 bytes) when it sent one
    let echo =
        login::prelogin_option(&answer, login::PL_FEDAUTHREQUIRED)?.is_some_and(|v| v.first() == Some(&1));
    let nonce = login::prelogin_option(&answer, login::PL_NONCEOPT)?
        .filter(|n| n.len() == 32)
        .map(<[u8]>::to_vec);
    let tls = crate::tls::handshake(&mut tcp, Arc::clone(&t.tls), t.host)?;
    tcp.get_ref()
        .set_read_timeout(Some(t.command_timeout))
        .and_then(|()| tcp.get_ref().set_write_timeout(Some(t.command_timeout)))
        .map_err(|e| io_error(&e))?;
    let mut stream = StreamOwned::new(tls, tcp);
    let mut sspi = match &t.auth {
        Auth::Windows(new) => Some(new(t.host, t.port)?),
        _ => None,
    };
    let first = match sspi.as_mut() {
        Some(c) => c
            .next(None)?
            .ok_or_else(|| protocol("Windows authentication produced no first token"))?,
        None => Vec::new(),
    };
    let auth = match &t.auth {
        Auth::Sql { user, password } => LoginAuth::Sql { user, password },
        Auth::Token(token) => LoginAuth::FedAuth {
            token,
            echo,
            nonce: nonce.as_deref(),
        },
        Auth::Windows(_) => LoginAuth::Sspi(&first),
    };
    let login7 = login::login7(&Login {
        host_name: &host_name(),
        auth,
        app_name: "BIcraft",
        server_name: t.host,
        database: t.database,
        packet_size: 4096,
    })?;
    packet::write_message(&mut stream, LOGIN7, &login7, 4096).map_err(|e| io_error(&e))?;
    let mut acked = false;
    let mut size = 4096usize;
    let mut error: Option<ServerMessage> = None;
    let mut routed = None;
    for round in 0..=MAX_SSPI_ROUNDS {
        let mut challenge = None;
        {
            let msg = packet::Message::new(&mut stream, &[REPLY], 1 << 20);
            let mut tokens = Tokens::new(msg, 1 << 16);
            while let Some(tok) = tokens.next_token()? {
                match tok {
                    Token::LoginAck { .. } => acked = true,
                    Token::PacketSize(n) => size = n as usize,
                    Token::Routing { host, port } => routed = Some((host, port)),
                    Token::Error(m) => {
                        error.get_or_insert(m);
                    }
                    Token::Sspi(b) => challenge = Some(b),
                    _ => {}
                }
            }
        }
        if error.is_some() || acked {
            break;
        }
        // Windows authentication: answer the server's token with the next one
        let (Some(ctx), Some(input)) = (sspi.as_mut(), challenge) else {
            break;
        };
        if round == MAX_SSPI_ROUNDS {
            return Err(protocol("Windows authentication did not finish"));
        }
        match ctx.next(Some(&input))? {
            Some(out) => {
                packet::write_message(&mut stream, SSPI_MESSAGE, &out, 4096).map_err(|e| io_error(&e))?;
            }
            None => break,
        }
    }
    if let Some(e) = &error {
        return Err(server_error(e));
    }
    if !acked {
        return Err(protocol("the server did not acknowledge the login"));
    }
    if let Some((host, port)) = routed {
        return Ok(Opened::Routed { host, port });
    }
    Ok(Opened::Conn(Box::new(Conn {
        stream,
        packet_size: size,
        max_value: t.max_value,
        command_timeout: t.command_timeout,
        idle: true,
        in_transaction: false,
    })))
}

/// This machine's name for `LOGIN7` (what `sys.dm_exec_sessions.host_name` shows).
fn host_name() -> String {
    ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .find_map(|v| std::env::var(v).ok())
        .unwrap_or_default()
}

impl Drop for Conn {
    fn drop(&mut self) {
        if !self.idle {
            // the server is told that nobody waits for the batch that runs
            bicraft_env::deadline::tell_stopped(|| {
                let _ = packet::write_message(&mut self.stream, ATTENTION, &[], self.packet_size);
            });
        }
    }
}

/// The columns of the first result set of an answer, or its next row.
enum Next {
    Columns(Vec<Column>),
    Row(Vec<RemoteValue>),
}

/// An answer being read.
struct Answer<R: std::io::Read> {
    tokens: Tokens<R>,
    sets: usize,
    /// Of the first set, so far.
    rows: usize,
    max_rows: usize,
    in_transaction: bool,
    error: Option<ServerMessage>,
}

impl<R: std::io::Read> Answer<R> {
    /// What the first result set has next; `None`: the answer was read to its end.
    fn next(&mut self) -> Result<Option<Next>, ConnectError> {
        while let Some(token) = self.tokens.next_token()? {
            match token {
                Token::Columns(c) => {
                    self.sets = self.sets.saturating_add(1);
                    if self.sets == 1 {
                        return Ok(Some(Next::Columns(named(c))));
                    }
                }
                Token::Row(row) if self.sets == 1 => {
                    if self.rows >= self.max_rows {
                        return Err(ConnectError::new(
                            ConnectErrorKind::Limit,
                            format!("SQL Server: the query returns more than {} rows", self.max_rows),
                        ));
                    }
                    self.rows = self.rows.saturating_add(1);
                    return Ok(Some(Next::Row(row)));
                }
                Token::Error(m) if m.class > 10 => {
                    self.error.get_or_insert(m);
                }
                Token::Transaction(open) => self.in_transaction = open,
                _ => {}
            }
        }
        Ok(None)
    }

    /// The error the server said, of an answer read to its end.
    fn ended(self) -> Result<(), ConnectError> {
        self.error.map_or(Ok(()), |e| Err(server_error(&e)))
    }
}

impl Conn {
    /// Runs `sql` and reads its first result set: at most `max_rows` rows (more is
    /// [`ConnectErrorKind::Limit`], and the connection must be dropped).
    pub fn query(&mut self, sql: &str, max_rows: usize) -> Result<ResultSet, ConnectError> {
        self.idle = false;
        self.stream.sock.start(self.command_timeout);
        packet::write_message(&mut self.stream, SQL_BATCH, &login::batch(sql), self.packet_size)
            .map_err(|e| io_error(&e))?;
        let msg = packet::Message::new(&mut self.stream, &[REPLY], u64::MAX);
        let mut answer = Answer {
            tokens: Tokens::new(msg, self.max_value),
            sets: 0,
            rows: 0,
            max_rows,
            in_transaction: self.in_transaction,
            error: None,
        };
        let mut out = ResultSet::default();
        while let Some(next) = answer.next()? {
            match next {
                Next::Columns(c) => out.columns = c,
                Next::Row(r) => out.rows.push(r),
            }
        }
        self.in_transaction = answer.in_transaction;
        answer.ended()?;
        self.idle = !self.in_transaction;
        Ok(out)
    }

    /// [`Conn::query`] whose rows go to `out` as they arrive, none held. After an error the connection must be dropped.
    pub fn query_columns(
        &mut self,
        sql: &str,
        max_rows: usize,
        out: &mut ColumnChunks<'_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.idle = false;
        self.stream.sock.start(self.command_timeout);
        packet::write_message(&mut self.stream, SQL_BATCH, &login::batch(sql), self.packet_size)
            .map_err(|e| io_error(&e))?;
        let msg = packet::Message::new(&mut self.stream, &[REPLY], u64::MAX);
        let mut answer = Answer {
            tokens: Tokens::new(msg, self.max_value),
            sets: 0,
            rows: 0,
            max_rows,
            in_transaction: self.in_transaction,
            error: None,
        };
        let Some(Next::Columns(columns)) = answer.next()? else {
            // (no result set, what was said of it included)
            self.in_transaction = answer.in_transaction;
            answer.ended()?;
            self.idle = !self.in_transaction;
            return Ok(Vec::new());
        };
        let columns = crate::remote_columns(&columns)?;
        out.begin(&columns)?;
        while let Some(next) = answer.next()? {
            if let Next::Row(row) = next {
                row.into_iter().for_each(|v| out.value(v));
                out.end_row()?;
            }
        }
        self.in_transaction = answer.in_transaction;
        answer.ended()?;
        self.idle = !self.in_transaction;
        Ok(columns)
    }

    /// Whether the connection waits for a batch outside a transaction, its last answer read to
    /// the end without an error.
    pub fn is_idle(&self) -> bool {
        self.idle
    }

    /// Bounds how long a read or a write waits: `bound`, or the command timeout when `None`.
    pub fn bound_wait(&mut self, bound: Option<Duration>) -> Result<(), ConnectError> {
        let t = Some(bound.unwrap_or(self.command_timeout));
        let tcp = self.stream.sock.get_ref();
        tcp.set_read_timeout(t)
            .and_then(|()| tcp.set_write_timeout(t))
            .map_err(|e| io_error(&e))
    }

    /// Checks that an idle connection still answers: [`PING`], whose answer is one row.
    /// Anything else (a closed connection, an error) is an error, and the connection is not
    /// used.
    pub fn ping(&mut self) -> Result<(), ConnectError> {
        let r = self.query(PING, 1)?;
        if r.rows.len() != 1 {
            self.idle = false;
            return Err(protocol("an unexpected answer to the liveness check"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::token::Tokens;

    #[test]
    fn every_column_of_a_result_gets_a_name_of_its_own() {
        // COLMETADATA of int columns with these names
        let names = ["", "a", "a", "a_1", "", "Column5", "a"];
        let mut s = vec![0x81, 7, 0];
        for n in names {
            s.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0x38, u8::try_from(n.len()).unwrap()]);
            s.extend_from_slice(&crate::wire::to_utf16(n));
        }
        let Some(Token::Columns(c)) = Tokens::new(s.as_slice(), 1).next_token().unwrap() else {
            panic!("columns");
        };
        let got: Vec<String> = named(c).into_iter().map(|c| c.name).collect();
        assert_eq!(got, ["Column1", "a", "a_2", "a_1", "Column5_1", "Column5", "a_3"]);
    }
}
