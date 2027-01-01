//! The messages of PostgreSQL's frontend/backend protocol, version 3.0 (PostgreSQL
//! documentation, chapter "Frontend/Backend Protocol", sections "Message Formats" and "Message
//! Flow"): the frontend messages BIcraft sends, built here, and the backend messages it reads,
//! framed by [`read_message`] and parsed by [`Backend::parse`].
//!
//! Every backend message is a one-byte tag, a big-endian `Int32` length that counts itself, and
//! the body. The length is checked against a cap before anything is read for it, and the body
//! grows only with bytes that arrived; the parsers index with checked reads, so a malformed or
//! hostile message is an error, never a panic.

use std::io::Read;

use bicraft_data::connect::{ConnectError, ConnectErrorKind};

/// Protocol version 3.0 (`196608`) of the startup message.
pub const PROTOCOL_3_0: i32 = 3 << 16;
/// The request code of `CancelRequest` (Vertica's too).
pub const CANCEL_REQUEST: i32 = 80_877_102;
/// The request code of `SSLRequest` (Vertica's too).
pub const SSL_REQUEST: i32 = 80_877_103;

/// Vertica's fixed protocol version of the startup message, 3.5 (vertica-python, `startup.py`).
pub const VERTICA_PROTOCOL_BASE: u32 = 3 << 16 | 5;
/// The Vertica protocol version BIcraft asks for, 3.16 (vertica-python's); the server answers the
/// one it runs in the `protocol_version` parameter.
pub const VERTICA_PROTOCOL: u32 = 3 << 16 | 16;
/// From Vertica protocol 3.12, with complex types asked for, a row description gives each column
/// its parent's attribute number.
pub const VERTICA_COMPLEX_TYPES: u32 = 3 << 16 | 12;
/// Vertica's authentication codes beyond PostgreSQL's (vertica-python, `authentication.py`).
pub const VERTICA_HASH: i32 = 65_536;
pub const VERTICA_HASH_MD5: i32 = 65_536 + 5;
pub const VERTICA_HASH_SHA512: i32 = 65_536 + 512;

/// The connector's name in its errors.
pub(crate) const PRODUCT: &str = "PostgreSQL";
/// The server named in Data Virtuality's errors.
pub(crate) const DATA_VIRTUALITY: &str = "Data Virtuality";

/// A protocol error (a malformed or truncated message): the connection is not reused.
pub fn protocol(message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::protocol(PRODUCT, message)
}

/// A limit met on this side, or what the connector does not do: `message` says it whole.
pub fn stopped(message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::stopped(PRODUCT, message)
}

pub fn io_error(e: &std::io::Error) -> ConnectError {
    bicraft_data::wire::io_error(PRODUCT, e)
}

// ---------------------------------------------------------------------------------------------
// Frontend messages

/// Appends a C string (refused when it holds a NUL byte, which would end it early).
fn cstr(out: &mut Vec<u8>, s: &str, what: &str) -> Result<(), ConnectError> {
    if s.as_bytes().contains(&0) {
        return Err(ConnectError::new(
            ConnectErrorKind::Unsupported,
            format!("PostgreSQL: the {what} contains a NUL character"),
        ));
    }
    out.extend_from_slice(s.as_bytes());
    out.push(0);
    Ok(())
}

/// A message with a tag: the tag, the length (counting itself), the body.
fn tagged(tag: u8, body: &[u8]) -> Result<Vec<u8>, ConnectError> {
    let len = i32::try_from(body.len().saturating_add(4))
        .map_err(|_| ConnectError::new(ConnectErrorKind::Limit, "PostgreSQL: the message is too long"))?;
    let mut out = Vec::with_capacity(body.len() + 5);
    out.push(tag);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(body);
    Ok(out)
}

