# Sign in to a data source

A database or a web service asks who you are. BIcraft never writes the answer in the report, so a
report you send holds no password. A user name and a password are kept until you close BIcraft; a Microsoft account can stay
signed in on your computer.

## Give a user name and a password

1. Open the menu of **Home › Transform data** and click **Data source settings**, or take **File › Options and
   settings › Data source settings**.
2. Pick the source and click **Edit Permissions…**.
3. Choose the kind of account the source takes, and fill it in.

**Clear Permissions** forgets it. A refresh that lacks an account opens the same window by itself, and goes on once you
have answered.

## Use your company's Microsoft account

In the same window, click **Sign in…**. Your browser opens on Microsoft's page; come back to BIcraft once it says that
you are signed in. **Sign out** forgets the account.

It needs one thing first, once for the whole company: an administrator registers an application in Microsoft Entra ID
for BIcraft, as a public client with the redirect address `http://localhost` and the right to read the source (and with
public client flows allowed, for a sign-in by code). They give you its client id, which the window asks for.

This works for SQL Server and Azure SQL, SharePoint, OData and web addresses, Dataverse, Azure Data Explorer, Azure
Storage, Azure Resource Graph, Analysis Services over HTTP and Microsoft Fabric. Salesforce signs in the same way, with
the consumer key of a connected app.

## Use your Windows account on SQL Server

In **Edit Permissions…**, choose **Windows: use my current credentials** (on Windows), or
**Windows: use alternate credentials** with `DOMAIN\user` and a password, on any system.

A web address, an OData feed or a SharePoint site of your company's own servers takes one too: choose **Windows account**
in **Authentication**, and give `DOMAIN\user` or `user@domain` and the password. The password itself is never sent.

## From an agent

An agent connected to BIcraft ([how](agent.md)) runs these commands in its session, with the report open:

```json needs-app
{"command": "source.sign_in", "params": {"server": "sales.database.windows.net", "client_id": "the id you were given", "flow": "device"}}
```

`"flow": "device"` is for a computer without a browser: the answer gives a code and the page to type it on. Without it,
the answer gives the address to open. `source.credentials` gives a user and a password for the session, `source.settings` lists
the sources of the open report with what is known of each, and `source.sign_out`, with the same `server`, forgets.

### When nobody is there

For a refresh at night, the application signs in itself. The administrator gives it the right to read the source, and a secret or a
certificate. Put it where the command runs, never in the report or the command:

```sh needs-network
export BICRAFT_SIGNIN_CLIENT_ID=… BICRAFT_SIGNIN_TENANT=contoso.example BICRAFT_SIGNIN_CLIENT_SECRET_FILE=/run/secrets/bicraft
bicraft-cli run --open sales.pbix --save \
  --cmd 'source.sign_in={"server": "sales.database.windows.net", "flow": "service"}' \
  --cmd 'model.refresh={"allow_connectors": ["sqlserver"]}'
```

A single command such as `bicraft-cli refresh` takes its password from a variable instead:
[which one for each source](../agents/mcp.md#credentials).

## Settings

| Setting | Does | At first |
|---|---|---|
| The box *Stay signed in* | keeps the account for the next time | on |
| `BICRAFT_SIGNIN_CLIENT_ID` | the client id, so that nobody has to type it | none |
| `BICRAFT_SIGNIN_TENANT` | the company's tenant, by id or domain | any organization |
| `BICRAFT_SIGNIN_AUTHORITY` | Microsoft's address for a national cloud | `https://login.microsoftonline.com` |
| `BICRAFT_SIGNIN_CLIENT_SECRET`, or `BICRAFT_SIGNIN_CLIENT_SECRET_FILE` | the application's own secret, for a sign-in without anybody | none |
| `BICRAFT_SIGNIN_CLIENT_CERTIFICATE_FILE` | its certificate and private key instead, in one PEM file | none |
| `BICRAFT_SALESFORCE_CLIENT_ID` | the consumer key for Salesforce | none |

| System | Where accounts are kept |
|---|---|
| Windows | the Windows Credential Manager |
| macOS | `~/Library/Application Support/BIcraft/sign-ins`, files only you can read, not encrypted |
| Linux | `~/.config/bicraft/sign-ins`, files only you can read, not encrypted |

## Limits

- This was tried against test servers only: no real Microsoft tenant, Azure SQL database, SharePoint site or company
  domain yet.
- Kerberos is not offered. A server that refuses NTLM refuses BIcraft's Windows sign-in.
- On a BIcraft server nobody signs in to a source this way: the server's own settings give its accounts.

Signing in to a BIcraft server is another page: [signing in and rights](../server/auth.md). What is sent and kept, step
by step: [sign-in, for developers](../dev/sign-in.md).
