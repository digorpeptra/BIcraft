# Active Directory connector (`crates/ldap`)

Status: implemented 2026-12-15 (G21). **It has not been tried against a Windows domain controller
or compared with Power BI Desktop.** The LDAP client is implemented from the sources below and tested against the scripted
LDAP server of `crates/ldap/src/fake.rs` and a directory of Samba 4.19, run as a program (2027-01-01,
`crates/ldap/tests/real_directory.rs`, `oracles/real-servers/samba.sh`): LDAPS and a password, the domain, its categories,
1,700 people over four pages and a group of them all. Samba gives the 1,700 members whole, where [MS-ADTS] has a domain
controller give them by ranges.

It runs `ActiveDirectory.Domains(forestRootDomainName)`, the function of Power Query's Active
Directory connector, in BIcraft's Power Query evaluator over LDAP v3. It is opt-in like the other
connectors ([data-sources.md](data-sources.md), *Connectors*): it runs only for
`allow_connectors: ["activedirectory"]` (CLI `--allow-connector activedirectory`).

**Sources.** RFC 4511 (the LDAP protocol and its BER restrictions), RFC 4513 (simple bind,
unauthenticated binds, StartTLS), RFC 4515 (search filters), RFC 2696 (Simple Paged Results
control), RFC 4512 section 5.1 (the rootDSE); Microsoft Open Specifications [MS-ADTS] (*rootDSE
Attributes*: `defaultNamingContext`, `configurationNamingContext`, `schemaNamingContext`; the
partitions container and its `crossRef` objects with `dnsRoot`, `nCName` and `systemFlags`
`FLAG_CR_NTDS_NC` and `FLAG_CR_NTDS_DOMAIN`; `classSchema` objects with `lDAPDisplayName` and
`defaultObjectCategory`; `objectCategory`; the octet-string, SID and security-descriptor
syntaxes); Microsoft Learn's *ActiveDirectory.Domains* (one optional argument, the forest root
domain; a table of the domains of that forest, or of the machine's forest without it) and
*Active Directory* connector page (Windows authentication, the current user's or alternate
credentials as `domain\username`; import only; the Navigator after the domain is chosen; search in
the schema and domain partitions but not the configuration partition, whose objects show as empty
tables). BIcraft's own black-box record of Desktop 2.159.1231.0's M library
(`crates/mlang/tests/oracle/m_signatures.json`) gives `ActiveDirectory.Domains` zero or one
argument.

## The function

| Call | Returns |
|---|---|
| `ActiveDirectory.Domains(domain)` | One row per domain of the forest: `Name` (its DNS name), `Data` (its categories, listed when used), `Kind` (`Domain`) |
| a domain's `Data` | One row per object category of the forest's schema: `Name` (the category's `lDAPDisplayName`), `Data` (the domain's objects of that category, read when used), `Kind` (`Table`) |
| a category's `Data` | One row per object: `distinguishedName` (text), `objectClass` (a list of texts), `Attributes` (a record of every attribute the server returned, in its order) |

The shape is **BIcraft's own**: Learn describes the Navigator but names no column, record or
type, so the column names, the navigation by `Name` (`Source{[Name = "contoso.com"]}[Data]
{[Name = "person"]}[Data]`) and the value types below have not been compared with Desktop. A query
Desktop wrote against its own navigation table may need its navigation steps rewritten.

- **Domains.** The rootDSE of the server the query names gives the configuration and schema
  naming contexts; the `crossRef` objects one level under `CN=Partitions` in the configuration
  naming context whose `systemFlags` hold both `FLAG_CR_NTDS_NC` (1) and `FLAG_CR_NTDS_DOMAIN` (2)
  are the domains (configuration, schema and application partitions are left out). They are
  sorted by name.
