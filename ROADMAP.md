# BIcraft roadmap

Goal: an open-source, pure-Rust tool, with a CLI and an MCP server, that reads, writes, validates and compiles Power BI files (PBIX, PBIT, PBIP, PBIR) and validates DAX on Windows, Linux and macOS.

**Stage: pre-1.0**, v0.16.2 released on 2027-01-01 ([CHANGELOG.md](CHANGELOG.md)) · next: a
release that closes every open P1 gap, about 160–490 agent hours of planned lots away
(**estimated**, [the plan](#plan-to-the-next-release)).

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
| Open gaps | <!-- OPEN-GAPS -->**416**: P0 0, P1 10, P2 134, P3 272<!-- /OPEN-GAPS --> | measured: rows of [docs/gaps.md](docs/gaps.md) by priority, written by `cargo xtask plan-check --write` |
| Connectors that run | **82** of about 211 in Desktop 2.160's Get data | measured: the 2.160 inventory ([gaps.md](docs/gaps.md) G21) |
| **Ready for real work, agent** (CLI, MCP) | **~80%** (was ~70% on 2026-11-18) | estimated: the written formula of [target-app-parity.md](docs/history/target-app-parity.md#readiness) on today's measured inputs |
| **Ready for real work, person in the app** | **~75%** (was ~70% on 2026-11-18) | estimated: same section, discounted by the 2.160 inventory |
| Hours to the next release | **~160–490** for the twelve planned lots; **~56–220** of them close every open P1 | estimated: per-gap effort sizes, [the plan](#plan-to-the-next-release) |
| Hours to the top 14 gaps closed | **~120–385** | estimated: [docs/gaps.md](docs/gaps.md#ranked-the-top-14) |

The two readiness figures were estimated on 2026-12-02; the method is written out in [target-app-parity.md](docs/history/target-app-parity.md#readiness).

### Readiness by audience

All **estimated**. "Hours to ~95%" counts BIcraft's own work; several items also need a person
(a Desktop session, a real tenant or server, an account).

| Audience | Ready | Agent hours to ~95% | Work that dominates |
|---|---:|---|---|
| An agent authoring through MCP or the CLI | ~80% | 120–250 | Connectors on real accounts and more of them (G21, G68, G69); refresh beyond 16.7 M rows (G50); speed on any model (G490); what Desktop's editor writes when it changes a step (G67) |
| A report author in the app | ~75% | 150–300 | Dialogs (44% of Desktop's dialog controls covered) and the Model view (63%, G61); Power Query interoperability and refresh scope (G67, G130); maps and the mobile layout (G92, G72); ribbon placement (G127). Look-only differences are not counted ("Interoperability first") |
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
| Open a received PBIX, edit it, save it back, and Desktop opens it | partial (not blocking) | The structural writer keeps what it does not change byte for byte (`crates/pbix/tests/structural_synthetic.rs`, `real_structural.rs` on the maintainers' local files through `BICRAFT_TESTDATA`); the corpus test opens and round-trips the synthetic files Desktop saved (`crates/engine/tests/corpus.rs`, skipped without `BICRAFT_CORPUS`). Checked on Desktop 2.158 to 2.161 only (G17); a few `metadata.sqlitedb` objects stay opaque (G16) | 10–30 |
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

- **The engine on data it was not tuned for** (G490, P1): on fourteen models drawn from a seed no
  answer is wrong, but some queries were many times slower than their like, or never finished. The slowest
  causes found were changed on 2026-12-24; measured again on three other seeds, up to 10 M rows, no query is stopped and
  the usual one costs 1.5 to 1.7 times its like.
- **Large tables** (G31, G50, P1): a 20 M-row table BIcraft built opens in Desktop with the same
  answers; a refresh of more than 16.7 M rows has not been opened there, queries with steps the fast readers do not take are evaluated whole, a project's refresh holds the rows of every table (G438), and the 100 M tier is
  not checked against reference results.
- **Connectors on real accounts** (G21, G68, G69): PostgreSQL, MySQL, MariaDB, SQL Server, ClickHouse,
  Trino and Db2 were compared on real servers in containers and Snowflake read on one trial account;
  every other connector has met only a test server of BIcraft's own. No real tenant, no Kerberos,
  the privacy firewall not compared with Desktop.
- **DirectQuery** (G10, G548, P1 and P2): the same answers as imported rows on seven databases; not
  compared with Desktop, and some visuals still read rows.
- **What only Desktop can settle**: cross-report drillthrough and summarized fields (G51, P1), what its
  Power Query editor writes when it changes a step (G67), the edges of DAX the public pages leave open
  (G584, G571), visual calculations as Desktop draws them (G71), written files on other releases (G17).
- **Parity with Desktop 2.160** (coverage in the headline; inventory in
  [docs/history/parity-checklist.md](docs/history/parity-checklist.md) "Desktop UI inventory"): connectors and Get data
  (G21, G58), refresh scope (G130), the Model view (G61), mobile layout (G72), maps (G92). A look that
  differs from Desktop's and changes no file or result is not a goal
  ([docs/gaps.md](docs/gaps.md) "Interoperability first"); features that exist only through a
  closed service stay out of scope.
- **BIcraft's visuals**: the versions since 2026-12-04, the card, the list slicer and the matrix were not
  opened in Desktop, nor high contrast checked there (G105, G109, G274, G312).
- **Server and sign-in** (a preview): `serve` was checked against Keycloak, Dex and oauth2-proxy on
  loopback, with no cloud identity provider (G435); two internal security reviews and its own attack tests, no
  outside penetration test (G436, G568); many readers at once measured on one machine only (G485).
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

1. **Close the P1 gaps**: the engine on any data and at scale (G490, G31), large refresh (G50), connectors on
   real accounts (G68, G69), DirectQuery compared (G10), cross-report drillthrough observed (G51).
   Lots 1–5 below.
2. **Results before looks**: options that change results compared (G106), the Power Query
   editor's M as Desktop's dialogs write it (G67), refresh scope (G130).
3. **The connectors that run, tried on real servers** (G21), before any other is written.

## Plan to the next release

The next release closes every open P1 gap and the P2 gaps that change files or results. This is a
proposal for the maintainers, who decide what a release holds. Ranked:

| # | Lot | Gaps | Hours | Moves | Needs a person |
|---|---|---|---|---|---|
| 1 | Large refresh: any query streamed, a refresh over 16.7 M rows opened in Desktop | G50 (P1) | 10–30 | Data sources and refresh; Performance | a Desktop session |
| 2 | The engine on any data and at scale: the slow causes found on models drawn from a seed, the 100 M tier checked against reference results, the encoded files of a refresh, memory a limit does not count | G490, G31 (P1), G438, G439 | 20–90 | Performance | |
| 3 | Connectors on real servers: what free containers can answer (Oracle, SAP HANA, Spark, Exasol, OpenSearch and others), large texts of Oracle and SAP HANA; SQL Server with a real domain and Kerberos, Web, OData and SharePoint on a real tenant, the privacy firewall compared, Databricks on a real workspace | G68, G69 (P1), G21 | 20–60 | Data sources and refresh | accounts on real servers |
| 4 | DirectQuery compared with Desktop; the visuals that still read rows grouped at the source | G10 (P1) | 3–10 | DAX and M engine; Data sources | a Desktop session |
| 5 | Reader states observed in Desktop: summarized and cross-report drillthrough (drill, drillthrough and tooltips agree); a bookmark that keeps both axes of a matrix | G51 (P1), G29 | 15–45 | Features (viewer) | a Desktop session, the Power BI service |
| 6 | Options that change results: date tables and implicit totals; relationships imported and updated from a source compared with Desktop | G106 | 3–10 | DAX and M engine; File formats | a Desktop session on a database with foreign keys |
| 7 | Power Query interoperability: what Desktop's dialogs write when they change a step; BIcraft's Combine files opened there; a PBIX's refresh flag and schema only on an untyped column | G67, G130 | 20–60 | Data sources; File formats | a Desktop session |
| 8 | DAX leftovers: visual calculations compared with Desktop's drawing (the blank rows of roles were asked of it on 2026-12-29), the role editor | G71, G65 | 20–55 | DAX and M engine | a Desktop session |
| 9 | Model and page authoring left, no code before Desktop is seen: field parameter and group forms Desktop writes, page duplicate compared | G64, G75, G129 | 10–40 | Features | a Desktop session |
| 10 | The desktop app used by a person on a Mac and in a full Linux desktop session | G133, G163, G536 | 5–15 | Platforms | a Mac, a Linux desktop |
| **Total** | | | **~127–420** | Agent ~80% → ~85%, data engineer ~45% → ~60% (estimated) | |

Lots 1–5 hold every P1: about 68–235 hours with the P2 items they carry, about 56–220 for the
P1 gaps alone. They parallelize well: lots 1–2 (engine,
pbix), 3 (connector crates), 5 (ui, render), 8 (dax, engine) touch different crates.

Two lots left the plan on 2026-12-31. More connectors (Teradata, Sybase, Denodo): another one is written when a user asks for it
(decided by the maintainers); what the 82 that run still lack is in lot 3. The files opened in the current Desktop release
(2.161.851.0): done, and asked again at each release (G17), which is a habit and not a lot.

## After the next release: toward full parity

The rest of the P2 and P3 list in [gaps.md](docs/gaps.md): the Model view (G61), ribbon placement
(G127), the mobile layout (G72), maps (G92), the decomposition tree and key influencers (G34,
G33), BIcraft's visuals in high contrast and their leftovers in Desktop (G105, G109, G110, G119),
high contrast compared (G73), fonts for Chinese, Japanese and Korean (G43), the readers of real exports (G103, G104),
legal review (G22, not an engineering estimate), the look of 2.160's surfaces (G128) and
BIcraft's own ideas (below), and the remaining Desktop feature holes that change
files or results (G46, sized XL). About 250–500 hours (**estimated**, rough: the effort sizes of
the open P2 gaps not in the plan, P3 items counted at their low end).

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