/// `StartupMessage`: protocol 3.0 and the run-time parameters (`user`, `database`, …).
pub fn startup(params: &[(&str, &str)]) -> Result<Vec<u8>, ConnectError> {
    let mut body = PROTOCOL_3_0.to_be_bytes().to_vec();
    for (k, v) in params {
        cstr(&mut body, k, "parameter name")?;
        cstr(&mut body, v, "user or database name")?;
    }
    body.push(0);
    let len = i32::try_from(body.len() + 4).map_err(|_| {
        ConnectError::new(
            ConnectErrorKind::Limit,
            "PostgreSQL: the startup message is too long",
        )
    })?;
    let mut out = len.to_be_bytes().to_vec();
    out.extend_from_slice(&body);
    Ok(out)
}

/// Vertica's startup message (vertica-python, `startup.py`): the fixed protocol version
/// [`VERTICA_PROTOCOL_BASE`], then `protocol_version` with the version asked for
/// ([`VERTICA_PROTOCOL`]) as four big-endian bytes between NULs (servers from 3.7 answer it),
/// then the run-time parameters as PostgreSQL's.
pub fn vertica_startup(params: &[(&str, &str)]) -> Result<Vec<u8>, ConnectError> {
    let mut body = VERTICA_PROTOCOL_BASE.to_be_bytes().to_vec();
    body.extend_from_slice(b"protocol_version\0");
    body.extend_from_slice(&VERTICA_PROTOCOL.to_be_bytes());
    body.push(0);
    for (k, v) in params {
        cstr(&mut body, k, "parameter name")?;
        cstr(&mut body, v, "user or database name")?;
    }
    body.push(0);
    let len = i32::try_from(body.len() + 4).map_err(|_| {
        ConnectError::new(
            ConnectErrorKind::Limit,
            "PostgreSQL: the startup message is too long",
        )
    })?;
    let mut out = len.to_be_bytes().to_vec();
    out.extend_from_slice(&body);
    Ok(out)
}

/// `CancelRequest` of the connection whose `BackendKeyData` was `key`.
pub fn cancel_request(key: [u8; 8]) -> [u8; 16] {
    let mut out = [0u8; 16];
    out[..4].copy_from_slice(&16i32.to_be_bytes());
    out[4..8].copy_from_slice(&CANCEL_REQUEST.to_be_bytes());
    out[8..].copy_from_slice(&key);
    out
}

/// `SSLRequest`.
pub fn ssl_request() -> [u8; 8] {
    let mut out = [0u8; 8];
    out[..4].copy_from_slice(&8i32.to_be_bytes());
    out[4..].copy_from_slice(&SSL_REQUEST.to_be_bytes());
    out
}

/// `PasswordMessage`: a password (clear text or md5), as a C string.
pub fn password(text: &str) -> Result<Vec<u8>, ConnectError> {
    let mut body = Vec::new();
    cstr(&mut body, text, "password")?;
    tagged(b'p', &body)
}

/// `SASLInitialResponse`: the mechanism and the client's first message.
pub fn sasl_initial(mechanism: &str, data: &[u8]) -> Result<Vec<u8>, ConnectError> {
    let mut body = Vec::new();
    cstr(&mut body, mechanism, "SASL mechanism")?;
    let n = i32::try_from(data.len()).map_err(|_| stopped("the SASL message is too long"))?;
    body.extend_from_slice(&n.to_be_bytes());
    body.extend_from_slice(data);
    tagged(b'p', &body)
}

/// `SASLResponse`.
pub fn sasl_response(data: &[u8]) -> Result<Vec<u8>, ConnectError> {
    tagged(b'p', data)
}

/// `Query`: a simple query (one or more statements).
pub fn query(sql: &str) -> Result<Vec<u8>, ConnectError> {
    let mut body = Vec::new();
    cstr(&mut body, sql, "query")?;
    tagged(b'Q', &body)
}

/// A parameter bound to a statement: its type (0: left for the server to infer from where the
/// parameter stands, as for a quoted constant) and its value in text format (`None`: NULL).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Param {
    pub type_oid: u32,
    pub value: Option<Vec<u8>>,
}

