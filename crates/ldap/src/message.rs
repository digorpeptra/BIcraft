//! The LDAP v3 messages the client sends and reads (RFC 4511 section 4), in both directions so
//! the test server ([`crate::fake`]) and the fuzz test share the codec: `BindRequest` with simple
//! authentication, `UnbindRequest`, `SearchRequest` with its filter (RFC 4515's `and`, `or`,
//! `not`, equality and presence), the Simple Paged Results control (RFC 2696) and StartTLS's
//! `ExtendedRequest` (RFC 4511 section 4.14), then `BindResponse`, `SearchResultEntry`,
//! `SearchResultReference`, `SearchResultDone` and `ExtendedResponse`. Every reader is bounded:
//! a message is at most [`Limits::max_message`] bytes, an entry has at most
//! [`Limits::max_attributes`] attributes and [`Limits::max_values`] values in all, and a filter
//! nests at most [`MAX_FILTER_DEPTH`] levels.
//!
//! Role: parse connector

use crate::ber::{self, Malformed, Reader, Res, Tlv};

/// Application tags of the protocol operations.
pub mod op {
    pub const BIND_REQUEST: u8 = 0x60;
    pub const BIND_RESPONSE: u8 = 0x61;
    pub const UNBIND_REQUEST: u8 = 0x42;
    pub const SEARCH_REQUEST: u8 = 0x63;
    pub const SEARCH_ENTRY: u8 = 0x64;
    pub const SEARCH_DONE: u8 = 0x65;
    pub const SEARCH_REFERENCE: u8 = 0x73;
    pub const EXTENDED_REQUEST: u8 = 0x77;
    pub const EXTENDED_RESPONSE: u8 = 0x78;
}

/// `controls [0] Controls` of an `LDAPMessage`.
const CONTROLS: u8 = 0xA0;
/// `simple [0] OCTET STRING` of a bind's `AuthenticationChoice`.
const AUTH_SIMPLE: u8 = 0x80;
/// `sasl [3] SaslCredentials`.
const AUTH_SASL: u8 = 0xA3;
/// `referral [3] Referral` of an `LDAPResult`.
const REFERRAL: u8 = 0xA3;
/// `requestName [0] LDAPOID` of an `ExtendedRequest`.
const EXT_NAME: u8 = 0x80;
/// `responseName [10]` and `responseValue [11]` of an `ExtendedResponse`.
const EXT_RESPONSE_NAME: u8 = 0x8A;
const EXT_RESPONSE_VALUE: u8 = 0x8B;
/// `serverSaslCreds [7]` of a `BindResponse`.
const SASL_CREDS: u8 = 0x87;

/// Filter choices (RFC 4511 section 4.5.1.7).
mod filter_tag {
    pub const AND: u8 = 0xA0;
    pub const OR: u8 = 0xA1;
    pub const NOT: u8 = 0xA2;
    pub const EQUALITY: u8 = 0xA3;
    pub const PRESENT: u8 = 0x87;
}

/// The Simple Paged Results control (RFC 2696).
pub const PAGED_RESULTS: &str = "1.2.840.113556.1.4.319";
/// StartTLS's extended operation (RFC 4511 section 4.14.1).
pub const START_TLS: &str = "1.3.6.1.4.1.1466.20037";
/// The Notice of Disconnection, an unsolicited notification (RFC 4511 section 4.4.1).
pub const NOTICE_OF_DISCONNECTION: &str = "1.3.6.1.4.1.1466.20036";

/// The deepest filter [`read_request`] reads.
pub const MAX_FILTER_DEPTH: usize = 16;

/// The bounds of a reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Largest message, in bytes.
    pub max_message: usize,
    /// Most attributes of one entry.
    pub max_attributes: usize,
    /// Most values of one entry, all attributes together.
    pub max_values: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_message: 16 << 20,
            max_attributes: 10_000,
            max_values: 100_000,
        }
    }
}

