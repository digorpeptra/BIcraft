<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo/bicraft-logo-dark.svg">
    <img alt="BIcraft" src="assets/logo/bicraft-logo-light.svg" width="330">
  </picture>
</p>

<h1 align="center">BIcraft</h1>

<p align="center">
  <b>Open-source Power BI alternative, written in Rust.</b><br>
  Create, read, edit, validate and convert PBIX, PBIT and PBIP files, their models (TMDL, TMSL, DAX)
  and their reports (PBIR), from a desktop app, a browser, the command line or an AI agent (MCP).
  Power BI Desktop is not needed, and opens the files BIcraft writes.
</p>

<p align="center">
  <img alt="Status: pre-1.0" src="https://img.shields.io/badge/status-pre--1.0-f26b1d?style=flat-square">
  <img alt="License: MIT OR Apache-2.0" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue?style=flat-square">
  <img alt="Written in Rust" src="https://img.shields.io/badge/written%20in-Rust-b7410e?style=flat-square">
  <img alt="Platforms" src="https://img.shields.io/badge/platforms-Windows%20%C2%B7%20Linux%20%C2%B7%20macOS-555?style=flat-square">
  <img alt="Agent-drivable over MCP" src="https://img.shields.io/badge/agents-MCP-555?style=flat-square">
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/bicraft-app-dark.png">
    <img src="docs/images/bicraft-app-light.png" alt="The BIcraft desktop app: the Home ribbon, the view rail at the left, the Filters, Visualizations and Data panes at the right, and on the canvas the Overview page of the Retail executive template, with year-to-date revenue, a line of revenue by month against last year, and bars of growth by category, share by channel and revenue by country" width="100%">
  </picture>
  <br><sub><b>BIcraft's own app</b> (<code>bicraft</code>) with the built-in <a href="docs/templates.md#retail">Retail executive</a> template open, made by File › New (<code>template.new</code>) and drawn by <code>bicraft --render</code>, in the <a href="docs/images/bicraft-app-light.png">light</a> or <a href="docs/images/bicraft-app-dark.png">dark</a> theme as your GitHub theme; every value is synthetic.</sub>
</p>

<p align="center">
  <a href="#what-it-does">What it does</a> ·
  <a href="#install">Install</a> ·
  <a href="#getting-started">Getting started</a> ·
  <a href="#templates">Templates</a> ·
  <a href="#limits">Limits</a> ·
  <a href="#documentation">Documentation</a> ·
  <a href="#interoperability">Interoperability</a> ·
  <a href="#license-and-credits">License</a>
</p>

## What it does

- **Reports**: pages, visuals, themes, filters, conditional formatting, bookmarks, drillthrough,
  PNG and PDF export, and nineteen visuals of its own (org chart, Sankey,
  Waterfall+, box plot…) that also work in Power BI: [see and download them](docs/visuals.md).
- **Models**: tables, measures, relationships, roles, calculation groups and translations, with DAX
  checked as you type and [bulk edits](docs/bulk-editing.md) in one undo step.
- **Data**: its own Power Query engine loads and refreshes files, folders of files, databases and cloud
  services, without Power BI installed ([sources](docs/formats/data-sources.md)).
- **Files**: reads PBIX, PBIT, PBIP, TMDL, TMSL and PBIR, and converts between them; writes full PBIX
  files; semantic diff and merge for Git.
- **Large volumes**: a columnar engine measured up to 100 million rows
  ([benchmarks](docs/benchmarks.md)); a report opened again shows at once what it last showed.
- **Agents and CI**: every operation is one command, the same in the app, the CLI and the
  [MCP server](docs/mcp.md); [tests](docs/ci-tests.md) gate a project in a pipeline.
- **Teams (preview)**: a [server](docs/server-mode.md) with sign-in and access control,
  [embedded reports](docs/embedding.md) and a [Kubernetes](docs/kubernetes.md) deployment.

The app runs natively on Windows, Linux and macOS, and the same app runs in the browser. It speaks
seven languages; all but English are automatic translations [waiting for reviewers](docs/translating.md).
The full list is in [FEATURES.md](docs/FEATURES.md). How fast it opens, filters and reloads a report
beside three other open source engines, and where it is slower, is on
[a page of its own](docs/comparison/README.md).

## Install