/// `Parse` of the unnamed statement, its parameters of the types given.
pub fn parse(sql: &str, params: &[Param]) -> Result<Vec<u8>, ConnectError> {
    let mut body = vec![0];
    cstr(&mut body, sql, "query")?;
    let n = i16::try_from(params.len()).map_err(|_| stopped("too many parameters"))?;
    body.extend_from_slice(&n.to_be_bytes());
    for p in params {
        body.extend_from_slice(&p.type_oid.to_be_bytes());
    }
    tagged(b'P', &body)
}

/// `Bind` of the unnamed statement to the unnamed portal: the parameters' values in text format,
/// each result column in the format given (0 text, 1 binary).
pub fn bind(params: &[Param], formats: &[i16]) -> Result<Vec<u8>, ConnectError> {
    let mut body = vec![0, 0];
    body.extend_from_slice(&0i16.to_be_bytes()); // parameter formats: all text
    let n = i16::try_from(params.len()).map_err(|_| stopped("too many parameters"))?;
    body.extend_from_slice(&n.to_be_bytes());
    for p in params {
        match &p.value {
            None => body.extend_from_slice(&(-1i32).to_be_bytes()),
            Some(v) => {
                let len = i32::try_from(v.len()).map_err(|_| stopped("a parameter is too long"))?;
                body.extend_from_slice(&len.to_be_bytes());
                body.extend_from_slice(v);
            }
        }
    }
    let n = i16::try_from(formats.len()).map_err(|_| stopped("too many result columns"))?;
    body.extend_from_slice(&n.to_be_bytes());
    for f in formats {
        body.extend_from_slice(&f.to_be_bytes());
    }
    tagged(b'B', &body)
}

/// `Describe` of the unnamed statement (`S`) or portal (`P`).
pub fn describe(what: u8) -> Result<Vec<u8>, ConnectError> {
    tagged(b'D', &[what, 0])
}

/// `Execute` of the unnamed portal: at most `max_rows` rows (0: all).
pub fn execute(max_rows: i32) -> Result<Vec<u8>, ConnectError> {
    let mut body = vec![0];
    body.extend_from_slice(&max_rows.to_be_bytes());
    tagged(b'E', &body)
}

/// `Sync`.
pub fn sync() -> [u8; 5] {
    [b'S', 0, 0, 0, 4]
}

/// `Terminate`.
pub fn terminate() -> [u8; 5] {
    [b'X', 0, 0, 0, 4]
}

// ---------------------------------------------------------------------------------------------
// Backend messages

/// One framed backend message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub tag: u8,
    pub body: Vec<u8>,
}

/// Reads one message: at most `max` bytes of body (more is [`ConnectErrorKind::Limit`]).
pub fn read_message<R: Read>(r: &mut R, max: usize) -> Result<Message, ConnectError> {
    let mut body = Vec::new();
    let tag = read_message_into(r, max, &mut body)?;
    Ok(Message { tag, body })
}

/// [`read_message`] into `body`, whose allocation is reused: the tag.
pub fn read_message_into<R: Read>(r: &mut R, max: usize, body: &mut Vec<u8>) -> Result<u8, ConnectError> {
    let mut head = [0u8; 5];
    r.read_exact(&mut head).map_err(|e| io_error(&e))?;
    let [tag, a, b, c, d] = head;
    let len = i32::from_be_bytes([a, b, c, d]);
    let body_len = usize::try_from(len)
        .ok()
        .and_then(|l| l.checked_sub(4))
        .ok_or_else(|| protocol(format!("message `{}` has the length {len}", char::from(tag))))?;
    if body_len > max {
        return Err(ConnectError::new(
            ConnectErrorKind::Limit,
            format!("PostgreSQL: a message of {body_len} bytes is larger than the cap of {max} bytes"),
        ));
    }
    body.clear();
    r.take(body_len as u64)
        .read_to_end(body)
        .map_err(|e| io_error(&e))?;
    if body.len() != body_len {
        return Err(protocol("the server's answer ended early"));
    }
    Ok(tag)
}

/// The bytes of a message before its body: the tag and the length.
pub const HEAD: usize = 5;

