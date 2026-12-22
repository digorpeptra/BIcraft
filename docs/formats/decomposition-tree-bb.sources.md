# Decomposition tree (black box): source log

Every source read or run for [decomposition-tree-bb.md](decomposition-tree-bb.md) (2026-11-04).
Power BI Desktop opens reports BIcraft generates; the rendered page is observed through its
WebView2 DevTools port (rendered DOM: text, element classes, ARIA labels, SVG attributes and
boxes) and driven with mouse events (`Input.dispatchMouseEvent`) on its own controls.

## 2026-11-04

| Kind | What | Use |
|---|---|---|
| public schema | `crates/pbir/schemas/visualConfiguration/2.7.0/schema.json` (vendored, MIT): `ExpansionState`, `RootExpansionState`, `NodeExpansionState`, `LevelExpansionState` (`isPinned`, `isLocked`, `AIInformation`), `AILevelInformation`, `AIDecompositionMethod` (`BestSplit`, `MaxSplit`, `MinSplit`) | the shape of the saved state |
| public schema | `crates/visuals/schemas/reportThemeSchema-2.157.json` (vendored, MIT), `visual-decompositionTreeVisual`: objects `tree`, `dataBars`, `dataLabels`, `categoryLabels`, `levelHeader`, `analysis`, `insights` and their enumerations (`density`, `connectorType`, `dataBarScalingType`, `aiMode`, `defaultClickAction`) | the formatting options |
| black-box | test `save`: a PBIX BIcraft generated (one tree, one column chart), Desktop 2.159.1231.0 (Store); the tree's "+" clicked, menu items clicked ("High value", a field, "Low value"), members clicked, Desktop's Save button clicked after each step; the PBIX Desktop saved unzipped and its `visual.json` read | the saved state, the AI re-choice on a path change, selection and highlighting of the other visual |
| black-box | tests D01–D14, then D15–D23 (`cargo xtask oracle-gen decomp`), one recording each with `oracles/decomposition-tree-oracle/record.ps1`; page captures kept outside the repository | values, fields, windows, geometry, AI choices, options |
| process | Desktop's version read from its package (`Get-AppxPackage`): 2.159.1231.0 | the version of every test above |

## 2026-12-17

| Kind | What | Use |
|---|---|---|
| black-box | tests X01–X14: trees of ours on the oracle's model and data (a `Net` measure that is negative for some products, a `BarColor` measure, `dataBars` options, a Tooltips field, 14-member levels from the root at heights from 300 to 960 px), opened in Desktop 2.161.732.0 (Store, UI fr-FR) and read through the DevTools port as for D01–D23; each level's scroll arrows clicked (`Input.dispatchMouseEvent`) and the window read after each click; a bar hovered and the tooltip's text read; captures kept outside the repository | negative bars, axis range, colours, tooltip rows, windows and scroll steps |
| black-box | tests D01–D33 (D01–D23 again, D24–D33 new: `Net` under `parentNode` and `topNode` scaling, an axis range around zero, a `Bar colour` measure on `positiveBarColor`, two column Tooltips fields aggregated Sum and Min, levels of 15, 28 and 42 members from calculated columns, a 300 px tree), one recording with `record.ps1` in Desktop 2.161.732.0 (Store, UI fr-FR); the scroll arrows' places read, D28's bar hovered and its tooltip rows read; screenshots of D02, D18, D22 and D26 measured for the tree's offset in the body and the bars' starts; captures kept outside the repository | 2.161's geometry, windows of longer levels, scaling, axis range, measure colours, column tooltips (`testsupport/decomp_oracle/corpus.json`; 2.159's kept as `corpus-2.159.json`) |