- **Categories.** Every `classSchema` object one level under the schema naming context gives its
  `defaultObjectCategory`; each distinct category is listed under the `lDAPDisplayName` of the
  class whose DN it is (users are in `person`, as their class's default category says). Every
  category is listed for every domain, including those whose objects live in the configuration
  partition, which load as empty tables (Learn says Desktop shows the same).
- **Objects.** A subtree search of the domain's naming context for `(objectCategory=<category
  DN>)`, asking for every user attribute, read page by page. Continuation references (objects of
  another domain) are not followed.
- **Values.** An attribute with one value holds that value, with several a list of them (multi-
  valuedness is not read from the schema). A value is text when its bytes are UTF-8 without
  control characters other than tab, CR and LF, else binary; a short list of well-known binary
  attributes (`objectGUID`, `objectSid`, `sIDHistory`, `nTSecurityDescriptor`, `thumbnailPhoto`,
  `userCertificate`, …) is always binary. Numbers, dates (`whenCreated`, `pwdLastSet`) and
  booleans stay text, as the server sends them. An attribute named twice keeps its first values.

## Where it connects

- The domain the query names is reached as written: `host` or `host:port`. The forest's other
  domains are reached by their DNS name on the same port, or at the server
  `BICRAFT_ACTIVEDIRECTORY_SERVERS` names for them (`emea.contoso.com=dc1.emea.contoso.com:636;…`).
- **TLS always.** LDAPS (TLS from the first byte, port 636) by default;
  `BICRAFT_ACTIVEDIRECTORY_SECURITY=starttls` uses StartTLS on port 389 (the extended operation
  of RFC 4511 section 4.14, then the TLS handshake, before the bind). A server that refuses
  StartTLS gets no bind. The certificate is checked against the bundled Mozilla roots and
  `BICRAFT_ACTIVEDIRECTORY_CA_FILE`; `BICRAFT_ACTIVEDIRECTORY_TRUST_SERVER_CERTIFICATE=1` accepts
  any certificate (still encrypted).
- `ActiveDirectory.Domains()` without a domain (the machine's own domain in Desktop) is refused
  with the reason: BIcraft does not look the machine's domain up.

## Sign-in

- A **simple bind** with a user name (`user@contoso.com`, `CONTOSO\user` or a DN) and its
  password, from `source.credentials {kind: activedirectory, domain, user, password}` (memory
  only, keyed by the domain as the queries name it, lower case) or `BICRAFT_ACTIVEDIRECTORY_USER`
  / `_PASSWORD`. The same credentials sign in to every domain of the forest.
- The client **never sends a password over a connection without TLS**: the bind is refused
  before a byte goes out. An empty user name or password (an unauthenticated bind, RFC 4513
  section 5.1.2) is refused too.
- **Windows sign-in as the current user** (Desktop's default) is refused with its reason: it needs
  Kerberos or NTLM inside SASL, which this client does not speak. The SQL Server client's NTLM
  code is in a crate of the same layer, so it cannot be reused here without moving it.
- Errors name the result code and the server's diagnostic message (at most 200 characters), never
  the user name or the password.

## Bounds

Every message read is at most 16 MiB, an entry at most 10 000 attributes and 100 000 values;
BER lengths of more than four bytes, indefinite lengths and multi-byte tags are refused; a search
reads at most 100 000 pages of 500 entries and the evaluator's row cap; the domains at most
10 000, the schema's classes at most 100 000. Each exchange has the command timeout (2 minutes)
and the connection the connect timeout (15 s). A Notice of Disconnection, an answer to another
message, or an empty page with the cookie of the page before, is an error. The same cookie with entries is none: RFC 2696
leaves it to the server, and Samba names the whole search by one. The BER reader and the messages are
fuzzed (`crates/ldap/tests/fuzz_smoke.rs`).

## Not done

- Not compared with Desktop: the navigation columns, the object table's columns and value types.
- Windows sign-in (Kerberos, NTLM), the machine's own domain, the Global Catalog.
- Ranged retrieval of large multi-valued attributes (`member;range=0-1499`): such an attribute
  appears under its ranged name with its first values.
- Values typed from the schema (`attributeSyntax`, `isSingleValued`): numbers, dates and
  booleans are text.
- No Get data entry in the app yet (`source.navigate {kind: activedirectory}` and the CLI work).
