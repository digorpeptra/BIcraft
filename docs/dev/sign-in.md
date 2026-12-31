# Signing in to data sources

Status: implemented 2026-12-01 (G68, G69, the OAuth sign-in row of G46). Code: the OAuth 2.0
client in `crates/auth/src/signin.rs` and `signin_store.rs` (`bicraft-auth`), the session's
sign-ins and the commands in `crates/engine/src/signin.rs`, the `FEDAUTH` and SSPI logins in
`crates/sqlserver` (`login.rs`, `conn.rs`, `sspi.rs`), the dialog in
`crates/ui/src/source_settings.rs`. This note is about the **client** side: BIcraft signing in
to a data source. The server side (`bicraft-cli serve` validating callers' tokens) is
[auth.md](auth.md).

**Sources.** RFC 6749 (OAuth 2.0), RFC 7636 (PKCE), RFC 8252 (OAuth for native apps: loopback
redirect), RFC 8628 (device authorization grant), OpenID Connect Core 1.0 §3.1.3.7; Microsoft
Learn, *Microsoft identity platform* (the v2.0 authorize, token and device code endpoints,
`.default` scopes, public client applications and `http://localhost` redirect URIs) and
*Microsoft Entra authentication with Azure SQL* (the `https://database.windows.net/.default`
scope); `[MS-TDS]` 2.2.6.4 (`LOGIN7`: `FeatureExt`, `FEDAUTH`, `SSPI`), 2.2.6.5 (`PRELOGIN`:
`FEDAUTHREQUIRED`, `NONCEOPT`), 2.2.6.8 (SSPI message), 2.2.7.22 (`SSPI` token); `[MS-NLMP]` for
the NTLM messages of the test server. Tested only against local test servers: a provider of our
own (`bicraft_auth::fake_provider`), the scripted TDS server and the test HTTP server; the OAuth
client itself (browser flow, refresh, device code) also against Keycloak and Dex, below. No real
tenant, Azure SQL database, SharePoint site or domain controller was used.

## Organizational account (Microsoft Entra ID)

`source.sign_in {server | url, flow?, client_id?, tenant?, authority?, scope?, remember?, wait?}`
([mcp.md](mcp.md), *Get data*), or Home › Data source settings › select a source › **Sign in…**.
`kind: "kusto"` with `server` signs in to an Azure Data Explorer cluster (2026-12-14, G21;
[formats/kusto.md](../formats/kusto.md)); its sign-in is keyed by the cluster's host.
`kind: "analysisservices"` with `server` signs in to an Analysis Services HTTP endpoint, the URL of
`msmdpump.dll` (2026-12-15, G21; [formats/xmla.md](../formats/xmla.md)): the scope defaults to the
URL's host (`https://<host>/.default`), and the sign-in is keyed by the URL.
`kind: "azurestorage"` with `account` signs in to an Azure Storage account, Blob or Data Lake
(2026-12-14, G21; [formats/azure-storage.md](../formats/azure-storage.md)); its sign-in is keyed by
the account's name.
`kind: "resourcegraph"` (no `server`, `account` or `url`) signs in to Azure Resource Graph, the
session's one source (2026-12-15, G21; [formats/resource-graph.md](../formats/resource-graph.md)):
the scope defaults to Azure Resource Manager's, `https://management.azure.com/.default`.
`kind: "fhir"` with `url` signs in to a FHIR server (2026-12-16, G21, G58;
[formats/fhir.md](../formats/fhir.md)): keyed by its base URL, the scope `<base URL>/user_impersonation`
(Learn's FHIR connector page: the audience is the base URL), the token sent to that server only;
Get data's FHIR entry has the sign-in button too.
Get data's *Sign in with Microsoft Entra ID* section (one for every entry that shows it, G58)
runs `source.sign_in` for the entry's own source with the scope above, as the command palette
would: FHIR and Google BigQuery (Microsoft Entra ID) (2026-12-16); Intune Data Warehouse (v2)
(`{kind: web, url}`, Intune's API scope on an Intune host), OData feed (`{kind: odata, url}`),
Common Data Service (legacy) (`{kind: web, url}`), Dynamics 365 Business Central (`{kind: web,
url: https://api.businesscentral.dynamics.com/}`), Dataverse (`{kind: sqlserver, server}`, the
environment's own URL as scope) and the two Fabric entries (`{kind: sqlserver, server}` for the
host picked, `api.fabric.microsoft.com` then `fabric.microsoft.com`) since 2026-12-17; and, also
since 2026-12-17, Azure Data Explorer (`{kind: kusto, server}`), Azure Resource Graph and Azure
Cost Management (`{kind: resourcegraph}`), Azure Blob Storage, Azure Data Lake Storage Gen2 and
Azure Table Storage (`{kind: azurestorage, account}`), OneLake Files (`{kind: azurestorage,
account: onelake}`), Starburst (Microsoft Entra ID) (`{kind: starburst, server, scope}`, the
scope typed in the entry), SQL Server Analysis Services (`{kind: analysisservices, server}`),
Microsoft Outlook Calendar (`{kind: odata, url: https://graph.microsoft.com/}`) and the Azure
Synapse Analytics workspace (the host picked: Azure Resource Manager, `{kind: resourcegraph}`,
or `sql.azuresynapse.net`, `{kind: sqlserver, server: sql.azuresynapse.net}`), Cognite Data Fusion
(OData) (`{kind: odata, url}` for the origin of the host serving the project: a data model URL
typed as the identifier, else the CDF API URL, else `https://api.cognitedata.com`; a token for
the origin applies to the service under it) and Power BI datamarts (`{kind: sqlserver, server}`
for the endpoint typed, the Azure SQL scope).
The Azure Cost Management connector (2026-12-17, [formats/cost-management.md](../formats/cost-management.md))
uses this sign-in too: both reach Azure Resource Manager. So does the Azure Synapse Analytics
workspace connector's listing of workspaces and SQL pools (2026-12-17,
[formats/synapse-workspace.md](../formats/synapse-workspace.md)); its pools take the SQL Server
sign-in of the endpoint, else `{kind: sqlserver, server: sql.azuresynapse.net}`, kept for every
workspace's endpoints.
`kind: "salesforce"` with an optional `url` (the login URL, production's by default) signs in to a
Salesforce org (2026-12-15, G21; [formats/salesforce.md](../formats/salesforce.md)): the same browser
flow against the login URL's `/services/oauth2/authorize` and `/token`, with the consumer key of
the user's connected app (`client_id` or `BICRAFT_SALESFORCE_CLIENT_ID`), scope `api`, and
`redirect_port` to fix the loopback port the connected app's callback URL names; no device flow,
tenant or authority; keyed by the login URL.

| Step | What BIcraft does |
|---|---|
| Endpoints | `{authority}/{tenant}/oauth2/v2.0/authorize`, `/token`, `/devicecode`; authority `https://login.microsoftonline.com` (or `BICRAFT_SIGNIN_AUTHORITY`, for a sovereign cloud), tenant `organizations` (or a tenant id or domain, `BICRAFT_SIGNIN_TENANT`) |
| Client | a **public client** the organization registers in its tenant (no secret), redirect URI `http://localhost`, delegated permissions to the source; its id is `client_id` or `BICRAFT_SIGNIN_CLIENT_ID`. BIcraft ships no client id of its own. |
| Scopes | SQL Server: `https://database.windows.net/.default`, but `https://<host>/.default` for a Dataverse environment (`<org>.crm[N].dynamics.com`, its TDS endpoint: [formats/tds.md](../formats/tds.md) *Dataverse*); Azure Data Explorer: `https://<cluster host>/.default` (Learn, the Kusto REST API's authentication: the cluster is the token's audience); Azure Storage: `https://storage.azure.com/.default` (Learn, *Authorize with Microsoft Entra ID*: one resource for every account); a URL: `<scheme>://<host>/.default` (a Dataverse environment's Web API for `Cds.Entities`: its URL's host; Business Central: `https://api.businesscentral.dynamics.com/.default`, derived the same way from its API root, [formats/dynamics.md](../formats/dynamics.md)) (SharePoint Online: `https://<tenant>.sharepoint.com/.default`); `scope` overrides; `openid profile offline_access` are added (the account's name, a refresh token) |
| Browser flow (default) | a loopback listener on `127.0.0.1` (and `::1`, same port) on a free port; the authorization URL with `response_type=code`, `redirect_uri=http://localhost:<port>/`, a random `state` (16 bytes) and a PKCE `S256` challenge of a random verifier (32 bytes), `prompt=select_account`. The UI opens it in the system browser; the command's answer carries it (`authorize_url`) for the CLI and MCP clients. The listener answers only a `GET /` whose `state` matches (other requests get 400/404 and are ignored, 64 at most), then exchanges the code with the verifier. |
| Device flow | `flow: "device"`: the device code endpoint gives a user code and a verification page; the answer carries them (`user_code`, `verification_uri`), the dialog shows them; the token endpoint is polled at the provider's interval (`slow_down` adds 5 s), until approval, refusal or expiry. For machines without a browser. |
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
roots and an [organization's own](auth.md#an-organizations-own-authority), no proxy, 30 s timeout, 256 KiB answers, no redirects); `http://` only to a loopback host.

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
- `bicraft-engine` (`tests/model/signin_tests.rs`): Azure SQL sign-in in the browser, the query
  over `FEDAUTH`, no token in answers, `Debug` or the remembered record; a later session signs in
  from the remembered refresh token; a revoked refresh token asks to sign in again; sign out
  forgets both. A web source signed in with a device code sends the bearer token. The refusals.
- `bicraft-ui` (`src/tests/signin_ui_tests.rs`): Sign in… runs `source.sign_in`, the page is
  opened, the list follows the sign-in to *Signed in as …*, Sign out runs `source.sign_out`.

## The OAuth client against real providers

`cargo xtask idp-check` ([auth.md](auth.md#checked-against-real-providers)) runs this client against
Keycloak 26.8.0 and Dex 2.47.0 on loopback (2026-12-23): the browser flow with PKCE, the refresh, a
refresh after the sign-out (`invalid_grant`), and with Keycloak the device code. No fault was found in
it. `source.sign_in` itself addresses Microsoft Entra ID's paths, so these providers cannot be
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
tried. The organization's app registration (redirect URI `http://localhost`, public client
flows enabled for the device code, API permissions) is a prerequisite.