/// The body of the `DataRow` that begins `buffer`, when it is whole there.
pub fn buffered_row(buffer: &[u8]) -> Option<&[u8]> {
    let (head, rest) = buffer.split_first_chunk::<HEAD>()?;
    let [b'D', a, b, c, d] = *head else {
        return None;
    };
    let body = usize::try_from(i32::from_be_bytes([a, b, c, d]))
        .ok()?
        .checked_sub(4)?;
    rest.get(..body)
}

/// The values of a `DataRow` body in order (`None` for NULL), read in place.
pub fn data_row<'a>(body: &'a [u8], each: &mut dyn FnMut(Option<&'a [u8]>)) -> Result<(), ConnectError> {
    let mut rd = Rd::new(body);
    let n = usize::try_from(rd.i16()?).map_err(|_| protocol("a negative value count"))?;
    for _ in 0..n {
        let len = rd.i32()?;
        each(match usize::try_from(len) {
            Ok(l) => Some(rd.bytes(l)?),
            Err(_) if len == -1 => None,
            Err(_) => return Err(protocol(format!("a value has the length {len}"))),
        });
    }
    Ok(())
}

/// A bounded reader of a message body.
pub struct Rd<'a> {
    data: &'a [u8],
}

impl<'a> Rd<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data }
    }

    pub fn rest(&self) -> &'a [u8] {
        self.data
    }

    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], ConnectError> {
        let head = self
            .data
            .get(..n)
            .ok_or_else(|| protocol("a message is shorter than its fields"))?;
        self.data = self.data.get(n..).unwrap_or_default();
        Ok(head)
    }

    pub fn u8(&mut self) -> Result<u8, ConnectError> {
        Ok(self.bytes(1)?.first().copied().unwrap_or_default())
    }

    pub fn i16(&mut self) -> Result<i16, ConnectError> {
        let b = self.bytes(2)?;
        Ok(i16::from_be_bytes([b[0], b[1]]))
    }

    pub fn i32(&mut self) -> Result<i32, ConnectError> {
        let b = self.bytes(4)?;
        Ok(i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn u32(&mut self) -> Result<u32, ConnectError> {
        Ok(self.i32()?.cast_unsigned())
    }

    pub fn u16(&mut self) -> Result<u16, ConnectError> {
        Ok(self.i16()?.cast_unsigned())
    }

    pub fn u64(&mut self) -> Result<u64, ConnectError> {
        let b = self.bytes(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(b);
        Ok(u64::from_be_bytes(a))
    }

    /// A C string (UTF-8; invalid bytes replaced).
    pub fn cstr(&mut self) -> Result<String, ConnectError> {
        let end = self
            .data
            .iter()
            .position(|b| *b == 0)
            .ok_or_else(|| protocol("a text field has no terminator"))?;
        let s = String::from_utf8_lossy(self.bytes(end)?).into_owned();
        self.bytes(1)?;
        Ok(s)
    }
}

/// An `AuthenticationRequest` (`R`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Auth {
    Ok,
    Cleartext,
    Md5([u8; 4]),
    /// The SASL mechanisms the server offers.
    Sasl(Vec<String>),
    SaslContinue(Vec<u8>),
    SaslFinal(Vec<u8>),
    /// Vertica's SHA-512 hash (codes `65536` and `66048`): the request's salt and the user's.
    Sha512 {
        salt: [u8; 4],
        user_salt: Vec<u8>,
    },
    /// Kerberos, GSSAPI, SSPI, …: the code.
    Other(i32),
}

/// A column of a `RowDescription`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub table_oid: u32,
    pub column: i16,
    pub type_oid: u32,
    pub type_len: i16,
    pub type_mod: i32,
    /// 0 text, 1 binary.
    pub format: i16,
}

/// The fields of an `ErrorResponse` or `NoticeResponse` BIcraft shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerError {
    /// `S`/`V`: ERROR, FATAL, PANIC, WARNING, …
    pub severity: String,
    /// `C`: the SQLSTATE code.
    pub code: String,
    /// `M`: the primary message.
    pub message: String,
    /// `D`: the detail.
    pub detail: String,
}

