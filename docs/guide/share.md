# Share a report on a server

Other people will read your report from one place, with its slicers and filters working, and without being
able to change it. The server is `bicraft-cli serve`; it runs on your computer for a trial, then on a machine
that stays on.

The server is a preview: read [what is not finished](../limits.md) before you rely on it.

![The report as a reader sees it, connected to the server](../images/guide/share.png)

## Prepare the folder

Make a folder `reports`, and in it one folder for each group of readers, for instance `shop`. Put the report
in it as a `.pbix`, which holds its data:

```text
reports/
  shop/
    Shop.pbix
```

Such a folder is called a workspace. Who may open a workspace may open every report in it.

## Try it on your computer

```sh
bicraft-cli serve --root reports
```

The command goes on running; Ctrl+C stops it. Without a list of readers, the server answers this computer
only, and whoever uses this computer may change the reports.

In BIcraft, click **File › Home › Connect to server**. The **Server URL** is `http://127.0.0.1:7878`, the
**Workspace** is `shop`, and the **Token** stays empty. Click **Connect**, then **Open a file…**, and pick
the report.

## Let people in

Each reader has a token, a long secret text that says who they are. This makes one for Ana:

```sh
bicraft-cli serve token create --name ana
```

It prints two lines. Give the text after `token:` to Ana, and to nobody else: it is not shown again. Copy the
text after `entry:` into a file `tokens.json`, kept outside the folder `reports`:

```text
{"tokens": [
  {"name": "ana", "sha256": "…", "roles": [], "groups": []}
]}
```

Then start the server for the network, with the name people will use for it and its certificate:

```sh needs-server
bicraft-cli serve --root reports --listen 0.0.0.0:7878 --public-url https://bi.example.com:7878 \
  --tls-cert bi.pem --tls-key bi.key \
  --api-tokens tokens.json --reader-grant token:ana=shop
```

`--reader-grant token:ana=shop` lets Ana read the workspace `shop` and change nothing. Without a certificate,
a token crosses the network in clear. The app trusts the certificates that browsers trust, not one you made
yourself: ask the people who run your network for one.

## What a reader does

Ana installs BIcraft as you did. She clicks **Connect to server…**, types the address, `shop` and her token, and clicks **Connect**.
She sees the reports of the workspace and picks one. Her slicers and filters are hers alone.

When the file changes on the server, for instance after [a refresh on a schedule](scheduled-refresh.md),
an open page shows the new figures by itself, within a minute.

## Going further

- People can read in a browser and sign in with their company account: [authentication](../server/auth.md). Give them
  the report's own address, `https://bi.example.com:7878/w/shop/view/app/?report=Shop.pbix`.
- A reader can be held to some rows, their region for instance: [model roles](../server/auth.md#model-roles).
- A report can be shown inside another site: [embedding](../server/embedding.md).