Download the archive of your system from the
[releases page](https://github.com/digorpeptra/BIcraft/releases) (current: **v0.16.1**), extract it
and run `bicraft`. No installation is needed.

| System | File |
|---|---|
| Windows 10 or later, x64 | `bicraft-0.16.1-windows-x64.zip`, or `-portable.zip` to keep the settings beside the app |
| Linux x64 | `bicraft-0.16.1-x86_64.AppImage`, or `bicraft-0.16.1-linux-x64.tar.gz` |
| macOS 11 or later | `bicraft-0.16.1-macos-arm64.tar.gz` (Apple silicon) or `-macos-x64.tar.gz` (Intel); they can come a few days after the others |

The programs are not signed yet: Windows may warn on the first run, and macOS asks you to
[allow them once](docs/install.md). [Installing](docs/install.md) has the details for each system.

From source, with Rust 1.95 or newer:

```sh
cargo build --release -p bicraft-desktop   # the app: target/release/bicraft
cargo build --release -p bicraft-cli       # the CLI and MCP server
```

## Getting started

```sh
bicraft Sales.pbix                                     # open the app
bicraft-cli inspect Sales.pbix                         # parts, model, pages, visuals
bicraft-cli convert Sales.pbix out/Sales.pbip --format pbip-tmdl
bicraft-cli validate-model out/Sales.pbip              # check every DAX expression
bicraft-cli dax-query Sales.pbix "EVALUATE TOPN(10, Sales)"
bicraft-cli diff --git main HEAD Sales/Sales.pbip --markdown   # a project in git: what a branch changed
bicraft-cli view out/Sales.pbip --open                 # live viewer in the browser
```

For an AI agent, `bicraft-cli setup` registers the MCP server with Claude Code, Claude Desktop,
VS Code, Cursor and Codex; for any other client:

```json
{ "mcpServers": { "bicraft": { "command": "bicraft-cli", "args": ["mcp"] } } }
```

New to BIcraft? The [user guide](docs/guide/README.md) has twelve short pages, one task each, from a first
report to sharing it on a server.

[docs/mcp.md](docs/mcp.md) covers the tools and the CLI's commands, and [skills/](skills/) holds
guides for coding agents. [`examples/ridgeline-cycles.json`](examples/ridgeline-cycles.json) builds
this dashboard from nothing with `bicraft-cli run --file`:

<p align="center">
  <img src="docs/images/dashboard-ridgeline.png" alt="The example dashboard drawn by bicraft-cli render: KPI cards with sparklines, a margin-rate gauge, monthly revenue against last year, revenue against target by category, gross margin columns, a slope chart by region and a category matrix" width="100%">
</p>

## Templates

Fourteen finished reports with synthetic data, in English and French: File › New in the app, or
`template.new`. Every page is in the [gallery](docs/templates.md#gallery). And a report to take ideas from, [Inspiration](docs/inspiration.md): every
visual in its variants, by the question it answers, to copy into your own.

<table>
  <tr>
    <td width="25%" align="center"><a href="docs/templates.md#retail"><img src="crates/templates/templates/retail/thumb.png" alt="Retail executive: Sales, margin and tickets by month, store and channel, against last year." width="100%"></a><br><sub><a href="docs/templates.md#retail">Retail executive</a></sub></td>
    <td width="25%" align="center"><a href="docs/templates.md#sales-pipeline"><img src="crates/templates/templates/sales-pipeline/thumb.png" alt="Sales pipeline: Open pipeline by stage, coverage and attainment by rep, and the quarter's forecast." width="100%"></a><br><sub><a href="docs/templates.md#sales-pipeline">Sales pipeline</a></sub></td>
    <td width="25%" align="center"><a href="docs/templates.md#marketing-campaigns"><img src="crates/templates/templates/marketing-campaigns/thumb.png" alt="Marketing campaigns: Spend, leads, pipeline and revenue by campaign and channel, year on year." width="100%"></a><br><sub><a href="docs/templates.md#marketing-campaigns">Marketing campaigns</a></sub></td>
    <td width="25%" align="center"><a href="docs/templates.md#finance-pnl"><img src="crates/templates/templates/finance-pnl/thumb.png" alt="Finance P&amp;L: Profit and loss by account and department, with budget against actual to date." width="100%"></a><br><sub><a href="docs/templates.md#finance-pnl">Finance P&amp;L</a></sub></td>
  </tr>
  <tr>
    <td width="25%" align="center"><a href="docs/templates.md#saas-metrics"><img src="crates/templates/templates/saas-metrics/thumb.png" alt="SaaS metrics: Recurring revenue, its movements and net retention by signup cohort." width="100%"></a><br><sub><a href="docs/templates.md#saas-metrics">SaaS metrics</a></sub></td>
    <td width="25%" align="center"><a href="docs/templates.md#supply-chain"><img src="crates/templates/templates/supply-chain/thumb.png" alt="Supply chain: Weekly on time in full, stock cover and stock-outs, and supplier delays and scores." width="100%"></a><br><sub><a href="docs/templates.md#supply-chain">Supply chain</a></sub></td>
    <td width="25%" align="center"><a href="docs/templates.md#plant"><img src="crates/templates/templates/plant/thumb.png" alt="Plant performance: Overall equipment effectiveness by line and shift, downtime causes, scrap and yield." width="100%"></a><br><sub><a href="docs/templates.md#plant">Plant performance</a></sub></td>
    <td width="25%" align="center"><a href="docs/templates.md#energy"><img src="crates/templates/templates/energy/thumb.png" alt="Energy and utilities: Electricity and gas use by site against forecast and weather, peaks, cost and carbon." width="100%"></a><br><sub><a href="docs/templates.md#energy">Energy and utilities</a></sub></td>
  </tr>
  <tr>
    <td width="25%" align="center"><a href="docs/templates.md#project-portfolio"><img src="crates/templates/templates/project-portfolio/thumb.png" alt="Project portfolio: Project schedule and milestones, budget against cost, performance indices and risks." width="100%"></a><br><sub><a href="docs/templates.md#project-portfolio">Project portfolio</a></sub></td>
    <td width="25%" align="center"><a href="docs/templates.md#support"><img src="crates/templates/templates/support/thumb.png" alt="Customer support: Service levels by priority and channel, the open queue and each agent's workload." width="100%"></a><br><sub><a href="docs/templates.md#support">Customer support</a></sub></td>
    <td width="25%" align="center"><a href="docs/templates.md#people-analytics"><img src="crates/templates/templates/people-analytics/thumb.png" alt="People analytics: Headcount, hires and leavers by team, attrition and why people leave." width="100%"></a><br><sub><a href="docs/templates.md#people-analytics">People analytics</a></sub></td>
    <td width="25%" align="center"><a href="docs/templates.md#care"><img src="crates/templates/templates/care/thumb.png" alt="Hospital operations: Emergency arrivals and waits against the four-hour standard, bed occupancy and discharges." width="100%"></a><br><sub><a href="docs/templates.md#care">Hospital operations</a></sub></td>
  </tr>
  <tr>
    <td width="25%" align="center"><a href="docs/templates.md#charity"><img src="crates/templates/templates/charity/thumb.png" alt="Donations and grants: Gifts and donors by channel, grants in the pipeline and income by fund." width="100%"></a><br><sub><a href="docs/templates.md#charity">Donations and grants</a></sub></td>
    <td width="25%" align="center"><a href="docs/templates.md#cash-flow"><img src="crates/templates/templates/cash-flow/thumb.png" alt="Cash and receivables: Bank balance and its thirteen-week forecast, late invoices and who to call first." width="100%"></a><br><sub><a href="docs/templates.md#cash-flow">Cash and receivables</a></sub></td>
  </tr>
</table>

## Limits

BIcraft is pre-1.0. The main limits today:

- Most database and cloud connectors were tested against test servers only, not real accounts.
- The server and Kubernetes parts are a preview.
- Files are checked in Power BI Desktop, not in the Power BI service.
- On macOS, the app's window has not been checked by hand yet.

[What is not finished or not tested](docs/limits.md) says more, [docs/gaps.md](docs/gaps.md) lists
every known shortfall, and [ROADMAP.md](ROADMAP.md) what comes next.

## Documentation

- **Start here**: [user guide](docs/guide/README.md)
- **The app**: [features](docs/FEATURES.md) · [desktop](docs/desktop.md) · [browser](docs/webui.md) ·
  [templates](docs/templates.md) · [BIcraft's visuals](docs/visuals.md) ·
  [signing in to data sources](docs/sign-in.md) · [recovery and autosave](docs/recovery.md) ·
  [one file, several programs](docs/several-programs.md)
- **Projects and pipelines**: [command line](docs/cli.md) · [MCP and commands](docs/mcp.md) ·
  [diff and merge](docs/diff.md) · [tests](docs/ci-tests.md) ·
  [sources and environments](docs/sources-env.md) · [images and PDF](docs/render.md) ·
  [editor support (LSP)](docs/lsp.md)
- **Hosting (preview)**: [server](docs/server-mode.md) · [deployment](docs/web-deployment.md) ·
  [access control](docs/auth.md) · [embedding](docs/embedding.md) · [Kubernetes](docs/kubernetes.md)
- **The project**: [architecture](docs/architecture.md) · [file formats](docs/formats/) ·
  [changelog](CHANGELOG.md) · [contributing](CONTRIBUTING.md) · [security](SECURITY.md)

## Interoperability

BIcraft builds on Microsoft's public specifications, schemas and documentation, on open-source code
under its licence, and on black-box testing with Power BI Desktop on our own synthetic files
([docs/interoperability.md](docs/interoperability.md)).

Power BI, Power BI Desktop, Analysis Services and Microsoft are trademarks of the Microsoft group of
companies. BIcraft is an independent project, not affiliated with, endorsed by or sponsored by
Microsoft; the names only say which files and software it works with.

## The Crafting Apps

BIcraft follows the development method of the Crafting Apps, the open-source Rust tools of the
[ArtCraft](https://getartcraft.com/) team, such as
[DeckCraft](https://github.com/storytold/deckcraft) and
[GridCraft](https://github.com/storytold/gridcraft) ([docs/method.md](docs/method.md)). It is a
separate project, not made, endorsed or supported by that team.

## License and credits

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. Copyright (c) 2026 the BIcraft
contributors. Third-party components and assets keep their own licences, listed in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md), [ATTRIBUTION.md](ATTRIBUTION.md) and
[NOTICE](NOTICE).

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the
work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any
additional terms or conditions.