/// A backend message, parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Backend {
    Auth(Auth),
    ParameterStatus {
        name: String,
        value: String,
    },
    /// The process and the secret key a `CancelRequest` names; `None`: not of this protocol's length.
    BackendKeyData(Option<[u8; 8]>),
    ReadyForQuery(u8),
    RowDescription(Vec<Field>),
    /// The values of a row (`None`: SQL NULL), in the formats the row description says.
    DataRow(Vec<Option<Vec<u8>>>),
    CommandComplete(String),
    EmptyQuery,
    Error(ServerError),
    Notice(ServerError),
    ParseComplete,
    BindComplete,
    CloseComplete,
    NoData,
    PortalSuspended,
    ParameterDescription(Vec<u32>),
    Notification,
    /// The newest minor version the server speaks and the options it did not recognise.
    NegotiateProtocol {
        minor: i32,
        options: Vec<String>,
    },
    /// `CopyInResponse`, `CopyOutResponse`, `CopyBothResponse`: COPY is not supported.
    Copy,
}

/// The most fields one error carries (each a code byte and a C string).
const MAX_ERROR_FIELDS: usize = 64;

fn error_fields(rd: &mut Rd<'_>) -> Result<ServerError, ConnectError> {
    let mut e = ServerError::default();
    for _ in 0..MAX_ERROR_FIELDS {
        let code = rd.u8()?;
        if code == 0 {
            return Ok(e);
        }
        let v = rd.cstr()?;
        match code {
            b'V' => e.severity = v,
            b'S' if e.severity.is_empty() => e.severity = v,
            b'C' => e.code = v,
            b'M' => e.message = v,
            b'D' => e.detail = v,
            _ => {}
        }
    }
    Err(protocol("an error message has too many fields"))
}

/// The body of a Vertica `RowDescription` (vertica-python, `row_description.py`): the column
/// count; when not zero, a pool of user-defined types (count, then each base type id and name);
/// then per column its name, its table's 64-bit id (when not zero, the table's schema and name
/// follow), its attribute number, with `complex` ([`VERTICA_COMPLEX_TYPES`]) its parent's, then
/// whether the type is from the pool, the type id (or its index in the pool), its size, whether
/// it may be null, whether it is an identity, its modifier and the format code. Each type is
/// given as the PostgreSQL type it reads as ([`crate::types::vertica`]).
pub fn vertica_row_description(body: &[u8], complex: bool) -> Result<Vec<Field>, ConnectError> {
    let mut rd = Rd::new(body);
    let n = usize::from(rd.u16()?);
    if n == 0 {
        return Ok(Vec::new());
    }
    let pool_len = usize::try_from(rd.u32()?).map_err(|_| protocol("a type pool too large"))?;
    // every pool entry takes at least 5 bytes, every field at least 28
    if pool_len > body.len() / 5 {
        return Err(protocol("a type pool larger than its message"));
    }
    let mut pool = Vec::with_capacity(pool_len);
    for _ in 0..pool_len {
        let base = rd.u32()?;
        rd.cstr()?;
        pool.push(base);
    }
    let mut fields = Vec::with_capacity(n.min(body.len() / 28));
    for _ in 0..n {
        let name = rd.cstr()?;
        let table = rd.u64()?;
        if table != 0 {
            rd.cstr()?;
            rd.cstr()?;
        }
        let column = rd.u16()?;
        if complex {
            rd.u16()?;
        }
        let pooled = rd.u8()? == 1;
        let id = rd.u32()?;
        let type_len = rd.i16()?;
        rd.u16()?; // may be null
        rd.u16()?; // identity
        let type_mod = rd.i32()?;
        let format = rd.u16()?;
        let id = if pooled {
            let at = usize::try_from(id).map_err(|_| protocol("a type outside the type pool"))?;
            *pool
                .get(at)
                .ok_or_else(|| protocol("a type outside the type pool"))?
        } else {
            id
        };
        fields.push(Field {
            name,
            table_oid: u32::try_from(table).unwrap_or(0),
            column: column.cast_signed(),
            type_oid: crate::types::vertica(id),
            type_len,
            type_mod,
            format: match format {
                0 | 1 => format.cast_signed(),
                f => return Err(protocol(format!("a column in the format {f}"))),
            },
        });
    }
    Ok(fields)
}