/// `SearchRequest.scope`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Base,
    OneLevel,
    Subtree,
}

impl Scope {
    fn code(self) -> i64 {
        match self {
            Scope::Base => 0,
            Scope::OneLevel => 1,
            Scope::Subtree => 2,
        }
    }

    fn from_code(c: i64) -> Res<Self> {
        match c {
            0 => Ok(Scope::Base),
            1 => Ok(Scope::OneLevel),
            2 => Ok(Scope::Subtree),
            _ => Err(Malformed(format!("search scope {c}"))),
        }
    }
}

/// A search filter: the choices of RFC 4515 the client writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filter {
    And(Vec<Filter>),
    Or(Vec<Filter>),
    Not(Box<Filter>),
    /// `(attribute=value)`.
    Equal(String, Vec<u8>),
    /// `(attribute=*)`.
    Present(String),
}

impl Filter {
    /// `(attribute=value)` of a text value.
    pub fn equal(attribute: &str, value: &str) -> Self {
        Filter::Equal(attribute.into(), value.as_bytes().to_vec())
    }

    fn encode(&self) -> Vec<u8> {
        match self {
            Filter::And(v) => {
                ber::constructed(filter_tag::AND, &v.iter().map(Filter::encode).collect::<Vec<_>>())
            }
            Filter::Or(v) => {
                ber::constructed(filter_tag::OR, &v.iter().map(Filter::encode).collect::<Vec<_>>())
            }
            Filter::Not(f) => ber::constructed(filter_tag::NOT, &[f.encode()]),
            Filter::Equal(a, v) => ber::constructed(
                filter_tag::EQUALITY,
                &[
                    ber::tlv(ber::OCTET_STRING, a.as_bytes()),
                    ber::tlv(ber::OCTET_STRING, v),
                ],
            ),
            Filter::Present(a) => ber::tlv(filter_tag::PRESENT, a.as_bytes()),
        }
    }

    fn decode(t: Tlv<'_>, depth: usize) -> Res<Self> {
        if depth >= MAX_FILTER_DEPTH {
            return Err(Malformed(format!(
                "a filter nested more than {MAX_FILTER_DEPTH} levels"
            )));
        }
        let list = |t: Tlv<'_>| -> Res<Vec<Filter>> {
            let mut r = t.reader();
            let mut out = Vec::new();
            while !r.is_empty() {
                out.push(Filter::decode(r.read()?, depth + 1)?);
            }
            Ok(out)
        };
        Ok(match t.tag {
            filter_tag::AND => Filter::And(list(t)?),
            filter_tag::OR => Filter::Or(list(t)?),
            filter_tag::NOT => {
                let mut r = t.reader();
                Filter::Not(Box::new(Filter::decode(r.read()?, depth + 1)?))
            }
            filter_tag::EQUALITY => {
                let mut r = t.reader();
                let a = r.text(ber::OCTET_STRING, "a filter's attribute")?;
                let v = r.expect(ber::OCTET_STRING, "a filter's value")?;
                Filter::Equal(a, v.to_vec())
            }
            filter_tag::PRESENT => Filter::Present(
                String::from_utf8(t.body.to_vec())
                    .map_err(|_| Malformed("a filter's attribute is not UTF-8".into()))?,
            ),
            other => return Err(Malformed(format!("a filter of tag 0x{other:02X}"))),
        })
    }

    /// Whether an entry whose values of an attribute `values` gives matches, comparing names and
    /// values without regard to ASCII case (the test server's approximation of matching rules).
    pub fn matches(&self, values: &dyn Fn(&str) -> Vec<Vec<u8>>) -> bool {
        match self {
            Filter::And(v) => v.iter().all(|f| f.matches(values)),
            Filter::Or(v) => v.iter().any(|f| f.matches(values)),
            Filter::Not(f) => !f.matches(values),
            Filter::Equal(a, want) => values(a).iter().any(|v| v.eq_ignore_ascii_case(want)),
            Filter::Present(a) => !values(a).is_empty(),
        }
    }
}

