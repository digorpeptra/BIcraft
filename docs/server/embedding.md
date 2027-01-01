# Show a report in your own site

A report can appear inside a page of your intranet or of your application, in a frame. The people who look at it do not sign in to
BIcraft: your site asks the [server](README.md) for a short-lived **embed token** that opens that one report, and puts it in the
frame's address. They see the report alone, and can filter, drill and change page; they cannot edit, nor reach anything else.

- [Turn it on](#turn-it-on)
- [Ask for a token](#ask-for-a-token)
- [The frame](#the-frame)
- [Keep it open: a complete page](#keep-it-open-a-complete-page)
- [Export and print](#export-and-print)
- [End a token](#end-a-token)
- [What protects the report](#what-protects-the-report)
- [Behind Kubernetes' controller](#behind-kubernetes-controller)
- [Limits](#limits)

## Turn it on

Two settings, both off by default: which sites may frame a report, and the secret that signs the tokens.

```sh
bicraft-cli serve token embed-secret > embed.secret
```

```sh needs-server
bicraft-cli serve --root reports --public-url https://bi.example.com --api-tokens tokens.json \
  --owner-grant token:portal=sales \
  --embed-origin https://intranet.example.com --embed-secret-file embed.secret
```

An origin is `https://`, a name and maybe a port: no path, no `*`. Keep the secret out of `--root`, readable by the server only.
Your site calls the server as an **owner** of the workspace, here with the token named `portal`.

## Ask for a token

From your site's own server, **never from the page**: whoever holds the owner's token can do much more.

```http
POST /w/sales/view/embed-token
Authorization: Bearer <the owner's token>
Content-Type: application/json

{"file": "reports/sales.pbip", "ttl_secs": 900, "model_roles": ["East"], "user": "ana@example.com"}
```

```json
{"token": "bce_…", "expires_at": 1797400000, "expires_in": 900, "id": "3f9c…",
 "page": "https://bi.example.com/w/sales/view/embed/"}
```

| Field | Default | Meaning |
|---|---|---|
| `file` | needed | the report, by its path in the workspace |
| `ttl_secs` | 3600 | how long it holds: 60 s to 24 h |
| `model_roles` | none: **every row** | the [roles](auth.md#model-roles) the report is read through |
| `user` | none | what `USERPRINCIPALNAME()` returns, for a role that filters on the person; needs a role |
| `custom_data` | none | what `CUSTOMDATA()` returns, your customer's number for instance; needs a role |
| `export` | none | `["pdf"]`, `["data"]` or both ([below](#export-and-print)) |
| `lang` | the browser's | the language of the report's words, such as `fr-FR` |

The token is signed, **not encrypted**: whoever holds it can read the roles, the user and the custom data. Put no secret there.

An owner can also make one in the app, with the **Embed** button at the bottom of the window (it asks the roles, the exports and the language), or on the command line:

```sh
bicraft-cli serve token embed --secret-file embed.secret --workspace sales \
  --file reports/sales.pbip --ttl 900 --role East --user ana@example.com --allow-export pdf
```

## The frame

```html
<iframe src="https://bi.example.com/w/sales/view/embed/?page=Overview&tabs=0#token=bce_…"
        title="Sales overview" style="width:100%;height:640px;border:0"
        allow="clipboard-read; clipboard-write"></iframe>
```

The token comes after `#`: browsers do not send that part, so it stays out of every log. Never put it after `?`. Give the frame a
`title`: a screen reader says it.

| In the address | Meaning |
|---|---|
| `page=Overview` | the page to open, by name |
| `tabs=0` | hides the page tabs |
| `lang=fr-FR` | the language, when the token gives none |
| `play=20s` | the pages [turn by themselves](server-mode.md#a-report-on-a-wall-screen) |

## Keep it open: a complete page

Before a token expires, ask for a new one and post it to the frame: the reader keeps their page and their filters. This page does it
five minutes ahead. Your server answers `/embed-token` with the JSON of [the request above](#ask-for-a-token).

```html
<!doctype html>
<meta charset="utf-8">
<title>Sales</title>
<iframe id="report" title="Sales overview" style="width:100%;height:640px;border:0"></iframe>
<script>
const server = "https://bi.example.com";
const frame = document.getElementById("report");
async function fresh() {
  const r = await fetch("/embed-token", { credentials: "same-origin" });
  return r.json();                                  // {token, expires_in, id}
}
function renewBefore(expiresIn) {
  setTimeout(async () => {
    const t = await fresh();
    frame.contentWindow.postMessage({ type: "bicraft-embed-token", token: t.token }, server);
    renewBefore(t.expires_in);
  }, Math.max(60, expiresIn - 300) * 1000);
}
window.addEventListener("message", (e) => {
  if (e.origin === server && e.data && e.data.type === "bicraft-embed-token-result" && !e.data.accepted) {
    console.warn("BIcraft refused the new token:", e.data.reason);
  }
});
fresh().then((t) => {
  frame.src = `${server}/w/sales/view/embed/?tabs=0#token=${t.token}`;
  renewBefore(t.expires_in);
});
</script>
```

Post to the server's own address, never to `"*"`. The frame answers `{type: "bicraft-embed-token-result", accepted: true}`, or
`false` with a `reason`. It takes a token only from the page around it, at an origin you allowed, for the same report. A token for
someone else, with other roles or another user, is taken too: what the first person saw goes at once.

When access ends, the frame drops the report and says **Your access to this report has ended**. A token posted later brings it
back.

## Export and print

A frame exports nothing unless its token says so:

| In `export` | The frame offers |
|---|---|
| `"pdf"` | **Export to PDF** and **Print** |
| `"data"` | **Export data** on each visual, as the report's own setting allows |

The server refuses the rest, whatever the page asks. An export holds what this reader sees, through the token's roles. What is on
the screen can still be copied.

## End a token

```http
POST /w/sales/view/embed-revoke
Authorization: Bearer <the owner's token>
Content-Type: application/json

{"id": "3f9c…"}
```

Its open frames close at once. The owner's **Embed** window lists the tokens that still hold (`GET /w/sales/view/embed-tokens`),
with **Revoke**; it never shows a token again.

- **A restart forgets which tokens were ended**, unless `--viewer-logins-dir` names a folder. Several servers share the list when they
  share that folder.
- To end them all at once, change the secret and restart.

## What protects the report

- **One token, one report**, of one workspace, as a reader, for a day at most. It does not open the files, an agent's tools, nor another
  report, whose very name is not told.
- **Only your sites can frame it.** Every other page of the server refuses to be framed by anyone.
- **No cookie**: another site cannot use the reader's session.
- **The frame receives the report as drawn**, not its formulas, its queries, its roles nor its sources.
- **Without `model_roles`, the frame shows every row.** The server cannot guess whom you meant.
- The frame's page itself opens without a token and holds nothing: it says the same for a workspace that does not exist.

## Behind Kubernetes' controller

The same settings are values of the charts: `viewer.embed` for one workspace, `workspaces.pod.embed` for the
[controller](controller.md). A frame on a workspace that sleeps wakes it, once the gateway has checked the token, and says
meanwhile that the report is opening.

## Limits

- One report for a token: no list of reports, no tiles of several.
- A filter chosen in a frame is not kept for the next visit: the server does not know who it was.
- Tried in Chromium, Firefox and WebKitGTK; not in Safari itself. In WebKit, Print saves the PDF instead of opening the print window.
- Firefox may open a saved PDF in a tab of its own.
- The keyboard and the text for screen readers are tested; no screen reader has been tried.

Every route a token reaches, and the test of each: [the note for developers](../dev/embedding.md#security-model).
