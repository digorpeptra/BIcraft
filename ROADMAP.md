# BIcraft roadmap

Goal: an open-source, pure-Rust tool, with a CLI and an MCP server, that reads, writes, validates and compiles Power BI files (PBIX, PBIT, PBIP, PBIR) and validates DAX on Windows, Linux and macOS.

**Stage: pre-1.0**, v0.16.3 released on 2027-01-02 ([CHANGELOG.md](CHANGELOG.md)) · next: thirteen lots of corrections that a
Linux machine can make, about 560 agent hours (**estimated**, [the plan](#plan-to-the-next-release)), and what a person has to look at in
Power BI Desktop, on an account or on a device.

This page says where BIcraft is going and in what order. What it does today is in [docs/dev/FEATURES.md](docs/dev/FEATURES.md); the
numbers behind the parity figures are in [docs/history/target-app-parity.md](docs/history/target-app-parity.md)
and [docs/history/parity-checklist.md](docs/history/parity-checklist.md); every shortfall is in
[docs/gaps.md](docs/gaps.md), ranked at its top.

Status legend: ✅ done · 🔄 in progress · ⏳ next · ⬜ later. Commits use the milestone id (`M1.2: …`).

## Headline numbers

Every number is **measured** (with the command that measures
it) or **estimated** (with its basis). Hours are Opus 5.5 agent hours, including tests, calibrated
as in [target-app-parity.md](docs/history/target-app-parity.md#top-20-missing-features-as-a-proposed-order-of-lots)
(a gap of size S 3–10, M 10–30, L 30–60, XL 60–150). Speed is never compared with Power BI
([interoperability.md](docs/dev/interoperability.md#performance-figures)).

| | Value | Kind |
|---|---|---|
| **Authoring features** (2026-12-23) | **135 of 145** done (93%), 9 partial, 1 missing; weighted by priority **97%** (P0 99%, P1 97%, P2 93%) | measured: `cargo xtask parity` over [parity-checklist.md](docs/history/parity-checklist.md) (each row's status a judgement) |
| **Viewer** (2026-12-23) | BIcraft app (desktop and browser) **48 of 56**, weighted 94%; HTML viewer of `bicraft-cli view` 33 of 56, weighted 77%; `bicraft-cli render` 27 of 33, weighted 92% | measured: `cargo xtask parity` |
| **Desktop UI controls covered** (2026-12-23) | **72%** of 1488 in-scope controls of Desktop 2.160 | measured: `cargo xtask parity` over the 2.160 inventory (controls counted in Desktop as a black box) |
| Engine commands (2026-12-23) | **368**, each with its button | measured: `cargo xtask parity` counts `COMMANDS` in `crates/engine/src/commands.rs` |
| Open gaps | <!-- OPEN-GAPS -->**231**: P0 0, P1 1, P2 59, P3 171<!-- /OPEN-GAPS --> | measured: rows of [docs/gaps.md](docs/gaps.md) by priority, written by `cargo xtask plan-check --write` |
| Connectors that run | **82** of about 211 in Desktop 2.160's Get data | measured: the 2.160 inventory ([gaps.md](docs/gaps.md) G21) |
| **Ready for real work, agent** (CLI, MCP) | **~80%** (was ~70% on 2026-11-18) | estimated: the written formula of [target-app-parity.md](docs/history/target-app-parity.md#readiness) on today's measured inputs |
| **Ready for real work, person in the app** | **~75%** (was ~70% on 2026-11-18) | estimated: same section, discounted by the 2.160 inventory |
| Hours of the thirteen planned lots | **~560** | estimated: the size of each of their 194 parts, [the plan](#plan-to-the-next-release) |
| Hours to the top 14 gaps closed | **~110–300** | estimated: [docs/gaps.md](docs/gaps.md#ranked-the-top-14) |

The two readiness figures were estimated on 2026-12-02; the method is written out in [target-app-parity.md](docs/history/target-app-parity.md#readiness).

### Readiness by audience

All **estimated**. "Hours to ~95%" counts BIcraft's own work; several items also need a person
(a Desktop session, a real tenant or server, an account).

| Audience | Ready | Agent hours to ~95% | Work that dominates |
|---|---:|---|---|
| An agent authoring through MCP or the CLI | ~80% | 120–250 | Connectors on real accounts and more of them (G21, G68, G69); a refresh beyond 16.7 M rows seen in Desktop (G50); what Desktop's editor writes when it changes a step (G67) |
| A report author in the app | ~75% | 150–300 | Dialogs (44% of Desktop's dialog controls covered) and the Model view (63%, G61); Power Query interoperability and refresh scope (G67, G130); maps and the mobile layout (G92, G72). Look-only differences are not counted ("Interoperability first") |
| A reader in the browser | ~80% | 40–90 | The app in the browser scores 94% weighted, the HTML viewer 77%; maps (G92), key influencers (G33), cross-report drillthrough observed in the service (G51), Q&A visuals' highlight compared (G29), high contrast compared (G73) |
| A data engineer refreshing from sources | ~45% | 200–400 | 82 connectors run, the others are named and refused (G21); seven databases compared on real servers in containers, the other connectors tested only against fake or trial servers (G68, G69); DirectQuery not compared with Desktop (G10) |

How each was estimated: the agent and the person are the readiness figures above. The reader is
the app's weighted viewer parity (measured) less a tenth for depth that rows do not score.
The data engineer weighs the share of everyday refreshes BIcraft can run today (files, SQL Server,
PostgreSQL, MySQL, Snowflake, Databricks, web, OData and SharePoint: most of a typical model's
sources, judged) against the facts that no connector has met a production server and
that 129 of about 211 connectors do not run. The hours add the effort sizes of the gaps named.

## By dimension

All **estimated** except where the doc column names a measurement. "UI and workflow" weighs little:
BIcraft matches Desktop where files and results need it and is free elsewhere
([gaps.md](docs/gaps.md) "Interoperability first").

| Dimension | Ready | Hours to full | Doc |
|---|---:|---|---|
| Features (authoring 97% weighted, measured; depth per row not scored) | ~85% | 150–300 | [parity-checklist.md](docs/history/parity-checklist.md) |
| UI and workflow (low weight; 72% of Desktop's in-scope controls, measured) | ~65% | 60–120 | [parity-checklist.md](docs/history/parity-checklist.md#desktop-ui-inventory) |
| File formats and round trip (every format opens, saves and converts; Desktop 2.158 to 2.161 checked) | ~90% | 20–50 | [FEATURES.md](docs/dev/FEATURES.md#supported-formats), [packaging-verification.md](docs/formats/packaging-verification.md) |
| Data sources and refresh | ~45% | 200–400 | [data-sources.md](docs/formats/data-sources.md) |
| DAX and M engine (DAX oracle and signature corpora, M signatures; leftovers G71, G65) | ~85% | 40–90 | [dax-oracle.md](docs/dev/dax-oracle.md) |
| Performance (BIcraft's own numbers only; the 100 M tier measured once) | ~70% | 30–80 | [benchmarks.md](docs/benchmarks.md) |
| Platforms: Windows x64, Linux x64 and macOS released; the macOS window and a full Linux desktop session not tried by a person | ~75% | 10–30 | [releasing.md](docs/dev/releasing.md), AGENTS.md §5 |
| Accessibility (AccessKit tree, keyboard to every control and visual, tagged PDF; high contrast not compared with Desktop) | ~70% | 20–50 | [desktop.md](docs/history/desktop.md#keyboard-navigation-and-screen-readers-2026-11-20) |
| Localisation (UI in seven languages, six waiting for native reviewers; 70 cultures for formatting and parsing data) | ~50% | 40–80 and native review per language | [locales.md](docs/formats/locales.md) |
| Automation (CLI, MCP, control channel, server mode) | ahead of Desktop | 0 | [mcp.md](docs/dev/mcp.md), [server-mode.md](docs/dev/server-mode.md) |

## Power BI's core workflows

What people do with Power BI Desktop every week, checked end to end with BIcraft's own tests and
the Desktop oracles (black box, AGENTS.md §8). "Partial" does not block the workflow: it marks its
weakest points, which lead the plan below. Publishing to the Power BI service is out of scope (a
closed service): BIcraft's files are checked in Desktop only.

| Core workflow | Works end to end? | Evidence | Hours to a full pass |
|---|---|---|---|
| Build a model and a report from scratch, save a PBIX or a PBIP, and open it in Desktop | yes | `model.new`, `project.new`, `report.apply` and the model and visual commands; the PBIX writer's facts verified in Desktop (`crates/pbixwriter/tests/verified_facts.rs`, [packaging-verification.md](docs/formats/packaging-verification.md)); `oracles/packaging-oracle` and `oracles/layout-oracle` open BIcraft's files in Desktop | 0–5 |
| Open a received PBIX, edit it, save it back, and Desktop opens it | partial (not blocking) | The structural writer keeps what it does not change byte for byte (`crates/pbix/tests/structural_synthetic.rs`, `real_structural.rs` on the maintainers' local files through `BICRAFT_TESTDATA`); the corpus test opens and round-trips the synthetic files Desktop saved (`crates/engine/tests/corpus.rs`, skipped without `BICRAFT_CORPUS`). Checked on Desktop 2.158 to 2.161 only; a few `metadata.sqlitedb` objects stay opaque (G16) | 10–30 |
| Refresh a model from files and databases | partial (not blocking) | Files: CSV, Excel, JSON, XML, Parquet, SQLite, DuckDB, text, web pages and folders, into a PBIP's data or a PBIX's `DataModel` (`model.refresh`, M11.18); a 20 M-row table BIcraft built opens in Desktop with the same answers. Databases and services: 82 of about 211 connectors run, only when allowed; seven databases compared on real servers in containers, the others tested against servers of BIcraft's own (G68, G69, G21); a refresh over 16.7 M rows not yet opened in Desktop (G50) | 40–120 |
| Author DAX and M with validation | yes | The DAX validator's verdicts replayed from Microsoft's engine (`crates/dax/tests/oracle.rs`, 1166 expressions; the signature corpus of 472 functions); the evaluator's query results compared on the engine's recorded answers ([dax-oracle.md](docs/dev/dax-oracle.md)); M signatures agree with Desktop's M engine; the formula bar, the Advanced editor and `m.validate` check as you type | — |
| Share: a PDF of the report, a browser viewer | yes | `report.export_pdf` (tagged PDF, veraPDF finds no failed rule on synthetic exports, G53); `bicraft-cli view` and `bicraft-cli serve` serve the app in a browser with roles; reader interactions agree with the interaction oracle (180 of 180 visuals over 20 click states, [interaction-oracle.md](docs/dev/interaction-oracle.md)) | 5–15 |
| Read a report: cross-filter, drill, drillthrough, tooltips, bookmarks | yes | The app and the HTML viewer, measured against the interaction oracle; drill, drillthrough, tooltip pages and View as agree with Desktop 2.160 on a synthetic report, drill mode, matrix expansion and the saved drill state with 2.161.851.0; summarized and cross-report drillthrough not observed (G51) | 3–30 |
| An agent authors a report through MCP | yes | Every engine command is reachable from `bicraft-cli mcp` (`run_command`, `batch`) and the CLI; every command run with hostile parameters returns an error, never a panic (`crates/engine/tests/hostile_params.rs`); undo, atomic batches, `report.apply` | 0–5 |

Every core workflow passes or passes in part; none is blocked.

## What is left

Every milestone is done. What is left is tracked as open gaps in [docs/gaps.md](docs/gaps.md)
(counts in the headline above; BIcraft's own ideas are in the section below, not among them), above
all:

- **Wrong or missing figures read in the code**, rare and each in its entry: rows that a filter on a measure leaves out (G1328), a code read as
  a number far down a text file (G530), `NaN` in what Databricks is asked (G1307), shares of a pie of more than 1,000 parts (G1404), an undo past a
  save of large data (G478).
- **Large tables**: a 20 M-row table BIcraft built opens in Desktop with the same answers; a refresh of more than 16.7 M rows has not been opened
  there (G50). A long table sorted from its smallest value is refused past some five million groups (G1176), and a file whose blocks are written as
  Desktop writes them answers its first questions later than one of BIcraft's (G852). A question is answered by the plan by blocks alone since 2027-01-01; no model drawn from a seed
  has a slow cause left that is not in an entry.
- **Connectors on real accounts** (G21, G68, G69): PostgreSQL, MySQL, MariaDB, SQL Server, ClickHouse,
  Trino, Db2, Spark, Hive, Impala, OpenSearch, FHIR and HDFS met real servers in containers, Databricks and Snowflake one account each;
  every other connector has met only a test server of BIcraft's own. No real tenant, no Kerberos,
  the privacy firewall not compared with Desktop.
- **DirectQuery** (G10, G1096): the same answers as imported rows on eight databases; not compared with Desktop, and some
  visuals still read rows.
- **What only Desktop can settle** comes first in most entries that are left: questions of DAX at its edges (G584, G442, G571), visual
  calculations as it draws them (G71), what its Power Query editor writes when it changes a step (G67), the files BIcraft wrote opened there
  (G438, G479, G588), the drill of a chart with a legend (G51), and BIcraft's own visuals, in high contrast too (G105).
- **Parity with Desktop 2.160** (coverage in the headline; inventory in
  [docs/history/parity-checklist.md](docs/history/parity-checklist.md) "Desktop UI inventory"): connectors and Get data
  (G21, G58), refresh scope (G130), the Model view (G61), mobile layout (G72), maps (G92). A look that
  differs from Desktop's and changes no file or result is not a goal
  ([docs/gaps.md](docs/gaps.md) "Interoperability first"); features that exist only through a
  closed service stay out of scope.
- **BIcraft's visuals**: since their version 2, none was opened in Desktop, nor was high contrast checked there (G105).
- **Server and sign-in** (a preview): `serve` was checked against Keycloak, Dex and oauth2-proxy on
  loopback, with no cloud identity provider (G435); two internal security reviews and its own attack tests, no
  outside penetration test (G436, G568); many readers at once measured on one machine only.
- **Kubernetes** (a preview): the image, the Helm charts and the controller ran only in a
  throwaway one-node cluster, never on a managed one (AKS, EKS, GKE) nor on several nodes (G432).
- **Platforms**: Windows x64, Linux x64 and macOS (Apple silicon and Intel) are built, tested and released from GitHub's
  runners. The macOS app's window has not been checked by hand (G133), the Linux app not run
  by a person in a full desktop session (G163, G536). No Linux or Windows build for ARM.
- **Distribution**: [releases](CHANGELOG.md) on github.com/digorpeptra/BIcraft; the programs are
  not signed, and `bicraft-cli` is packaged for crates.io but not published.
- **Power BI service**: files and visuals are checked in Power BI Desktop only; the service
  and Report Server are not tested.

The progress log is in [docs/history/roadmap-log.md](docs/history/roadmap-log.md), the changes by
release in [CHANGELOG.md](CHANGELOG.md); the item tables of the finished milestones are in
[docs/history/roadmap-done.md](docs/history/roadmap-done.md).

## Current focus

1. **A wrong figure, lost data, private data shown, a program that ends**: each one known is in the first lots below.
2. **The first hour of somebody who tries BIcraft** (G1345), and its words in their language (G678).
3. **One sitting with Power BI Desktop**: it is what most rows wait for, and no lot replaces it.

## Plan to the next release

Every open gap was read again on 2027-01-01. What a Linux machine can do is in these lots, the most useful to a user first; several run side by side.
Nine lots that are running (row expressions, BIcraft's charts, maps and identities, the loops of the engine, the night's tests, the
bench, the installers, the judges from outside, the code read a second time) close some fifty more rows when they are joined. This is a proposal for the maintainers, who
decide what a release holds.

| # | Lot | Main gaps | Hours |
|---|---|---|--:|
| 1 | Figures that can be wrong, or rows left out without a word | G1328, G1404, G546, G49, G10, G1399, G71 | 42 |
| 2 | What a file or a database gives otherwise than it holds | G530, G1307, G440, G482, G1042 | 32 |
| 3 | Undo that loses rows, and memory held beyond the limit | G478, G506, G961, G1445 | 42 |
| 4 | The first hour in the window | G1345, G636, G67, G146 | 32 |
| 5 | Messages and searches in the reader's language, slicers of several fields | G678, G517, G29, G257 | 37 |
| 6 | What a server shows and to whom, a phone's first visit | G435, G1410, G1386, G68, G1309 | 44 |
| 7 | BIcraft's own visuals, exact in both drawers | G1406, G1265, G274, G1407, G1449 | 38 |
| 8 | Long tables sorted another way, files written by Desktop | G1176, G852, G1114, G1190 | 70 |
| 9 | Visuals over a live database that read rows | G1096, G1385, G660 | 51 |
| 10 | Files that change place, pass 4 GiB or are changed by two programs | G50, G588, G830, G838, G684 | 38 |
| 11 | Queries over large files and local databases, more connectors met in containers | G21, G261, G161, G1074, G1044 | 51 |
| 12 | Pictures, icons and settings of Power BI's charts | G1355, G1356, G1357, G92, G1403 | 50 |
| 13 | Tests, comments and pages behind the code: done on 2027-01-01. Left: the old HTML page, taken out in 0.17.0 | G1030 | 29 |
| **Total** | | | **556** |

Hours are **estimated** from the size of each part.

**What a person has to do**: Power BI Desktop, in eight sittings (questions of DAX, figures on pages, BIcraft's visuals, the files BIcraft wrote, what Desktop writes,
how it draws, Power Query, tables read live); accounts (Microsoft Entra ID and Azure, the Power BI service, the warehouses; G21, G69, G435, G612); devices (Excel for Windows, a Mac,
a phone, a screen reader; G582, G133, G1309, G84); native speakers of six languages (G257); a lawyer (G22).

## After the next release: toward full parity

What changes files and results, and is not a lot, waits for Desktop: [gaps.md](docs/gaps.md) says for each row what is to be looked at. A new release of Power BI Desktop has
BIcraft's files opened in it again: a habit, not a gap. Another connector is written when a user asks for one. Small limits kept on purpose are in
[what stays as it is](docs/dev/kept-limits.md). BIcraft's own ideas are below.

## BIcraft's own ideas, beyond Power BI

Features Power BI does not have are not gaps: they are in [docs/own-ideas.md](docs/own-ideas.md).

## Milestones (done)

Their item tables are in [docs/history/roadmap-done.md](docs/history/roadmap-done.md).

| Id | Milestone | Status | Items |
|---|---|---|---|
| M0 | Foundations | ✅ | [details](docs/history/roadmap-done.md#m0-foundations-) |
| M1 | Author PBIP semantic models (write) | ✅ | [details](docs/history/roadmap-done.md#m1-author-pbip-semantic-models-write-) |
| M2 | Reports (PBIR) | ✅ | [details](docs/history/roadmap-done.md#m2-reports-pbir-) |
| M3 | PBIT, thin PBIX and conversions | ✅ (thin PBIX not yet tested against a published model) | [details](docs/history/roadmap-done.md#m3-pbit-thin-pbix-and-conversions--thin-pbix-not-yet-tested-against-a-published-model) |
| M4 | Read the PBIX `DataModel` | ✅ | [details](docs/history/roadmap-done.md#m4-read-the-pbix-datamodel-) |
| M5 | Write a full PBIX | ✅ | [details](docs/history/roadmap-done.md#m5-write-a-full-pbix-) |
| M6 | DAX validation v2 | ✅ | [details](docs/history/roadmap-done.md#m6-dax-validation-v2-) |
| M7 | Distribution and reliability | ✅ | [details](docs/history/roadmap-done.md#m7-distribution-and-reliability-) |
| M8 | Live viewer (read-only UI) | ✅ | [details](docs/history/roadmap-done.md#m8-live-viewer-read-only-ui-) |
| M9 | Authoring parity for agent frameworks | ✅ | [details](docs/history/roadmap-done.md#m9-authoring-parity-for-agent-frameworks-) |
| M10 | Languages and locales | ✅ | [details](docs/history/roadmap-done.md#m10-languages-and-locales-) |
| M11 | One UI: every command has its button | ✅ | [details](docs/history/roadmap-done.md#m11-one-ui-every-command-has-its-button-) |
| M12 | Community visuals: nineteen visuals of BIcraft's own | ✅ | [details](docs/history/roadmap-done.md#m12-community-visuals-) |

## Cross-cutting

| Item | Status |
|---|---|
| `docs/agents/mcp.md`, `docs/dev/mcp.md`: the MCP server for those who use it, and how it is made | ✅ |
| Release packaging (Windows, Linux and macOS binaries) | ✅ `cargo xtask dist` ([releasing.md](docs/dev/releasing.md)), locally or by `release.yml` on a `v*` tag |
| `docs/gaps.md`: ranked list of known shortfalls | ✅ |
| MAX_PATH guard: Power BI Desktop cannot read files whose full path is ≥ 260 chars (PBIR visual paths are deep). `report.validate`, `file.save`, `project.new` must warn (error with `strict`) when a written path would exceed it, on every OS (output is opened on Windows) | ✅ |
| Format version watch: every written `$schema`/file version in one table (`bicraft-versions`), `cargo xtask schema-watch` compares it with Microsoft's published schemas (`docs/dev/checks.md`; run by hand, not in CI) | ✅ |

