# BIcraft roadmap: milestones and what's next

> **Last updated:** 2027-01-01 · **BIcraft:** v0.16.2 released · **Target:**
> Power BI Desktop 2.160 (its UI, read once) and 2.161 (files and results), under the "Interoperability first" rule of
> [gaps.md](gaps.md)

Forward-looking: where BIcraft is going and in what order. The one-page summary is
[ROADMAP.md](../ROADMAP.md); what BIcraft does today is in [FEATURES.md](dev/FEATURES.md); every
shortfall is in [gaps.md](gaps.md); the parity numbers are in
[target-app-parity.md](history/target-app-parity.md). Hours are Opus 5.5 agent hours including tests,
**estimated** from each gap's effort size (S 3–10, M 10–30, L 30–60, XL 60–150, calibrated in
[target-app-parity.md](history/target-app-parity.md#top-20-missing-features-as-a-proposed-order-of-lots)).

## Alpha gate: Power BI's core workflows

What people do with Power BI Desktop every week, checked end to end with BIcraft's own tests and
the Desktop oracles (black box, AGENTS.md §8). "Partial" does not block the workflow: it marks its
weakest points, which lead the plan below. Publishing to the Power BI service is out of scope (a
closed service): BIcraft's files are checked in Desktop only.

| Core workflow | Works end to end? | Evidence | Hours to a full pass |
|---|---|---|---|
| Build a model and a report from scratch, save a PBIX or a PBIP, and open it in Desktop | yes | `model.new`, `project.new`, `report.apply` and the model and visual commands; the PBIX writer's facts verified in Desktop (`crates/pbixwriter/tests/verified_facts.rs`, [packaging-verification.md](formats/packaging-verification.md)); `oracles/packaging-oracle` and `oracles/layout-oracle` open BIcraft's files in Desktop | 0–5 |
| Open a received PBIX, edit it, save it back, and Desktop opens it | partial (not blocking) | The structural writer keeps what it does not change byte for byte (`crates/pbix/tests/structural_synthetic.rs`, `real_structural.rs` on the maintainers' local files through `BICRAFT_TESTDATA`); the corpus test opens and round-trips the synthetic files Desktop saved (`crates/engine/tests/corpus.rs`, skipped without `BICRAFT_CORPUS`). Checked on Desktop 2.158 to 2.161 only (G17); a few `metadata.sqlitedb` objects stay opaque (G16) | 10–30 |
| Refresh a model from files and databases | partial (not blocking) | Files: CSV, Excel, JSON, XML, Parquet, SQLite, DuckDB, text, web pages and folders, into a PBIP's data or a PBIX's `DataModel` (`model.refresh`, M11.18); a 20 M-row table BIcraft built opens in Desktop with the same answers. Databases and services: 82 of about 211 connectors run, only when allowed; seven databases compared on real servers in containers, the others tested against servers of BIcraft's own (G68, G69, G21); a refresh over 16.7 M rows not yet opened in Desktop (G50) | 40–120 |
| Author DAX and M with validation | yes | The DAX validator's verdicts replayed from Microsoft's engine (`crates/dax/tests/oracle.rs`, 1166 expressions; the signature corpus of 472 functions); the evaluator's query results compared on the engine's recorded answers ([dax-oracle.md](dev/dax-oracle.md)); M signatures agree with Desktop's M engine; the formula bar, the Advanced editor and `m.validate` check as you type | — |
| Share: a PDF of the report, a browser viewer | yes | `report.export_pdf` (tagged PDF, veraPDF finds no failed rule on synthetic exports, G53); `bicraft-cli view` and `bicraft-cli serve` serve the app in a browser with roles; reader interactions agree with the interaction oracle (180 of 180 visuals over 20 click states, [interaction-oracle.md](dev/interaction-oracle.md)) | 5–15 |
| Read a report: cross-filter, drill, drillthrough, tooltips, bookmarks | yes | The app and the HTML viewer, measured against the interaction oracle; drill, drillthrough, tooltip pages and View as agree with Desktop 2.160 on a synthetic report, drill mode, matrix expansion and the saved drill state with 2.161.851.0; summarized and cross-report drillthrough not observed (G51) | 3–30 |
| An agent authors a report through MCP | yes | 389 engine commands, every one reachable from `bicraft-cli mcp` (`run_command`, `batch`) and the CLI; every command run with hostile parameters returns an error, never a panic (`crates/engine/tests/hostile_params.rs`); undo, atomic batches, `report.apply` | 0–5 |

Every core workflow passes or passes in part; none is blocked.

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

The rest of the P2 and P3 list in [gaps.md](gaps.md): the Model view (G61), ribbon placement
(G127), the mobile layout (G72), maps (G92), the decomposition tree and key influencers (G34,
G33), BIcraft's visuals in high contrast and their leftovers in Desktop (G105, G109, G110, G119),
high contrast compared (G73), fonts for Chinese, Japanese and Korean (G43), the readers of real exports (G103, G104),
legal review (G22, not an engineering estimate), the look of 2.160's surfaces (G128) and
BIcraft's own Power Query ideas (G120, G124, G126, now in [own-ideas.md](own-ideas.md)), and the remaining Desktop feature holes that change
files or results (G46, sized XL). About 250–500 hours (**estimated**, rough: the effort sizes of
the open P2 gaps not in the plan, P3 items counted at their low end).

## Milestones

| Id | Milestone | Status |
|---|---|---|
| M0–M10 | Foundations, PBIP models, PBIR reports, PBIT and PBIX writing, the `DataModel` reader, DAX validation v2, distribution, the live viewer, agent authoring, languages | ✅ ([history/roadmap-done.md](history/roadmap-done.md)) |
| M11 | One UI: every command has its button | ✅ ([history/roadmap-done.md](history/roadmap-done.md#m11-one-ui-every-command-has-its-button-)) |
| M12 | Community visuals: nineteen BIcraft visuals built in | ✅ ([history/roadmap-done.md](history/roadmap-done.md#m12-community-visuals-)) |
| v0.1.0 to v0.16.2 | Releases of 2026-11-28 to 2027-01-01 | ✅ ([CHANGELOG.md](../CHANGELOG.md)) |
| next | Every open P1 gap closed, the plan above | ⏳ |
