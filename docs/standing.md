# Where BIcraft stands, by area

One score per area against what Power BI Desktop does there, with one line on what is missing
and the open gaps the score rests on. The gaps themselves are in [gaps.md](gaps.md), what works in
[FEATURES.md](dev/FEATURES.md), the feature-by-feature checklist in
[target-app-parity.md](target-app-parity.md). Where Desktop has nothing of the kind (the server, agents),
the area is scored against the Power BI service's embedding and Desktop's external tools. Scores are the maintainers' judgement, reviewed
whenever a gap they rest on opens or closes; they say nothing about speed (BIcraft's own numbers
are in [benchmarks.md](benchmarks.md)).

## Scoring rule

Each area is scored on what changes files and results first (as [gaps.md](gaps.md) ranks:
interoperability first), then on the common workflows:

| Score | Meaning |
|:-:|---|
| 5 | Everything Desktop does in the area that changes files or results is done and checked against Desktop or its engine; only look and workflow differences are left. |
| 4 | The common workflows work and are checked against Desktop; the open gaps are less common cases, or corners not checked yet. |
| 3 | The common workflows work, but some open gaps change files or results, or large parts are checked only against BIcraft's own tests or test servers. |
| 2 | Partial: several common workflows are missing. |
| 1 | A start: files are read or shown, little can be done with them. |
| 0 | Nothing yet. |

`cargo xtask plan-check` keeps the table in step with the gaps: it fails when a row cites a gap
that is no longer open, and when an open gap names a crate a row lists (the last column) without
that row citing it. `engine` and `ui` serve every area, so no row lists them; a gap naming only
them is cited where it belongs, by hand.

## Scores by area

| Area | Score | What is missing | Gaps | Crates |
|---|:-:|---|---|---|
| File formats | 4 | Smaller blocks that say where the others are, off by default, not opened in Desktop yet ([G990](gaps-open.md#g990-files-that-say-where-their-blocks-are-to-be-opened-in-desktop-2026-12-28)); other Desktop releases' files and a few opaque `metadata.sqlitedb` objects not checked; thin reports against a published model and Power Pivot not pursued | G10, G12, G16, G17, G50, G72, G98, G100, G256, G262, G776, G438, G478, G479, G504, G506, G508, G588, G590, G652, G736, G774, G806, G821, G830, G840, G844, G852, G862, G927, G834, G838, G950, G968, G990, G1106 | `pbix`, `pbip`, `pbixwriter`, `pbir`, `tmdl`, `tmsl`, `metadata`, `abf`, `vertipaq`, `xpress9`, `opc`, `layout`, `powerpivot`, `rdl` |
| Modeling | 4 | A few roles' blank rows, group shapes and quick measures not compared with Desktop | G61, G65, G75, G76 | `model` |
| DAX | 4 | A few arity deviations; 34 of 472 functions refused, and the 131 evaluated since 2026-12-23 (financial, statistical, INFO) and visual calculations' rarer forms not measured against the engine; the largest volumes not compared with it; `ALL` of a table inside a value of `SUMMARIZE` can leave a filter | G19, G31, G42, G71, G97, G154, G253, G287, G318, G404, G439, G442, G526, G544, G584, G585, G608, G642, G643, G674, G1158 | `dax` |
| Power Query | 3 | 338 library functions missing, none general (2026-12-23); folding, the Navigator of several sources and the privacy firewall not compared with Desktop; common steps run by blocks of columns since 2026-12-22, row functions on every core since 2026-12-28, a few rarer steps row by row | G21, G46, G58, G67, G68, G69, G108, G130, G141, G161, G164, G248, G261, G270, G287, G330, G331, G440, G460, G461, G482, G516, G528, G530, G532, G568, G578, G582, G583, G586, G620, G632, G636, G640, G660, G672, G674, G676, G680, G714, G724, G725, G736, G774, G811, G830, G856, G854, G855, G866, G834, G905, G927, G1042, G1103, G1096, G1116, G1152, G1044, G1074, G1307 | `data`, `M` |
| Report authoring | 4 | Some stored shapes (groups, list keys, button states) not seen in Desktop files; Desktop's look of a few panes | G47, G48, G52, G72, G102, G106, G129, G146, G1242 | `report` |
| Visuals | 3 | Drawing differences from Desktop (labels, axes, legends, highlight), the copied text of right-to-left PDFs and maps beyond the bundled places; BIcraft's own visuals not all seen in Desktop | G33, G34, G43, G46, G51, G52, G53, G56, G64, G73, G92, G99, G101, G105, G109, G110, G113, G114, G115, G116, G117, G118, G119, G146, G151, G154, G155, G156, G165, G196, G227, G254, G256, G272, G274, G287, G309, G311, G312, G315, G332, G334, G345, G367, G377, G420, G463, G517, G532, G534, G546, G604, G646, G866, G1016, G1017, G1042, G1086, G1087, G1092, G1102, G1134, G1180, G1181, G1206, G1212, G1226, G1214, G1216, G1217, G1218, G1219, G1241, G1220, G1263, G1279, G1265, G1287, G1273, G1301, G1327, G1309 | `render`, `visuals` |
| Interactions | 3 | Drill mode, header icons and a matrix's drill not all checked in Desktop; highlight drawing; persistent filters and personalized visuals not acted on | G29, G41, G51, G55, G62, G63, G66, G165 | |
| Connectors and DirectQuery | 3 | Most connectors tested against test servers only, no real tenant (PostgreSQL, MySQL, MariaDB, SQL Server, ClickHouse, Trino, Spark, Hive and Impala on real servers, Databricks on one workspace); DirectQuery's rarer layouts and large volumes | G10, G21, G68, G69, G141, G161, G164, G461, G482, G548, G612, G636, G856, G854, G968, G1138, G1261, G1307, G1308 | `sqlserver`, `postgres`, `mysql`, `snowflake`, `databricks`, `bigquery`, `oracle`, `db2`, `hana`, `hive`, `clickhouse`, `exasol`, `netezza`, `salesforce`, `trino`, `kusto`, `xmla`, `azstorage`, `cosmosdb`, `resourcegraph`, `amazons3`, `sigv4`, `athena`, `deltasharing`, `fhir`, `opensearch`, `ldap`, `webdata`, `sqlite`, `duckdb` |
| Server and embedding | 3 | Operating the embed frame with a screen reader; the viewer's rarer drawings; the browser test outside CI; a real phone | G29, G39, G55, G73, G74, G92, G162, G165, G227, G253, G256, G271, G315, G332, G432, G435, G436, G485, G502, G552, G568, G604, G606, G1283, G620, G636, G646, G649, G841, G1086, G1087, G1092, G1102, G1180, G1181, G1227, G1281, G1311, G1309 | `auth`, `web`, `controller`, `view` |
| Automation and agents | 4 | A merge by object works file by file, not across files; some databases go on with a cancelled query; the browser test outside CI | G39, G162, G436, G474, G486, G512, G518, G538, G542, G566, G568, G594, G600, G602, G616, G620, G676, G684, G961, G1066, G1103, G1227, G1309 | `mcp`, `cli`, `lsp` |