/// A search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Search {
    pub base: String,
    pub scope: Scope,
    pub filter: Filter,
    /// The attributes asked for; empty: every user attribute.
    pub attributes: Vec<String>,
}

/// The Simple Paged Results control's value: the page size asked (requests) or the estimated
/// total (answers), and the cookie (empty on the first request and after the last page).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paging {
    pub size: i64,
    pub cookie: Vec<u8>,
}

fn message(id: i64, op: Vec<u8>, controls: Option<Vec<u8>>) -> Vec<u8> {
    let mut parts = vec![ber::integer(ber::INTEGER, id), op];
    parts.extend(controls);
    ber::constructed(ber::SEQUENCE, &parts)
}

fn paging_controls(p: &Paging) -> Vec<u8> {
    let value = ber::constructed(
        ber::SEQUENCE,
        &[
            ber::integer(ber::INTEGER, p.size),
            ber::tlv(ber::OCTET_STRING, &p.cookie),
        ],
    );
    let control = ber::constructed(
        ber::SEQUENCE,
        &[
            ber::tlv(ber::OCTET_STRING, PAGED_RESULTS.as_bytes()),
            ber::tlv(ber::OCTET_STRING, &value),
        ],
    );
    ber::constructed(CONTROLS, &[control])
}

/// A `BindRequest` of LDAP v3 with simple authentication.
pub fn bind_request(id: i64, name: &str, password: &[u8]) -> Vec<u8> {
    let op = ber::constructed(
        op::BIND_REQUEST,
        &[
            ber::integer(ber::INTEGER, 3),
            ber::tlv(ber::OCTET_STRING, name.as_bytes()),
            ber::tlv(AUTH_SIMPLE, password),
        ],
    );
    message(id, op, None)
}

/// An `UnbindRequest`.
pub fn unbind_request(id: i64) -> Vec<u8> {
    message(id, ber::tlv(op::UNBIND_REQUEST, &[]), None)
}

/// StartTLS's `ExtendedRequest`.
pub fn start_tls_request(id: i64) -> Vec<u8> {
    let op = ber::constructed(op::EXTENDED_REQUEST, &[ber::tlv(EXT_NAME, START_TLS.as_bytes())]);
    message(id, op, None)
}

/// A `SearchRequest` (aliases never dereferenced, no size or time limit of its own, types and
/// values), with the paged results control when `paging` is given.
pub fn search_request(id: i64, s: &Search, paging: Option<&Paging>) -> Vec<u8> {
    let attributes: Vec<Vec<u8>> = s
        .attributes
        .iter()
        .map(|a| ber::tlv(ber::OCTET_STRING, a.as_bytes()))
        .collect();
    let op = ber::constructed(
        op::SEARCH_REQUEST,
        &[
            ber::tlv(ber::OCTET_STRING, s.base.as_bytes()),
            ber::integer(ber::ENUMERATED, s.scope.code()),
            ber::integer(ber::ENUMERATED, 0),
            ber::integer(ber::INTEGER, 0),
            ber::integer(ber::INTEGER, 0),
            ber::boolean(ber::BOOLEAN, false),
            s.filter.encode(),
            ber::constructed(ber::SEQUENCE, &attributes),
        ],
    );
    message(id, op, paging.map(paging_controls))
}

/// The common part of the answers (`LDAPResult`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LdapResult {
    pub code: i64,
    pub matched: String,
    pub message: String,
}

impl LdapResult {
    pub fn success() -> Self {
        Self {
            code: 0,
            matched: String::new(),
            message: String::new(),
        }
    }

    pub fn error(code: i64, message: &str) -> Self {
        Self {
            code,
            matched: String::new(),
            message: message.into(),
        }
    }
}

/// One entry of a search's answer: its name and attributes, each with its values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub dn: String,
    pub attributes: Vec<(String, Vec<Vec<u8>>)>,
}

