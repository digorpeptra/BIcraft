# Signing in and rights

Who may open which workspace, and what they may do there. The server has no page for this: you name people and rights in its
settings.

- [Three ways to sign in](#three-ways-to-sign-in)
- [Tokens](#tokens)
- [Who may open what](#who-may-open-what)
- [What each may do](#what-each-may-do)
- [Model roles: some rows only](#model-roles)
- [In a browser](#in-a-browser)
- [What a reader finds again](#what-a-reader-finds-again)
- [When a right ends](#when-a-right-ends)
- [Too many attempts](#too-many-attempts)
- [The settings file](#the-settings-file)
- [Limits](#limits)

## Three ways to sign in

They can be used together. Without any, the server answers its own computer only, and whoever uses it may edit everything.

| Way | For | How |
|---|---|---|
| **Tokens** | agents, scripts, a few people | a secret text for each, below |
| **Company account** (OpenID Connect) | people whose program can sign in by itself, services | the server checks the signed tokens of your provider: [identity providers](identity-providers.md) |
| **A sign-in proxy** | people in a browser | a proxy such as oauth2-proxy signs them in and tells the server who they are: [identity providers](identity-providers.md#a-sign-in-proxy) |

Every request is checked, and checked before the server looks for the workspace.

## Tokens

```sh
bicraft-cli serve token create --name ci --role agent --group bi-team
```

It prints the token once, for its owner, and an entry for the file you give with `--api-tokens tokens.json`:

```text
{"tokens": [{"name": "ci", "sha256": "…", "roles": ["agent"], "groups": ["bi-team"]}]}
```

- The file holds no token, only its SHA-256: whoever reads the file cannot sign in with it. Keep it outside `--root` all the
  same.
- Roles and groups are words of your own, to give rights to several tokens at once.
- **To change one**: add the new entry, give the new token, remove the old entry. The server reads the file again within 5
  seconds, without a restart; if it no longer parses, the former tokens stay and the log says why.
- A token made elsewhere (32 characters at least) gets its entry from `bicraft-cli serve token hash --name ci`, which reads it on
  standard input.

## Who may open what

A grant names someone, then workspaces separated by commas, or `*` for all:

```sh needs-server
bicraft-cli serve --root reports --api-tokens tokens.json \
  --owner-grant token:ana=shop --grant role:agent=shop,stock --reader-grant 'group:bi-team=*'
```

| Name | Who |
|---|---|
| `token:ci` | that token |
| `role:agent`, `group:bi-team` | whoever has this role or group: from the token's entry, the provider or the proxy |
| `email:ana@example.com` | that address, in capitals or not |
| `user:…` | the provider's own identifier of a person |
| `issuer:https://…` | everybody one provider signs in |
| `*` | whoever is signed in |

**Without a grant, a workspace is closed**, and answers as if it did not exist. There is no rule that takes away: someone in two
groups has the higher of the two rights. Grants are read at the start.

## What each may do

| | Reader (`--reader-grant`) | Editor (`--grant`) | Owner (`--owner-grant`) |
|---|---|---|---|
| read the reports, filter, drill | saved files | their session, unsaved work included | as an editor |
| export what they see | yes, as the report allows | yes | yes |
| download the files | yes | yes | yes |
| upload, delete | no | yes | yes |
| ask questions as an agent | commands that only read | every command [the server runs](server-mode.md#commands-that-never-run-here) | as an editor |
| [show a report in another site](embedding.md), end everyone's sign-in | no | no | yes |

- A reader is told nothing of what editors do: not their unsaved work, not their steps.
- Each command says itself whether it only reads; one that does not say is refused to readers. The [list of commands](../agents/commands.md)
  shows it.
- A batch with one refused command runs nothing.

## Model roles

A reader can be held to **roles of the model**, as in Power BI: they see the rows the roles keep, everywhere, exports included.
Add the roles after the workspaces:

```sh needs-server
bicraft-cli serve --root reports --api-tokens tokens.json \
  --reader-grant 'group:sales-west=sales:West' --reader-grant 'email:ana@example.com=sales:West,North'
```

In a role's name, write a space `%20`, a comma `%2C`, a semicolon `%3B`, an equals sign `%3D`, a percent sign `%25`.

- **Several grants add up**: whoever has `West` and `North` sees both. A grant without roles never lifts the roles of another.
- **Editors and owners are never held by roles**: they could change them. The start refuses a grant that tries.
- **It fails closed.** A role the model does not have, or a filter with an error, shows nothing, and says so.
- **What such a reader cannot do**: download a file, convert it, read the model's documentation, choose another role. An agent
  with such rights has the few commands that read figures through the roles.
- **What they are not told**: tables and columns the roles hide, and what is computed from them; the text of queries; values an
  author picked in a filter and that their rows do not hold; how long a question took.
- A banner over the report says that roles apply, and how many.

**One role for many people.** In a role's filter, `USERPRINCIPALNAME()` is the e-mail of who signed in, or their identifier when there
is none (a token's name). `CUSTOMDATA()` is a text you give with the grant, in [the settings file](#the-settings-file), for
instance a customer's number.

**What roles do not hide.** As in Power BI, a calculated table or column keeps what it computed over every row at the last
refresh. Use a measure, or secure that table too. BIcraft's analysis of the model names each one that shows a role
what it hides elsewhere.

## In a browser

With a sign-in proxy, people open `https://bi.example.com/w/shop/view/` and are signed in. Without one, hand out a link:

```sh needs-server
curl -X POST -H "Authorization: Bearer $TOKEN" https://bi.example.com/w/shop/view/login
```

The answer's `url` signs in whoever opens it first, as the owner of `$TOKEN`. It holds for 60 seconds and for one use: send it
like a password. The browser then keeps a cookie for this workspace alone, for 12 hours at most, or 2 hours unused. The cookie
opens the report and downloads files; it never edits, uploads or drives an agent's tools.

**Sign out** is at the bottom of the window. An owner ends every sign-in of the workspace, for instance after someone left:
send `{"all": true}` to `/w/shop/view/api/logout`, from their own page. With a proxy, sign out at the proxy.

## What a reader finds again

A signed-in reader who comes back finds the page, the slicers and the filters as they left them, for 90 days; **Reset view** goes
back to the report as saved. It is theirs alone, and does not follow them under other roles. People who share a token share
this too. A report whose settings forbid saved filters opens as its author left it.

A restart forgets it, and signs every browser out, unless `--viewer-logins-dir DIR` names a folder outside `--root`. What is
written there holds no usable secret: the sign-ins as SHA-256, and the values picked, without a name. Several servers given the
same folder share the sign-ins: who signs in or out at one does at all of them, within about a second.

## When a right ends

| What happens | What follows |
|---|---|
| a token leaves the file, or gets another secret | refused at the next request; browsers signed in with it are out within seconds |
| a person signs out, or an owner ends every sign-in | their open pages close within a second or so |
| a provider's token expires | refused; a browser signed in with it lasts up to 12 hours, unless the provider [tells the server](identity-providers.md#when-someone-signs-out) |
| a grant changes | at the next start of the server |

The page then drops the report and says that access has ended.

## Too many attempts

Both are **off by default**; set them, or let the proxy in front do it:

- `--rate-limit 600:100`: 600 requests a minute for each person, 100 in one go.
- `--auth-failure-limit 10`: 10 failed sign-ins a minute for each address. Behind a proxy all come from its address: count for
  everyone, or leave it to the proxy.

Past them the answer is 429, with the time to wait.

## The settings file

Everything here can stand in one JSON file, `--auth-config auth.json`; some things only there. Settings add up: the file, then the
variables, then the options. A field with a typing mistake stops the start.

```json
{
  "public_url": "https://bi.example.com",
  "tokens_file": "tokens.json",
  "oidc": [{"issuer": "https://login.example.com", "audiences": ["bicraft"],
            "email_claim": "email", "groups_claim": "groups", "roles_claim": "roles",
            "role_map": {"BIcraft.Editor": ["editor"]}, "required_claims": {"tenant": "42"}}],
  "acl": [
    {"subject": "role:editor", "workspaces": "*"},
    {"subject": "token:ana", "workspaces": ["shop"], "access": "owner"},
    {"subject": "group:west", "workspaces": ["shop"], "access": "reader", "model_roles": ["West"], "custom_data": "7"}
  ]
}
```

`access` is `editor` when it is not said. `custom_data` needs `model_roles`; someone whom two grants give two different texts is
refused. The options and variables are in [every setting](settings.md#people-and-rights).

## Limits

- Rights change in the settings only: an owner cannot give them from the app.
- Each server process counts requests for itself, and keeps sign-ins for itself unless several share a `--viewer-logins-dir`.
- Whoever is held to no role sees every row: roles are yours to give.
- Checked with Keycloak, Dex and oauth2-proxy; not yet with a cloud provider.

How each check is done, and what was tested: [the note for developers](../dev/auth.md).
