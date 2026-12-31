# Authentication of `bicraft-cli serve`

Status: implemented 2026-10-26 (web stage 1, authentication lot; `docs/dev/web-deployment.md`,
decision 3 and security item 5). Code: `crates/auth` (`bicraft-auth`, L0), wired into the MCP
HTTP endpoint (`crates/mcp/src/http.rs`) and `bicraft-cli serve` (`apps/bicraft-cli/src/serve_cmd.rs`).

This note is about callers signing in to BIcraft. BIcraft signing in to a data source (OAuth
2.0 with Microsoft Entra ID, Windows authentication for SQL Server) is [sign-in.md](sign-in.md).

`bicraft-cli serve` authenticates every request once at least one mode is configured, then checks the
identity against a workspace ACL. Without any mode it keeps listening on loopback only and refuses
any other `--listen` address. Three modes, any combination:

| Mode | For | Credential |
|---|---|---|
| **OIDC / OAuth 2.1 resource server** | humans through MCP clients, workload identities | `Authorization: Bearer <JWT>` from a configured issuer |
| **Trusted identity header** | anything behind an auth proxy (oauth2-proxy, Pomerium, Authelia, Traefik forward-auth, a mesh) | a header set by the proxy, accepted only from the proxy's addresses |
| **Static API tokens** | agents and CI | `Authorization: Bearer bct_…`, stored as SHA-256 |

## What the MCP authorization spec asks, and what BIcraft does

Verified on 2026-10-26 against modelcontextprotocol.io, revision `2026-07-28` (pages
"Authorization", "Authorization Server Discovery", "Security Considerations"):

| Spec (resource server side) | BIcraft |
|---|---|
| MCP servers MUST implement Protected Resource Metadata (RFC 9728); the document MUST list at least one `authorization_servers` entry | `GET /.well-known/oauth-protected-resource/w/<id>/mcp` (path-suffixed, RFC 9728 §3) and `GET /.well-known/oauth-protected-resource` (root): `resource`, `authorization_servers` (the configured issuers with `advertise: true`), `scopes_supported`, `bearer_methods_supported: ["header"]`, `resource_name`. Served only with an OIDC issuer; public, `Access-Control-Allow-Origin: *`, the same for any well-formed workspace id (no existence oracle). |
| Servers MUST offer the metadata through `WWW-Authenticate` `resource_metadata` on 401, or at a well-known URI | both |
| Servers SHOULD send `scope` in the 401 challenge | `scope="…"` from `scopes_supported` (default: the issuers' required scopes) |
| Invalid or expired tokens MUST get 401 (OAuth 2.1 §5.3) | 401 `error="invalid_token"` with a coarse `error_description` (no token or claim value) |
| Insufficient scope SHOULD get 403 with `error="insufficient_scope"`, `scope`, `resource_metadata` | yes, all the required scopes in one challenge |
| Malformed authorization request: 400 | 400 `error="invalid_request"` |
| Servers MUST validate tokens (OAuth 2.1 §5.2) and MUST check they were issued for them as audience (RFC 8707) | signature, `iss`, `exp`/`nbf`/`iat`, `aud` ∈ {the workspace's resource URL, the public URL, configured audiences} |
| Tokens MUST travel in the `Authorization` header of every request, never in the query string | only the header is read, on every request (discovery and `tools/list` included) |
| Servers MUST NOT pass tokens through | BIcraft never forwards a token (the Databricks connector uses its own) |
| Canonical URI: accept uppercase scheme and host; no trailing slash preferred | audiences compare scheme and host case-insensitively and ignore one trailing `/` |

Client-side duties (PKCE, `resource` parameter, Client ID Metadata Documents or dynamic
registration) belong to MCP clients and authorization servers: an interactive MCP client can only
log in through an issuer that supports what the client needs (many enterprise issuers do not offer
dynamic registration; clients then use a pre-registered client id).

## Request flow

For `/w/<id>/mcp`, in order: `Host` check → route → the client address' **failed sign-in limit**
(429, "Rate limits") → **authentication** (401/403/400) → the identity's **rate limit** (429) → **ACL**
(a workspace the identity may not open answers 404 exactly like a missing one) → method, `Origin`,
body and the MCP checks of `docs/dev/web-deployment.md`. Authentication runs before anything that could
reveal whether a workspace exists.

Per request, the modes are tried as follows:

1. Trusted-header mode configured and the user header present: the TCP peer must be in a trusted
   range (else 400 `invalid_request`, the header is never ignored silently); the header gives the
   identity and `Authorization` is not read (oauth2-proxy may forward its own ID token there).
2. Else `Authorization: Bearer <token>`: a token whose SHA-256 matches a configured API token is
   that token's identity; otherwise, with OIDC issuers, a JWT is validated against the issuer its
   `iss` names, and a token that is not a JWT goes to the issuers configured for introspection
   ("Introspection" below). Another scheme (`Basic`…) counts as no credentials.
3. No credentials: 401 with the challenge.

`Authorization` and the identity headers must appear at most once (400 otherwise).

## OIDC

Per issuer:

- **Keys**: the JWKS URL comes from `jwks_uri`, else from discovery: `{issuer}/.well-known/openid-configuration`,
  then RFC 8414 `/.well-known/oauth-authorization-server{path}`; the document's `issuer` must be
  identical to the configured one (mix-up protection). Keys are cached and refetched after
  `jwks_refresh_secs` (3600). A token whose `kid` is unknown refetches the keys once (rotation),
  at most every `jwks_min_refetch_secs` (30) so random `kid`s cannot flood the issuer; an
  unreachable issuer is retried at most every 10 s. Old keys stay in use while a refresh fails.
- **Fetching**: blocking HTTPS (`ureq` + rustls/aws-lc-rs + bundled Mozilla roots and the
  [organization's own](#an-organizations-own-authority), no proxy, 10 s
  timeout, 1 MiB cap, up to 3 HTTPS-only redirects). `http://` only for loopback hosts (a local
  Keycloak, tests).
- **A private authority** (2026-12-24, G434): an issuer whose certificate the organization's own
  authority signed names that authority's certificates in `ca_file`, a PEM file relative to the
  configuration file. That issuer's requests (discovery, keys, introspection) then trust these
  authorities **and no other**, `BICRAFT_CA_FILE`'s included; the other issuers keep the bundled roots
  and that file. When its keys are on
  another host, the file holds the authority of that host too. The certificate is always checked:
  no option turns that off. A file that cannot be read or holds no certificate stops the start;
  a changed one is read at the next start. In the Helm charts: `auth.config.ca`, or
  `auth.config.caKey` with an existing Secret; the issuer then says `"ca_file": "ca.pem"`.
- **Algorithms**: RS256/384/512, PS256/384/512, ES256, ES384, EdDSA (Ed25519) by default.
  `none` is always refused (any case). HS256/384/512 only when listed in `algorithms` **and**
  `hmac_secret_file` or `hmac_secret_env` is set (32 bytes at least); listing them is never the
  default, so a public key cannot be used as an HMAC secret. A key's own `alg` and `use` are
  honoured. Tokens with `crit` or JWE headers are refused.
- **Claims**: `iss` exact; `exp` required, `nbf` and `iat` checked, with `leeway_secs` (60, at
  most 300); `aud` (string or array) must contain the workspace's resource URL
  (`<public>/w/<id>/mcp`), the public URL, or one of `audiences`; `required_scopes` against `scope`
  (RFC 9068) or `scp` (Entra ID, Okta; string or array); `required_claims` (a string claim equal
  to the value, or an array containing it; booleans compare as `true`/`false`).
- **Identity**: `subject_claim` (`sub`), `email_claim` (`email`), `groups_claim` (`groups`),
  `roles_claim` (`roles`); a claim path is the whole name first (namespaced claims such as
  `https://example.com/roles`), then a dotted path (`realm_access.roles`). `role_map` renames role
  values (`{"BIcraft.Editor": ["editor"]}`); unmapped values are kept.

Without `--public-url`, the public URL is `http://<Host>` (loopback development only); set it on
any real deployment so resource URLs, metadata URLs and audiences are the ones clients see.

### An organization's own authority

Status: implemented 2026-12-24 (G434; code `crates/env/src/authority.rs`). A company whose servers have
certificates of its own authority, or whose network opens TLS and signs it again, names that authority
once: `BICRAFT_CA_FILE`, a PEM file of one or more certificates (4 MiB at most). Every TLS client of
BIcraft then trusts them **besides** the bundled Mozilla roots: the connectors of data sources, the
sign-ins to them (`source.sign_in`), the requests to OIDC issuers, the desktop app's and
`bicraft-cli ui`'s to a server, the controller's to `--kube-api`.

- **The certificate is always checked**: no value of this variable turns that off, and a server signed
  by no authority named is refused before it is sent anything. The error then names the variable; at a
  server's start, the warning about an issuer's keys says why they could not be fetched.
- **A file that cannot be read, holds no certificate or holds one that cannot be an authority** is an
  error of every TLS connection, and stops `bicraft-cli serve` at its start. It is read when a client is
  made, so a running server keeps the authorities it started with for its issuers.
- **A narrower setting stays narrower.** A client confined to the authorities a setting of its own names
  (an issuer's `ca_file`; `BICRAFT_<SOURCE>_CA_FILE` of the connectors over HTTP, `BICRAFT_WEB_CA_FILE`
  excepted) trusts those alone. The databases' and the web's add theirs to the bundled roots and to
  this file.
- **The system's certificate store** is trusted too, and requests go through the proxy the network needs
  ([proxy.md](proxy.md)).
- **Tested** by `apps/bicraft-cli/tests/own_authority.rs`: each client connects to a server on loopback
  signed by an authority the test makes, with the variable, without it, and with another authority of
  the same name. The test lists the source files that make a client, and fails when a new one is not in
  its table or is made another way.

### Introspection (RFC 7662)

Status: implemented 2026-12-11 (code `crates/auth/src/introspect.rs`). Some issuers hand out opaque
access tokens that only they can read. An issuer with an `introspection` entry in the file asks its
introspection endpoint about each bearer token that is not a JWT (API tokens are matched first, so
they never leave the server), and, with `"jwt": true`, about its JWTs as well (below):

```json
{"oidc": [{"issuer": "https://idp.example.com", "audiences": ["bicraft"],
           "introspection": {"endpoint": "https://idp.example.com/oauth2/introspect",
                             "client_id": "bicraft-rs",
                             "client_secret_file": "/etc/bicraft/introspection-secret",
                             "cache_secs": 60}}]}
```

- The request is `POST` `token=…&token_type_hint=access_token` with HTTP Basic client
  authentication (RFC 7662 §2.1); the same fetcher as the keys (`https`, or `http` on loopback;
  10 s timeout, 1 MiB cap).
- The client secret comes from a file (`client_secret_file`, relative to the configuration file)
  or a variable (`client_secret_env`), exactly one of them; never from a flag or the file itself.
- `"active": false` answers 401 `token not active`; an endpoint that fails, answers another status
  or no `active` field answers 401 `token introspection failed`, and nothing is cached.
- An active answer is checked like a JWT's claims: `iss` (when present) equal to the issuer, `exp`
  and `nbf` with the leeway when present, `aud` against the same audiences (required), the required
  claims and scopes, then the identity claims.
- Answers are cached by the token's SHA-256 for `cache_secs` (60 by default, 300 at most, 0: no
  cache) and never past the token's `exp`; at most 4096 entries, the expired ones dropped first,
  then the oldest. A revoked token is therefore refused at most `cache_secs` later.
- An issuer with introspection still validates JWTs with its keys when it has them; without `jwt`
  its keys are not fetched at start.
- **`"jwt": true`** (2026-12-23; default `false`) asks about the issuer's JWTs too. A JWT is
  otherwise accepted until its `exp`, whatever happened to the session it came from: a person
  signed out or disabled at the provider keeps access for the life of the token. The signature
  and the times are checked first, so a forged or expired token is never sent. The claims checked,
  and the identity, are then the answer's; where the answer is silent (its members but `active` are
  optional, RFC 7662 §2.2) the token's own claims stand, and a certificate the token is bound to is
  always required. Each request then depends on the provider, at most every `cache_secs` per token.

### Certificate-bound tokens (RFC 8705)

Status: implemented 2026-12-12 behind a TLS-terminating proxy (code `crates/auth/src/binding.rs`),
and on the server's own TLS (`--tls-cert`, `--tls-key`, `--tls-client-ca`; branch
`feat/serve-tls`, code `crates/http/src/tls.rs`), with revocation lists for client certificates
(`--tls-client-crl`, branch `feat/serve-client-crl`) and client certificates required at the
handshake (`--tls-require-client-cert`, branch `feat/serve-require-client-cert`). Sources: RFC 8705 §3 (the `cnf` claim's
`x5t#S256` member, §3.1 its value), RFC 7800 (`cnf`), RFC 8446 and RFC 5246 (TLS 1.3 and 1.2,
through rustls), RFC 5280 §5 (certificate revocation lists).