impl Entry {
    /// The values of `name`, its case ignored.
    pub fn values(&self, name: &str) -> &[Vec<u8>] {
        self.attributes
            .iter()
            .find(|(a, _)| a.eq_ignore_ascii_case(name))
            .map_or(&[], |(_, v)| v.as_slice())
    }

    /// The first value of `name` as text.
    pub fn text(&self, name: &str) -> Option<String> {
        self.values(name)
            .first()
            .and_then(|v| String::from_utf8(v.clone()).ok())
    }
}

/// An answer the client reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Response {
    Bind(LdapResult),
    Entry(Entry),
    /// A continuation reference (another server holds more): not followed.
    Reference,
    /// The end of a search, with the paged results control's value when the server sent one.
    Done(LdapResult, Option<Paging>),
    /// An `ExtendedResponse` and its name.
    Extended(LdapResult, Option<String>),
}

fn read_result(r: &mut Reader<'_>) -> Res<LdapResult> {
    let code = r.integer(ber::ENUMERATED, "resultCode")?;
    let matched = r.text(ber::OCTET_STRING, "matchedDN")?;
    let message = r.text(ber::OCTET_STRING, "diagnosticMessage")?;
    r.optional(REFERRAL)?;
    Ok(LdapResult {
        code,
        matched,
        message,
    })
}

fn read_entry(t: Tlv<'_>, limits: &Limits) -> Res<Entry> {
    let mut r = t.reader();
    let dn = r.text(ber::OCTET_STRING, "objectName")?;
    let mut list = Reader::new(r.expect(ber::SEQUENCE, "attributes")?);
    let mut attributes = Vec::new();
    let mut values = 0usize;
    while !list.is_empty() {
        if attributes.len() >= limits.max_attributes {
            return Err(Malformed(format!(
                "an entry with more than {} attributes",
                limits.max_attributes
            )));
        }
        let mut a = Reader::new(list.expect(ber::SEQUENCE, "an attribute")?);
        let name = a.text(ber::OCTET_STRING, "an attribute's type")?;
        let mut vals = Reader::new(a.expect(ber::SET, "an attribute's values")?);
        let mut out = Vec::new();
        while !vals.is_empty() {
            values += 1;
            if values > limits.max_values {
                return Err(Malformed(format!(
                    "an entry with more than {} values",
                    limits.max_values
                )));
            }
            out.push(vals.expect(ber::OCTET_STRING, "a value")?.to_vec());
        }
        attributes.push((name, out));
    }
    Ok(Entry { dn, attributes })
}

/// The paged results control among an answer's controls, if any.
fn read_paging(controls: &[u8]) -> Res<Option<Paging>> {
    let mut r = Reader::new(controls);
    while !r.is_empty() {
        let mut c = Reader::new(r.expect(ber::SEQUENCE, "a control")?);
        let oid = c.text(ber::OCTET_STRING, "a control's type")?;
        c.optional(ber::BOOLEAN)?;
        let value = c.optional(ber::OCTET_STRING)?.unwrap_or(&[]);
        if oid == PAGED_RESULTS {
            let mut v = Reader::new(value);
            let mut s = Reader::new(v.expect(ber::SEQUENCE, "the paged results value")?);
            let size = s.integer(ber::INTEGER, "the paged results size")?;
            let cookie = s.expect(ber::OCTET_STRING, "the paged results cookie")?.to_vec();
            return Ok(Some(Paging { size, cookie }));
        }
    }
    Ok(None)
}

/// The envelope of a message: its id, its operation and its controls.
fn envelope<'a>(bytes: &'a [u8], limits: &Limits) -> Res<(i64, Tlv<'a>, Option<&'a [u8]>)> {
    if bytes.len() > limits.max_message {
        return Err(Malformed(format!(
            "a message of {} bytes, more than the {} allowed",
            bytes.len(),
            limits.max_message
        )));
    }
    let mut outer = Reader::new(bytes);
    let mut r = Reader::new(outer.expect(ber::SEQUENCE, "LDAPMessage")?);
    let id = r.integer(ber::INTEGER, "messageID")?;
    let op = r.read()?;
    let controls = r.optional(CONTROLS)?;
    Ok((id, op, controls))
}

