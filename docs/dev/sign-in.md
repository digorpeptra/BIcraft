# Signing in to data sources: how

What a person does, what an administrator registers, the settings and where accounts are kept: [sign in to a data source](../guide/sign-in.md). What this page was before:
[the history](../history/sign-in.md).

This page is about BIcraft signing in to a source; people signing in to a BIcraft server are in [auth.md](auth.md).

| Part | Where |
|---|---|
| the OAuth 2.0 client and the store of sign-ins | `crates/auth/src/signin.rs`, `signin_store.rs` |
| the session's sign-ins, `source.sign_in`, `source.sign_out` | `crates/engine/src/signin.rs` |
| the token and Windows logins of SQL Server | `crates/sqlserver` (`login.rs`, `conn.rs`, `sspi.rs`) |
| the dialogs | `crates/ui/src/source_settings.rs`, and Get data's *Sign in with Microsoft Entra ID* section, one for every entry that shows it (`get_data.rs`) |

**Sources.** RFC 6749 (OAuth 2.0), RFC 7636 (PKCE), RFC 8252 (OAuth for native apps: loopback
redirect), RFC 8628 (device authorization grant), OpenID Connect Core 1.0 §3.1.3.7; Microsoft
Learn, *Microsoft identity platform* (the v2.0 authorize, token and device code endpoints,
`.default` scopes, public client applications and `http://localhost` redirect URIs) and
*Microsoft Entra authentication with Azure SQL* (the `https://database.windows.net/.default`
scope); `[MS-TDS]` 2.2.6.4 (`LOGIN7`: `FeatureExt`, `FEDAUTH`, `SSPI`), 2.2.6.5 (`PRELOGIN`:
`FEDAUTHREQUIRED`, `NONCEOPT`), 2.2.6.8 (SSPI message), 2.2.7.22 (`SSPI` token); `[MS-NLMP]` for
the NTLM messages of the test server. Only test servers were used, and Keycloak and Dex for the OAuth client:
[no real tenant](#what-needs-a-real-tenant-to-verify).

## Organizational account (Microsoft Entra ID)

`source.sign_in {kind?, server | url | account, flow?, client_id?, tenant?, authority?, scope?, remember?, wait?}`. Each kind is kept under one key, which its connector asks by:

| `kind` | Names | Key | Scope when none is given |
|---|---|---|---|
| `sqlserver` (also with `server` alone) | `server` | host, instance, port | Azure SQL's `https://database.windows.net/.default`; a Dataverse environment's own host; for `api.fabric.microsoft.com`, the Fabric API's |
| `web`, `odata`, `sharepoint` (also with `url` alone) | `url` | the URL: the longest signed-in prefix wins | the URL's host; Intune's API for an Intune host |
| `kusto` | `server` | the cluster's host | the cluster's host |
| `analysisservices` | `server`, the URL of `msmdpump.dll` | the URL | the URL's host |
| `azurestorage` | `account` | the account's name (`onelake` for OneLake) | `https://storage.azure.com/.default` |
| `resourcegraph` | nothing: one source, which Azure Cost Management and the listing of Synapse workspaces use too | one | `https://management.azure.com/.default` |
| `fhir` | `url` | the base URL; the token goes to that server only | `<base URL>/user_impersonation` |
| `starburst`, `bigquery` | `server`; nothing | host; one | none: the organization's own application names it |
| `salesforce` | `url`, the login URL, production's when absent | the login URL | `api`, with the consumer key of a connected app; `redirect_port` fixes the loopback port; no device flow, tenant or authority |

| Step | What BIcraft does |
|---|---|
| Endpoints | `{authority}/{tenant}/oauth2/v2.0/authorize`, `/token`, `/devicecode`; authority `https://login.microsoftonline.com` (or `BICRAFT_SIGNIN_AUTHORITY`, for a sovereign cloud), tenant `organizations` (or a tenant id or domain, `BICRAFT_SIGNIN_TENANT`) |
| Client | a **public client** the organization registers in its tenant (no secret), redirect URI `http://localhost`, delegated permissions to the source; its id is `client_id` or `BICRAFT_SIGNIN_CLIENT_ID`. BIcraft ships no client id of its own. |
| Scopes | those above, or `scope`; `openid profile offline_access` are added (the account's name, a refresh token) |
| Browser flow (default) | a loopback listener on `127.0.0.1` (and `::1`, same port) on a free port; the authorization URL with `response_type=code`, `redirect_uri=http://localhost:<port>/`, a random `state` (16 bytes) and a PKCE `S256` challenge of a random verifier (32 bytes), `prompt=select_account`. The UI opens it in the system browser; the command's answer carries it (`authorize_url`) for the CLI and MCP clients. The listener answers only a `GET /` whose `state` matches (other requests get 400/404 and are ignored, 64 at most), then exchanges the code with the verifier. |
| Device flow | `flow: "device"`: the device code endpoint gives a user code and a verification page; the answer carries them (`user_code`, `verification_uri`), the dialog shows them; the token endpoint is polled at the provider's interval (`slow_down` adds 5 s), until approval, refusal or expiry. For machines without a browser. |
| As a service | `flow: "service"`, for what nobody attends (`crates/auth/src/service.rs`; Microsoft Learn, *OAuth 2.0 client credentials flow*, *certificate credentials*): `grant_type=client_credentials` with the application's secret (`BICRAFT_SIGNIN_CLIENT_SECRET`, or the file `_FILE` names), or with a token for 10 minutes signed PS256 by the key of its certificate (`BICRAFT_SIGNIN_CLIENT_CERTIFICATE_FILE`, a PEM of both; `x5t#S256`). It needs a tenant of its own and asks for `<resource>/.default`. The secret is read from the environment only, is no parameter, and is kept in memory; nothing is remembered, and a token that ends is asked for again. The command answers once it is signed in. |
| Background | the flow runs on its own thread (10 minutes at most); `source.settings` shows `sign_in.state` (`pending`, `signed_in`, `failed`); `wait: <seconds>` blocks the command until it ends. A new sign-in to the same source cancels the previous one. |
| Use | SQL Server: `LOGIN7` with the `FEDAUTH` feature extension (below); Azure Data Explorer: `Authorization: Bearer` on every request to the cluster (a token stored with `source.credentials {kind: kusto}` comes first); Azure Storage: `Authorization: Bearer` on every request to the account (a key or token stored with `source.credentials {kind: azurestorage}` comes first); Web, OData, SharePoint: `Authorization: Bearer`, for every URL under the signed-in prefix (the longest prefix wins; a credential stored with `source.credentials` for the URL comes first). |
| Renewal | an access token within 2 minutes of expiry is renewed with the refresh token (`grant_type=refresh_token`) when a connector needs it; a rotated refresh token replaces the kept one. A refused renewal fails the query with "the sign-in to … has expired and could not be renewed (…): sign in again". |
| One credential per source | `source.sign_in` clears what `source.credentials` stored for the source; Clear Permissions and Sign out run `source.sign_out`. |

The account name shown (`Signed in as …`) is the ID token's `preferred_username`, `upn` or
`email`, read without checking the signature: it is only displayed, and the token came straight
from the token endpoint over TLS (OpenID Connect Core §3.1.3.7).

### Where sign-ins are kept

Access tokens live in the session's memory only. With `remember` (the default; the dialog's
*Stay signed in*), the refresh token, the endpoints, the client id, the scopes and the account
name are also kept, so a later session signs in without asking (its first query renews the
access token; `source.settings` shows `flow: "remembered"`):

| OS | Store |
|---|---|
| Windows | the **Windows Credential Manager** (generic credentials of the user, protected by Windows with the user's logon), through `windows-native-keyring-store`; one record is split into credentials of at most 2,400 bytes (`<record>.<n>.bicraft-sign-in`, the Credential Manager's limit is 2,560) |
| macOS, Linux and others | one file per source in `~/Library/Application Support/BIcraft/sign-ins/` on macOS (the Keychain is not used), `$XDG_CONFIG_HOME/bicraft/sign-ins/` (else `~/.config/bicraft/sign-ins/`) elsewhere, the folder `0700`, each file `0600`, written to a temporary file then renamed. **Not encrypted**: without an OS secret store, a key kept beside the file would protect nothing more than its permissions do (the Secret Service over D-Bus would need a D-Bus stack; not added). |

Records are named by a SHA-256 of the source's kind and normalized name, so no URL or server
name appears in a credential's or file's name. `source.sign_out` deletes the record.

### What never leaves

Tokens, codes and verifiers have a `Debug` that hides them; answers (`source.sign_in`,
`source.settings`), errors, the recovery journal (`Replay::Skip`), the model's files and logs
never hold one; an error from the provider shows its code and the first line of its
description. Both commands are refused in server mode (a shared session would lend its
sign-in to every user) and to readers. Requests go over HTTPS (rustls with the bundled Mozilla
roots, the system's and an [organization's own](auth.md#an-organizations-own-authority)), through the [company's proxy](proxy.md) when there is one, with a 30 s timeout, 256 KiB
answers and no redirects; `http://` only to a loopback host.

## SQL Server: the access token in TDS

With a sign-in for the server (keyed like `source.credentials`: `host[\instance][,port]`, lower
case), the connector logs in with the token, `[MS-TDS]`:

| Message | BIcraft |
|---|---|
| `PRELOGIN` | adds `FEDAUTHREQUIRED` (0x06) = 0x01 |
| `LOGIN7` | no user name or password; `OptionFlags3.fExtension`; `ibExtension` points at a DWORD holding the offset of the feature block, placed after the variable data: `FEDAUTH` (0x02), its length, options `bFedAuthLibrary = SecurityToken (0x01) << 1 \| fFedAuthEcho` (the echo of the server's `FEDAUTHREQUIRED`), the token's byte length, the token in UTF-16LE, the server's 32-byte `NONCEOPT` when it sent one; then the terminator 0xFF |
| Answer | `FEATUREEXTACK` is read and skipped; a refused token is SQL Server's login failure (18456), a credentials error whose message never holds the token |

## SQL Server: Windows authentication

`source.credentials {server, authentication: "windows", user?, password?}`, or Edit
Permissions › *Windows: use my current credentials* / *use alternate credentials*:

- **Current user** (no `user`): Windows' own SSPI with the `NTLM` package produces the tokens,
  so BIcraft never sees a password. Windows only (elsewhere the command says to give an account).
- **Another account** (`user` as `DOMAIN\user` or `user@domain`, `password`): an NTLMv2 client in
  Rust, on any OS.
- `LOGIN7` sets `OptionFlags2.fIntSecurity` and carries the NTLM `NEGOTIATE` in its SSPI field;
  each `SSPI` token of the server (the `CHALLENGE`) is answered with an SSPI message (packet type
  0x11, the `AUTHENTICATE`), at most 4 rounds, the SPN `MSSQLSvc/<host>:<port>`.
- Both come from the `winauth` crate (MIT/Apache-2.0; its Windows part wraps `secur32` with
  winapi, so BIcraft keeps `unsafe_code = "forbid"`); its calls run under `catch_unwind`.
- **Kerberos is not offered**: SSPI is asked for NTLM, which SQL Server accepts unless NTLM is
  disabled in the domain or the server requires Kerberos (then the login fails). No
  pure-Rust Kerberos client fit (`sspi` needs an async stack and pre-release crates).

## Web, OData and SharePoint: a Windows account

`source.credentials {kind: "web", url, authentication: "windows", user, password}`, or *Windows account* in the
Authentication list of Get data and of Edit Permissions: NTLMv2 over HTTP, as the Open Specification `[MS-NTHT]`
frames it (`Message::by_ntlm` in `crates/webdata/src/http.rs`, `Ntlm` in `crates/env/src/authority/sign_in.rs`,
which the sign-in on a proxy shares).

- `user` is `DOMAIN\user`, `user@domain` or an account of the server's own. The password is never sent.
- The connection is what is signed in: each request has its own, which no other request uses. It takes two round
  trips. The first message goes with a `GET` without the body, so a server that asks for no sign-in reads a body once.
- A refused account gives the server's 401 after one try: more could close the account.
- A challenge whose parts lie outside it is refused before the crate that reads it sees it.
- A server that offers `Negotiate` alone (Kerberos) is named as such. Not offered either: the signed-in Windows user
  without a password, and channel bindings (a server whose Extended Protection is *Required* refuses the sign-in).

## Tests

- `bicraft-auth` (`signin::tests`, `signin_store::tests`): PKCE (RFC 7636's example), the browser
  flow against the local provider with a forged redirect ignored, refresh and rotation, timeout
  and cancel, the device flow with polling until approval; records round-trip; on Windows a
  record longer than one credential round-trips through the user's Credential Manager and is
  removed; on Linux files are `0600`.
- `bicraft-sqlserver` (`tests/fake_tds.rs`): a `FEDAUTH` login (the echo bit, no login name), a
  refused token without its text in the error; an NTLM login with a domain account (the test
  server sends its own `CHALLENGE` and checks the `AUTHENTICATE`'s names); on Windows, a login as
  the signed-in user checked by Windows' SSPI on both sides.
- `bicraft-auth` (`service::tests`): a service by its secret and by its certificate, whose signature the local provider checks.
- `bicraft-engine` (`tests/model/signin_tests.rs`): Azure SQL sign-in in the browser, as a service, the query
  over `FEDAUTH`, no token in answers, `Debug` or the remembered record; a later session signs in
  from the remembered refresh token; a revoked refresh token asks to sign in again; sign out
  forgets both. A web source signed in with a device code sends the bearer token. The refusals.
- `bicraft-ui` (`src/tests/signin_ui_tests.rs`): Sign in… runs `source.sign_in`, the page is
  opened, the list follows the sign-in to *Signed in as …*, Sign out runs `source.sign_out`.

## The OAuth client against real providers

`cargo xtask idp-check` ([auth.md](auth.md#checked-against-real-providers)) runs this client against
Keycloak and Dex on loopback: the browser flow with PKCE, the refresh, a
refresh after the sign-out (`invalid_grant`), and with Keycloak the device code. `source.sign_in` itself addresses Microsoft Entra ID's paths, so these providers cannot be
named there; what they ask of any client of this kind:

- Keycloak matches the redirect's path: register `http://localhost/` (any port), not `http://localhost`.
- The person needs the realm role `offline_access` (a default role), since BIcraft asks for that
  scope; else Keycloak answers `not_allowed`.
- A Keycloak client that requires PKCE wants a challenge with the device code too, which RFC 8628
  does not have and BIcraft does not send: use a client without that requirement for the device flow.

## What needs a real tenant to verify

The Entra endpoints, scopes and error codes are from Microsoft Learn and were exercised only
against our provider; Azure SQL's `FEDAUTH` acceptance (including servers that send a nonce),
SharePoint Online and Dataverse tokens (OData, and the TDS endpoint's resource), an Azure Data Explorer cluster's and an Azure Storage account's acceptance of the token, sovereign-cloud authorities, conditional access
prompts in the browser, and NTLM against a real SQL Server and domain controller were not
tried.
