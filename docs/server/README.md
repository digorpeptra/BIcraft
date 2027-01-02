# The BIcraft server

`bicraft-cli serve` puts a folder of reports on the network. People read them in a browser or in the app, and AI
agents open and edit them over MCP, each with their own rights. It is one program, without a database and without
Power BI: the reports stay files in your folder.

**What it is not yet.** A preview: read [what is not finished](../limits.md) before you rely on it. It has no page to
manage people or reports: rights come from its settings, reports from a folder. One process serves a workspace's
editors; several can serve its readers. No outside team has tested its security.

- [Start it, in five minutes](#start-it-in-five-minutes)
- [Read a report in a browser](#read-a-report-in-a-browser)
- [Connect an agent](#connect-an-agent)
- [Then, which page](#then-which-page)

## Start it, in five minutes

**1. The folder.** One subfolder is one **workspace**: who may open it may open every report in it. Its name is part
of the address (letters, digits, `.`, `_`, `-`).

```text
reports/
  shop/
    Shop.pbix
```

**2. A token for each person or agent.** A token is a long secret text that says who calls:

```sh
bicraft-cli serve token create --name ana
bicraft-cli serve token create --name agent
```

Give what each run prints after `token:` to its owner: it is not shown again. Put what follows `entry:` in
`tokens.json`, kept **outside** `reports`:

```text
{"tokens": [
  {"name": "ana", "sha256": "…", "roles": [], "groups": []},
  {"name": "agent", "sha256": "…", "roles": [], "groups": []}
]}
```

**3. The server.** Ana reads the workspace `shop`, the agent may edit it:

```sh needs-server
bicraft-cli serve --root reports --api-tokens tokens.json \
  --reader-grant token:ana=shop --grant token:agent=shop
```

It listens on this computer only, at `http://127.0.0.1:7878`, until you give it a certificate and a name
([on the network](web-deployment.md#on-the-network)). Ctrl+C stops it. To look around alone, `bicraft-cli serve --root
reports` is enough: without a list of people the server answers this computer only, and lets it edit everything.

**4. Is it there?**

```sh needs-server
TOKEN=bct_…                             # Ana's or the agent's
curl http://127.0.0.1:7878/readyz                                                   # ok
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:7878/w/shop/files/          # the workspace's files
```

## Read a report in a browser

A browser cannot send a token by itself. Ask for a link that signs it in, valid for a minute and for one use:

```sh needs-server
curl -X POST -H "Authorization: Bearer $TOKEN" http://127.0.0.1:7878/w/shop/view/login
# {"url":"http://127.0.0.1:7878/w/shop/view/login/3f…","expires_in":60}
```

Ana opens the link and is signed in, for 12 hours at most; afterwards she needs another link. She then goes to the report by
its name, an address she can keep:

```text
http://127.0.0.1:7878/w/shop/view/app/?report=Shop.pbix
```

Without `?report=`, she sees the report that an editor or an agent has open in the workspace. When nobody has opened one
([an agent's first call](#connect-an-agent) does), a computer shows an empty window and a phone the list of reports. Her
slicers and filters are hers; she can change nothing. An editor who follows the same address gets the report open to edit.

In the app, **File › Home › Connect to server** takes the address, the workspace and the token, and shows the reports.
For more than a few people, let them [sign in with their company account](auth.md#three-ways-to-sign-in) instead of tokens.

## Connect an agent

The address of the workspace for an agent is `http://127.0.0.1:7878/w/shop/mcp`, with the header `Authorization: Bearer
TOKEN`. In a client that reads a JSON configuration:

```json
{"mcpServers": {"bicraft": {"type": "http", "url": "http://127.0.0.1:7878/w/shop/mcp",
                            "headers": {"Authorization": "Bearer bct_…"}}}}
```

The server speaks the protocol's revision `2026-07-28` only: a client that knows older ones alone cannot connect
over HTTP (use `bicraft-cli mcp` on the same computer as the files). The same by hand, to see it answer:

```sh needs-server
curl http://127.0.0.1:7878/w/shop/mcp -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' \
  -H 'MCP-Protocol-Version: 2026-07-28' -H 'Mcp-Method: tools/call' -H 'Mcp-Name: open_file' \
  -d '{"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
        "name": "open_file", "arguments": {"path": "Shop.pbix"},
        "_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28",
                  "io.modelcontextprotocol/clientCapabilities": {}}}}'
```

A path is relative to the workspace. For another call, change `name`, `arguments` and the header `Mcp-Name`: `model_summary` with
`{}` then gives the tables and measures. The method `tools/list`, in the body and in `Mcp-Method`, without `Mcp-Name`, lists the
tools. A reader's token works here too, for the tools that only read. What each does is in [MCP server](../agents/mcp.md).

## Then, which page

| You want to | Page |
|---|---|
| start it on the network, watch it, stop it, serve many people | [Running the server](web-deployment.md) |
| decide who may open what, and hold a reader to some rows | [Signing in and rights](auth.md) |
| connect Entra ID, Google, Keycloak, Okta or a sign-in proxy | [Identity providers](identity-providers.md) |
| serve HTTPS, ask for client certificates | [Certificates](certificates.md) |
| know what a caller can never reach, and the limits on time, memory and disk | [What a session may reach](server-mode.md) |
| show a report inside your own site | [Embedding](embedding.md) |
| run it in containers | [Kubernetes](kubernetes.md) |
| start and stop workspaces on demand there | [The workspace controller](controller.md) |
| read its logs and metrics | [Watching the server](monitoring.md) |
| find a setting, its default and what it protects | [Every setting](settings.md) |