/// One answer the client reads, and its message id.
pub fn read_response(bytes: &[u8], limits: &Limits) -> Res<(i64, Response)> {
    let (id, op, controls) = envelope(bytes, limits)?;
    let response = match op.tag {
        op::BIND_RESPONSE => {
            let mut r = op.reader();
            let result = read_result(&mut r)?;
            r.optional(SASL_CREDS)?;
            Response::Bind(result)
        }
        op::SEARCH_ENTRY => Response::Entry(read_entry(op, limits)?),
        op::SEARCH_REFERENCE => Response::Reference,
        op::SEARCH_DONE => {
            let result = read_result(&mut op.reader())?;
            let paging = match controls {
                Some(c) => read_paging(c)?,
                None => None,
            };
            Response::Done(result, paging)
        }
        op::EXTENDED_RESPONSE => {
            let mut r = op.reader();
            let result = read_result(&mut r)?;
            let name = match r.optional(EXT_RESPONSE_NAME)? {
                Some(n) => Some(
                    String::from_utf8(n.to_vec())
                        .map_err(|_| Malformed("responseName is not UTF-8".into()))?,
                ),
                None => None,
            };
            r.optional(EXT_RESPONSE_VALUE)?;
            Response::Extended(result, name)
        }
        other => return Err(Malformed(format!("an answer of tag 0x{other:02X}"))),
    };
    Ok((id, response))
}

/// A request the test server reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// A simple bind: the name and the password.
    Bind {
        version: i64,
        name: String,
        password: Vec<u8>,
    },
    /// A SASL bind and its mechanism.
    Sasl {
        name: String,
        mechanism: String,
    },
    Unbind,
    Search(Search, Option<Paging>),
    /// An extended operation, by name.
    Extended(String),
}

/// One request the test server reads, and its message id.
pub fn read_request(bytes: &[u8], limits: &Limits) -> Res<(i64, Request)> {
    let (id, op, controls) = envelope(bytes, limits)?;
    let request = match op.tag {
        op::BIND_REQUEST => {
            let mut r = op.reader();
            let version = r.integer(ber::INTEGER, "version")?;
            let name = r.text(ber::OCTET_STRING, "name")?;
            let auth = r.read()?;
            match auth.tag {
                AUTH_SIMPLE => Request::Bind {
                    version,
                    name,
                    password: auth.body.to_vec(),
                },
                AUTH_SASL => {
                    let mechanism = auth.reader().text(ber::OCTET_STRING, "mechanism")?;
                    Request::Sasl { name, mechanism }
                }
                other => return Err(Malformed(format!("an authentication of tag 0x{other:02X}"))),
            }
        }
        op::UNBIND_REQUEST => Request::Unbind,
        op::SEARCH_REQUEST => {
            let mut r = op.reader();
            let base = r.text(ber::OCTET_STRING, "baseObject")?;
            let scope = Scope::from_code(r.integer(ber::ENUMERATED, "scope")?)?;
            r.integer(ber::ENUMERATED, "derefAliases")?;
            r.integer(ber::INTEGER, "sizeLimit")?;
            r.integer(ber::INTEGER, "timeLimit")?;
            r.boolean(ber::BOOLEAN, "typesOnly")?;
            let filter = Filter::decode(r.read()?, 0)?;
            let mut list = Reader::new(r.expect(ber::SEQUENCE, "attributes")?);
            let mut attributes = Vec::new();
            while !list.is_empty() {
                if attributes.len() >= limits.max_attributes {
                    return Err(Malformed("too many attributes asked".into()));
                }
                attributes.push(list.text(ber::OCTET_STRING, "an attribute")?);
            }
            let paging = match controls {
                Some(c) => read_paging(c)?,
                None => None,
            };
            Request::Search(
                Search {
                    base,
                    scope,
                    filter,
                    attributes,
                },
                paging,
            )
        }
        op::EXTENDED_REQUEST => Request::Extended(op.reader().text(EXT_NAME, "requestName")?),
        other => return Err(Malformed(format!("a request of tag 0x{other:02X}"))),
    };
    Ok((id, request))
}