impl Backend {
    /// Parses one message of a Vertica server: its own row descriptions
    /// ([`vertica_row_description`]), the other messages as PostgreSQL's.
    pub fn parse_vertica(m: &Message, complex: bool) -> Result<Backend, ConnectError> {
        if m.tag == b'T' {
            return Ok(Backend::RowDescription(vertica_row_description(
                &m.body, complex,
            )?));
        }
        Backend::parse(m)
    }

    /// Parses one message.
    pub fn parse(m: &Message) -> Result<Backend, ConnectError> {
        let mut rd = Rd::new(&m.body);
        Ok(match m.tag {
            b'R' => Backend::Auth(match rd.i32()? {
                0 => Auth::Ok,
                3 => Auth::Cleartext,
                // Vertica's MD5 hash (`65541`) is PostgreSQL's md5 exchange
                5 | VERTICA_HASH_MD5 => {
                    let b = rd.bytes(4)?;
                    Auth::Md5([b[0], b[1], b[2], b[3]])
                }
                VERTICA_HASH | VERTICA_HASH_SHA512 => {
                    let b = rd.bytes(4)?;
                    let salt = [b[0], b[1], b[2], b[3]];
                    let n = rd.u32()?;
                    if n != 16 {
                        return Err(protocol(format!("a user salt of {n} bytes")));
                    }
                    Auth::Sha512 {
                        salt,
                        user_salt: rd.bytes(16)?.to_vec(),
                    }
                }
                10 => {
                    let mut list = Vec::new();
                    loop {
                        let name = rd.cstr()?;
                        if name.is_empty() {
                            break;
                        }
                        if list.len() >= 16 {
                            return Err(protocol("the server offers too many SASL mechanisms"));
                        }
                        list.push(name);
                    }
                    Auth::Sasl(list)
                }
                11 => Auth::SaslContinue(rd.rest().to_vec()),
                12 => Auth::SaslFinal(rd.rest().to_vec()),
                other => Auth::Other(other),
            }),
            b'S' => Backend::ParameterStatus {
                name: rd.cstr()?,
                value: rd.cstr()?,
            },
            b'K' => Backend::BackendKeyData(rd.rest().try_into().ok()),
            b'Z' => Backend::ReadyForQuery(rd.u8()?),
            b'T' => {
                let n = usize::try_from(rd.i16()?).map_err(|_| protocol("a negative column count"))?;
                // every field takes at least 19 bytes: the count cannot ask for more than the body
                let mut fields = Vec::with_capacity(n.min(m.body.len() / 19));
                for _ in 0..n {
                    fields.push(Field {
                        name: rd.cstr()?,
                        table_oid: rd.u32()?,
                        column: rd.i16()?,
                        type_oid: rd.u32()?,
                        type_len: rd.i16()?,
                        type_mod: rd.i32()?,
                        format: rd.i16()?,
                    });
                }
                Backend::RowDescription(fields)
            }
            b'D' => {
                let mut values = Vec::with_capacity((m.body.len() / 4).min(1_024));
                data_row(&m.body, &mut |v| values.push(v.map(<[u8]>::to_vec)))?;
                Backend::DataRow(values)
            }
            b'C' => Backend::CommandComplete(rd.cstr()?),
            b'I' => Backend::EmptyQuery,
            b'E' => Backend::Error(error_fields(&mut rd)?),
            b'N' => Backend::Notice(error_fields(&mut rd)?),
            b'1' => Backend::ParseComplete,
            b'2' => Backend::BindComplete,
            b'3' => Backend::CloseComplete,
            b'n' => Backend::NoData,
            b's' => Backend::PortalSuspended,
            b't' => {
                let n = usize::try_from(rd.i16()?).map_err(|_| protocol("a negative parameter count"))?;
                let mut oids = Vec::with_capacity(n.min(m.body.len() / 4));
                for _ in 0..n {
                    oids.push(rd.u32()?);
                }
                Backend::ParameterDescription(oids)
            }
            b'A' => Backend::Notification,
            b'v' => {
                let minor = rd.i32()?;
                let n = usize::try_from(rd.i32()?).map_err(|_| protocol("a negative option count"))?;
                let mut options = Vec::new();
                for _ in 0..n.min(64) {
                    options.push(rd.cstr()?);
                }
                Backend::NegotiateProtocol { minor, options }
            }
            b'G' | b'H' | b'W' => Backend::Copy,
            other => {
                return Err(protocol(format!(
                    "unexpected message `{}` (0x{other:02X})",
                    char::from(other).escape_default()
                )));
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_bounded_and_round_trip() {
        let q = query("select 1").unwrap();
        let m = read_message(&mut q.as_slice(), 1 << 10).unwrap();
        assert_eq!(m.tag, b'Q');
        assert_eq!(m.body, b"select 1\0");
        // a length below 4, a body above the cap, a body cut short
        assert!(read_message(&mut [b'Z', 0, 0, 0, 3].as_slice(), 64).is_err());
        let e = read_message(&mut [b'D', 0x7F, 0, 0, 0].as_slice(), 64).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Limit);
        assert!(read_message(&mut [b'Z', 0, 0, 0, 9, 1].as_slice(), 64).is_err());
        assert!(query("a\0b").is_err());
    }

    #[test]
    fn rows_and_errors_parse() {
        let mut body = 2i16.to_be_bytes().to_vec();
        body.extend_from_slice(&1i32.to_be_bytes());
        body.push(b'x');
        body.extend_from_slice(&(-1i32).to_be_bytes());
        let row = Backend::parse(&Message { tag: b'D', body }).unwrap();
        assert_eq!(row, Backend::DataRow(vec![Some(b"x".to_vec()), None]));
        let err = Backend::parse(&Message {
            tag: b'E',
            body: b"SERROR\0C42P01\0Mrelation \"t\" does not exist\0\0".to_vec(),
        })
        .unwrap();
        let Backend::Error(e) = err else { panic!() };
        assert_eq!((e.code.as_str(), e.severity.as_str()), ("42P01", "ERROR"));
        // a count larger than the body, a negative length, an unknown tag
        let short = Message {
            tag: b'D',
            body: 0x7FFFi16.to_be_bytes().to_vec(),
        };
        assert!(Backend::parse(&short).is_err());
        let mut neg = 1i16.to_be_bytes().to_vec();
        neg.extend_from_slice(&(-7i32).to_be_bytes());
        assert!(Backend::parse(&Message { tag: b'D', body: neg }).is_err());
        assert!(
            Backend::parse(&Message {
                tag: b'?',
                body: vec![]
            })
            .is_err()
        );
    }

    /// A Vertica column: name, table id (and its schema and table when not zero), attribute,
    /// the parent's attribute when `complex`, then pooled, type, size, null, identity, modifier
    /// and format.
    fn vertica_field(out: &mut Vec<u8>, name: &str, table: u64, complex: bool, pooled: u8, id: u32) {
        out.extend_from_slice(name.as_bytes());
        out.push(0);
        out.extend_from_slice(&table.to_be_bytes());
        if table != 0 {
            out.extend_from_slice(b"public\0orders\0");
        }
        out.extend_from_slice(&1u16.to_be_bytes());
        if complex {
            out.extend_from_slice(&0u16.to_be_bytes());
        }
        out.push(pooled);
        out.extend_from_slice(&id.to_be_bytes());
        out.extend_from_slice(&8i16.to_be_bytes());
        out.extend_from_slice(&[0, 1, 0, 0]);
        out.extend_from_slice(&(-1i32).to_be_bytes());
        out.extend_from_slice(&0u16.to_be_bytes());
    }

    #[test]
    fn vertica_row_descriptions_and_sign_ins_parse() {
        for complex in [false, true] {
            let mut body = 2u16.to_be_bytes().to_vec();
            // a type pool of one user type over VARCHAR (9)
            body.extend_from_slice(&1u32.to_be_bytes());
            body.extend_from_slice(&9u32.to_be_bytes());
            body.extend_from_slice(b"email\0");
            vertica_field(&mut body, "id", 45_035_996_273_704_982, complex, 0, 6);
            vertica_field(&mut body, "mail", 0, complex, 1, 0);
            let f = vertica_row_description(&body, complex).unwrap();
            let got: Vec<(&str, u32)> = f.iter().map(|f| (f.name.as_str(), f.type_oid)).collect();
            assert_eq!(
                got,
                [
                    ("id", crate::types::oid::INT8),
                    ("mail", crate::types::oid::VARCHAR)
                ]
            );
            // read with the other layout, the same bytes are not these columns
            assert!(vertica_row_description(&body, !complex).map_or(true, |g| g != f));
            // a type outside the pool, a format other than text or binary
            let mut bad = 1u16.to_be_bytes().to_vec();
            bad.extend_from_slice(&0u32.to_be_bytes());
            vertica_field(&mut bad, "x", 0, complex, 1, 3);
            assert!(vertica_row_description(&bad, complex).is_err());
            let mut fmt = 1u16.to_be_bytes().to_vec();
            fmt.extend_from_slice(&0u32.to_be_bytes());
            vertica_field(&mut fmt, "x", 0, complex, 0, 6);
            if let Some(last) = fmt.last_mut() {
                *last = 7;
            }
            assert!(vertica_row_description(&fmt, complex).is_err());
        }
        assert!(
            vertica_row_description(&0u16.to_be_bytes(), false)
                .unwrap()
                .is_empty()
        );
        // a pool count no message could hold
        let mut huge = 1u16.to_be_bytes().to_vec();
        huge.extend_from_slice(&u32::MAX.to_be_bytes());
        assert!(vertica_row_description(&huge, false).is_err());

        let auth = |code: i32, rest: &[u8]| {
            let mut body = code.to_be_bytes().to_vec();
            body.extend_from_slice(rest);
            Backend::parse(&Message { tag: b'R', body })
        };
        let mut sha = vec![1, 2, 3, 4];
        sha.extend_from_slice(&16u32.to_be_bytes());
        sha.extend_from_slice(b"0123456789abcdef");
        assert_eq!(
            auth(VERTICA_HASH_SHA512, &sha).unwrap(),
            Backend::Auth(Auth::Sha512 {
                salt: [1, 2, 3, 4],
                user_salt: b"0123456789abcdef".to_vec()
            })
        );
        assert_eq!(
            auth(VERTICA_HASH_MD5, &[9, 8, 7, 6]).unwrap(),
            Backend::Auth(Auth::Md5([9, 8, 7, 6]))
        );
        // a user salt of another length, or cut short
        let mut odd = vec![1, 2, 3, 4];
        odd.extend_from_slice(&15u32.to_be_bytes());
        odd.extend_from_slice(&[0; 15]);
        assert!(auth(VERTICA_HASH, &odd).is_err());
        assert!(auth(VERTICA_HASH, &sha[..12]).is_err());

        let s = vertica_startup(&[("user", "u")]).unwrap();
        let len = i32::from_be_bytes([s[0], s[1], s[2], s[3]]);
        assert_eq!(usize::try_from(len).unwrap(), s.len());
        assert_eq!(&s[4..8], &VERTICA_PROTOCOL_BASE.to_be_bytes());
        assert_eq!(&s[8..25], b"protocol_version\0");
        assert_eq!(&s[25..29], &VERTICA_PROTOCOL.to_be_bytes());
        assert_eq!(&s[29..], b"\0user\0u\0\0");
    }
}
