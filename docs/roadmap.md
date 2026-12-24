# BIcraft roadmap: milestones and what's next

> **Last updated:** 2026-12-04 · **BIcraft:** v0.4.0 released · **Target:**
> Power BI Desktop 2.160.1151.0 (Store), under the "Interoperability first" rule of
> [gaps.md](gaps.md)

Forward-looking: where BIcraft is going and in what order. The one-page summary is
[ROADMAP.md](../ROADMAP.md); what BIcraft does today is in [FEATURES.md](FEATURES.md); every
shortfall is in [gaps.md](gaps.md); the parity numbers are in
[target-app-parity.md](target-app-parity.md). Hours are Opus 5.5 agent hours including tests,
**estimated** from each gap's effort size (S 3–10, M 10–30, L 30–60, XL 60–150, calibrated in
[target-app-parity.md](target-app-parity.md#top-20-missing-features-as-a-proposed-order-of-lots)).

## Alpha gate: Power BI's core workflows

What people do with Power BI Desktop every week, checked end to end with BIcraft's own tests and
the Desktop oracles (black box, AGENTS.md §8). "Partial" does not block the workflow: it marks its
weakest points, which lead the plan below. Publishing to the Power BI service is out of scope (a
closed service): BIcraft's files are checked in Desktop only.

| Core workflow | Works end to end? | Evidence | Hours to a full pass |
|---|---|---|---|
| Build a model and a report from scratch, save a PBIX or a PBIP, and open it in Desktop | yes | `model.new`, `project.new`, `report.apply` and the model and visual commands; the PBIX writer's facts verified in Desktop (`crates/pbixwriter/tests/verified_facts.rs`, [packaging-verification.md](formats/packaging-verification.md)); `oracles/packaging-oracle` and `oracles/layout-oracle` open BIcraft's files in Desktop | 0–5 |
| Open a received PBIX, edit it, save it back, and Desktop opens it | partial (not blocking) | The structural writer keeps what it does not change byte for byte (`crates/pbix/tests/structural_synthetic.rs`, `real_structural.rs` on the maintainers' local files through `BICRAFT_TESTDATA`); the corpus test opens and round-trips the synthetic files Desktop saved (`crates/engine/tests/corpus.rs`, skipped without `BICRAFT_CORPUS`). Checked on three Desktop releases only (G17); a few `metadata.sqlitedb` objects stay opaque (G16) | 10–30 |
| Refresh a model from files and databases | partial (not blocking) | Files: CSV, Excel, JSON, XML, text, web pages and folders, into a PBIP's data or a PBIX's `DataModel` (`model.refresh`, M11.18); a 20 M-row table BIcraft built opens in Desktop with the same answers. Databases: SQL Server, PostgreSQL, Snowflake and Databricks, Web, OData and SharePoint run only when allowed, tested against fake, test or trial servers (G68, G69, G21); a refresh over 16.7 M rows not yet opened in Desktop (G50) | 40–120 |
| Author DAX and M with validation | yes | The DAX validator's verdicts replayed from Microsoft's engine (`crates/dax/tests/oracle.rs`, 1166 expressions; the signature corpus of 472 functions); the evaluator's query results compared on the engine's recorded answers ([dax-oracle.md](dax-oracle.md)); M signatures of 416 functions agree with Desktop's M engine; the formula bar, the Advanced editor and `m.validate` check as you type | — |
| Share: a PDF of the report, a browser viewer | yes | `report.export_pdf` (tagged PDF, veraPDF finds no failed rule on synthetic exports, G53); `bicraft-cli view` and `bicraft-cli serve` serve the app in a browser with roles; reader interactions agree with the interaction oracle (180 of 180 visuals over 20 click states, [interaction-oracle.md](interaction-oracle.md)) | 5–15 |
| Read a report: cross-filter, drill, drillthrough, tooltips, bookmarks | yes | The app and the HTML viewer, measured against the interaction oracle; drill, drillthrough, tooltip pages and View as agree with Desktop 2.160 on a synthetic report, drill mode, matrix expansion and the saved drill state with 2.161.851.0; summarized and cross-report drillthrough not observed (G51) | 3–30 |
| An agent authors a report through MCP | yes | 323 engine commands, every one reachable from `bicraft-cli mcp` (`run_command`, `batch`) and the CLI; every command run with hostile parameters returns an error, never a panic (`crates/engine/tests/hostile_params.rs`); undo, atomic batches, `report.apply` | 0–5 |

Every core workflow passes or passes in part; none is blocked.

## Current focus (2026-12-02)

1. **Close the P1 gaps**: large refresh and the engine at scale (G50, G31, G32), connectors on
   real servers (G68, G69), DirectQuery compared (G10), the reader's drill states observed (G51).
   Lots 1–5 below.
2. **Results before looks**: options that change results applied (G106), the Power Query
   editor's M as Desktop's dialogs write it (G67; its M opened in Desktop 2026-12-18, every step
   gear read back 2026-12-19), refresh scope (G130).
3. **More connectors by weight** (G21): the databases and open formats people use most, each run
   only when allowed.

## Plan to the next release

The next release closes every open P1 gap and the P2 gaps that change files or results. This is a
proposal for the maintainers, who decide what a release holds. Ranked:

| # | Lot | Gaps | Hours | Moves | Needs a person |
|---|---|---|---|---|---|
| 1 | Large refresh: other sources streamed, a refresh over 16.7 M rows opened in Desktop | G50 (P1) | 10–30 | Data sources and refresh; Performance | a Desktop session |
| 2 | The engine at scale: the 100 M tier checked against reference results, aggregations measured at 100 M and on Linux, a first step beyond RAM | G31, G32 (P1) | 15–50 | Performance | |
| 3 | Connectors on real servers: SQL Server with a real domain and Kerberos, Web, OData and SharePoint on a real tenant, the privacy firewall compared, Databricks on a real workspace | G68, G69 (P1), G21 | 20–60 | Data sources and refresh | accounts on real servers |
| 4 | DirectQuery compared with Desktop; more visual shapes grouped at the source | G10 (P1) | 3–10 | DAX and M engine; Data sources | a Desktop session |
| 5 | Reader states observed in Desktop: summarized and cross-report drillthrough (drill mode, header icons, matrix expansion and saved drill state done 2026-12-17); highlights compared | G51 (P1), G29 | 15–45 | Features (viewer) | a Desktop session |
| 6 | Options that change results: relationships on load, import from sources and update on refresh applied, a PBIX's place observed (auto date/time, privacy levels and autodetect after load are) | G106 | 3–10 | DAX and M engine; File formats | |
| 7 | Power Query interoperability: the generated M and the group order opened in Desktop's editor (2026-12-18), every step gear read back (2026-12-19); a PBIX's refresh flag and schema only on an untyped column | G67, G130 | 20–60 | Data sources; File formats | a Desktop session |
| 8 | More connectors by weight: MySQL, Oracle, ODBC, Parquet and PDF files first | G21 | 30–60 | Data sources and refresh | test servers |
| 9 | DAX leftovers: visual calculations compared with Desktop's drawing, several roles' blank rows | G71, G65 | 20–55 | DAX and M engine | |
| 10 | Model and page authoring left: field parameter and group forms Desktop writes, page duplicate compared | G64, G75, G129 | 10–40 | Features | a Desktop session |
| 11 | The current Desktop release checked for written files | G17 | 3–10 | File formats and round trip | a Desktop session |
| 12 | macOS built and tested on GitHub's runners (AGENTS.md §5); the Linux desktop app in a full session | — | 5–15 | Platforms | |
| **Total** | | | **~160–460** | Agent ~80% → ~85%, data engineer ~45% → ~60% (estimated) | |

Lots 1–5 hold every P1: about 65–195 hours with the P2 items they carry, about 50–190 for the
P1 gaps alone. They parallelize well: lots 1–2 (engine,
pbix), 3 and 8 (connector crates), 5 (ui, render), 9 (dax, engine) touch different crates.

## After the next release: toward full parity

The rest of the P2 and P3 list in [gaps.md](gaps.md): the Model view (G61), ribbon placement
(G127), the mobile layout (G72), maps (G92), the decomposition tree and key influencers (G34,
G33), BIcraft's visuals in high contrast and their leftovers in Desktop (G105, G109, G110, G119),
high contrast compared (G73), CJK glyphs (G43), the readers of real exports (G103, G104),
legal review (G22, not an engineering estimate), the look of 2.160's surfaces (G128, G132) and
BIcraft's own Power Query ideas (G120, G124, G126, now in [own-ideas.md](own-ideas.md)), and the remaining Desktop feature holes that change
files or results (G46, sized XL). About 250–500 hours (**estimated**, rough: the effort sizes of
the open P2 gaps not in the plan, P3 items counted at their low end).

## Milestones

| Id | Milestone | Status |
|---|---|---|
| M0–M10 | Foundations, PBIP models, PBIR reports, PBIT and PBIX writing, the `DataModel` reader, DAX validation v2, distribution, the live viewer, agent authoring, languages | ✅ ([history/roadmap-done.md](history/roadmap-done.md)) |
| M11 | One UI: every command has its button | ✅ ([ROADMAP.md](../ROADMAP.md#m11-one-ui-every-command-has-its-button-)) |
| M12 | Community visuals: seventeen BIcraft visuals built in | ✅ ([ROADMAP.md](../ROADMAP.md#m12-community-visuals-)) |
| v0.1.0 | First release (2026-11-28) | ✅ ([CHANGELOG.md](../CHANGELOG.md)) |
| v0.2.0 | Second release (2026-12-02) | ✅ ([CHANGELOG.md](../CHANGELOG.md)) |
| v0.3.0 | Third release, macOS archives (2026-12-02) | ✅ ([CHANGELOG.md](../CHANGELOG.md)) |
| v0.4.0 | Fourth release: report templates, value styles, icon gallery, closer match with Desktop 2.160 (2026-12-04) | ✅ ([CHANGELOG.md](../CHANGELOG.md)) |
| next | Every open P1 gap closed, the plan above | ⏳ |

## Revision history

- 2026-12-02: created, in the shape of the Crafting Apps' `docs/roadmap.md` (alpha gate, plan,
  milestones); estimates from the gaps' effort sizes.