fn result_parts(r: &LdapResult) -> Vec<Vec<u8>> {
    vec![
        ber::integer(ber::ENUMERATED, r.code),
        ber::tlv(ber::OCTET_STRING, r.matched.as_bytes()),
        ber::tlv(ber::OCTET_STRING, r.message.as_bytes()),
    ]
}

/// A `BindResponse` (the test server's).
pub fn bind_response(id: i64, r: &LdapResult) -> Vec<u8> {
    message(id, ber::constructed(op::BIND_RESPONSE, &result_parts(r)), None)
}

/// A `SearchResultEntry` (the test server's).
pub fn entry_response(id: i64, e: &Entry) -> Vec<u8> {
    let attributes: Vec<Vec<u8>> = e
        .attributes
        .iter()
        .map(|(name, values)| {
            let values: Vec<Vec<u8>> = values.iter().map(|v| ber::tlv(ber::OCTET_STRING, v)).collect();
            ber::constructed(
                ber::SEQUENCE,
                &[
                    ber::tlv(ber::OCTET_STRING, name.as_bytes()),
                    ber::constructed(ber::SET, &values),
                ],
            )
        })
        .collect();
    let op = ber::constructed(
        op::SEARCH_ENTRY,
        &[
            ber::tlv(ber::OCTET_STRING, e.dn.as_bytes()),
            ber::constructed(ber::SEQUENCE, &attributes),
        ],
    );
    message(id, op, None)
}

/// A `SearchResultReference` to `uri` (the test server's).
pub fn reference_response(id: i64, uri: &str) -> Vec<u8> {
    message(
        id,
        ber::constructed(
            op::SEARCH_REFERENCE,
            &[ber::tlv(ber::OCTET_STRING, uri.as_bytes())],
        ),
        None,
    )
}

/// A `SearchResultDone`, with the paged results control when `paging` is given (the test
/// server's).
pub fn done_response(id: i64, r: &LdapResult, paging: Option<&Paging>) -> Vec<u8> {
    message(
        id,
        ber::constructed(op::SEARCH_DONE, &result_parts(r)),
        paging.map(paging_controls),
    )
}