An access token bound to a client certificate carries `"cnf": {"x5t#S256": "<thumbprint>"}`: the
SHA-256 of the certificate's DER bytes, base64url without padding. Such a token, a JWT or an
introspection answer alike, is accepted only on a request whose client certificate has that
thumbprint; anything else answers 401 `invalid_token`:

| Request | Answer |
|---|---|
| bound token, the matching certificate | accepted |
| bound token, another certificate | 401 `token bound to another client certificate` |
| bound token, no certificate (or the header from an untrusted address) | 401 `token needs a client certificate` |
| `cnf` without a usable `x5t#S256` (DPoP's `jkt`, a `jwk`, a malformed value) | 401 `unsupported token confirmation method`: a binding BIcraft cannot check is never ignored |
| token without `cnf` | as before; 401 `token not bound to a client certificate` with `--require-bound-tokens` |

The binding is checked after the signature, times, audience and required claims, before the
scopes, on every use (a cached introspection answer included).

**Where the certificate comes from, behind a proxy.** When TLS ends at the ingress, the proxy
that verified the client's certificate names it in a header: **`X-Client-Cert-S256`** by default
(`--proxy-cert-header H`, or `cert_header` in the file's `proxy` section; an empty value or `null`
turns it off). The value is the thumbprint as base64url (43 characters, the form of `x5t#S256`) or
as hex (64 digits, either case, `:` separators allowed: the SHA-256 fingerprint form proxies
commonly give). An empty value means no certificate. The header follows the trusted-header rules
below: it is read only when the TCP peer is a `--trusted-proxy` address; from any other address it
is **ignored**, so a bound token finds no certificate and is refused. A malformed value from a
trusted proxy answers 400 `invalid_request`. The proxy must remove the header from client requests
and set it only for a verified client certificate.

**Where the certificate comes from, on the server's own TLS.** With `--tls-cert FILE` and
`--tls-key FILE` (PEM: the certificate chain, leaf first, and its PKCS#8, PKCS#1 or SEC1 key),
`bicraft-cli serve` speaks TLS 1.2 and 1.3 on its port (rustls with the aws-lc-rs provider) and plain
HTTP there is refused. `--tls-client-ca FILE` (a PEM bundle of CA certificates) makes the server
ask each client for a certificate during the handshake; one the client presents must chain to
those CAs (rustls' WebPKI client verifier: signature, validity dates, the `clientAuth` key usage),
else the handshake fails. **A client certificate stays optional** unless
`--tls-require-client-cert` asks for one ("Required client certificates"), even with
`--require-bound-tokens`: API tokens, the trusted identity header and unbound OIDC tokens need
none, and a browser opening the viewer would be asked for one it does not have. A bound token
from a client that presented none is refused like any bound token without its certificate. The
thumbprint is the SHA-256 of the leaf certificate the handshake verified; on a TLS connection the
certificate header is **ignored**, from any address (no proxy terminates TLS in front of a server
that does it itself). The server refuses to start on an unreadable file, a file holding no
certificate or no key, or a key that does not match the certificate, and names the file. Each
handshake runs on its connection's own thread with a 10-second deadline, so a client that stalls
it holds only its own connection slot.

**Cryptography and algorithms** (every TLS connection, served or made: `--tls-cert`, the HTTPS
clients and the database connectors). The provider is AWS-LC through `aws-lc-rs`, the only one in
the build (`bicraft_http::install_crypto_provider`; a test in `crates/http/tests/tls_provider.rs`
and `deny.toml` keep a second one out). TLS 1.2 and 1.3, with the AES-GCM and ChaCha20-Poly1305
suites with forward secrecy (ECDHE in TLS 1.2). Key exchange, in order of preference: the
post-quantum hybrid X25519MLKEM768, then secp384r1, X25519 and secp256r1. Certificate signatures:
RSA (2048 to 8192 bits), ECDSA P-256, P-384 and P-521, Ed25519, ML-DSA.

What a proxy or an old server can notice: a TLS 1.3 ClientHello carries the hybrid key share and
is about 1.2 kB larger than a classical one, so it can span two TCP segments; a middlebox or a server that reads the hello in a single packet, or refuses a long one,
resets or times out the handshake. A server that prefers the client's order may pick secp384r1
where it picked X25519 before, and one that wants a group the client sent no key for asks again
(one more round trip).

**Revoked client certificates.** `--tls-client-crl FILE` (repeatable; needs `--tls-client-ca`, the
server refuses to start otherwise) gives the certificate revocation lists (RFC 5280) the client
certificates are checked against: a file holds one DER list, or PEM `X509 CRL` sections (one or
more). A client certificate a list revokes fails the handshake, as one that does not chain to the
CAs does; a client presenting no certificate is still let in, as without lists. BIcraft keeps
rustls' default revocation policy (its WebPKI client verifier) and does not change it:

- every certificate of the chain built to the CA is checked, the CA itself excepted (with an
  intermediate CA, the list of the CA above it must cover it too);
- a certificate whose status no list can tell (no list from its issuer) **fails the handshake**:
  with several CAs in `--tls-client-ca`, give a list for each, else their clients are refused; so
  does one whose issuer's list has a bad signature, or whose issuer has a key usage without
  `cRLSign`;
- a list past its `nextUpdate` date **is still used**: an expired list is not an error, so a CA
  that stops publishing leaves the last list in force. Publishing new lists on time is the CA's
  job; the server only reads the file.

The server refuses to start on an unreadable list, a PEM file without a `X509 CRL` section or a
list rustls cannot read, and names the file; a list is at most 16 MiB.

**Client certificates checked by OCSP.** `--tls-client-ocsp MODE` (needs `--tls-client-ca`; the
server refuses to start otherwise, and on a mode other than `off`, `prefer` or `require`) also asks
the CA's OCSP responder (RFC 6960) about each client certificate, during the handshake:

- the responder asked is the first `http://` URI of the certificate's Authority Information Access
  extension (`id-ad-ocsp`): one request, a POST with a SHA-1 CertID and a random nonce; an
  `https://` responder, or a certificate naming none, gives no answer. The URI is read only after
  the chain is verified, so it comes from a certificate the CA signed;
- the answer counts only when it is a successful basic response; signed by the issuer, or by a
  responder certificate the issuer signed with the `id-kp-OCSPSigning` usage and valid now (its own
  revocation is not checked, as RFC 6960 allows); about this certificate (its CertID: SHA-1, -256,
  -384 or -512); with a `thisUpdate` not in the future and a `nextUpdate` not past (five minutes of
  clock skew allowed); and with the request's nonce when it carries one (a responder that sends no
  nonce, as pre-signed answers do, is accepted). Signatures: ECDSA P-256 or P-384, RSA PKCS#1
  v1.5 (2048 to 8192 bits) or Ed25519, verified with aws-lc-rs;
- `good` lets the client in; `revoked` and `unknown` fail the handshake, in both modes;
- with no answer that counts (no responder, a network error, a timeout, an HTTP error, a bad
  signature, an expired or garbled answer), `prefer` lets the revocation lists decide as without
  OCSP (with no list, the client is let in) and `require` fails the handshake.

The check runs **inside the handshake** (the client certificate verifier), on the connection's own
thread, rather than after it before the first request: a refused certificate fails the handshake as
one a list revokes does, on the MCP port, the viewer and the metrics port alike, and a slow
responder holds only the connection it checks. The chain is verified first, with the revocation
lists: a certificate a list revokes is refused whatever OCSP says; with an answer that counts, a
certificate of the chain no list covers is not refused (OCSP gave the end-entity's status). Only
the end-entity certificate is asked about; intermediate CAs are checked by the lists alone.

Bounds: the whole ask (connection, request, answer) has 5 seconds, the name lookup aside (the
system resolver's own timeout; a responder named by IP address needs none); the answer is at most 64 KiB
(`Content-Length`, chunked, or read to the end); at most 4 certificates and 64 single responses of
an answer are looked at. Answers are cached per certificate until their `nextUpdate`, **at most an
hour** (five minutes without one), so a revocation published by the responder reaches the server
within the hour; a failed ask is remembered 10 seconds, so a responder that is down costs one
timeout per certificate in that time, not one per handshake. The cache holds 4096 certificates and
survives the certificate reloads. Not supported: stapled answers from the client (TLS has no such
message for client certificates), OCSP over HTTPS, GET requests, and checking the intermediate CAs
by OCSP. The reason a certificate was refused is not logged yet.

**Required client certificates.** `--tls-require-client-cert` (needs `--tls-client-ca`; the server
refuses to start otherwise) makes a client certificate mandatory on the server's port: a client
that presents none fails the handshake, as one whose certificate does not chain to the CAs or a
revocation list revokes already does. Every request then comes from a client holding a certificate
the CA issued, before any authentication runs; API tokens, OIDC tokens and the ACL still apply on
top. A browser opening the viewer needs a client certificate installed too. The certificate renewal
below keeps it required: new files change the certificate, CAs and lists, not whether a certificate
is needed.

The probes `/healthz` and `/readyz` are answered on the server's port, where a client certificate
is then required, and **also on the metrics listener** (`--metrics-listen`), which never requires
one: Kubernetes probes present no client certificate, so with this flag they go to the metrics port
(plain HTTP, or HTTPS with `--metrics-tls`, where a client certificate stays optional and one
presented is still verified). The probes carry no model data and need no authentication on either
port. The server starts without `--metrics-listen` too (outside Kubernetes, a probe may present a
certificate); its start line says where the probes answer without a certificate.

**Certificate renewal without a restart.** The server checks the `--tls-cert`, `--tls-key`,
`--tls-client-ca` and `--tls-client-crl` files on the same cadence as the API tokens files (every 5 s, by the SHA-256 of
their contents) and, when they changed, builds a new TLS configuration: new connections get the new
certificate, connections already open keep the one of their handshake. The log says
`TLS certificate files changed`. A new set that is unreadable, holds no certificate or no key, or
whose key does not match the certificate, or a revocation list that cannot be read, changes nothing: the previous certificate stays and the
log says why once, until the files change again (a renewal that replaces the certificate before
the key may log a mismatch, then apply at the next check). A CA's new revocation list thus applies
to new connections within 5 s, without a restart; open connections are not checked again. In
Kubernetes, a `Secret` mounted as a
volume (not with `subPath`) is updated in place by the kubelet, so a cert-manager renewal or an
edit of the `Secret` applies without restarting the pod.

**TLS on the metrics port.** `--metrics-tls` (with `--tls-cert`, `--tls-key` and
`--metrics-listen`; the server refuses to start otherwise) makes the metrics listener speak the
same TLS as the server's own port: the same acceptor, so the same certificate, the same client
certificates asked for (always optional there, even with `--tls-require-client-cert`), and the
same renewal without a restart. Plain HTTP is then refused on the
metrics port. Without it (the default) the metrics port stays plain HTTP, being cluster-internal
and restricted by the NetworkPolicy ([kubernetes.md](kubernetes.md), "Observability"); it never has
authentication either way.

**`--require-bound-tokens`** (`"require_bound_tokens": true`) refuses OIDC access tokens without
`cnf`. It applies to OIDC tokens only: API tokens are the server's own secrets and cannot carry a
binding, and the trusted identity header carries no token. It needs an OIDC issuer and a source
of certificates: `--tls-client-ca`, or a certificate header (`--trusted-proxy`, header not turned
off); the server refuses to start otherwise.

The viewer's browser login ("The viewer in a browser") checks the binding when the login is made;
the cookie it then sets is not itself bound to the certificate.

In Kubernetes these flags are values of the `bicraft` chart, off by default: `tls.secretName` (a
`kubernetes.io/tls` Secret), `tls.clientCa`, `tls.clientCrl`, `tls.requireClientCert` (which moves
both probes to the metrics port), `auth.trustedProxy.certHeader` and
`auth.requireBoundTokens`; the controller chart has the last two ([kubernetes.md](kubernetes.md),
"Values reference").

## Trusted identity header

`proxy.trusted` lists the proxy addresses or CIDR ranges (`10.0.0.0/8`, `fd00::/8`, one address).
They are compared with the **TCP peer address** (IPv4-mapped IPv6 peers compare as IPv4), never
with `X-Forwarded-For`. Header names are configurable (defaults: oauth2-proxy's
`X-Forwarded-User`, `X-Forwarded-Email`, `X-Forwarded-Groups`, groups separated by `,`).

The proxy must **remove** these headers from client requests before setting its own, and the
network must make the proxy the only way in (a `NetworkPolicy` allowing ingress to the BIcraft pod
from the proxy pods only). A header from any other address is refused with 400.

## API tokens

```sh
bicraft-cli serve token create --name ci --role agent
# token: bct_…            (stdout, shown once: give it to the agent)
# entry: {"name":"ci","sha256":"…","roles":["agent"],"groups":[]}
```

Put the entries in a tokens file and pass it with `--api-tokens FILE` or `BICRAFT_API_TOKENS_FILE`
(in Kubernetes: a `Secret` mounted as a file):

```json
{"tokens": [
  {"name": "ci", "sha256": "5d41…", "roles": ["agent"]},
  {"name": "nightly-refresh", "sha256": "7c2a…", "groups": ["bi-team"]}
]}
```

A token generated elsewhere (a secret manager) is hashed with
`printf %s "$TOKEN" | bicraft-cli serve token hash --name ci`; it must have at least 32 characters.

**Why SHA-256 and not argon2.** A salted slow hash protects *passwords*, which are guessable. A
token is 256 random bits from the OS generator: no hash makes brute force feasible, so SHA-256
loses nothing, and every request stays cheap (a slow hash per request would let anyone burn the
server's CPU). The presented token is hashed and compared with every stored hash with a
constant-time comparison that never stops at the first match. Tokens are identities in the ACL as
`token:<name>`, and their `roles` and `groups` match `role:` and `group:` grants. Rotation: add the
new entry, switch the agent, remove the old entry.

**Reloading.** The server checks the tokens file every 5 s (its path, size and SHA-256) and applies
a changed file without a restart: the log says `API tokens file changed: N API token(s) now`. A file
that does not parse, or holds a bad entry, changes nothing: the previous tokens stay and the log
says why once, until the file changes again. The tokens given in the configuration file itself stay
as they are. In Kubernetes, a `Secret` mounted as a volume (not with `subPath`) is updated in place
by the kubelet, so a rotation is an edit of the `Secret`. Polling rather than `SIGHUP`, because
`SIGHUP` already drains the server and works the same on every platform.

## Workspace ACL

Grants map a subject to workspaces. No matching grant: the workspace is closed (404, like a
missing one). At least one grant is required once a mode is configured (`serve` refuses to start
otherwise).

| Subject | Matches |
|---|---|
| `*` | any authenticated identity |
| `user:<subject>` | the OIDC subject claim or the proxy's user header (never a token) |
| `email:<address>` | the e-mail (ASCII case-insensitive) |
| `group:<name>` | an OIDC groups value, a proxy group, a token's group |
| `role:<name>` | a (mapped) OIDC role, a token's role |
| `token:<name>` | one API token |
| `issuer:<url>` | every identity from one OIDC issuer |

Flags and variables: `--grant 'group:bi-team=*'`, `--grant 'email:ana@example.com=sales,hr'`
(the last `=` separates, so LDAP group names with `=` work); `BICRAFT_AUTH_GRANTS` holds grants
separated by `;` or spaces. In the file: `{"subject": "group:bi-team", "workspaces": "*",
"access": "editor"}`.

Reader grants have the same form: `--reader-grant 'group:bi-viewers=*'`,
`BICRAFT_AUTH_READER_GRANTS`, or `"access": "reader"` in the file (`"editor"` is the default).
Owner grants too: `--owner-grant`, `BICRAFT_AUTH_OWNER_GRANTS`, `"access": "owner"`. A reader
grant may also name the model's roles its readers see the data through: `"model_roles": ["West"]`
in the file, `--reader-grant 'group:west=sales:West'` on the command line ("Model roles" below).

## Roles

Status: implemented 2026-10-27 (web stage 2, "ACL and roles"); `owner` added 2026-12-11. Three
access levels:

| Level | MCP endpoint | File routes | Viewer |
|---|---|---|---|
| `owner` | as `editor` | as `editor` | as `editor`, and may end **every** browser login of the workspace (`POST …/view/api/logout` with `{"all": true}`, "Signing out" below): after a leaver is taken out of the grants, or a login link went to the wrong person |
| `editor` | every command server mode allows | `GET`, `HEAD`, `PUT`, `POST` (zip), `DELETE` | its MCP session |
| `reader` | read-only commands only (below) | `GET` and `HEAD` only; the others answer 403 | saved files |

**Precedence.** An identity's access on a workspace is the **highest** level among all the grants
that match it, whatever their kind (`user:`, `group:`, `role:`, `token:`…), their source (file,
variable, flag) or their order. There are no deny rules: someone in a reader group and in an editor
group is an editor; to make someone a reader only, take them out of every editor grant. No matching
grant: the workspace is closed (404). The levels are ordered (`bicraft_auth::Access`): an owner
grant beats an editor grant. Grants still come from the server's configuration only (there is no
route that edits them), so an owner manages the workspace's sessions, not its ACL. Behind the
controller's gateway an owner is an editor (the gateway hands the workspace pod editor or reader
only).

**What a reader may run comes from the commands themselves.** Each engine command declares an
`effect` in its row of the command table (`bicraft_engine::Effect`, on its `ServerPolicy`), and
the default is `Mutating`, so a new command is never readable by accident.
`crates/engine/tests/commands/roles_tests.rs` lists every registered command with its expected class, and
fails when a command is added without being classified there.

| Effect | Commands | Reader |
|---|---|---|
| read-only | `file.inspect`, `model.summary`, `model.get`, `table.get`, `column.get`, `measure.get`, `relationship.list`, `translation.list`, `model.validate`, `model.analyze`, `model.storage_stats`, `dax.validate`, `dax.validate_query`, `m.validate`, `m.complete`, `m.signature`, `m.hover`, `dax.evaluate`, `report.summary`, `report.validate`, `report.check`, `report.extract`, `report_measure.list`, `report.custom_visuals`, `visual.props`, `visual.options`, `theme.get` | allowed |
| read-only, about the session | `edit.history`, `recovery.list`, `view.interactions`: what the session's editors did, have to recover or have selected | refused over MCP HTTP, and not listed (2026-12-23): a reader reads the session the editors work in |
| read-only, on the session's queries | `dax.cancel` | stops the reader's own queries only (2026-12-23); an editor's stops the session's. Refused as a step of a `batch` |
| read-only unless a writing parameter is given | `report.render` (`out`), `report.export_pdf` and `visual.export_data` (`out`: without it the file comes back in the answer; server-mode.md "Exports from the viewer"), `dax.memory` (`budget`, `query_budget`), `dax.aggregations` (`enabled`, `build`), `m.format` (`apply`) | allowed without them; a run that names one (even as `null`) is refused |
| opens | `file.open` | over MCP HTTP: private to the reader (below), never on the editor session; the engine's own check (allowed only on a session without unsaved changes) still guards any other front end |
| mutating (default) | every other command: model, report, page and visual edits, `file.save`/`save_as`/`convert`/`set_cache_abf`, `project.new`, `model.new`, `model.export_vpax` and `theme.export` (they write a file), `report.print`, `model.refresh` (network, data snapshot), `view.interact` and `view.set_*` (the shared session's view state), the Performance analyzer's `perf.*` (the shared session's recording; `perf.refresh` evaluates afresh), `dax.clear_cache`, `edit.undo`/`redo` | refused |

A read-only command reads files only under the workspace (rule files, `cache_abf`, fonts), which a
reader may download anyway.

**Readers read saved files** (since 2026-10-28, branch `feat/viewer`; code
`crates/mcp/src/http/readview.rs`). A workspace has one editor session (the editors' MCP calls,
unsaved edits included). A reader's calls never run on those edits:

- while the editor session is clean (nothing unsaved, the DAX query and TMDL script tabs included),
  has the reader's file open and no document view saved it or refreshed its rows since, the reader's
  call runs on it, under its read lock (since `feat/concurrency`, beside other reads, up to
  `--max-concurrent-reads`; an editor's command waits until the reads are over, so the check and
  the read cannot be split by an edit). No extra memory in the common case;
- while `model.refresh` runs on the editor session, the call runs on the copy below at once: readers
  keep the last good data and its date however long a source takes (G518);
- otherwise the call runs on a **read-only copy** of the saved file, opened from disk and shared by
  every reader of that file (one copy per file, `--viewer-copies` at most, default 1). Its memory
  counts against `BICRAFT_MEMORY_LIMIT` like any session's. Past the cap, when every copy is in
  use, the answer is a retryable 503 (`WORKSPACE_BUSY`, `Retry-After: 2`), never the dirty editor
  session. A copy is reloaded when its file changed: every save, upload or deletion through the
  server makes copies stale, and each read compares the file's fingerprint (paths, sizes,
  modification times and, on Unix, inode numbers of the files that make up the model, the project's
  item folders and the stored-data file) with the one the copy was loaded from. Unused copies go
  after 10 minutes, and as soon as the clean editor session serves the same file;
- **a reader's `file.open` is private**: it names the file this reader (this identity: mode,
  issuer and subject) reads from now on and answers `{path, private: true, session, summary}`. It
  never touches the editor session, so it can neither discard an editor's unsaved edits nor drop
  the editor's undo history. Without a `file.open` of their own, readers read the file the workspace
  has open (its saved state; nothing saved: an empty session). A `batch` holding a reader's
  `file.open` is refused (the open runs as a call of its own).

Each copy is its own session with its own preview cache, and the editor session's cached results
are keyed by a hash of the model they were computed on, so a reader never gets a value computed on
an unsaved state or on an older saved state. After an idle close the next call (a reader's too)
reopens the file the session had open; after a restart nothing is open and readers follow whatever
an editor opens, or open a file themselves.

Over MCP HTTP:

- `tools/list` leaves out the convenience tools whose command a reader may never run
  (`add_measure`, `save`, `new_model`, `refresh_model`…); `list_commands`, `run_command` and
  `batch` stay, and `list_commands` lists only the commands a reader may run (like server-denied
  commands, which nobody sees).
- A refused call is a tool error (`isError: true`, `structuredContent.error`), the shape a
  server-denied command already has: ``"`file.save` is not available to a reader of this
  workspace: …"``.
- A `batch` with one refused step runs nothing: the answer is the failed-batch shape with
  `failed_index`, `failed_command`, `rolled_back: false` and empty `results`.
- A server without authentication (loopback only) serves every caller as an editor.

## Model roles

Status: implemented 2026-12-12 (G65; code `crates/auth/src/acl.rs`, `crates/engine/src/call_scope.rs`,
`crates/engine/src/preview_rls.rs`, `crates/mcp/src/http.rs`, `crates/mcp/src/http/viewer.rs`). A
reader grant can name roles of the semantic model, as a published model applies row-level security
to its viewers. In the configuration file:

```json
{"acl": [
  {"subject": "group:sales-west", "workspaces": ["sales"], "access": "reader", "model_roles": ["West"]},
  {"subject": "email:ana@example.com", "workspaces": ["sales"], "access": "reader", "model_roles": ["West", "North"]},
  {"subject": "group:bi-team", "workspaces": "*", "access": "editor"}
]}
```

On the command line and in the variables (2026-12-22), after the workspaces and a `:`, the names
separated by commas:

```sh needs-server
bicraft-cli serve --root /srv/ws --api-tokens tokens.json \
  --reader-grant 'group:sales-west=sales:West' --reader-grant 'email:ana@example.com=sales:West,North'
BICRAFT_AUTH_READER_GRANTS='group:sales-west=sales:West;group:north=sales:North%20West'
```

In a name, a space is `%20`, a comma `%2C`, a semicolon `%3B`, an equals sign `%3D` and a percent
sign `%25`. No workspace id holds a `:`, so a grant without roles reads as it always did. An empty
name, an empty list after the `:` or a broken escape stops the start; it never gives a grant
without roles.

- **Who.** `model_roles` (1 to 64 names, matched to the model's roles ignoring case) is accepted on
  reader grants only: a grant with `"access": "editor"` or `"owner"` and `model_roles` stops the
  start, because an editor can change the model's roles, so they would not hold. An identity whose
  highest access is editor or owner is never held by roles, whatever reader grants also match it
  (as workspace members are not, in a published model). The same holds for the flags and
  variables: `--grant` and `--owner-grant` refuse roles.
- **Behind the workspace controller (2026-12-22).** The controller's own grants (`auth.readerGrants`,
  or its configuration file with `custom_data`) name roles in the same way; its gateway computes a
  reader's roles, user name and custom data for each request and hands them to the workspace's pod,
  which applies them as below ([kubernetes.md](kubernetes.md#the-gateway)). A workspace's own
  `spec.readers` names roles too, since 2026-12-23: an entry is a subject, or `{subject, modelRoles,
  customData?}` ([kubernetes.md](kubernetes.md#the-resource)); an entry without roles lifts none
  another grant names.
- **Which roles.** A reader's roles are those of every matching grant, united (a viewer in several
  roles sees what any of them keeps). A matching grant without `model_roles` adds none and never
  lifts the roles another grant names: a reader matched by `*` without roles and by a group with
  roles is held by the group's roles. So a reader matched by `=sales:West` and `=sales:North` sees
  the rows of both, and one matched by `=sales:West` and `=sales` only West's.
- **What they hold for.** Every evaluation the reader causes reads the data through the roles'
  row filters and object security, as View as does (`view-snapshot.md`, "View as"): the viewer's
  visuals, slicers and cards, its exports (Export data, Export to PDF), and over MCP
  `dax.evaluate`, `table.rows`, `visual.records` and `visual.export_data`. They fail closed (the start does not know the
  models, so a role is checked when a report is read): a role the model does not have, an error in a role's filter, or roles the engine refuses show nothing.
  The report opens without its pages and its model roles banner says why nothing is shown; an MCP call
  answers with the error (2026-12-24, G484: each visual used to say it). The server's log names the roles
  (event `model_roles`) when a file is opened, for what the model alone tells (a role it lacks, a filter that
  does not parse, security the engine refuses), and when a reader opens a report whose filter fails on the
  data.
- **What it does not tell.** Over MCP, `dax.evaluate` and `table.rows` answer these readers without `elapsed_ms` nor
  the times of a `detail`: a first query reads every row to find the reader's, so its time would size the others. A
  limit is counted on the rows the reader sees, and a column that cannot be read says so without its size.
- **What is refused.** Over MCP such a reader may run only those commands, `file.open` (its
  answer then has no `summary`, whose counts are the stored rows') and `list_commands`; every other
  tool or command could read rows, counts or the model's metadata outside the roles, so it is a
  tool error naming the allowed commands. The file routes answer 403 (the files hold every row),
  and the viewer's snapshot offers no download (`source.download.path` is null, with the reason).
- **The user.** `USERPRINCIPALNAME()` and `USERNAME()` return the signed-in identity's e-mail when
  it has one (the OIDC `email` claim, the proxy's e-mail header), else its subject (the OIDC `sub`,
  the proxy's user header, the API token's name), so a role filter such as
  `[Email] = USERPRINCIPALNAME()` keeps each reader's own rows. For a caller without
  model roles or View as, `USERPRINCIPALNAME()` still has no signed-in user (unsupported).
- **Custom data (2026-12-22).** `CUSTOMDATA()` returns the text the reader's grant gives, in the
  configuration file only, beside `model_roles`: `{"subject": "group:tenant-7", "workspaces":
  ["sales"], "access": "reader", "model_roles": ["Tenant"], "custom_data": "tenant-7"}`, so one role
  filter such as `[Tenant] = CUSTOMDATA()` serves many groups. It is 1 to 1024 characters without a
  control character, and needs `model_roles`. Without one it is blank, as Microsoft Learn
  ("CUSTOMDATA") says of a connection that defines none. Two matching grants that give the same text,
  or one that gives a text and one that gives none, give that text; two that give different texts
  leave no right answer, so the reader's requests on that workspace get 403, naming neither. An
  embed token carries its own ([embedding.md](embedding.md)).
- **View as only narrows.** A reader with roles may choose View as with some of its own roles,
  never another role and never another user (refused, the view unchanged); stopping View as goes
  back to the reader's roles, never to the data as stored.
- **Per caller.** Each request applies its caller's roles on the thread that runs it
  (`bicraft_engine::served_roles`); the evaluations run on a secured state that holds only the rows
  its roles keep. Callers share one, and the answers computed on it, when it holds the same rows for them
  (2026-12-24, `crates/engine/src/preview_rls.rs`): those with the same roles, and, when a role's filter
  reads who the caller is (`USERPRINCIPALNAME()`, `USERNAME()`, `CUSTOMDATA()`), those with the same roles for
  whom it keeps exactly the same rows, compared one by one. An evaluation that reads the caller's name or
  text answers that caller alone, and the shared state it ran on is dropped; a model with a measure that
  reads them keeps a state for each caller. Tests:
  `readers_with_the_same_roles_share_a_state_until_one_reads_who_they_are`,
  `users_a_filter_keeps_the_same_rows_for_share_a_state`,
  `a_visuals_answer_is_shared_under_the_same_roles_only`. How fast an answer comes can tell a reader that
  someone with the same rows asked the same before; nothing tells who. A session keeps up to 32 states (8 before), so
  readers with different roles taking turns build none again; together they hold at most a quarter of the session's memory budget when there is
  one (their filtered copies of the secured columns and their own caches), the least recently
  used going first, and any model or data change (an edit, an undo, a refresh) builds them
  again. `dax.memory` reports them under `secured` (`states`, `bytes`, `builds`, `evictions`), and
  the server's `/metrics` sums them over its sessions (`bicraft_secured_states`,
  `bicraft_secured_state_bytes`, `bicraft_secured_state_builds_total`,
  `bicraft_secured_state_evictions_total`) and, with `--metrics-workspace-label`, per workspace
  (`bicraft_workspace_secured_states`, `bicraft_workspace_secured_state_bytes`; docs/dev/kubernetes.md
  "Observability").
  The viewer's kept snapshots are keyed by the roles, the user and the custom data too, and the
  paused-report memory of what visuals last showed (shared by a session's callers) is neither read
  nor written under roles. The viewer's snapshot names the reader's roles in `view.model_roles`.
- **The banner (2026-12-13).** The browser app (`…/view/app/`, desktop app too) and the HTML
  viewer page show such a reader a banner over the report, with a lock icon and the words "Model
  roles applied by the server: N. The report shows only what they allow; they cannot be turned
  off." (French in the app's catalogue). It gives the count, not the names: the reader's model
  part lists no role (below), so the banner names none either; the names stay in
  `view.model_roles`, the reader's own grant. Nothing on it lifts the roles (View as there only
  narrows). It is announced once through a polite live region (the app's status bar, the page's
  own `role="status"` banner, filled only when the count changes) and takes the keyboard focus.
  An editor's or owner's view has none; the editor's own View as banner is unchanged.
- **What they see of the model.** The snapshot's model part and the DAX `INFO` functions list
  only what the roles may see (`crates/engine/src/role_metadata.rs`): no table or column hidden by
  their object-level security (hidden when every role of the reader hides it, a role that hides a table hiding
  its columns), and nothing
  computed from one, directly or through another such object. Microsoft Learn ("Object-level
  security", Restrictions) restricts the measures, KPIs and detail rows expressions that
  reference a secured object; it is silent on calculated columns, calculated tables, calculation
  items, format string expressions and user-defined functions, so BIcraft applies the same rule
  to the objects whose values or text come from the hidden one:
  - **removed:** the measures, calculated columns, calculated tables, calculation items and
    user-defined functions whose expression reads a hidden object (a measure calling such a
    function included); a query reading a derived calculated column fails as for the secured
    column, whether the data holds it or not (`role_metadata::derived_data`);
  - **expression removed, object kept:** a kept measure's KPI, detail rows and format string
    expression, a kept table's default detail rows expression, a kept calculation group's
    selection expressions and an item's format string expression, when they read a hidden object;
  - **also gone:** the relationships, hierarchies, sort-by columns and perspective members naming
    a hidden object, the translations (captions, descriptions, display folders) of every object
    no longer listed, the linguistic metadata (Learn: Q&A is not supported on a model with
    object-level security), and every role (names, row filters, object security);
  - **query text (2026-12-23):** under the server's roles a reader gets the names of the queries,
    parameters and partitions, never their text (M, or a calculated table's DAX), nor the values a
    data group lists: row filters apply to a table's rows, not to the text that makes them;
  - **M text and annotations under an author's View as**, where the text otherwise stays: the shared
    expressions (queries, parameters) and the M text of a
    kept table's partitions (the partition stays, `INFO.PARTITIONS` shows no query text) that
    refer to a hidden object, read through BIcraft's M parser (2026-12-13): a comment naming a
    hidden table or column as a whole word, in any query (comments are the author's free text,
    usually about that object); a hidden table read as a query (`Secret`, `#"Secret"`) or named
    as a whole word in a text literal (`"select … from dbo.Secret"`); and a hidden column of
    table `T`, in the M of the queries linked to `T` (its own partitions, the queries it reads,
    the queries reading it), as a field (`[Email]`, `x[[Email]]`, `[Email = …]`,
    `type [Email = text]`), a step or a function parameter of its name (there it almost always
    carries the column) or a whole word in a text literal (`{"Email"}`, native SQL text). A step
    named like a hidden table stays, and so does a hidden column's name in queries not linked to
    its table (another table's field or step), and a comment naming nothing hidden. M the parser
    cannot settle keeps the whole-word rule (the name as a whole word, ignoring case, even for a
    kept object): text that does not parse, text reading queries dynamically (`#shared`,
    `#sections`, `Expression.Evaluate`), and partitions that are not M. The annotations whose
    name or value names a hidden table or column go by the whole-word rule too (they are neither
    DAX nor M);
  - **calculated tables:** one computed from a hidden object keeps its rows as stored, so the
    roles hide it from the data as well: a query reading it fails as for the hidden table.

  An expression that does not parse counts as reading a hidden object when its text names one.
  The snapshot also leaves out the model validation and the saved DAX query and TMDL script tabs,
  which name every object. When the roles cannot be applied (a role the model lacks, row-level
  and object-level security from different roles), the model part lists no table, function or
  culture.
- **What they see of the report.** A visual whose field, query or formatting names a hidden or
  removed object keeps its place and type and shows the error of a field that cannot be found
  ("View as: cannot find a field this visual uses (object-level security)", as Learn describes
  for Power BI), with no field, title, filter or formatting sent. Report, page and visual filters
  naming one are left out of the Filters pane's cards; the server still evaluates them (they stay
  in the report), so a visual one applies to reads the hidden column and shows the error, never
  the rows unfiltered. When the roles cannot be applied, every visual with fields shows the
  roles' reason and no filter card is sent. Under the server's roles an object-level security
  error names no object ("cannot find a table or column this needs"), so a measure's error does
  not tell what it reads; under View as alone it still names it.
- **Values the author wrote in the report (2026-12-24, G566).** The roles filter the model's rows, not the
  report's text, and an author writes values of rows into it: a filter's items, a picked slicer item,
  excluded points, a member's colour, expanded members, a bookmark's selection. Under the server's roles
  a value of a column whose rows they restrict, that no row they keep holds, is replaced by "(a value you
  cannot see)" (in the interface's language) in the filter cards, slicers, formats, expansions, the state an
  action answers, the filters handed to another report, and an export's "Applied filters". The same words
  stand for a value no row holds, so they do not say that a hidden row exists. The filters still apply as
  written; a filter the reader changes sends the phrase back harmlessly. A bound on a number or a date
  (`>= 100`) is the author's rule and stays, and so does text typed as such: titles, text boxes, the names
  of pages, bookmarks and groups, and a condition on a measure (`crates/engine/src/role_values.rs`).
  A filter on a hidden column is not handed to another report at all (2026-12-31, G1080).
- **A blank item can tell that a hidden row exists (G606).** When some sale has no store, a list of the stores has a blank item, also
  for a reader whose roles hide that sale. Microsoft's engine does so too, and no value of the hidden row is told: kept as it is.
- **Errors (2026-12-24, G566).** When a role's row filter fails, the reader reads that the filters of its
  roles cannot be applied, never why: the reason quoted the row the filter failed on. The author sees it
  with View as. A query or `table.rows` that names a hidden table, column or measure gets the answer of a
  name the model does not have, and so does nothing to say that it exists. A query may define a column, a measure
  or a table under such a name, as if it were free (2026-12-29, G1080), and See records names no hidden column.
- **Aggregation tables (2026-12-24, G566).** A user-defined aggregation table holds sums over every row of its
  detail table, which a role's filter does not reach. The server's roles hide it as object security does: no
  query or visual of the reader reads it, and what is computed from it goes too (Microsoft Learn,
  "User-defined aggregations", has it closed to users with read-only access).
- **DirectQuery tables (2026-12-24, G566; 2026-12-29, G1116).** Under roles, View as included, a DirectQuery table is
  read with the roles' own condition, then filtered by the roles here as a table read whole is: what the source
  sends is a first cut, never the guard ([model-objects.md](../formats/model-objects.md#the-roles-condition-at-the-source-2026-12-29)).
  What a caller gives (`CUSTOMDATA()`, the user name) is a value in the statement, quoted or bound by the
  connector, never text put into it. Since G1152 a visual is asked of the source as groups where the roles' filters can be
  written whole ([how](../formats/model-objects.md#groups-under-a-role-2026-12-29)): **there the condition in the statement is the guard**, as a sum
  cannot be filtered afterwards; anywhere else the rows come and are filtered here.
  Rows read under a condition are kept apart by that condition, and never shared with a caller kept other rows. A
  reader's answer names the table read, not how many rows the source gave, the statement, nor the parts of
  the filters that stayed here; View as shows them.
- **What the roles do not filter.** As in Power BI, a calculated table or column holds what its formula gave over
  every row when the data was refreshed: a total per region stored in a column shows to who sees the
  region, whatever sales the roles hide. Secure the calculated table, or use a measure.
- **The report's own measures (2026-12-29, G1080).** One over a hidden object, directly or through another, is left
  out of the list the page is sent, and a visual of it is shown as one that needs a hidden object.
- **A hidden key (2026-12-29, G1080).** A relationship by a hidden column of a table that is not hidden filters as
  without the roles, as Microsoft Learn says ("Object-level security", Restrictions); no name reads the key.
- **How it is checked.** `crates/mcp/tests/http_viewer/unseen.rs` serves one report to a reader of six roles
  and asks everything a client can send: the page and its views, windows, searches, See records, tooltips,
  drillthrough, bookmarks, filters, exports, some 130 DAX queries, `table.rows`, and an embed frame. An evaluator
  of the test's own says which rows each role keeps; and the same questions to a file whose hidden rows
  are other rows must have the same answers to the last count.
- **Bookmarks and the viewer's state.** A bookmark applies whole for such a reader: its filter on
  a hidden column stays in force, so the visuals it reaches show the error, as with a report
  filter, and its other state (page, visibility, other filters) still applies. What the viewer
  sends back leaves out what names a hidden object: the answer of `api/interact` drops the
  bookmark's restored filters naming one, and the slicer, selection, drill, drillthrough,
  tooltip, sort and tree entries that name one or belong to a visual shown as the error; such a
  visual's snapshot entry has no drill or interaction details.

Left: the secured states' filtered copies are not measured on large volumes; the browser app
shows no banner for the server's roles.

## The viewer in a browser

Status: implemented 2026-10-28 (web stage 2, viewer server mode; code `crates/mcp/src/http/viewer.rs`,
operations in `docs/dev/kubernetes.md`, "Viewer"). `bicraft-cli serve` serves each workspace's live viewer
at `/w/<id>/view/` with the same `Host` check, authentication and ACL as the MCP endpoint (a
workspace the identity may not open: 404). Editors and readers both get the page; what each sees is
in "Roles" (readers: saved files; editors: their MCP session, unsaved edits included). Slicer clicks,
selections and page changes are view state of that page only: no role writes anything through the
viewer.

Browsers cannot attach a bearer token to a page load, so the viewer accepts two browser
credentials besides the MCP ones:

| Path | How | When |
|---|---|---|
| **Trusted identity header** (primary) | the auth proxy (oauth2-proxy, Pomerium, Authelia, Traefik forward-auth) logs the user in with its own cookie and sets the identity headers on every request, page and API calls alike | any deployment with people: SSO, MFA and session lifetime stay the identity provider's |
| **One-time login URL** | a holder of a bearer credential (an API token, or an OIDC access token from a CLI) calls `POST /w/<id>/view/login` and gets `{url, expires_in: 60}`; opening the URL (`GET /w/<id>/view/login/<code>`, single use, 60 s) sets the login cookie and redirects to the page | no proxy, `bicraft-cli serve` reached directly (not through the controller's gateway, which authenticates every request itself: there, use the proxy): an operator or an agent hands a browser session to a person |

The login cookie: `bicraft_view=<64 hex>; Path=/w/<id>/; HttpOnly; SameSite=Lax` (and `Secure` when
the public URL is `https`). It names a server-side login (256 random bits from the OS generator,
stored as its SHA-256) bound to one workspace and one identity, re-checked against the ACL on every
request; it lasts 12 h at most and ends after 2 h unused; logins are in memory, so a restart logs
everyone out unless `--viewer-logins-dir` is set (below). It is accepted on the viewer's routes and on `GET`/`HEAD` of the file routes (the
download link) only: never on the MCP endpoint, never for uploads or deletions. Why not the token
in the URL: a long-lived credential in a URL ends up in proxy logs and browser history; the code
is useless once redeemed and expires in a minute. Why `Lax` and not `Strict`: a login link opened
from a chat or a mail is a cross-site navigation, and a `Strict` cookie set during it is not sent
on the redirect to the page; the routes a `Lax` cookie reaches cross-site are `GET`s that change
nothing, and the `POST` routes need the CSRF checks below.

**What a reader's snapshot leaves out** (2026-12-23). A session is shared by its callers, so a
reader's snapshot has no `last_command` and no `recovery`: they tell what someone else did. Of a
filter card the author hid from readers it has the field and the flags, not the condition. The app
never showed these to a reader; now the server does not send them. **See records** tells a reader how
many filters it applied and how many it could not, as the app shows it, not their text nor its
query's: a condition may be a hidden card's, and a formula the model's. Over MCP this holds for a
reader under model roles; any other reader may read the file whole.

**Not enough memory** (2026-12-31). A question refused for want of memory tells the author, and whoever is held to no role, the
table and column that did not fit, how much they take and what the others hold. Hidden rows are counted in all of these, so a reader under
model roles is only told that there is not enough memory, now or for one question, in every answer (`untold_sizes.rs`). That a
question is refused at all may still depend on rows the reader does not see: they are in memory too.

**A reader's report as they left it** (G41, 2026-12-23). A signed-in reader who comes back to a
report finds the page, the slicers and the filters they had set
([interface.md](interface.md#what-a-readers-view-keeps-between-visits), "Kept between visits"). The toolbar then says **Shown as you
left it**, and **Reset view** goes back to the report as its author saved it, for this visit and the
next ones.

- **Whose.** The state belongs to one identity, on one file of one workspace, under the model roles,
  user and custom data it had: nobody else is given it, and neither is the same person under other
  roles. An editor, a frame (its embed token names no person the server knows) and the callers of a
  server without authentication have none; nor has the HTML page (`--ui html`), which has no way
  back. People who share one API token are one identity, and so share this too.
- **Unless the author forbids it** (2026-12-31). A report whose setting *Don't allow end users to save filters* is on
  (`report.settings {persistent_filters: false}`) opens as its author saved it at each visit, and what the server had kept for its
  readers is removed when they come back.
- **What no longer applies.** Each part is checked against the report when it comes back: a page, a
  slicer or a card that is gone, a slicer that shows another field, a column the model no longer has
  or whose type changed, a filter the author has since locked or hidden is dropped, the rest
  applies. Two windows of the same reader: the last change is the one kept.
- **Where.** In memory, so a restart forgets it, unless `--viewer-logins-dir` is set: then also in
  that folder, one owner-only file per state under `viewer-kept/`, written within 2 s of a change
  and when the server stops. A file is named by a hash and holds the values the reader picked, not who
  they are nor which report. 4096 states and 32 MiB at most, the oldest going first, each for 90 days
  after its last change; one longer than 256 KiB is not kept.

**Logins kept across restarts** (opt-in, 2026-12-11). With `--viewer-logins-dir DIR` the server
writes its browser logins to `DIR/viewer-logins.json`: for each, the SHA-256 of the cookie value
(never the value itself), the workspace, the identity and both expiry times, as Unix times. The file
is readable by the server's user only (mode 0600 on Unix, an owner-only ACL on Windows), written
after each new login or logout and at most once a minute as logins are used; expired entries and
anything malformed are dropped (a damaged file starts with no login and a warning). The login links not
opened yet are in it too, by the SHA-256 of theirs.
`DIR` must not be inside `--root` (its files would be listed and downloaded); it is created if
missing. A login taken back after a restart is still re-checked against the grants on every
request.

**Logins shared by replicas** (2026-12-31, G162; code `crates/mcp/src/http/logins.rs`). Servers given the
same `DIR`, on a volume they share, know the same logins: a link asked for at one opens at another, once;
a cookie is good at all of them; a sign-out, or an owner's `{"all": true}`, at one is taken in by the others
within about a second, their open streams included. What begins or ends is written under a lock on the folder
(`viewer-logins.lock`), on top of what the others wrote. On a file system without locks it is written all the
same, two changes at the same moment may then lose one, and the log says so. A server that can no longer read or
write the folder keeps the logins it knows, logs why once, and writes what it owes when it can.

**A login made with an API token ends with the token** (2026-12-11). The login keeps the SHA-256
of the token it was made with (also in the logins file); on every request it takes the groups and
roles of the tokens file's current entry for that name, and it ends when the entry is gone or holds
another secret, after a reload of the file or a restart with `--viewer-logins-dir`. Rotating a token
signs its browser logins out. Logins from the other modes keep the identity they were made with:
one made with an OIDC access token outlives the token, until 12 h have passed or its provider says that
the session ended (next).

**A sign-out at the provider** (G435, 2026-12-24; code `crates/auth/src/logout.rs`). OpenID Connect
Back-Channel Logout 1.0: the provider posts a signed logout token to
`POST <public URL>/oidc/backchannel-logout`. It is on for an issuer whose entry lists the client ids
whose logout tokens the server takes, the clients people sign in with (404 otherwise):

```json
{"oidc": [{"issuer": "https://kc.example.com/realms/bi", "audiences": ["bicraft"],
           "backchannel_logout_clients": ["my-cli"]}]}
```

- **What ends**: the browser logins and the login links made with that session's access tokens (the token's
  `sid`), their open streams within a second or so, and the access tokens themselves, refused with
  `token not active` on every route before their `exp`. A logout token without `sid`, or a login whose
  token had none, is matched by person (`sub`): every session begun until then.
- **What is checked** (§2.6): the signature with the issuer's keys, `iss`, `aud` (one of the clients
  listed), `iat`, `exp`, the logout event, no `nonce`, and `sid` or `sub`. A refused one is a 400 and
  counts as a failed sign-in of its address. A logout token is never an access token.
- **Limits**: sessions that ended are remembered 4096 per issuer, for 24 h. With `--viewer-logins-dir` they are
  kept in its folder (`ended-sessions.json`, names of sessions and people at the issuer, never a token): a restart does not
  forget them, and the provider's call, which reaches one process, is taken in by the replicas that share the folder within
  about a second. Without it, after a restart an access token of a session signed out is good again until its `exp` (its
  browser logins stay ended). The provider must reach the server: an ingress that routes paths needs this one, and those
  of the Helm charts have it. A login kept by a server older than this one has no session to match.
- **Behind the workspace controller** its gateway takes the call at the same address, and refuses the session's access tokens
  from then on; what it knows is in its memory, so a restart or a take-over forgets it. A page already open there ends at the
  latest an hour after its stream began.

**Signing out.** `POST /w/<id>/view/api/logout?v=<view>` (the page's view id and interaction token,
with the CSRF checks below) ends the browser login whose cookie came with it, closes the page's own
view and answers `{"ok": true, "ended": N}` with a `Set-Cookie` that clears the cookie. A sign-in
that is not the server's (the trusted header of a proxy, a bearer token) gives `ended: 0`: sign out
at the proxy or the identity provider. With the body `{"all": true}`, an owner ends every browser
login of the workspace (403 for anyone else). The browser app shows **Sign out** next to the role in
its status bar (a shell action of the browser page, `Shell::sign_out` in `crates/ui`: it is not an
engine command because it ends the page's own HTTP login, which no engine session knows about);
once the login ended, the page reloads and gets the server's sign-in answer.

**What an ended right closes** (2026-12-23). Every request is authenticated and checked against the
ACL again, so nothing is answered to a right that ended. A page also holds event streams open: its
own, and the control channel's. Each looks every second at what let it in, and ends when the browser
login has ended (signed out, expired, unused for 2 h, or ended by an owner), when the API token is
gone from its file or holds another secret, or when the ACL no longer lets the identity in. What only
a request can say, an OIDC token's expiry or a proxy's headers, is asked again at the latest an hour
after the stream opened: it ends, and the page opens the next one. `{"all": true}` ends the login
links not opened yet too. A page whose requests a sign-in proxy redirects to its own page (its session ran out) says
the same thing as one refused with 401: a reader's report leaves the screen and the page says that access has ended.

**Shares** (2026-12-23). The server keeps 1024 login links, 4096 logins, `--max-viewers` page views
and 8 exports waiting to be fetched per workspace. One identity has an eighth of the links and of the
logins at most, its oldest going first; when a workspace has no room for a page view or an export,
the identity that holds the most gives up its oldest. So one identity, a script that asks for a page
in a loop for instance, does not close what the others have open.

**CSRF.** Each page load gets a private view id (`?v=`, bound to the identity that loaded the
page: another identity's requests with it answer 404) and an interaction token (32 hex digits,
embedded in the page; a native client such as `bicraft` gets both from `POST …/view/api/session`
with a bearer credential or the proxy's headers, never the cookie: docs/dev/interface.md). `POST …/api/interact` needs the token in `X-Bicraft-Token`, and, when the
browser sends them, `Origin` equal to the public origin (`--public-url`, else `http://<Host>`) and
`Sec-Fetch-Site: same-origin`; otherwise 403. The same checks guard `POST …/api/logout`. Set `--public-url` on every deployment behind an
ingress: it is the origin browsers send.

**No open-in-Desktop.** There is no route that launches anything on the server. The page offers a
download of the saved file instead (`../files/<path>` through the file route: a `.pbix`, `.pbit`
or `.bim`; a project is a folder and is listed there). An editor's unsaved edits are not in the
downloaded file, and the link says so.

**Embedding in another site** (G162, 2026-12-16). An owner issues short-lived embed tokens
(the app's **Embed** button, `POST /w/<id>/view/embed-token`, or `bicraft-cli serve token
embed`): HMAC-signed with the
server's embed secret (`--embed-secret-file`), for one file of one workspace, reader access only,
carrying the model roles and the user the report is filtered with. The embed page
(`/w/<id>/view/embed/`, framed only by the `--embed-origin` origins) reads the token from its
address's fragment and sends it as `Authorization: Bearer`; it reaches that view's API only, never
the MCP endpoint or the file routes, and uses no cookie. An owner lists the tokens this server
process issued (`GET /w/<id>/view/embed-tokens`, never the token itself) and revokes one. On the
three owner routes the viewer's session cookie counts only with the id of the owner's own view
(`?v=`), that view's `X-Bicraft-Token` and the same origin. Details, the security model and the
limits: [embedding.md](embedding.md).

## Configuration

Settings come from a JSON file (`--auth-config FILE` or `BICRAFT_AUTH_CONFIG`), then the
variables, then the flags: lists add up, a public URL from a flag beats the variable, which beats
the file. Unknown fields in the file are errors (a typo in a security setting must not pass).
Relative file names in it are relative to its folder.

| Flag | Variable | Meaning |
|---|---|---|
| `--auth-config FILE` | `BICRAFT_AUTH_CONFIG` | the JSON file below |
| `--public-url URL` | `BICRAFT_PUBLIC_URL` | `scheme://host[:port]`, no path |
| `--allow-host HOST` | `BICRAFT_ALLOWED_HOSTS` | `Host` values answered besides the public URL's |
| `--oidc-issuer URL` | `BICRAFT_OIDC_ISSUERS` | an issuer with default settings |
| `--oidc-audience AUD` | `BICRAFT_OIDC_AUDIENCES` | extra audiences of those issuers |
| `--oidc-scope S` | `BICRAFT_OIDC_SCOPES` | scopes those issuers' tokens must carry |
| `--api-tokens FILE` | `BICRAFT_API_TOKENS_FILE` | the tokens file |
| `--trusted-proxy CIDR` | `BICRAFT_TRUSTED_PROXIES` | enables the trusted-header mode |
| `--proxy-user-header H`, `--proxy-email-header H`, `--proxy-groups-header H` | | header names (an empty value turns e-mail or groups off) |
| `--proxy-cert-header H` | | the client certificate's thumbprint header (default `X-Client-Cert-S256`; empty: off; "Certificate-bound tokens") |
| `--require-bound-tokens` | | refuse OIDC access tokens without a `cnf` certificate binding |
| `--tls-cert FILE`, `--tls-key FILE` | | TLS on the server's own port (PEM; both or neither; "Certificate-bound tokens") |
| `--tls-client-ca FILE` | | ask for client certificates and verify them against these CAs (PEM; needs `--tls-cert`) |
| `--tls-client-crl FILE` | | repeatable: revocation lists of those CAs (PEM or DER; needs `--tls-client-ca`; "Revoked client certificates") |
| `--tls-client-ocsp MODE` | | `off` (default), `prefer` or `require`: client certificates checked by their CA's OCSP responder too (needs `--tls-client-ca`; "Client certificates checked by OCSP") |
| `--tls-require-client-cert` | | a client without a certificate fails the handshake (needs `--tls-client-ca`; probes on the metrics listener; "Required client certificates") |
| `--metrics-tls` | | the metrics listener speaks the same TLS (needs `--tls-cert` and `--metrics-listen`; "Certificate-bound tokens") |
| `--grant SUBJECT=WORKSPACES` | `BICRAFT_AUTH_GRANTS` | editor grants |
| `--reader-grant SUBJECT=WORKSPACES[:ROLES]` | `BICRAFT_AUTH_READER_GRANTS` | reader grants (same form, and the model roles they see the data through) |
| `--owner-grant SUBJECT=WORKSPACES` | `BICRAFT_AUTH_OWNER_GRANTS` | owner grants (same form) |
| `--rate-limit N[:B]` | | requests per minute per identity, bursts of `B` (default `N`); off by default |
| `--auth-failure-limit N[:B]` | | failed sign-ins per minute per client address; off by default |
| `--viewer-logins-dir DIR` | | keep the viewer's browser logins, the embed token lists and what readers left in their reports across restarts; off by default |

Variables holding lists accept commas or spaces. A non-loopback `--listen` needs an
authentication mode **and** `--public-url` or `--allow-host` (the `Host` names answered;
the public URL's host is added with and without its default port).

Full file:

```json
{
  "public_url": "https://bicraft.example.com",
  "scopes_supported": ["api://bicraft/BIcraft.Use"],
  "oidc": [{
    "issuer": "https://login.microsoftonline.com/<tenant-id>/v2.0",
    "audiences": ["<api-client-id>", "api://bicraft"],
    "subject_claim": "oid",
    "email_claim": "preferred_username",
    "roles_claim": "roles",
    "role_map": {"BIcraft.Editor": ["editor"]},
    "required_scopes": ["BIcraft.Use"],
    "required_claims": {"tid": "<tenant-id>"},
    "algorithms": ["RS256"],
    "leeway_secs": 60,
    "jwks_refresh_secs": 3600,
    "jwks_min_refetch_secs": 30
  }],
  "proxy": {
    "trusted": ["10.42.0.0/16"],
    "user_header": "X-Forwarded-User",
    "email_header": "X-Forwarded-Email",
    "groups_header": "X-Forwarded-Groups",
    "groups_separator": ",",
    "cert_header": "X-Client-Cert-S256"
  },
  "require_bound_tokens": false,
  "tokens_file": "/etc/bicraft/tokens.json",
  "acl": [
    {"subject": "role:editor", "workspaces": "*"},
    {"subject": "token:ci", "workspaces": ["sales"]},
    {"subject": "group:bi-viewers", "workspaces": "*", "access": "reader"}
  ]
}
```

## Rate limits

Status: implemented 2026-12-11 (code `crates/mcp/src/http/ratelimit.rs`). Both are off by default
and use token buckets (a bucket holds `B` requests and refills at `N` a minute):

- `--rate-limit N[:B]`: every authenticated request of one identity (its mode, issuer and subject,
  or token name) spends one, on the MCP endpoint, the file routes and the viewer alike. An empty
  bucket answers 429 with `Retry-After` (whole seconds until one request is back) before the ACL
  is read.
- `--auth-failure-limit N[:B]`: only failed authentications (401, 403 and 400 from the
  authenticator) spend from the bucket of the TCP peer address, checked before the credentials are
  read: an address that keeps guessing gets 429 without its guesses being tried. An IPv6 client
  counts by its /64 (a client usually holds the whole prefix), as for the connection cap per
  address; an IPv4-mapped address counts as IPv4. Behind an ingress
  the peer is the ingress itself, so size it for every client together, or leave it off and limit
  at the ingress.

Each limiter keeps at most 10 000 buckets: when full, the buckets that have refilled completely
(the same as new) go first, then the least recently used. A 429 answer is a JSON-RPC error with
code -31005 on the MCP endpoint, `rate_limited` in the request log.

## Provider examples

Each example assumes `--public-url https://bicraft.example.com --root /data/workspaces`. Check
the provider's current documentation for claim names; the settings below are the usual ones.

### Microsoft Entra ID

Register an API app; expose a scope (`BIcraft.Use`) and app roles (`BIcraft.Editor`); in the
manifest set `requestedAccessTokenVersion` (`accessTokenAcceptedVersion`) to `2` so access tokens
carry the v2 issuer. A v2 access token's `aud` is the API's client id. Request tokens for this API,
never for Microsoft Graph (Graph tokens are not meant to be validated by others).

```sh needs-server
bicraft-cli serve --listen 0.0.0.0:7878 --public-url https://bicraft.example.com --root /data/workspaces \
  --auth-config /etc/bicraft/entra.json
```

with the `oidc` entry of the full file above (`subject_claim: "oid"`, `scp` read automatically,
`roles` mapped), and `{"subject": "role:editor", "workspaces": "*"}`. Groups come as object ids in
`groups` when the app is configured to emit them: `group:<object-id>`.

### Google

Google's OAuth access tokens are opaque; its **ID tokens** are JWTs (issuer
`https://accounts.google.com`, `aud` = the OAuth client id or the audience requested by a service
account). Use Google directly for workloads that present ID tokens, and put humans behind an auth
proxy (oauth2-proxy with the Google provider) or a broker such as Keycloak.

```sh
bicraft-cli serve ... --oidc-issuer https://accounts.google.com \
  --oidc-audience 1234567890-abc.apps.googleusercontent.com \
  --grant 'email:ana@example.com=*'
```

To restrict to a Workspace domain, use the file: `"required_claims": {"hd": "example.com",
"email_verified": "true"}`.

### Keycloak

Checked with Keycloak 26.8.0 on 2026-12-23 ("Checked against real providers"). Issuer
`https://kc.example.com/realms/<realm>`, exactly as its discovery document writes it. In the realm:

1. A **client scope** `bicraft`, *Include in token scope* on, with an **Audience** mapper whose
   *Included Custom Audience* is `bicraft` (by default a token says `account`, or has no `aud` at all,
   and is refused with `token not issued for this resource`), and, if groups are wanted, a **Group
   Membership** mapper with the claim name `groups`. Turn its *Full group path* **off**: when on,
   the group `bi-team` arrives as `/bi-team` and the grant is `group:/bi-team`.
2. The scope added to the clients people sign in with, as a default scope.
3. Realm roles (`bicraft-editor`) given to people; they arrive in `realm_access.roles`.

```json
{"oidc": [{"issuer": "https://kc.example.com/realms/bi", "audiences": ["bicraft"],
           "roles_claim": "realm_access.roles", "required_scopes": ["bicraft"],
           "introspection": {"endpoint": "https://kc.example.com/realms/bi/protocol/openid-connect/token/introspect",
                             "client_id": "bicraft", "client_secret_file": "/etc/bicraft/introspection-secret",
                             "jwt": true}}],
 "acl": [{"subject": "role:bicraft-editor", "workspaces": "*"}]}
```

The `introspection` part is optional. Keycloak's access tokens are all JWTs, so it does nothing
without `"jwt": true`; with it, a session ended in Keycloak is refused at the next question
(`cache_secs`). It needs a confidential client (`bicraft` here) that the token's audience names:
Keycloak calls any other token inactive. **Lightweight access tokens** (a client's *Always use
lightweight access token*) carry no audience, subject, role or group: they work only this way.

Keys: RS256, PS256, ES256, ES384 and EdDSA (Ed25519) work, ES512 does not. A new key is picked up by
the first token it signs; two changes within `jwks_min_refetch_secs` (30) leave the tokens of the
second refused until it has passed. A key removed from the realm stays accepted until the keys are
next fetched: `jwks_refresh_secs` (3600) at most.

A sign-out in Keycloak ends the viewer logins made with its tokens when the client people sign in with
has the *Backchannel logout URL* `https://bicraft.example.com/oidc/backchannel-logout`, *Backchannel
logout session required* on, and its id in `backchannel_logout_clients`.

Client roles: `"roles_claim": "resource_access.bicraft.roles"`. Keycloak also brokers SAML and
LDAP identities, so they reach BIcraft as OIDC tokens.

### Dex

Checked with Dex 2.47.0 on 2026-12-23. Its access tokens are JWTs whose `aud` is the client the
person signed in with. Give BIcraft a client of its own, name the sign-in clients in its
`trustedPeers`, and have them ask for the scope `audience:server:client_id:bicraft` besides `groups`
and `email`:

```yaml
staticClients:
  - {id: bicraft, name: BIcraft, secretEnv: BICRAFT_CLIENT_SECRET, trustedPeers: [cli]}
  - {id: cli, name: Command line, public: true}
```

```sh
bicraft-cli serve ... --oidc-issuer https://dex.example.com/dex --oidc-audience bicraft --grant 'group:bi-team=*'
```

Dex tokens carry no `scope` claim (leave `required_scopes` out) and no roles. Dex keeps one
refresh token per person and client: signing in again with the same client ends the previous one.

### Okta and Auth0

Okta (custom authorization server): issuer `https://<org>.okta.com/oauth2/default`, default
audience `api://default`, scopes in `scp` (array), a `groups` claim added in the authorization
server's claims.

```sh
bicraft-cli serve ... --oidc-issuer https://example.okta.com/oauth2/default \
  --oidc-audience api://default --oidc-scope bicraft --grant 'group:BI Team=*'
```

(quote grants with spaces.) Auth0: the issuer **ends with a slash**, kept exactly as in `iss`:
`https://<tenant>.auth0.com/`; `aud` is the API identifier; with RBAC, permissions arrive in
`permissions`:

```json
{"oidc": [{"issuer": "https://example.eu.auth0.com/", "audiences": ["https://bicraft.example.com"],
           "roles_claim": "permissions", "required_scopes": ["use:bicraft"]}],
 "acl": [{"subject": "role:edit:workspaces", "workspaces": "*"}]}
```

Custom namespaced claims work as claim names: `"groups_claim": "https://example.com/groups"`.

### oauth2-proxy (and other auth proxies)

oauth2-proxy in reverse-proxy mode sends `X-Forwarded-User`, `X-Forwarded-Email` and
`X-Forwarded-Groups` (`--pass-user-headers`, on by default): the defaults.

```sh needs-server
bicraft-cli serve --listen 0.0.0.0:7878 --allow-host bicraft.example.com --root /data/workspaces \
  --trusted-proxy 10.42.0.0/16 --grant 'group:bi-team@example.com=*'
```

**Signing out** (seen with oauth2-proxy 7.13.0 and Keycloak): `/oauth2/sign_out` ends the proxy's
own session only. The provider's goes on, so the next page signs the same person in again without a
question. Give the proxy the provider's logout address too, for Keycloak
`--backend-logout-url 'https://kc.example.com/realms/bi/protocol/openid-connect/logout?id_token_hint={id_token}'`.
`X-Forwarded-User` is the token's `sub`, an opaque id with Keycloak: grant by e-mail or group.

Behind ingress-nginx with `auth-url` (oauth2-proxy as the auth service), the identity comes back
as `X-Auth-Request-User`/`-Email`/`-Groups` through `auth-response-headers`, and the trusted peer
is the ingress controller: `--proxy-user-header X-Auth-Request-User --proxy-email-header
X-Auth-Request-Email --proxy-groups-header X-Auth-Request-Groups`. Authelia: `Remote-User`,
`Remote-Email`, `Remote-Groups`. Pomerium: `X-Pomerium-Claim-Email` (and `X-Pomerium-Claim-Groups`
when configured). Traefik forward-auth: whatever `authResponseHeaders` copies.

### Agents and CI with API tokens

```sh
bicraft-cli serve token create --name ci --role agent   # token for the agent, entry for tokens.json
kubectl create secret generic bicraft-tokens --from-file=tokens.json
bicraft-cli serve ... --api-tokens /etc/bicraft/tokens.json --grant 'role:agent=sales,finance'
```

Mixed modes are common: OIDC for people, tokens for agents, in one file or with both flag sets.

## Checked against real providers

The gate tests the server against a provider written with it (`testsupport/idp.rs`). This command
repeats the checks against real ones, run on loopback as black boxes; it is not part of the gate, and
a provider that is not named is skipped with a note:

```sh
cargo xtask idp-check --keycloak keycloak-26.8.0 --oauth2-proxy ./oauth2-proxy --dex ./dex
```

`--keycloak` is an unpacked release from Keycloak's download page (Java 21 on `PATH`; `openssl`
for the certificate-bound tokens and `faketime` for the clocks, each skipped without it);
`oauth2-proxy` is a release binary; `dex` comes out of its image:

```sh
docker create --name dex-copy dexidp/dex:latest && docker cp dex-copy:/usr/local/bin/dex . && docker rm dex-copy
```

The command makes the realm, the people, the passwords and the certificates for the run, prints
none of them, and stops what it started. Results on 2026-12-23, Linux:

| Checked | Keycloak 26.8.0 | Dex 2.47.0 |
|---|---|---|
| From the 401 to the issuer's metadata (RFC 9728, RFC 8414) | yes | |
| Browser sign-in with PKCE and refresh, by BIcraft's own client ([sign-in.md](sign-in.md)) | yes | yes |
| Device code | yes | |
| Access by role; by group | yes; yes | none; yes |
| Sign-out: refresh refused, token inactive when introspected | yes | no sign-out |
| Tokens signed RS256; PS256, ES256, ES384, EdDSA | yes; yes | yes |
| Another audience, none, an ID or a refresh token: refused | yes | another audience |
| Expired token; clock 30 s and 3 min off, leeway 60 and 300 s | yes | |
| Introspection of JWTs; lightweight tokens | yes; yes | yes |
| New key while the server runs; a second within 30 s; a withdrawn key | yes | new key |
| Certificate-bound tokens on the server's own TLS: its certificate, another, none | yes | not offered |
| The viewer: login link, its sign-out | yes | |
| oauth2-proxy 7.13.0 in front: sign-in, editor and reader, sign-out | yes | |

What the run changed: introspection of JWTs (`"jwt": true`) was missing, so a session ended in
Keycloak could not be seen; the setup steps above lacked the group path, the introspecting client's
audience and the proxy's sign-out. Not checked: DPoP, a cloud provider
([G435](../gaps-open.md#g435-sign-in-not-checked-with-a-cloud-identity-provider-2026-12-23)).

Run again on 2026-12-24 with Keycloak 26.8.0 alone, on Linux (48 checks passed; the clocks, oauth2-proxy
and Dex skipped, not on that machine), with these added:

- **A sign-out at Keycloak** ends the viewer login of that session and its access token, not the person's
  other session; an administrator's sign-out of the person ends that one too (back-channel logout).
- **Opaque tokens.** Keycloak issues none: a small gateway of the check's hands out handles for its tokens and
  passes their introspection on, so the answers read are Keycloak's. Accepted, unknown, and refused after the
  sign-out.
- **HTTPS under the run's own authority**: Keycloak's keys and its introspection are read when
  `BICRAFT_CA_FILE` names the authority, and refused without it.

## Security notes

- Tokens, secrets, cookie values and claim values are never logged or sent back; the startup line
  lists the modes, the issuers and counts only. Failure descriptions are coarse (`token expired`, `invalid
  signature`…).
- TLS ends at the ingress; inside the cluster use a mesh or a `NetworkPolicy`. With
  `--public-url http://…` on a non-loopback address, tokens cross the network in clear: only for
  tests.
- Tests (Linux-first): `crates/auth/tests/oidc.rs` (the JWT matrix against a loopback identity
  provider with locally generated RSA, EC and Ed25519 keys: valid tokens of each type, PS256,
  expired with and without leeway, `nbf`/`iat` in the future, no `exp`, wrong `iss` and `aud`,
  audience bound to one workspace, tampered payload, forged signature, `alg: none` in any case,
  HS256 key confusion refused and explicit HS256 accepted, `crit`, unknown `kid` refetched once,
  rate-limited refetches, key rotation dropping old keys, discovery naming another issuer, several
  issuers, 20 000 mutated headers), `crates/auth/tests/modes.rs` (trusted header from trusted and
  untrusted peers, API tokens, constant-time comparison, ACL subjects, configuration errors and
  file, challenge shapes, owner grants, the tokens file read again when it changes and kept when
  it breaks, introspection against a loopback endpoint: active, inactive, another issuer, endpoint
  errors, the cache and its bound; certificate-bound introspection answers, cached ones checked
  again), certificate-bound JWTs in `crates/auth/tests/oidc.rs` (the matching certificate in
  base64url and hex, another one, none, the header from an untrusted address, unbound tokens with
  and without `--require-bound-tokens`, confirmation methods BIcraft cannot check, a malformed
  header, the configuration refusals), JWTs introspected when `jwt` asks (there too: a session ended
  at the provider, a lightweight token, the token's own binding kept), `crates/mcp/tests/http_auth.rs` (the same over real sockets:
  401/403/400 with `WWW-Authenticate`, both metadata documents, ACL 404 identical to a missing
  workspace, duplicate credentials, non-loopback binding refused without authentication, hostile
  headers, 429 with `Retry-After` per identity and per address, a changed tokens file applied
  without a restart and logged without a token),
  `crates/mcp/tests/http_roles.rs` (readers: hidden tools and commands, every refusal path,
  `batch` refused whole, writing parameters, `file.open` over unsaved changes, file routes GET
  only, reads after a restart and an idle close, precedence, an editor still doing everything),
  `crates/mcp/tests/http_viewer.rs` (the viewer: private views, readers on saved files over the
  viewer and MCP, a reader's private `file.open` keeping the editor's undo history, copies reloaded
  after a save, an upload and an external change, the copy cap, the one-time login and its cookie,
  logout and an owner's logout of everyone, logins kept across a restart only when asked, CSRF and
  `Host` checks, the trusted header, logs and metrics without model data),
  `crates/http/src/ocsp_tests.rs` (OCSP: good, revoked and unknown answers from a fake responder
  on loopback, a bad or foreign signature, an expired or future answer, a wrong nonce, another
  certificate's answer, garbage, oversized and chunked bodies, HTTP and OCSP errors, a delegated
  responder with and without the OCSP-signing usage, the cache, a responder that never answers,
  the handshake under `prefer`, `require` and `off`, a reload), `crates/http/tests/fuzz_smoke.rs`
  (mutated answers and certificates), `crates/mcp/tests/http_tls.rs` (OCSP on the MCP port),
  `crates/engine/tests/commands/roles_tests.rs` (every command classified),
  `apps/bicraft-cli/tests/serve.rs` (token helpers, flags and variables, refusals).

## Left for later

- A cloud provider (G435).
- The server's own TLS: the reason OCSP refused a client certificate is not logged; OCSP over
  HTTPS and for intermediate CAs (`--tls-client-ocsp` asks about the end-entity certificate over
  plain HTTP; "Client certificates checked by OCSP").
- Rate limits and logins shared between replicas: each process keeps its own (one replica per
  workspace today).
- An owner editing the grants of a workspace (grants come from the configuration only).
