# Identity providers

How to let people and services sign in to the [server](README.md) with the account they already have. What they may do then is in
[rights](auth.md#who-may-open-what).

- [Which way](#which-way)
- [What the server checks](#what-the-server-checks)
- [Microsoft Entra ID](#microsoft-entra-id)
- [Google](#google)
- [Keycloak](#keycloak)
- [Okta](#okta)
- [Auth0](#auth0)
- [Dex](#dex)
- [A sign-in proxy](#a-sign-in-proxy)
- [Tokens that cannot be read](#tokens-that-cannot-be-read)
- [When someone signs out](#when-someone-signs-out)
- [Limits](#limits)

## Which way

- **People in a browser**: put a [sign-in proxy](#a-sign-in-proxy) in front. The server has no sign-in page of its own.
- **Agents, programs and services** that get a token from your provider: name the provider with `--oidc-issuer`, or in
  [the settings file](auth.md#the-settings-file) for more.

The examples assume the server is at `https://bi.example.com`. Look up the names of the claims in your provider's
documentation: they change more often than this page.

## What the server checks

Of each token: that the provider signed it, that it has not expired (within a minute), and that it was **made for this
server**. For the last, its audience (`aud`) must be the server's address, the workspace's, or a name given with
`--oidc-audience`. A token without an audience is refused.

| Refusal | Usual cause |
|---|---|
| `token not issued for this resource` | the audience: the provider must be told to put it in |
| `issuer not accepted` | the `iss` of the token is not written exactly as `--oidc-issuer`: a final `/` counts |
| `insufficient_scope` | a scope asked for with `--oidc-scope` is missing |
| 404 on the workspace | signed in, without a grant |

The server must reach the provider over HTTPS to read its keys. It reads them again every hour, and at once when a token is
signed with a new one. If your provider's certificate comes from your company's own authority, see
[certificates](certificates.md#your-companys-own-authority).

## Microsoft Entra ID

Register an application for the server. Expose a scope (`BIcraft.Use`) and an application role (`BIcraft.Editor`), and set
`requestedAccessTokenVersion` to `2` in its manifest. Ask for tokens for this application, never for Microsoft Graph.

```json
{"public_url": "https://bi.example.com",
 "oidc": [{"issuer": "https://login.microsoftonline.com/TENANT-ID/v2.0",
           "audiences": ["APPLICATION-ID"],
           "subject_claim": "oid", "email_claim": "preferred_username",
           "roles_claim": "roles", "role_map": {"BIcraft.Editor": ["editor"]},
           "required_scopes": ["BIcraft.Use"], "required_claims": {"tid": "TENANT-ID"}}],
 "acl": [{"subject": "role:editor", "workspaces": "*"}]}
```

Groups arrive as identifiers, not names: `group:OBJECT-ID`.

## Google

Google's access tokens cannot be checked by others; its identity tokens can. Use them for services, and a sign-in proxy for
people.

```json
{"public_url": "https://bi.example.com",
 "oidc": [{"issuer": "https://accounts.google.com",
           "audiences": ["1234567890-abc.apps.googleusercontent.com"],
           "required_claims": {"hd": "example.com", "email_verified": "true"}}],
 "acl": [{"subject": "email:ana@example.com", "workspaces": "*"}]}
```

`hd` holds the server to your own domain.

## Keycloak

In the realm:

1. Make a **client scope** `bicraft`, with *Include in token scope* on, and in it an **Audience** mapper whose *Included Custom
   Audience* is `bicraft`. For groups, add a **Group Membership** mapper named `groups`, with *Full group path* off.
2. Add this scope, as a default one, to the clients people sign in with.
3. Give people a realm role, `bicraft-editor` for instance.

```json
{"public_url": "https://bi.example.com",
 "oidc": [{"issuer": "https://kc.example.com/realms/bi", "audiences": ["bicraft"],
           "roles_claim": "realm_access.roles", "required_scopes": ["bicraft"]}],
 "acl": [{"subject": "role:bicraft-editor", "workspaces": "*"}]}
```

Keys of the kind ES512 are not read. Keycloak's *lightweight access tokens* work only when the server
[asks about each token](#tokens-that-cannot-be-read).

## Okta

With a custom authorization server, and a `groups` claim added to its tokens:

```sh needs-server
bicraft-cli serve --root reports --public-url https://bi.example.com \
  --oidc-issuer https://example.okta.com/oauth2/default --oidc-audience api://default --oidc-scope bicraft \
  --grant 'group:BI Team=*'
```

## Auth0

The issuer ends with a slash, and permissions take the place of roles:

```json
{"public_url": "https://bi.example.com",
 "oidc": [{"issuer": "https://example.eu.auth0.com/", "audiences": ["https://bi.example.com"],
           "roles_claim": "permissions", "required_scopes": ["use:bicraft"]}],
 "acl": [{"subject": "role:edit:workspaces", "workspaces": "*"}]}
```

A claim with a name of your own works too: `"groups_claim": "https://example.com/groups"`.

## Dex

Give the server a client of its own, name the clients people sign in with in its `trustedPeers`, and have them ask for the scope
`audience:server:client_id:bicraft` besides `groups` and `email`:

```yaml
staticClients:
  - {id: bicraft, name: BIcraft, secretEnv: SERVER_CLIENT_SECRET, trustedPeers: [cli]}
  - {id: cli, name: Command line, public: true}
```

```sh needs-server
bicraft-cli serve --root reports --public-url https://bi.example.com \
  --oidc-issuer https://dex.example.com/dex --oidc-audience bicraft --grant 'group:bi-team=*'
```

Dex gives no scope and no role: use groups, and leave `--oidc-scope` out.

## A sign-in proxy

The proxy signs people in with your provider and adds headers that say who they are. The server believes these headers **from the
proxy's address only**:

```sh needs-server
bicraft-cli serve --root reports --listen 0.0.0.0:7878 --public-url https://bi.example.com \
  --trusted-proxy 10.42.0.7 --reader-grant 'group:bi-team=*'
```

Two things are yours to make sure of:

- **the proxy removes these headers from what people send**, before it writes its own;
- **the proxy is the only way in**: a firewall, or a network policy, keeps others from the server's port. `--trusted-proxy` takes a
  range too (`10.42.0.0/16`): everything in it could then say who it is.

| Proxy | Headers | Options |
|---|---|---|
| oauth2-proxy | `X-Forwarded-User`, `-Email`, `-Groups` | none: these are the defaults |
| oauth2-proxy behind ingress-nginx (`auth-url`) | `X-Auth-Request-User`, `-Email`, `-Groups` | `--proxy-user-header X-Auth-Request-User`, and `--proxy-email-header`, `--proxy-groups-header` likewise; trust the ingress' address |
| Authelia | `Remote-User`, `Remote-Email`, `Remote-Groups` | the same three options |
| Pomerium | `X-Pomerium-Claim-Email`, `X-Pomerium-Claim-Groups` | the same three |
| Traefik with forward authentication | those of `authResponseHeaders` | the same three |

The user is often an opaque identifier: give rights by e-mail or by group. Groups are separated by commas.

**Signing out** at oauth2-proxy (`/oauth2/sign_out`) leaves the provider's own session open, so the next page signs the person in
again. Give it the provider's sign-out address, for Keycloak
`--backend-logout-url 'https://kc.example.com/realms/bi/protocol/openid-connect/logout?id_token_hint={id_token}'`.

## Tokens that cannot be read

Some providers hand out tokens only they can read. The server then asks the provider about each:

```json
{"oidc": [{"issuer": "https://kc.example.com/realms/bi", "audiences": ["bicraft"],
           "introspection": {"endpoint": "https://kc.example.com/realms/bi/protocol/openid-connect/token/introspect",
                             "client_id": "bicraft", "client_secret_file": "/etc/bicraft/introspection-secret",
                             "jwt": true}}],
 "acl": [{"subject": "group:bi-team", "workspaces": "*"}]}
```

With `"jwt": true` it asks about ordinary tokens as well: someone signed out or disabled at the provider is then refused within a
minute (`cache_secs`, 60), instead of at the token's expiry. Each request then depends on the provider answering. With Keycloak, the
client that asks (`bicraft` here) is a confidential one that the token's audience names, else every token is said inactive. The secret is
in a file or in a variable (`client_secret_env`), never in the settings themselves.

## When someone signs out

A provider that supports back-channel logout can tell the server. List the clients people sign in with, and give the provider
the address `https://bi.example.com/oidc/backchannel-logout`:

```json
{"oidc": [{"issuer": "https://kc.example.com/realms/bi", "audiences": ["bicraft"],
           "backchannel_logout_clients": ["my-cli"]}],
 "acl": [{"subject": "group:bi-team", "workspaces": "*"}]}
```

In Keycloak, the address goes in the client's *Backchannel logout URL*, with *Backchannel logout session required* on.

The person's browser sign-ins and tokens of that session end within a second or so. With `--viewer-logins-dir` a restart does
not forget it, and servers that share the folder tell each other; without it, each has to be told. The Helm charts let the
address through. The workspace controller keeps it in its cluster, through its own
restarts; a page already open there may last up to an hour.

## Limits

- Tried with Keycloak 26.8, Dex 2.47 and oauth2-proxy 7.13; Entra ID, Google, Okta and Auth0 follow their documentation and have
  not been tried.
- An interactive agent signs in by itself only with a provider that offers what it asks for, or with a client registered
  beforehand.
- Tokens bound to a key by DPoP are refused.

The checks, one by one, and what was run: [the note for developers](../dev/auth.md#oidc).
