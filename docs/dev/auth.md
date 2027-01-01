# Sign-in and rights on a server

How `bicraft-cli serve` finds out who sends a request, what that caller may do, and where the code says so. What it was before, and the measures: [the former page](../history/auth.md).

Other pages tell the rest: [signing in and rights](../server/auth.md), [identity providers](../server/identity-providers.md) and [certificates](../server/certificates.md) say what to do;
[security](security.md) lists the attacks, each with its test; [server mode](server-mode.md) says what a session may reach; [embedding](embedding.md) is about embed tokens;
[sign-in to sources](sign-in.md) is BIcraft signing in elsewhere.

| Code | Does |
|---|---|
| `crates/auth/src/lib.rs` | `AuthConfig` (what is configured), `Authenticator` (who a request is, the 401, the metadata) |
| `crates/auth/src/{oidc,jwt,jwk,introspect,logout,binding}.rs` | issuers, tokens, keys, introspection, sign-outs at a provider, client certificates |
| `crates/auth/src/{tokens,proxy,scope,acl,embed}.rs` | API tokens, identity headers, the scope a gateway gives, grants, embed tokens |
| `crates/mcp/src/http.rs`, `crates/mcp/src/http/` | the order of the checks; `viewer.rs` (browser logins), `readview.rs` (what readers read), `logins.rs`, `keptviews.rs`, `ratelimit.rs` |
| `crates/mcp/src/tools.rs`, `crates/engine/src/sandbox.rs` | which command a reader may run |
| `crates/engine/src/{call_scope,preview_rls,role_metadata,role_values,untold_sizes}.rs` | model roles: rows, names, values, sizes |
| `crates/http/src/{tls,ocsp}.rs`, `crates/env/src/authority.rs` | the server's own TLS; the authorities that clients trust |
| `apps/bicraft-cli/src/serve_cmd.rs` | flags and variables (`auth_config`), and when the start is refused |

Sources: the MCP authorization specification, revision 2026-07-28; RFC 6750, 7515, 7517, 7519, 7662, 8414, 8705, 8707, 9068 and 9728; OpenID Connect Discovery 1.0 and Back-Channel Logout
1.0; RFC 5280 and 6960 for certificates; Microsoft Learn, "Row-level security" and "Object-level security".

Four rules hold everywhere, and a change must keep them:

- **Authentication comes before anything that could tell whether a workspace exists.** A closed workspace answers 404, as a missing one.
- **It fails closed.** What cannot be checked is refused, never passed over: an unknown field of the settings, a binding of another kind, a role the model lacks, a malformed scope.
- **No token, secret, cookie or claim value is logged or sent back.** Refusals are fixed texts (`JwtError::description`) and `Secret` prints as `<redacted>`. The server's log names how a
  caller signed in, never who it is.
- **A token is never passed on** to a data source, and is read from the `Authorization` header only, never from the address.

## Order of the checks

`serve` in `crates/mcp/src/http.rs`, for a request to `/w/<id>/mcp`:

| # | Check | Refusal |
|---|---|---|
| 1 | the TLS handshake, on the server's own TLS | the connection closes |
| 2 | the head: its size, its time, and `Host`, `Origin`, `Cookie`, `Authorization` and every identity header once at most | 400, 408, 411, 414, 431 |
| 3 | `/healthz` and `/readyz` are answered here, without a sign-in; then, while the server stops | 503 |
| 4 | `Host` is a name the server answers (`HostPolicy`) | 400 without one, 403 for another |
| 5 | the route; `/.well-known/oauth-protected-resource` is public, `/oidc/backchannel-logout` has [checks of its own](#a-sign-out-at-the-provider) | 404 |
| 6 | the [failed sign-ins](#rate-limits) of this address | 429 |
| 7 | **who it is** (`Authenticator::authenticate_session`, below) | 401, 403, 400 |
| 8 | the [requests](#rate-limits) of this identity | 429 |
| 9 | **the grant** on the workspace (`Authenticator::access`) | 404 |
| 10 | its [custom data](#model-roles): two grants that give two texts | 403 |
| 11 | the method, `Origin` (`--allow-origin`), the folder, the body, the MCP headers | 405, 403, 404, 4xx |

The files and the viewer go through `viewer::authenticate`, the same steps 6 to 10 with the browser's cookie besides. The gateway of the controller does them for its pods
([the gateway](kubernetes.md#the-gateway)).

**Without any way to sign in**, every caller is an editor (a reader with `--read-only`), and the server listens on loopback only: `HttpServer::start` refuses another address, and `serve`
refuses it earlier with what is missing. Outside loopback it also wants `--public-url` or `--allow-host`.

### Who a request is

`authenticate_session` tries the ways in this order. The first that applies decides; the next ones are not tried after a refusal.

1. **The user header of a trusted proxy is there**: the address must be trusted, else 400. The header gives the identity and `Authorization` is not read, since a proxy may forward a token of
   its own there. A gateway scope without a user is a 400.
2. **No `Authorization`, or another scheme than `Bearer`**: 401. An empty token, one over 16 KiB or with a character that no token has: 400.
3. **An API token**, by its SHA-256. A token that starts with `bct_` and is not in the list stops here: no provider is asked about it.
4. **A JWT** goes to the issuer that its `iss` names ([OIDC](#oidc)).
5. **Anything else** goes to the issuers that have an [introspection](#introspection) endpoint, in turn. Without one: 401 `malformed token`.

### The answer to a refusal

`Authenticator::challenge` writes the status and `WWW-Authenticate`:

| Refusal (`Denial`) | Status | The challenge says |
|---|---|---|
| `Missing` | 401 | where the metadata are, and the `scope` to ask for |
| `InvalidToken` | 401 | the same, with `error="invalid_token"` and a short reason |
| `InsufficientScope` | 403 | `error="insufficient_scope"` and every scope the issuer requires |
| `InvalidRequest` | 400 | `error="invalid_request"` |

With an OIDC issuer the challenge gives `resource_metadata`; without one, `realm="bicraft"`. The document (RFC 9728) is at `/.well-known/oauth-protected-resource`, and below it at
`/w/<id>/mcp` for one workspace: `resource`, `authorization_servers` (the issuers with `advertise`), `scopes_supported`, `bearer_methods_supported`, `resource_name`. It answers any origin
and any well-formed workspace name alike, so it does not tell which exist; 404 without an issuer. An agent that signs a person in needs a provider that offers what it asks (a client
registered beforehand, or dynamic registration): that is between the two.

Tests: `crates/mcp/tests/http_auth.rs`, `challenges_follow_rfc_6750_and_9728` in `crates/auth/tests/modes.rs`.

## OIDC

Each issuer is an `IssuerConfig`; its keys and its answers are kept in an `Issuer` (`crates/auth/src/oidc.rs`). `Issuer::validate` checks a JWT in this order:

1. **Shape** (`jwt::parse`): three parts, 16 KiB at most, a JSON object in the first two. `alg: none` in any case, `crit` and `enc` are refused.
2. **Algorithm**: one the issuer accepts. By default RS256, RS384, RS512, PS256, PS384, PS512, ES256, ES384 and EdDSA (Ed25519). HS256, HS384 and HS512 need to be listed **and** a secret of
   32 bytes at least, so that a public key never serves as an HMAC secret.
3. **Signature**, with the keys of the issuer that have the token's `kid`, or all of them when it names none. A key's own `alg`, `use` and `key_ops` count; RSA keys have 2,048 to 8,192 bits.
4. **`iss`**, exactly as configured: a final `/` counts.
5. **Times**: `exp` is required; `nbf` and `iat` are checked when present. `leeway_secs` (60, 300 at most) is allowed on each.
6. **The provider**, when `introspection.jwt` is on ([below](#introspection)).
7. **Audience**: one value of `aud` is the workspace's address (`<public>/w/<id>/mcp`), the server's, or one of `audiences`. The two addresses compare without the case of scheme and host,
   and without one final `/`; `audiences` compare exactly.
8. **`required_claims`**: a claim equal to the value, or a list that holds it. Numbers and booleans compare as text.
9. **The certificate** the token is [bound to](#certificate-bound-tokens-rfc-8705).
10. It is no logout token, and its session [has not ended](#a-sign-out-at-the-provider).
11. **`required_scopes`**, in `scope` or `scp`: a text or a list. Missing: 403, not 401.

Without `--public-url`, the server's address is made of the `Host` header: for a server on one's own computer only.

**The identity** (`Issuer::identity`): `subject_claim` (`sub`), `email_claim` (`email`), `groups_claim` (`groups`), `roles_claim` (`roles`). A claim's name is looked up whole first, so
`https://example.com/roles` works, then as a path (`realm_access.roles`). A text of groups or roles is split at its spaces; 1,024 values are read at most. `role_map` renames roles, and those
it does not list stay as they are.

**Keys.** The address is `jwks_uri`, else the one found by discovery: `{issuer}/.well-known/openid-configuration`, then `/.well-known/oauth-authorization-server{path}`. The document must
name the very same issuer. Once found, the address is kept until the restart. `serve` fetches the keys at its start and only warns when it cannot.

| When | The keys are fetched again |
|---|---|
| they are older than `jwks_refresh_secs` (3,600; 60 at least) | at the next token; the old keys serve while it fails. A key that the issuer withdrew is accepted until then |
| no key fits the token | at once, `jwks_min_refetch_secs` (30) apart at least, so that made-up `kid`s do not flood the issuer |
| the last fetch failed | after 10 seconds at least, or `jwks_min_refetch_secs` when it is shorter |

A document has 1 MiB and 64 usable keys at most. A request has 10 seconds and follows 3 redirects over HTTPS. Plain `http` is for a loopback host only. Requests go through the server's
[proxy](proxy.md). While the keys of an issuer are fetched, the other tokens of that issuer wait.

Tests: `crates/auth/tests/oidc.rs`, against the provider of `testsupport/idp.rs`; what was tried with real ones is [below](#checked-against-real-providers).

### Introspection

RFC 7662, `crates/auth/src/introspect.rs`. A token that cannot be read here is posted to the issuer's `endpoint`, with the client's name and secret in HTTP Basic. The secret comes from a
file or a variable, never from the settings themselves.

- `active: false` gives 401 `token not active`. An endpoint that fails, or whose answer does not say, gives `token introspection failed`; the log says why, once for each new reason.
- An active answer is checked as a JWT's claims, from step 7 above. Its `iss` is checked when it has one, and its times when it has an `exp`.
- An answer has 256 KiB and 10 seconds; no redirect is followed.
- **It is kept** by the token's SHA-256 for `cache_secs` (60, 300 at most, 0 for never), and never past the token's `exp`. 4,096 answers at most: the expired ones go first, then the one that
  ends soonest. A failure is not kept. A token taken back is therefore refused `cache_secs` later at most. The certificate and the ended sessions are checked at each use.

**With `jwt: true`, the issuer is asked about its JWTs too**, after their signature and their times: without it, someone signed out or disabled at the provider keeps access until the token's
`exp`. The claims checked are then the answer's; where it is silent, those of the token stand, and the token's own `cnf` always does. Each request then depends on the provider.

Tests: `opaque_tokens_are_introspected`, `signed_tokens_are_introspected_when_asked`, `introspected_tokens_honour_their_certificate_binding`.

## An organization's own authority

`crates/env/src/authority.rs` makes the TLS of every client of BIcraft: the connectors, the sign-ins, the requests to issuers, the app's requests to a server, the controller's `--kube-api`.
Each trusts the bundled Mozilla roots, the system's store (`BICRAFT_SYSTEM_CERTIFICATES=0` leaves it out) and the PEM file that `BICRAFT_CA_FILE` names (4 MiB at most).

- **The certificate is always checked.** No value turns that off. The error of an unknown authority names the variable.
- **A file that cannot be used is an error of every connection**, and stops `serve` at its start. It is read when a client is made: a running server keeps what it started with for its
  issuers.
- **A narrower setting stays narrower.** An issuer with a `ca_file`, relative to the settings file, trusts these authorities and no other, for its discovery, its keys and its introspection.
  The same goes for the connectors over HTTP with a `…_CA_FILE` of their own, `BICRAFT_WEB_CA_FILE` excepted. Those of the databases and of the web are added to the rest.
- **A server that signed its certificate itself** is trusted when that very certificate is named (`Named`).

A new client is made by `http_agent`, `agent_with` or `client_config`. `apps/bicraft-cli/tests/own_authority.rs` tries each one against an authority of its own, and fails on a client that is
not in its table. An issuer's `ca_file`: `crates/auth/tests/private_ca.rs`.

## Certificate-bound tokens (RFC 8705)

`crates/auth/src/binding.rs`. A token may carry `cnf: {"x5t#S256": …}`, the SHA-256 of a client certificate. It is then accepted only on a request that shows this certificate, at every use:

| Request | 401 with |
|---|---|
| another certificate | `token bound to another client certificate` |
| none | `token needs a client certificate` |
| a `cnf` that says something else (DPoP's `jkt`, a `jwk`) or is malformed | `unsupported token confirmation method` |
| no `cnf`, with `--require-bound-tokens` | `token not bound to a client certificate` |

`--require-bound-tokens` is about the tokens of issuers: API tokens and proxy headers cannot carry a binding. The start refuses it without an issuer, or without a source of certificates.

**Where the certificate comes from** (`ClientCert`):

- **From the server's own TLS**, the one that the handshake verified. The header below is then ignored, from any address.
- **From a proxy**, in `X-Client-Cert-S256` (`--proxy-cert-header`): 43 characters of base64url, or 64 hexadecimal digits with or without `:`. It is read from a trusted address only. From
  another one it is ignored, so the token finds no certificate; a malformed one from a trusted address is a 400.

A browser login made with a bound token checks it once, when the login link is made; the cookie is not bound. Tests: `certificate_bound_tokens`,
`bound_tokens_need_the_matching_client_certificate`.

### TLS on the server's own port

`TlsAcceptor` in `crates/http/src/tls.rs`: rustls, TLS 1.2 and 1.3, HTTP/1.1. Each handshake runs on its connection's thread with 10 seconds, so a client that stalls holds its own place
only. A client certificate is asked for with `--tls-client-ca`, and one that is shown must chain to these authorities. It stays optional, since API tokens, proxies and browsers have none.
PEM files have 1 MiB at most, revocation lists 16 MiB; one that is wrong stops the start and is named.

**Required client certificates** (`--tls-require-client-cert`): a client without one fails the handshake, before any sign-in. The metrics listener never requires one, so the cluster's probes
go there (`accept_optional_client_cert`). `--metrics-tls` gives that listener the same certificate and the same renewal.

**Certificate renewal without a restart.** `watch_tls` reads the files every 5 seconds and compares their SHA-256. New connections get the new set; open ones keep theirs. A set that does not
hold together changes nothing, and the log says why once. A renewal that replaces the certificate before the key applies at the next look. Whether a certificate is asked for or required
stays as at the start.

### Certificates taken back

**Revoked client certificates** (`--tls-client-crl`): rustls' own policy, unchanged. Every certificate of the chain is checked but the authority's. One that no list covers is refused, as is
one whose list has a bad signature. A list past its `nextUpdate` still counts, so an authority that stops publishing leaves its last list in force.

**Client certificates checked by OCSP** (`--tls-client-ocsp`, `crates/http/src/ocsp.rs`). `OcspVerifier` verifies the chain with the lists first: a certificate that a list revokes is refused
whatever OCSP says. Then it asks about the client's own certificate, inside the handshake:

- It posts to the first `http://` responder that the certificate names, with a SHA-1 `CertID` and a nonce. The address is read after the chain is verified, so an authority signed it.
- **An answer counts** when it is signed by the issuer, or by a responder that the issuer certified for OCSP signing and that is valid now; when it is about this certificate; when its times
  hold within 5 minutes; and when its nonce, if any, is the one sent.
- `good` lets in. `revoked` and `unknown` refuse, in both modes.
- Without an answer that counts, `prefer` goes by the lists, and `require` refuses.
- With one, a certificate of the chain that no list covers is not refused.

| Limit | Value |
|---|---|
| time of one question, besides the name lookup | 5 s |
| an answer | 64 KiB, 4 certificates and 64 responses looked at |
| an answer kept | until its `nextUpdate`, an hour at most; 5 minutes without one |
| a failed question kept | 10 s |
| certificates kept | 4,096, through the renewals |

Not done: answers stapled by the client, OCSP over HTTPS, and questions about the authorities between. The log does not say why a certificate was refused.

Tests: `crates/mcp/tests/http_tls.rs`, `crates/http/src/ocsp_tests.rs`, `crates/http/tests/fuzz_smoke.rs`.

### Cryptography and algorithms

One provider, AWS-LC (`aws-lc-rs`), for every TLS connection served or made, the digests and the signatures. `install_crypto_provider` sets it; `crates/http/tests/tls_provider.rs` and
`deny.toml` keep a second one out. TLS uses rustls' defaults:

| | |
|---|---|
| Suites | AES-GCM and ChaCha20-Poly1305, with ephemeral keys |
| Key exchange, in order | X25519MLKEM768 (hybrid, post-quantum), secp384r1, X25519, secp256r1 |
| Signatures of certificates | RSA of 2,048 to 8,192 bits, ECDSA on P-256, P-384 and P-521, Ed25519, ML-DSA |

The hybrid key makes the first message of a TLS 1.3 client about 1.2 kB longer. A middlebox or an old server that expects it in one packet resets the connection or lets it time out.

## Trusted identity header

`crates/auth/src/proxy.rs`. `proxy.trusted` lists addresses and ranges, compared with the **address of the TCP connection**, never with `X-Forwarded-For`. An IPv4 address written as IPv6
counts as IPv4.

- The headers are oauth2-proxy's by default: `X-Forwarded-User`, `-Email` and `-Groups`, the groups separated by commas (`groups_separator`). Those of other proxies are in
  [identity providers](../server/identity-providers.md#a-sign-in-proxy).
- A user header from another address is a 400: it is never ignored in silence. A user that is empty, over 4,096 bytes or with a control character is a 400 too; such an e-mail or group is
  left out.
- An identity from a proxy has groups, never roles.
- `BICRAFT_GATEWAY_SCOPE_HEADER` is for the controller's pods. `crates/auth/src/scope.rs` reads a reader's model roles, user and custom data from it, for one workspace; anything not written
  exactly so is a 400, never "no roles". A reader without a scope, a scope for another workspace, or one given to an editor closes the workspace. The rest is in
  [the gateway](kubernetes.md#the-gateway).

The proxy must remove these headers from what clients send, and be the only way in: nothing here can check that. Tests: `trusted_header_only_from_trusted_peers`,
`a_gateway_scope_opens_a_reader_or_nothing`, `trusted_header_from_trusted_and_untrusted_peers`.

## API tokens

`crates/auth/src/tokens.rs`. A token is `bct_` and 32 random bytes; the server knows its SHA-256 only. One made elsewhere needs 32 characters.

- **Why SHA-256, and no slow hash.** A slow hash protects passwords, which can be guessed. Nobody guesses 256 random bits, and a slow hash at each request would let anyone burn the
  processors.
- `find` compares with every entry, in constant time, and never stops at the first match.
- `watch_tokens` reads the files again every 5 seconds and compares the SHA-256 of their contents (`reload_tokens`). A file that does not parse changes nothing, and the log says why once.
  The tokens written in the settings file itself stay as they were. It is not a signal: `SIGHUP` already stops the server.
- Two entries with one name or one hash stop the start.

Tests: `api_tokens`, `constant_time_comparison_checks_every_byte`, `tokens_files_are_read_again_when_they_change`, `a_changed_tokens_file_applies_without_a_restart`.

## Workspace ACL

`crates/auth/src/acl.rs`. A `Grant` names a `Subject`, workspaces and an `Access`; [who each subject is](../server/auth.md#who-may-open-what) is told to people. Of the code:

- `user:` never matches an API token, nor `token:` anything else: a token named like a person is not that person.
- `email:` ignores the case of ASCII letters. Everything else compares exactly.
- **The highest access wins** (`Acl::access`), whatever the order and the source of the grants. No rule takes away. `Access` is ordered: reader, editor, owner.
- A grant on the command line is split at its last `=`, since groups of LDAP hold some; the model roles come after a `:`, which no workspace name has. In a role's name `%20`, `%2C`, `%3B`,
  `%3D` and `%25` are read back, and a broken escape or an empty name stops the start.
- Grants are read at the start only. A server with a way to sign in and no grant does not start.

Tests: `acl_subjects_and_parsing`, `owner_grants_rank_above_editors`, `a_reader_grants_text_names_model_roles`.

## Roles

| | Commands over MCP | Files | The viewer |
|---|---|---|---|
| reader | those that only read | `GET`, `HEAD`; else 403 | the saved files |
| editor | all that server mode allows | all | the workspace's session, unsaved edits included |
| owner | as an editor | as an editor | as an editor; ends [every login](#signing-out), makes and revokes [embed tokens](embedding.md) |

`--read-only` serves everyone as a reader (`State::served_access`). Behind the controller, an owner is an owner for the pod when embed tokens are on, else an editor. Who may ask which route
is a tested table: [who may do what](security.md#who-may-do-what).

**Each command says what it does.** `ServerPolicy::effect` in its row of `crates/engine/src/commands.rs` is an `Effect`; `Session::reader_check` applies it:

| `Effect` | A reader |
|---|---|
| `Mutating`, **the default** | refused, and the command is not listed |
| `ReadOnly { unless }` | allowed, unless the call names one of `unless`, even as `null`: `out`, which writes a file, or `allow_connectors`, which uses the network |
| `Opens` (`file.open`) | allowed; over HTTP it is private to the reader (below) |

So a new command is never open to readers by accident, and `every_command_has_a_deliberate_classification` (`crates/engine/tests/commands/roles_tests.rs`) fails until it is classified there.
The [list of commands](../agents/commands.md) shows the result.

Over HTTP, `tools.rs` adds what depends on the other people of a session:

- `edit.history`, `recovery.list` and `view.interactions` tell what the editors do: refused, and not listed (`EDITORS_COMMANDS`).
- `dax.cancel` stops the reader's own queries only, and is refused in a `batch`.
- `expected_revision` is for editors.
- A `batch` with one refused step runs nothing, and says which step. A refusal is a tool error, not an HTTP one.

Tests: `crates/mcp/tests/http_roles.rs`.

### What readers read

**Always a saved state, never an editor's unsaved work** (`crates/mcp/src/http/readview.rs`):

1. The workspace's own session, when it is clean, has the reader's file open and no document view saved it since. The check and the read are under one lock. This is the usual case, and costs
   no memory.
2. Else a **read-only copy** of the saved file, one for each file, shared by its readers: also while `model.refresh` runs, and when an editor's command has waited for a reader's long
   question.

A copy is loaded again when the file changed: each write through the server says so, and each read compares sizes, dates and, on Unix, inode numbers. `--viewer-copies` (1) copies at most;
when all are in use the answer is 503 with `Retry-After: 2`, never the unsaved session. A copy goes after 10 minutes unused. Each session has its own cache of answers, so a figure of an
unsaved state cannot reach a reader.

**A reader's `file.open` is private.** It names the file that this identity reads from now on, for 1,024 identities of a workspace at most, and touches neither the session nor its undo
history. Alone in its call: a `batch` that holds one is refused. Without it, a reader reads the file that the workspace has open: none after a restart, until an editor opens one.

Tests: `readers_and_editors_share_a_workspace`, `a_readers_file_open_is_private_and_keeps_the_editors_history`, `copies_reload_when_the_saved_file_changes`, `copies_are_capped_and_evicted`.

## Model roles

A reader's grant can name roles of the model. Everything the reader is told then comes through them: rows, names, values, sizes and times.

**Whom they hold** (`Acl::model_roles`). Readers only: editors and owners could change the roles, so a grant that gives them some stops the start, and someone who is also an editor is not
held. The roles of all the matching grants are united, and a grant without roles never lifts those of another. A grant names 1 to 64 roles of 256 characters at most.

**The user and the custom data.** `USERPRINCIPALNAME()` and `USERNAME()` give the e-mail, else the subject (`Identity::user_name`). `CUSTOMDATA()` gives the grant's `custom_data`: 1 to 1,024
characters, with `model_roles` only. Two grants that give two texts leave no right answer: 403, naming neither.

### How roles reach the engine

`served_roles(ServedRoles { roles, user, custom_data })` in `crates/engine/src/call_scope.rs` holds them **on the thread that runs the request**, until its guard is dropped. Each request
sets its own, so nothing is left in a session that several people share. `Session::security_now` then gives what every evaluation applies:

- the server's roles, narrowed by [View as](interface.md#view-as) when the reader chose some of them; another role, or another user, is refused;
- an error when the model lacks one of them. **Every read then fails**, as it does when a role's filter fails or when the engine refuses the roles together.

The rows are those of [row-level security](interface.md#view-as) and are cut out of each column when it is read ([rows the roles keep](engine.md#rows-the-roles-keep)). Over DirectQuery, the
roles' condition goes to the source, and the rows that come back are filtered here again. A visual may ask the source for groups only where the filters can be written whole: there the
condition is the guard, and a condition that names values names those judged here and no other ([how](../formats/model-objects.md)).

View as is answered from a declared aggregation table where the roles filter it as they filter the detail table. A server's reader never is: that table is hidden for them.

**A state is shared by those who see the same rows** (`crates/engine/src/preview_rls.rs`). A secured state holds the columns cut to the rows kept, and its own caches.

- Callers with the same roles share one. When a filter reads who the caller is, they share it only if it keeps exactly the same rows for them, compared one by one.
- An evaluation that reads the caller's name or text answers that caller alone, who has a state apart from then on (`ToldApart`).
- A session keeps 32 states, with a quarter of its memory budget together at most; the least recently used goes first. An edit or a refresh drops them. `dax.memory` and
  [the figures](../server/monitoring.md#every-series) count them.
- The viewer keeps a page's last snapshot by the roles, the user and the text too. What a paused report showed last is neither read nor written under roles.

How fast an answer comes can tell that someone with the same rows asked the same before; nothing tells who.

### What a held reader may ask

- **Over MCP**, six commands: `file.open`, `dax.evaluate`, `table.rows`, `visual.records`, `visual.rows` and `visual.export_data` (`MODEL_ROLES_COMMANDS`), and `list_commands`. Every other
  could read outside the roles. None may name `cache_abf` or `data_root`, which would put other data under the model.
- **The files** answer 403: they hold every row. The snapshot offers no download, and gives the reason.
- **In the viewer**, the report and its exports, but `model.document`, `file.convert` and `file.redact`.

### Names they are not told

`crates/engine/src/role_metadata.rs` makes a copy of the model without what the roles hide, for the snapshot, the `INFO` functions and the names a query may use. A table or column is hidden
when every role of the reader hides it. Hidden with it, directly or through another such object:

| Hidden | Kept, without the expression |
|---|---|
| measures, those of the report included, calculated columns and tables, calculation items and functions computed from it | a measure's KPI, detail rows and format; a table's detail rows; a calculation group's selection expressions; an item's format |
| relationships, hierarchies, sort orders and perspective members that name it | |
| the translations of what is gone, the linguistic metadata, and every role | |

- Microsoft Learn restricts the measures, KPIs and detail rows that read a secured object, and is silent on the others: BIcraft hides them for the same reason.
- An expression that does not parse counts when its text names a hidden object. When the roles cannot be applied, the copy has no table.
- **No text of M nor of a calculated table's DAX, and no value of a data group** (`drop_row_texts`): a role filters rows, not the text that makes them. Under an author's own View as these
  texts stay, but for those that name a hidden object, which are found through the M parser (`m_leaks`).
- The snapshot has neither the model's validation, nor the saved DAX and TMDL tabs.
- **Tables of aggregations** hold sums over every row, so they are hidden like the rest (`aggregation_tables`).
- A visual that uses a hidden name keeps its place and shows an error that names nothing. A filter that uses one is not listed, and still applies: the visual shows the error, never the rows
  unfiltered. A bookmark applies whole, and what the page is told of it leaves the hidden names out.
- A name the roles hide answers as one the model does not have, without the closest names (`not_found.rs`). A query may define a column, a table or a measure under it.

### Values and sizes they are not told

- **Values the author wrote in the report** (`role_values.rs`): the items of a filter, a slicer's choice, excluded points, the colour of a member. One that no row of the reader holds is
  replaced by "(a value you cannot see)", which also stands for a value that no row at all holds. The filter applies as written. A bound on a number or a date is the author's rule and stays;
  so do titles, text boxes and names.
- **Why a role's filter failed**: the reason may quote a row. The reader is told that the roles cannot be applied, once, over a report without pages; the server's log has an event
  `model_roles` when the file opens or the report is read.
- **Sizes and times**: an answer has no `elapsed_ms`, no times in its `detail`, and does not quote what a source was asked. A refusal for want of memory gives no size and no table
  (`untold_sizes.rs`). That a question is refused may still depend on rows the reader does not see: they are in memory too.
- **See records** says how many filters it applied, not their text nor its query.

**What roles do not hide**, as in Power BI: a calculated table or column holds what its formula gave over every row at the last refresh, and a blank item can tell that a hidden row exists.

The app shows a banner with the number of roles, not their names (`served_banner` in `crates/ui/src/view_as.rs`). What waits for a decision is in
[G566](../gaps-open.md#g566-no-reader-sees-a-row-a-role-hides-2026-12-24).

**The test to run after any change here** is `crates/mcp/tests/http_viewer/unseen.rs`. It asks one report everything a client can ask, for six kinds of role, and compares with an evaluator
of its own; then it asks the same of a file whose hidden rows are others, and wants the same answers to the last count. The others: `model_roles_*` in `http_viewer.rs`,
`secured_states_tests.rs`, `role_values_tests.rs`, `untold_sizes_tests.rs`, `crates/engine/tests/report/ols_tests.rs`.

## The viewer in a browser

A browser cannot put a token on the opening of a page. It signs in by the headers of a proxy, or by a login link and its cookie. The routes are in
[the pages on a server](web-deployment.md#the-pages-on-a-server); `crates/mcp/src/http/viewer.rs` serves them.

### The login link and the cookie

1. `POST /w/<id>/view/login` with a credential, never with the cookie, so that a login cannot extend itself: `{url, expires_in: 60}`. The code is 256 random bits, kept as its SHA-256.
2. `GET /w/<id>/view/login/<code>` takes the code out, whatever happens next. It checks again that the token exists, that the session at the provider has not ended and that the grant is
   there, makes a login, and sends the browser to the page.
3. `bicraft_view=<64 hex>; Path=/w/<id>/; HttpOnly; SameSite=Lax`, and `Secure` over HTTPS. The value is 256 other random bits, kept as their SHA-256. A login lasts 12 hours, or 2 hours
   unused.

- **Where the cookie counts**: on the viewer's routes and on `GET` and `HEAD` of the files, for this workspace. Never on MCP, for a write, for `login`, nor on `api/session` and
  `api/control`. On the owner's three embed routes, only with the id and the token of the owner's own page.
- **Why a link and not the token in the address**: addresses stay in logs and histories. The code is worth nothing once used.
- **Why `Lax`**: a link opened from a mail comes from another site, and a browser does not send a `Strict` cookie on the redirect that follows. The `GET` routes change nothing, and the
  others need the checks below.
- At each request the login takes the current groups and roles of its API token, and ends when the token is gone or has another secret (`current_identity`). A login made with a provider's
  token outlives the token, up to its 12 hours, unless the provider says that the session ended.

Tests: `browser_login_with_a_one_time_url`, `a_planted_or_guessed_login_opens_nothing`, `a_login_ends_with_the_api_token_it_came_from`.

### CSRF

Each page gets a **view** of its own: an id (`?v=`, 128 bits) bound to the identity that opened it, and a token (128 bits). Another identity's view answers 404. What acts needs the token in
`X-Bicraft-Token`; the browser's `Origin`, when sent, must be the public address or an allowed origin, and `Sec-Fetch-Site`, when sent, `same-origin` (`bicraft_http::same_origin`): else 403.

A page is made only when a browser opens it as a document (`Sec-Fetch-Dest`), and a login link only for the server's own origin: another site's image or form would otherwise use up the
caller's room. A native client asks `POST api/session` with a credential, never with the cookie. Tests: `csrf_and_origin_checks_on_interactions`,
`another_site_makes_no_view_no_link_and_no_file`.

### Signing out

`POST …/api/logout?v=<view>`, with the checks above, ends the login of the cookie, closes the page's view, clears the cookie and answers `{"ok": true, "ended": N}`. `N` is 0 for someone who
came by a proxy or a token: that session is not the server's. With `{"all": true}`, an owner ends every login of the workspace and the links not opened yet; anyone else gets 403.

The app's **Sign out** is an action of its shell (`Shell::sign_out`, `apps/bicraft-web/src/web.rs`), not a command: it ends the page's own HTTP login, which no engine session knows. Tests:
`logout_ends_the_browser_login`, `an_owner_ends_every_login_of_the_workspace`, `ending_every_login_ends_the_links_not_opened_yet`.

### A sign-out at the provider

OpenID Connect Back-Channel Logout, `crates/auth/src/logout.rs`. The provider posts a signed `logout_token` to `/oidc/backchannel-logout`: 32 KiB at most, 404 when no issuer lists its
`backchannel_logout_clients`.

- **Checked**: the signature by the issuer's keys, `iss`, the times (`exp` and `iat` required), `aud` (one of those clients), the logout event, no `nonce`, and `sid` or `sub`. A refused one
  is a 400 and counts as a failed sign-in. A logout token is never an access token.
- **Ended**: the logins and links made with that session's tokens, and the tokens themselves (401 `token not active`). The session is the `sid`; when either side has none, every session of
  the person (`sub`) begun until then.
- **Remembered**: 4,096 sessions for each issuer, 24 hours. With `--viewer-logins-dir` they are in `ended-sessions.json` there (names of sessions and people at the issuer, never a token): a
  restart does not forget them, and the servers that share the folder take in within a second or so what one was told. Without it, after a restart a token of an ended session is good again
  until its `exp`; its logins stay ended.
- **Behind the workspace controller** the gateway takes the call at the same address and refuses the session's tokens from then on. It keeps them in a Secret that the chart makes empty
  (`--sign-outs`, `crates/controller/src/signouts.rs`), the newest within 900 KB: a controller that starts reads it before it lets anyone in, and two never lose each other's. What the
  cluster refuses to write is tried again every 2 s, and said in the log. Without the Secret they are in memory. A page already open there ends at the latest an hour after its stream began.

Tests: `a_logout_token_ends_its_session_only`, `crates/mcp/tests/http_viewer/signed_out.rs`, `a_sign_out_outlives_the_controller`.

### What an ended right closes

A page whose requests a sign-in proxy redirects to its own page reads that as a 401: the report leaves the screen and the page says that access has ended.

Every request is checked again, so nothing is answered to a right that ended; a view opened with editor access is refused to someone who is a reader by now (403). An open event stream looks
every second (`still_in`): it ends when the login ended, when the API token is gone or changed, or when the grant does. A provider's token and a proxy's headers can only be checked by a
request, so such a stream ends after an hour and the page opens another. Tests: `rights.rs`.

### Shares

One identity cannot use up what others need:

| What | In all | For one identity |
|---|---|---|
| login links | 1,024 on the server | 128; its oldest goes |
| logins | 4,096 on the server | 512; its oldest goes |
| views of pages | `--max-viewers` (256) a workspace | when full, the identity that holds the most gives up its oldest |
| exports waiting | 256 and 128 MB a workspace, 10 minutes | 8 a page; then as above |
| event streams | half of the connections | 32 a workspace |

Tests: `one_identity_does_not_take_every_login`, `one_identity_does_not_push_out_the_others_views`.

### Logins kept across restarts

Without `--viewer-logins-dir`, logins are in memory. With it, `viewer-logins.json` holds for each the SHA-256 of the cookie, the workspace, the identity, the SHA-256 of its API token, its
session at the provider and both ends (`logins.rs`). The file is its owner's only (`write_owner_only`). It is written at each login and logout, and at most once a minute as logins are used.
What is expired or malformed is dropped, and a damaged file starts empty with a warning. The links not opened yet are in it too. The folder may not be inside `--root`, whose files are
downloaded. Test: `logins_are_kept_across_a_restart_only_when_asked`.

**Servers that share the folder** know the same logins: a link asked for at one opens at another, once; a sign-out at one ends the login at all, open streams included, within a second or so.
What begins or ends is written under a lock (`viewer-logins.lock`), over what the others wrote. On a file system without locks two changes at the same moment may lose one, and the log says so.
A server that can no longer write there keeps the logins it knows, logs why once, and writes what it owes when it can.

### What a reader's snapshot leaves out

`readers_part` in `viewer.rs`. Several callers share a session, so a reader's snapshot has no last command, no recovery and no notes of an import: they tell what someone else did. A filter
card that the author hid has its field and its flags, not its condition. [An embedded report](embedding.md) leaves out more. Tests: `crates/mcp/tests/http_viewer/told.rs`, `access.rs`.

### What a reader finds again

[What is kept](interface.md#what-a-readers-view-keeps-between-visits), and how it is put back, is the engine's. Here (`keptviews.rs`), it is kept for one identity, workspace, file and set of
roles, user and custom data: the key is their SHA-256, and a file under `viewer-kept/` holds the values picked without a name. Editors, embedded frames, the page of `--ui html` and a server
without sign-in keep none.

4,096 states and 32 MiB at most, the oldest going first; 256 KiB for one; 90 days after the last change. Files are written within 2 seconds, and when the server stops. Tests:
`crates/mcp/tests/http_viewer/kept.rs`.

## Configuration

`auth_config` in `serve_cmd.rs` reads the file (`--auth-config`), then the variables, then the flags. Lists add up; the public address of a flag wins over the variable, which wins over the
file. An unknown field is an error, `comment` excepted: a typing mistake in a security setting must not pass. File names are relative to the settings file, which has 4 MiB at most. The flags
and variables are in [every setting](../server/settings.md#people-and-rights), an example in [the settings file](../server/auth.md#the-settings-file).

| Field | Holds |
|---|---|
| `public_url`, `scopes_supported` | the server's address, without a path; the scopes the challenge names (by default, those the issuers require) |
| `oidc` | a list of issuers, below |
| `proxy` | `trusted`, `user_header`, `email_header`, `groups_header`, `groups_separator`, `cert_header`; `null` turns the e-mail, the groups or the certificate off |
| `tokens`, `tokens_file` | API tokens here, or in a file that is read again |
| `acl` | grants: `subject`, `workspaces`, `access` (`editor` by default), `model_roles`, `custom_data` |
| `require_bound_tokens` | as the flag |
| `embed_origins`, `embed_secret_file` | [embedding](embedding.md) |

| Field of an issuer | Default |
|---|---|
| `issuer` | needed; an `https` address, or `http` on loopback |
| `audiences`, `required_scopes`, `required_claims` | none |
| `jwks_uri` | found by discovery |
| `algorithms`, `hmac_secret_file` or `hmac_secret_env` | the asymmetric ones, no secret |
| `leeway_secs`, `jwks_refresh_secs`, `jwks_min_refetch_secs` | 60, 3,600, 30 |
| `subject_claim`, `email_claim`, `groups_claim`, `roles_claim` | `sub`, `email`, `groups`, `roles`; `null` for no groups or no roles |
| `role_map` | none |
| `advertise` | `true`: named in the metadata |
| `introspection` | none; `endpoint`, `client_id`, `client_secret_file` or `client_secret_env`, `cache_secs` (60), `jwt` (`false`) |
| `backchannel_logout_clients`, `ca_file` | none |

`Authenticator::new` refuses a server that has no way to sign in, no grant, or an issuer twice. Tests: `configuration_errors`, `configuration_file`, `auth_from_flags_and_environment`.

## Rate limits

`crates/mcp/src/http/ratelimit.rs`: buckets of `B` requests that refill at `N` a minute. Both limits are off by default.

- `--rate-limit N[:B]`: each authenticated request takes one from its identity's bucket, on MCP, the files and the viewer alike. Two tokens are two identities; so are two embed tokens.
- `--auth-failure-limit N[:B]`: each failed sign-in takes one from its address's bucket, a request without a credential included. An empty one gives 429 before the credential is read. An
  IPv6 address counts by its /64.

The answer is 429 with `Retry-After`, code -31005 on MCP. 10,000 buckets are kept of each kind: the full ones go first, then the least recently used. Behind a proxy every request has the
proxy's address, so the second limit counts everyone together. Tests: `rate_limits_answer_429_with_retry_after`, and those of the file.

## What is kept, and how long

| What | How long | Lost at a restart |
|---|---|---|
| an issuer's keys | an hour, or until a token needs another | yes |
| an introspection answer | 60 s, never past the token's `exp` | yes |
| an OCSP answer | an hour at most | yes |
| API tokens, TLS files | looked at every 5 s | |
| grants, the settings, `BICRAFT_CA_FILE` | until the restart | |
| a session ended at its provider | 24 hours | unless `--viewer-logins-dir` |
| a login link; a login | 60 s; 12 hours, 2 unused | unless `--viewer-logins-dir` |
| what a reader left | 90 days | unless `--viewer-logins-dir` |
| a copy for readers | 10 minutes unused | yes |

Each process has its own of all of these: two servers do not share a login, a limit nor an ended session.

## Checked against real providers

The gate uses a provider written with it. `cargo xtask idp-check` runs the server and BIcraft's own OAuth client against real ones, on loopback, as black boxes (`xtask/src/idp_check/`). It
is not part of the gate, and skips a provider that is not named:

```sh
cargo xtask idp-check --keycloak keycloak-26.8.0 --oauth2-proxy ./oauth2-proxy --dex ./dex
```

Keycloak is an unpacked release and needs Java 21; the bound tokens also need `openssl`, the clocks `faketime`. The accounts, passwords and certificates are made for the run and never
printed.

| Checked | Keycloak 26.8.0 | Dex 2.47.0 |
|---|---|---|
| From the 401 to the issuer's metadata | yes | |
| Sign-in in a browser with PKCE, and refresh | yes | yes |
| Device code | yes | |
| Access by role; by group | yes; yes | no roles; yes |
| A session signed out: its token when introspected, its logins, another session of the person | yes | has none |
| Tokens signed RS256; PS256, ES256, ES384, EdDSA | yes; yes | yes |
| Another audience, none, an ID token, a refresh token | refused | another audience |
| Expired; clocks 30 s and 3 minutes off | yes | |
| Introspection of JWTs; of lightweight tokens; of opaque ones | yes; yes; through a gateway of the check's | yes |
| A new key while the server runs, a second one at once, one withdrawn | yes | a new key |
| Bound tokens on the server's own TLS | yes | has none |
| HTTPS under an authority of the run's | yes | |
| oauth2-proxy 7.13.0 in front: sign-in, editor, reader, sign-out | yes | |

Run on Linux on 2026-12-23 and 24. How to set each provider up is in [identity providers](../server/identity-providers.md).

## Left open

- No cloud provider was tried, and DPoP is refused: [G435](../gaps-open.md#g435-sign-in-not-checked-with-a-cloud-identity-provider-2026-12-23).
- Replicas share logins only when they share a folder (`--viewer-logins-dir`).
- Grants come from the settings only: no route gives a right.