/// An `ExtendedResponse` (the test server's): StartTLS's answer, or a Notice of Disconnection
/// with message id 0.
pub fn extended_response(id: i64, r: &LdapResult, name: Option<&str>) -> Vec<u8> {
    let mut parts = result_parts(r);
    parts.extend(name.map(|n| ber::tlv(EXT_RESPONSE_NAME, n.as_bytes())));
    message(id, ber::constructed(op::EXTENDED_RESPONSE, &parts), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits() -> Limits {
        Limits::default()
    }

    #[test]
    fn requests_round_trip() {
        let (id, r) = read_request(&bind_request(1, "CONTOSO\\ann", b"pw"), &limits()).unwrap();
        assert_eq!(id, 1);
        assert_eq!(
            r,
            Request::Bind {
                version: 3,
                name: "CONTOSO\\ann".into(),
                password: b"pw".to_vec()
            }
        );
        let s = Search {
            base: "DC=contoso,DC=com".into(),
            scope: Scope::Subtree,
            filter: Filter::And(vec![
                Filter::equal(
                    "objectCategory",
                    "CN=Person,CN=Schema,CN=Configuration,DC=contoso,DC=com",
                ),
                Filter::Not(Box::new(Filter::Present("isDeleted".into()))),
                Filter::Or(vec![]),
            ]),
            attributes: vec!["cn".into(), "objectClass".into()],
        };
        let p = Paging {
            size: 500,
            cookie: vec![1, 2, 3],
        };
        let (id, r) = read_request(&search_request(70_000, &s, Some(&p)), &limits()).unwrap();
        assert_eq!(id, 70_000);
        assert_eq!(r, Request::Search(s.clone(), Some(p)));
        assert_eq!(
            read_request(&search_request(2, &s, None), &limits()).unwrap().1,
            Request::Search(s, None)
        );
        assert_eq!(
            read_request(&unbind_request(9), &limits()).unwrap(),
            (9, Request::Unbind)
        );
        assert_eq!(
            read_request(&start_tls_request(4), &limits()).unwrap(),
            (4, Request::Extended(START_TLS.into()))
        );
    }

    #[test]
    fn responses_round_trip() {
        let e = Entry {
            dn: "CN=Ann,DC=contoso,DC=com".into(),
            attributes: vec![
                ("objectClass".into(), vec![b"top".to_vec(), b"user".to_vec()]),
                ("objectGUID".into(), vec![vec![0, 255, 7]]),
                ("empty".into(), vec![]),
            ],
        };
        assert_eq!(
            read_response(&entry_response(3, &e), &limits()).unwrap(),
            (3, Response::Entry(e))
        );
        let p = Paging {
            size: 0,
            cookie: b"next".to_vec(),
        };
        let done = LdapResult::error(49, "80090308: invalid credentials");
        assert_eq!(
            read_response(&done_response(3, &done, Some(&p)), &limits()).unwrap(),
            (3, Response::Done(done.clone(), Some(p)))
        );
        assert_eq!(
            read_response(&bind_response(1, &done), &limits()).unwrap(),
            (1, Response::Bind(done))
        );
        assert_eq!(
            read_response(&reference_response(3, "ldap://x/"), &limits()).unwrap(),
            (3, Response::Reference)
        );
        assert_eq!(
            read_response(
                &extended_response(0, &LdapResult::error(52, "bye"), Some(NOTICE_OF_DISCONNECTION)),
                &limits()
            )
            .unwrap(),
            (
                0,
                Response::Extended(LdapResult::error(52, "bye"), Some(NOTICE_OF_DISCONNECTION.into()))
            )
        );
    }

    #[test]
    fn hostile_messages_are_errors() {
        let tight = Limits {
            max_message: 1 << 20,
            max_attributes: 2,
            max_values: 3,
        };
        let e = |n: usize, v: usize| Entry {
            dn: "x".into(),
            attributes: (0..n).map(|i| (format!("a{i}"), vec![vec![1u8]; v])).collect(),
        };
        assert!(read_response(&entry_response(1, &e(2, 1)), &tight).is_ok());
        assert!(read_response(&entry_response(1, &e(3, 1)), &tight).is_err());
        assert!(read_response(&entry_response(1, &e(2, 2)), &tight).is_err());
        let small = Limits {
            max_message: 8,
            ..tight
        };
        assert!(read_response(&entry_response(1, &e(1, 1)), &small).is_err());
        // a filter nested past the bound
        let mut f = Filter::Present("a".into());
        for _ in 0..MAX_FILTER_DEPTH + 1 {
            f = Filter::Not(Box::new(f));
        }
        let s = Search {
            base: String::new(),
            scope: Scope::Base,
            filter: f,
            attributes: vec![],
        };
        assert!(read_request(&search_request(1, &s, None), &limits()).is_err());
        // a request where an answer belongs, and the reverse
        assert!(read_response(&unbind_request(1), &limits()).is_err());
        assert!(read_request(&bind_response(1, &LdapResult::success()), &limits()).is_err());
        // a DN that is not UTF-8
        let bad = entry_response(
            1,
            &Entry {
                dn: "\u{e9}".into(),
                attributes: vec![],
            },
        );
        let bad: Vec<u8> = bad.iter().map(|b| if *b == 0xC3 { 0xFF } else { *b }).collect();
        assert!(read_response(&bad, &limits()).is_err());
    }
}
