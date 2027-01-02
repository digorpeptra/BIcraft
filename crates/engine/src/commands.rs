//! The command table. Add a command by adding a row here plus tests: through `Session::execute`
//! in the engine's integration tests (`crates/engine/tests/`: `commands/tests.rs` for the table,
//! `model/edit_tests.rs` for model edits, `files/save_tests.rs` for saving,
//! `report/report_tests.rs` for report, page and visual commands), inside the crate only when a
//! test needs a private item (docs/dev/checks.md, "Where engine tests go").

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bicraft_dax::deps::{self, ObjectRef};
use bicraft_dax::{Context, ExprKind, Validator};
use bicraft_opc::Package;
use serde_json::{Value, json};

use crate::command_ui::{Kind as K, Menu, Need, Obj, Param as P, Place, Tab};
use crate::params::{allow, opt_bool, str_param};
use crate::sandbox::{PathParam, ServerPolicy};
use crate::{Command, Replay, Session, Source, edit, pbix_struct, report, save, visual_props};

// Value lists shared by several forms (`command_ui.rs`).
const SAVE_FORMATS: &[&str] = &["pbix", "pbit", "pbip-tmdl", "pbip-tmsl", "bim"];
const MODES: &[&str] = &["import", "directQuery", "dual"];
/// The objects `dax.validate {kind}` checks an expression as.
const DAX_KINDS: &[&str] = &["measure", "calculated_column", "calculated_table"];
const DATA_TYPES: &[&str] = &[
    "string", "int64", "double", "decimal", "dateTime", "boolean", "binary", "variant",
];
const SUMMARIZE_BY: &[&str] = &[
    "none",
    "sum",
    "min",
    "max",
    "count",
    "average",
    "distinctCount",
    "default",
];
const CARDINALITY: &[&str] = &["one", "many"];
/// `visual.set_aggregation`'s choices (`none`: the column itself, "Don't summarize").
const AGGREGATION_NAMES: &[&str] = &[
    "none",
    "Sum",
    "Avg",
    "Count",
    "Min",
    "Max",
    "CountNonNull",
    "Median",
    "StandardDeviation",
    "Variance",
];
const FILTER_OPS: &[&str] = &[
    "=",
    "<>",
    ">",
    ">=",
    "<",
    "<=",
    "contains",
    "not_contains",
    "starts_with",
    "not_starts_with",
];
pub(crate) const INTERACT_ACTIONS: &[&str] = &[
    "page",
    "back",
    "slicer_toggle",
    "slicer_select_all",
    "slicer_set",
    "slicer_clear",
    "slicer_range",
    "slicer_text",
    "slicer_relative",
    "select",
    "clear_selection",
    "clear_slicers",
    "apply_slicers",
    "slicer_apply",
    "button",
    "bookmark",
    "bookmark_deselect",
    "decomp_path",
    "decomp_expand",
    "decomp_collapse",
    "decomp_scroll",
    "key_influencers",
    "key_influencers_select",
    "key_influencers_sort",
    "drill_down",
    "drill_up",
    "drill_next",
    "drill_expand",
    "drill_mode",
    "matrix_expand",
    "matrix_collapse",
    "drillthrough",
    "drillthrough_apply",
    "tooltip",
    "focus",
    "show_table",
    "records",
    "rows",
    "spotlight",
    "sort",
    "tree_toggle",
    "gantt_toggle",
    "slicer_open",
    "scatter_drawing",
    "filter",
    "filter_clear",
    "choices",
    "view_as",
    "reset",
];

pub static COMMANDS: &[Command] = &[
    Command {
        id: "file.open",
        label: "Open a PBIX, PBIT, PBIP project or model.bim, or import an Excel Power Pivot workbook",
        params: "{path: string, data_root?: string, cache_abf?: string}: a .pbix/.pbit file, a .pbip file or project folder, a model.bim, or an Excel workbook (.xlsx/.xlsm) with a Power Pivot data model, imported into a new Power BI model held in memory (the result's `imported`; save it with file.save_as, the workbook is never written; docs/formats/powerpivot.md); or (M11.36) a .vpax, .pbids, .pq/.m, .pqt, a Dataflow mashup.pq or queryMetadata.json, a CDM model.json or *.manifest.cdm.json, or a folder holding one of them, read into a new unsaved model (as model.new: save it with file.save_as; the result adds `format`, `notes`, `unread` ([{place, count}]: the fields and parts of the file that were not used), `about` (what it says of itself), for a .vpax `statistics` (also model.storage_stats), for a .pbids `connections` (each one's source.navigate params); a .pbit with parameters adds `parameters`, as parameter.list. `data_root` is the only folder Power Query File.Contents may read when bicraft runs a table's M query (viewer previews, structural saves); without it (the default, also \
                 after another file.open) no file is read. `cache_abf` (PBIP only): read the project's data \
                 from this file instead of its own .pbi/cache.abf (e.g. a throwaway copy reading the \
                 original's cache); opened read-only, never written or copied; it must exist and be readable",
        run: file_open,
        server: ServerPolicy::paths(&[
            PathParam::one("path"),
            PathParam::clearable("data_root"),
            PathParam::clearable("cache_abf"),
        ])
        .opens(),
        replay: Replay::Base,
        place: Place::ribbon(Tab::File, "File", "Open", "folder"),
        shortcut: Some("Ctrl+O"),
        enabled: &[],
        form: &[
            P::req("path", K::Path),
            P::opt("data_root", K::Path),
            P::opt("cache_abf", K::Path),
        ],
    },
    Command {
        id: "session.revision",
        label: "The session's revision (optimistic concurrency) and unsaved-changes flags",
        params: "{}: returns {revision, dirty, report_dirty}. The revision goes up by one after every command that may have changed the session (model, report, open file, settings); read-only commands leave it alone. run_command and batch take `expected_revision` to run only on that revision, and every command takes `read_revision` in its params, the revision its content was read at: what another editor changed since stays, or the command is refused where both changed the same thing (docs/dev/web-deployment.md, \"Concurrency\")",
        run: |s, p| session_revision(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Session revision", "info"),
        shortcut: None,
        enabled: &[],
        form: &[],
    },
    Command {
        id: "file.inspect",
        label: "Describe the open file: kind, parts, formats, unsaved changes",
        params: "{}",
        run: |s, p| file_inspect(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::File, "Info", "File info", "info"),
        shortcut: None,
        enabled: &[Need::File],
        form: &[],
    },
    Command {
        id: "file.take_changes",
        label: "Bring in what another program changed in the open file, keeping the unsaved edits",
        params: "{keep?: \"mine\"|\"theirs\"|{place: \"mine\"|\"theirs\", ...} (whose version stays of what both sides \
                 changed: of all of it, or of each thing by the place the refusal names, as \
                 `tables[Sales].measures[Total].expression`; what is not named is refused still)}: \
                 reads the file again when it is not as the session read or saved it last (another BIcraft, \
                 Power BI Desktop, git, a synchronised folder), and merges by object what changed in it with \
                 the session's unsaved edits, which stay unsaved. Returns {path, changed, dirty, report_dirty}; \
                 `changed: false`: the file holds what it held. Refused, with nothing changed, when both sides \
                 changed the same thing (the message names it) and `keep` does not say whose, or the file does not read as it is now. \
                 edit.undo goes on taking back the session's own edits (`anyone: true`: the other program's \
                 changes too). file.inspect's `changed_on_disk` says when there is something to bring in \
                 (docs/several-programs.md)",
        run: crate::take_changes::file_take_changes,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Base,
        place: Place::palette("Bring in changes", "reload"),
        shortcut: None,
        enabled: &[Need::File],
        form: &[P::opt("keep", K::Enum(&["mine", "theirs"]))],
    },
    Command {
        id: "file.set_cache_abf",
        label: "Read the open PBIP project's data from an explicit cache.abf file (read-only) instead of its own .pbi/cache.abf",
        params: "{cache_abf: string|null (a cache.abf file; null: the project's own .pbi/cache.abf again)}: \
                 returns {cache_abf, project_cache_abf}; the file must exist and be readable (an error, never \
                 a silent fallback); bicraft never writes or copies it, and file.save_as refuses a project \
                 whose cache would land on it. file.open resets it (or sets it with its own cache_abf)",
        run: crate::cache_abf::file_set_cache_abf,
        server: ServerPolicy::paths(&[PathParam::clearable("cache_abf")]),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Analyze, "BIcraft deployment", "Data cache file", "folder"),
        shortcut: None,
        enabled: &[Need::Project],
        form: &[P::req("cache_abf", K::Path)],
    },
    Command {
        id: "file.save",
        label: "Save the model (and the edited report) back to the open file",
        params: "{backup?: bool (default true), overwrite?: bool, data_root?: string}: PBIP projects and model.bim files are \
                 rewritten; PBIX/PBIT files are rewritten in place (atomically, keeping `<name>.bak` unless \
                 backup is false). On a PBIX, structural edits (tables, columns, relationships added, removed \
                 or renamed; table.import/table.set_data data) are written with their VertiPaq data: import \
                 tables run their M query in bicraft's Power Query evaluator (literals, Enter data, common \
                 transforms; Csv.Document/Json.Document/Excel.Workbook files only under `data_root`, which \
                 is kept for the session), calculated tables and columns are evaluated by bicraft's DAX \
                 evaluator; text is stored as Analysis Services stores it; what cannot be written exactly is \
                 refused with the reasons. A PBIP \
                 report with unsaved edits is written as PBIR; a legacy report.json project is \
                 converted to PBIR. A save changes every file or none, and is refused when another program \
                 changed the file since it was opened (overwrite: true writes over it). A PBIX/PBIT with nothing \
                 to save is left as it is, its backup too: the answer says unchanged: true",
        run: save::file_save,
        server: ServerPolicy::paths(&[PathParam::clearable("data_root")]),
        replay: Replay::Base,
        place: Place::ribbon(Tab::File, "File", "Save", "save"),
        shortcut: Some("Ctrl+S"),
        enabled: &[Need::File],
        form: &[
            P::flag("backup", true),
            P::flag("overwrite", false),
            P::opt("data_root", K::Path),
        ],
    },
    Command {
        id: "file.save_as",
        label: "Save (or convert) the model and report to a PBIX, PBIT, new PBIP project or model.bim; the target becomes the open file",
        params: "{path: string, format?: \"pbix\"|\"pbit\"|\"pbip-tmdl\"|\"pbip-tmsl\"|\"bim\", \
                 report_format?: \"keep\"|\"pbir\", cache?: bool, empty_tables?: bool, overwrite?: bool, \
                 strict?: bool, data_root?: string (as for file.save)}: the \
                 format defaults from the extension (.pbix, .pbit, .bim, otherwise pbip-tmdl); \
                 `out/Sales.pbip` (or `out/Sales`) creates the project Sales in `out` (never over an \
                 existing one); `overwrite` replaces an existing .pbix/.pbit/.bim. Conversions: PBIX → \
                 PBIP/PBIT, PBIT ↔ PBIP, PBIP TMSL ↔ TMDL, PBIP/PBIT/model.bim/new model → PBIX (a \
                 project's rows are the newest known of each table, those its last model.refresh kept or \
                 .pbi/cache.abf's, with no source asked again; `read_at` in the result says when each table's \
                 were read, `warnings` which are kept ones; a table neither holds is computed: \
                 M queries run in bicraft's Power Query evaluator, files only under data_root, calculated \
                 tables and columns in its DAX evaluator; a table whose source bicraft cannot run, such as \
                 a database connector, is refused by name unless `empty_tables` writes it without rows for \
                 Desktop to load on refresh). A legacy \
                 report stays legacy (report.json / Report/Layout) unless report_format is \"pbir\". A PBIP \
                 made from a PBIX (or a project with a cache) gets .pbi/cache.abf so Desktop opens it with \
                 data, and a project made from a project the rows its last model.refresh kept (`cache: false` \
                 skips both). The model diagram and the report's StaticResources and \
                 CustomVisuals are carried over; dropped parts are listed in `warnings`. A model.bim holds \
                 no report. Paths Power BI Desktop cannot read (260+ characters) are reported in \
                 `warnings` and `long_paths`; with `strict` they are an error and nothing is written",
        run: save::file_save_as,
        server: ServerPolicy::paths(&[PathParam::one("path"), PathParam::clearable("data_root")]),
        replay: Replay::Base,
        place: Place::ribbon(Tab::File, "File", "Save as", "save-as"),
        shortcut: Some("Ctrl+Shift+S"),
        enabled: &[Need::Model],
        form: &[
            P::req("path", K::Path),
            P::opt("format", K::Enum(SAVE_FORMATS)),
            P::opt("report_format", K::Enum(&["keep", "pbir"])),
            P::opt("cache", K::Bool),
            P::opt("empty_tables", K::Bool),
            P::flag("overwrite", false),
            P::flag("strict", false),
            P::opt("data_root", K::Path),
        ],
    },
    Command {
        id: "file.redact",
        label: "Write a redacted copy of a file: no queries, comments or connection details, and a list of what to read before sharing it (data on request)",
        params: "{path: string (.pbix/.pbit/.bim/.pbip or project folder), out: string (same kind: .pbix/.pbit/.bim, or \
                 a new .pbip; not needed with dry_run), data?: bool (default false: also replace the stored text values of \
                 the import and calculated tables (a PBIX, a project's .pbi/cache.abf), the texts of the queries' literal \
                 data (Enter data, #table) and of calculated tables' DAX literal rows; numbers, dates and \
                 logicals are kept), texts?: bool (default false: each text that the report shows, in its text boxes and its \
                 visuals' settings, becomes a plain one of its length; names and the values that filters compare with \
                 stay), pictures?: bool (default false: each picture of the report becomes a plain one of its size, but \
                 those of a custom visual's own code), overwrite?: bool, dry_run?: bool (keep nothing: the copy is made and read in a temporary folder, and what would go and what \
                 would stay are listed)}: \
                 opens `path` in a private session and writes a copy that keeps what is known to be harmless: the \
                 Power Query queries and parameters are taken out (each gives the same columns and types and no row, or the \
                 rows it wrote itself when the file has them nowhere else), and so are the comments of the formulas, the \
                 descriptions, the annotations Power BI does not write, the settings of the data sources, the synonyms, the \
                 DataMashup's texts, UnappliedChanges, SecurityBindings and the files that are none of a project's; a \
                 connection string, credential, key, token, account (e-mail address, role member), server or database name, file \
                 path or URL found elsewhere becomes a stable placeholder (the same value always gets the same one: \
                 server_1.redacted.invalid, database_1, C:\\redacted\\path_1.csv, https://redacted.invalid/url_1, \
                 connection_1, credential_1, account_1@redacted.invalid, value_1). The stored rows, the names, the formulas and \
                 the report stay, so the measures and visuals give the same values (a project's .pbi folder holds a rebuilt \
                 cache.abf only, with the newest rows of each table). The copy is opened again, compared and searched: a value \
                 that was to go deletes the copy and fails. Then the finished copy is read once more, and what it says that is not known \
                 to be harmless is listed with its place in check.unchecked (rows, texts of formulas and of the report, \
                 pictures, custom visuals…), what is kept on purpose in check.kept (names). verified is always false: \
                 nothing proves that a copy holds no secret, so read the lists before sharing it. The open file is not \
                 touched. Returns {from, out, dry_run, redacted, kinds, placeholders: [{kind, placeholder, count, places}], \
                 data, data_values, texts, pictures, removed_parts, left_out: [{code, count, what}], verified: false, check: {summary: \
                 [{code, count, what}], bytes_searched, kept: [{code, place, what}], kept_count, unchecked: [{code, place, what}], unchecked_count}, notes}; the \
                 original values are never returned. Also `bicraft-cli redact IN OUT [--data] [--texts] [--pictures]` and `bicraft-cli redact IN --dry-run`",
        run: crate::redact::file_redact,
        server: ServerPolicy::paths(&[PathParam::delegated("path"), PathParam::delegated("out")]),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::File, "Export", "Redact a copy", "export"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::req("path", K::Path),
            P::opt("out", K::Path),
            P::flag("data", false),
            P::flag("texts", false),
            P::flag("pictures", false),
            P::flag("overwrite", false),
            P::flag("dry_run", false),
        ],
    },
    Command {
        id: "file.convert",
        label: "Convert a file to another format without opening it (PBIX/PBIT/PBIP/model.bim)",
        params: "{from: string, to: string, format?, report_format?, cache?, empty_tables?, overwrite?, \
                 strict?, data_root?}: opens `from` (with `data_root`) in a private session and runs \
                 file.save_as {path: to, ...} there (same rules and result, plus `from`); the open file and \
                 its unsaved edits are not touched",
        run: crate::convert::file_convert,
        server: ServerPolicy::paths(&[
            PathParam::delegated("from"),
            PathParam::delegated("to"),
            PathParam::delegated("data_root"),
        ]),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::File, "Export", "Convert a file", "export"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::req("from", K::Path),
            P::req("to", K::Path),
            P::opt("format", K::Enum(SAVE_FORMATS)),
            P::opt("report_format", K::Enum(&["keep", "pbir"])),
            P::opt("cache", K::Bool),
            P::opt("empty_tables", K::Bool),
            P::flag("overwrite", false),
            P::flag("strict", false),
            P::opt("data_root", K::Path),
        ],
    },
    Command {
        id: "file.diff",
        label: "Compare two files of any format (PBIX, PBIT, PBIP, model.bim) through the model: tables, columns, measures, relationships, roles, pages, visuals, filters, bookmarks",
        params: "{a: string|null, b: string|null (the files before and after; null: nothing, for a file \
                 added or deleted), a_label?, b_label?: string (names shown instead of the paths), scope?: \
                 \"all\"|\"model\"|\"report\", ignore_formatting?, ignore_positions?, ignore_whitespace?: bool, \
                 format?: \"json\" (default)|\"text\"|\"markdown\" (adds `text` or `markdown`)}: reads both \
                 sides metadata only (a PBIX DataModel is never decompressed beyond its metadata; the \
                 data snapshots are compared by size and CRC-32). Objects are matched by name, lineage tag, \
                 case or content, so renames and moves are reported as such; DAX and M changes that only \
                 touch whitespace or comments are marked `cosmetic`. Returns {a, b, identical, summary, \
                 data?, changes: [{area, object, id, change: added|removed|changed|renamed|moved, from?, \
                 how?, label?, properties?, fields?, formatting?, before?, after?}], notes?} \
                 (docs/diff.md). The open file is not touched",
        run: |s, p| crate::diff::file_diff(s, p),
        server: ServerPolicy::paths(&[PathParam::clearable("a"), PathParam::clearable("b")]).read_only(),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::File, "Compare", "Compare files", "compare"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::req("a", K::Path),
            P::req("b", K::Path),
            P::opt("a_label", K::Text),
            P::opt("b_label", K::Text),
            P::opt("scope", K::Enum(&["all", "model", "report"])),
            P::flag("ignore_formatting", false),
            P::flag("ignore_positions", false),
            P::flag("ignore_whitespace", false),
            P::opt("format", K::Enum(&["json", "text", "markdown"])),
        ],
    },
    Command {
        id: "file.textconv",
        label: "A canonical text form of a file's model and report (for git textconv and line diffs)",
        params: "{file: string}: a .pbix/.pbit/.pbip/model.bim or project folder, read metadata only; \
                 returns {kind, text}: objects sorted by name, one property per line, expressions as \
                 indented blocks, format noise left out",
        run: |s, p| crate::diff::file_textconv(s, p),
        server: ServerPolicy::paths(&[PathParam::one("file")]).read_only(),
        replay: Replay::Skip,
        place: Place::palette("Text form of a file", "file"),
        shortcut: None,
        enabled: &[],
        form: &[P::req("file", K::Path)],
    },
    Command {
        id: "rdl.outline",
        label: "Outline of a paginated report file (.rdl): data sources, datasets, parameters and report items",
        params: "{path: string}: a paginated report definition (.rdl, Report Definition Language, the \
                 2005 to 2016 namespaces), read only (docs/formats/rdl.md); returns {namespace, version, \
                 data_sources: [{name, kind: embedded|shared, extension?, connection? (passwords, keys, \
                 tokens and secrets masked), integrated_security?, reference?}], datasets: [{name, \
                 data_source?, command_type?, command_text?, shared_dataset?, query_parameters: [{name, \
                 value}], fields: [{name, data_field?, value?, type_name?}]}], parameters: [{name, \
                 data_type, prompt?, nullable, allow_blank, multi_value, hidden, defaults, \
                 defaults_from?, allowed_values: [{value?, label?}], allowed_from?: {dataset, \
                 value_field?, label_field?}}], items: [{kind (tablix, chart, textbox, image, \
                 subreport, rectangle, ...), name, location: body|page_header|page_footer, \
                 container?, dataset?, fields, report_name?, image_source?, image_value?}]}. Nothing \
                 is rendered or evaluated; the session is unchanged",
        run: |s, p| crate::rdl_outline::rdl_outline(s, p),
        server: ServerPolicy::paths(&[PathParam::one("path")]).read_only(),
        replay: Replay::Skip,
        place: Place::palette("Paginated report outline", "file"),
        shortcut: None,
        enabled: &[],
        form: &[P::req("path", K::Path)],
    },
    Command {
        id: "file.merge",
        label: "Merge two versions of a project, a PBIX or one file by object, as git's merge driver does",
        params: "{base, ours, theirs: string (the common ancestor and the two versions: three project \
                 folders or .pbip files, three .pbix or .pbit, or three versions of one file), path?: string (one file: its real \
                 name, which picks the format; default `ours`), out?: string (write the merge there: a file, \
                 or for a project an empty folder or ours' own; for a package, a package, which keeps ours' \
                 rows, or a folder for a project; without it the answer carries a file's \
                 `text`, and a project is only tried), report?: string (write the conflicts and problems there \
                 as JSON), on_conflict?: markers|ours|theirs (what is written where both sides changed one \
                 value: both between git's conflict markers, the default, or one side's)}: a three-way merge \
                 by object of a .tmdl file, a .bim (model.bim), a JSON file of a project, or every file of a \
                 project or a package; any other single file is refused. What one side renamed, and a \
                 measure it moved to another table, is followed in what the other wrote: `followed`. Objects are matched by kind and name, then by \
                 lineageTag (a rename on one side follows the object, and a renamed table its file); a \
                 property changed on one side takes that side's value, changed on both to different values is \
                 a conflict; added on one side is kept; deleted on one side and unchanged on the other is \
                 deleted, changed on the other is a conflict (a page or a visual as one object); order changes \
                 alone are not changes but for pages, a visual's fields, hierarchy levels and calculation \
                 items, and ours' order and text are kept for everything theirs did not change. The merged \
                 project or model.bim is read and its references resolved: `problems` lists what neither side \
                 had. A package with conflicts is written only with on_conflict ours or theirs \
                 (`not_written` says so). Returns {kind: tmdl|tmsl|pbir|json|project|package, clean (no conflict and no error among the \
                 problems), conflicts: [{file?, path, property, base, ours, theirs}], problems?: [{severity, \
                 object, message, renamed?: [{from, to, by}]}], changes?: [{file, change}] (a project: what \
                 changes in ours), followed?: [{from, to, by}], not_written?, out?, report?, text?} (docs/diff.md, \"Merging branches\"). Also \
                 `bicraft-cli merge` and `bicraft-cli merge-driver %O %A %B %P`",
        run: |s, p| crate::merge::file_merge(s, p),
        server: ServerPolicy::paths(&[
            PathParam::one("base"),
            PathParam::one("ours"),
            PathParam::one("theirs"),
            PathParam::one("out"),
            PathParam::one("report"),
        ])
        .read_only_unless(&["out", "report"]),
        replay: Replay::Skip,
        place: Place::palette("Merge two versions of a file", "compare"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::req("base", K::Path),
            P::req("ours", K::Path),
            P::req("theirs", K::Path),
            P::opt("path", K::Text),
            P::opt("out", K::Path),
            P::opt("report", K::Path),
            P::opt("on_conflict", K::Enum(&["markers", "ours", "theirs"])),
        ],
    },
    Command {
        id: "objects.import",
        label: "Copy measures, tables, columns, calculation groups, functions, M queries, roles, pages, visuals, bookmarks or the theme from another file into the open one",
        params: "{source: string (a .pbix/.pbit/.pbip/model.bim or project folder, opened read-only in a \
                 private session), measures?, tables?, columns?, calculation_groups?, functions?, \
                 expressions?, roles?, pages?, bookmarks?: [string] (names, `Table[Name]`, `*`/`?` \
                 patterns; columns: calculated columns `Table[Column]`), visuals?: [\"Page/visual\" | \
                 {page, visual}] with target_page?: string, theme?: bool (the custom theme), \
                 relationships?: bool (default true: the source's relationships of imported tables), \
                 include_dependencies?: bool (default true: the DAX/M objects the selection uses that \
                 the target lacks, listed in `dependencies` with `required_by`), on_conflict?: \
                 \"fail\" (default)|\"skip\"|\"replace\"|\"rename\", rename_suffix?: string (default \
                 \" (imported)\"), into_table?: string (target table of imported measures), \
                 allow_broken?: bool, dry_run?: bool}: one undoable edit. Renames rewrite the DAX and \
                 report bindings of the imported set; duplicate lineage tags are regenerated. Refused \
                 (nothing changes) when imported DAX or visual fields would not resolve in the target \
                 unless allow_broken. Returns {objects: [{kind, name, table?, action: \
                 added|replaced|renamed|skipped, reason, required_by?, source_name?}], dependencies, \
                 relationships, conflicts, lineage_tags_regenerated, broken, broken_fields, warnings, \
                 applied, would_apply?, errors?, source_read? (a source file.open reads into a new model, \
                 a .vpax, .pbids, .pqt…: {file, format, notes: [{kind, text}], unread: [{place, count}]}, \
                 what its reader remarked and left out)}",
        run: crate::import::objects_import,
        server: ServerPolicy::paths(&[PathParam::delegated("source")]),
        replay: Replay::Copy,
        place: Place::ribbon(Tab::File, "Import", "Import from a file", "import"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("source", K::Path),
            P::opt("measures", K::List),
            P::opt("tables", K::List),
            P::opt("columns", K::List),
            P::opt("calculation_groups", K::List),
            P::opt("functions", K::List),
            P::opt("expressions", K::List),
            P::opt("roles", K::List),
            P::flag("relationships", true),
            P::opt("pages", K::List),
            P::opt("visuals", K::List),
            P::opt("target_page", K::Name(Obj::Page)),
            P::opt("bookmarks", K::List),
            P::flag("theme", false),
            P::flag("include_dependencies", true),
            P::opt("on_conflict", K::Enum(&["fail", "skip", "replace", "rename"])),
            P::opt("rename_suffix", K::Text),
            P::opt("into_table", K::Name(Obj::Table)),
            P::flag("allow_broken", false),
            P::flag("dry_run", false),
        ],
    },
    Command {
        id: "file.open_in_desktop",
        label: "Open the session's saved file in Power BI Desktop (the OS default application for .pbix/.pbit/.pbip)",
        params: "{dry_run?: bool (only report what would be opened)}: opens the saved .pbix/.pbit file, or the \
                 project's .pbip file, with the operating system's default application (explorer.exe on \
                 Windows, open on macOS, xdg-open elsewhere; no shell). Never a path from the caller: \
                 only the session's own file. Returns {path, opened, unsaved, warning?}; unsaved edits \
                 are not in the opened file (file.save first). Fails when nothing is saved yet, for a \
                 standalone model.bim, or when no application handles the file. bicraft itself never \
                 needs Power BI Desktop",
        run: crate::desktop_open::file_open_in_desktop,
        server: ServerPolicy::denied(
            "it launches an application on the server (download the saved file instead)",
        ),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Home, "Share", "Open in Desktop", "open-in-desktop"),
        shortcut: None,
        enabled: &[Need::SavedReportFile],
        form: &[P::flag("dry_run", false)],
    },
    Command {
        id: "project.new",
        label: "Create a PBIP project from the open model and report (or empty ones) and open it",
        params: "{dir: string, name: string, format?: \"tmdl\"|\"tmsl\", strict?: bool, culture?: string \
                 (an empty model's; default en-US), page?: string (the blank report's page; default Page 1)}: creates \
                 `<dir>/<name>.pbip`, `<name>.SemanticModel/` (TMDL by default) and `<name>.Report/` (the \
                 open report as PBIR, or a blank one-page report). Paths Power BI Desktop cannot read \
                 (260+ characters, including the files Desktop adds) are reported in `warnings` and \
                 `long_paths`; with `strict` they are an error and nothing is written",
        run: save::project_new,
        server: ServerPolicy::paths(&[PathParam::one("dir")]),
        replay: Replay::Base,
        place: Place::ribbon(Tab::File, "File", "New project", "folder"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::req("dir", K::Path),
            P::req("name", K::Text),
            P::opt("format", K::Enum(&["tmdl", "tmsl"])),
            P::flag("strict", false),
            P::opt("culture", K::Text),
            P::opt("page", K::Text),
        ],
    },
    Command {
        id: "model.new",
        label: "Start a new empty model in memory (save it with project.new or file.save_as)",
        params: "{name: string, culture?: string (default en-US)}",
        run: edit::model_new,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Base,
        place: Place::ribbon(Tab::File, "File", "New model", "plus"),
        shortcut: Some("Ctrl+N"),
        enabled: &[],
        form: &[P::req("name", K::Text), P::opt("culture", K::Text)],
    },
    Command {
        id: "template.list",
        label: "List the built-in report templates (File › New): names, descriptions, categories, pages and thumbnails",
        params: "{lang?: string (en or fr, or a language tag; default the session's UI language), thumbnails?: bool \
                 (default true)}: returns {lang, categories: [{id, name}], templates: [{id, name, description, \
                 category, category_name, pages, variants, as_of, thumbnail (a data: URL of a PNG of the first \
                 page)}]}",
        run: |s, p| crate::template::template_list(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Report templates", "page"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::opt("lang", K::Enum(&["en", "fr"])),
            P::opt("thumbnails", K::Bool).with_default("true"),
        ],
    },
    Command {
        id: "template.new",
        label: "Replace the model and report with a built-in report template, its data moved to the current period",
        params: "{id: string (see template.list), lang?: string (en or fr; default the session's UI language), \
                 name?: string (the model's name), variant?: string (another layout of the report, e.g. phone; \
                 see template.list), as_of?: \"YYYY-MM-DD\" (the date taken as today; default the session's, see \
                 view.set_as_of, else the clock)}: runs the template's commands in one step (all or nothing): a new \
                 unsaved model with its synthetic data, measures, theme and report, as model.new does. The data's \
                 dates move by whole months so that its last month is the last complete month before today \
                 (date tables rebuilt, their year, month, quarter and week columns computed again). Returns {id, \
                 lang, variant, model, pages, steps, ran, shifted_months, as_of (the data's last date)}",
        run: crate::template::template_new,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Base,
        place: Place::ribbon(Tab::File, "File", "New from template", "page"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::req("id", K::Text),
            P::opt("lang", K::Enum(&["en", "fr"])),
            P::opt("name", K::Text),
            P::opt("variant", K::Text),
            P::opt("as_of", K::Text),
        ],
    },
    Command {
        id: "model.set",
        label: "Change the model's culture, implicit-measure policy, source query culture, auto date/time, relationship load options or parallel loading",
        params: "{culture?: string (e.g. en-US), discourage_implicit_measures?: bool, source_query_culture?: \
                 string|null, auto_date_time?: bool, relationship_import?: bool, relationship_refresh?: bool, \
                 autodetect_relationships?: bool, parallel_loading?: integer, selection_expression_behavior?: automatic|visual|nonVisual, force?: bool}: a PBIX with data stores its texts again \
                 in the order of the new culture at its save (one BIcraft does not know is refused). auto_date_time (File > Options > Data load) sets the annotation \
                 __PBI_TimeIntelligenceEnabled and applies it: on, every date column of an import table \
                 that is not the many side of a relationship and has no variation gets a hidden \
                 calculated LocalDateTable_<guid> (Date, Year, MonthNo, Month, QuarterNo, Quarter, Day, \
                 Date Hierarchy), a datePartOnly relationship and a default variation, so \
                 'T'[Date].[Year] reads it, and while it stays on later edits and table.import give new \
                 date columns theirs; off removes every auto date table, its relationships and the \
                 variations that point to it (refused while DAX uses one unless force). Returns \
                 auto_date_time and auto_date_tables {added: [{table, column, date_table}]} or {removed, \
                 removed_relationships, used_by}. The relationship options (File > Options > Data load) \
                 are the editor settings a PBIP keeps in <Name>.SemanticModel/.pbi/editorSettings.json \
                 (relationshipImportEnabled, relationshipRefreshEnabled, autodetectRelationships; other \
                 properties kept; a new file starts with Desktop's defaults; a PBIX keeps them in its \
                 Settings part, QueriesSettings and ReportSettings), applied by a \
                 project's model.refresh: relationship_import on makes the foreign keys SQL Server, \
                 PostgreSQL and MySQL sources hold among the tables it loads for the first time \
                 relationships (many-to-one, single direction; composite keys and tables already \
                 related passed over), relationship_refresh on makes later refreshes update or delete \
                 the relationships imported so as their keys change. autodetect_relationships on (also \
                 when no file sets it, as Desktop starts a new file; a project file without it reads as \
                 off) makes source.load and query.apply run relationship.autodetect on the tables they \
                 add and add what it finds, in their undo step; a refresh never does, as in Desktop \
                 2.160. parallel_loading (File > Options > Data load > Parallel loading of tables): \
                 0 for BIcraft's default (the machine's cores, at most 8), 1 for one table at a time, \
                 up to 64 for at most that many; kept in the model's maxParallelismPerRefresh, and 1 \
                 also turns parallelQueryLoading off in the editor settings (a PBIX's \
                 ReportSettings.IsParallelQueryLoadingEnabled), as Desktop writes \"One\". selection_expression_behavior \
                 is what a calculation group without a multiple_or_empty_selection_expression \
                 (calculation_group.set) gives when several of its items are selected: visual a blank, \
                 nonVisual the measure without the group; automatic, the default, is nonVisual today. Every \
                 result also returns the three relationship options (null: not set) and \
                 parallel_loading",
        run: crate::model_props::model_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::File, "Options", "Model properties", "settings"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("culture", K::Text),
            P::opt("discourage_implicit_measures", K::Bool),
            P::opt("source_query_culture", K::Text),
            P::opt("auto_date_time", K::Bool),
            P::opt("relationship_import", K::Bool),
            P::opt("relationship_refresh", K::Bool),
            P::opt("autodetect_relationships", K::Bool),
            P::opt("parallel_loading", K::Integer),
            P::opt(
                "selection_expression_behavior",
                K::Enum(&["automatic", "visual", "nonVisual"]),
            ),
            P::flag("force", false),
        ],
    },
    Command {
        id: "model.set_annotation",
        label: "Set or remove an annotation of the model",
        params: "{name, value: string|null}: null removes it; returns `previous`",
        run: crate::model_props::model_set_annotation,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Model annotation", "edit"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("name", K::Text), P::req("value", K::Text)],
    },
    Command {
        id: "table.set_annotation",
        label: "Set or remove an annotation of a table",
        params: "{table, name, value: string|null}: null removes it; returns `previous`",
        run: crate::model_props::table_set_annotation,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Table annotation", "edit"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("name", K::Text),
            P::req("value", K::Text),
        ],
    },
    Command {
        id: "column.set_annotation",
        label: "Set or remove an annotation of a column",
        params: "{table, column, name, value: string|null}: null removes it; returns `previous`",
        run: crate::model_props::column_set_annotation,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Column annotation", "edit"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("column", K::Name(Obj::Column)),
            P::req("name", K::Text),
            P::req("value", K::Text),
        ],
    },
    Command {
        id: "measure.set_annotation",
        label: "Set or remove an annotation of a measure",
        params: "{measure, table? (checked when given), name, value: string|null}: null removes it; \
                 returns `previous`",
        run: crate::model_props::measure_set_annotation,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Measure annotation", "edit"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("measure", K::Name(Obj::Measure)),
            P::opt("table", K::Name(Obj::Table)),
            P::req("name", K::Text),
            P::req("value", K::Text),
        ],
    },
    Command {
        id: "column.remove_variation",
        label: "Remove a column's date variations (auto date/time) and the auto date tables left unused",
        params: "{table, name (the column), variation? (default: all of them), force?: bool}: removes the \
                 variations, their relationships and the LocalDateTable_ tables no other variation uses \
                 (`removed_variations`, `removed_relationships`, `removed_tables`); refused while DAX \
                 uses such a table unless force (`used_by`)",
        run: crate::model_props::column_remove_variation,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Table, "Columns", "Remove date variations", "calendar"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("name", K::Name(Obj::Column)),
            P::opt("variation", K::Text),
            P::flag("force", false),
        ],
    },
    Command {
        id: "model.summary",
        label: "List the tables, columns, measures and relationships of the open model",
        params: "{expressions?: bool (default false: true gives each measure as {name, expression} and each \
                 calculated column's expression, the DAX of the whole model in one call)}",
        run: |s, p| model_summary(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Model summary", "list"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::flag("expressions", false)],
    },
    Command {
        id: "model.get",
        label: "Read the model with every property it holds (tables, columns, measures, hierarchies, partitions, relationships, roles, perspectives, cultures, calculation groups)",
        params: "{detail?: \"summary\" (default) | \"full\", culture?: string (a model culture: each object \
                 gains caption, translation {caption, description, display_folder} and shows its \
                 translated description and display folder; see translation.set)}: summary returns \
                 {name, compatibility_level, \
                 culture, description, default_mode, discourage_implicit_measures, \
                 selection_expression_behavior, source_query_culture, \
                 counts: {tables, columns, measures, hierarchies, partitions, calculation_groups, \
                 relationships, roles, expressions, perspectives, cultures}, tables: [{name, kind, hidden, \
                 data_category, columns, measures, hierarchies (counts), partitions: [{name, mode, \
                 source_type}]}]}; full returns those model properties plus data_access_options, \
                 default_power_bi_data_source_version, tables: [table.get], relationships: \
                 [relationship.list item], roles: [{name, description, model_permission, members, \
                 table_permissions: [{table, filter_expression, metadata_permission, column_permissions, \
                 annotations, extra}], annotations, extra}], expressions: [{name, kind, expression, \
                 description, query_group, lineage_tag, annotations, extra}], perspectives, cultures, \
                 data_sources, query_groups, functions (TMSL objects as stored), annotations, database, \
                 extra, and, when the open file has stored data (PBIX DataModel, or a PBIP's rows of the last \
                 model.refresh (source bicraft-data), else its .pbi/cache.abf), refresh: {source, last_refresh, last_data_change, last_schema_change, \
                 modified_time, structure_modified_time, partition_count, partitions_not_ready: [{table, \
                 partition, state}]} (times ISO-8601 UTC, null = never) and table.get's refresh blocks. \
                 Every object has `annotations` [{name, value}] and `extra` (unmodelled TMSL \
                 properties by TMSL name); unset properties are null (booleans: their TMSL default)",
        run: |s, p| crate::model_get::model_get(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Model properties (read)", "model"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("detail", K::Enum(&["summary", "full"])),
            P::opt("culture", K::Name(Obj::Culture)),
        ],
    },
    Command {
        id: "table.get",
        label: "Read one table with every property: columns, measures, hierarchies, partitions, calculation group",
        params: "{name, culture? (as for model.get)}: returns {name, kind: data|calculated|calculation_group, description, hidden, \
                 is_private, data_category, show_as_variations_only, exclude_from_model_refresh, \
                 lineage_tag, source_lineage_tag, columns: [column.get], measures: [measure.get], \
                 hierarchies: [{name, description, hidden, display_folder, lineage_tag, levels: [{name, \
                 column, ordinal, description, lineage_tag, annotations, extra}], annotations, extra}], \
                 partitions: [{name, mode, source_type (m|calculated|query|entity|policyRange|...), \
                 expression (M or DAX text), data_view, query_group, description, data_source, source \
                 (other source properties), annotations, extra}], calculation_group: {precedence, \
                 description, multiple_or_empty_selection_expression, multiple_or_empty_selection_format_string_expression, \
                 no_selection_expression, no_selection_format_string_expression, items: \
                 [{name, expression, ordinal, format_string_definition, description, annotations, \
                 extra}], annotations, extra} | null, refresh_policy, annotations, extra, and, when the \
                 open file has stored data, refresh: {last_refresh, modified_time, \
                 structure_modified_time} plus partitions[].refresh: {state (Ready|NoData|\
                 CalculationNeeded|SemanticError|EvaluationError|DependencyError|Incomplete|\
                 ForceCalculationNeeded|Unknown), state_code, refreshed_time, modified_time, \
                 error_message} (times ISO-8601 UTC, null = never)}",
        run: |s, p| crate::model_get::table_get(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Table properties (read)", "table"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Name(Obj::Table)),
            P::opt("culture", K::Name(Obj::Culture)),
        ],
    },
    Command {
        id: "column.get",
        label: "Read one column with every property",
        params: "{table, name, culture? (as for model.get)}: returns {name, table, kind: data|calculated|calculated_table_column, \
                 data_type, source_column, expression, format_string, display_folder, summarize_by, \
                 sort_by_column, data_category, description, hidden, is_key, is_unique, is_nullable, \
                 is_available_in_mdx, is_name_inferred, is_data_type_inferred, is_default_label, \
                 is_default_image, keep_unique_rows, encoding_hint, alignment, source_provider_type, \
                 lineage_tag, source_lineage_tag, alternate_of, variations (TMSL), annotations, extra, \
                 relationships: [names of the relationships using it]}",
        run: |s, p| crate::model_get::column_get(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Column properties (read)", "column"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("name", K::Name(Obj::Column)),
            P::opt("culture", K::Name(Obj::Culture)),
        ],
    },
    Command {
        id: "column.values",
        label: "List a column's distinct values (a basic filter's list)",
        params: "{table, column, search? (case, accents and vowel marks ignored), limit? (1-10000, default 10000)}: the \
                 values its stored data or literal partitions hold, sorted, blank first. Returns \
                 {values, count, truncated, available}; available false when there is no data",
        run: |s, p| crate::filter_edit::column_values(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Column values", "list"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("column", K::Name(Obj::Column)),
            P::opt("search", K::Text),
            P::opt("limit", K::Integer),
        ],
    },
    Command {
        id: "column.set_value_styles",
        label: "Set a column's value styles: ordered rules that give a value, a list of values or a range of the column its colours in every visual that shows it",
        params: "{table, column, styles: {rules: [{when, style}], fallback?: style, auto?: bool (default \
                 true)} | null (removes them, their colours and generated measures), apply?: bool (default: \
                 auto), override?: bool (replace the author's colours)}: `when` by the column's type: \
                 {blank: true}, {equals: value | [values], ignore_case?}, {starts_with | contains: text, \
                 ignore_case?} (text), {gt|gte?, lt|lte?} (numbers, dates YYYY-MM-DD[Thh:mm:ss]); the \
                 first rule that holds wins, the fallback styles the rest. `style`: {color?, background?, \
                 font_color?, icon?, image?}: colours \"#RRGGBB\" or {theme: n} (the theme's n-th data \
                 colour); icon a Lucide name or {name, color?}, drawn in table cells before the value (its \
                 colour defaults to color when the style has a background, else font_color, else the \
                 theme's foreground); image an https URL or a PNG or SVG data: URL (an Image URL measure \
                 in tables and matrices). Kept on the column as the BIcraft_ValueStyles annotation; applied as model.apply_value_styles does, \
                 in the same undo step. Returns {table, column, styles, applied?, skipped?, measures, \
                 applied_to_report}",
        run: crate::value_styles_apply::column_set_value_styles,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Model, "Value styles", "Value styles", "palette"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("column", K::Name(Obj::Column)),
            P::req("styles", K::Json),
            P::opt("apply", K::Bool),
            P::flag("override", false),
        ],
    },
    Command {
        id: "column.value_styles",
        label: "Read a column's value styles and the style each of its values gets",
        params: "{table, column, limit? (1-2000, default 200), styles? (rules to preview instead of the \
                 column's, as column.set_value_styles takes them; nothing is saved)}: returns {table, \
                 column, data_type, kind, \
                 styles: {rules, fallback?, auto} | null, measures (the generated ones), values: [{value, \
                 rule: index | \"fallback\" | null, color?, background?, font_color?}], count, sampled \
                 (a spread sample of a longer list), available}",
        run: |s, p| crate::value_styles_apply::column_value_styles(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Column value styles", "palette"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("column", K::Name(Obj::Column)),
            P::opt("limit", K::Integer),
            P::opt("styles", K::Json),
        ],
    },
    Command {
        id: "model.apply_value_styles",
        label: "Apply the columns' value styles to the report's visuals: per-value data colours on charts, conditional formats on table and matrix cells",
        params: "{pages?: \"all\" | [page], visuals?: \"all\" | [visual name], columns?: [Table[Column]], \
                 override?: bool (replace the author's colours and conditional formats)}: one undo step. \
                 Returns {applied: [{page, visual, visual_type, column, attribute, how, …, changed}], \
                 skipped: [{page, visual, visual_type, column, attribute, reason, values?}], measures: \
                 [{table, measure, attribute, action}], changed}",
        run: crate::value_styles_apply::model_apply_value_styles,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Model, "Value styles", "Apply value styles", "format"),
        shortcut: None,
        enabled: &[Need::Model, Need::Report],
        form: &[
            P::opt("pages", K::List),
            P::opt("visuals", K::List),
            P::opt("columns", K::List),
            P::flag("override", false),
        ],
    },
    Command {
        id: "table.rows",
        label: "Read one page of a table's rows, sorted and filtered (the Data view)",
        params: "{table, offset? (default 0), limit? (1-10000, default 100), columns?: [names] (default every \
                 column), sort?: {column, descending?: bool | order?: asc|desc} (one column; view only, the \
                 model is not changed), filter?: [{column, op?: =|<>|>|>=|<|<=|contains|not_contains|\
                 starts_with|not_starts_with|ends_with|not_ends_with|in|not_in|blank|not_blank (default \
                 `in` with values, `=` with value), value? | values?: [..]} | {column, any: [{op, value? | \
                 values?}] (1-8 tests, one of them holds: the Data view's custom filter with Or)}] (every \
                 condition holds; text without regard to case, dates as ISO text)}: rows from the open file's stored data or its partitions, the same data \
                 dax.evaluate reads. Calculated columns the data does not hold are computed by bicraft's \
                 DAX evaluator (for the page; over the table, up to 2 000 000 rows, to sort or filter on \
                 them). Returns {table, available, reason?, columns: [{name, data_type, kind: \
                 data|calculated, format_string, summarize_by, data_category, sort_by_column, hidden, \
                 available, computed?, reason?}], rows: [[values in the columns' order]], offset, limit, \
                 row_count (after the filter), total_rows, sort, filtered, order_cached, elapsed_ms}; blanks \
                 are null, dates ISO text. A sort or filter orders the whole table once (kept for the next \
                 pages until the data or the model changes), within the memory limit",
        run: |s, p| crate::preview::rows::table_rows(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Table rows", "table"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::opt("offset", K::Integer),
            P::opt("limit", K::Integer),
            P::opt("columns", K::List),
            P::opt("sort", K::Json),
            P::opt("filter", K::Json),
        ],
    },
    Command {
        id: "measure.get",
        label: "Read one measure with every property",
        params: "{name, table? (checked when given), culture? (as for model.get)}: returns {name, table, expression, format_string, \
                 format_string_definition (the dynamic format string's DAX), display_folder, description, \
                 hidden, data_type, data_category, is_simple_measure, detail_rows_definition, kpi \
                 (TMSL), lineage_tag, source_lineage_tag, annotations, extra}",
        run: |s, p| crate::model_get::measure_get(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Measure properties (read)", "measure"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Name(Obj::Measure)),
            P::opt("table", K::Name(Obj::Table)),
            P::opt("culture", K::Name(Obj::Culture)),
        ],
    },
    Command {
        id: "relationship.list",
        label: "List the relationships with every property",
        params: "{table?: only those touching this table}: returns {count, relationships: [{name, from: \
                 \"T[C]\", to: \"T[C]\", from_table, from_column, to_table, to_column, is_active, \
                 cross_filter: single|both|automatic, cross_filtering_behavior (TMSL), from_cardinality, \
                 to_cardinality (one|many), security_filtering_behavior (oneDirection|bothDirections|\
                 none), rely_on_referential_integrity, join_on_date_behavior, type, annotations, extra}]}",
        run: |s, p| crate::model_get::relationship_list(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::ribbon(
            Tab::Model,
            "Relationships",
            "Manage relationships",
            "relationship",
        ),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::opt("table", K::Name(Obj::Table))],
    },
    Command {
        id: "model.storage_stats",
        label: "VertiPaq storage statistics of the stored data (PBIX DataModel or PBIP .pbi/cache.abf): rows, cardinality, encoding, dictionary/data/hierarchy sizes, relationships, segments, partitions",
        params: "{table?, columns?: bool (default true), segments?: bool (default false), row_number?: \
                 bool (default false: the engine's RowNumber column is left out)}: returns {source, \
                 streamed, total_size, table_count, tables: [{name, rows, total_size, percent_of_model, \
                 columns_size, dictionary_size, data_size, hierarchy_size, user_hierarchies_size, \
                 relationships_size, segment_count, referential_integrity_violations, partitions: [{name, \
                 number, rows, segments, records_per_segment, state, state_code, refreshed_time, \
                 modified_time, error_message}], user_hierarchies: [{name, size}], \
                 columns: [{name, data_type, encoding: hash|value|none, cardinality, selectivity, \
                 is_row_number, dictionary_size, data_size, hierarchy_size, total_size, segment_count, \
                 storage_name, segments?: [{partition, partition_number, segment, rows, used_size, \
                 compression: NOSPLIT|RLE|XM123, bits, bookmark_bits}], hierarchy_segments?: [... + \
                 structure]}]}], relationships: [{name, from, to, size_from, size_to, size, \
                 missing_keys}], refresh: (as model.get full)}; sizes in bytes; times ISO-8601 UTC. Reads only metadata.sqlitedb and the .idfmeta files \
                 (streamed for backups too large for memory). cache_abf?: string (PBIP: read this \
                 cache.abf instead of the project's, for this command only; source is then \"cache_abf\"). A new model read from a .vpax \
                 file and not saved yet shows the statistics the file records: source \"vpax\", \
                 without partitions, segments or refresh, with extractor, extraction_date and note",
        run: crate::cache_abf::storage_stats,
        server: ServerPolicy::paths(&[PathParam::clearable("cache_abf")]).read_only(),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Analyze, "Storage", "Storage statistics", "chart"),
        shortcut: None,
        enabled: &[Need::Stats],
        form: &[
            P::opt("table", K::Name(Obj::Table)),
            P::flag("columns", true),
            P::flag("segments", false),
            P::flag("row_number", false),
            P::opt("cache_abf", K::Path),
        ],
    },
    Command {
        id: "model.export_vpax",
        label: "Write a VPAX file (the VertiPaq Analyzer format: the model with its storage statistics, plus Model.bim)",
        params: "{path: string (.vpax), overwrite?: bool, model_bim?: bool (default true)}: needs stored \
                 data, as model.storage_stats; returns {path, bytes, tables, total_size, model_bim, \
                 parts}; cache_abf?: string (PBIP: read this cache.abf instead of the project's). Also \
                 `bicraft-cli vpax IN OUT.vpax [--cache-abf PATH]`",
        run: crate::cache_abf::export_vpax,
        server: ServerPolicy::paths(&[PathParam::one("path"), PathParam::clearable("cache_abf")]),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Analyze, "Storage", "Export VPAX", "export"),
        shortcut: None,
        enabled: &[Need::Data],
        form: &[
            P::req("path", K::Path),
            P::flag("overwrite", false),
            P::flag("model_bim", true),
            P::opt("cache_abf", K::Path),
        ],
    },
    Command {
        id: "dax.validate",
        label: "Validate a DAX expression (against the open model when there is one)",
        params: "{expression: string, table?: string, kind?: measure|calculated_column|calculated_table}: \
                 `table` is the home table of the expression; `kind` adds the evaluation-context rules of \
                 that object (a measure has no row context, a calculated column has its table's, a \
                 calculated table must return a table), as measure.set, column.set and partition.set \
                 check them. Returns {valid, checked_against_model, diagnostics: [{severity, code, \
                 message, span: {start, end} (bytes), line, column}]}",
        run: |s, p| dax_validate(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Check DAX", "validate"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::req("expression", K::Dax),
            P::opt("table", K::Name(Obj::Table)),
            P::opt("kind", K::Enum(DAX_KINDS)),
        ],
    },
    Command {
        id: "dax.functions",
        label: "List the DAX functions with their signatures (the formula bar's autocomplete)",
        params: "{query?: string (a part of the name, case ignored)}: returns {functions: [{name, \
                 category, signature (`DIVIDE(numerator, denominator[, alternate_result])`), params: \
                 [{name, optional, repeating, takes? (column | table_or_column)}], deprecated, description, description_fr (BIcraft's one-sentence descriptions, English and French)}] (then the open model's user-defined functions, category `User-defined`, described by their own doc comments), keywords: [VAR, RETURN, …]}, sorted by name",
        run: |s, p| dax_functions(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("DAX functions", "list"),
        shortcut: None,
        enabled: &[],
        form: &[P::opt("query", K::Text)],
    },
    Command {
        id: "m.validate",
        label: "Check a Power Query (M) expression without running it: syntax and undefined names",
        params: "{expression: string, shared_expressions?: bool (default true: the open model's queries \
                 and parameters count as defined), names?: [string] (more defined names)}: returns \
                 {valid, syntax_valid, checked_against_model, diagnostics: [{severity, code \
                 (m-syntax|m-undefined-name|m-unknown-function), message, name?, line, column, span}], \
                 steps (the let variables), result_type (Table, Text, Number, Function, ... when the \
                 text tells it), references: {queries, library: [{name, kind: \
                 evaluated|documented|connector}]}}. Nothing is evaluated: connectors are fine. Unknown \
                 library functions are warnings",
        run: |s, p| crate::mquery::m_validate(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Check M", "validate"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::req("expression", K::M),
            P::flag("shared_expressions", true),
            P::opt("names", K::List),
        ],
    },
    Command {
        id: "m.format",
        label: "Format a Power Query (M) expression: one step per line, even spacing and indentation, comments kept",
        params: "{expression?: string, name?: a query (shared expression) or a table (its M partition), \
                 partition?: a partition of that table, apply?: bool (default false: the named query takes \
                 the formatted text, one undo step), max_width?: int (default 100), indent?: int (spaces per \
                 level, default 4, at most 16), tabs?: bool (indent with tabs)}: returns {name, source: \
                 query|table|expression, expression (the formatted text), changed, applied}. Only white space \
                 changes: tokens, comments, texts and quoted identifiers stay as written; the result is \
                 checked to parse to the same tree. Idempotent: formatting the result changes nothing",
        run: |s, p| crate::mquery::m_format(s, p),
        server: ServerPolicy::ALLOWED.read_only_unless(&["apply"]),
        replay: Replay::Exact,
        place: Place::menu(Menu::QueryEditor, "Format M", "format"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::opt("expression", K::M),
            P::opt("name", K::Name(Obj::Expression)),
            P::opt("partition", K::Text),
            P::flag("apply", false),
            P::opt("max_width", K::Integer),
            P::opt("indent", K::Integer),
            P::flag("tabs", false),
        ],
    },
    Command {
        id: "m.complete",
        label: "Suggest what may come at a cursor in Power Query (M): functions, steps, queries, columns, keywords",
        params: "{expression: string, cursor?: int (characters from the start; default the end) | line?, \
                 column?: int (from 1), table?: a table of the model (its columns in scope inside [ ]), \
                 columns?: [string], queries?: [string] (more than the model's), steps?: [string] (more \
                 than the text's own), explicit?: bool (default false: suggestions only on a name being \
                 typed or inside [ ]; true lists everything, as Ctrl+Space)}: returns {replace: {start, \
                 end} (characters a suggestion replaces), items: [{label, insert, kind: \
                 function|constant|keyword|step|query|column, detail (a function's signature, a \
                 constant's or keyword's description)}]}, best matches first, at most 200; none in a \
                 comment or a text. From BIcraft's catalogue of the M functions its evaluator runs",
        run: |s, p| crate::m_assist::m_complete(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("M suggestions", "list"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::req("expression", K::M),
            P::opt("cursor", K::Integer),
            P::opt("line", K::Integer),
            P::opt("column", K::Integer),
            P::opt("table", K::Name(Obj::Table)),
            P::opt("columns", K::List),
            P::opt("queries", K::List),
            P::opt("steps", K::List),
            P::flag("explicit", false),
        ],
    },
    Command {
        id: "m.signature",
        label: "Show the signature of the Power Query (M) library call at a cursor and the parameter being typed",
        params: "{expression: string, cursor?: int (characters from the start; default the end) | line?, \
                 column?: int (from 1)}: returns {function: {name, signature, description, params: [{name, \
                 optional}]} | null, argument (its position among the arguments typed, from 0), active \
                 (the parameter it fills, null past the last)}. The innermost call of a library function \
                 around the cursor; a call of anything else is looked through",
        run: |s, p| crate::m_assist::m_signature(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("M signature help", "info"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::req("expression", K::M),
            P::opt("cursor", K::Integer),
            P::opt("line", K::Integer),
            P::opt("column", K::Integer),
        ],
    },
    Command {
        id: "m.hover",
        label: "Describe the Power Query (M) name at a cursor: a function's signature, a constant, a keyword, a step, a query or a column",
        params: "{expression: string, cursor?: int (characters from the start; default the end) | line?, \
                 column?: int (from 1), table?, columns?, queries?, steps? (the names in scope, as \
                 m.complete)}: returns {hover: {name, kind: function|constant|keyword|step|query|column, \
                 range: {start, end} (characters), signature (functions), params (functions), \
                 description} | null} for the name on or just before the cursor",
        run: |s, p| crate::m_assist::m_hover(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("M name info", "info"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::req("expression", K::M),
            P::opt("cursor", K::Integer),
            P::opt("line", K::Integer),
            P::opt("column", K::Integer),
            P::opt("table", K::Name(Obj::Table)),
            P::opt("columns", K::List),
            P::opt("queries", K::List),
            P::opt("steps", K::List),
        ],
    },
    Command {
        id: "query.preview",
        label: "Preview the first rows of a Power Query (M) query without loading it into the model",
        params: "{name?: a query (shared expression) or a table (its M partition), partition?: a partition \
                 of that table, expression?: M text (instead of name), limit? (1-10000, default 1000), \
                 data_root?: string (the folder file functions may read; default the session's), \
                 allow_connectors?: [\"databricks\" | \"snowflake\" | \"sqlserver\" | \"synapse\" | \"postgresql\" | \"mysql\" | \"mariadb\" | \"vertica\" | \"datavirtuality\" | \"db2\" | \"informix\" | \"saphana\" | \"clickhouse\" | \"kusto\" | \"analysisservices\" | \"atscale\" | \"azurestorage\" | \"cosmosdb\" | \"resourcegraph\" | \"costmanagement\" | \"activedirectory\" | \"amazons3\" | \"amazonathena\" | \"deltasharing\" | \"fhir\" | \"exasol\" | \"netezza\" | \"oracle\" | \"bigquery\" | \"salesforce\" | \"starburst\" | \"opensearch\" | \"elasticsearch\" | \"spark\" | \"impala\" | \"hivellap\" | \"azurehivellap\" | \"web\" | \"odata\" | \"sharepoint\" | \"hdfs\" | \"googlesheets\" | \"googleanalytics\" | \"smartsheet\" | \"sdmx\"] (default none: a query that reads an \
                 external source fails), external_links?: bool (as model.refresh), timeout_ms? (default 60000, at most 600000), step?: one of the \
                 query's applied steps (query.steps; default the result): the query as it is at that \
                 step, queries?: [{name, expression}] (the Power Query editor's drafts of other queries, \
                 read in place of the model's queries of those names), scalar? (default false: a query whose value is \
                 not a table is refused; true: it previews as one cell, column Value, a list as a \
                 column List of its first values, with scalar: true), sort?: {column, descending?} (the whole query sorted on that column, \
                 Table.Sort, before the row limit), explain? (default false; true: the answer's \
                 errors: [{column, count, context}] lists the rows' error values, and an M error of \
                 the query answers error: {message, context} instead of failing; context says where \
                 it starts, docs/dev/mcp.md \"M error context\"), refresh? (default false; true: the \
                 query steps' tables kept by earlier previews are dropped first, as Home › Refresh \
                 preview does)}: evaluated by bicraft's M evaluator as \
                 Table.FirstN(query, limit + 1), with the model's other queries and parameters and its \
                 culture; nothing is loaded or changed. A step whose table an earlier preview of this \
                 session evaluated whole is read from that table when its text, the steps it reads, the \
                 other queries and the settings are the same and the files read are unchanged on disk \
                 (docs/formats/data-sources.md \"Step tables kept between previews\"); the call's \
                 cancel flag (a newer preview) stops it: \"cancelled by the client\", no rows. of? names the \
                 query of an `expression` in the query diagnostics (query.start_diagnostics). Naming allow_connectors opens network connections \
                 (refused to readers, and in server mode unless the server allows network access). Returns \
                 {name, source: query|table|expression, columns: [{name, data_type, date_kind? (date|\
                 datetime|time|datetimezone|duration: the M type the load kept; a duration \
                 column stays data_type double and filters as #duration)}], rows: [[values]] (a time \
                 without a date, 08:30:00; a datetimezone with its offset, 2024-01-31T08:30:00+02:00; a \
                 loaded table keeps no offset), \
                 row_count, truncated, cut?: [what a service left out of its answers, such as the rows of a Salesforce \
                 report past 2,000], scalar, sort, connectors, kept_steps: [the query's steps read \
                 from kept tables], evaluated_steps: [the steps evaluated, in full or for their first \
                 rows], elapsed_ms}",
        run: |s, p| crate::query_preview::query_preview(s, p),
        // the connector checks the server's network setting itself (`refresh::connectors`)
        server: ServerPolicy::paths(&[PathParam::clearable("data_root")])
            .read_only_unless(&["allow_connectors"]),
        replay: Replay::Skip,
        place: Place::palette("Preview query", "table"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Expression)),
            P::opt("partition", K::Text),
            P::opt("expression", K::M),
            P::opt("limit", K::Integer),
            P::opt("data_root", K::Path),
            P::opt("allow_connectors", K::List),
            P::opt("external_links", K::Bool),
            P::opt("timeout_ms", K::Integer),
            P::opt("step", K::Text),
            P::opt("queries", K::Json),
            P::opt("scalar", K::Bool),
            P::opt("sort", K::Json),
            P::flag("explain", false),
            P::flag("refresh", false),
            P::opt("of", K::Text),
        ],
    },
    Command {
        id: "query.folding",
        label: "Query folding indicators: for each applied step of a Power Query (M) query, how much of the query up to it the source runs",
        params: "{name?: a query or a table (its M partition), partition?, expression?: M text (a draft; \
                 instead of name), data_root?, allow_connectors?: [\"databricks\" | \"snowflake\" | \"sqlserver\" | \"synapse\" | \"postgresql\" | \"mysql\" | \"mariadb\" | \"vertica\" | \"datavirtuality\" | \"db2\" | \"informix\" | \"saphana\" | \"clickhouse\" | \"kusto\" | \"analysisservices\" | \"atscale\" | \"azurestorage\" | \"cosmosdb\" | \"resourcegraph\" | \"costmanagement\" | \"activedirectory\" | \"amazons3\" | \"amazonathena\" | \"deltasharing\" | \"fhir\" | \"exasol\" | \"netezza\" | \"oracle\" | \"bigquery\" | \"salesforce\" | \"starburst\" | \"opensearch\" | \"elasticsearch\" | \"spark\" | \"impala\" | \"hivellap\" | \"azurehivellap\" | \
                 \"web\" | \"odata\" | \"sharepoint\" | \"hdfs\" | \"googlesheets\" | \"googleanalytics\" | \"smartsheet\" | \"sdmx\"] (default none: a step that reads an external source is unknown), \
                 timeout_ms? (all the steps together; default 60000, at most 600000)}: each step is \
                 evaluated by bicraft's M evaluator without reading any remote table's rows (navigation \
                 listings and column lists may be read). Returns {name, source, steps: [{name, folding: \
                 folded (the query up to the step goes to the source as one request) | partial (the \
                 source runs part of it, bicraft the rest) | not_folded (no source that folds) | unknown \
                 (not evaluated: reason), connector, native_available (query.native shows it), reason}], \
                 connectors (the families the query calls), allow_connectors, elapsed_ms}. Nothing \
                 changes",
        run: |s, p| crate::query_folding::query_folding(s, p),
        server: ServerPolicy::paths(&[PathParam::clearable("data_root")])
            .read_only_unless(&["allow_connectors"]),
        replay: Replay::Skip,
        place: Place::palette("Query folding indicators (Power Query)", "list"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Expression)),
            P::opt("partition", K::Text),
            P::opt("expression", K::M),
            P::opt("data_root", K::Path),
            P::opt("allow_connectors", K::List),
            P::opt("timeout_ms", K::Integer),
        ],
    },
    Command {
        id: "query.native",
        label: "View native query: the SQL statement or URL bicraft would send to the source for a Power Query (M) query at one of its steps",
        params: "{name? | expression? (as query.folding), partition?, step?: one of the query's \
                 applied steps (default the result), data_root?, allow_connectors?, timeout_ms?}: \
                 nothing is sent and no rows are read. Returns {name, step, folding (as query.folding), \
                 connector, kind: sql | url | null, native: the text, read-only (a Databricks statement \
                 lists its parameters as -- :p0 = value (TYPE) comments), or null with reason (the step \
                 does not fold, or is a navigation table)}",
        run: |s, p| crate::query_folding::query_native(s, p),
        server: ServerPolicy::paths(&[PathParam::clearable("data_root")])
            .read_only_unless(&["allow_connectors"]),
        replay: Replay::Skip,
        place: Place::menu(Menu::QueryEditor, "View native query", "server"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Expression)),
            P::opt("partition", K::Text),
            P::opt("expression", K::M),
            P::opt("step", K::Text),
            P::opt("data_root", K::Path),
            P::opt("allow_connectors", K::List),
            P::opt("timeout_ms", K::Integer),
        ],
    },
    Command {
        id: "query.profile",
        label: "Profile a Power Query (M) query's columns: column quality, column distribution and a column profile, as the Power Query editor's data profiling",
        params: "{name? | expression? (as query.preview), partition?, step?: an applied step (default \
                 the result), column?: a column to profile in full, full?: bool (default false: the \
                 first 1000 rows, as the editor's \"Column profiling based on top 1000 rows\"; true: the \
                 entire data set), data_root?, allow_connectors?, timeout_ms?, queries? (as \
                 query.preview)}: \
                 evaluated by bicraft's M evaluator as query.preview is; nothing is loaded or \
                 changed. Returns {name, step, source, full, rows (rows profiled), truncated (more \
                 rows than profiled), columns: [{name, data_type, date_kind? (as query.preview), count, \
                 valid, errors, empty (null or empty text), valid_share, error_share, empty_share (0 to \
                 1), distinct, unique (values seen once), distribution: [{value, count}] (the 30 most \
                 frequent)}], column: \
                 null | {name, data_type, date_kind? (as query.preview), statistics: {count, errors, empty, distinct, unique, min, \
                 max; numbers: average, standard_deviation, zero, even, odd; text: empty_string}, \
                 values: [{value, count}] (the 100 most frequent), values_listed, histogram: null | \
                 {kind: number | date | datetime, step, bins: [{from, to (excluded), count}] (at most \
                 20, nice bounds), binned, nulls, errors} (numbers, dates and datetimes; a duration's \
                 numbers are days, and a range or filter on it writes #duration literals; a range \
                 filters with query.apply_step filter_rows {op: greater_or_equal, value: from, and: \
                 {op: less, value: to}})}, connectors, elapsed_ms}",
        run: |s, p| crate::query_profile::query_profile(s, p),
        server: ServerPolicy::paths(&[PathParam::clearable("data_root")])
            .read_only_unless(&["allow_connectors"]),
        replay: Replay::Skip,
        place: Place::menu(Menu::QueryEditor, "Column profile", "chart"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Expression)),
            P::opt("partition", K::Text),
            P::opt("expression", K::M),
            P::opt("step", K::Text),
            P::opt("column", K::Text),
            P::flag("full", false),
            P::opt("data_root", K::Path),
            P::opt("allow_connectors", K::List),
            P::opt("timeout_ms", K::Integer),
            P::opt("queries", K::Json),
        ],
    },
    Command {
        id: "query.step_diff",
        label: "Compare a Power Query (M) step with the step before it: rows removed and added, columns added, removed, renamed or retyped, values changed in place",
        params: "{name? | expression? (as query.preview), partition?, step?: one of the query's \
                 applied steps (default the result; not the first), queries?, data_root?, \
                 allow_connectors?, timeout_ms? (as query.preview), limit? (rows read of each step, \
                 1-10000, default 1000)}: both steps evaluated by bicraft's M evaluator as \
                 query.preview is; nothing is loaded or changed. Returns {name, source, step, \
                 previous, columns: {added: [{column, type, position}], removed: [{column, type, \
                 position}], renamed: [{before, after, position}] (same position, type and values), \
                 retyped: [{column, before, after}]}, rows: {removed: {count, first: [{row, \
                 values}]}, added: {count, first}, order_kept, changed: null | {rows, cells, columns: \
                 [{column, count}], first: [{row, column, before, after}]} (as many rows, the same \
                 rows changed in place)}, before: {columns, rows, truncated}, after, limit, bounded \
                 (a step has more rows than read), note, elapsed_ms}; rows are matched by their whole \
                 value over the columns both steps have, retyped ones left out",
        run: |s, p| crate::query_step_diff::query_step_diff(s, p),
        server: ServerPolicy::paths(&[PathParam::clearable("data_root")])
            .read_only_unless(&["allow_connectors"]),
        replay: Replay::Skip,
        place: Place::menu(Menu::QueryEditor, "Step changes", "compare"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Expression)),
            P::opt("partition", K::Text),
            P::opt("expression", K::M),
            P::opt("step", K::Text),
            P::opt("limit", K::Integer),
            P::opt("data_root", K::Path),
            P::opt("allow_connectors", K::List),
            P::opt("timeout_ms", K::Integer),
            P::opt("queries", K::Json),
        ],
    },
    Command {
        id: "query.check",
        label: "Check a Power Query (M) query's output against an expected shape: columns and types, row count, chosen values, no errors",
        params: "{name? | expression? (as query.preview), partition?, step?: one of the query's \
                 applied steps (default the result), queries?, data_root?, allow_connectors?, \
                 timeout_ms? (as query.preview), limit? (rows read, 1-100000, default 10000 or the \
                 row bounds), columns?: [name | {name, type?: data_type as query.preview gives it \
                 (string, int64, double, decimal, boolean, dateTime) or date|datetime|time|\
                 datetimezone, or text|whole|number|currency|logical}], ordered? (default true: \
                 the columns in that order; false: as a set), min_rows?, max_rows? (at most \
                 limit), rows?: [{index (0-based, below limit), values: {column: value as \
                 query.preview shows it}}], no_errors? (default true: no error cell in the rows \
                 read), explain? (default false; true: an M error of the query is a difference of \
                 kind error instead of failing the call)}: evaluated by bicraft's M evaluator as \
                 query.preview is; nothing is loaded \
                 or changed. Returns {name, step, source, ok, differences: [{kind: column_missing \
                 | column_unexpected | column_type | column_order | row_count | row_missing | value \
                 | errors | error, location: {column?, position?, row?, step?}, expected, actual, \
                 context? (errors, error: where it starts, docs/dev/mcp.md \"M error context\")}], columns, \
                 rows_read, truncated (more rows than limit: a row count shows as {more_than: \
                 limit}), connectors, elapsed_ms}",
        run: |s, p| crate::query_check::query_check(s, p),
        server: ServerPolicy::paths(&[PathParam::clearable("data_root")])
            .read_only_unless(&["allow_connectors"]),
        replay: Replay::Skip,
        place: Place::palette("Check query output (Power Query)", "check"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Expression)),
            P::opt("partition", K::Text),
            P::opt("expression", K::M),
            P::opt("step", K::Text),
            P::opt("columns", K::List),
            P::flag("ordered", true),
            P::opt("min_rows", K::Integer),
            P::opt("max_rows", K::Integer),
            P::opt("rows", K::List),
            P::flag("no_errors", true),
            P::flag("explain", false),
            P::opt("limit", K::Integer),
            P::opt("data_root", K::Path),
            P::opt("allow_connectors", K::List),
            P::opt("timeout_ms", K::Integer),
            P::opt("queries", K::Json),
        ],
    },
    Command {
        id: "query.expand_columns",
        label: "List the columns an Expand step can offer for a column of nested tables or records, read from the data as the Power Query editor's Expand menu lists them",
        params: "{name? | expression? (as query.preview), partition?, step?: an applied step (default \
                 the result), column: the column of nested values, limit? (values read, 1-100000, \
                 default 1000), queries? (the editor's drafts of other queries), data_root?, \
                 allow_connectors?, timeout_ms?}: evaluated by bicraft's M evaluator as \
                 query.preview is; nothing is loaded or changed. Returns {name, step, column, kind: \
                 table | record | mixed | none (what the nested values are), kinds (every kind seen: \
                 table, record, list, value, null, error), columns (the nested tables' column names \
                 and the records' field names, in the order first seen), rows_read, complete (false: \
                 the column has more values than were read, the list may be incomplete)}; expand \
                 with query.apply_step {kind: expand, column, columns, record: kind == record}",
        run: |s, p| crate::query_expand::query_expand_columns(s, p),
        server: ServerPolicy::paths(&[PathParam::clearable("data_root")])
            .read_only_unless(&["allow_connectors"]),
        replay: Replay::Skip,
        place: Place::palette("Nested columns to expand (Power Query)", "layers"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Expression)),
            P::opt("partition", K::Text),
            P::opt("expression", K::M),
            P::opt("step", K::Text),
            P::req("column", K::Text),
            P::opt("limit", K::Integer),
            P::opt("data_root", K::Path),
            P::opt("allow_connectors", K::List),
            P::opt("timeout_ms", K::Integer),
            P::opt("queries", K::Json),
        ],
    },
    Command {
        id: "query.detect_types",
        label: "Detect the data types of a Power Query (M) query's columns from their first values, as the editor's Detect data type does",
        params: "{name? | expression? (as query.preview), partition?, step?: an applied step (default \
                 the result), columns?: [names] (default every column), queries? (the editor's drafts \
                 of other queries), data_root?, allow_connectors?, timeout_ms?}: the first 200 rows \
                 are evaluated as query.preview evaluates them and read with the model's culture; \
                 nothing is loaded or changed. Returns {name, step, columns: [{column, type: \
                 text|whole|decimal|currency|date|datetime|logical}], left_out: [names of the columns \
                 of tables, records, lists or binaries], rows_read, change_type: {kind: change_type, \
                 columns} (the step to add with query.apply_step; null when no column has a type)}",
        run: |s, p| crate::query_detect::query_detect_types(s, p),
        server: ServerPolicy::paths(&[PathParam::clearable("data_root")])
            .read_only_unless(&["allow_connectors"]),
        replay: Replay::Skip,
        place: Place::menu(Menu::QueryEditor, "Detect data type", "column"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Expression)),
            P::opt("partition", K::Text),
            P::opt("expression", K::M),
            P::opt("step", K::Text),
            P::opt("columns", K::List),
            P::opt("data_root", K::Path),
            P::opt("allow_connectors", K::List),
            P::opt("timeout_ms", K::Integer),
            P::opt("queries", K::Json),
        ],
    },
    Command {
        id: "query.export_template",
        label: "Export the model's Power Query (M) queries, parameters and query groups to a Power Query template (.pqt)",
        params: "{path: string (.pqt), name?: string (the template's name, default the file's), description?: \
                 string, overwrite?: bool}: one section member per query (a table's first M partition, \
                 loaded; a shared expression, not loaded), with its description, its group and whether it is \
                 hidden. No connection or credential is written, but the queries are written as they are: \
                 a secret in their text goes with them (file.redact). Returns {path, bytes, name, queries, \
                 notes}. Read back by file.open",
        run: crate::m_export::export_template,
        server: ServerPolicy::paths(&[PathParam::one("path")]),
        replay: Replay::Skip,
        place: Place::palette("Export a Power Query template", "export"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("path", K::Path),
            P::opt("name", K::Text),
            P::opt("description", K::Text),
            P::flag("overwrite", false),
        ],
    },
    Command {
        id: "query.export",
        label: "Export a Power Query (M) query's results (every row, or the query at one of its steps) to a CSV file, as the Power Query editor's Output data",
        params: "{name?: a query or a table (its M partition), partition?, expression?: M text (a draft; \
                 instead of name), step?: one of the query's applied steps (default the result), \
                 queries?: [{name, expression}] (the editor's drafts of other queries), data_root?, \
                 allow_connectors? (as query.preview), timeout_ms?, out: string (the .csv file)}: \
                 evaluated by bicraft's M evaluator as query.preview is, without its row limit (the \
                 evaluator's row cap applies); written as UTF-8 with a byte order mark, a header row \
                 and CRLF line ends (text starting with = + - @ gets a leading '); nothing in the \
                 model changes. Returns {name, step, source, path, bytes, columns, rows, elapsed_ms, warnings?: \
                 [string] (the rows a service left out of its answer, the cells in error, written empty)}",
        run: |s, p| crate::query_export::query_export(s, p),
        server: ServerPolicy::paths(&[PathParam::one("out"), PathParam::clearable("data_root")]),
        replay: Replay::Skip,
        place: Place::menu(Menu::QueryEditor, "Export query results", "export"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Expression)),
            P::opt("partition", K::Text),
            P::opt("expression", K::M),
            P::opt("step", K::Text),
            P::req("out", K::Path),
            P::opt("data_root", K::Path),
            P::opt("allow_connectors", K::List),
            P::opt("timeout_ms", K::Integer),
            P::opt("queries", K::Json),
        ],
    },
    Command {
        id: "query.diagnose",
        label: "Query diagnostics: a Power Query (M) query at one step (or each step) evaluated as a refresh does, with BIcraft's own time, rows and the requests sent to its sources",
        params: "{name? | expression? (as query.folding), partition?, step?: one of the query's applied \
                 steps (default the result), all_steps?: bool (each step in turn; not with step), \
                 data_root?, allow_connectors?, timeout_ms? (all the steps together)}: returns {name, \
                 steps: [{name, elapsed_ms (BIcraft's own, the steps before it included), rows, columns, \
                 error, requests: [{connector, kind: list | query, text (the native query or the \
                 navigation path), rows, elapsed_ms}], requests_total}], allow_connectors, elapsed_ms}. \
                 Nothing is loaded or changed",
        run: |s, p| crate::query_diagnose::query_diagnose(s, p),
        server: ServerPolicy::paths(&[PathParam::clearable("data_root")])
            .read_only_unless(&["allow_connectors"]),
        replay: Replay::Skip,
        place: Place::menu(Menu::QueryEditor, "Query diagnostics", "play"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Expression)),
            P::opt("partition", K::Text),
            P::opt("expression", K::M),
            P::opt("step", K::Text),
            P::flag("all_steps", false),
            P::opt("data_root", K::Path),
            P::opt("allow_connectors", K::List),
            P::opt("timeout_ms", K::Integer),
        ],
    },
    Command {
        id: "query.start_diagnostics",
        label: "Start query diagnostics: record every evaluation of a Power Query query from now on, with BIcraft's own time, rows and the requests sent to its sources",
        params: "{}: a new recording (an earlier one is dropped): each query.preview, query.profile, \
                 query.step_diff, query.expand_columns, query.export or query.column_from_examples of \
                 the session is recorded until query.stop_diagnostics, and each query model.refresh runs \
                 or a page needs (not query.diagnose, which answers by itself). Returns query.diagnostics's answer. The model \
                 and the file are not changed",
        run: crate::query_diagnostics::start,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::menu(Menu::QueryEditor, "Start diagnostics", "play"),
        shortcut: None,
        enabled: &[],
        form: &[],
    },
    Command {
        id: "query.stop_diagnostics",
        label: "Stop query diagnostics and give what was recorded",
        params: "{}: refused when none run. Returns query.diagnostics's answer; the recording is kept \
                 until the next start",
        run: crate::query_diagnostics::stop,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::menu(Menu::QueryEditor, "Stop diagnostics", "close"),
        shortcut: None,
        enabled: &[],
        form: &[],
    },
    Command {
        id: "query.diagnostics",
        label: "The query diagnostics recorded between Start diagnostics and Stop diagnostics",
        params: "{}: returns {recording, elapsed_ms, evaluations: [{seq, at_ms, for: preview | \
                 refresh | page, query, partition (of a table that has several), step, elapsed_ms (BIcraft's own), rows, error, kept_steps, evaluated_steps, requests: [{connector, kind: \
                 list | query | keys, text, rows, elapsed_ms}], requests_total}], dropped (evaluations \
                 past the 2000 kept), measured_by: \"BIcraft\"}",
        run: crate::query_diagnostics::results,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::menu(Menu::QueryEditor, "Recorded diagnostics", "list"),
        shortcut: None,
        enabled: &[],
        form: &[],
    },
    Command {
        id: "query.dependencies",
        label: "Query dependencies: the graph of the Power Query queries, the data sources they read and the model tables they load into",
        params: "{queries?: [{name, expression, load?}] (the editor's drafts; load default true for \
                 a table of the model or a new query, false for a shared query; default the model's \
                 queries)}: nothing is evaluated (references and source calls are read from the M \
                 text). Returns {nodes: [{id, kind: source|query|parameter|table|model_table, name, \
                 function? (a source's), loaded?, layer (0 the sources, each query after the queries \
                 it reads, the model tables last)}], edges: [{from, to, kind: source|reference|load}], \
                 layers, unparsed: [{name, error, line, column}] (queries without edges)}",
        run: |s, p| crate::query_deps::query_dependencies(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::menu(Menu::QueryEditor, "Query dependencies", "model"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::opt("queries", K::Json)],
    },
    Command {
        id: "query.list",
        label: "Transform data: list the model's Power Query (M) queries (tables loaded by an M partition, shared queries and parameters) with their M",
        params: "{}: returns {queries: [{name, source: table|query, expression (the M), partition (a \
                 table's M partition), partitions, description (the table's or shared query's), \
                 hidden, group (its query group), parameter (a parameter query), load (Enable load: \
                 true for a table), include_in_refresh (Include in report refresh of a table; null \
                 for a query not loaded), function_of (the sample query a function made by Create \
                 function is tied to, else null), function_parameters (a function query's: [{name, \
                 type}], else null)}] in the editor's order (the model's PBI_QueryOrder \
                 annotation, query.move; queries it does not list after, in model order), groups: \
                 [{folder, description}] (the model's query groups), data_root}. Nothing changes. The \
                 app's Transform data opens the Power Query editor on them",
        run: |s, p| crate::query_steps::query_list(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Home, "Queries", "Transform data", "edit"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[],
    },
    Command {
        id: "query.steps",
        label: "The applied steps of a Power Query (M) query: the variables of its let, as the Power Query editor lists them",
        params: "{name?: a query or a table (its M partition), partition?, expression?: M text (a draft; \
                 instead of name)}: returns {name, source, expression, is_let, steps: [{name, expression \
                 (the step's M as written), function (the function it calls first, e.g. \
                 Table.SelectRows), settings (the {kind, …} of query.apply_step that writes the step, \
                 read back from its M for the transforms that ask values, else null: the step settings \
                 gear), move_up, move_down (whether query.move_step takes it there), description (the \
                 `//` lines right above its name, else null: its Properties)}], result (the in expression), result_step (the step the result \
                 names, else the last), step: null, connectors (the allow_connectors families the query calls, itself or \
                 through the model's queries), function_parameters (as query.list's)}. A query that is not a let is one step `Source`. \
                 Nothing is evaluated or changed; preview a step with query.preview {step}",
        run: |s, p| crate::query_steps::query_steps(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Applied steps", "list"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Expression)),
            P::opt("partition", K::Text),
            P::opt("expression", K::M),
        ],
    },
    Command {
        id: "query.apply_step",
        label: "Add a Power Query step after another: a transform of the editor's ribbon (filter rows, remove or keep columns and rows, rename, change type, promote headers, sort, remove duplicates, replace values or errors, fill, group by, merge, expand, append, custom, conditional and index columns, split, merge columns, unpivot, pivot, transpose, text, number and date transforms) written as Power Query writes it",
        params: "{name? | expression? (as query.steps), partition?, after?: a step (default the last), \
                 step: {kind, …}, step_name? (default the editor's: Filtered Rows, Changed Type1…), \
                 ui_language? (a language tag: fr names the step in BIcraft's own French, Lignes \
                 filtrées, Type modifié1…; default English)}: \
                 kinds: filter_rows {column, op: equals|not_equals|greater|greater_or_equal|less|\
                 less_or_equal|contains|not_contains|begins_with|ends_with|is_null|is_not_null, value: \
                 text|number|true/false|null, and?: {op, value} (a second condition on the column, \
                 joined by and)}; filter_values {column, values: [text|number|true/false|\
                 null], exclude? (default false: keep the rows with one of the values; true: drop \
                 them)} (a column filter menu's value list); remove_columns|keep_columns|remove_duplicates {columns} \
                 (remove_duplicates without columns: whole rows); rename_columns {renames: [{column, \
                 new_name}]}; change_type {columns: [{column, type: text|whole|decimal|currency|\
                 percentage|date|datetime|datetimezone|time|duration|logical|any}], culture? (Using locale: the culture the texts are written in, such as fr-FR; default the model's)}; promote_headers {}; \
                 sort {columns: [{column, descending?}]}; replace_values {columns, find, replace}; \
                 group_by {keys, aggregations: [{name, op: count|count_distinct|sum|average|median|min|\
                 max|all_rows, column?}]}; merge {other (a query), keys, other_keys, join?: left_outer|\
                 right_outer|full_outer|inner|left_anti|right_anti, column? (default other)}; expand \
                 {column, columns, prefix? (default true: Other.Column), record? (default false: \
                 a column of tables; true: a column of records, Table.ExpandRecordColumn; \
                 query.expand_columns lists the names)}; append {others: [query]}; \
                 add_column {name, formula (M for each row, e.g. [Qty] * 2), type?}; split_column {column, \
                 delimiter, at?: each|first|last (default each), rows? (default false; true: a row for each \
                 part, the other columns repeated), parts? (columns, default 2)}; unpivot {columns, other? (default true: unpivot the \
                 other columns)}; pivot {column, values, aggregate?: none|count|sum|average|median|min|\
                 max}; custom {} (Insert step after: = the step before); remove_top_rows|\
                 remove_bottom_rows|keep_top_rows|keep_bottom_rows {count}; keep_range {first? (1-based, \
                 default 1), count}; remove_alternate_rows {first?, remove?, keep?}; remove_blank_rows {}; \
                 remove_errors|keep_errors {columns? (none: any column)}; replace_errors {columns, \
                 value}; fill_down|fill_up {columns}; reverse_rows|transpose|demote_headers {}; \
                 reorder_columns {columns (the new order)}; duplicate_column {column, name? (default \
                 `C - Copy`)}; add_index {name? (Index), start? (0), step? (1)}; merge_columns {columns, \
                 delimiter?, name? (Merged), add? (true: a new column, the columns kept)}; \
                 count_rows {} (the query's value then: the number of rows); to_list {column} (Convert to \
                 list, Drill down: the query's value then: the column's values); split_length {column, \
                 length (characters), at?: each|each_from_end|first|last (default each), rows?, parts? \
                 (default 2)}; \
                 split_positions {column, positions: [0, 6, 14] (where each part starts, from 0, going up: a \
                 column for each), rows?}; split_transition {column, transition: lower_to_upper|upper_to_lower|\
                 digit_to_non_digit|non_digit_to_digit (cut between such a character and the next), rows?, \
                 parts? (default 2)}; \
                 conditional_column {name?, rules: [{column, op (as filter_rows), value, output}], \
                 otherwise?} (value, output and otherwise: a value, or {column} for the row's value of another column); column_op {op: lower|upper|proper|trim|clean|prefix|suffix (text)|length|\
                 first_chars|last_chars (count)|text_range (start, count)|before_delimiter|\
                 after_delimiter (text)|between_delimiters (text: start delimiter, end: end \
                 delimiter)|year|month|day|quarter|month_name|day_name|day_of_week|\
                 week_of_year|day_of_year|start_of_month|end_of_month|start_of_year|end_of_year|\
                 start_of_quarter|end_of_quarter|start_of_week|end_of_week|start_of_day|end_of_day|\
                 days_in_month|week_of_month|age|date_only|time_only|hour|minute|second|\
                 start_of_hour|end_of_hour|duration_days|duration_hours|duration_minutes|\
                 duration_seconds|total_years|total_days|total_hours|total_minutes|total_seconds|\
                 round (count: decimal places)|round_up|round_down|abs|square_root|exponent|log10|ln|\
                 factorial|sin|cos|tan|asin|acos|atan|is_even|is_odd|sign|add|subtract|multiply|divide|\
                 integer_divide|modulo|percentage|percent_of|power (number)|parse_json|parse_xml, columns, add? \
                 (true: a new column `name` from the first column, else in place)}; statistics {op: \
                 sum|min|max|median|average|standard_deviation|count|count_distinct, columns, add? \
                 (false: of one column, the query's value then (preview it with scalar: true); true: a \
                 new column `name` with the statistic of each row's values in the columns)}; \
                 column_arithmetic {op: add|multiply (two columns or more)|subtract|divide|\
                 integer_divide|modulo|percentage|percent_of (two columns, in order), columns, name?, \
                 skip_blanks? (default false: blank where a value is; true, as the kind calculate: add \
                 and multiply leave blanks out)} (Standard over several columns: a new column); invoke_function \
                 {function (a function query, query.functions), arguments: [{column} | {value}] (in its \
                 parameters' order), name? (default the function's)} (a new column: the function called \
                 for each row). A value may be {\"date\": \"YYYY-MM-DD\"} or \
                 {\"datetime\": \"YYYY-MM-DDTHH:MM:SS\"} (#date, #datetime). The step reads `after`; the \
                 step that read `after` next (or the result) reads the new step. The rest of the text \
                 is kept as written. Nothing in the model changes (query.apply writes it). Returns \
                 query.steps's answer for the new text, with step (the new step's name) and kind",
        run: |s, p| crate::query_steps::query_apply_step(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Add step", "plus"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Expression)),
            P::opt("partition", K::Text),
            P::opt("expression", K::M),
            P::opt("after", K::Text),
            P::req("step", K::Json),
            P::opt("step_name", K::Text),
            P::opt("ui_language", K::Text),
        ],
    },
    Command {
        id: "query.edit_step",
        label: "Change a Power Query step's formula (the formula bar) or its settings (the gear), rename it or describe it (its Properties); the steps that use it follow the new name",
        params: "{name? | expression? (as query.steps), partition?, step, formula?: M (a leading = is \
                 dropped), settings?: {kind, …} (as query.apply_step's step: the step written anew, \
                 reading the step it read), new_name?, description?: text | null (the step's \
                 Properties: written as `//` lines right above the step's name, one per line; null or \
                 blank removes them; query.steps gives each step's description)}: at least one of \
                 formula, settings, new_name and description; not both formula and settings. Only \
                 that step's text (and the references to a renamed step) changes; the result must \
                 parse. Nothing in the model changes. Returns query.steps's answer with step (its \
                 name now)",
        run: |s, p| crate::query_steps::query_edit_step(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Edit step", "edit"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Expression)),
            P::opt("partition", K::Text),
            P::opt("expression", K::M),
            P::req("step", K::Text),
            P::opt("formula", K::M),
            P::opt("settings", K::Json),
            P::opt("new_name", K::Text),
            P::opt("description", K::Text),
        ],
    },
    Command {
        id: "query.remove_step",
        label: "Delete a Power Query step, or it and every step after it; what used it reads the step before",
        params: "{name? | expression? (as query.steps), partition?, step, until_end?: bool (Delete \
                 until end: the step and every step after it go, the step before becomes the result; \
                 refused while a step kept reads one of them)}: the first step goes only when \
                 no step uses it; a query keeps one step. Nothing in the model changes. Returns \
                 query.steps's answer",
        run: |s, p| crate::query_steps::query_remove_step(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Delete a Power Query step", "delete"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Expression)),
            P::opt("partition", K::Text),
            P::opt("expression", K::M),
            P::req("step", K::Text),
            P::opt("until_end", K::Bool),
        ],
    },
    Command {
        id: "query.move_step",
        label: "Move a Power Query step up or down; a step that reads the step it passes takes its input",
        params: "{name? | expression? (as query.steps), partition?, step, to: up | down | the place \
                 (0 is the first)}: moved one place at a time; where the step moved read the step it \
                 passes, it reads what that step read, that step reads it, and what read it next reads \
                 that step. Refused, naming the steps, when a step would go before the step it reads \
                 (query.steps's move_up and move_down say where a step goes). Nothing in the model \
                 changes. Returns query.steps's answer with step (the step moved)",
        run: |s, p| crate::query_steps::query_move_step(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Move a Power Query step", "chevron-up"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Expression)),
            P::opt("partition", K::Text),
            P::opt("expression", K::M),
            P::req("step", K::Text),
            P::req("to", K::Json),
        ],
    },
    Command {
        id: "query.new",
        label: "A new Power Query query for the editor: a blank query, a duplicate of a query, a reference to it or the values of one of its columns",
        params: "{kind?: blank (default) | duplicate | reference | column (Add as new query: the steps \
                 up to `step`, then the list of `column`'s values), of?: the query duplicated, \
                 referenced or read, column?, step? (kind column; default the result), \
                 expression?: its M (duplicate, column: the editor's draft; default the model's; \
                 blank: the new query's M, e.g. a query pasted, checked as M), new_name? (kind blank: \
                 its name, numbered when it is taken), \
                 names?: [the names already taken] (default the model's queries)}: returns {name \
                 (Query1, Query2… for a blank query; the column's; `of (2)`, `of (3)`… otherwise), expression (blank: \
                 the M given, else let Source = \"\" in Source; reference: let Source = of in \
                 Source), kind}. Nothing in \
                 the model changes: query.apply loads it",
        run: |s, p| crate::query_steps::query_new(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::menu(Menu::QueryEditor, "Blank query", "plus"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("kind", K::Text),
            P::opt("of", K::Text),
            P::opt("column", K::Text),
            P::opt("step", K::Text),
            P::opt("expression", K::M),
            P::opt("new_name", K::Text),
            P::opt("names", K::List),
        ],
    },
    Command {
        id: "query.extract_previous",
        label: "Extract previous: the steps before a Power Query step become a new query, which the query then reads",
        params: "{name? | expression? (as query.steps), partition?, step, new_name? (default Query1, \
                 Query2…), names?: [the names already taken] (default the model's queries)}: the new \
                 query holds the steps before `step`, its result the step just before; the query \
                 starts with a step Source = the new query (the extracted step's name when a step \
                 kept is named Source), then `step` and the steps after it as written. Refused for \
                 the first step and when a step kept reads an extracted step other than the one just \
                 before. Nothing in the model changes: query.apply loads both. Returns query.steps's \
                 answer for the query with extracted: {name, expression}",
        run: |s, p| crate::query_steps::query_extract_previous(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::menu(Menu::QueryEditor, "Extract previous", "layers"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Expression)),
            P::opt("partition", K::Text),
            P::opt("expression", K::M),
            P::req("step", K::Text),
            P::opt("new_name", K::Text),
            P::opt("names", K::List),
        ],
    },
    Command {
        id: "query.convert_parameter",
        label: "Convert a Power Query query whose value is one literal to a parameter, or a parameter back to a query",
        params: "{name? | expression? (as query.steps), partition?, to: parameter | query}: parameter: \
                 a query whose value is one literal (text, number, true or false, #date(…), \
                 #datetime(…), #datetimezone(…), #time(…), #duration(…) of numbers), alone or as a \
                 let of one step it returns, becomes `value meta [IsParameterQuery=true, Type=…, \
                 IsParameterQueryRequired=true]`, its Type read from the literal; query: a \
                 parameter's value alone, its metadata dropped. Nothing in the model changes: \
                 query.apply writes it (a parameter is a query that is not loaded). Returns \
                 query.steps's answer with parameter: bool",
        run: |s, p| crate::query_steps::query_convert_parameter(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::menu(Menu::QueryEditor, "Convert to parameter", "settings"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Expression)),
            P::opt("partition", K::Text),
            P::opt("expression", K::M),
            P::req("to", K::Text),
        ],
    },
    Command {
        id: "query.create_function",
        label: "Create function: a Power Query function query made from a query, the parameters it reads becoming the function's",
        params: "{name? | expression? (as query.steps), partition?, of? (the query whose draft \
                 `expression` is), new_name? (default Query1, Query2…), names?: [the names already \
                 taken] (default the model's queries), queries?: [{name, expression}] (the editor's \
                 drafts, read for parameters before the model's)}: returns {name, expression: \
                 `let Source = (P as text, …) => <the query's M> in Source`, of (the sample query), \
                 parameters: [names], m_attributes (the binding to the sample: \
                 `[ FunctionQueryBinding = \"{\"\"exemplarFormulaName\"\":…}\" ]`), group (Desktop's \
                 new group, named after the function), grouped: [the sample (not a table of a PBIX \
                 with data), the parameters, the function: the queries Desktop moves into it]}, as \
                 Power BI Desktop 2.161.851.0 writes it: each parameter the query reads, in the order \
                 it first reads it, becomes the function's, typed from its Type (any when it has \
                 none); a query that reads none gives a function of no parameter. Refused on a \
                 parameter or a function. The query itself is left as it is. Nothing in the model \
                 changes: query.apply writes it (its function_of ties the function to the sample)",
        run: |s, p| crate::query_steps::query_create_function(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::menu(Menu::QueryEditor, "Create function", "calculator"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Expression)),
            P::opt("partition", K::Text),
            P::opt("expression", K::M),
            P::opt("of", K::Text),
            P::opt("new_name", K::Text),
            P::opt("names", K::List),
            P::opt("queries", K::Json),
        ],
    },
    Command {
        id: "query.functions",
        label: "The Power Query queries that are functions, with the parameters each takes (Invoke custom function)",
        params: "{queries?: [{name, expression}] (the editor's drafts, read before the model's queries \
                 of those names)}: returns {functions: [{name, parameters: [{name, type (any without a \
                 declared one), nullable, optional}]}]}, read from the M text: nothing is evaluated. \
                 query.apply_step {kind: invoke_function} calls one for each row",
        run: |s, p| crate::query_function::query_functions(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::menu(Menu::QueryEditor, "Invoke custom function", "calculator"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::opt("queries", K::Json)],
    },
    Command {
        id: "query.column_from_examples",
        label: "Column from examples: the M formula that gives the values typed for some rows, looked for among a small, stated set of expressions",
        params: "{name? | expression? (as query.preview), partition?, step?: an applied step (default \
                 the result), examples: [{row (0-based, among the rows read), value: text (a number, a \
                 date YYYY-MM-DD or true/false may be typed as text) | number | true/false}], columns? \
                 (the columns to read; default all, the first 50), new_name?, limit? (rows read, 1-1000, \
                 default 100), queries?, data_root?, allow_connectors?, timeout_ms? (as query.preview)}: \
                 the set: a text as it is, in another case, trimmed, its length; part of a text (before, \
                 after, between delimiters, first, last, middle characters, digits); texts, numbers and \
                 date parts joined with fixed text; part of a date or a usual date format; a number \
                 rounded, formatted, padded, or its range (20-29); a number changed by one constant \
                 (two examples or more); two numbers combined. Each formula is evaluated by bicraft's M \
                 evaluator over the query; the simplest that gives every example is returned. Returns \
                 {name, step, rows_read, columns, tried, found: true, formula, type, new_name, values \
                 (the new column over the rows read), errors, fits (how many formulas fit), others: \
                 [{formula, differs: rows where it gives another value}], ambiguous (one about as \
                 simple differs: give another example), apply (the add_column step for query.apply_step)} or \
                 {…, found: false, reason}. Nothing is added or changed",
        run: |s, p| crate::query_by_example::query_column_from_examples(s, p),
        server: ServerPolicy::paths(&[PathParam::clearable("data_root")])
            .read_only_unless(&["allow_connectors"]),
        replay: Replay::Skip,
        place: Place::menu(Menu::QueryEditor, "Column from examples", "column"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Expression)),
            P::opt("partition", K::Text),
            P::opt("expression", K::M),
            P::opt("step", K::Text),
            P::req("examples", K::Json),
            P::opt("columns", K::List),
            P::opt("new_name", K::Text),
            P::opt("limit", K::Integer),
            P::opt("queries", K::Json),
            P::opt("data_root", K::Path),
            P::opt("allow_connectors", K::List),
            P::opt("timeout_ms", K::Integer),
        ],
    },
    Command {
        id: "query.combine_files",
        label: "Combine files: the files of a folder read as one of them is and put one after the other, with the queries that do it",
        params: "{name? | expression? (as query.steps), partition?, of? (the query whose draft \
                 `expression` is), after?: a step (default the last), column? (the files' column of \
                 binaries, default Content), file?: the example file, one of the answer's `files` or its \
                 name (default the first that is not hidden), item?: what is read in each file, one of \
                 the answer's `items` (a workbook's sheet or table, a JSON file's list; default the first), \
                 skip_errors? (default false; true: a file that cannot be read is left out, else it fails \
                 the query), all_columns? (default false; true: the columns only other files have are kept \
                 too, those of `other_columns`), delimiter?, encoding?, culture? (as source.navigate), \
                 detect_types? (default true: a type step from the first 200 rows of the files put together), ui_language? (the \
                 steps' names, as query.apply_step), names?: [the names already taken], queries?: [{name, \
                 expression}] (the editor's drafts), data_root?, allow_connectors?, timeout_ms? (as \
                 query.preview)}: the query must give a list of files (Folder.Files, SharePoint.Files…) \
                 with its Name column. Returns query.steps' answer for the query with its new steps, and \
                 queries: [{name, expression, group, load: false, function_of?}] (Parameter1, Sample File, \
                 Transform File, the function called for each file, and Transform Sample File, the query to \
                 change: the function follows it), files, file, items: [{name, kind, error}], item, \
                 example: {columns, rows (the first 20), truncated}, other_columns: [the columns \
                 only other files have], files_compared, warnings. The columns are those of the example: one \
                 that only another file has is left out, one a file lacks is blank there, and `warnings` names \
                 both with their files (at most 200 files and 32 MB are read for it, 10 files of a server). \
                 Nothing in the model changes: query.apply writes the query and `queries` (their \
                 function_of, loads and moves to their groups)",
        run: |s, p| crate::query_combine::query_combine_files(s, p),
        server: ServerPolicy::paths(&[PathParam::clearable("data_root")])
            .read_only_unless(&["allow_connectors"]),
        replay: Replay::Skip,
        place: Place::menu(Menu::QueryEditor, "Combine files", "layers"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Expression)),
            P::opt("partition", K::Text),
            P::opt("expression", K::M),
            P::opt("of", K::Text),
            P::opt("after", K::Text),
            P::opt("column", K::Text),
            P::opt("file", K::Text),
            P::opt("item", K::Text),
            P::flag("skip_errors", false),
            P::flag("all_columns", false),
            P::opt("delimiter", K::Text),
            P::opt("encoding", K::Text),
            P::opt("culture", K::Text),
            P::flag("detect_types", true),
            P::opt("ui_language", K::Text),
            P::opt("names", K::List),
            P::opt("queries", K::Json),
            P::opt("data_root", K::Path),
            P::opt("allow_connectors", K::List),
            P::opt("timeout_ms", K::Integer),
        ],
    },
    Command {
        id: "query.rename",
        label: "Rename a query in the Power Query editor's drafts; the other queries that read it follow",
        params: "{name, new_name, queries: [{name, expression}] (the editor's queries, the renamed one \
                 among them)}: the new name must be free among them and the model's calculated tables. \
                 Returns {renamed, name, queries: [{name, expression, references}] (the drafts whose \
                 references changed, under their names after the rename), not_rewritten: [names of \
                 drafts that do not parse]}. Nothing in the model changes: query.apply {renamed} \
                 renames it there",
        run: |s, p| crate::query_steps::query_rename(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::menu(Menu::QueryEditor, "Rename draft query", "rename"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Text),
            P::req("new_name", K::Text),
            P::req("queries", K::Json),
        ],
    },
    Command {
        id: "query.apply",
        label: "Close & Apply: write the Power Query editor's queries back to the model and reload their tables, as one edit",
        params: "{queries: [{name, expression, expected_expression?: the text the new one was \
                 written from (refused, changing nothing, when the query has another by now), \
                 function_of?: the sample query of a function \
                 made by Create function, which it then follows}] (1 to 200: a shared query, a table loaded by one M \
                 partition, or a new name: a new import table, as source.load), renamed?: [{name, \
                 new_name}] (model queries or tables renamed in the editor, first, in order; the M of \
                 the other queries follows; `queries` names them by their new names), removed?: [name] \
                 (model queries or tables deleted in the editor, last; refused while another M query \
                 reads one), groups?: [{op: add|rename|remove|order, folder, new_folder?, position?}] (the query groups \
                 the editor added, renamed, deleted or ordered, after the renames, in order, as query_group.* \
                 do), moves?: [{name, group: folder|null}] (queries moved to a group, as \
                 query.set_group), loads?: [{name, load}] (Enable load turned on or off, as \
                 query.set_load; a new query with load false is written as a shared query, not \
                 loaded), includes?: [{name, include}] (Include in report refresh turned on or off, \
                 as query.set_refresh, after the loads), descriptions?: [{name, description: text | \
                 null}] (a query's Properties: table.set's or expression.set's description, after the \
                 deletions), order?: [name] (the editor's queries in its list's order, last: written \
                 to PBI_QueryOrder as query.move does, the queries it does not name after, as they \
                 were), data_root?: string (the \
                 folder file functions may read, kept for the session as table.import does), \
                 allow_connectors?: [string] (the connectors the reloaded queries may use, as \
                 table.import), refresh?: \
                 bool (default true: each changed table, and each table that reads a changed shared \
                 query, is reloaded by bicraft's M evaluator: its columns follow the query's, its \
                 partition keeps its name and mode; false: the text only, as partition.set and \
                 expression.set)}: all or nothing, one edit.undo step; a query left as it was is \
                 skipped. A table of several M partitions gets the text in its first one and every \
                 partition is run (they must give the same columns; the rows add up); an incremental \
                 refresh range partition (policyRange) runs the text with RangeStart and RangeEnd set \
                 to its start and end; a table with another partition that is not M (DAX, entity) is \
                 refused while refresh is on. Returns {queries: [{name, source, changed?, new?, \
                 reloaded?, rows?, columns?}], refreshed, warnings, renamed, removed, groups, moves, \
                 loads, includes, descriptions (how many of each were applied), order (whether it \
                 was written), functions (the functions tied to a sample this apply changed, written \
                 anew from it; a tied function whose own text changed is untied; a renamed sample \
                 follows into the binding), autodetected?: {added} (with autodetect \
                 after load on: the relationships relationship.autodetect finds with a new table at one \
                 end, added in the same step, as Desktop's Close & Apply does)}",
        run: crate::query_steps::query_apply,
        server: ServerPolicy::paths(&[PathParam::clearable("data_root")]),
        replay: Replay::Copy,
        place: Place::palette("Close & Apply (Power Query)", "check"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("queries", K::Json),
            P::opt("renamed", K::Json),
            P::opt("removed", K::List),
            P::opt("groups", K::Json),
            P::opt("moves", K::Json),
            P::opt("loads", K::Json),
            P::opt("includes", K::Json),
            P::opt("descriptions", K::Json),
            P::opt("order", K::List),
            P::opt("data_root", K::Path),
            P::flag("refresh", true),
            P::opt("allow_connectors", K::List),
        ],
    },
    Command {
        id: "query_group.add",
        label: "New query group: a folder of the Power Query editor's queries list",
        params: "{folder: its name (a nested group is `Parent\\Child`; its parents are listed too), \
                 description?}: refused when the group exists (names compare without case). Returns \
                 {group}",
        run: crate::query_groups::query_group_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::QueryEditor, "New query group", "folder"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("folder", K::Text), P::opt("description", K::Text)],
    },
    Command {
        id: "query_group.rename",
        label: "Rename a query group; its queries and subgroups follow",
        params: "{folder, new_folder}: `new_folder` may be a path (`Parent\\Child`) and must be free; \
                 a group does not move under itself. Returns {group, renamed, queries (the queries moved)}",
        run: crate::query_groups::query_group_rename,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::QueryEditor, "Rename query group", "rename"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("folder", K::Text), P::req("new_folder", K::Text)],
    },
    Command {
        id: "query_group.remove",
        label: "Delete a query group: its queries and subgroups move to its parent group (out of every group at the top level); no query is deleted",
        params: "{folder}: returns \
                 {removed, moved_to (the parent, or null), queries (the queries moved)}",
        run: crate::query_groups::query_group_remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::QueryEditor, "Delete query group", "delete"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("folder", K::Text)],
    },
    Command {
        id: "query_group.order",
        label: "Order a query group among the groups of its parent in the Power Query editor's queries list",
        params: "{folder, position: 0-based among its sibling groups (past the end: the last)}: each \
                 sibling keeps its place in its PBI_QueryGroupOrder annotation (the place \
                 among the siblings, as Power BI Desktop writes it); query.list gives the groups in that \
                 order, each followed by its subgroups. Returns {group, position}",
        run: crate::query_groups::query_group_order,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::QueryEditor, "Order query group", "sort"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("folder", K::Text), P::req("position", K::Integer)],
    },
    Command {
        id: "query.set_group",
        label: "Move a Power Query query to a query group, or out of every group",
        params: "{name: a shared M query or a table loaded by M, group: a group's folder (created, with \
                 its parents, when new) or null (out of every group)}: a table's group is kept on each \
                 of its M partitions (`queryGroup`). Returns {query, group}",
        run: crate::query_groups::query_set_group,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::QueryEditor, "Move query to group", "folder"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("name", K::Text), P::req("group", K::Text)],
    },
    Command {
        id: "query.move",
        label: "Move a Power Query query up or down in the Power Query editor's queries list, among the queries of its group",
        params: "{name: a shared M query or a table loaded by M, to: up | down | the place among \
                 its group's queries (0 is the first; past the end: the last)}: the queries of the \
                 same query group (those in no group: the queries in no group) keep the editor's \
                 order in the model's PBI_QueryOrder annotation (added when the model has none), \
                 the moved query's group taking its new order in the places its queries held there; \
                 query.list gives the queries in that order. Refused at the ends (up on the first, \
                 down on the last). One edit.undo step. Returns {query, group, position}",
        run: crate::query_groups::query_move,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::QueryEditor, "Move query", "chevron-up"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("name", K::Text), P::req("to", K::Json)],
    },
    Command {
        id: "query.set_load",
        label: "Enable load: whether a Power Query query loads into the model as a table",
        params: "{name, load: bool, data_root?: the folder file functions may read (as query.apply)}: \
                 load false turns a table of one M partition into a shared M query of the same name, \
                 M text and query group (the table goes; refused while it has measures, calculated \
                 columns, hierarchies or relationships, or DAX or the report reads it); load true \
                 loads a shared M query (not a parameter) into a new import table of the same name, \
                 its rows run by bicraft's M evaluator (refused, nothing changed, when the query does \
                 not give a table). Returns {query, load, changed, rows?, \
                 columns?}",
        run: crate::query_groups::query_set_load,
        server: ServerPolicy::paths(&[PathParam::clearable("data_root")]),
        replay: Replay::Copy,
        place: Place::menu(Menu::QueryEditor, "Enable load", "check"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Text),
            P::req("load", K::Bool),
            P::opt("data_root", K::Path),
        ],
    },
    Command {
        id: "query.set_refresh",
        label: "Include in report refresh: whether a refresh of the whole model refreshes a Power Query query's table",
        params: "{name: a table loaded by an M query, include: bool}: include false sets the table's \
                 excludeFromModelRefresh (TMSL, TMDL and the PBIX metadata), so model.refresh and \
                 model.refresh_schema without `tables` skip it (listed in `skipped`); naming it in \
                 `tables` still refreshes it. include true removes the property. Refused for a query \
                 that is not loaded. One edit.undo step. Returns {query, include, changed}",
        run: crate::refresh_scope::query_set_refresh,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::QueryEditor, "Include in report refresh", "reload"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("name", K::Text), P::req("include", K::Bool)],
    },
    Command {
        id: "model.validate",
        label: "Validate every DAX object of the open model (measures, calculated columns and tables, \
                row filters): types, evaluation contexts and circular dependencies; and the M of partitions \
                and shared expressions (`m`: syntax, undefined names); and relationships Power BI \
                Desktop does not open (`relationships.invalid`: a one-to-one relationship with \
                single-direction cross filtering); and warnings (`format_strings`) for a visual's own date \
                format of a field whose lowercase m Power BI's visuals read as minutes",
        params: "{values?: bool (default false; true evaluates each measure alone too, for 10 s at most, and warns \
                 of those that fail, shown by a visual or not: measures_evaluated, measures_not_evaluated)}: \
                 returns {valid, invalid_count, checked_count, objects_with_diagnostics, cycles, m, \
                 relationships, format_strings, warnings? (what is valid but gives wrong totals: active \
                 many-to-many relationships, relationships whose keys mostly find no match in the loaded \
                 rows, time intelligence over a column of a table that is not a date table; each with `next`, how to repair it), next? (some DAX names what the model lacks)}",
        run: |s, p| model_validate(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::pane("Problems pane", "Validate model", "validate"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::flag("values", false)],
    },
    Command {
        id: "model.analyze",
        label: "Best-practice analysis of the open model: Microsoft's BPA rules (embedded) plus any rule \
                file in the same format (JSON rules with Dynamic LINQ expressions), and, with a report open, \
                the report's references to fields the model no longer has",
        params: "{rules?: string | string[] | rules (a rule file path, several paths, or inline rules: a JSON \
                 array of {ID, Name, Category, Description, Severity, Scope, Expression, FixExpression?, \
                 CompatibilityLevel?}), default_rules?: bool (default true: the embedded Microsoft rules), \
                 rule_ids?: string[], severity_min?: 1-5 | \"info\" | \"warning\" | \"error\", \
                 max_findings?: number (default 10000), report_rules?: bool (default true: with a report \
                 open, the REPORT_* rules: fields missing from the model in visuals, sorts, filters, \
                 drillthrough, formatting, bookmarks, properties and field parameters, stale queryRefs and \
                 formatting selectors, dangling visual interactions; each finding has `location` {kind, \
                 page, page_name, visual?, role?, bookmark?...}, `message`, `suggestion?` and `fix?` \
                 {command, params} when an existing command removes the stale reference; also the \
                 REPORT_* layout rules: duplicate page or visual names, visuals off their page or of \
                 no size), model_rules?: bool (default true: BIcraft's MODEL_* and M_* rules: two \
                 active relationships between the same tables, ambiguous filter paths, key columns of \
                 different types, sort-by cycles, sort-by columns with several values per value in the \
                 data, a static and a dynamic format string, visible measures in hidden tables, M \
                 names that do not exist; same finding shape), all_rules?: bool (default false: `rules` \
                 lists those with findings or not fully evaluated, `rules_without_findings` the ids of \
                 the others; true: every rule in `rules`), by_rule?: bool (default false; true: `findings` holds \
                 each rule once, {rule_id, rule_name, category, severity, objects: [what each finding says]}, \
                 far shorter when a rule finds many)}: returns \
                 findings (rule, severity, object) and, per rule, whether it was evaluated, partly \
                 evaluated or not evaluated (with the reason)",
        run: |s, p| crate::analyze::model_analyze(s, p),
        server: ServerPolicy::paths(&[PathParam::many("rules")]).read_only(),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Analyze, "Validate", "Best practices", "check"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("rules", K::Paths),
            P::flag("default_rules", true),
            P::opt("rule_ids", K::List),
            P::opt("severity_min", K::Text),
            P::opt("max_findings", K::Integer),
            P::flag("report_rules", true),
            P::flag("model_rules", true),
            P::flag("all_rules", false),
            P::flag("by_rule", false),
        ],
    },
    Command {
        id: "model.lineage",
        label: "Show lineage: where a visual's field, a measure or a column comes from, back through DAX, relationships and Power Query steps to the data source",
        params: "{field?: Table[Column] | [Measure] | Sum(Table[Column]), measure?, table?, column?, page?, visual? (with visual: each of the visual's fields, or only `field`), depth?: 1-64 (default 32)}: nothing is evaluated. Returns {tree, nodes, truncated, depth}: a node is {kind: visual | field | measure | column | table | relationship |query_column | query | computed | source | unknown, label?, children?, …}; a measure or calculated column has its expression and children for the relationships its RELATED / RELATEDTABLE / USERELATIONSHIP / CROSSFILTER calls cross and the objects it reads; an import column a query_column {query, column, steps: [{step, function, action: renamed | type | transformed | replaced | duplicated | expanded | merged | navigated | promoted_headers | touched, from, to, detail}]} whose child is its source {step, column, sources: [{label, function}]}, another query's column, a computed column {step, expression, reads} or an unknown {reason}. Each object is expanded once (then `repeated`); `cycle` marks an object met again on its own path, `truncated` the depth or node limit (2000 nodes)",
        run: |s, p| crate::lineage::model_lineage(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::menu(Menu::ModelObject, "Show lineage", "model"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("field", K::Field),
            P::opt("measure", K::Name(Obj::Measure)),
            P::opt("table", K::Name(Obj::Table)),
            P::opt("column", K::Name(Obj::Column)),
            P::opt("page", K::Name(Obj::Page)),
            P::opt("visual", K::Name(Obj::Visual)),
            P::opt("depth", K::Integer),
        ],
    },
    Command {
        id: "model.document",
        label: "Document the model: a data dictionary of its tables, columns, measures, relationships, hierarchies, roles, calculation groups, perspectives, translations and queries, with where each object is used, as Markdown, HTML or Excel",
        params: "{format?: markdown|html|xlsx (default from the extension of `out`, else markdown), out?: string (the \
                 file to write; a folder with split; without it nothing is written and the answer carries the file: \
                 {name, media_type, data (base64, at most 64 MB)}), split?: bool (markdown only, needs out: a folder \
                 with index.md and tables/NNN-name.md, one per table), include_usage?: bool (default true: each \
                 table, column, measure and shared query lists where it is used, as model.usage finds it: visuals, \
                 filters, bookmarks, row filters, other DAX, relationships, hierarchies, sort-by; at most 100 \
                 listed per object), reports?: string[] (more reports bound to this model whose usage is \
                 listed too, as model.usage takes them), include_hidden?: bool (default true; false leaves hidden tables, columns, \
                 measures and hierarchies out), m_source?: full|redact|omit (default full; redact shows \
                 of the Power Query text its shape alone (functions, the names of the model's objects; every other \
                 text, number and name replaced, no comment) and replaces the connection strings, credentials, \
                 servers, databases, paths and URLs recognised in formulas and descriptions, which are otherwise as \
                 written; omit leaves the Power Query text out)}: tables (description, kind, storage mode, row count \
                 when the stored data gives one, partitions' M or DAX), columns (kind, data type, format, display \
                 folder, hidden, sort by, data category, description, DAX), measures (DAX, format string, dynamic \
                 format string, display folder, hidden, description), hierarchies (levels), calculation groups \
                 (precedence, items), relationships (cardinality, cross-filter direction, active), roles \
                 (permission, row filters; members counted, never named), perspectives (members), translations, \
                 shared queries and parameters. HTML is one file with its own style (light and dark), a table of \
                 contents and a search box that needs no network; XLSX has a sheet per kind of object. The same \
                 model gives the same bytes on every platform: no time, path or user name is written. Returns \
                 {format, split, include_usage, include_hidden, m_source, counts: {tables, columns, measures, \
                 hierarchies, calculation_groups, relationships, roles, perspectives, translations, expressions}, \
                 bytes, path?, files? (split), warnings}",
        run: |s, p| crate::model_doc::model_document(s, p),
        server: ServerPolicy::paths(&[PathParam::one("out"), PathParam::many("reports")])
            .read_only_unless(&["out"]),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::File, "Export", "Document the model", "export"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("out", K::Path),
            P::opt("format", K::Enum(crate::model_doc::FORMATS)),
            P::flag("split", false),
            P::flag("include_usage", true),
            P::flag("include_hidden", true),
            P::opt("m_source", K::Enum(crate::model_doc::M_SOURCES)).with_default("\"full\""),
            P::opt("reports", K::Paths),
        ],
    },
    Command {
        id: "model.usage",
        label: "Where model objects are used: DAX (direct and transitive), RLS/OLS, relationships, hierarchies, \
                sort-by, M queries, field parameters, calculation groups, perspectives, translations, and the \
                report (visual roles, filters, drillthrough, tooltips, bookmarks, formatting, sort)",
        params: "{object?: string (Table[Column], [Measure], Table[Measure], 'Table' or Table, or an M expression \
                 name), kind?: \"table\"|\"column\"|\"measure\"|\"expression\", reports?: string[] (more reports \
                 bound to this model: .pbix/.pbit, .pbip, project or <Name>.Report folders), graph?: bool \
                 (default true)}: with `object`: {object, used, used_by_report, direct: [usage], indirect: \
                 [{through: [objects], usage}], dependants: [{object, depth, used}], depends_on, \
                 depends_on_all, graph: {nodes, edges: [[from, to, kind]] (from needs to)}}; without: \
                 {objects: [{object, used, used_by_report, direct_count, used_by}], counts, graph} (`kind` \
                 filters). A usage is {kind, ...}: kind is a DAX site (measure, calculated column, \
                 calculated table, kpi target, format string expression, calculation item, ...) or relationship, \
                 row filter, object-level security, hierarchy, sort by, variation, key column, aggregation, \
                 group by column, M query, M expression, perspective, translation, linguistic schema, \
                 user-defined function, calculation group, auto date/time table; report usages (with \
                 `report`: `open` or the report's file name) are visual (page, visual, role), visual/page/report \
                 filter, drillthrough, tooltip page, bookmark, formatting, sort, report measure, \
                 visual/page/report property. Also {reports, warnings}; read-only",
        run: |s, p| crate::usage::model_usage(s, p),
        server: ServerPolicy::paths(&[PathParam::many("reports")]).read_only(),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Analyze, "Usage", "Where used", "search"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("object", K::Text),
            P::opt("kind", K::Enum(&["table", "column", "measure", "expression"])),
            P::opt("reports", K::Paths),
            P::flag("graph", true),
        ],
    },
    Command {
        id: "model.unused",
        label: "Measures, columns, calculated tables and shared M expressions used nowhere (model or report, directly or through \
                other objects), with the reason, and the objects only model rules keep",
        params: "{reports?: string[] (more reports bound to this model, as for model.usage), allow?: string[] \
                 (names or * ? patterns never to flag: [Measure], Table[Column], 'Table', [KPI*]), kept?: bool \
                 (default true), keep_metadata?: bool (default true; false: perspectives, translations and \
                 the Q&A schema keep nothing)}: returns {unused: {tables, columns, measures, expressions: \
                 [{kind, table?, name, why}]}, counts, kept: [{object, rules, detail | needed_by}], reports, \
                 warnings}. Conservative: relationship keys (inactive too), sort-by targets, RLS/OLS, \
                 hierarchy levels, key and default-label columns, aggregations, calculation groups (and \
                 measures they name in strings), auto date/time tables, user-defined functions, \
                 perspectives, translations, the Q&A linguistic schema and report-level measures keep what \
                 they name; an expression that does not parse keeps every object it names. A shared M \
                 expression is unused when no table's query names it, directly or through used \
                 expressions; M parameters (IsParameterQuery) are kept. Usage is only known for the reports \
                 read: thin reports elsewhere may use what is listed (see warnings); read-only",
        run: |s, p| crate::usage::model_unused(s, p),
        server: ServerPolicy::paths(&[PathParam::many("reports")]).read_only(),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Analyze, "Usage", "Unused objects", "eye-off"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("reports", K::Paths),
            P::opt("allow", K::List),
            P::flag("kept", true),
            P::flag("keep_metadata", true),
        ],
    },
    Command {
        id: "model.remove_unused",
        label: "Remove unused measures, columns, calculated tables and shared M expressions (all, or a chosen \
                subset) in one undoable edit",
        params: "{objects?: string[] (default: everything model.unused lists), reports?: string[], allow?: \
                 string[] and keep_metadata?: bool (as for model.unused), dry_run?: bool, force?: bool}: each \
                 object must still be unused under the same reports and allow-list (else nothing is \
                 removed); the removal runs the mutations of table.remove / column.remove / measure.remove \
                 as one model edit (one edit.undo step), drops perspective and translation entries, and is \
                 refused when it would break a DAX expression or the M of an expression left behind (an \
                 unused object that uses a removed one) unless force. Returns \
                 {removed: {tables, columns, measures, expressions}, count, broken, removed_relationships, dry_run, \
                 perspective_entries_dropped?, translations_dropped?, reports, warnings}; dry_run returns \
                 the same without changing the session",
        run: crate::usage::model_remove_unused,
        server: ServerPolicy::paths(&[PathParam::many("reports")]),
        replay: Replay::Copy,
        place: Place::ribbon(Tab::Analyze, "Usage", "Remove unused", "delete"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("objects", K::List),
            P::opt("reports", K::Paths),
            P::opt("allow", K::List),
            P::flag("keep_metadata", true),
            P::flag("dry_run", false),
            P::flag("force", false),
        ],
    },
    Command {
        id: "table.add",
        label: "Add a table",
        params: "{name, description?, hidden?: bool, partition?: {source_type: \"m\"|\"calculated\", \
                 expression}, force?: bool}: a calculated partition's expression is validated as DAX and evaluated at once, as table.import {dax} does, so the table has its columns and rows (it is added unevaluated, without columns, when it cannot be evaluated here or with force)",
        run: edit::table_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Model, "Calculations", "New table", "table"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Text),
            P::opt("description", K::Text),
            P::flag("hidden", false),
            P::opt("partition", K::Json),
            P::flag("force", false),
        ],
    },
    Command {
        id: "model.add_date_table",
        label: "New date table: a table of days with year, quarter, month, week, weekday, fiscal and holiday columns, marked as a date table and related to fact dates",
        params: "{name?: string (default Date), source?: dax|m (default dax: a calculated table \
                 ADDCOLUMNS(CALENDAR(DATE(…), DATE(…)), …), as table.import {dax} writes it; m: an import \
                 table whose M query lists the days, as table.import {m} writes it), start?, end? (YYYY-MM-DD, \
                 both or neither), auto?: bool (the model's date columns, rounded out to whole years; the \
                 default without start and end), fiscal_year_start_month?: 1-12 (default 1; the fiscal year \
                 is named by the year it ends in), first_day_of_week?: sunday|…|saturday (default the \
                 culture's; monday with ISO weeks), iso_weeks?: bool (ISO Week and ISO Year instead of Week \
                 of Year), culture?: string (month and day names; default the model's culture), columns?: \
                 [year, quarter, month, month_year, week, day_of_week, fiscal, holidays] (default all but \
                 fiscal and holidays, which come with fiscal_year_start_month and holidays), holidays?: \
                 [{date, name}] (at most 1,000; no built-in country list), mark_as_date_table?: bool (default \
                 true: data category Time with Date as key, checked against the rows), relate_to?: \
                 [\"Table[Column]\"] (date columns, each related many-to-one, single direction, active; \
                 refused as relationship.add refuses an ambiguous or duplicate path), disable_auto_date?: \
                 bool (default false: turns the file's auto date/time off), localized_names?: bool (default \
                 false; true: the columns named in the culture's language, French today, English for the \
                 others with a warning)}: the month, month and year and \
                 weekday names are sorted by their number columns; years 1900 to 2200, at most 100 years. \
                 One edit (one edit.undo step); nothing changes when a part fails. Returns {table, source, \
                 expression, start, end, rows, columns, culture, first_day_of_week, iso_weeks, \
                 fiscal_year_start_month, marked_as_date_table, data_checked, relationships: [{from, to, \
                 name}], auto_date_time: off|unchanged, warnings, diagnostics?}",
        run: crate::date_table_gen::add_date_table,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Model, "Calendars", "New date table", "calendar"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Text).with_default("\"Date\""),
            P::opt("source", K::Enum(crate::date_table_gen::SOURCES)).with_default("\"dax\""),
            P::opt("start", K::Text),
            P::opt("end", K::Text),
            P::opt("auto", K::Bool),
            P::opt("fiscal_year_start_month", K::Integer).with_default("1"),
            P::opt("first_day_of_week", K::Enum(crate::date_table_gen::WEEKDAYS)),
            P::flag("iso_weeks", false),
            P::opt("culture", K::Text),
            P::opt("columns", K::List),
            P::opt("holidays", K::List),
            P::flag("mark_as_date_table", true),
            P::opt("relate_to", K::List),
            P::flag("disable_auto_date", false),
            P::flag("localized_names", false),
        ],
    },
    Command {
        id: "source.navigate",
        label: "Get data: list the sheets, tables or items of a local file or folder, with the Power Query (M) query that loads each",
        params: "{path: string (a file, or a folder), kind?: excel|csv|json|xml|parquet|access|sqlite|duckdb|pdf|html|zip|folder (default: the \
                 extension, folder for a folder), delimiter?: string (a text file's, one character or \
                 \"tab\"; default found from its first records), encoding?: string (a text file's code page or \
                 charset name, e.g. 1250, 932, utf-16; default a byte order mark's, else UTF-8 when it reads \
                 so, else the culture's own page), pages?: string (a PDF file's: 3, 3-7 or 3-; default all), culture?: string (how the source writes its numbers and dates, e.g. de-DE; \
                 the type step then names it; default the model's query culture), data_root?: string (the folder file \
                 functions may read; default the session's when the path is under it, else the \
                 file's own folder, the folder itself for a folder), detect_types?: bool (default \
                 true)}: what Power BI Desktop's Navigator lists: a workbook's sheets, tables and named \
                 ranges (kind Sheet, Table, DefinedName; hidden sheets say so), a text file (File), a \
                 JSON file's list and its record's lists and records (List, Record), a folder's file \
                 list (Folder) and its CSV files appended (Combined), a Parquet file (File: \
                 Parquet.Document(File.Contents(path)), typed by the file, no type step), an XML \
                 document's tables (Table, named by element path root/child/…: \
                 Xml.Tables(File.Contents(path)), each nested element's tables appended with \
                 Table.Combine, the columns holding nested tables removed), a PDF file's pages and the \
                 tables found in them (Page, Table, named by Id: Pdf.Tables(File.Contents(path), \
                 [Implementation=\"1.3\"]) then Source{[Id=id]}[Data], a header row promoted), an Access database's \
                 tables and saved queries (.accdb, .mdb; Table, View: \
                 Access.Database(File.Contents(path), [CreateNavigationProperties=true]) then a step \
                 _item, Source{[Schema=\"\",Item=item]}[Data]; typed by the file, no type step; a simple saved \
                 query (one table or two joined on equal columns, columns, WHERE, ORDER BY, DISTINCT, \
                 TOP) runs, another has `error` with why and its SQL), a SQLite database's tables and \
                 views (.db, .sqlite, .sqlite3, .db3; Table, View: Odbc.DataSource(\"driver={SQLite3 ODBC \
                 Driver};database=path\", [HierarchicalNavigation=true]) then a step name_Table, \
                 Source{[Name=name,Kind=\"Table\"]}[Data] (_View for a view); read by BIcraft without a \
                 driver, typed by the declared columns, no type step; a view's SQL is run by \
                 BIcraft, one it does not read has `error`), a DuckDB database's tables and views (.duckdb, .ddb, or kind duckdb \
                 for another extension such as .db; Table, View, each schema's: \
                 Odbc.DataSource(\"driver={DuckDB Driver};database=path\", [HierarchicalNavigation=true]) \
                 then steps db_Database, schema_Schema, name_Table (_View for a view), each \
                 previous{[Name=…,Kind=…]}[Data]; read by BIcraft without a driver, typed by the file, \
                 no type step; an item that another schema also has is named schema.name; a view's SQL \
                 is run by BIcraft, one it does not read has `error`; the changes left in the file's .wal are applied), a ZIP archive's files (.zip: the items of each file as if it were \
                 alone, named after the file when the archive holds several; Combined: its CSV files \
                 appended when two or more have the same headers; the query reads the archive's own list of \
                 files, then unpacks the one it names with Binary.Decompress; a file that is protected, damaged \
                 or of a kind not read has `error`). Each item's \
                 `m` is the query \
                 Desktop's Load writes: the source, the first row promoted to headers when it reads as \
                 one, a Table.TransformColumnTypes step with types detected from the first 200 rows; \
                 an item whose query does not load has `error`. Nothing changes: preview an item with \
                 query.preview {expression: m, data_root}, load the ones picked with source.load. \
                 Returns {kind, path, data_root, items: [{name, kind, m, hidden, error?, warnings?: \
                 [{column, kind, text, read?, other?, row, count, message}], blank_marks?: {m, \
                 warnings}}], truncated}; blank_marks, when texts such as NA, - or .. stand among \
                 numbers or dates and keep their column text: the query that makes them null and types \
                 the column. \
                 kind sqlserver {server: string (host, host,port or host\\instance), database: string, \
                 query?: string (a native SQL query)}: the database's user tables and views (kind Table, \
                 View; name schema.item, the item alone in dbo) through the SQL Server connector, each `m` a \
                 Sql.Database(server, database){[Schema, Item]}[Data] query (with `query`: one item Query1, \
                 Sql.Database(server, database, [Query = …])); opens a TLS connection to the server with \
                 the credentials of source.credentials (else BICRAFT_SQLSERVER_USER / _PASSWORD), so it is \
                 refused to readers and in server mode unless the server allows network access; preview \
                 and load with allow_connectors [\"sqlserver\"]. Returns {kind, server, database, items, \
                 truncated, allow_connectors}. kind postgresql {server: string (host or host:port), \
                 database: string, query?: string}: the same through the PostgreSQL connector, each `m` a \
                 PostgreSQL.Database(server, database){[Schema, Item]}[Data] query (tables, views, \
                 materialized views and foreign tables the user may read), with the credentials of \
                 source.credentials {kind: postgresql} (else BICRAFT_POSTGRESQL_USER / _PASSWORD); preview and \
                 load with allow_connectors [\"postgresql\"]. kind mysql {server: string (host or host:port), \
                 database: string, query?: string}: the same through the MySQL connector, each `m` a \
                 MySQL.Database(server, database){[Schema, Item]}[Data] query (the tables and views the user \
                 may see in every database but MySQL's own; Schema is the database), with the credentials of \
                 source.credentials {kind: mysql} (else BICRAFT_MYSQL_USER / _PASSWORD); preview and load with \
                 allow_connectors [\"mysql\"]. kind azure_postgresql and kind azure_mysql {server: string \
                 (<name>.postgres.database.azure.com or <name>.mysql.database.azure.com, optionally :port), \
                 database: string}: the same as postgresql and mysql (their credentials, allow_connectors \
                 [\"postgresql\"] and [\"mysql\"]), each `m` over the Azure connectors' functions, \
                 AzurePostgreSQL.Database(server, database) and AzureDatabaseForMySQL.Database(server, \
                 database), always over TLS; no `query`. kind dataverse {server: string (a Dataverse \
                 environment's domain, <org>.crm.dynamics.com, optionally ,port)}: the environment's tables \
                 (schema dbo, named by logical name) over its TDS endpoint through the SQL Server connector, \
                 each `m` a CommonDataService.Database(server){[Schema, Item]}[Data] query; Microsoft Entra \
                 sign-in only (source.sign_in {kind: sqlserver, server}), read-only, no `query` (a \
                 Value.NativeQuery over the source runs a SELECT in Dataverse's SQL); preview and load with \
                 allow_connectors [\"sqlserver\"]. kind dataverse_legacy {url: string (a Dataverse \
                 environment's URL, https://<org>.crm.dynamics.com/)}: the environment's entity sets (kind \
                 Table) through its Web API (Common Data Service (legacy), the OData connector), each `m` \
                 Cds.Entities(url, [ReorderColumns=null, UseFormattedValue=null]) then \
                 Source{[Group=\"entities\"]}[Data] and entities{[EntitySetName]}[Data] (a _display column \
                 per choice field); Microsoft Entra sign-in only (source.sign_in {kind: odata, url}). kind \
                 business_central {environment: string (Production, a sandbox's name), company?: string (one \
                 company alone; default every one)}: the standard API's (v2.0) entity sets of each company \
                 (name company.set) of a Business Central online environment through the OData connector, each \
                 `m` Dynamics365BusinessCentral.ApiContentsWithOptions(environment, company | null, null, \
                 [UseReadOnlyReplica = null]) then {[Name=company]}[Data] (without `company`), \
                 {[Name=\"v2.0\"]}[Data] and {[Name, Signature=\"table\"]}[Data]; Microsoft Entra sign-in only \
                 (source.sign_in {kind: odata, url: \"https://api.businesscentral.dynamics.com/\"}). kind \
                 dynamics_nav {url: string (a Dynamics NAV or Business Central on-premises server instance's \
                 OData URL, https://<server>:<port>/<instance>/ODataV4/), company: string}: the company's \
                 published OData web services (kind Table) through the OData connector, each `m` \
                 DynamicsNav.Contents(url, company) then {[Name, Signature=\"table\"]}[Data]; Basic only (a user \
                 name and a password or web service access key: source.credentials {kind: web, url, \
                 authentication: basic}). kind business_central_onprem {url: string (a Business Central on-premises server instance's OData URL), company: string}: the same through Business Central on premises' own connector, each `m` Dynamics365BusinessCentralOnPremises.Contents(url, company) then {[Name, Signature=\"table\"]}[Data]; Basic only, Windows sign-in is not sent. kind intune {url: string (the Intune Data Warehouse's OData feed URL from the Intune admin center, https://fef.<location>.manage.microsoft.com/…/DataWarehouseFEService?api-version=v1.0), max_history_days?: int (1 to 7, 14 or 30)}: the feed's entity collections (kind Table) through the OData connector, each `m` IntuneV2.Contents(url[, [maxHistoryDays = n]]) then {[Name, Signature=\"table\"]}[Data]; the URL's query options (api-version, added as v1.0 when absent) go with every request; Microsoft Entra sign-in only (source.sign_in {kind: odata, url}, scope https://api.manage.microsoft.com/.default, or a pasted token: source.credentials {kind: web, url, authentication: bearer}). kind cognite {project: string (a Cognite Data Fusion project name, or a data model's OData service URL), environment?: string (the CDF API URL, default https://api.cognitedata.com; one path segment is the API version, default v1)}: the entity sets (kind Table) of the service <environment>/odata/<version>/projects/<project> through the OData connector, each `m` Cognite.Contents(project[, environment]) then {[Name, Signature=\"table\"]}[Data]; custom queries refused; Microsoft Entra sign-in only (source.sign_in {kind: odata, url: the service URL}, or a pasted token: source.credentials {kind: web, url, authentication: bearer}). kind datamarts {server: string (a Power BI datamart's TDS endpoint)}: the tables and views of each database the endpoint lists (name database.table), each `m` PowerBI.Datamarts(server){[Name, Kind=\"Database\"]}[Data]{[Name, Kind]}[Data]; Microsoft Entra sign-in only (source.sign_in {kind: sqlserver, server}); preview and load with allow_connectors [\"sqlserver\"]. kind sdmx {url: string (an SDMX REST data query URL whose service answers SDMX-CSV), option: \"Show codes and labels\" | \"Show codes only\" | \"Show labels only\", language?: string (IETF BCP 47 tags, \"fr-CH, fr, en\")}: one item (kind Table, named after the URL's dataflow id, else Query), the call SDMX.Contents(url, option[, language]) itself, read once (anonymous); preview and load with allow_connectors [\"sdmx\"]. kind outlook_calendar {hierarchical?: bool (true when left out), column_view?: \"Basic\" | \"All\" (default Basic)}: Microsoft Outlook Calendar, the signed-in user's calendars from Microsoft Graph (kind Table, each `m` MicrosoftGraphCalendar.Contents([…]) then {[Name]}[Data], its events; with hierarchical false one item Events, the call itself); Microsoft Entra sign-in only (source.sign_in {kind: odata, url: \"https://graph.microsoft.com/\"}, or a pasted token: source.credentials {kind: web, url: \"https://graph.microsoft.com/\", authentication: bearer}); returns {kind, source, hierarchical, column_view, items, truncated, allow_connectors}. All six preview and load with allow_connectors [\"odata\"]. kind mariadb {server: string (host, host:port or \
                 host:port;database), database?: string (default the server text's; none: every database)}: \
                 the tables and views through the MariaDB connector (the MySQL connector's client), each `m` \
                 the navigation query of MariaDB.Contents(server[, database]): with a database, \
                 Source{[Name, Kind=\"Table\" or \"View\"]}[Data] (name table); without one, a step per \
                 database, Source{[Name, Kind=\"Database\"]}[Data], then its table (name database.table), \
                 with the credentials of source.credentials {kind: mariadb} (else BICRAFT_MARIADB_USER / \
                 _PASSWORD); no `query`; preview and load with allow_connectors [\"mariadb\"]. kind vertica \
                 {server: string (host or host:port; default 5433), database: string}: the tables and views \
                 of each schema through the Vertica connector (the PostgreSQL connector's client in its \
                 Vertica mode, the PostgreSQL TLS settings), each `m` Vertica.Database(server, database) \
                 then Source{[Name, Kind=\"Schema\"]}[Data] and schema{[Name, Kind=\"Table\" or \"View\"]}[Data] \
                 (name schema.table), with the credentials of source.credentials {kind: vertica} (else \
                 BICRAFT_VERTICA_USER / _PASSWORD); no `query`; preview and load with allow_connectors \
                 [\"vertica\"]. kind datavirtuality \
                 {server: string (host or host:port; default 35433), database: string (a virtual database)}: \
                 the tables and views of each schema through the Data Virtuality connector (the PostgreSQL \
                 connector's client, simple queries only, the PostgreSQL TLS settings), each `m` \
                 DataVirtuality.Database(server, database) then Source{[Name, Kind=\"Schema\"]}[Data] and \
                 schema{[Name, Kind=\"Table\" or \"View\"]}[Data] (name schema.table), with the credentials of \
                 source.credentials {kind: datavirtuality} (else BICRAFT_DATAVIRTUALITY_USER / _PASSWORD); no \
                 `query`; preview and load with allow_connectors [\"datavirtuality\"]. kind \
                 amazon_redshift {server: string \
                 (<cluster>.<id>.<region>.redshift.amazonaws.com or \
                 <workgroup>.<account>.<region>.redshift-serverless.amazonaws.com, optionally :port; default \
                 5439), database: string}: the same through the PostgreSQL connector (its credentials, \
                 allow_connectors [\"postgresql\"]), always over TLS, each `m` \
                 AmazonRedshift.Database(server, database, [Implementation=\"2.0\"]) then a step named by \
                 the schema, Source{[Name]}[Data], and one named by the table, schema{[Name]}[Data] (name \
                 schema.table); no `query`. kind azure_horizondb {server: string (an Azure HorizonDB \
                 endpoint, <cluster>.rw.<id>.<region>.horizondb.azure.com, optionally :port; default 5432), \
                 database: string}: the same as postgresql (its credentials, allow_connectors \
                 [\"postgresql\"]), always over TLS, each `m` over \
                 AzureHorizonDB.Database(server, database){[Schema, Item]}[Data]; no `query`. kind \
                 singlestore {server: string (host or host:port; default 3306), database: string}: the \
                 database's tables and views through the MySQL connector (its credentials, \
                 allow_connectors [\"mysql\"]), each `m` SingleStoreODBC.Contents(server, database) then \
                 Source{[Name, Kind=\"Table\" or \"View\"]}[Data] (name table); no `query`. kind db2 \
                 {server: string (host or host:port, the server's TLS \
                 port; default 50000), database: string (1 to 18 letters, digits, _, @, # or $), query?: string}: the \
                 same through the IBM Db2 connector, each `m` a DB2.Database(server, database){[Schema, Item]}[Data] \
                 query (the tables and views of the database's catalog outside its system schemas), with the \
                 credentials of source.credentials {kind: db2} (else BICRAFT_DB2_USER / _PASSWORD); preview and \
                 load with allow_connectors [\"db2\"]. kind informix {server: string (host:port, the Informix \
                 server's DRDA port), database: string, query?: string}: the same through the IBM Informix \
                 connector (the Db2 connector's DRDA client), each `m` an Informix.Database(server, \
                 database){[Schema, Item]}[Data] query (the tables and views of systables past the system \
                 catalog; Schema is the owner), with the credentials of source.credentials {kind: informix} \
                 (else BICRAFT_INFORMIX_USER / _PASSWORD); preview and load with allow_connectors \
                 [\"informix\"]. kind saphana {server: string (host:port; default port \
                 30015), query?: string; no database}: the same through the SAP HANA connector, each `m` a \
                 SapHana.Database(server, [Implementation=\"2.0\"]){[Schema, Item]}[Data] query (the tables and \
                 views outside SAP HANA's own schemas), with the credentials of source.credentials {kind: \
                 saphana} (else BICRAFT_SAPHANA_USER / _PASSWORD); preview and load with allow_connectors \
                 [\"saphana\"]. kind oracle {server: string (host, host:port/service_name or \
                 tcps://host:port/service_name; default port 1521), query?: string; no database}: the same through \
                 the Oracle connector, each `m` an Oracle.Database(server){[Schema, Item]}[Data] query (the tables \
                 and views outside the schemas Oracle maintains), with the credentials of source.credentials \
                 {kind: oracle} (else BICRAFT_ORACLE_USER / _PASSWORD); preview and load with allow_connectors \
                 [\"oracle\"]. kind clickhouse {server: string (host or host:port), \
                 port?: int (default: the server text's, else 8443), database?: string}: the tables and views of each database (of \
                 `database` alone when given; name database.table) through the ClickHouse connector (its HTTP \
                 interface, HTTPS unless BICRAFT_CLICKHOUSE_ENCRYPT=0), each `m` ClickHouse.Database(server, \
                 port[, database]) then Source{[Name, Kind=\"Database\"]}[Data] and db{[Name, Kind=\"Table\" or \
                 \"View\"]}[Data], with the credentials of source.credentials {kind: clickhouse} (else \
                 BICRAFT_CLICKHOUSE_USER / _PASSWORD); preview and load with allow_connectors \
                 [\"clickhouse\"]. kind kusto {server: string (an Azure Data Explorer cluster: its URL or \
                 host), database?: string}: the databases, then each database's tables (of `database` alone when \
                 given; name database.table), through the Azure Data Explorer connector (its REST API, HTTPS \
                 unless BICRAFT_KUSTO_ENCRYPT=0), each `m` AzureDataExplorer.Databases(cluster) or \
                 AzureDataExplorer.Contents(cluster, database) navigated by Name, with the access token of \
                 source.sign_in or source.credentials {kind: kusto} (else BICRAFT_KUSTO_TOKEN); preview and \
                 load with allow_connectors [\"kusto\"]; kind kql_database {server: string (its query URI), database: string}: \
                 the tables of a KQL database of Fabric, each `m` AzureDataExplorer.KqlDatabase(server, database) navigated \
                 by Name, signed in as kind kusto. kind cosmosdb {url: string (an Azure Cosmos DB account's \
                 endpoint, https://<account>.documents.azure.com:443/), database?: string}: the databases, then each \
                 database's collections (of `database` alone when given; name database.collection), through the \
                 Azure Cosmos DB connector (its REST API, HTTPS unless BICRAFT_COSMOSDB_ENCRYPT=0), each `m` \
                 DocumentDB.Contents(url, database, collection) (one Document record per document), with the key of \
                 source.credentials {kind: cosmosdb} (else BICRAFT_COSMOSDB_KEY); preview and load with \
                 allow_connectors [\"cosmosdb\"]. kind fabric_warehouse or fabric_lakehouse {workspace?: string (a workspace id), database?: string (the id of a warehouse or lakehouse of it)}: without them the workspaces the account reaches, then a workspace's warehouses or lakehouses, each entry with a `navigate` that lists what it holds, then the item's tables and views, each `m` Fabric.Warehouse() or Lakehouse.Contents() {[workspaceId]}[Data]{[warehouseId or lakehouseId]}[Data]{[Schema, Item]}[Data]; kind fabric_sql {workspace: string, database: string (a workspace id and a SQL database id of the Fabric REST API)}: the tables and views of that SQL database in Fabric, each `m` FabricSql.Contents(){[workspaceId]}[Data]{[sqlDatabaseId]}[Data]{[Schema, Item]}[Data]; kind fabric_sql_analytics {workspace: string (a workspace id), database: string (an item's name), artifact_type: string (Lakehouse or Warehouse)}: the tables and views of that item's SQL analytics endpoint, each `m` OneLake.SqlAnalytics(workspace, database, artifact_type){[Schema, Item]}[Data]; both signed in as the Warehouse entry (source.sign_in {kind: sqlserver} for servers api.fabric.microsoft.com and fabric.microsoft.com); preview and load with allow_connectors [\"sqlserver\"]. kind synapse_workspace {workspace?: string, pool?: string (a SQL pool, Built-in for the serverless one), database?: string (a database of the pool; a dedicated pool's is the pool, the default)}: one level of an Azure Synapse Analytics workspace (docs/formats/synapse-workspace.md): without workspace its workspaces, with a workspace alone its pools (each with its status; a dedicated pool not Online with an error naming it), with Built-in and no database its databases, each such entry with no `m` and a `navigate` (the parameters that list what it holds); else the tables and views of that database, each `m` Synapse.Contents(){[Name=workspace]}[Data]{[Name=pool]}[Data]{[Name=database]}[Data]{[Schema, Item]}[Data]; the workspaces and pools are listed on Azure Resource Manager with the Azure Resource Graph token (source.sign_in {kind: resourcegraph}), the pool read over TDS with a Microsoft Entra sign-in to the endpoint or to sql.azuresynapse.net (source.sign_in {kind: sqlserver}); preview and load with allow_connectors [\"synapse\"]. kind onelake {path: string (a OneLake path /<workspace>/<item>[/<folder>...], the item an id or a name with its type such as Orders.Lakehouse), delimiter?, detect_types?}: the files under that folder, as a folder's (its file list and its CSV files appended), each `m` over OneLake.Contents(path), through the Azure Storage connector with a Microsoft Entra token for the account onelake (source.sign_in {kind: azurestorage, account: onelake}); preview and load with allow_connectors [\"azurestorage\"]. kind cosmosdb_v2 {url: string (an Azure Cosmos DB account's endpoint)}: the containers of each database (name database.container) through the Azure Cosmos DB v2 connector, each `m` CosmosDB.Contents(url) then {[Name, Kind=\"Database\"]}[Data] and {[Name, Kind=\"Table\"]}[Data]: one column per property holding text, numbers or logicals in the container's first 1000 documents (objects and arrays left out), with the key of source.credentials {kind: cosmosdb}; preview and load with allow_connectors [\"cosmosdb\"]. kind amazons3 {url?: string (a bucket or a folder, \
                 https://<bucket>.s3.<region>.amazonaws.com/<folder>/ or https://s3.<region>.amazonaws.com/<bucket>/<folder>/)}: \
                 without url, the buckets of the access key, each `m` AmazonS3.Storage(){[Name=...]}[Data]; with url, the \
                 bucket or folder as one item, `m` AmazonS3.Storage(url) (a folder table: Content, Name, Extension, the \
                 dates, Attributes, Folder Path; folders first), through the Amazon S3 connector (SigV4-signed REST, HTTPS \
                 unless BICRAFT_AMAZON_S3_ENCRYPT=0), with the access key of source.credentials {kind: amazons3} (else \
                 BICRAFT_AMAZON_S3_ACCESS_KEY_ID / BICRAFT_AMAZON_S3_SECRET_ACCESS_KEY); preview and load with \
                 allow_connectors [\"amazons3\"]. kind amazonathena {dsn: string (an ODBC data source \
                 of the Amazon Athena ODBC driver: AwsRegion, Workgroup, S3OutputLocation, AuthenticationType=IAM \
                 Credentials, UID, PWD; read from the registry's ODBC.INI on Windows, odbc.ini elsewhere, or \
                 BICRAFT_AMAZON_ATHENA_ODBC_INI)}: the tables and views of each database of each data catalog \
                 (name catalog.database.table), each `m` AmazonAthena.Databases(dsn) then \
                 {[Name, Kind=\"Database\"]}[Data], {[Name, Kind=\"Schema\"]}[Data] and {[Name, Kind=\"Table\" or \
                 \"View\"]}[Data], through the Amazon Athena connector (Athena's API, SigV4-signed, HTTPS unless \
                 BICRAFT_AMAZON_ATHENA_ENCRYPT=0), with the access key of source.credentials {kind: amazonathena} (else \
                 BICRAFT_AMAZON_ATHENA_ACCESS_KEY_ID / BICRAFT_AMAZON_ATHENA_SECRET_ACCESS_KEY, else the DSN's); \
                 preview and load with allow_connectors [\"amazonathena\"]. kind deltasharing {url: string (a Delta Sharing server's URL, the endpoint of the provider's profile file), share?: string}: the tables of each schema of each share (of `share` alone), named share.schema.table, each `m` DeltaSharing.Contents(url) then {[Name, Kind=\"Share\"]}[Data], {[Name, Kind=\"Schema\"]}[Data] and {[Name, Kind=\"Table\"]}[Data], through the Delta Sharing connector (its REST protocol, HTTPS unless BICRAFT_DELTA_SHARING_ENCRYPT=0; a table's Parquet files read from their pre-signed URLs), with the bearer token of source.credentials {kind: deltasharing} (else BICRAFT_DELTA_SHARING_TOKEN or the profile file BICRAFT_DELTA_SHARING_PROFILE); preview and load with allow_connectors [\"deltasharing\"]. kind fhir {url: string (a FHIR server's base URL), search_query?: string (Learn's Query: <ResourceType>?<parameters>, relative to the URL, e.g. Patient?gender=female)}: the resource types its CapabilityStatement (GET [base]/metadata) says it searches (the searched type alone with search_query), each `m` Fhir.Contents(url, search_query or null) then Source{[Name=\"<Type>\"]}[Data]; a type's table reads every page of its search through the Bundles' next links (on the server's URL only), each resource one row, its top-level elements as columns (records, lists, arrays of elements as nested tables) and <referenceId>, through the FHIR connector (HTTPS unless BICRAFT_FHIR_ENCRYPT=0), anonymously or with the organizational account token of source.credentials {kind: fhir}, else of source.sign_in {kind: fhir, url}; preview and load with allow_connectors [\"fhir\"]. kind resourcegraph {query: string (a Resource Graph query, \
                 `Resources | project name, type`), scope?: Tenant (the default without ids) | Subscription | \
                 Management group, subscriptions?: string (comma-separated subscription ids, the Subscription \
                 scope), management_groups?: string (comma-separated management group ids, the Management group \
                 scope), result_truncated?: bool (default true: the first 1000 records, as Desktop's connector; \
                 false: every page)}: the query run once through the Azure Resource Graph connector (Resource \
                 Graph's REST API on Azure Resource Manager, HTTPS unless BICRAFT_RESOURCE_GRAPH_ENCRYPT=0), one \
                 item `Query` with its `columns`, its `m` AzureResourceGraph.Query(query, scope, subscriptions, \
                 management groups, [resultTruncated = false]), with the token of source.sign_in or \
                 source.credentials {kind: resourcegraph} (else BICRAFT_RESOURCE_GRAPH_TOKEN); preview and load \
                 with allow_connectors [\"resourcegraph\"]. kind costmanagement {scope: Enrollment Number | \
                 Manually Input Scope (Billing Profile Id is refused: its REST path also names the billing \
                 account), scope_value: string (an enrollment number, or \
                 /providers/Microsoft.Billing/billingAccounts/{id}[/billingProfiles/{id}]), months: number (0 to \
                 120: the current month and the ones before it; 0 reads start_date and end_date), start_date?, \
                 end_date?: YYYY-MM-DD}: the Azure Cost Management tables Learn lists for the scope's level \
                 (billing account or billing profile) whose REST call is documented, each `m` \
                 AzureCostManagement.Tables(scope, value, months[, [startDate, endDate]]){[Key=…]}[Data] with \
                 its `key` and `columns`; nothing is read (docs/formats/cost-management.md). The tables read \
                 Microsoft.Consumption's lists on Azure Resource Manager with the Azure Resource Graph token \
                 (source.sign_in or source.credentials {kind: resourcegraph}); preview and load with \
                 allow_connectors [\"costmanagement\"]. kind activedirectory {domain: string (the forest root \
                 domain, contoso.com, or host:port; LDAPS on port 636 unless BICRAFT_ACTIVEDIRECTORY_SECURITY=starttls)}: \
                 each domain of the forest (from its partitions), then the domain's object categories (from the \
                 schema; name domain.category), through the Active Directory connector, each `m` \
                 ActiveDirectory.Domains(domain){[Name = d]}[Data]{[Name = category]}[Data] (distinguishedName, \
                 objectClass and an Attributes record per object), with the user name and password of \
                 source.credentials {kind: activedirectory} (else BICRAFT_ACTIVEDIRECTORY_USER / _PASSWORD), sent only \
                 over TLS; preview and load with allow_connectors [\"activedirectory\"]. kind exasol {server: string (host, host list or range, :port; default port \
                 8563; host/FINGERPRINT pins the certificate), encrypted?: bool (default true)}: the \
                 schemas, then each schema's tables and views, through the Exasol connector, each `m` an \
                 Exasol.Database(server, \"Yes\" | \"No\") query navigated by Name and Kind (Schema, then \
                 Table or View), with the credentials of source.credentials {kind: exasol} (else BICRAFT_EXASOL_USER / _PASSWORD); \
                 preview and load with allow_connectors [\"exasol\"]. kind netezza {server: string (host[:port]; \
                 default port 5480), database: string}: the tables and views of an IBM Netezza database, flat \
                 (name SCHEMA.ITEM), through the IBM Netezza connector, each `m` a Netezza.Database(server, \
                 database) query navigated by Schema and Item, with the credentials of source.credentials {kind: \
                 netezza} (else BICRAFT_NETEZZA_USER / _PASSWORD); preview and load with allow_connectors \
                 [\"netezza\"]. kind azurestorage {account: string (an Azure Storage account: its name or Blob URL), container?: string, service?: blob (default) | hdinsight | table} or {url: string (a Data Lake folder, https://<account>.dfs.core.windows.net/<filesystem>[/<folder>])}: through the Azure Blob Storage and Data Lake Storage Gen2 connector, an account's containers (kind Folder, each `m` AzureStorage.Blobs(account){[Name]}[Data] with its loadable columns; HdInsight.Containers(account) for service hdinsight, Azure HDInsight (HDFS)); with `container`, or for a Data Lake `url`, the files as a folder's (kind Folder: the file list's loadable columns; kind Combined: its CSV files appended; HdInsight.Files(account, container) for service hdinsight); service table {account}: the account's tables (Azure Table Storage; kind Table, each `m` AzureStorage.Tables(account){[Name]}[Data]: PartitionKey, RowKey, Timestamp and Content, a record of the other properties), with the credential of source.credentials or source.sign_in {kind: azurestorage} (else BICRAFT_AZURE_STORAGE_KEY / _TOKEN); preview and load with allow_connectors [\"azurestorage\"]. kind bigquery {project?: string (one project \
                 alone), billing_project?: string}: the tables and views of each dataset of each project the \
                 token lists (name project.dataset.table) through the Google BigQuery connector (the BigQuery \
                 REST API v2), each `m` GoogleBigQuery.Database([BillingProject]?) then Source{[Name]}[Data], \
                 project{[Name, Kind=\"Schema\"]}[Data] and dataset{[Name, Kind=\"Table\" or \"View\"]}[Data], \
                 with the token of source.credentials {kind: bigquery} (else BICRAFT_BIGQUERY_TOKEN); preview \
                 and load with allow_connectors [\"bigquery\"]. kind bigquery_entra {billing_project: string, \
                 project?: string, audience?: string (the Google workforce pool provider's audience, \
                 //iam.googleapis.com/...; default powerquery-<tenant id>/providers/azuread), use_storage_api?: bool, \
                 connection_timeout?: int, command_timeout?: int (seconds, 1 to 86400; Learn's advanced options)}: \
                 the same, each `m` GoogleBigQueryAad.Database(billing_project[, [BYOID_AudienceUri, UseStorageApi, \
                 ConnectionTimeout, CommandTimeout]]) (Google BigQuery signed in \
                 with Microsoft Entra ID: the Entra token of source.credentials {kind: bigquery, server: \
                 GoogleBigQueryAad} or source.sign_in {kind: bigquery, scope}, exchanged for a Google token at \
                 Google's Security Token Service); preview and load with allow_connectors [\"bigquery\"]. kind salesforce {url?: string (the login URL: \
                 https://login.salesforce.com by default, https://test.salesforce.com for a sandbox, or a My Domain \
                 URL), reports?: bool (default false: Salesforce Objects; true: Salesforce Reports), api_version?: \
                 string (default 29.0, as Learn documents)}: the org's queryable objects by API name, or its \
                 reports by name, through the Salesforce connector (Salesforce's REST API), each `m` \
                 Salesforce.Data(url[, [ApiVersion]]) or Salesforce.Reports(…) then Source{[Name]}[Data], with \
                 the access token of source.sign_in or source.credentials {kind: salesforce} (else \
                 BICRAFT_SALESFORCE_TOKEN); preview and load with allow_connectors [\"salesforce\"]. kind starburst {server: string (host or \
                 host:port), port?: int (default: the server text's, else 443), catalog?: string}: the tables \
                 and views of each schema of each catalog (of `catalog` alone when given; name \
                 catalog.schema.table) through the Starburst connector (Trino's HTTP client protocol, HTTPS \
                 unless BICRAFT_STARBURST_ENCRYPT=0), each `m` StarburstPresto.Contents(host, port[, \
                 [Catalog]]) navigated by Name and Kind (Database for the catalog, Schema, then Table or View), \
                 with the credentials of source.credentials {kind: starburst} (else BICRAFT_STARBURST_USER / \
                 _PASSWORD); preview and load with allow_connectors [\"starburst\"]. kind starburst_entra: the same \
                 parameters, each `m` StarburstAad.Contents(host, port[, [Catalog]]) (Starburst secured by \
                 Microsoft Entra ID), signed in with the host's access token (source.credentials {kind: \
                 starburst, authentication: token}, else source.sign_in {kind: starburst}), else its user name \
                 and password. kind opensearch {server: string (a host, or a URL whose host is kept), port?: int \
                 (default 9200), use_ssl?: bool (default true)}: the cluster's indexes, one flat list (Kind Table), \
                 through the OpenSearch connector (the SQL plugin's REST API, JDBC answers paged with cursors), \
                 each `m` OpenSearchProject.Contents(server, port, use_ssl){[Name, Kind=\"Table\"]}[Data]; signed \
                 in with the credential of source.credentials {kind: opensearch} (anonymous, basic or aws_sigv4; \
                 else BICRAFT_OPENSEARCH_*, else anonymous); preview and load with allow_connectors \
                 [\"opensearch\"]. kind amazon_opensearch: the same parameters (port default 443), each `m` \
                 AmazonOpenSearchService.Contents(server, port, use_ssl). kind elasticsearch {url: string \
                 (https://host[:port] or http://…, an optional path every request goes under), key_column?: string \
                 (Learn's keyColumnName: the column, first, that holds each document's identifier, read through the \
                 search API; empty: none)}: the cluster's indexes, one flat list (Kind Table), \
                 through the Elasticsearch connector (the SQL REST API, JSON answers paged with cursors), each \
                 `m` ElasticSearch.Database(url) (ElasticSearch.Database(url, key_column) with a key column){[Name, Kind=\"Table\"]}[Data]; signed in with the credential \
                 of source.credentials {kind: elasticsearch} (anonymous or basic; else \
                 BICRAFT_ELASTICSEARCH_USER / _PASSWORD, else anonymous); preview and load with \
                 allow_connectors [\"elasticsearch\"]. kind atscale {server: string (the https:// URL \
                 of AtScale's XMLA endpoint, https://<host>:10502/xmla/<organization>)}: the cubes and perspectives of \
                 each catalog (an AtScale project), named catalog.view, Kind Cube or Perspective, each `m` \
                 AtScale.Cubes(server){[Name, Kind=\"Database\"]}[Data]{[Id]}[Data]{[Id]}[Data], an `error` \
                 (a cube loads once Cube.Transform adds its dimensions and measures) and its `view` {database, \
                 cube, view}; signed in with the \
                 credential of source.credentials {kind: atscale}; preview and load with allow_connectors \
                 [\"atscale\"]. kind analysisservices {server: string (the https:// URL of msmdpump.dll), \
                 database?: string (one database; default every database)}: the cubes and perspectives of each \
                 database, named database.view, Kind Cube or Perspective, each `m` \
                 AnalysisServices.Databases(server){[Name, Kind=\"Database\"]}[Data]{[Id]}[Data]{[Id]}[Data] \
                 (AnalysisServices.Database(server, database){[Id]}[Data]{[Id]}[Data] with a database), an \
                 `error` (a cube loads once Cube.Transform adds its dimensions and measures) and its `view`; \
                 signed in with the \
                 credential of source.credentials {kind: analysisservices} or source.sign_in {kind: \
                 analysisservices}; preview and load with allow_connectors [\"analysisservices\"]. Both kinds \
                 also take view?: {database: string (the database or AtScale catalog), cube: string, view?: string \
                 (the cube itself by default, or one of its perspectives)} and fields?: [string] (with view: the \
                 unique names of levels and measures, at most 256), answering one cube's view instead of the \
                 list: {kind, server, view {database, cube, view, kind}, dimensions [{name, caption, hierarchies \
                 [{name, caption, levels [{name, caption}]}]}], measures [{name, caption, folder}], fields, m, \
                 error, allow_connectors}, its `m` the view's query then #\"Added Items\" = \
                 Cube.Transform(view, {{Cube.AddAndExpandDimensionColumn, dimension, {levels}, \
                 {\"Dimension.Level\" names}}, {Cube.AddMeasureColumn, caption, measure}…}) in the cube's order \
                 (no field: the view alone, with its `error`); two levels of one hierarchy are written and refused \
                 when the query runs. kind spark {server: string (host:port, default port 10000; for protocol http a \
                 URL http[s]://host[:port][/path], default path /cliservice), protocol?: standard (default) | \
                 http, hierarchical?: bool (false when left out)}: the tables and views (name schema.table, the table alone in default) through the Spark \
                 connector, each `m` an ApacheSpark.Tables(server, 0 | 2, [BatchSize=null, \
                 HierarchicalNavigation=null, Implementation=null]){[Schema, Item]}[Data] query, as Desktop writes it; \
                 with hierarchical, Desktop's view by database (name database.table): HierarchicalNavigation=true \
                 and {[Name, Kind=\"Schema\"]}[Data]{[Name, Kind]}[Data] steps; with the credentials of source.credentials {kind: spark} (else BICRAFT_SPARK_USER / \
                 _PASSWORD); preview and load with allow_connectors [\"spark\"]. kind impala {server: string \
                 (host:port, default port 21050)}: the tables and views of each database (name database.table) \
                 through the Impala connector, each `m` an Impala.Database(server, [Implementation=null, \
                 ConnectionTimeout=null, CommandTimeout=null]) {[Name, Kind=\"Schema\"]}[Data]{[Name, Kind]}[Data] \
                 query, as Desktop writes it, with the credentials of \
                 source.credentials {kind: impala} (else BICRAFT_IMPALA_USER / _PASSWORD); preview and load with \
                 allow_connectors [\"impala\"]. kind hivellap {server: string (host:port, default port 10500; for \
                 protocol http a URL http[s]://host[:port][/path], default port 10501 and path /cliservice), \
                 database: string, protocol?: standard (default) | http}: the tables and views of that database \
                 through the Hive LLAP connector, each `m` an ApacheHiveLLAP.Database(server, database, \
                 HiveProtocol.Standard | HiveProtocol.HTTP) \
                 {[Name, Kind]}[Data] query (the Thrift transport constants, 1 and 2), with the credentials of \
                 source.credentials {kind: hivellap} (else BICRAFT_HIVELLAP_USER / _PASSWORD); preview and load \
                 with allow_connectors [\"hivellap\"]. kind azurehivellap {server: string (an Azure HDInsight \
                 cluster host or URL; HTTPS, default port 443 and path /hive2), database: string}: the same \
                 through AzureHiveLLAP.Database(server, database) (kind azurehivellap, \
                 BICRAFT_AZUREHIVELLAP_USER / _PASSWORD, allow_connectors [\"azurehivellap\"]). kind snowflake {server: string (the account host, \
                 <account>.snowflakecomputing.com), warehouse: string, role?: string, database?: string \
                 (only that database; default every one)}: the tables and views (kind Table, View; name \
                 database.schema.table; INFORMATION_SCHEMA left out) through the Snowflake connector, each \
                 `m` the navigation query Desktop writes: Snowflake.Databases(server, warehouse, [Role, \
                 Implementation=\"2.0\"]) then {[Name, Kind=\"Database\"]}[Data], {[Name, \
                 Kind=\"Schema\"]}[Data] and {[Name, Kind=\"Table\" or \"View\"]}[Data] steps, with the \
                 token of source.credentials {kind: snowflake} (else BICRAFT_SNOWFLAKE_TOKEN / _FILE); at \
                 most 200 listings (truncated says when it stopped); preview and load with \
                 allow_connectors [\"snowflake\"]. Returns {kind, server, warehouse, role?, database?, items, \
                 truncated, allow_connectors}. kind databricks {server: string (the workspace host), \
                 http_path: string (/sql/1.0/warehouses/<id>), database?: string (only that catalog)}: the \
                 same over the catalogs, schemas and tables through the Databricks connector, each `m` a \
                 DatabricksMultiCloud.Catalogs(server, http_path, [Catalog=null, Database=null, \
                 EnableAutomaticProxyDiscovery=null]) navigation query (Databricks.Catalogs for an \
                 *.azuredatabricks.net host), with the token of source.credentials {kind: databricks} (else \
                 BICRAFT_DATABRICKS_TOKEN); allow_connectors [\"databricks\"]. Returns {kind, server, \
                 http_path, database?, items, truncated, allow_connectors}. kind web {url: string (http or \
                 https), delimiter?, encoding?, culture?, detect_types?}: the resource read once through the Web connector (with the credential \
                 source.credentials {kind: web} holds for the URL, else anonymously): a JSON \
                 document lists as a JSON file does (Json.Document(Web.Contents(url))), other text as a \
                 text file (Csv.Document(Web.Contents(url), …)); an HTML page as its tables that have rows (kind Table, named by caption, else Table n: Web.Page(Web.Contents(url)){n}[Data]); a ZIP archive as kind zip lists one (its items' queries over Web.Contents(url)), a file compressed with gzip as the one in it; an XML document is refused. kind odata \
                 {url: string (a service root, or an entity set)}: the service's entity sets (kind Table) \
                 through the OData connector, each `m` an OData.Feed(url, null, [Implementation=\"2.0\"])\
                 {[Name, Signature=\"table\"]}[Data] query. kind sharepoint_folder {url: string (a site's \
                 root address)}: the site's files through the SharePoint connector, as a folder's (kind \
                 Folder: SharePoint.Files(url, [ApiVersion = 15]) with its loadable columns; kind Combined: \
                 its CSV files appended; then the items of its first ZIP archives, as kind zip lists them). kind sharepoint_list {url}: the site's lists (kind Table, named by \
                 title), each `m` a SharePoint.Tables(url, [Implementation = \"2.0\", ViewMode = \"All\"])\
                 {[Id = …]}[Items] query. kind hdfs {url: string (a Hadoop name node's WebHDFS address and a \
                 folder, http[s]://host:port/folder)}: the folder's files and its subfolders' through the \
                 HDFS connector, as a folder's (kind Folder: Hdfs.Files(url) with its loadable columns; kind \
                 Combined: its CSV files appended), anonymously or with the credential source.credentials \
                 {kind: web} holds for the URL. kind googlesheets {url: string (a \
                 Google Sheets spreadsheet, https://docs.google.com/spreadsheets/d/<id>/…; other URLs are refused)}: \
                 the spreadsheet's sheets through the Google Sheets connector (exported as a workbook by the \
                 Google Drive API, at most 10 MB), listed as an Excel workbook's are (kind Sheet), each `m` \
                 GoogleSheets.Contents(url){[Item, Kind=\"Sheet\"]}[Data] with its headers promoted and types \
                 detected, with the token of source.credentials {kind: googlesheets} (else \
                 BICRAFT_GOOGLE_SHEETS_TOKEN). These open network connections to the URL, so \
                 they are refused to readers and in server mode unless the server allows network access; \
                 preview and load with allow_connectors [\"web\"], [\"odata\"], [\"sharepoint\"], [\"hdfs\"] or \
                 [\"googlesheets\"]. Returns {kind, url, items, truncated, allow_connectors}. kind odbc \
                 {connection_string: string (driver={…};server=…;database=…, without a user name or \
                 password), query?: string (a SQL statement)}: the tables and views of the database a \
                 connection string reaches through a driver BIcraft stands in for (Microsoft's ODBC \
                 drivers for SQL Server, psqlODBC, MySQL Connector/ODBC, MariaDB's, Snowflake's, \
                 ClickHouse's, the Databricks and Spark drivers, IBM's Db2 and Informix drivers, the \
                 Impala and Hive drivers, Exasol's, Vertica's, SAP HANA's: docs/formats/odbc.md), listed \
                 by that connector, each `m` an Odbc.DataSource(connection_string){[Schema, Item]}[Data] \
                 query, or one {[Name, Kind]}[Data] step per level where the connector's node is a tree, \
                 the item named by its path (with `query`: one item \
                 Query1, Odbc.Query(connection_string, query)), with that connector's credentials \
                 (source.credentials with the returned `credentials` {kind, server}); a DSN, another \
                 driver, a credential in the string or a SQLite or DuckDB file (kind sqlite, duckdb) is refused; preview \
                 and load with allow_connectors [kind]. Returns {kind, connection_string, credentials, \
                 database, items, truncated, allow_connectors}. kind python | r {script: string, \
                 allow_connectors: [\"python\"] or [\"r\"] (required: the script runs in the user's own \
                 interpreter, docs/formats/scripts.md)}: the data frames the script leaves (kind Table), each \
                 `m` Python.Execute(script) or R.Execute(script) then Source{[Name=name]}[Value]; refused \
                 without that allowance, to readers and in server mode; preview and load with the same \
                 allow_connectors. Returns {kind, items, truncated, allow_connectors}. kind oledb {connection_string: string \
                 (Provider=…;Data Source=…;Initial Catalog=…, without a user name or password), query?: \
                 string (a SQL statement)}: the same through an OLE DB provider BIcraft stands in for \
                 (MSOLEDBSQL, SQLOLEDB and SQLNCLI as the SQL Server connector, MSDASQL as the ODBC \
                 mapping: docs/formats/oledb.md), each `m` an OleDb.DataSource(connection_string) query \
                 (a SQL Server database's schemas, then their tables) or OleDb.Query; another provider, \
                 a credential, an Access file (kind access) or an Analysis Services endpoint is \
                 refused; same answer with kind oledb. kind googleanalytics {property?: string (a Google Analytics 4 property number), dimensions?: [string], measures?: [string] (API names, as the property's fields list them)}: through the Google Analytics connector (Google's Analytics Admin and Data APIs) with the token of source.credentials {kind: googleanalytics} (else BICRAFT_GOOGLE_ANALYTICS_TOKEN); without `property`, the properties of every account the token reaches (kind Cube, each with its `account`, `property` and an `error` saying to choose its fields); with it, `fields` (the property's dimensions and measures: {id, name, folder, kind: Dimension | Measure, type?}) and as items one query per field (a one-column report), or with `dimensions` or `measures` the one query of that view (kind Table: GoogleAnalytics.Accounts([Implementation=\"2.0\"]), the account and property by Id, then Cube.Transform with Cube.AddAndExpandDimensionColumn and Cube.AddMeasureColumn); preview and load with allow_connectors [\"googleanalytics\"]. Returns {kind, server (GoogleAnalytics), items, truncated, allow_connectors, property?, account?, fields?}. kind smartsheet {region?: US | EU (default US), within?: [string] (the ids from the root to a workspace or folder, as an item's `within` gives them; sheets or reports first for the root's two folders)}: through the Smartsheet connector (Smartsheet's REST API, the region's host) with the token of source.credentials {kind: smartsheet} (else BICRAFT_SMARTSHEET_TOKEN); without `within`, the workspaces (kind Workspace, each with its `within`) then every sheet (Sheets › name) and every report (Reports › name); with it, that workspace's or folder's folders, sheets and reports; a sheet or report has its `m` (SmartsheetGlobal.Contents(region), then each level by Id: docs/formats/smartsheet.md); preview and load with allow_connectors [\"smartsheet\"]. Returns {kind, server (Smartsheet), region, within, items, truncated, allow_connectors}. kind pbids (the default for a .pbids \
                 path) {path, connection?: number (1-based, default 1)}: the Navigator of the data \
                 source file's connection, as opening it in Desktop leads to: a local file or folder \
                 (a relative path from the .pbids file's folder) is listed as above, with `pbids`: \
                 {path, connection, connections: [{connection, protocol, navigate?, network?, \
                 reason?}], protocol}; a database or a URL is not contacted: the answer is {kind: \
                 pbids, path, pbids, navigate (the source.navigate params that list it), items: [], \
                 truncated, connect}; a protocol without a Navigator (analysis-services, a server \
                 without a database, another file type) is an error",
        run: |s, p| crate::get_data::source_navigate(s, p),
        server: ServerPolicy::paths(&[PathParam::one("path"), PathParam::clearable("data_root")])
            .read_only_unless(&["server", "url", "connection_string", "script"]),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Home, "Data", "Get data", "table"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("path", K::Path),
            P::opt(
                "kind",
                K::Enum(&[
                    "excel",
                    "csv",
                    "json",
                    "xml",
                    "parquet",
                    "access",
                    "sqlite",
                    "duckdb",
                    "pdf",
                    "html",
                    "zip",
                    "folder",
                    "sqlserver",
                    "postgresql",
                    "mysql",
                    "mariadb",
                    "vertica",
                    "datavirtuality",
                    "azure_postgresql",
                    "azure_mysql",
                    "dataverse",
                    "amazon_redshift",
                    "azure_horizondb",
                    "singlestore",
                    "db2",
                    "informix",
                    "saphana",
                    "clickhouse",
                    "kusto",
                    "azurestorage",
                    "cosmosdb",
                    "resourcegraph",
                    "costmanagement",
                    "synapse_workspace",
                    "activedirectory",
                    "amazons3",
                    "amazonathena",
                    "deltasharing",
                    "fhir",
                    "exasol",
                    "netezza",
                    "oracle",
                    "bigquery",
                    "bigquery_entra",
                    "salesforce",
                    "starburst",
                    "opensearch",
                    "amazon_opensearch",
                    "elasticsearch",
                    "analysisservices",
                    "atscale",
                    "spark",
                    "impala",
                    "hivellap",
                    "azurehivellap",
                    "snowflake",
                    "databricks",
                    "web",
                    "odata",
                    "sharepoint_folder",
                    "sharepoint_list",
                    "hdfs",
                    "googlesheets",
                    "odbc",
                    "oledb",
                    "googleanalytics",
                    "smartsheet",
                    "python",
                    "r",
                    "pbids",
                ]),
            ),
            P::opt("delimiter", K::Text),
            P::opt("encoding", K::Text),
            P::opt("pages", K::Text),
            P::opt("culture", K::Text),
            P::opt("data_root", K::Path),
            P::flag("detect_types", true),
            P::opt("server", K::Text),
            P::opt("database", K::Text),
            P::opt("query", K::Text),
            P::opt("url", K::Text),
            P::opt("connection", K::Integer),
            P::opt("warehouse", K::Text),
            P::opt("role", K::Text),
            P::opt("http_path", K::Text),
            P::opt("protocol", K::Enum(&["standard", "http"])),
            P::opt("hierarchical", K::Bool),
            P::opt("port", K::Integer),
            P::opt("catalog", K::Text),
            P::opt("dsn", K::Text),
            // Exasol's encryption (other kinds refuse it; the form sends a flag only when set)
            P::flag("encrypted", true),
            // OpenSearch: UseSSL (other kinds refuse it; the form sends a flag only when set)
            P::flag("use_ssl", true),
            P::opt("project", K::Text),
            P::opt("billing_project", K::Text),
            // Google BigQuery (Microsoft Entra ID): the workforce pool provider's audience and the
            // advanced options (the Storage API, the timeouts in seconds)
            P::opt("audience", K::Text),
            P::opt("use_storage_api", K::Bool),
            P::opt("connection_timeout", K::Integer),
            P::opt("command_timeout", K::Integer),
            P::opt("account", K::Text),
            P::opt("container", K::Text),
            P::opt("service", K::Enum(&["blob", "table", "hdinsight"])),
            // Salesforce: the org's reports rather than its objects, and the API version
            P::flag("reports", false),
            P::opt("api_version", K::Text),
            // ODBC, OLE DB: the connection string (its non-credential properties)
            P::opt("connection_string", K::Text),
            // Azure Resource Graph: the scope, its ids, and whether only the first 1000 records load
            // (Azure Cost Management's scopes too)
            P::opt(
                "scope",
                K::Enum(&[
                    "Tenant",
                    "Subscription",
                    "Management group",
                    "Enrollment Number",
                    "Manually Input Scope",
                    "Billing Profile Id",
                ]),
            ),
            P::opt("subscriptions", K::Text),
            P::opt("management_groups", K::Text),
            P::flag("result_truncated", true),
            // Azure Synapse Analytics workspace: the workspace and its SQL pool (`database` above)
            P::opt("workspace", K::Text),
            P::opt("pool", K::Text),
            // Azure Cost Management: the scope's value, the months, or the dates when months is 0
            P::opt("scope_value", K::Text),
            P::opt("months", K::Integer),
            P::opt("start_date", K::Text),
            P::opt("end_date", K::Text),
            // Google Analytics: a property and the API names of its view's fields
            P::opt("property", K::Text),
            P::opt("dimensions", K::List),
            P::opt("measures", K::List),
            // Smartsheet: the region, and the ids down to a workspace or folder
            P::opt("region", K::Enum(&["US", "EU"])),
            P::opt("within", K::List),
            // Python and R: the script, run only with its family in allow_connectors
            P::opt("script", K::Text),
            P::opt("allow_connectors", K::List),
            // Active Directory: the forest root domain
            P::opt("domain", K::Text),
            P::opt("share", K::Text),
            P::opt("search_query", K::Text),
            // Elasticsearch: the column of the document identifiers
            P::opt("key_column", K::Text),
        ],
    },
    Command {
        id: "source.credentials",
        label: "Data source credentials: the SQL Server login, PostgreSQL, MySQL, MariaDB, Db2, Informix, SAP HANA, Exasol, Starburst, Spark, Impala, Hive LLAP or Active Directory user, Snowflake, Databricks, Google BigQuery, Google Sheets or Google Analytics token, or web source's credential bicraft uses for a source in this session",
        params: "kind sqlserver (the default otherwise) {server: string (as the queries name it: host, host,port or \
                 host\\instance), user: string (a SQL Server login), password?: string, authentication?: sql \
                 (default) | windows (Windows authentication over NTLM: without `user`, as the signed-in \
                 Windows user, Windows only; with `user` (DOMAIN\\user or user@domain) and `password`, that \
                 account, on any OS), clear?: bool (forget the server's credentials)}; an organizational \
                 account (Microsoft Entra ID) signs in with source.sign_in: for the SQL Server connector (allow_connectors \
                 [\"sqlserver\"]); without credentials here it reads BICRAFT_SQLSERVER_USER and \
                 BICRAFT_SQLSERVER_PASSWORD. Returns {kind, server (normalized), authentication, stored, cleared?}. kind postgresql \
                 {server: string (host or host:port), user: string (a PostgreSQL user), password?: string, \
                 authentication?: database (the only one), clear?: bool}: for the PostgreSQL connector \
                 (allow_connectors [\"postgresql\"]); without credentials here it reads \
                 BICRAFT_POSTGRESQL_USER and BICRAFT_POSTGRESQL_PASSWORD. Returns {kind, server (normalized \
                 host:port), authentication, stored, cleared?}. kind mysql {server: string (host or \
                 host:port), user: string (a MySQL user), password?: string, authentication?: database (the \
                 only one), clear?: bool}: for the MySQL connector (allow_connectors [\"mysql\"]); without \
                 credentials here it reads BICRAFT_MYSQL_USER and BICRAFT_MYSQL_PASSWORD. Returns {kind, server \
                 (normalized host:port), authentication, stored, cleared?}. kind mariadb {server: string (host, \
                 host:port; a ;database is left out), user, password?, authentication?: database, clear?}: the \
                 same for the MariaDB connector (allow_connectors [\"mariadb\"]); without credentials here it \
                 reads BICRAFT_MARIADB_USER and BICRAFT_MARIADB_PASSWORD. kind vertica {server: string (host or \
                 host:port; default 5433), user, password?, authentication?: database, clear?}: the same for the \
                 Vertica connector (allow_connectors [\"vertica\"]); without credentials here it reads \
                 BICRAFT_VERTICA_USER and BICRAFT_VERTICA_PASSWORD. kind datavirtuality {server: string (host or \
                 host:port; default 35433), user, password?, authentication?: database, clear?}: the same for the \
                 Data Virtuality connector (allow_connectors [\"datavirtuality\"]); without credentials here it \
                 reads BICRAFT_DATAVIRTUALITY_USER and BICRAFT_DATAVIRTUALITY_PASSWORD. kind db2 {server: string (host or \
                 host:port), user: string (a Db2 user id), password: string, authentication?: database (the only \
                 one), clear?: bool}: for the IBM Db2 connector (allow_connectors [\"db2\"]); without credentials \
                 here it reads BICRAFT_DB2_USER and BICRAFT_DB2_PASSWORD. Returns {kind, server (normalized \
                 host:port), authentication, stored, cleared?}. kind informix {server: string (host:port), \
                 user, password, authentication?: database, clear?}: the same for the IBM Informix connector \
                 (allow_connectors [\"informix\"]); without credentials here it reads BICRAFT_INFORMIX_USER and \
                 BICRAFT_INFORMIX_PASSWORD. kind saphana {server: string (host:port), user: \
                 string (an SAP HANA user), password: string, authentication?: database (the only one), clear?: \
                 bool}: for the SAP HANA connector (allow_connectors [\"saphana\"]); without credentials here it \
                 reads BICRAFT_SAPHANA_USER and BICRAFT_SAPHANA_PASSWORD. Returns {kind, server (normalized \
                 host:port), authentication, stored, cleared?}. kind oracle {server: string (as the queries name \
                 it: host:port/service_name), user: string (an Oracle user), password: string, authentication?: \
                 database (the only one), clear?: bool}: for the Oracle connector (allow_connectors [\"oracle\"]); \
                 without credentials here it reads BICRAFT_ORACLE_USER and BICRAFT_ORACLE_PASSWORD. Returns {kind, \
                 server (normalized host:port/service), authentication, stored, cleared?}. kind clickhouse {server: string (the host; a \
                 port or protocol is left out), user: string, password?: string, authentication?: database (the \
                 only one), clear?: bool}: for the ClickHouse connector (allow_connectors [\"clickhouse\"]), kept \
                 for the host whatever the port; without credentials here it reads BICRAFT_CLICKHOUSE_USER and \
                 BICRAFT_CLICKHOUSE_PASSWORD. Returns {kind, server (the host), authentication, stored, \
                 cleared?}. kind kusto {server: string (an Azure Data Explorer cluster), token: string (a \
                 Microsoft Entra access token for the cluster), authentication?: token (the only one), clear?: \
                 bool}: for the Azure Data Explorer connector (allow_connectors [\"kusto\"]), sent as \
                 Authorization Bearer and kept in memory only; bicraft does not renew a token entered here \
                 (source.sign_in {kind: kusto} signs in and renews); without one here it uses the cluster's \
                 sign-in, else BICRAFT_KUSTO_TOKEN. Returns {kind, server (the host, with :port when not 443), \
                 authentication, stored, cleared?, note}. kind analysisservices {server: string (the https:// URL of msmdpump.dll), \
                 authentication?: basic (default) | token | anonymous (windows is refused), user?: string, password?: string, token?: \
                 string (a Microsoft Entra access token), clear?: bool}: for the Analysis Services connector (allow_connectors \
                 [\"analysisservices\"]), sent over HTTPS only (Authorization Basic or Bearer) and kept in memory only; \
                 without one here it uses the endpoint's sign-in (source.sign_in {kind: analysisservices}), else \
                 BICRAFT_ANALYSISSERVICES_USER and _PASSWORD, else BICRAFT_ANALYSISSERVICES_TOKEN. Returns {kind, server \
                 (the URL), authentication, stored, cleared?}. kind atscale {server: string (the https:// URL of AtScale's \
                 XMLA endpoint), authentication?: basic (default) | token, user?: string, password?: string, token?: string \
                 (an AtScale API token), clear?: bool}: for the AtScale connector (allow_connectors [\"atscale\"]), sent \
                 over HTTPS only (Authorization Basic or Bearer) and kept in memory only; without one here it reads \
                 BICRAFT_ATSCALE_USER and _PASSWORD, else BICRAFT_ATSCALE_TOKEN. Returns {kind, server (the URL), \
                 authentication, stored, cleared?, note}. kind azurestorage (the default with `account`) {account: string (an Azure \
                 Storage account: its name, or a Blob or Data Lake URL), authentication?: key (default) | token | sas | anonymous, \
                 key?: string (the account key, base64), token?: string (a Microsoft Entra access token for \
                 https://storage.azure.com; for sas, the shared access signature, sv=…&sig=…), clear?: bool}: for the Azure Blob Storage, Data Lake Storage Gen2, \
                 Table Storage (the key or a token only) and HDInsight (HDFS) (the key or anonymous only) \
                 connector (allow_connectors [\"azurestorage\"]): requests are signed with the key (Shared Key), \
                 carry the token as Authorization Bearer, or carry the shared access signature in their query string (HTTPS only, or a loopback emulator); kept in memory only, by account name; without one here it \
                 uses the account's sign-in, else BICRAFT_AZURE_STORAGE_KEY, else BICRAFT_AZURE_STORAGE_TOKEN. Returns \
                 {kind, account (its name), authentication, stored, cleared?, note}. kind cosmosdb {url: string (an Azure Cosmos DB account's endpoint, \
                 https://<account>.documents.azure.com:443/), authentication?: key (the only one), key: string (a primary or \
                 secondary account key, read-write or read-only, base64), clear?: bool}: for the Azure Cosmos DB connector \
                 (allow_connectors [\"cosmosdb\"]), which signs each request with it (master-key token); kept in memory only, by \
                 the endpoint's host; without one here it reads BICRAFT_COSMOSDB_KEY. Returns {kind, url (the host, with :port \
                 when not 443), authentication, stored, cleared?, note}. kind amazons3 {url?: string (a bucket or folder URL; \
                 none for the key that lists buckets), authentication?: key (the only one), access_key_id: string, \
                 secret_access_key: string, session_token?: string (temporary credentials), clear?: bool}: for the Amazon S3 \
                 connector (allow_connectors [\"amazons3\"]), which signs each request with it (AWS Signature Version 4); \
                 kept in memory only, by the bucket's endpoint; without one here it reads BICRAFT_AMAZON_S3_ACCESS_KEY_ID, \
                 BICRAFT_AMAZON_S3_SECRET_ACCESS_KEY and BICRAFT_AMAZON_S3_SESSION_TOKEN. Returns {kind, url, authentication, \
                 session_token (whether one is kept), stored, cleared?, note}. kind amazonathena {dsn: string (an ODBC \
                 data source name), authentication?: key (the only one), access_key_id: string, secret_access_key: \
                 string, session_token?: string, clear?: bool}: for the Amazon Athena connector (allow_connectors \
                 [\"amazonathena\"]), which signs each request with it in place of the DSN's own key; kept in memory \
                 only, by DSN; without one here it reads BICRAFT_AMAZON_ATHENA_ACCESS_KEY_ID, \
                 BICRAFT_AMAZON_ATHENA_SECRET_ACCESS_KEY and BICRAFT_AMAZON_ATHENA_SESSION_TOKEN, else the DSN's \
                 UID and PWD. Returns {kind, dsn, authentication, session_token, stored, cleared?, note}. kind deltasharing {url: string (the sharing server's URL), authentication?: token (the only one; no OIDC sign-in), token: string (the bearer token of the provider's profile file), clear?: bool}: for the Delta Sharing connector (allow_connectors [\"deltasharing\"]), which sends it as Authorization Bearer to the server only, never to a table's pre-signed file URLs; kept in memory only, by the server's URL; without one here it reads BICRAFT_DELTA_SHARING_TOKEN, else the profile file BICRAFT_DELTA_SHARING_PROFILE names when its endpoint is that server. Returns {kind, url, authentication, stored, cleared?, note}. kind fhir {url: string (the FHIR server's base URL), authentication?: organizational (the default) | anonymous (the two kinds Microsoft Learn lists; others are refused by name), token?: string (an organizational account's Microsoft Entra access token for the server), clear?: bool}: for the FHIR connector (allow_connectors [\"fhir\"]), which sends the token as Authorization Bearer to that server only; kept in memory only, by the server's URL; without one here it uses the server's sign-in (source.sign_in {kind: fhir, url} signs in and renews), else reads anonymously. Returns {kind, url, authentication, stored, cleared?, note?}. kind resourcegraph {authentication?: token \
                 (the only one), token: string (a Microsoft Entra access token for Azure Resource Manager), clear?: \
                 bool}: for the Azure Resource Graph connector (allow_connectors [\"resourcegraph\"]), which sends it \
                 as Authorization Bearer; one source per session (its calls name no server); kept in memory only and \
                 never renewed (source.sign_in {kind: resourcegraph} signs in and renews); without one here it uses \
                 the sign-in, else BICRAFT_RESOURCE_GRAPH_TOKEN. Returns {kind, source (AzureResourceGraph), \
                 authentication, stored, cleared?, note}. kind activedirectory {domain: string (the forest root \
                 domain as the queries name it), user: string (user@domain or DOMAIN\\user), password: string, \
                 authentication?: alternate (the only one; windows, the current user's sign-in, is refused: bicraft's \
                 LDAP client speaks no Kerberos or NTLM), clear?: bool}: for the Active Directory connector \
                 (allow_connectors [\"activedirectory\"]), a simple bind sent only over TLS; kept in memory only, by \
                 domain; without one here it reads BICRAFT_ACTIVEDIRECTORY_USER and BICRAFT_ACTIVEDIRECTORY_PASSWORD. \
                 Returns {kind, domain, authentication, stored, cleared?, note}. kind salesforce {url?: string (the login URL; default \
                 https://login.salesforce.com), token: string (an OAuth access token of the org), authentication?: \
                 token (the only one), clear?: bool}: for the Salesforce connector (allow_connectors \
                 [\"salesforce\"]), sent as Authorization Bearer to the instance the login URL's userinfo names \
                 and kept in memory only; bicraft does not renew a token entered here (source.sign_in {kind: \
                 salesforce} signs in and renews); without one here it uses the login URL's sign-in, else \
                 BICRAFT_SALESFORCE_TOKEN. Returns {kind, url (the login URL's origin), authentication, stored, \
                 cleared?, note}. kind exasol {server: string (as the queries name \
                 it), user: string (an Exasol user), password: string, authentication?: database (the only one), \
                 clear?: bool}: for the Exasol connector (allow_connectors [\"exasol\"]); without credentials here \
                 it reads BICRAFT_EXASOL_USER and BICRAFT_EXASOL_PASSWORD. Returns {kind, server, authentication, \
                 stored, cleared?}. kind netezza {server: string (as the queries name it), user: string, \
                 password: string, authentication?: database (the only one), clear?: bool}: for the IBM Netezza \
                 connector (allow_connectors [\"netezza\"]); without credentials here it reads \
                 BICRAFT_NETEZZA_USER and BICRAFT_NETEZZA_PASSWORD. Returns {kind, server, authentication, \
                 stored, cleared?}. kind bigquery {token: string (an OAuth access token), authentication?: \
                 token (the only one), server?: \"GoogleBigQuery\" (the one BigQuery source), clear?: bool}: for \
                 the Google BigQuery connector (allow_connectors [\"bigquery\"]), one token for every BigQuery \
                 call of the session; without one here it reads BICRAFT_BIGQUERY_TOKEN. Returns {kind, server \
                 (GoogleBigQuery), authentication, stored, cleared?}; with server: \"GoogleBigQueryAad\", token is a \
                 Microsoft Entra access token for GoogleBigQueryAad.Database (exchanged for a Google token at \
                 Google's STS; used as given until it expires; source.sign_in {kind: bigquery} replaces it). \
                 kind googlesheets {token: string (a Google \
                 OAuth access token for a Drive read scope), authentication?: token (the only one), url?: a \
                 spreadsheet URL (checked only: one token serves every spreadsheet), clear?: bool}: for the Google \
                 Sheets connector (allow_connectors [\"googlesheets\"]); without one here it reads \
                 BICRAFT_GOOGLE_SHEETS_TOKEN. Returns {kind, authentication, stored, cleared?}. kind googleanalytics {token: string (a Google OAuth access token for the analytics.readonly scope), authentication?: token (the only one), server?: \"GoogleAnalytics\" (the one Google Analytics source), clear?: bool}: for the Google Analytics connector (allow_connectors [\"googleanalytics\"]), one token for every GoogleAnalytics.Accounts call of the session; without one here it reads BICRAFT_GOOGLE_ANALYTICS_TOKEN. Returns {kind, server (GoogleAnalytics), authentication, stored, cleared?}. kind smartsheet {token: string (a Smartsheet API access token; Desktop's OAuth sign-in is not available), authentication?: token (the only one), server?: \"Smartsheet\" (the one Smartsheet source), clear?: bool}: for the Smartsheet connector (allow_connectors [\"smartsheet\"]), one token for every SmartsheetGlobal.Contents call of the session, sent to the region's API host only; without one here it reads BICRAFT_SMARTSHEET_TOKEN. Returns {kind, server (Smartsheet), authentication, stored, cleared?}. kind starburst {server: string (the host; a port or \
                 protocol is left out), user: string, password?: string (none: the user alone, for a \
                 coordinator without passwords; a password is sent over HTTPS only), authentication?: \
                 database (default) | token (with token: string, an access token StarburstAad.Contents \
                 sends as Authorization Bearer, used as given until it expires; it replaces the user name and \
                 password), clear?: bool}: for the Starburst connector (allow_connectors \
                 [\"starburst\"]), kept for the host whatever the port; without credentials here it reads \
                 BICRAFT_STARBURST_USER and BICRAFT_STARBURST_PASSWORD. Returns {kind, server (the host), \
                 authentication, stored, cleared?}. kind opensearch {server: string (the host, or a URL whose host \
                 is kept), authentication?: anonymous | basic (user: string, password?: string) | aws_sigv4 \
                 (access_key_id: string, secret_access_key: string, session_token?: string, region?: string, \
                 default the region a *.<region>.es.amazonaws.com host names), clear?: bool}: for the OpenSearch \
                 connector (allow_connectors [\"opensearch\"], OpenSearchProject.Contents and \
                 AmazonOpenSearchService.Contents), the three authentication kinds Microsoft Learn lists; a \
                 password or key is sent over HTTPS only; kept in memory by host whatever the port; without one \
                 here it reads BICRAFT_OPENSEARCH_USER / _PASSWORD, else BICRAFT_OPENSEARCH_ACCESS_KEY_ID / \
                 _SECRET_ACCESS_KEY / _SESSION_TOKEN / _REGION, else signs in anonymously. Returns {kind, server, \
                 authentication, stored, cleared?}. kind elasticsearch {url: string (the cluster's URL, \
                 https://host[:port]), authentication?: anonymous | basic (user: string, password?: string), \
                 clear?: bool}: for the Elasticsearch connector (allow_connectors [\"elasticsearch\"], \
                 ElasticSearch.Database), the two authentication kinds Microsoft Learn lists; a password is sent \
                 over HTTPS only; kept in memory by the URL's host; without one here it reads \
                 BICRAFT_ELASTICSEARCH_USER / _PASSWORD, else signs in anonymously. Returns {kind, url, server \
                 (the host), authentication, stored, cleared?}. kind spark | impala | hivellap | azurehivellap {server: string (as the \
                 queries name it), user: string, password: string, authentication?: database (default) | \
                 anonymous (impala only: no user or password), clear?: bool}: for the Spark, Impala and Hive LLAP \
                 connectors (allow_connectors [\"spark\"], [\"impala\"], [\"hivellap\"], [\"azurehivellap\"]); without \
                 credentials here they read BICRAFT_SPARK_USER / _PASSWORD, BICRAFT_IMPALA_USER / _PASSWORD, \
                 BICRAFT_HIVELLAP_USER / _PASSWORD or BICRAFT_AZUREHIVELLAP_USER / _PASSWORD. Returns {kind, server \
                 (normalized host:port), authentication, stored, cleared?}. kind snowflake {server: string \
                 (the account host, <account>.snowflakecomputing.com), token: string (a programmatic access \
                 token), authentication?: token (default) | key_pair (user: string, private_key_file: string: the PEM \
                 file of the user's RSA private key, without a passphrase, read once and never shown), clear?: bool}: for the \
                 Snowflake connector (allow_connectors [\"snowflake\"]), used for that host before BICRAFT_SNOWFLAKE_TOKEN, \
                 BICRAFT_SNOWFLAKE_TOKEN_FILE, and BICRAFT_SNOWFLAKE_USER with BICRAFT_SNOWFLAKE_PRIVATE_KEY_FILE. kind databricks {server: string (the workspace host), token: \
                 string (a personal access token), authentication?: token, external_links?: bool (this workspace's \
                 results over 25 MB through its cloud storage, or never; may be given without a token), clear?: \
                 bool}: for the Databricks connector (allow_connectors [\"databricks\"]), used for that host before \
                 BICRAFT_DATABRICKS_TOKEN. Both return {kind, server (normalized host), authentication, \
                 stored, cleared?}. kind odbc {connection_string: string (as source.navigate {kind: odbc} \
                 takes it), user: string, password?: string, clear?: bool}: the user name and password of \
                 the database the connection string reaches through a driver BIcraft stands in for, kept as \
                 that connector's credentials for its server (the `credentials` {kind, server} \
                 source.navigate {kind: odbc} answers; Snowflake's and Databricks' drivers take a token \
                 under their own kind instead); returns that kind's answer. kind web \
                 (the default when `url`, `key`, `header` or `token` is given; odata and sharepoint name the same store) {url: string (http or https: the level the credential \
                 applies to; a request uses the credential of the longest stored prefix of its URL, whole \
                 path segments), authentication?: anonymous (default) | basic {user, password?} | windows {user: \
                 string (DOMAIN\\user or user@domain), password: string}: a Windows account, by NTLM, whose \
                 password is never sent | key {key, \
                 header?: string (the header the key is sent in when the query has no ApiKeyName; with \
                 Web.Contents' ApiKeyName the key goes in that query parameter)} | bearer {token: string (an \
                 access token obtained elsewhere; source.sign_in signs in itself)}, \
                 clear?: bool}: for Web.Contents, OData.Feed and SharePoint.* \
                 (allow_connectors [\"web\"], [\"odata\"], [\"sharepoint\"]); a redirect never carries a \
                 credential to a URL it does not cover. Returns {kind: web, url (normalized), \
                 authentication, stored, cleared?}. Kept in this session's memory only, never written to a \
                 file, the recovery journal, a log or an answer. With `user`, the databases signed in to with a user name and its password (sqlserver, \
                 postgresql, mysql, mariadb, vertica, datavirtuality, netezza, db2, informix, saphana, clickhouse, exasol, \
                 oracle, starburst, spark, impala, hivellap, azurehivellap) take ca_file?: string (a PEM file of certificate authorities their \
                 connector trusts beside the system's in this session, for a server whose certificate no public \
                 authority signed; the certificate and the server's name stay checked). Not available in server mode (a shared \
                 session would lend them to every user)",
        run: crate::kept_data::source_credentials,
        server: ServerPolicy {
            paths: &[PathParam::one("ca_file"), PathParam::one("private_key_file")],
            ..ServerPolicy::denied(
                "credentials held by a shared session would serve every user of the workspace",
            )
        },
        replay: Replay::Skip,
        place: Place::palette("Data source credentials", "lock"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::opt(
                "kind",
                K::Enum(&[
                    "sqlserver",
                    "postgresql",
                    "mysql",
                    "mariadb",
                    "vertica",
                    "datavirtuality",
                    "db2",
                    "informix",
                    "saphana",
                    "clickhouse",
                    "kusto",
                    "analysisservices",
                    "atscale",
                    "azurestorage",
                    "cosmosdb",
                    "resourcegraph",
                    "activedirectory",
                    "amazons3",
                    "amazonathena",
                    "deltasharing",
                    "fhir",
                    "exasol",
                    "netezza",
                    "oracle",
                    "bigquery",
                    "googlesheets",
                    "googleanalytics",
                    "smartsheet",
                    "salesforce",
                    "starburst",
                    "opensearch",
                    "elasticsearch",
                    "spark",
                    "impala",
                    "hivellap",
                    "azurehivellap",
                    "snowflake",
                    "databricks",
                    "web",
                    "odata",
                    "sharepoint",
                ]),
            ),
            P::opt("server", K::Text),
            P::opt("account", K::Text),
            P::opt("url", K::Text),
            P::opt("domain", K::Text),
            P::opt(
                "authentication",
                K::Enum(&[
                    "sql",
                    "database",
                    "alternate",
                    "anonymous",
                    "basic",
                    "key",
                    "bearer",
                    "windows",
                    "token",
                    "sas",
                    "aws_sigv4",
                    "key_pair",
                ]),
            ),
            P::opt("user", K::Text),
            P::opt("password", K::Text),
            P::opt("key", K::Text),
            P::opt("header", K::Text),
            P::opt("token", K::Text),
            P::opt("external_links", K::Bool),
            P::opt("access_key_id", K::Text),
            P::opt("secret_access_key", K::Text),
            P::opt("session_token", K::Text),
            P::opt("dsn", K::Text),
            // OpenSearch: the AWS region an access key signs for
            P::opt("region", K::Text),
            // the file of a private certificate authority (PEM)
            P::opt("ca_file", K::Path),
            // Snowflake: the file of a user's private key (PEM)
            P::opt("private_key_file", K::Path),
            P::flag("clear", false),
        ],
    },
    Command {
        id: "source.sign_in",
        label: "Sign in to a data source with an organizational account (Microsoft Entra ID) or a Salesforce account, in the browser or with a device code",
        params: "{kind?: sqlserver (the default with `server`) | kusto | analysisservices | azurestorage | resourcegraph | salesforce | starburst | bigquery | fhir | web | odata | sharepoint (the default \
                 with `url`), server?: string (a SQL Server: Azure SQL Database or Managed Instance; an Azure Data \
                 Explorer cluster for kusto; a Starburst coordinator's host for starburst, kept whatever the port); the URL of msmdpump.dll for analysisservices, whose scope \
                 defaults to the URL's host/.default), account?: string (an Azure Storage account for azurestorage), url?: string \
                 (the level the sign-in covers, as for source.credentials; a FHIR server's base URL for fhir), flow?: browser (default: \
                 authorization code with PKCE; the answer's `authorize_url` is the page to open, which \
                 redirects to a loopback port of this machine) | device (the answer's `user_code` is typed at \
                 `verification_uri` on any device) | service (nobody signs in, for a refresh that nobody attends: the \
                 application itself, by its secret in BICRAFT_SIGNIN_CLIENT_SECRET or in the file \
                 BICRAFT_SIGNIN_CLIENT_SECRET_FILE names, or by the certificate and key of the PEM file \
                 BICRAFT_SIGNIN_CLIENT_CERTIFICATE_FILE names; needs a tenant, is not remembered, and asks for \
                 <resource>/.default), client_id?: string (the application id registered in the \
                 organization's tenant as a public client with the redirect URI http://localhost; default \
                 BICRAFT_SIGNIN_CLIENT_ID), tenant?: string (tenant id or domain; default \
                 BICRAFT_SIGNIN_TENANT, else organizations), authority?: string (default \
                 BICRAFT_SIGNIN_AUTHORITY, else https://login.microsoftonline.com), scope?: string (the \
                 access token's scopes, space-separated; default https://database.windows.net/.default for \
                 SQL Server (Fabric's SQL endpoints included: server fabric.microsoft.com signs in for all of them), \
                 the Fabric REST API's Workspace.Read.All and Item.Read.All for server api.fabric.microsoft.com, \
                 https://<cluster host>/.default for kusto, https://storage.azure.com/.default for azurestorage, https://management.azure.com/.default \
                 for resourcegraph (Azure Resource Manager; one source, no server, account or url), https://api.manage.microsoft.com/.default for a URL on an Intune host (*.manage.microsoft.com, the Intune Data Warehouse), <scheme>://<host>/.default for another URL; \
                 none for starburst: the coordinator's Entra application names it, as api://<application id>/.default; \
                 none for bigquery: the Entra application the Google workforce pool's provider trusts names it; \
                 <base URL>/user_impersonation for fhir (the server's audience is its base URL); \
                 kind bigquery signs in the one source GoogleBigQueryAad of GoogleBigQueryAad.Database, no account or url), remember?: bool (default true: keep the \
                 refresh token in the user's credential store, the Windows Credential Manager or an \
                 owner-only file elsewhere, so later sessions are signed in), wait?: number (seconds, 0 to \
                 600, default 0: wait for the sign-in to finish), redirect_port?: int (1024 to 65535: the \
                 loopback port of the browser flow's redirect, for a provider that matches it exactly; default \
                 any free port)}. kind salesforce: url is the org's login URL (default https://login.salesforce.com; \
                 https://test.salesforce.com or a My Domain URL), client_id the consumer key of the user's own \
                 connected app (default BICRAFT_SALESFORCE_CLIENT_ID; its callback URL \
                 http://localhost:<redirect_port>/, PKCE, no secret), scope default api (a refresh token is \
                 asked for too), browser flow only, at the login URL's /services/oauth2/authorize and /token. \
                 Starts the sign-in, replacing the source's \
                 earlier sign-in and the credential source.credentials stored for it; the flow finishes in the \
                 background (source.settings shows it). The connectors then send the access token (SQL \
                 Server: FEDAUTH; web sources, Azure Data Explorer, FHIR (to that server only) and StarburstAad.Contents: Authorization Bearer), renewed with the refresh token when it \
                 expires. Returns {kind, source (normalized), flow, remember, state: pending | signed_in | \
                 failed, authorize_url?, user_code?, verification_uri?, message?, account?, expires_in?, \
                 error?, not_remembered?}; tokens are never returned, logged or saved with the model. Not \
                 available in server mode",
        run: crate::signin::sign_in,
        server: ServerPolicy::denied(
            "a sign-in held by a shared session would serve every user of the workspace",
        ),
        replay: Replay::Skip,
        place: Place::palette("Sign in to a data source", "lock"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::opt(
                "kind",
                K::Enum(&[
                    "sqlserver",
                    "kusto",
                    "analysisservices",
                    "azurestorage",
                    "resourcegraph",
                    "salesforce",
                    "starburst",
                    "bigquery",
                    "fhir",
                    "web",
                    "odata",
                    "sharepoint",
                ]),
            ),
            P::opt("server", K::Text),
            P::opt("account", K::Text),
            P::opt("url", K::Text),
            P::opt("flow", K::Enum(&["browser", "device", "service"])),
            P::opt("client_id", K::Text),
            P::opt("tenant", K::Text),
            P::opt("authority", K::Text),
            P::opt("scope", K::Text),
            P::flag("remember", true),
            P::opt("wait", K::Number),
            P::opt("redirect_port", K::Integer),
        ],
    },
    Command {
        id: "source.sign_out",
        label: "Sign out of a data source: forget its organizational account sign-in, in this session and in the credential store",
        params: "{kind?: sqlserver (the default with `server`) | kusto | analysisservices | azurestorage | resourcegraph | salesforce | starburst | bigquery | fhir | web | odata | sharepoint (the default \
                 with `url`), server?: string, account?: string, url?: string (as source.sign_in named it)}: stops a pending sign-in, \
                 drops the access and refresh tokens, and deletes the remembered sign-in from the user's \
                 credential store. Returns {kind, source (normalized), signed_out (the session had one), \
                 forgotten (one was remembered)}. Not available in server mode",
        run: crate::signin::sign_out,
        server: ServerPolicy::denied("sign-ins stay with a desktop session"),
        replay: Replay::Skip,
        place: Place::palette("Sign out of a data source", "lock"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::opt(
                "kind",
                K::Enum(&[
                    "sqlserver",
                    "kusto",
                    "analysisservices",
                    "azurestorage",
                    "resourcegraph",
                    "salesforce",
                    "starburst",
                    "bigquery",
                    "fhir",
                    "web",
                    "odata",
                    "sharepoint",
                ]),
            ),
            P::opt("server", K::Text),
            P::opt("account", K::Text),
            P::opt("url", K::Text),
        ],
    },
    Command {
        id: "source.proxy",
        label: "Proxy of the network: the one web requests go through, and its user name and password",
        params: "{mode?: environment (what HTTPS_PROXY, HTTP_PROXY, ALL_PROXY and NO_PROXY say) | none (no \
                 proxy) | address (the default with `address`), address?: string (http://host:port, or https:// \
                 for a proxy spoken to over TLS; without a user or password), except?: string (the hosts reached \
                 without the proxy, separated by commas, as in NO_PROXY: example.com with what is below it, \
                 10.0.0.0/8, *), user?: string, password?: string (left out, the one this user has on this \
                 proxy stays), remember?: bool (default true: kept in the user's credential store for the next \
                 sessions and the command line)}; without parameters, only reads. For every connector over HTTP, \
                 web page, storage and sign-in, in this program from now on; a database's own protocol does not \
                 go through a proxy, nor this machine's own addresses. Returns {mode, proxies: [{address, \
                 named_by, user, password_set}], except, remembered, kept_in, problem}, never the password. \
                 Not available in server mode: its operator's (bicraft-cli serve --proxy)",
        run: crate::network::source_proxy,
        server: ServerPolicy::denied("a server's proxy is its operator's (bicraft-cli serve --proxy)"),
        replay: Replay::Skip,
        place: Place::palette("Network proxy", "lock"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::opt("mode", K::Enum(&["environment", "none", "address"])),
            P::opt("address", K::Text),
            P::opt("except", K::Text),
            P::opt("user", K::Text),
            P::opt("password", K::Text),
            P::flag("remember", true),
        ],
    },
    Command {
        id: "source.privacy",
        label: "Set the privacy level of a data source (None, Public, Organizational, Private), yours: never saved in the file",
        params: "{source: string (a URL for kind web, a server for sqlserver, postgresql, mysql, mariadb, vertica, datavirtuality, db2, informix, saphana, exasol, netezza, oracle, spark, impala, hivellap, azurehivellap or snowflake, a host for clickhouse, starburst, opensearch or databricks, a cluster URL for elasticsearch, GoogleBigQuery for bigquery, a spreadsheet URL for googlesheets, GoogleAnalytics for googleanalytics, Smartsheet for smartsheet, a login URL for salesforce, a cluster for kusto, the URL of msmdpump.dll for analysisservices, the URL of the XMLA endpoint for atscale, an account (its name or a URL) for azurestorage, an endpoint URL for cosmosdb, AzureResourceGraph for resourcegraph, AzureCostManagement for costmanagement, Synapse for synapse, a domain for activedirectory, a bucket or folder URL (or AmazonS3) for amazons3, an ODBC data source name for amazonathena, a server URL for deltasharing or fhir, a path for file; a URL or a \
                 folder covers what is below it), level: none|public|organizational|private, kind?: web \
                 (default; odata and sharepoint are the same) | sqlserver | postgresql | mysql | mariadb | vertica | datavirtuality | db2 | informix | saphana | clickhouse | kusto | analysisservices | atscale | azurestorage | cosmosdb | resourcegraph | costmanagement | synapse | activedirectory | amazons3 | amazonathena | deltasharing | fhir | exasol | netezza | oracle | bigquery | googlesheets | googleanalytics | smartsheet | salesforce | starburst | opensearch | elasticsearch | spark | impala | hivellap | azurehivellap | snowflake | databricks | file, clear?: bool (forget the \
                 source's level)}: Power Query's privacy level of the source (Microsoft Learn, Privacy \
                 levels in Power Query), the user's: kept by the session, never written in or read from \
                 the file (the desktop app keeps the levels in its settings and sets them again in each \
                 session); not journaled. Every M evaluation of the model runs the privacy firewall: a \
                 request to a source that may carry the data of a source without a level to another \
                 source, of an organizational source to a public or unset one, or of a private source to \
                 any other, is refused with a Formula.Firewall error (for a source without a level, naming \
                 the sources to set), unless the user confirmed the file's option to ignore the levels \
                 (source.firewall). Returns {kind, source (normalized), level, cleared?, firewall (whether \
                 it runs)}",
        run: crate::source_settings::source_privacy,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::palette("Data source privacy level", "lock"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("source", K::Text),
            P::opt("level", K::Enum(&["none", "public", "organizational", "private"])),
            P::opt(
                "kind",
                K::Enum(&[
                    "web",
                    "odata",
                    "sharepoint",
                    "sqlserver",
                    "postgresql",
                    "mysql",
                    "mariadb",
                    "vertica",
                    "datavirtuality",
                    "db2",
                    "informix",
                    "saphana",
                    "clickhouse",
                    "kusto",
                    "analysisservices",
                    "atscale",
                    "azurestorage",
                    "cosmosdb",
                    "resourcegraph",
                    "costmanagement",
                    "synapse",
                    "activedirectory",
                    "amazons3",
                    "amazonathena",
                    "deltasharing",
                    "fhir",
                    "exasol",
                    "netezza",
                    "oracle",
                    "bigquery",
                    "googlesheets",
                    "googleanalytics",
                    "smartsheet",
                    "salesforce",
                    "starburst",
                    "opensearch",
                    "elasticsearch",
                    "spark",
                    "impala",
                    "hivellap",
                    "azurehivellap",
                    "snowflake",
                    "databricks",
                    "file",
                ]),
            ),
            P::flag("clear", false),
        ],
    },
    Command {
        id: "source.firewall",
        label: "Ignore the privacy levels of this file, or combine data according to them",
        params: "{ignore_privacy_levels: bool}: Power BI's per-file privacy option (Options › Current \
                 file › Privacy), saved as the model's dataAccessOptions.fastCombine (one undo step). \
                 Running it is the user's confirmation for this session: true makes queries combine \
                 sources without the privacy firewall, which may send data of any source to another \
                 source. The option found in an opened file applies only once confirmed this way; \
                 opening a file or starting a new model forgets the confirmation. Returns \
                 {ignore_privacy_levels, firewall (whether it runs), levels (how many the user set)}",
        run: crate::source_settings::source_firewall,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Privacy levels of this file", "lock"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("ignore_privacy_levels", K::Bool)],
    },
    Command {
        id: "source.settings",
        label: "Data source settings: the model's data sources with their credential kind and your privacy level",
        params: "{}: the data sources the model's Power Query (M) names with a literal (URLs of \
                 Web.Contents, OData.Feed and SharePoint.*, SQL Server servers, file and folder paths; as \
                 sources.list finds them), the sources this session holds a credential, sign-in or privacy level for and those the user set a privacy level for. Returns {sources: [{kind: web|sqlserver|file, source, key (normalized), functions, credential: anonymous|basic|key|bearer|database|windows|organizational|null (the kind only, never the secret), sign_in?: {state: pending|signed_in|failed, flow: browser|device|remembered, remember, account?, authorize_url?, user_code?, verification_uri?, message?, expires_in?, error?, not_remembered?} (an organizational account's sign-in, source.sign_in), privacy: none|public|organizational|private|null (its own level), applies: the level the firewall uses (its own, else that of a URL or folder above it) | null, applies_from: that URL or folder | null}], firewall: bool (whether the privacy firewall runs), ignore_privacy_levels: \
                 bool (the file's option, source.firewall, confirmed by the user in this session), \
                 file_ignores_privacy_levels: bool (the file asks to ignore the levels), note?: what to do \
                 when the file asks and the user has not confirmed it}. Read-only",
        run: |s, p| crate::source_settings::source_settings(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Home, "Queries", "Data source settings", "lock"),
        shortcut: None,
        enabled: &[],
        form: &[],
    },
    Command {
        id: "source.load",
        label: "Load the items picked in the Navigator: one import table per Power Query (M) query, as one edit",
        params: "{tables: [{name, m}] (1 to 100; `m` usually an item's query from source.navigate), \
                 data_root?: string (the folder file functions may read, kept for the session as \
                 table.import does; pass source.navigate's), allow_connectors?: [\"sqlserver\" | \"synapse\" | \"postgresql\" | \"mysql\" | \"mariadb\" | \"vertica\" | \"datavirtuality\" | \"db2\" | \"informix\" | \"saphana\" | \"clickhouse\" | \"kusto\" | \"analysisservices\" | \"atscale\" | \"azurestorage\" | \"cosmosdb\" | \"resourcegraph\" | \"costmanagement\" | \"activedirectory\" | \"amazons3\" | \"amazonathena\" | \"deltasharing\" | \"fhir\" | \"exasol\" | \"netezza\" | \"oracle\" | \"bigquery\" | \"salesforce\" | \"starburst\" | \"opensearch\" | \"elasticsearch\" | \"spark\" | \"impala\" | \"hivellap\" | \"azurehivellap\" | \"web\" | \
                 \"odata\" | \"sharepoint\" | \"hdfs\" | \"googlesheets\" | \"googleanalytics\" | \"smartsheet\" | \"sdmx\"] (pass source.navigate's for a SQL Server, PostgreSQL, MySQL, MariaDB, Db2, Informix, SAP HANA, ClickHouse, Exasol, BigQuery, Starburst, Spark, Impala, Web, OData, SharePoint, HDFS, Google Sheets or Google Analytics source), external_links?: bool (as model.refresh), expand_records?: bool (default false; true: a column that holds \
                 records in the first 1000 rows becomes a column for each of their fields, `Column.field`, and those \
                 inside them, three levels at most; else a load leaves it out or refuses it)}: table.import {name, m} for each, all or \
                 nothing (one edit.undo step; a failing table leaves the model as it was and names \
                 itself). With autodetect after load on (model.set {autodetect_relationships}), the \
                 relationships relationship.autodetect finds with a loaded table at one end are added in \
                 the same step, as Desktop's Load does. Returns {tables: [table.import's answer], \
                 autodetected?: {added}}",
        run: crate::get_data::source_load,
        server: ServerPolicy::paths(&[PathParam::clearable("data_root")]),
        replay: Replay::Copy,
        place: Place::palette("Load Navigator items", "import"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("tables", K::Json),
            P::opt("data_root", K::Path),
            P::opt("allow_connectors", K::List),
            P::opt("external_links", K::Bool),
            P::flag("expand_records", false),
        ],
    },
    Command {
        id: "table.enter_data",
        label: "Enter data: a table typed in as a grid of typed columns, stored as Power BI Desktop's Enter data query",
        params: "{name, columns: [string | {name, type?: auto|text|whole|number|fixed|percentage|date|datetime|\
                 time|logical}] (auto, the default: detected from the cells as Power Query does), rows: \
                 [[text | number | true/false | null]] (shorter rows end in nulls; an empty text is a \
                 null outside text columns), culture?: string (how the texts are written, e.g. fr-FR; \
                 default the model's query culture), replace?: bool (give an existing table these \
                 rows, Edit data), hidden?: bool, description?}: the rows become the compressed JSON \
                 of Desktop's Enter data query (Table.FromRows(Json.Document(Binary.Decompress(…)))) \
                 and one Table.TransformColumnTypes step, each cell written as the model's query \
                 culture reads it back; checked to load the values typed in. One edit (one edit.undo \
                 step). At most 1,000 columns and 1,000,000 cells. Returns table.import's answer with \
                 {types: [{name, type}], culture}",
        run: crate::get_data::table_enter_data,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Home, "Data", "Enter data", "grid"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Text),
            P::req("columns", K::Json),
            P::opt("rows", K::Json),
            P::opt("culture", K::Text),
            P::flag("replace", false),
            P::flag("hidden", false),
            P::opt("description", K::Text),
        ],
    },
    Command {
        id: "table.entered_data",
        label: "Edit data: the columns, types and cells of a table entered as data, to edit and give back to table.enter_data",
        params: "{name}: a table whose one partition is Desktop's Enter data query or a #table \
                 literal (table.import {csv} writes one), with at most a type step after it; another \
                 table is an error (edit its query instead). Returns {name, columns: [{name, type}], \
                 rows: [[text | null]] (texts as the model's query culture reads them), culture, \
                 shape: enter_data|table_literal}; table.enter_data {name, columns, rows, culture, \
                 replace: true} writes the edited grid back",
        run: |s, p| crate::get_data::table_entered_data(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::menu(Menu::ModelObject, "Edit data", "edit"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("name", K::Name(Obj::Table))],
    },
    Command {
        id: "table.import",
        label: "Add an import table with data (CSV, a Power Query (M) query or a DAX table expression), or give an existing table new data",
        params: "{name, csv?: string (a file path or CSV text), m?: string (a Power Query expression), dax?: \
                 string (a DAX table expression: literals, or SUMMARIZECOLUMNS/ADDCOLUMNS/FILTER/... over the \
                 model's data), culture?: string (CSV numbers and dates, e.g. fr-FR; default: the \
                 model's when it reads as many columns as the invariant one, else that one), encoding?: string (CSV, \
                 e.g. utf-8, windows-1252, 932; default: found from the bytes), delimiter?: string, types?: {column: string|int64|double|decimal|\
                 dateTime|boolean} (CSV; others inferred), replace?: bool, hidden?: bool, description?, \
                 data_root?: string, load?: bool, external_links?: bool (as model.refresh)}: exactly one of csv/m/dax. CSV data is stored as an M #table literal \
                 partition (self-contained, refreshes in Desktop). `m` runs in bicraft's Power Query \
                 evaluator with the model's culture and the queries/parameters it names (literals, Enter \
                 data, common transforms; Csv.Document/Json.Document/Excel.Workbook over File.Contents and \
                 Folder.Files/Folder.Contents only under `data_root`, which is then kept for the session; \
                 database and web connectors are not run unless `allow_connectors` names them, e.g. \
                 [\"sqlserver\"], [\"web\"] or [\"odata\"]: then only the query's columns are read, Table.FirstN(query, 0) folded \
                 into the source, and model.refresh loads the rows, or with load: true this command does: they are \
                 held in memory, questions read them there, and a save as .pbix writes them) and becomes the partition as written; \
                 dax makes a calculated table. `replace` gives an existing table the new data \
                 (columns matched by name keep their properties; calculated columns and measures stay). On a \
                 PBIX, file.save writes the data into the DataModel",
        run: pbix_struct::table_import,
        server: ServerPolicy::paths(&[PathParam::path_or_text("csv"), PathParam::clearable("data_root")]),
        replay: Replay::Copy,
        place: Place::ribbon(Tab::Home, "Data", "Import table", "import"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Text),
            P::opt("csv", K::PathOrText),
            P::opt("m", K::M),
            P::opt("dax", K::Dax),
            P::opt("culture", K::Text),
            P::opt("encoding", K::Text),
            P::opt("delimiter", K::Text),
            P::opt("types", K::Json),
            P::flag("replace", false),
            P::flag("hidden", false),
            P::opt("description", K::Text),
            P::opt("data_root", K::Path),
            P::opt("allow_connectors", K::List),
            P::opt("external_links", K::Bool),
            P::flag("load", false),
        ],
    },
    Command {
        id: "table.add_refresh_info",
        label: "Add a Refresh info table (when the data was last refreshed, for a card or a table visual)",
        params: "{name?: string (default \"Refresh info\"), measure?: bool (default true), measure_name?: \
                 string (default \"Last refresh\"), hidden?: bool (default false)}: an import table with one \
                 row from a Power Query (M) query, columns \"Last refresh (UTC)\" (DateTimeZone.UtcNow) and \
                 \"Last refresh (local)\" (DateTime.LocalNow; UTC in the Power BI service), evaluated at each \
                 refresh in Power BI Desktop, the service and model.refresh; with `measure`, a measure \
                 MAX('<name>'[Last refresh (UTC)]) formatted General Date. Nothing bicraft-specific: the \
                 file opens and refreshes the same way in Desktop. Returns {table, columns, m, measure?}",
        run: crate::refresh_table::add_refresh_info,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Model, "Calculations", "Refresh info table", "calendar"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Text).with_default("\"Refresh info\""),
            P::flag("measure", true),
            P::opt("measure_name", K::Text).with_default("\"Last refresh\""),
            P::flag("hidden", false),
        ],
    },
    Command {
        id: "parameter.what_if",
        label: "New what-if (numeric range) parameter: a table of values, a measure reading the selected one, and a slicer",
        params: "{name, min: number, max: number, increment: number (> 0), default?: number, data_type?: \
                 \"whole\"|\"decimal\"|\"fixed\" (default: whole when every number is whole), add_slicer?: \
                 bool (default: when the session has a report), page?: string (default: the active page)}: \
                 adds the calculated table <name> = GENERATESERIES(min, max, increment) with its column \
                 <name> (ParameterMetadata version 0), the measure [<name> Value] = SELECTEDVALUE('<name>'[<name>], \
                 default), and a single-value slicer of the column on the page, as one edit (one \
                 edit.undo step); at most 1,000,000 values. Returns {table, column, expression, data_type, \
                 measure: {name, expression}, slicer?: {page, visual, position}, warnings, diagnostics}",
        run: crate::parameters::what_if,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Model, "Parameters", "Numeric range", "calculator"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Text),
            P::req("min", K::Number),
            P::req("max", K::Number),
            P::req("increment", K::Number),
            P::opt("default", K::Number),
            P::opt("data_type", K::Enum(crate::parameters::WHAT_IF_TYPES)),
            P::opt("add_slicer", K::Bool),
            P::opt("page", K::Name(Obj::Page)),
        ],
    },
    Command {
        id: "parameter.fields",
        label: "New field parameter: a table listing columns and measures, and a slicer that picks which ones visuals bound to it show",
        params: "{name, fields: [\"Table[Column]\" | \"[Measure]\" | {field, label?}] (in order; label \
                 defaults to the field's name), add_slicer?: bool (default: when the session has a report), \
                 page?: string (default: the active page)}: adds the calculated table <name> = \
                 {(\"Label\", NAMEOF('T'[c]), 0), …} with the columns <name> (the labels, grouped by the \
                 next), <name> Fields (hidden, ParameterMetadata kind 2) and <name> Order (hidden), and a \
                 slicer of <name> on the page, as one edit (one edit.undo step). A visual bound to \
                 '<name>'[<name>] shows the fields chosen in that slicer, all of them when none is chosen. \
                 Returns {table, columns, expression, fields: [{label, field}], slicer?: {page, visual, \
                 position}, warnings, diagnostics}",
        run: crate::parameters::fields,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Model, "Parameters", "Fields", "list"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Text),
            P::req("fields", K::List),
            P::opt("add_slicer", K::Bool),
            P::opt("page", K::Name(Obj::Page)),
        ],
    },
    Command {
        id: "parameter.fix_field",
        label: "Point a field parameter's field at another column or measure, or remove it from the parameter",
        params: "{name (the field parameter's table), field (as its NAMEOF names it: 'T'[c] or \
                 [Measure]; it may be missing from the model), to?: field}: with `to`, that \
                 NAMEOF names `to` (the label and order stay); without, the field's row goes from \
                 the table constructor (refused for the only one). One edit (one edit.undo step); \
                 the new expression is validated. Returns {table, field, expression, change, \
                 warnings, diagnostics}",
        run: crate::report_fix::parameter_fix_field,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Model, "Parameters", "Fix field", "edit"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Name(Obj::Table)),
            P::req("field", K::Text),
            P::opt("to", K::Field),
        ],
    },
    Command {
        id: "table.set_data",
        label: "Give an existing table new data (CSV, a Power Query (M) query or a DAX table expression)",
        params: "{name, csv?|m?|dax?, culture?, encoding?, delimiter?, types?, data_root?}: table.import with replace on an existing \
                 table; on a PBIX, file.save replaces its stored data (its relationships are rebuilt)",
        run: pbix_struct::table_set_data,
        server: ServerPolicy::paths(&[PathParam::path_or_text("csv"), PathParam::clearable("data_root")]),
        replay: Replay::Copy,
        place: Place::palette("Replace data", "reload"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Name(Obj::Table)),
            P::opt("csv", K::PathOrText),
            P::opt("m", K::M),
            P::opt("dax", K::Dax),
            P::opt("culture", K::Text),
            P::opt("encoding", K::Text),
            P::opt("delimiter", K::Text),
            P::opt("types", K::Json),
            P::opt("data_root", K::Path),
        ],
    },
    Command {
        id: "table.remove",
        label: "Remove a table with its relationships and row filters",
        params: "{name, force?: bool}: refused when DAX expressions (of other tables, row filters, report \
                 measures) use the table or its columns and measures, listing them; `force` removes it anyway \
                 and leaves them as they are (`used_by`). Returns the removed relationships and `broken`, the \
                 expressions that no longer validate. Column variations that point to the table (auto \
                 date/time) are removed first (`removed_variations`)",
        run: crate::model_props::table_remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Delete table", "delete"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("name", K::Name(Obj::Table)), P::flag("force", false)],
    },
    Command {
        id: "table.rename",
        label: "Rename a table (relationships, roles and every DAX expression follow)",
        params: "{name, new_name, update_dax?: bool (default true), update_report?: bool}: rewrites the \
                 references in measures, calculated columns and tables, row filters, KPIs, format string and \
                 detail rows expressions, calculation items and report measures (`dax_rewritten`; \
                 `'Old'[x]` and `Old[x]` alike, strings and comments untouched; M queries are not DAX and \
                 are left alone); returns `broken`, the expressions that no longer validate",
        run: edit::table_rename,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Rename table", "rename"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Name(Obj::Table)),
            P::req("new_name", K::Text),
            P::flag("update_dax", true),
            P::flag("update_report", false),
        ],
    },
    Command {
        id: "table.set",
        label: "Change a table's description, visibility or data category (mark it as a date table)",
        params: "{name, description?: string|null, hidden?: bool, data_category?: string|null, key_column?: string|null, row_label?: string|null}: data_category \"Time\" with key_column marks a date table (the column gets isKey); the column must be a date/time column whose values are unique, not blank, one per day without gaps and at one time of day (checked when the session has the data: `data_checked`); leaving \"Time\" clears the key. Outside a date table, key_column moves isKey to that column (unique, non-blank values when there is data) and null clears it; row_label moves isDefaultLabel (the row label) to that column, null clears it. Returns {table, description, hidden, data_category, key_column, row_label, data_checked}",
        run: edit::table_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Table, "Properties", "Table properties", "settings"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Name(Obj::Table)),
            P::opt("description", K::Text),
            P::opt("hidden", K::Bool),
            P::opt("data_category", K::Text),
            P::opt("key_column", K::Name(Obj::Column)),
            P::opt("row_label", K::Name(Obj::Column)),
        ],
    },
    Command {
        id: "model.set_properties",
        label: "Set the same properties on one or several tables, columns, measures and hierarchies, or relationships (the Properties pane's multi-selection, the Data pane's Unhide all)",
        params: "{objects: [{table} | {table, column} | {table, measure} | {table, hierarchy} | {relationship: its name}] (1 to \
                 10000, each once), props: {description?: string|null, hidden?: bool, synonyms?: \
                 [string] (Q&A terms in the model culture's linguistic schema; not hierarchies), \
                 display_folder? (columns, measures and hierarchies), format_string? (columns and \
                 measures), data_category?: string|null, summarize_by?, sort_by_column?: string|null \
                 (columns), storage_mode?: import|directQuery|dual (tables), active?: bool, cross_filter?: single|both, \
                 security_filtering?: single|both|none (relationships)}, force?: bool}: every \
                 object gets the same values through its own setter (table.set, column.set, \
                 measure.set, hierarchy.set, table.set_storage_mode, relationship.set), so their checks apply; a property that does not apply to one \
                 of the objects is refused. All or nothing, one undo step. Returns {objects, props, \
                 warnings}",
        run: crate::set_properties::set_properties,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Set properties of the selection", "settings"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("objects", K::Json),
            P::req("props", K::Json),
            P::flag("force", false),
        ],
    },
    Command {
        id: "model.replace_dax",
        label: "Find and replace in the DAX of measures, calculated columns and calculated tables (and optionally calculation items, KPIs, functions)",
        params: "{find (1 to 10000 characters), replace, regex?: bool (the regex crate's syntax; the replacement takes $1, ${name}), match_case?: bool, whole_word?: bool (no letter, digit or underscore next to the match), scope?: {kinds?: [measure|calculated_column|calculated_table|calculation_item|kpi|function|format_string|detail_rows|row_filter] (default the first three), tables?: [string], display_folders?: [string] (a folder and the folders inside it), name?: string (part of the object's name)}, objects?: [{kind, table, name, measure?}] (only these, as the preview lists them), preview?: bool, force?: bool}: the text is searched as text (strings and comments too). Every new expression is validated with the DAX binder against the model with all the changes; apply refuses, naming the objects, when one gets an error it did not have (unless force); one left with some of its old errors is changed and named in `warnings`, so several broken names are replaced one call each. At most 10000 objects, expressions up to 1 MB. One undo step, all or nothing; a preview changes nothing. Returns {preview, objects: [{kind, table, name, measure?, label, matches, before, after, spans_before, spans_after (byte ranges of the matches and of their replacements), valid, diagnostics?}], changed, matches, invalid, warnings?}",
        run: crate::replace_dax::replace_dax,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Model, "Calculations", "Find and replace in DAX", "search"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("find", K::Text),
            P::req("replace", K::Text),
            P::flag("regex", false),
            P::flag("match_case", false),
            P::flag("whole_word", false),
            P::opt("scope", K::Json),
            P::opt("objects", K::Json),
            P::flag("preview", false),
            P::flag("force", false),
        ],
    },
    Command {
        id: "measure.from_template",
        label: "New measures from a template: one measure per chosen base measure, from a DAX template with placeholders",
        params: "{measures: [name] (1 to 1000 base measures), template?: ytd|mtd|previous_year|year_over_year_percent (BIcraft's ready templates) | expression?: DAX with {measure} (the base measure's name, `]` doubled), {table} (its table, `'` doubled), {date} (the date column), name?: pattern such as \"{measure} YTD\" (needed with expression; a template has its own), table?: target table (default each base measure's), display_folder?: string (absent: the base measure's; empty: none), format_string?: string (absent: the base measure's, or the template's own; empty: none), date_column?: 'Date'[Date] (default the key column of the one table marked as a date table), on_conflict?: refuse|skip (a name already taken), preview?: bool, force?: bool}: every new expression is validated with the DAX binder; one undo step, all or nothing. Returns {preview, created: [{table, measure, base, expression, format_string, display_folder, valid, diagnostics?}], skipped: [{measure, base, reason}], invalid, warnings?}",
        run: crate::measure_template::from_template,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Model, "Calculations", "Measures from a template", "measure"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("measures", K::List),
            P::opt("template", K::Enum(crate::measure_template::TEMPLATE_IDS)),
            P::opt("expression", K::Dax),
            P::opt("name", K::Text),
            P::opt("table", K::Name(Obj::Table)),
            P::opt("display_folder", K::Text),
            P::opt("format_string", K::Text),
            P::opt("date_column", K::Field),
            P::opt("on_conflict", K::Enum(crate::measure_template::ON_CONFLICT)),
            P::flag("preview", false),
            P::flag("force", false),
        ],
    },
    Command {
        id: "table.set_storage_mode",
        label: "Set a table's storage mode: Import, DirectQuery or Dual (composite models)",
        params: "{table, mode: \"import\"|\"directQuery\"|\"dual\", dual_related?: bool (with import: the \
                 DirectQuery tables reached through the one side of its relationships become Dual, as \
                 Desktop's dialog offers)}: writes every partition's `mode`. Refused for a calculated \
                 table (always Import), a table with an incremental refresh policy, a non-M partition, \
                 a source with no connector (Enter data, #table: Import only), and an Import table \
                 whose rows a PBIX stores (Desktop changes only DirectQuery tables). Warns about the \
                 relationships that become limited (Import and DirectQuery tables are in different \
                 source groups) and Dual on a table on the many side. BIcraft evaluates a DirectQuery table once \
                 view.set_direct_query allows its connector; until then it is \"not evaluated: DirectQuery\" in visuals. Returns {table, \
                 mode, previous_mode, set_to_dual, dual_candidates, limited_relationships}. One undo step",
        run: crate::storage_mode::table_set_storage_mode,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Properties pane", "Storage mode", "server"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("mode", K::Enum(crate::storage_mode::MODES)),
            P::flag("dual_related", false),
        ],
    },
    Command {
        id: "table.set_refresh_policy",
        label: "Set a table's incremental refresh policy (archive and refresh periods, detect data changes, real time)",
        params: "{table, store: {n, unit: day|month|quarter|year} (Archive data starting n units before \
                 the refresh date), refresh: {n, unit} (Incrementally refresh data starting n units \
                 before the refresh date), detect_changes?: column (a date/time column whose maximum \
                 per period is polled), only_complete_periods?: bool, realtime?: bool (the latest data \
                 in real time with DirectQuery: a hybrid table; turns only_complete_periods on)}: writes \
                 the table's TMSL `refreshPolicy` (TMDL, TMSL, PBIX). Needs the RangeStart and RangeEnd \
                 Date/Time parameters (names case-sensitive), an Import table and a Power Query filter \
                 step on both; the error lists what is missing. Raises the compatibility level to 1550 \
                 (1565 for real time). The table keeps its partitions until a refresh applies the policy: the \
                 service's, or model.refresh {apply_refresh_policy: true}. One undo step",
        run: crate::refresh_policy::table_set_refresh_policy,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Incremental refresh", "calendar"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("store", K::Json),
            P::req("refresh", K::Json),
            P::opt("detect_changes", K::Name(Obj::Column)),
            P::flag("only_complete_periods", false),
            P::flag("realtime", false),
        ],
    },
    Command {
        id: "table.remove_refresh_policy",
        label: "Remove a table's incremental refresh policy",
        params: "{table}: removes the table's `refreshPolicy`; a table whose partitions are the policy's ranges \
                 gets one partition again, with the query. One undo step",
        run: crate::refresh_policy::table_remove_refresh_policy,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Remove incremental refresh", "delete"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("table", K::Name(Obj::Table))],
    },
    Command {
        id: "table.set_aggregations",
        label: "Manage aggregations: map an aggregation table's columns to the detail table's columns they summarize",
        params: "{table (the aggregation table), columns: [{column, summarization: groupBy|sum|min|max|\
                 count|countTableRows|none, base_table?, base_column?}] (each column once; none or an \
                 empty summarization removes the column's mapping; the columns not listed keep theirs), \
                 precedence?: integer >= 0 (the aggregation table's precedence: a higher one is tried \
                 first)}: writes each column's TMSL `alternateOf` (`baseColumn` {table, column}, or \
                 `baseTable` for Count table rows; TMDL, TMSL, PBIX). Refused, as Desktop's dialog does \
                 (Microsoft Learn, User-defined aggregations): a summarization without its detail table \
                 and column (Count table rows: a table, no column); a detail table that is the \
                 aggregation table, is Import (it must be DirectQuery) or has aggregations itself, or an \
                 aggregation table another table's aggregations use (chained aggregations); a detail \
                 column of another data type (Group by, Sum, Min, Max); Count and Count table rows on a \
                 column that is not a whole number; two entries with the same summarization, detail \
                 table and detail column. Hides the aggregation table, as Desktop does, and raises the \
                 compatibility level to 1460. Returns {table, aggregations: {column: {summarization, \
                 base_table, base_column}}, precedence, hidden}. One undo step",
        run: crate::user_aggs::table_set_aggregations,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Manage aggregations", "layers"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("columns", K::Json),
            P::opt("precedence", K::Integer),
        ],
    },
    Command {
        id: "partition.set",
        label: "Replace a partition's source (M or DAX) in place, keeping the table, columns, relationships and measures",
        params: "{table, partition? (name; default: the table's only partition), expression, expected_expression? (as \
                 measure.set), kind?: \
                 \"m\"|\"calculated\" (default: the partition's), mode?: import|directQuery|dual, force?: \
                 bool, new_name?: string, update_report?: bool, update_dax?: bool, format_dax?: bool (kind \
                 calculated; as measure.add)}: M is checked without \
                 running it (m.validate: syntax errors and undefined names refuse unless force; \
                 connectors are fine), DAX is bound as a calculated table. The partition keeps its \
                 name. An M table's columns are not changed; a calculated table's new expression gives \
                 its columns, as Power BI Desktop re-derives them (evaluated over the session's data: a \
                 column of the same source or name keeps its properties, others are added, data \
                 columns the expression no longer gives are removed with their relationships; `columns: {added, \
                 removed, retyped}`; kept, with a note, when the expression cannot be evaluated). \
                 `new_name` also renames the table as table.rename does, in the same undo step \
                 (`renamed`). On a PBIX with data, file.save \
                 reloads the table with the new source, so a source bicraft cannot run (a connector) \
                 is refused: edit a PBIP instead. Returns previous_expression and m_diagnostics",
        run: crate::partition::partition_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Edit partition", "edit"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::opt("partition", K::Name(Obj::Partition)),
            P::req("expression", K::Code),
            P::opt("kind", K::Enum(&["m", "calculated"])),
            P::opt("mode", K::Enum(MODES)),
            P::flag("force", false),
            P::opt("new_name", K::Text),
            P::flag("update_dax", true),
            P::flag("update_report", false),
        ],
    },
    Command {
        id: "table.set_partition",
        label: "Same as partition.set",
        params: "as partition.set",
        run: crate::partition::partition_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Edit partition (table.set_partition)", "edit"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::opt("partition", K::Name(Obj::Partition)),
            P::req("expression", K::Code),
            P::opt("kind", K::Enum(&["m", "calculated"])),
            P::opt("mode", K::Enum(MODES)),
            P::flag("force", false),
            P::opt("new_name", K::Text),
            P::flag("update_dax", true),
            P::flag("update_report", false),
        ],
    },
    Command {
        id: "partition.add",
        label: "Add a partition to a table, checked like partition.set",
        params: "{table, name? (default <table>-<n>), expression, kind?: \"m\"|\"calculated\" (default: \
                 the kind of the table's partitions), mode?, force?}: a calculated table has one partition",
        run: crate::partition::partition_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "New partition", "plus"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::opt("name", K::Text),
            P::req("expression", K::Code),
            P::opt("kind", K::Enum(&["m", "calculated"])),
            P::opt("mode", K::Enum(MODES)),
            P::flag("force", false),
        ],
    },
    Command {
        id: "partition.remove",
        label: "Remove a partition of a table that has several",
        params: "{table, name}",
        run: crate::partition::partition_remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Delete partition", "delete"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("name", K::Name(Obj::Partition)),
        ],
    },
    Command {
        id: "expression.add",
        label: "Add a shared M expression (a query or parameter that tables' queries can use)",
        params: "{name, expression, kind?: \"m\", description?, query_group?, force?}: checked like \
                 partition.set; names are unique across tables and shared expressions; gets Desktop's \
                 PBI_ResultType annotation when the text tells the result type",
        run: crate::partition::expression_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("New query", "plus"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Text),
            P::req("expression", K::M),
            P::opt("kind", K::Enum(&["m"])),
            P::opt("description", K::Text),
            P::opt("query_group", K::Text),
            P::flag("force", false),
        ],
    },
    Command {
        id: "expression.set",
        label: "Change a shared M expression's text, description or query group",
        params: "{name, expression?, description?: string|null, query_group?: string|null, force?}: on a \
                 PBIX with data, refused when a loaded table's query uses the expression",
        run: crate::partition::expression_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Edit query", "edit"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Name(Obj::Expression)),
            P::opt("expression", K::M),
            P::opt("description", K::Text),
            P::opt("query_group", K::Text),
            P::flag("force", false),
        ],
    },
    Command {
        id: "expression.rename",
        label: "Rename a shared M expression; the M queries that use it follow",
        params: "{name, new_name, update_m?: bool (default true)}: rewrites the references in other M \
                 queries (`m_rewritten`; `m_not_rewritten`: queries that do not parse); on a PBIX with \
                 data, refused when a loaded table whose source bicraft cannot run uses it",
        run: crate::partition::expression_rename,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Rename query", "rename"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Name(Obj::Expression)),
            P::req("new_name", K::Text),
            P::flag("update_m", true),
        ],
    },
    Command {
        id: "expression.remove",
        label: "Remove a shared M expression",
        params: "{name, force?: bool}: refused while M queries use it (listed), unless force (`used_by`)",
        run: crate::partition::expression_remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Delete query", "delete"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("name", K::Name(Obj::Expression)), P::flag("force", false)],
    },
    Command {
        id: "function.add",
        label: "Add a DAX user-defined function to the model",
        params: "{name, expression?: \"(params) => body\" | body?: string with parameters?: [{name, type?: \
                 AnyVal|Scalar|Table|AnyRef|CalendarRef|ColumnRef|MeasureRef|TableRef, subtype?: \
                 Variant|Int64|Decimal|Double|String|DateTime|Boolean|Numeric, mode?: val|expr, default?: \
                 DAX}], description?, hidden?: bool, force?}: names have letters, digits, underscores and \
                 periods (namespaces) and are not built-in functions; the definition is validated as \
                 `DEFINE FUNCTION name = …` against the model (`force` keeps invalid DAX); recursion is \
                 refused; raises the compatibility level to 1702. Returns {function: {name, expression, \
                 parameters: [{name, type, subtype, mode, default}], body}}",
        run: crate::udf::function_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "New function", "calculator"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Text),
            P::opt("expression", K::Dax),
            P::opt("parameters", K::Json),
            P::opt("body", K::Dax),
            P::opt("description", K::Text),
            P::flag("hidden", false),
            P::flag("force", false),
        ],
    },
    Command {
        id: "function.set",
        label: "Change a DAX user-defined function: its definition, parameters, body, description or hidden",
        params: "{name, expression? | parameters? and/or body? (the part left out is kept), description?: \
                 string|null, hidden?: bool, force?}: validated like function.add; the DAX that calls it \
                 and no longer validates is listed in `broken`",
        run: crate::udf::function_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Edit function", "edit"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Text),
            P::opt("expression", K::Dax),
            P::opt("parameters", K::Json),
            P::opt("body", K::Dax),
            P::opt("description", K::Text),
            P::opt("hidden", K::Bool),
            P::flag("force", false),
        ],
    },
    Command {
        id: "function.rename",
        label: "Rename a DAX user-defined function; the calls in the model's DAX follow",
        params: "{name, new_name}: rewrites `name(` calls in measures, columns, tables, row filters, \
                 calculation items and other functions (`calls_rewritten`), and in the report-level \
                 measures (`report_calls_rewritten`)",
        run: crate::udf::function_rename,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Rename function", "rename"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("name", K::Text), P::req("new_name", K::Text)],
    },
    Command {
        id: "function.references",
        label: "Find where a DAX user-defined function is called, or where one of its parameters is used",
        params: "{name, parameter?}: every call of the function in the model's DAX and the report-level \
                 measures; with `parameter`, its uses in the function's definition. Returns {function, \
                 references: [{kind, table, name, measure?, line, column, text (its line)}], count, and \
                 with parameter: parameter, declared (its declaration, the same shape)}. Read-only",
        run: |s, p| crate::udf_refs::function_references(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::menu(Menu::ModelObject, "Find references", "search"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("name", K::Text), P::opt("parameter", K::Text)],
    },
    Command {
        id: "function.rename_parameter",
        label: "Rename a parameter of a DAX user-defined function, in its definition and its doc comment",
        params: "{name, parameter, new_name}: the declaration, every use in the body and the `@param` tag of \
                 the description follow; the callers pass arguments by position and do not change. \
                 Refused when new_name is reserved, another parameter, or a variable or name the body \
                 uses. Returns {function, parameter, renamed, uses_rewritten, doc_updated}",
        run: crate::udf_refs::rename_parameter,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Rename parameter", "rename"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Text),
            P::req("parameter", K::Text),
            P::req("new_name", K::Text),
        ],
    },
    Command {
        id: "function.remove",
        label: "Remove a DAX user-defined function",
        params: "{name, force?: bool}: refused while DAX calls it (listed), unless force (`used_by`)",
        run: crate::udf::function_remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Delete function", "delete"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("name", K::Text), P::flag("force", false)],
    },
    Command {
        id: "tmdl.script",
        label: "Script model objects as a TMDL createOrReplace script (the TMDL view's Script TMDL)",
        params: "{objects?: [{kind: model|table|column|measure|hierarchy|partition|function|expression|\
                 relationship|role|perspective|culture, name, table? (column, measure, hierarchy, \
                 partition)}] (default: the whole model)}: returns {script, count} (count: the \
                 objects scripted); a table's members are scripted under `ref table`. Read-only",
        run: |s, p| crate::tmdl_script::tmdl_script(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Script TMDL", "file"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::opt("objects", K::Json)],
    },
    Command {
        id: "tmdl.format",
        label: "Lay a TMDL script out anew (the TMDL view's Format), as Script TMDL writes one",
        params: "{script: string}: the script read and each object it declares written back by the \
                 TMDL writer (tabs, one blank line between objects, the writer's order of \
                 properties); a script holding a database or model entry is written as Script model \
                 writes the whole model. The result is read again and must declare the same objects \
                 with the same definitions, else an error and nothing changed; a script that does \
                 not parse is an error with `line L, column C`. Returns {script, changed}. Read-only",
        run: |s, p| crate::tmdl_script::tmdl_format(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::pane("TMDL view", "Format TMDL script", "format"),
        shortcut: None,
        enabled: &[],
        form: &[P::req("script", K::Code)],
    },
    Command {
        id: "tmdl.apply",
        label: "Apply a TMDL script to the model (createOrReplace), in one undo step",
        params: "{script: string, force?: bool, upgrade?: bool (default true)}: the script starts with `createOrReplace`; each object it \
                 declares replaces the model's object of that kind and name with all its descendants, \
                 or is added; members under `ref table T` replace or add T's columns, measures, \
                 hierarchies and partitions, and what is under any other `ref` is applied alone (a KPI, an \
                 annotation, a perspective's column). What cannot be applied, all of it told, a script that does not parse, an unknown `ref` table, or DAX \
                 that does not validate (unless force), and a relationship, a sort-by column, a hierarchy \
                 level or a role the script would leave without its table or column, change nothing: the error lists `line L, column \
                 C: message` positions in the script. Returns {applied: [{kind, name, table?, action: \
                 added|replaced|renamed}], removed? (the objects a replaced parent no longer has), warnings, \
                 diagnostics}. A script holding objects the model's compatibility level does not know \
                 raises it (said in warnings); with `upgrade` false it is refused, naming them",
        run: crate::tmdl_script::tmdl_apply,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("TMDL view", "Apply TMDL script", "play"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("script", K::Code),
            P::flag("force", false),
            P::flag("upgrade", true),
        ],
    },
    Command {
        id: "tmdl.check",
        label: "Check a TMDL script without applying it: its problems and what Apply would change (the TMDL view's Problems and Preview)",
        params: "{script: string}: the script read and merged into a copy of the model as tmdl.apply \
                 does, nothing changed. Returns {problems: [{severity: error|warning, line, column, end_line?, end_column? (where a DAX diagnostic ends), \
                 message, object?}] (a parse error, an unknown `ref`, an object that cannot be \
                 applied, the DAX diagnostics of every object it touches), applies: bool (whether \
                 Apply would succeed without force), changes: [{kind, name, table?, action: \
                 added|replaced|renamed|removed, unchanged?: true (replaced by the same), from?, \
                 before?, after?}] (before and after: the object scripted from the model as it is and \
                 as Apply would leave it), notes, compatibility?: {current, required, objects: \
                 [{object, level, line, column}]} (the script needs a higher compatibility level)}. \
                 Read-only",
        run: |s, p| crate::tmdl_script::tmdl_check(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::pane("TMDL view", "Preview TMDL script", "compare"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("script", K::Code)],
    },
    Command {
        id: "tmdl.scripts",
        label: "The TMDL view's script tabs of the open file",
        params: "{}: returns {tabs: [{name, text}], default_tab, saved_in: project|session, dirty, \
                 generation, error}: what file.open read from a PBIP project's TMDLScripts folder (one \
                 .tmdl file per tab, .pbi/tmdlscripts.json for the order and the tab shown; \
                 docs/formats/tmdl-view.md), as tmdl.set_scripts changed it. `saved_in` is session \
                 for a PBIX, PBIT or model.bim (the tabs are not written into those); `generation` \
                 changes with every file.open",
        run: |s, p| crate::dax_queries::tmdl_scripts(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("TMDL script tabs", "list"),
        shortcut: None,
        enabled: &[],
        form: &[],
    },
    Command {
        id: "tmdl.set_scripts",
        label: "Set the TMDL view's script tabs that the next save writes into the project",
        params: "{tabs: [{name: string, text?: string}], default_tab?: string}: replaces the open \
                 file's TMDL script tabs (at most 1000; each name a valid file name on Windows and \
                 Linux, unique ignoring case, at most 200 characters; each text at most 16 MiB). An \
                 unsaved change (`dirty.queries` of the snapshot), not a model edit and no undo step: \
                 file.save writes them into a PBIP project's TMDLScripts folder (one `<name>.tmdl` \
                 file per tab, removing the files of closed tabs, and .pbi/tmdlscripts.json), \
                 file.save_as and project.new into the new project; a PBIX, PBIT or model.bim keeps \
                 them for the session. Returns {tabs, changed, dirty, saved_in}",
        run: crate::dax_queries::tmdl_set_scripts,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Keep TMDL script tabs", "save"),
        shortcut: None,
        enabled: &[],
        form: &[P::req("tabs", K::Json), P::opt("default_tab", K::Text)],
    },
    Command {
        id: "sources.list",
        label: "List the data sources of the model's Power Query (M): files, folders, databases, Databricks, web, with their literal arguments",
        params: "{}: every call of a source function (File.Contents, Folder.Files, Excel.Workbook, \
                 Csv.Document, Sql.Database, Databricks.Catalogs, Web.Contents, SharePoint.Files, \
                 OData.Feed, PostgreSQL.Database, MySQL.Database, …) in M partitions and shared expressions, found \
                 without running the M. Returns {sources: [{object: {kind: partition|expression, table?, \
                 partition?, name?}, function, format? (the Excel.Workbook/Csv.Document/… reading it), \
                 span: {start, end} (bytes of the M text), line, column, arguments: [{role: \
                 path|folder|server|database|host|http_path|url|account|warehouse|connection_string|content, \
                 form: literal|step_literal|parameter|query|step|name|concat|call|computed, value?, \
                 name?, parts?, span, line, column}]}], parameters: [{name, type, value, used_as, \
                 allowed?}], summary, unparsed: [{object, error}]}. Read-only (docs/guide/sources-env.md)",
        run: |s, p| crate::sources::sources_list(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Data sources", "server"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[],
    },
    Command {
        id: "source.export_pbids",
        label: "Export a query's data source as a Power BI data source file (.pbids), which opens Get data on it",
        params: "{path: string (.pbids), query?: string (a table or shared query that reads one source; needed \
                 when the model has several), mode?: \"Import\"|\"DirectQuery\" (Desktop asks when it is not \
                 given), overwrite?: bool}: the server and database, path or URL of the query's source function \
                 (literals, steps and text parameters) under the protocol Microsoft Learn documents for it; \
                 a computed argument or a source without a protocol is refused. The file holds no credential. \
                 Returns {path, bytes, protocol, mode, notes}",
        run: crate::pbids::export,
        server: ServerPolicy::paths(&[PathParam::one("path")]),
        replay: Replay::Skip,
        place: Place::palette("Export a data source file", "export"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("path", K::Path),
            P::opt("query", K::Text),
            P::opt("mode", K::Enum(&["Import", "DirectQuery"])),
            P::flag("overwrite", false),
        ],
    },
    Command {
        id: "sources.rebase",
        label: "Rewrite the model's source paths from one root folder to another (optionally relative to a text parameter), and map servers, databases, Databricks hosts and URLs",
        params: "{from?: string, to?: string, param?: string, servers?: {old: new}, databases?: {old: \
                 new}, hosts?: {old: new}, http_paths?: {old: new}, urls?: {old prefix: new prefix}, \
                 dry_run?: bool}: paths under `from` (whole folder names; Windows drive and UNC paths \
                 without regard to case, `\\` and `/` alike; POSIX paths exactly) move under `to`. With \
                 `param`, they become `param & \"rest\"` and the text parameter `param` is set to `to` \
                 (default `from`) with a trailing separator, added when missing (IsParameterQuery, \
                 Type Text). Servers, databases and hosts match exactly (case-insensitive), URLs by \
                 prefix. Only literals are rewritten: a literal argument, a step bound to a literal, \
                 the leading literal of `&`, a text parameter's value (paths: anywhere; servers and \
                 the rest: where the sources use it); computed arguments are listed in `unchanged`, \
                 never guessed. The M text outside the rewritten literals stays byte for byte. One \
                 edit (one edit.undo step); `dry_run` returns the same result without changing \
                 anything. Returns {dry_run, changed, changes: [{object, function, role, form, before, \
                 after, span, m_before, m_after, relative_to?}], parameters: [{name, before, after, \
                 m_before, m_after}], added_parameter, unchanged: [{object, function, role, reason}], \
                 warnings, reloaded?, rows_kept?}. On a PBIX that stores data, tables that read files are loaded \
                 again from where the paths lead now (`reloaded`: as query.apply answers), and nothing changes when \
                 one is not found. An edit reads no database: where a table moved reads one, each table keeps its \
                 rows (`rows_kept`, its names), said to be older than the model until a model.refresh",
        run: crate::sources::sources_rebase,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Home, "Queries", "Change sources", "link"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("from", K::Text),
            P::opt("to", K::Text),
            P::opt("param", K::Text),
            P::opt("servers", K::Json),
            P::opt("databases", K::Json),
            P::opt("hosts", K::Json),
            P::opt("http_paths", K::Json),
            P::opt("urls", K::Json),
            P::flag("dry_run", false),
        ],
    },
    Command {
        id: "env.apply",
        label: "Apply an environment profile of bicraft.env.yaml: parameter values, path roots, server/database/host/URL mappings, in one edit",
        params: "{profile: string, env_file?: string|object (a profile file .yaml/.yml/.json, or the \
                 profiles inline; default bicraft.env.yaml, .yml or .json next to the project), \
                 dry_run?: bool}: the profile's `parameters` are typed against each parameter's Type \
                 (Text, Number, Logical, Date YYYY-MM-DD, DateTime, Time, Any) and its list of allowed \
                 values; `paths`, `servers`, `databases`, `hosts`, `http_paths`, `urls` rewrite \
                 literals as sources.rebase does. An unknown profile, a name that is not a \
                 parameter or a value of the wrong type refuses the whole profile. One edit; \
                 `dry_run` previews. Returns sources.rebase's result plus {profile, env_file} \
                 (docs/guide/sources-env.md)",
        run: crate::envprofile::env_apply,
        server: ServerPolicy::paths(&[PathParam::many("env_file")]),
        replay: Replay::Copy,
        place: Place::ribbon(Tab::Analyze, "BIcraft deployment", "Apply environment", "server"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("profile", K::Name(Obj::Profile)),
            P::opt("env_file", K::Paths),
            P::flag("dry_run", false),
        ],
    },
    Command {
        id: "env.list",
        label: "List the environment profiles of the project's profile file",
        params: "{env_file?: string|object (as for env.apply)}: returns {env_file, count, profiles: [{name, description, parameters (how many it sets)}]}. Read-only",
        run: |s, p| crate::envprofile::env_list(s, p),
        server: ServerPolicy::paths(&[PathParam::many("env_file")]).read_only(),
        replay: Replay::Skip,
        place: Place::palette("Environment profiles", "list"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::opt("env_file", K::Paths)],
    },
    Command {
        id: "env.check",
        label: "Check an environment profile against the model: which sources and parameters it does not cover, which values differ",
        params: "{profile: string, env_file?: string|object (as for env.apply)}: returns {profile, \
                 env_file, ok (no error and every literal source and every parameter the sources \
                 use is covered), errors, parameters: [{name, type, current, target?, status: \
                 same|differs|covered|not_covered, used_as}], sources: [{object, function, role, \
                 status: same|differs|covered|not_covered|computed, before?, after?, value?, \
                 reason?}], summary, warnings}. Read-only",
        run: |s, p| crate::envprofile::env_check(s, p),
        server: ServerPolicy::paths(&[PathParam::many("env_file")]).read_only(),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Analyze, "BIcraft deployment", "Check environment", "check"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("profile", K::Name(Obj::Profile)),
            P::opt("env_file", K::Paths),
        ],
    },
    Command {
        id: "parameter.list",
        label: "List the model's Power Query parameters with their type, current value and allowed values",
        params: "{}: returns {parameters: [{name, type (the parameter's Type, else the value's), value \
                 (as parameter.set takes it: text, number, true/false, a date YYYY-MM-DD, a date and \
                 time YYYY-MM-DDTHH:MM:SS, a time HH:MM:SS; null when written otherwise), m (the \
                 value's M text), editable (a type parameter.set writes), allowed? (the List of \
                 allowed values), description, used_as (the source roles it fills)}]}. Read-only",
        run: |s, p| crate::param_values::parameter_list(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Parameters", "list"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[],
    },
    Command {
        id: "parameter.set",
        label: "Edit parameters: set the current value of the model's Power Query parameters",
        params: "{values: {name: value}, dry_run?: bool}: each value is typed against the \
                 parameter's Type (Text, Number, Logical, Date YYYY-MM-DD, DateTime \
                 YYYY-MM-DDTHH:MM:SS, Time HH:MM:SS, Any) and its list of allowed values, as \
                 env.apply types a profile's; a name that is not a parameter or a wrong value \
                 refuses them all. Only the value's literal is rewritten, the rest of the M text \
                 stays. One edit; `dry_run` previews. Returns {dry_run, changed, parameters: \
                 [{name, type, before, after, m_before, m_after}], warnings}; the tables that use \
                 them load the new values at the next refresh",
        run: crate::param_values::parameter_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Home, "Queries", "Edit parameters", "edit"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("values", K::Json), P::flag("dry_run", false)],
    },
    Command {
        id: "column.add",
        label: "Add a data column or a calculated column",
        params: "{table, name, data_type: string|int64|double|decimal|dateTime|boolean|binary|variant \
                 (optional for a calculated column: its expression's type, text when it depends on the \
                 rows), source_column? (data column, default name), expression? (calculated column, validated \
                 as DAX), format_string?, display_folder?, summarize_by?: none|sum|min|max|count|average|\
                 distinctCount|default, hidden?: bool, description?, force?: bool, plus the column.set \
                 properties sort_by_column?, is_available_in_mdx?, is_key?, data_category?, and format_dax? (as measure.add)}",
        run: crate::model_props::column_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Table, "Calculations", "New column", "column"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("name", K::Text),
            P::req("data_type", K::Enum(DATA_TYPES)),
            P::opt("source_column", K::Text),
            P::opt("expression", K::Dax),
            P::opt("format_string", K::Text),
            P::opt("display_folder", K::Text),
            P::opt("summarize_by", K::Enum(SUMMARIZE_BY)),
            P::flag("hidden", false),
            P::opt("description", K::Text),
            P::flag("force", false),
            P::opt("sort_by_column", K::Name(Obj::Column)),
            P::flag("is_available_in_mdx", true),
            P::flag("is_key", false),
            P::opt("data_category", K::Text),
        ],
    },
    Command {
        id: "column.group",
        label: "New group or bins on a column: a calculated column of named groups of its values, or of bins",
        params: "{table, column, name? (default \"<column> (groups)\" or \"<column> (bins)\"), kind?: \
                 \"list\"|\"bin\" (default: bin for a number or date column without groups), groups?: \
                 [{name, values: [value | null (blank)]}] (list: values of the column's type, dates as \
                 YYYY-MM-DD), other?: bool (list, default true: the values no group lists go to \"Other\", \
                 else keep their own value; a blank no group lists is \"(Blank)\"), bin_size?: number (> 0; \
                 a date's whole number of units, default 1), bin_count?: integer (that many equal bins \
                 between the column's minimum and maximum, computed by the DAX, numbers and dates alike; \
                 a date count takes no unit), unit?: \
                 \"number\"|\"year\"|\"month\"|\"day\"|\"hour\"|\"minute\"|\"second\" (default: number, year \
                 for a date), replace?: bool (rewrite the group column `name`)}: adds the calculated column \
                 with its SWITCH (list) or bin DAX in Desktop's form, validated, the GroupingMetadata \
                 extended property naming the grouped column and the GroupingDesignState annotation \
                 Desktop's Edit groups reads (a listed blank is a `null` member there), as one edit. Returns \
                 {table, column, grouped_column, kind, expression, data_type, other?, bin_size?, \
                 bin_count?, unit?, warnings, diagnostics}",
        run: crate::groups::group,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Table, "Groups", "Data groups", "group"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("column", K::Name(Obj::Column)),
            P::opt("name", K::Text),
            P::opt("kind", K::Enum(crate::groups::KINDS)),
            P::opt("groups", K::List),
            P::opt("other", K::Bool),
            P::opt("bin_size", K::Number),
            P::opt("bin_count", K::Number),
            P::opt("unit", K::Enum(crate::groups::UNITS)),
            P::opt("replace", K::Bool),
        ],
    },
    Command {
        id: "visual.group_points",
        label: "Group data: a list group of the category values of the data points selected in a visual",
        params: "{page, visual, points?: [[{c, v}]] (the points as view.interact `select` takes them; \
                 without them, the page's data-point selection in that visual, Ctrl+click), point?: \
                 [{c, v}] (the point right-clicked, when nothing is selected in the visual), name? (the group column; \
                 default the group of that column the visual shows as a GroupRef, else a free \"<column> (groups)\", \
                 \"<column> (groups) 2\", ...), group? (the group's name, default its values joined with \" & \"), \
                 other?: bool (as column.group; default true, or the existing group column's)}: as Power BI \
                 Desktop offers it, the points are of one column, or of one column and a group of it the visual \
                 shows; not on a table or a matrix, nor on a true/false column. Runs column.group with a list \
                 group of the points' values of the column (a blank is a member). When the group column already \
                 groups that column, the new group joins its groups: its values leave the groups that listed \
                 them, a group of the same name takes them, and the visual is unchanged. A new group column \
                 goes in the visual as a GroupRef: a chart that shows the column in Category with an empty \
                 legend (Series) takes it as its legend; elsewhere it takes the grouped column's place in each \
                 role of the visual that shows it. The visual's point selection is cleared. One undo step. \
                 Returns column.group's result with {group, values, bound: the roles changed}",
        run: crate::groups::group_points,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Copy,
        place: Place::menu(Menu::Visual, "Group data", "group"),
        shortcut: None,
        enabled: &[Need::Model, Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("points", K::Json),
            P::opt("point", K::Json),
            P::opt("name", K::Text),
            P::opt("group", K::Text),
            P::opt("other", K::Bool),
        ],
    },
    Command {
        id: "visual.include",
        label: "Include: keep only the data points picked in a visual (a visual-level Include filter)",
        params: "{page, visual, points?: [[{c, v}]] (the points as view.interact `select` takes them; \
                 without them, the page's data-point selection in that visual, Ctrl+click), point?: \
                 [{c, v}] (the point right-clicked, when nothing is selected in the visual)}: adds a \
                 filter card of type Include whose condition is an `In` over the first point's \
                 grouping columns, one row of values per point (docs/formats/pbir.md, \"Include and \
                 Exclude\"); a second call replaces the card. The visual's point selection is cleared. Returns \
                 visual.filter's result with {points}",
        run: crate::point_filter::visual_include,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Copy,
        place: Place::menu(Menu::Visual, "Include", "filter"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("points", K::Json),
            P::opt("point", K::Json),
        ],
    },
    Command {
        id: "visual.exclude",
        label: "Exclude: remove the data points picked from a visual (a visual-level Exclude filter)",
        params: "{page, visual, points?, point?}: as visual.include, with the `In` under a `Not`: \
                 the points are left out of the visual. Each call adds a card, so a second exclusion \
                 keeps the first. Returns visual.filter's result with {points}",
        run: crate::point_filter::visual_exclude,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Copy,
        place: Place::menu(Menu::Visual, "Exclude", "close"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("points", K::Json),
            P::opt("point", K::Json),
        ],
    },
    Command {
        id: "column.set",
        label: "Change or rename a column (a rename rewrites the DAX that uses it)",
        params: "{table, name, new_name?, data_type?, source_column? (data columns), expression? \
                 (calculated columns), expected_expression? (as measure.set), format_dax? (as measure.add), format_string?, display_folder?, summarize_by?, description? \
                 (string, or null to clear), hidden?: bool, force?: bool, update_dax?: bool (default true), \
                 update_report?: bool}: a rename rewrites every DAX reference to the column \
                 (`dax_rewritten`) and returns `broken`. sort_by_column?: \"Column\"|null (same table; \
                 refused when it has more than one value per value of the column, checked on the data \
                 when there is data, else a warning; no cycles; force applies anyway), \
                 is_available_in_mdx?: bool (false refused while the column is a sort-by column or a \
                 hierarchy level, as the engine does), is_key?: bool (one \
                 per table; unique non-blank values when there is data), data_category?: \
                 Address|Place|City|County|StateOrProvince|PostalCode|Country|Continent|Latitude|Longitude|\
                 WebUrl|ImageUrl|Barcode|null (others kept with a warning)",
        run: crate::model_props::column_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Table, "Columns", "Column properties", "settings"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("name", K::Name(Obj::Column)),
            P::opt("new_name", K::Text),
            P::opt("data_type", K::Enum(DATA_TYPES)),
            P::opt("source_column", K::Text),
            P::opt("expression", K::Dax),
            P::opt("format_string", K::Text),
            P::opt("display_folder", K::Text),
            P::opt("summarize_by", K::Enum(SUMMARIZE_BY)),
            P::opt("description", K::Text),
            P::opt("hidden", K::Bool),
            P::flag("force", false),
            P::flag("update_dax", true),
            P::flag("update_report", false),
            P::opt("sort_by_column", K::Name(Obj::Column)),
            P::opt("is_available_in_mdx", K::Bool),
            P::opt("is_key", K::Bool),
            P::opt("data_category", K::Text),
        ],
    },
    Command {
        id: "column.rename",
        label: "Rename a column; every DAX expression that uses it follows",
        params: "{table, name, new_name, update_dax?: bool (default true), update_report?: bool}: column.set \
                 with only new_name; returns `dax_rewritten` and `broken`",
        run: edit::column_rename,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Rename column", "rename"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("name", K::Name(Obj::Column)),
            P::req("new_name", K::Text),
            P::flag("update_dax", true),
            P::flag("update_report", false),
        ],
    },
    Command {
        id: "column.remove",
        label: "Remove a column with the relationships that use it",
        params: "{table, name, force?: bool}: refused when DAX expressions use the column, listing them; \
                 `force` removes it anyway (`used_by`). Returns the removed relationships and `broken` \
                 expressions. A calculated table's column is removed by rewriting the table's \
                 expression to select the other columns (`expression_rewritten`). Auto date tables only \
                 its variations used go too (`removed_tables`)",
        run: crate::model_props::column_remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Delete column", "delete"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("name", K::Name(Obj::Column)),
            P::flag("force", false),
        ],
    },
    Command {
        id: "measure.add",
        label: "Add a measure",
        params: "{table, name, expression (validated as DAX against the model), format_string?, \
                 display_folder?, description?, hidden?: bool, format_string_definition?: string (dynamic \
                 format string, validated as a scalar DAX expression), data_category?: string (as column.set: ImageUrl, WebUrl, Barcode…; an unknown one is kept with a warning), force?: bool, \
                 format_dax?: bool (the expression laid out as dax.format's formula style)}",
        run: crate::model_props::measure_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Home, "Calculations", "New measure", "measure"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("name", K::Text),
            P::req("expression", K::Dax),
            P::opt("format_string", K::Text),
            P::opt("display_folder", K::Text),
            P::opt("description", K::Text),
            P::flag("hidden", false),
            P::opt("format_string_definition", K::Dax),
            P::opt("data_category", K::Text),
            P::flag("force", false),
        ],
    },
    Command {
        id: "measure.quick",
        label: "New quick measure: an ordinary measure written from a common calculation's DAX template",
        params: "{kind: average_per_category|variance_per_category|max_per_category|min_per_category|\
                 weighted_average_per_category|filtered_value|difference_from_filtered_value|\
                 percentage_difference_from_filtered_value|sales_from_new_customers|year_to_date|\
                 quarter_to_date|month_to_date|year_over_year_change|quarter_over_quarter_change|\
                 month_over_month_change|previous_period|rolling_average|running_total|total_for_category_filtered|\
                 total_for_category_unfiltered|addition|subtraction|multiplication|division|\
                 percentage_difference|correlation_coefficient|star_rating|concatenated_list, params: \
                 {base (a measure `[M]`, a column `T[C]` summed, or `Average(T[C])`…), category?, \
                 weight?, filter? and values? (a column and its values), customer? (a column), date? (a \
                 date column; time intelligence uses its auto date/time table's dates `T[C].[Date]` \
                 when it has one), year_end_month?: 1-12 (year_to_date's fiscal year end, default 12), \
                 period?: day|month|quarter|year, before?, after?, field? (a column), descending?, \
                 second?, max_value?, min_value?, stars?, max_values?, separator?}, table? (default: \
                 the base's table), name? (default from the calculation, made unique)}: adds the \
                 measure, validated as DAX, as one edit (docs/formats/quick-measures.md lists each \
                 calculation's parameters and template). Returns {table, measure, kind, expression, \
                 format_string, warnings (incl. a date column that is neither a marked date table's \
                 nor auto date/time), diagnostics}",
        run: crate::quick::quick,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Home, "Calculations", "Quick measure", "calculator"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("kind", K::Enum(crate::quick::KINDS)),
            P::req("params", K::Json),
            P::opt("table", K::Name(Obj::Table)),
            P::opt("name", K::Text),
        ],
    },
    Command {
        id: "measure.set",
        label: "Change or rename a measure (a rename rewrites the DAX that uses it)",
        params: "{name, table? (checked when given), new_name?, expression?, expected_expression?: string (the \
                 formula the new one was written from: refused, changing nothing, when it is another by \
                 now), format_dax?: bool (as measure.add), format_string?, \
                 display_folder?, description? (string, or null to clear), hidden?: bool, force?: bool, \
                 update_dax?: bool (default true), update_report?: bool}: a rename rewrites every DAX \
                 reference to the measure (`dax_rewritten`) and returns `broken`. \
                 format_string_definition?: string|null sets the dynamic format string (a scalar DAX \
                 expression, validated) or removes it. The engine refuses a measure with both, so the \
                 static format_string is cleared, as in TOM, and removing it leaves no format string \
                 unless format_string is passed in the same call (format_string alone on a measure \
                 with a dynamic one is refused). data_category?: string|null sets the measure's data category (as column.set: ImageUrl draws its text as an image in tables and matrices; an unknown one is kept with a warning) or clears it",
        run: crate::model_props::measure_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Measure, "Properties", "Measure properties", "settings"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Name(Obj::Measure)),
            P::opt("table", K::Name(Obj::Table)),
            P::opt("new_name", K::Text),
            P::opt("expression", K::Dax),
            P::opt("format_string", K::Text),
            P::opt("display_folder", K::Text),
            P::opt("description", K::Text),
            P::opt("hidden", K::Bool),
            P::flag("force", false),
            P::flag("update_dax", true),
            P::flag("update_report", false),
            P::opt("format_string_definition", K::Dax),
            P::opt("data_category", K::Text),
        ],
    },
    Command {
        id: "measure.rename",
        label: "Rename a measure; every DAX expression that uses it follows",
        params: "{name, new_name, table? (checked when given), update_dax?: bool (default true), \
                 update_report?: bool}: measure.set with only new_name; returns `dax_rewritten` and `broken`",
        run: edit::measure_rename,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Rename measure", "rename"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Name(Obj::Measure)),
            P::req("new_name", K::Text),
            P::opt("table", K::Name(Obj::Table)),
            P::flag("update_dax", true),
            P::flag("update_report", false),
        ],
    },
    Command {
        id: "measure.remove",
        label: "Remove a measure",
        params: "{name, force?: bool}: refused when DAX expressions use the measure, listing them; `force` \
                 removes it anyway (`used_by`). Returns `broken`, the expressions that no longer validate",
        run: edit::measure_remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Delete measure", "delete"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("name", K::Name(Obj::Measure)), P::flag("force", false)],
    },
    Command {
        id: "measure.move",
        label: "Move a measure to another table",
        params: "{name, to_table, force?: bool, update_dax?: bool (default true: Table[Measure] references \
                 follow), update_report?: bool (default false; true rewrites the visuals and filters that \
                 use it)}",
        run: edit::measure_move,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Measure, "Structure", "Home table", "table"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Name(Obj::Measure)),
            P::req("to_table", K::Name(Obj::Table)),
            P::flag("force", false),
            P::flag("update_dax", true),
            P::flag("update_report", false),
        ],
    },
    Command {
        id: "hierarchy.add",
        label: "Add a user hierarchy (drill-down levels) to a table",
        params: "{table, name, levels: [column name | {name?, column}] (top level first), hidden?: bool, description?, display_folder?}: every level is a column of the table with an attribute hierarchy; on a PBIX, file.save writes the hierarchy's node table",
        run: crate::hierarchy::hierarchy_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "New hierarchy", "hierarchy"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("name", K::Text),
            P::req("levels", K::List),
            P::flag("hidden", false),
            P::opt("description", K::Text),
            P::opt("display_folder", K::Text),
        ],
    },
    Command {
        id: "hierarchy.remove",
        label: "Remove a user hierarchy",
        params: "{table, name}: its perspective memberships go with it",
        run: crate::hierarchy::hierarchy_remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Delete hierarchy", "delete"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("name", K::Name(Obj::Hierarchy)),
        ],
    },
    Command {
        id: "hierarchy.set",
        label: "Change a user hierarchy: rename it or its levels, reorder or replace its levels, hide it",
        params: "{table, name, new_name?, levels?: [column name | {name?, column}] (the new level layout, top level first; kept columns keep their level's properties), rename_levels?: {old: new}, hidden?: bool, description?: string|null, display_folder?: string|null, update_report?: bool (the visuals, filters and bookmarks that name the hierarchy or a renamed level follow)}: a rename follows perspectives, translations and date variations (`metadata_updated`); on a PBIX, file.save rebuilds a renamed or restructured hierarchy's node table",
        run: crate::hierarchy_set::hierarchy_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Edit hierarchy", "edit"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("name", K::Name(Obj::Hierarchy)),
            P::opt("new_name", K::Text),
            P::opt("levels", K::List),
            P::opt("rename_levels", K::Json),
            P::opt("hidden", K::Bool),
            P::opt("description", K::Text),
            P::opt("display_folder", K::Text),
            P::flag("update_report", false),
        ],
    },
    Command {
        id: "calculation_group.add",
        label: "Add a calculation group (a table whose rows are calculation items)",
        params: "{name, precedence? (default: one more than the highest), column? (the item column, default Name), description?, hidden?: bool}: creates the table with its item column, a hidden Ordinal column and a calculationGroup partition; sets the model's discourageImplicitMeasures, as Power BI Desktop does (calculation groups require it)",
        run: crate::calc_group::calculation_group_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Model, "Calculations", "New calculation group", "plus"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Text),
            P::opt("precedence", K::Integer),
            P::opt("column", K::Text),
            P::opt("description", K::Text),
            P::flag("hidden", false),
        ],
    },
    Command {
        id: "calculation_group.set",
        label: "Change a calculation group's precedence, description or selection expressions",
        params: "{name, precedence?, description?: string|null, multiple_or_empty_selection_expression?: string|null, multiple_or_empty_selection_format_string_expression?: string|null, no_selection_expression?: string|null, no_selection_format_string_expression?: string|null, force?: bool}: expressions are validated as DAX; each selection expression may have a format string expression, as an item, removed with it (null removes either)",
        run: crate::calc_group::calculation_group_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Calculation group properties", "settings"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Name(Obj::CalculationGroup)),
            P::opt("precedence", K::Integer),
            P::opt("description", K::Text),
            P::opt("multiple_or_empty_selection_expression", K::Dax),
            P::opt("multiple_or_empty_selection_format_string_expression", K::Dax),
            P::opt("no_selection_expression", K::Dax),
            P::opt("no_selection_format_string_expression", K::Dax),
            P::flag("force", false),
        ],
    },
    Command {
        id: "calculation_group.remove",
        label: "Remove a calculation group with its items",
        params: "{name, force?: bool}: table.remove on a calculation group table",
        run: crate::calc_group::calculation_group_remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Delete calculation group", "delete"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Name(Obj::CalculationGroup)),
            P::flag("force", false),
        ],
    },
    Command {
        id: "calculation_item.add",
        label: "Add a calculation item to a calculation group",
        params: "{group, name, expression (DAX, e.g. CALCULATE(SELECTEDMEASURE(), DATESYTD('Date'[Date]))), ordinal? (position; later items move down; default last), format_string_expression?, description?, force?: bool}: expressions are validated as DAX against the model",
        run: crate::calc_group::calculation_item_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "New calculation item", "plus"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("group", K::Name(Obj::CalculationGroup)),
            P::req("name", K::Text),
            P::req("expression", K::Dax),
            P::opt("ordinal", K::Integer),
            P::opt("format_string_expression", K::Dax),
            P::opt("description", K::Text),
            P::flag("force", false),
        ],
    },
    Command {
        id: "calculation_item.set",
        label: "Change, rename or move a calculation item",
        params: "{group, name, new_name?, expression?, ordinal? (moves the item; ordinals become 0..n), format_string_expression?: string|null, description?: string|null, force?: bool}",
        run: crate::calc_group::calculation_item_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Edit calculation item", "edit"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("group", K::Name(Obj::CalculationGroup)),
            P::req("name", K::Name(Obj::CalculationItem)),
            P::opt("new_name", K::Text),
            P::opt("expression", K::Dax),
            P::opt("ordinal", K::Integer),
            P::opt("format_string_expression", K::Dax),
            P::opt("description", K::Text),
            P::flag("force", false),
        ],
    },
    Command {
        id: "calculation_item.remove",
        label: "Remove a calculation item",
        params: "{group, name}",
        run: crate::calc_group::calculation_item_remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Delete calculation item", "delete"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("group", K::Name(Obj::CalculationGroup)),
            P::req("name", K::Name(Obj::CalculationItem)),
        ],
    },
    Command {
        id: "relationship.add",
        label: "Add a relationship between two columns",
        params: "{from: \"Table[Column]\" (many side), to: \"Table[Column]\" (one side), active?: bool \
                 (default: active when it can be, else added inactive with a `made_inactive` note: \
                 another relationship is active between the two tables, or filter paths would become \
                 ambiguous; true then refuses), cross_filter?: \"single\"|\"both\", from_cardinality?: \
                 \"one\"|\"many\", to_cardinality?: \"one\"|\"many\", security_filtering?: \
                 \"single\"|\"both\"|\"none\", assume_referential_integrity?: bool (DirectQuery or Dual \
                 tables, not many-to-many), name?: string (unique; default a new GUID, as Desktop names \
                 them), check?: bool (default false: true changes nothing and answers the Create \
                 relationship dialog's review: {check, valid, errors: [{code, message}], warnings: \
                 [{code, message}], from, to, from_cardinality, to_cardinality, cross_filter, active, \
                 can_be_active, from_unique, to_unique (null without data), suggested: {cardinality: \
                 many_to_one|one_to_one|one_to_many|many_to_many, cross_filter} | null, data_checked})}: \
                 returns the name. Refused (codes): same_table, duplicate, one_to_many, \
                 security_needs_both, not_unique (a \"one\" side with duplicate or blank values in the \
                 session's data), no_unique_side (neither column unique, not many-to-many), \
                 referential_integrity, active_exists, ambiguous (with active: true); warnings: \
                 many_to_many, data_types, made_inactive, not_checked, too_many_paths. One-to-one cross \
                 filters in both directions (the default for it; \"single\" is refused: Desktop does not \
                 open such a file)",
        run: crate::relationship_review::relationship_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "New relationship", "relationship"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("from", K::Field),
            P::req("to", K::Field),
            P::opt("active", K::Bool),
            P::opt("cross_filter", K::Enum(&["single", "both"])),
            P::opt("from_cardinality", K::Enum(CARDINALITY)),
            P::opt("to_cardinality", K::Enum(CARDINALITY)),
            P::opt("security_filtering", K::Enum(&["single", "both", "none"])),
            P::opt("assume_referential_integrity", K::Bool),
            P::opt("name", K::Text),
            P::flag("check", false),
        ],
    },
    Command {
        id: "relationship.remove",
        label: "Remove a relationship",
        params: "{name} or {from: \"Table[Column]\", to: \"Table[Column]\"} or {names: [string]} (several, all \
                 or none, one undo step)",
        run: edit::relationship_remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Delete relationship", "delete"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Relationship)),
            P::opt("from", K::Field),
            P::opt("to", K::Field),
            P::opt("names", K::List),
        ],
    },
    Command {
        id: "relationship.set",
        label: "Change a relationship in place: name, columns, active, cross filter, cardinality, security filter, referential integrity",
        params: "{name} or {from: \"Table[Column]\", to: \"Table[Column]\"}, then any of new_name?: string \
                 (unique; renames it in place, column variations that name it follow), new_from?: \
                 \"Table[Column]\", new_to?: \"Table[Column]\" (other columns or tables for its ends), \
                 active?: bool, cross_filter?: \"single\"|\"both\", from_cardinality?: \"one\"|\"many\", \
                 to_cardinality?: \"one\"|\"many\", security_filtering?: \"single\"|\"both\"|\"none\", \
                 assume_referential_integrity?: bool, check?: bool (true changes nothing and answers the \
                 Edit relationship dialog's review, as relationship.add's check): refused when another \
                 relationship is active between the two tables, when filter paths become ambiguous, for \
                 one-to-many (swap the ends), for a one-to-one with cross_filter \"single\" (a one-to-one \
                 left single-direction is made both, with a note) and when an end that becomes a \"one\" \
                 side (or a \"one\" end moved to another column) has duplicate or blank values (checked \
                 when the session has the data: `data_checked`); the codes are relationship.add's. On a \
                 PBIX, a cardinality or an end change rebuilds the relationship's storage under the same \
                 name; a rename renames its row",
        run: crate::relationship_set::relationship_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Edit relationship", "edit"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("name", K::Name(Obj::Relationship)),
            P::opt("from", K::Field),
            P::opt("to", K::Field),
            P::opt("new_name", K::Text),
            P::opt("new_from", K::Field),
            P::opt("new_to", K::Field),
            P::opt("active", K::Bool),
            P::opt("cross_filter", K::Enum(&["single", "both"])),
            P::opt("from_cardinality", K::Enum(CARDINALITY)),
            P::opt("to_cardinality", K::Enum(CARDINALITY)),
            P::opt("security_filtering", K::Enum(&["single", "both", "none"])),
            P::opt("assume_referential_integrity", K::Bool),
            P::flag("check", false),
        ],
    },
    Command {
        id: "relationship.autodetect",
        label: "Find relationships from matching column names and the data, then add them",
        params: "{apply?: bool (default false: only answer the candidates), only?: [{from: \"Table[Column]\", \
                 to: \"Table[Column]\"}] (with apply: the candidates to add; default all)}: candidates are \
                 two columns of two tables not related yet with the same name (ignoring case and the \
                 digits that end it) and data type, not a date/time, that share a \
                 value, where the session's data shows a unique, non-blank side (the \"one\" side; both \
                 unique: one-to-one, both directions; else many-to-one, single direction), one per pair \
                 of tables, one-to-one ones first, none that makes filter paths ambiguous. Returns {candidates: [{from, to, \
                 from_cardinality, to_cardinality, cross_filter, active}], skipped: [{from, to, code (no_data, no_shared_value, no_unique_side, ambiguous, \
                 unreadable, too_many_paths), reason}], \
                 applied: false}, or with apply {added: [... with name], skipped, applied: true}: one undo \
                 step, refused when nothing is found or `only` names a pair that is not a candidate",
        run: crate::relationship_autodetect::relationship_autodetect,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Autodetect relationships", "relationship"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::flag("apply", false), P::opt("only", K::List)],
    },
    Command {
        id: "diagram.move",
        label: "Move a table's card in the model diagram",
        params: "{table, x: number, y: number} or {tables: [{table, x, y}]}, then diagram?: string (a \
                 layout tab's name; default the selected one): sets each card's top-left corner in the model \
                 diagram (PBIX `DiagramLayout`, PBIP `diagramLayout.json`), adding the table's node when the \
                 diagram has none; file.save writes the layout back. Returns {moved, diagram}. One undo \
                 step. The Model view's drag of a card runs it (with the cards the file had no place for)",
        run: crate::diagram_layout::diagram_move,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Move table in diagram", "model"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("x", K::Number),
            P::req("y", K::Number),
            P::opt("diagram", K::Text),
        ],
    },
    Command {
        id: "diagram.add",
        label: "Add a layout tab to the model diagram",
        params: "{name: string (unique, ignoring case), tables?: [table names] (placed in rows of four; \
                 default none)}: a new diagram after the others in the model diagram (PBIX `DiagramLayout`, \
                 PBIP `diagramLayout.json`), made the selected one; a layout other than the one of all \
                 tables shows only its tables (diagram.move adds one). Returns {diagram, tables}. One undo \
                 step",
        run: crate::diagram_layout::diagram_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "New layout", "plus"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("name", K::Text), P::opt("tables", K::List)],
    },
    Command {
        id: "diagram.rename",
        label: "Rename a layout tab of the model diagram",
        params: "{name, new_name (unique, ignoring case)}: selectedDiagram and defaultDiagram follow. One \
                 undo step",
        run: crate::diagram_layout::diagram_rename,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Rename layout", "edit"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("name", K::Text), P::req("new_name", K::Text)],
    },
    Command {
        id: "diagram.remove",
        label: "Delete a layout tab of the model diagram",
        params: "{name}: refused for the layout of all tables (ordinal 0, else the first); selectedDiagram \
                 and defaultDiagram that named it go to that one. One undo step",
        run: crate::diagram_layout::diagram_remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Delete layout", "delete"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("name", K::Text)],
    },
    Command {
        id: "diagram.remove_tables",
        label: "Remove tables from a layout tab of the model diagram (the tables stay in the model)",
        params: "{tables: [table names], diagram?: string (a layout tab's name; default the selected \
                 one)}: takes the tables' cards out of that layout; refused for the layout of all tables \
                 (ordinal 0, else the first), which shows every table. Tables the layout does not show \
                 are skipped. Returns {removed, diagram}. One undo step",
        run: crate::diagram_layout::diagram_remove_tables,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Remove from layout", "delete"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("tables", K::List), P::opt("diagram", K::Text)],
    },
    Command {
        id: "diagram.set",
        label: "Set how the cards of a layout tab of the model diagram show",
        params: "{diagram?: string (a layout tab's name; default the selected one), show_database?: bool \
                 (the source database in a card's header), related_when_collapsed?: bool (a collapsed card \
                 keeps the columns that relationships use), related_on_top?: bool (those columns first)}: \
                 kept in the model diagram (PBIX `DiagramLayout`, PBIP `diagramLayout.json`). Returns \
                 {diagram, show_database, related_when_collapsed, related_on_top}. One undo step",
        run: crate::diagram_layout::diagram_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Card options", "settings"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("diagram", K::Text),
            P::opt("show_database", K::Bool),
            P::opt("related_when_collapsed", K::Bool),
            P::opt("related_on_top", K::Bool),
        ],
    },
    Command {
        id: "role.add",
        label: "Add a security role",
        params: "{name, model_permission?: none|read|readRefresh|refresh|administrator (default read)}",
        run: edit::role_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "New role", "lock"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Text),
            P::opt(
                "model_permission",
                K::Enum(&["none", "read", "readRefresh", "refresh", "administrator"]),
            ),
        ],
    },
    Command {
        id: "role.set_filter",
        label: "Set or clear a role's row filter on a table",
        params: "{role, table, filter_expression: string (validated as DAX), or null to clear, force?: bool}",
        run: edit::role_set_filter,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Role filter", "filter"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("role", K::Name(Obj::Role)),
            P::req("table", K::Name(Obj::Table)),
            P::req("filter_expression", K::Dax),
            P::flag("force", false),
        ],
    },
    Command {
        id: "role.remove",
        label: "Remove a security role",
        params: "{name}",
        run: edit::role_remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Delete role", "delete"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("name", K::Name(Obj::Role))],
    },
    Command {
        id: "role.rename",
        label: "Rename a security role",
        params: "{name, new_name}: unique, case ignored, no comma (as Desktop's Manage security roles \
                 refuses one); View as follows the rename. Returns {role, old_name}. One undo step",
        run: crate::role_manage::role_rename,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Rename role", "rename"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("name", K::Name(Obj::Role)), P::req("new_name", K::Text)],
    },
    Command {
        id: "role.duplicate",
        label: "Duplicate a security role with its filters and permissions",
        params: "{name, new_name?: string (default: the name with a number)}: a copy with its row filters, \
                 hidden tables and columns, model permission and description, without its members. Returns \
                 {role, copied_from}. One undo step",
        run: crate::role_manage::role_duplicate,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Duplicate role", "copy"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("name", K::Name(Obj::Role)), P::opt("new_name", K::Text)],
    },
    Command {
        id: "role.set",
        label: "Change a security role's description or model permission",
        params: "{name, description?: string|null (null or \"\" removes it), model_permission?: \
                 none|read|readRefresh|refresh|administrator}: at least one of the two; the Model view's \
                 Properties pane of a role. Returns {role, description, model_permission}. One undo step",
        run: crate::role_manage::role_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Role properties", "settings"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Name(Obj::Role)),
            P::opt("description", K::Text),
            P::opt(
                "model_permission",
                K::Enum(&["none", "read", "readRefresh", "refresh", "administrator"]),
            ),
        ],
    },
    Command {
        id: "role.check_filter",
        label: "Check a role's row filter without saving it",
        params: "{role?, table, filter_expression: string or null}: validates the DAX as a row-level \
                 security filter of `table` (its row context; the result must be True/False) against \
                 the open model, as the Manage security roles dialog's check mark does; changes nothing. \
                 Returns {valid, empty (no filter: every row), role, table, errors, warnings, \
                 diagnostics: [{severity, code, message, span: {start, end} (bytes), line, column}]}",
        run: |s, p| crate::role_manage::role_check_filter(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Check role filter", "validate"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("role", K::Name(Obj::Role)),
            P::req("table", K::Name(Obj::Table)),
            P::req("filter_expression", K::Dax),
        ],
    },
    Command {
        id: "role.set_permission",
        label: "Set a role's object-level security on a table or a column (hidden or visible)",
        params: "{role, table, column?: string (a column of the table; default the table itself), \
                 metadata_permission: \"none\" (hidden from the role's members) | \"read\" | null or \
                 \"default\" (the default, read: the setting is removed)}: writes \
                 tablePermissions[].metadataPermission or its columnPermissions[]; a table permission left \
                 with no filter and no permission goes. Refused for a table related to two or more other \
                 tables (securing it would break the relationship chain). View as applies it: what every \
                 chosen role hides fails as a missing object. Returns {role, table, column, object, \
                 metadata_permission}. One undo step",
        run: crate::role_permission::role_set_permission,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Model, "Security", "Manage roles", "lock"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("role", K::Name(Obj::Role)),
            P::req("table", K::Name(Obj::Table)),
            P::opt("column", K::Text),
            P::req("metadata_permission", K::Enum(&["none", "read", "default"])),
        ],
    },
    Command {
        id: "perspective.add",
        label: "Add a perspective: a named subset of the model's tables, columns, measures and hierarchies",
        params: "{name (unique, ignoring case), description?, tables?: [table name (every member) | {table, \
                 all?: bool, columns?: [names], measures?: [names], hierarchies?: [names]}]}: writes \
                 perspectives[] with each member by name. Returns {perspective, members: {tables, columns, \
                 measures, hierarchies}}. One undo step",
        run: crate::perspective_edit::perspective_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "New perspective", "plus"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Text),
            P::opt("description", K::Text),
            P::opt("tables", K::List),
        ],
    },
    Command {
        id: "perspective.set",
        label: "Change a perspective: its members, its name or its description",
        params: "{name, new_name?, description? (null or \"\" clears), tables? (as for perspective.add; \
                 replaces the members, null empties it)}: needs one of new_name, description, tables. \
                 Returns {perspective, members, renamed?}. One undo step",
        run: crate::perspective_edit::perspective_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Manage perspectives", "eye"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("name", K::Text),
            P::opt("new_name", K::Text),
            P::opt("description", K::Text),
            P::opt("tables", K::List),
        ],
    },
    Command {
        id: "perspective.remove",
        label: "Delete a perspective",
        params: "{name}. One undo step",
        run: crate::perspective_edit::perspective_remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Delete perspective", "delete"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("name", K::Text)],
    },
    Command {
        id: "report.new",
        label: "Start a blank report (one empty page) for a session that has none, e.g. after model.new",
        params: "{pages?: [display names] (default one, Page 1), base_theme?: \"fluent2\"|\"none\"}: the report names Desktop's own base theme for a new report, Fluent 2; `none` leaves it out, and Desktop draws its earlier plain look under the report's own theme (docs/formats/pbip.md). Saved by project.new / file.save_as to a PBIP; fails when a report is open",
        run: report::report_new,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Insert, "Pages", "New report", "page"),
        shortcut: None,
        enabled: &[Need::NoReport],
        form: &[
            P::opt("pages", K::List),
            P::opt("base_theme", K::Enum(&["fluent2", "none"])),
        ],
    },
    Command {
        id: "report.summary",
        label: "List the report's pages and visuals with their types and bound fields",
        params: "{page?: string (name or display name: only that page), visuals?: bool (default true; \
                 false lists pages only)}",
        run: |s, p| report::report_summary(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Report summary", "list"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::opt("page", K::Name(Obj::Page)), P::flag("visuals", true)],
    },
    Command {
        id: "report.render",
        label: "Render report pages to PNG (pure Rust, like the live viewer; no Power BI Desktop)",
        params: "{page?: string|number (name, display name or 0-based index; default every page), out?: string (a .png file for one page; a folder, or name.png → name-<n>.png, for several; without it the PNG comes back inline as base64), scale?: number (0.1–8, default 1), format?: \"png\", font_dirs?: [string], system_fonts?: bool (default true), badges?: bool (default true), ui_language?: string (language tag of the generated text: auto titles, (Blank), Total…; default the session's, see view.set_language), culture?: string (a model culture whose translated captions name tables, columns and measures; default the session's, see view.set_culture; it does not change number and date formatting nor the generated text. A culture name the model has no translations for, or its own culture, draws the stored names and adds a `warnings` entry; a malformed name is refused), format_culture?: string (culture of numbers, dates and axis labels, e.g. \"fr-FR\"; default the model's culture, like Desktop), as_of?: string (\"YYYY-MM-DD\" or \"YYYY-MM-DDTHH:MM:SS\": the date TODAY()/NOW() return; default the session's, see view.set_as_of), text_dump?: bool (also list every drawn text run: string, font, px size, weight, colour, box, clipped: true when the edge of the box it is drawn in cuts it; a `<page>.json` beside each PNG with `out`), lcd_text?: bool (subpixel, ClearType-like text antialiasing, as the app draws its pages at low DPI; default false: grayscale), high_contrast?: bool (draw the pages with the app's high-contrast palette, as View › High-contrast colours: black page, white text, bright series colours, images unchanged; the file does not change; default false), cache_abf?: string (PBIP: read this cache.abf instead of the project's, read-only), fail_on_empty?: bool (error naming the visuals without data), key_influencers?: \"placeholder\"|\"estimate\" (key influencers visuals: the placeholder naming their fields, the default, or BIcraft's own estimate from the data, badged and never Power BI's result; default the viewer's state, see view.interact; docs/dev/key-influencers.md), scroll?: {visual name: number} (the first item each visual shows, as the reader scrolled it in the app: a table's or matrix's body row, a chart's category or step, a slicer's item, a small multiple; default the first; a visual whose result has more rows than the snapshot gives is drawn from its whole result as the app draws it, read as visual.rows reads it: a chart over a continuous axis draws its whole range reduced, docs/dev/render.md)}: draws the page with its theme, evaluated data, slicer selections, images and formatting; returns per-visual status (what was drawn: drawn, error = it says why it can't show its data, pending = its data is not read yet, no_data = the report has none yet, preview = a format or a bound value could not be computed, placeholder = not drawn, blank = no field bound, skipped) and data (what the evaluated dataset holds, whatever the language: ok, no_rows, blank_values, partial_blank, not_bound, not_evaluated; with rows, value_cells, blank_cells), and per page visuals_without_data (no_rows + blank_values + not_evaluated); visuals_not_shown? (first in the answer: how many visuals have the status error, pending or no_data) and visuals_filters_ignored? (how many show their figures without a filter that could not be read); `warnings` (only when there are some) names those visuals with the reason, then the parameters that were taken but had no effect",
        run: crate::cache_abf::report_render,
        server: ServerPolicy::paths(&[
            PathParam::one("out"),
            PathParam::many("font_dirs"),
            PathParam::clearable("cache_abf"),
        ])
        .read_only_unless(&["out"]),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::File, "Export", "Export to PNG", "export"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::opt("page", K::Name(Obj::Page)),
            P::opt("out", K::Path),
            P::opt("scale", K::Number),
            P::opt("format", K::Enum(&["png"])),
            P::opt("font_dirs", K::Paths),
            P::flag("system_fonts", true),
            P::flag("badges", true),
            P::opt("ui_language", K::Text),
            P::opt("culture", K::Name(Obj::Culture)),
            P::opt("format_culture", K::Text),
            P::opt("as_of", K::Text),
            P::flag("text_dump", false),
            P::flag("lcd_text", false),
            P::flag("high_contrast", false),
            P::opt("cache_abf", K::Path),
            P::flag("fail_on_empty", false),
            P::opt("key_influencers", K::Enum(&["placeholder", "estimate"])),
            P::opt("scroll", K::Json),
        ],
    },
    Command {
        id: "report.export_pdf",
        label: "Export report pages to a PDF file (vector shapes, selectable text with embedded fonts), as Desktop's Export to PDF",
        params: "{out?: string (the .pdf file; without it nothing is written and the answer carries the file: {name, media_type, data (base64, at most 64 MB)}, so a reader of a server workspace may run it), pages?: \"all\" (default: every page not hidden) | \"current\" (the active page) | \"2-4\" (a 1-based range, \"1,3-5\") | a page name, display name or 0-based index | [those] (pages named one by one are exported even when hidden), hidden?: bool (include hidden pages in \"all\" and ranges; default false), title?: string (the document title; default the file's name), scale?: number (1–4, default 2: the resolution of images and of parts placed as images), font_dirs?: [string], system_fonts?: bool (default true), ui_language?: string, format_culture?: string, as_of?: string, pdf_ua?: bool (default true: identified as PDF/UA-1 in its XMP metadata; the structure tree, with tables tagged as tables, is written either way), pdf_a?: bool (default false: identified as PDF/A-2b, with XMP metadata and an sRGB output intent), data_tables?: bool (default true: the structure tree gives a chart's first 100 rows as a table for screen readers, nothing drawn; never when the report does not allow exporting data), high_contrast?: bool (default false: the pages drawn with the high-contrast palette, as report.render {high_contrast} and View › High-contrast colours draw them: black page, white text, bright series colours; the report file does not change), scroll?: {visual name: number} (as report.render)}: one PDF page per report page at its size (0.75 pt per report pixel), drawn as report.render draws it; returns {path (with out), bytes, title, pages: [{index, page, display_name, width_pt, height_pt, visuals: [{name, type, status, note}], raster_parts}], fonts: [{name, embedded, glyphs}], conformance: {pdf_ua, pdf_a: \"2b\"|null}, skipped_hidden, warnings?}, after visuals_not_shown? and visuals_filters_ignored? (as report.render). Also `bicraft-cli export-pdf`",
        run: |s, p| crate::export_pdf::report_export_pdf(s, p),
        server: ServerPolicy::paths(&[PathParam::one("out"), PathParam::many("font_dirs")])
            .read_only_unless(&["out"]),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::File, "Export", "Export to PDF", "export"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("out", K::Path),
            P::opt("pages", K::Json),
            P::flag("hidden", false),
            P::opt("title", K::Text),
            P::opt("scale", K::Number),
            P::opt("font_dirs", K::Paths),
            P::flag("system_fonts", true),
            P::opt("ui_language", K::Text),
            P::opt("format_culture", K::Text),
            P::opt("as_of", K::Text),
            P::flag("pdf_ua", true),
            P::flag("pdf_a", false),
            P::flag("data_tables", true),
            P::flag("high_contrast", false),
            P::opt("scroll", K::Json),
        ],
    },
    Command {
        id: "report.print",
        label: "Print report pages: write them to a PDF and hand it to the operating system's PDF application to print",
        params: "{pages?: as report.export_pdf (default every page not hidden; \"current\" the active page), hidden?: bool, title?: string, out?: string (the .pdf file; default a file in a print folder of this user's own, in the temporary folder; required on a server), dry_run?: bool (write the PDF, open nothing), ui_language?: string, scroll?: {visual name: number} (as report.render), high_contrast?: bool (as report.render; default false)}: writes the PDF as report.export_pdf does (outline, tagged structure), then opens it with the default application for .pdf files (explorer.exe on Windows, open on macOS, xdg-open elsewhere; no shell), where it is printed; on a server nothing is opened (the browser prints the workspace file). Returns report.export_pdf's answer and {opened}",
        run: |s, p| crate::export_pdf::report_print(s, p),
        server: ServerPolicy::paths(&[PathParam::one("out")]),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::File, "Export", "Print", "print"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::opt("pages", K::Json),
            P::flag("hidden", false),
            P::opt("title", K::Text),
            P::opt("out", K::Path),
            P::flag("dry_run", false),
            P::opt("ui_language", K::Text),
            P::flag("high_contrast", false),
            P::opt("scroll", K::Json),
        ],
    },
    Command {
        id: "visual.export_data",
        label: "Export a visual's data (summarized or underlying) to a CSV or XLSX file, as the visual's More options > Export data",
        params: "{visual: string, page?: string (needed when several pages have a visual of that name), out?: string (.csv or .xlsx; without it nothing is written and the answer carries the file: {name, media_type, data (base64, at most 64 MB)}, so a reader of a server workspace may run it), format?: \"csv\"|\"xlsx\" (default from out's extension, else csv), kind?: \"summarized\" (default: the visual's fields as it aggregates them, a drilled hierarchy at the levels shown) | \"underlying\" (aggregated columns grouped instead, flattened with the other visible columns of the tables holding its aggregated columns and measures and the visible measures of the tables holding its measures, measures on each row; only when the report allows it; rows equal in every column are written once, which a warning says) | \"current_layout\" (XLSX only: the summarized data in the visual's shape, a matrix with column fields as a cross table; at most 150,000 cells of values), format_culture?: string (CSV: the culture numbers with a format string are written in, e.g. \"fr-FR\"; default the model's culture)}: under the visual's filters, slicers and cross-filters; at most 30,000 rows to CSV and 150,000 to XLSX (Power BI's limits; `truncated` says when rows were left out); refused when the report's export setting (report.settings {export_data}) forbids it; an XLSX file starts with an \"Applied filters: …\" row when filters apply; a CSV file is written as Power BI Desktop writes one (UTF-8 with a byte order mark, CRLF; true/false; dates as yyyy-mm-dd hh:mm:ss; a number with a format string formatted by it without group separators, one without as its exact text; docs/formats/export-data.md); returns {path (with out), bytes, format, kind, page, visual, columns, rows, total_rows, limit, truncated, export_data_mode, applied_filters: [string], rows_behind? (underlying: the rows behind the visual, when some were written once), warnings?}",
        run: |s, p| crate::export_data::visual_export_data(s, p),
        server: ServerPolicy::paths(&[PathParam::one("out")]).read_only_unless(&["out"]),
        replay: Replay::Skip,
        place: Place::menu(Menu::Visual, "Export data", "export"),
        shortcut: None,
        enabled: &[Need::Report, Need::Model],
        form: &[
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("page", K::Name(Obj::Page)),
            P::req("out", K::Path),
            P::opt("format", K::Enum(&["csv", "xlsx"])),
            P::opt("kind", K::Enum(&["summarized", "underlying", "current_layout"])),
            P::opt("format_culture", K::Text),
        ],
    },
    Command {
        id: "view.set_language",
        label: "Set the UI language of generated visual text (auto titles, implicit-measure names, (Blank), Total, slicer All) in the viewer and report.render",
        params: "{ui_language: string (BCP 47 tag, e.g. \"fr-FR\"; phrase tables for en, fr, de, es, it, \
                 nl, pt, ja, zh (simplified characters); other languages use English)}: returns {ui_language, previous, \
                 strings_language, fallback, supported}; the model and report are not changed",
        run: crate::ui_lang::view_set_language,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::ribbon(Tab::View, "Language", "Visual text language", "language"),
        shortcut: None,
        enabled: &[],
        form: &[P::req("ui_language", K::Text)],
    },
    Command {
        id: "view.set_culture",
        label: "Show the model's translated captions (a culture's translations) in the viewer and report.render",
        params: "{culture: string|null (a culture of the model, or the model's own culture; null shows the \
                 stored names)}: returns {display_culture}; the model and report are not changed",
        run: crate::translations::view_set_culture,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::ribbon(Tab::View, "Language", "Show translations", "language"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("culture", K::Name(Obj::Culture))],
    },
    Command {
        id: "view.set_as_of",
        label: "Set the date and time TODAY()/NOW() and relative date filters use in the viewer and report.render",
        params: "{as_of: string|null (\"YYYY-MM-DD\" or \"YYYY-MM-DDTHH:MM:SS\"; null: the clock, in local time; a server's is UTC unless it is given a zone)}: \
                 returns {as_of}; for reproducible previews; the model and report are not changed",
        run: crate::render::view_set_as_of,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::ribbon(Tab::View, "Preview", "As-of date", "calendar"),
        shortcut: None,
        enabled: &[],
        form: &[P::req("as_of", K::Text)],
    },
    Command {
        id: "view.kept",
        label: "Say, limit or remove what BIcraft keeps on this computer between sessions",
        params: "{kind?: tables | aggregations | last_state | checked_files | refreshes (default: all), keep?: bool (this user's \
                 setting; false also removes what is kept), forget?: bool (default false): removes what is kept, limit_mb?: \
                 int (1 to 1048576; this user's setting, 8192 without one): the most they all take together, those used \
                 longest ago go first}; without parameters, only reads. tables: rows of tables loaded from local files; \
                 aggregations: sums and counts made ahead for a report; last_state: the page, the slicers and the values a \
                 window on a report last showed (no command ever gives one); checked_files: checksums of the files read whole \
                 and found right; refreshes: which files the tables of a refreshed .pbix were read from, so that the next \
                 refresh runs only the queries whose files changed. All in this user's cache folder, never in a report or a project; what a project keeps \
                 beside it is model.forget_data's. Returns {limit_mb, limit_by: setting | variable | default, files, bytes, \
                 kinds: [{kind, for, keep, why_not: setting | variable | portable | git | no_folder | null, folder, files, \
                 bytes}], removed?: {files, bytes}, elsewhere: [{what: unsaved_edits | project_rows (of the open project) | \
                 sign_ins, for, folder, files (null: not known), bytes?, removed_by: the command that removes it}]: what else is \
                 on the disk, which no limit removes}. Not available in server mode",
        run: crate::kept_here::view_kept,
        server: ServerPolicy::denied(
            "what is kept on a computer is its user's own: a server keeps none for its readers",
        ),
        replay: Replay::Skip,
        place: Place::palette("Kept on this computer", "layers"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::opt("kind", K::Enum(crate::kept_here::KINDS)),
            P::opt("keep", K::Bool),
            P::flag("forget", false),
            P::opt("limit_mb", K::Integer),
        ],
    },
    Command {
        id: "view.set_direct_query",
        label: "Let visuals and DAX queries read DirectQuery tables from their sources live (explicitly allowed connectors)",
        params: "{allow_connectors: [\"databricks\" | \"snowflake\" | \"sqlserver\" | \"synapse\" | \"postgresql\" | \"mysql\" | \"mariadb\" | \"vertica\" | \"datavirtuality\" | \"db2\" | \"informix\" | \"saphana\" | \"clickhouse\" | \"kusto\" | \"analysisservices\" | \"atscale\" | \"azurestorage\" | \"cosmosdb\" | \"resourcegraph\" | \"costmanagement\" | \"activedirectory\" | \"amazons3\" | \"amazonathena\" | \"deltasharing\" | \"fhir\" | \"exasol\" | \"netezza\" | \"oracle\" | \"bigquery\" | \"salesforce\" | \"starburst\" | \"opensearch\" | \"elasticsearch\" | \"spark\" | \"impala\" | \"hivellap\" | \"azurehivellap\" | \"web\" | \"odata\" | \"sharepoint\" | \"hdfs\"] \
                 ([] stops), external_links?: bool (as model.refresh), max_rows?: int (1 to 50000000, default 1000000: most rows one source query may \
                 return), max_age_seconds?: int (0 to 86400, 0: until a refresh; by default what the report says, report.live_refresh): rows kept longer than that are read \
                 again by the next command)}: for this session only (never saved or journaled). A DirectQuery table whose query calls \
                 only allowed connectors is read from its source when a visual, dax.evaluate or report.render \
                 needs it: its M query runs in bicraft's Power Query evaluator with the model's columns \
                 selected and, for a visual whose measures do not remove filters, its filters on whole-number \
                 and logical columns of that table sent along (query folding turns both into the source query \
                 where it can); DAX is then evaluated over the rows as over imported ones. More rows than \
                 max_rows are refused (\"too many rows for DirectQuery evaluation\"), never cut. The rows are \
                 kept for the session until this command or model.refresh runs again, a query changes or max_age_seconds \
                 is over, or a page of report.live_refresh asks again, or a sign-in in the browser ends; a source the network failed is asked again 30 s later, one that did not answer in its five minutes five minutes later. A \
                 visual or query that read one has a `direct_query` entry {live: true, note, read_at (ISO-8601 UTC, the \
                 oldest), tables: [{table, connectors, path (rows; counted: the rows that are alike once each, with their number; \
                 aggregate: a row for each group), rows, queries (the native queries sent), filters_sent, ms, read_at, \
                 role_filters_kept_here? (under View as: the parts of the roles' filters the source was not sent)}]}. \
                 Without its \
                 connector allowed a DirectQuery table stays \"not evaluated: DirectQuery\" with the reason. \
                 Credentials and tokens come from where model.refresh reads them. Naming a connector is refused in \
                 server mode unless the server allows network access. Returns {allow_connectors, \
                 max_rows, max_age_seconds, tables: [{table, connectors, queried, reason?}]}",
        run: crate::direct_query::view_set_direct_query,
        // naming a connector needs network access (checked when it runs); [] always works
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::ribbon(Tab::View, "Preview", "DirectQuery sources", "server"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::req("allow_connectors", K::List),
            P::opt("max_rows", K::Integer),
            P::opt("external_links", K::Bool),
            P::opt("max_age_seconds", K::Integer),
        ],
    },
    Command {
        id: "report.live_refresh",
        label: "Keep with the report how fresh the values queried live must be: for a page, how often it asks its sources again while it is shown",
        params: "{seconds: int (0 to 86400), page? (name or display name)}: for the tables whose sources are queried live \
                 (DirectQuery; view.set_direct_query allows their connectors, in each session). With `page`, that page, while it is \
                 shown, asks its sources again so many seconds after its values came, by itself: in the app, `view` and a server's pages; 0: not by itself. \
                 Without `page`, the oldest the report's live values may be: what was read before is read again by the next command, \
                 or the next question on a server; 0: until a refresh. view.set_direct_query's own max_age_seconds wins over it for the session. Kept as the \
                 `BIcraft_LiveRefresh` annotation of the page or of the report (PBIR reports only). Power BI Desktop does not read \
                 it: its own Page refresh card stays as it is, and is followed here where it says an interval or a measure to watch and this command says nothing. \
                 Returns {seconds, page?, changed, note?}",
        run: crate::live_refresh::report_live_refresh,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::View, "Preview", "Live refresh", "server"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::req("seconds", K::Integer), P::opt("page", K::Name(Obj::Page))],
    },
    Command {
        id: "view.interact",
        label: "Act on the report as a reader in the live viewer: click slicer items, select data points (cross-filtering), change page, click buttons",
        params: "{action: \"page\" {page} | \"back\" | \"slicer_toggle\" {page, visual, value | path: [values, top level first] (a slicer of several fields), ctrl?, on? (the item is shown ticked), whole? (with ctrl: the level of the item above it that the click leaves ticked or clear as a whole)} | \"slicer_open\" {page, visual, path, open: bool} (the items under one of a slicer of several fields, shown or not) | \"slicer_select_all\" {page, visual} | \"slicer_set\" {page, visual, values: [] (of a slicer of several fields, paths: [[2024], [2024, \"Jan\"]] is 2024 without Jan), inverted?} | \"slicer_clear\" {page, visual} | \"slicer_range\" {page, visual, from?, to?} (numbers, or ISO dates for a date column; null: open) | \"slicer_text\" {page, visual, text} | \"slicer_relative\" {page, visual, range: last|next|this, duration, period: days|weeks|calendar weeks|months|calendar months|years|calendar years} | \"select\" {page, visual, point: [{c, v}] (data column, value) | null, points?: [[{c, v}]] (several points selected together, point their first), ctrl?, measure?: the data column of the value clicked (a matrix cell: its bookmark names only that measure; a step of BIcraft Waterfall+ beside other measures: that step alone is selected, the other visuals are given its point only, and point [] is the measure alone, which filters nothing)} | \"clear_selection\" {page} | \"clear_slicers\" {page} | \"apply_slicers\" {page} | \"slicer_apply\" {page, visual} (a slicer's own Apply button, with query reduction's isSlicerSelectionsButtonEnabled: its pending selection and its synced copies' become the applied ones) | \"button\" {page, visual, destination? (a conditional (fx) destination: the page, bookmark or URL the snapshot evaluated, interaction.button.destination; refused for a fixed one)} (the button's visualLink: PageNavigation, Back, ApplyAllSlicers, ClearAllSlicers, Drillthrough, WebUrl, Bookmark; a drillthrough button needs one selected data point, interaction.button.enabled) | \"bookmark\" {bookmark} (name or display name; in this view only: its page unless suppressActiveSection, its hidden and shown visuals unless suppressDisplay, its report, page and visual filters unless suppressData; a bookmark navigator's buttons send it) | \"bookmark_deselect\" (a bookmark navigator with Allow deselection and no deselection bookmark: no bookmark shows as selected) | \"decomp_path\" {page, visual, level, value, path?} | \"decomp_expand\" {page, visual, level, value, column | ai: high|low, path?, columns?} | \"decomp_collapse\" {page, visual, level} | \"decomp_scroll\" {page, visual, level, start} | {page, visual, shift} (decomposition trees: move the selected path, add a level, remove a level, show a level's members from `start` on (its scroll arrows), scroll a tree wider than the visual by `shift` levels; a new path or level resets the scroll of the levels below) | \"key_influencers\" {mode: \"estimate\"|\"placeholder\"} (key influencers visuals show BIcraft's estimate or the placeholder; kept by reset) | \"key_influencers_select\" {page, visual, index: 0-99 | null} (drill into the influencer of that rank in BIcraft's estimate: its row highlighted and its detail card drawn; null: the first; the snapshot's key_influencers.selected; reset clears it) | \"key_influencers_sort\" {page, visual, by: impact|count|null} (the influencers of a visual that counts its rows, those of the largest effects or of most rows first, in this view; null: the report's order) | \"drill_down\" {page, visual, point?, role?} (without `point`: the one point selected in the visual, the header's drill down on the selection) | \"drill_up\" {page, visual, role?} | \"drill_next\" {page, visual, role?} (go to the next level) | \"drill_expand\" {page, visual, role?} (expand all down one level) | \"drill_mode\" {page, visual, on?} (a click on a point drills into it) | \"matrix_expand\" / \"matrix_collapse\" {page, visual, path: [values, top level shown first] | level: n | all: true, role?} (a matrix's +/-, entire level, all) | \"drillthrough\" {page, visual, point, target, report?} (opens the drillthrough page filtered on the point: a field used as category takes the point's value, a summarized one (asAggregation, a measure) the point's grouping values; Keep all filters carries the visual's filters; with `report` (another report's file, the snapshot's interaction.drillthrough[].report) the session is unchanged and the answer's `cross_report` {report, page, values, point, context, source} is the handoff to open there; needs report.settings cross_report_drillthrough) | \"drillthrough_apply\" {target, values: [{name, filter}], point?, context?, source?} (in the target report's session: applies a cross_report handoff, filters naming tables or columns the model lacks dropped; its Back answers `cross_back` {report, page}) | \"tooltip\" {page, visual, point | null, points?, measure?} (the report-page tooltip of the hovered mark, named as its click names it; point null hides it) | \"focus\" {page, visual | null} (focus mode: the visual shown alone; null leaves it; a page change leaves it too) | \"show_table\" {page, visual, on?: bool (default true), layout?: under|beside} (Show as a table: the visual in focus with its data as a table under it or beside it; the layout is kept for the next visual; off keeps the focus) | \"records\" {page, visual, point, points?, measure?, limit?, sort?} (See records of the point under this view's state, as visual.records answers it, in `records`; the state does not change) | \"rows\" {page, visual, offset?, limit?, search?, after?, bound?} (a window of the visual's rows under this view's state, as visual.rows answers it, in `rows`; the state does not change) | \"spotlight\" {page, visual | null} (Spotlight: the page's other visuals fade; null ends it; a page change and reset too; a bookmark captures and applies it) | \"sort\" {page, visual, field | null, direction?: asc|desc, then?: [{field, direction?}]} (the reader's sort, as visual.set_sort takes it, the report unchanged; null goes back to the report's sort; reset drops it; a bookmark carries it as orderBy) | \"tree_toggle\" {page, visual, id} (a BIcraft Org Chart node's collapse button: the reader's toggled nodes replace the stored tree.toggled in this view; visual.toggle_node saves them) | \"gantt_toggle\" {page, visual, path: [the category's members, top level first], collapsed: bool} (a Gantt's expand/collapse icon: the category's tasks hidden or shown in this view, over the saved row state) | \"scatter_drawing\" {page, visual, drawing: \"auto\"|\"points\"|\"heat\"|null} (a scatter chart's points one by one or as a heat map, in this view; null: as the chart is saved; visual.format {drawing} saves it) | \"filter\" {page?, visual?, field, then in | not_in | op, value | conditions, logic? | relative | top, by, direction: top|bottom (visual only), as visual.filter takes them} (the reader changes a filter card the author did not lock or hide: of the visual with page and visual, of the page with page, of every page with neither; a bound field of a visual counts as a card; changing the card's type needs report.settings allow_change_filter_types; this view only, the report unchanged; reset drops it) | \"filter_clear\" {page?, visual?, field} (the reader clears that card's condition, the card kept) | \"choices\" {actions: [{action, …}]} (several slicer and filter actions as one: the view changes once, or not at all when one is refused) | \"view_as\" {roles: [role names] | null, user?: string} (Modeling › View as: every evaluation applies the roles' row filters, united, through the relationships; USERPRINCIPALNAME() and USERNAME() return `user`; an unknown role is an error; roles null without user stops; cleared by reset) | \"reset\" {keep_roles?: bool (default false: View as ends too)}}: Power BI Desktop's click rules (docs/dev/viewer.md, Interactions); returns {action, changed, state}. The snapshot shows the report under this state; the model, the report and the files are never changed",
        run: crate::interact::view_interact,
        server: ServerPolicy::paths(&[PathParam::delegated("report")]),
        replay: Replay::Skip,
        place: Place::palette("Reader action", "chart"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("action", K::Enum(INTERACT_ACTIONS)),
            P::opt("page", K::Name(Obj::Page)),
            P::opt("visual", K::Name(Obj::Visual)),
            P::opt("value", K::Json),
            P::opt("values", K::List),
            P::flag("ctrl", false),
            P::flag("inverted", false),
            P::opt("from", K::Json),
            P::opt("to", K::Json),
            P::opt("text", K::Text),
            P::opt("range", K::Enum(&["last", "next", "this"])),
            P::opt("duration", K::Integer),
            P::opt("period", K::Text),
            P::opt("point", K::Json),
            P::opt("level", K::Integer),
            P::opt("start", K::Integer),
            P::opt("shift", K::Integer),
            P::opt("path", K::List),
            P::opt("column", K::Field),
            P::opt("ai", K::Enum(&["high", "low"])),
            P::opt("columns", K::List),
            P::opt("mode", K::Enum(&["estimate", "placeholder"])),
            P::opt("role", K::Text),
            P::opt("actions", K::List),
            P::opt("target", K::Name(Obj::Page)),
            P::opt("report", K::Path),
            P::opt("context", K::List),
            P::opt("source", K::Json),
            P::opt("on", K::Json),
            P::flag("all", false),
            P::opt("bookmark", K::Text),
            P::opt("roles", K::List),
            P::opt("user", K::Text),
            P::opt("field", K::Field),
            P::opt("direction", K::Enum(&["asc", "desc", "top", "bottom"])),
            P::opt("then", K::List),
            P::opt("layout", K::Enum(&["under", "beside"])),
            P::opt("id", K::Text),
            P::opt("collapsed", K::Bool),
            P::opt("in", K::List),
            P::opt("not_in", K::List),
            P::opt("op", K::Enum(FILTER_OPS)),
            P::opt("conditions", K::List),
            P::opt("logic", K::Enum(&["and", "or"])),
            P::opt("relative", K::Json),
            P::opt("top", K::Integer),
            P::opt("by", K::Field),
            P::opt("index", K::Integer),
        ],
    },
    Command {
        id: "view.interactions",
        label: "The live viewer's interaction state (slicer selections, data-point selections, page)",
        params: "{}: returns {seq, page, back, slicers, pending, selections, trees, bookmark, hidden, bookmark_filters, focus, spotlight, sorts}",
        run: |s, p| crate::interact::view_interactions(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Reader state", "info"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[],
    },
    Command {
        id: "view.keep_drill",
        label: "Keep the reader's drill and matrix expansion in the report, as Power BI Desktop saves them",
        params: "{page?, visual?}: writes the drill state set with view.interact (displayed levels as the projections' `active` flags, the values drilled into as `howCreated: Drill` filters, a matrix's `expansionStates`) into the report for every drilled visual, the visuals of `page`, or `visual`; their reader drill state is dropped. Returns {kept: [{page, visual}], changed}",
        run: crate::interact::view_keep_drill,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Copy,
        place: Place::menu(Menu::Visual, "Keep drill state", "hierarchy"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::opt("page", K::Name(Obj::Page)),
            P::opt("visual", K::Name(Obj::Visual)),
        ],
    },
    Command {
        id: "visual.expand",
        label: "Expand or collapse a matrix's rows or columns in the report (+/-, Expand / Collapse, the header's expand and level buttons), as Power BI Desktop saves it",
        params: "{page, visual, role?: \"Rows\"|\"Columns\" (default: the first with two or more levels), then one of path: [values, top level shown first] (one member: +/-, Selection), level: n (an entire level, 0: the top one shown), all: true (All), with collapse?: bool (default false: expand); or step: \"expand_all\" (Expand all down one level) | \"next\" (Go to the next level) | \"up\" (Drill up)}: writes the role's projections' `active` flags and the visual's `expansionStates` (Desktop's PBIR shapes), saved with the file and undoable; a reader's drill state on the visual is dropped. Returns {page, visual, changed, drill}",
        run: crate::interact::expand::visual_expand,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::Visual, "Expand or collapse", "hierarchy"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("role", K::Enum(&["Rows", "Columns"])),
            P::opt("path", K::List),
            P::opt("level", K::Integer),
            P::flag("all", false),
            P::flag("collapse", false),
            P::opt("step", K::Enum(&["expand_all", "next", "up"])),
        ],
    },
    Command {
        id: "visual.toggle_node",
        label: "Collapse or expand a node of a BIcraft Org Chart (its round button), as the visual saves it in Power BI Desktop",
        params: "{page, visual, id: the node's id (1-100 characters)}: removes `id` from the visual's \
                 `tree.toggled` list (a JSON list of node ids whose open state differs from the \
                 `tree.levels` default) when it is there, else adds it last (500 kept), as the visual's \
                 TypeScript persists it; saved with the file and undoable (a reader's toggles are \
                 view.interact `tree_toggle`). Returns {page, visual, id, toggled}",
        run: crate::chart_pack::visual_toggle_node,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Collapse or expand an org chart node", "hierarchy"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("id", K::Text),
        ],
    },
    Command {
        id: "visual.set_events",
        label: "Show the events of a table over the curve of a BIcraft Line / Area+",
        params: "{page, visual, table, date?, title?, end?, kind?, detail?, link?: columns of the table \
                 (default: those named Date, Title, End, Kind, Detail and Link), calendar?: \
                 \"Table[Column]\", the days of an axis that holds no dates (default: the date column of \
                 its table)}: writes a hidden text measure in the table, which gives the visual the events \
                 of the dates shown, and puts it in the visual's `events` role; the filters of the report \
                 and the roles of the model apply to them. The same columns on the same axis reuse the \
                 measure. visual.unbind {role: \"events\"} takes the events away. Returns {page, visual, \
                 table, measure, created_measure, updated_visual}",
        run: crate::chart_events::visual_set_events,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::Visual, "Events from a table", "calendar"),
        shortcut: None,
        enabled: &[Need::Report, Need::Model],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("table", K::Name(Obj::Table)),
            P::opt("date", K::Text),
            P::opt("title", K::Text),
            P::opt("end", K::Text),
            P::opt("kind", K::Text),
            P::opt("detail", K::Text),
            P::opt("link", K::Text),
            P::opt("calendar", K::Field),
        ],
    },
    Command {
        id: "visual.add_event",
        label: "Add an event to the curve of a BIcraft Line / Area+",
        params: "{page, visual, date: \"2025-03-10\" or \"2025-03-10T14:30\", title, end?: a date (the \
                 event lasts), kind?, detail?, link? (http or https: a click opens it), calendar? (as \
                 visual.set_events), table?: the name of the table made on the first use (default \
                 Events)}: a row of the table entered as data that the visual's events come from, else of \
                 the one another visual's come from, else of a new one, which the visual then shows. One \
                 undo step. Refused when the events come from a table loaded from a source. Returns \
                 {page, visual, table, created_table, events, measure?}",
        run: crate::chart_events::visual_add_event,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::Visual, "Add an event", "calendar"),
        shortcut: None,
        enabled: &[Need::Report, Need::Model],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("date", K::Text),
            P::req("title", K::Text),
            P::opt("end", K::Text),
            P::opt("kind", K::Text),
            P::opt("detail", K::Text),
            P::opt("link", K::Text),
            P::opt("calendar", K::Field),
            P::opt("table", K::Text),
        ],
    },
    Command {
        id: "visual.edit_event",
        label: "Correct an event on the curve of a BIcraft Line / Area+",
        params: "{page, visual, event: its title, on?: its day (\"2025-03-10\"), needed when several have that \
                 title, date?, title?, end?, kind?, detail?, link?: what changes (\"\" takes a part away; the \
                 date and the title stay)}: corrects the row of the table entered as data that the event \
                 comes from, for every visual that shows it. One undo step. Refused when the events come \
                 from a table loaded from a source. Returns {page, visual, table, events}",
        run: crate::chart_events::visual_edit_event,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::Visual, "Edit an event", "calendar"),
        shortcut: None,
        enabled: &[Need::Report, Need::Model],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("event", K::Text),
            P::opt("on", K::Text),
            P::opt("date", K::Text),
            P::opt("title", K::Text),
            P::opt("end", K::Text),
            P::opt("kind", K::Text),
            P::opt("detail", K::Text),
            P::opt("link", K::Text),
        ],
    },
    Command {
        id: "visual.remove_event",
        label: "Remove an event from the curve of a BIcraft Line / Area+",
        params: "{page, visual, event: its title, on?: its day (\"2025-03-10\"), needed when several have that \
                 title}: removes the row of the table entered as data that the event comes from, for every \
                 visual that shows it. One undo step. Refused when the events come from a table loaded from a \
                 source. Returns {page, visual, table, events}",
        run: crate::chart_events::visual_remove_event,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::Visual, "Remove an event", "calendar"),
        shortcut: None,
        enabled: &[Need::Report, Need::Model],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("event", K::Text),
            P::opt("on", K::Text),
        ],
    },
    Command {
        id: "culture.add",
        label: "Add a culture (translation language) to the model",
        params: "{name: string (e.g. fr-FR)}: an empty culture; fill it with translation.set",
        run: crate::translations::culture_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Model, "Translations", "New culture", "language"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("name", K::Text)],
    },
    Command {
        id: "culture.remove",
        label: "Remove a culture with its translations (and its linguistic schema, if it has one)",
        params: "{name}: returns {removed, translations_removed, linguistic_metadata_removed}",
        run: crate::translations::culture_remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Delete culture", "delete"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("name", K::Name(Obj::Culture))],
    },
    Command {
        id: "culture.rename",
        label: "Rename a culture, its translations and synonyms kept",
        params: "{name, new_name: string (e.g. fr-CA)}: a culture the model does not have yet. Its Q&A \
                 linguistic schema follows (its Language). Returns {culture, old_name}. One undo step",
        run: crate::translations::culture_rename,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::ModelObject, "Rename culture", "rename"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::req("name", K::Name(Obj::Culture)), P::req("new_name", K::Text)],
    },
    Command {
        id: "translation.set",
        label: "Set or remove the translated caption, description or display folder of a model object in one culture",
        params: "{culture, object: {} (the model) | {table} | {table, column} | {table?, measure} | {table, \
                 hierarchy} | {table, hierarchy, level} | {perspective} | {role} | {expression}, property: \
                 \"caption\"|\"description\"|\"display_folder\" (columns, measures and hierarchies only), \
                 value: string | null (null or \"\" removes it)}: renames keep translations attached, \
                 removing an object drops its translations (`translations_dropped`)",
        run: crate::translations::translation_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Model, "Translations", "Translate", "edit"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("culture", K::Name(Obj::Culture)),
            P::req("object", K::Json),
            P::req("property", K::Enum(&["caption", "description", "display_folder"])),
            P::req("value", K::Text),
        ],
    },
    Command {
        id: "translation.list",
        label: "List the model's cultures and translated captions, descriptions and display folders",
        params: "{culture?}: returns {cultures: [{name, model_culture, translations, linguistic_metadata}], \
                 count, translations: [{culture, object (as translation.set takes it), property, value}]}",
        run: |s, p| crate::translations::translation_list(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Translations", "list"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::opt("culture", K::Name(Obj::Culture))],
    },
    Command {
        id: "translations.export",
        label: "Export the model's translations to a CSV or XLSX file for translators: one row per object and property, one column per culture",
        params: "{out?: string (.csv or .xlsx; without it nothing is written and the answer carries the \
                 file: {name, media_type, data (base64)}), format?: \"csv\"|\"xlsx\" (default from out's \
                 extension, else csv), cultures?: [name] (default every culture of the model; a culture \
                 the model lacks gives an empty column), missing_only?: bool (only the rows a culture \
                 has no translation for)}: columns Kind, Object ('Table'[Name], \
                 'Table'[Hierarchy].[Level]), Property (caption|description|display_folder), Default \
                 (the model's text) and one per culture; CSV is UTF-8 with a byte order mark, RFC 4180, \
                 a cell starting with = + - @ prefixed with '. Returns {path (with out), format, \
                 cultures, rows, missing_only, bytes}",
        run: |s, p| crate::translations_io::translations_export(s, p),
        server: ServerPolicy::paths(&[PathParam::one("out")]).read_only_unless(&["out"]),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Model, "Translations", "Export translations", "export"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("out", K::Path),
            P::opt("format", K::Enum(&["csv", "xlsx"])),
            P::opt("cultures", K::List),
            P::flag("missing_only", false),
        ],
    },
    Command {
        id: "translations.import",
        label: "Import translations from a CSV or XLSX file in the layout translations.export writes, with a preview and one undo step",
        params: "{path | data (base64 or a data: URL), format?: \"csv\"|\"xlsx\" (default from the \
                 extension or the bytes), preview?: bool}: rows match by Kind and Object \
                 (case-insensitive); every non-empty culture cell sets that translation (an empty cell \
                 changes nothing; nothing is machine-translated); a culture column the model lacks is \
                 added when it holds a translation (one whose language is not in BIcraft's locale tables \
                 needs its region, as in cy-GB, and gives a warning: check its spelling). \
                 At most 32 MB, 200,000 rows, 200 cultures. One undo step; a preview changes nothing. \
                 Returns {preview, format, rows, cultures, cultures_added, changed, unchanged, \
                 changes: [{row, culture, kind, object, property, before, after}], unknown (objects \
                 no longer in the model), stale (Default no longer the model's text), invalid, \
                 duplicates, ignored_columns, *_count, warnings?}",
        run: crate::translations_io::translations_import,
        server: ServerPolicy::paths(&[PathParam::one("path")]),
        replay: Replay::Copy,
        place: Place::ribbon(Tab::Model, "Translations", "Import translations", "import"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("path", K::Path),
            P::opt("data", K::Text),
            P::opt("format", K::Enum(&["csv", "xlsx"])),
            P::flag("preview", false),
        ],
    },
    Command {
        id: "report.custom_visuals",
        label: "List the report's custom visuals: embedded ones (CustomVisuals/ files and their report.json package), AppSource and organization references, and the visuals that use each",
        params: "{}: returns {embedded: [{name, guid, display_name, version, api_version, author, data_roles, roles: [{name, kind, max, drill, display_name, description?}] and role_conditions (as its capabilities declare them), registered, items, metadata_file, files, used_by, issues, bicraft}], public: [{name, used_by}], organization: [{name, path, disabled, used_by}], count, bicraft: [{name, guid, display_name, version, embedded, embedded_version, current, roles, used_by}] (BIcraft's own visuals, embedded or not; a save drops the package of one no visual uses)}; read-only",
        run: |s, p| crate::custom_visuals::report_custom_visuals(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Insert, "Visuals", "Custom visuals", "chart"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[],
    },
    Command {
        id: "report.update_visuals",
        label: "Bring the BIcraft visuals a report holds to this version of BIcraft",
        params: "{visuals?: [names or guids of BIcraft's visuals] (default: all the report uses), dry_run?: bool \
                 (say it, change nothing)}: a report carries the package of each of BIcraft's visuals, and Power BI \
                 draws with it; a setting that came later has no effect until the package is replaced \
                 (visual.format warns of it). Replaces the packages of an earlier version, or of another build of \
                 this one; a newer one is kept. The visuals keep their settings, and may look different: a version \
                 can change what is drawn by default. What an identity or a spec of an earlier BIcraft sets is also said \
                 over the base theme's settings, which Power BI would put first. One undo step. A legacy report is refused. Returns {updated: \
                 [{name, display_name, from, to, used_by, take_effect?: [{visual, settings}]}], current, newer, said_over_theme: [visuals], dry_run}",
        run: crate::visual_versions::report_update_visuals,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Insert, "Visuals", "Update BIcraft's visuals", "reload"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::opt("visuals", K::List), P::flag("dry_run", false)],
    },
    Command {
        id: "visual.import_custom",
        label: "Import a custom visual from a .pbiviz file (Visualizations pane › … › Import a visual from a file)",
        params: "{path | data (base64 or a data: URL)}: a .pbiviz package (a ZIP of package.json and \
                 resources/<guid>.pbiviz.json) of at most 32 MB, read with capped sizes and names \
                 checked; stored as CustomVisuals/<guid>/package.json and resources/… with a \
                 CustomVisual resource package in report.json (PBIR reports; a legacy layout is \
                 refused). The same guid replaces the visual. Its JavaScript is never run: BIcraft \
                 draws its visuals as a placeholder with the package's icon, name and the fields they hold; \
                 the data roles it declares are theirs (visual.bind, the Build pane). Returns {name, \
                 display_name, version, api_version, author, has_icon, has_javascript, files, skipped, \
                 replaced, used_by, warnings}",
        run: crate::custom_visuals::visual_import_custom,
        server: ServerPolicy::paths(&[PathParam::one("path")]),
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Insert, "Visuals", "Import a visual", "import"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::opt("path", K::Path), P::opt("data", K::Text)],
    },
    Command {
        id: "visual.remove_custom",
        label: "Remove a custom visual from the report (Visualizations pane › … › Remove a custom visual)",
        params: "{name (the visual's guid, as report.custom_visuals lists it), force?: bool}: drops \
                 its CustomVisual resource package, its CustomVisuals/<name>/ files and an AppSource \
                 reference of that name. Refused while visuals use it unless force (they stay, drawn \
                 as placeholders). Returns {name, removed_package, removed_files, \
                 removed_public_reference, kept_visuals}",
        run: crate::custom_visuals::visual_remove_custom,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Insert, "Visuals", "Remove a custom visual", "delete"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::req("name", K::Text), P::opt("force", K::Bool)],
    },
    Command {
        id: "visual.scaffold",
        label: "Create a custom visual project: pbiviz.json, capabilities.json with the data roles and format options chosen, a TypeScript visual, its CSS and an icon",
        params: "{folder, name (letters, digits, _), display_name?, guid? (default: name + 32 hex \
                 digits), description?, author?, data_roles?: [\"name:Grouping|Measure|GroupingOrMeasure\
                 [:Display name]\" | {name, kind, display_name}] (default category:Grouping and \
                 measure:Measure), format_options?: [\"object.property:bool|color|numeric|text\
                 [:Display name]\" | {object, property, kind, display_name}] (default dataPoint.fill:color \
                 and dataPoint.fontSize:numeric), overwrite?: bool, template?: default | spec (the BIcraft \
                 Spec visual's own sources, roles and spec.json option: no data_roles or format_options)}: writes pbiviz.json, capabilities.json \
                 (a categorical mapping of the roles, the options as format objects), tsconfig.json, \
                 package.json (editor typings only), src/visual.ts, style/visual.css and assets/icon.png \
                 into folder; a folder holding a pbiviz.json is refused unless overwrite. Returns {folder, \
                 name, display_name, guid, data_roles, format_options, files}",
        run: crate::visual_project::visual_scaffold,
        server: ServerPolicy::paths(&[PathParam::one("folder")]),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Insert, "Custom visuals", "New visual project", "plus"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::req("folder", K::Path),
            P::req("name", K::Text),
            P::opt("display_name", K::Text),
            P::opt("data_roles", K::List),
            P::opt("format_options", K::List),
            P::opt("author", K::Text),
            P::opt("description", K::Text),
            P::opt("guid", K::Text),
            P::flag("overwrite", false),
            P::opt("template", K::Enum(&["default", "spec"])),
        ],
    },
    Command {
        id: "visual.build",
        label: "Compile a custom visual project's TypeScript and bundle it into one JavaScript file (swc, no Node)",
        params: "{folder, out? (default <folder>/dist/visual.js), minify?: bool (default false: local \
                 names shortened, comments and spaces dropped, licence comments kept), source_map?: bool \
                 (default false: the script ends with its source map, the sources included)}: reads \
                 pbiviz.json, the .ts and .js \
                 files under src/ (the entry: tsconfig.json files[0], else src/visual.ts), strips the \
                 types, bundles the relative imports with a module registering the visual's class under \
                 its guid in powerbi.visuals.plugins, and writes the script, after the scripts pbiviz.json \
                 externalJS names (.js files of the project, loaded as a page's own). Package imports \
                 (npm), web addresses, import cycles, import() of a file, LESS styles and .tsx files are \
                 refused with their file and line; types are not checked. Returns {guid, \
                 entry, modules, external_js, out, js_bytes, source_map_bytes, warnings}",
        run: crate::visual_project::visual_build,
        server: ServerPolicy::paths(&[PathParam::one("folder"), PathParam::clearable("out")]),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Insert, "Custom visuals", "Compile a visual", "play"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::req("folder", K::Path),
            P::opt("out", K::Path),
            P::flag("minify", false),
            P::flag("source_map", false),
        ],
    },
    Command {
        id: "visual.pack",
        label: "Package a custom visual project as a .pbiviz file (built with visual.build's compiler)",
        params: "{folder, out? (default <folder>/dist/<guid>.<version>.pbiviz), minify?: bool (default \
                 false: a smaller script, style sheet and JSON), source_map?: bool (default false: the \
                 script ends with its source map, the sources included)}: builds the project \
                 as visual.build does and writes a .pbiviz: package.json (visual, author, resources, \
                 metadata) and resources/<guid>.pbiviz.json (visual, apiVersion, author, capabilities, \
                 content: js, css, iconBase64; stringResources: the texts of pbiviz.json \
                 stringResources files and of stringResources/<locale>/resources.resjson), which \
                 visual.import_custom reads. Returns {guid, \
                 display_name, version, api_version, entry, modules, external_js, locales, out, bytes, \
                 js_bytes, source_map_bytes, has_icon, warnings}",
        run: crate::visual_project::visual_pack,
        server: ServerPolicy::paths(&[PathParam::one("folder"), PathParam::clearable("out")]),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Insert, "Custom visuals", "Package a visual", "export"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::req("folder", K::Path),
            P::opt("out", K::Path),
            P::flag("minify", false),
            P::flag("source_map", false),
        ],
    },
    Command {
        id: "visual.export_bicraft_visual",
        label: "Export one of BIcraft's visuals as a .pbiviz file, for Desktop's Import a visual from a file and for organizational visuals",
        params: "{name: a BIcraft visual's name or guid (bicraftSpec, bicraftHistogram, bicraftBullet, \
                 bicraftBoxPlot, bicraftDumbbell, bicraftOrgChart, bicraftVenn, bicraftMarimekko, \
                 bicraftCalendarHeatmap, bicraftSankey, bicraftScatterPlus, bicraftLineAreaPlus, bicraftWaterfallPlus, bicraftGaugeKpi, bicraftCard, bicraftListSlicer, bicraftMatrix, bicraftMap, bicraftRing; report.custom_visuals `bicraft` lists them) | [names] | \
                 \"all\", out: a .pbiviz file (one visual) or a folder (created when missing; each \
                 visual written as <guid>.<version>.pbiviz)}: writes the package BIcraft embeds in a \
                 report (the same bytes), which visual.import_custom reads back; existing files are \
                 replaced. A list or \"all\" always writes into a folder. Needs no open file and \
                 leaves the session as it is. Returns {out, count, files: [{name, guid, display_name, \
                 version, path, bytes}]}. Also `bicraft-cli visual export`",
        run: crate::builtin_visuals::visual_export_bicraft_visual,
        server: ServerPolicy::paths(&[PathParam::one("out")]),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Insert, "Custom visuals", "Export a BIcraft visual", "export"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::req("name", K::Enum(crate::builtin_visuals::EXPORT_NAMES)),
            P::req("out", K::Path),
        ],
    },
    Command {
        id: "visual.set_spec",
        label: "Draw a visual from a declarative chart spec: marks, encodings, scales, axes and legend (the BIcraft Spec custom visual, no JavaScript to write)",
        params: "{page, visual, spec: object | its JSON text}: the spec (docs/formats/spec-visual.md; \
                 visual.spec_template gives starting ones) has marks (bar, line, point, area, text, rule, \
                 rect, at most 16) whose x, y, x2, y2, color, size and label read `category` and \
                 `value` / `value.N` (the visual's category and its measures in order), x and y scales \
                 (band, linear, time), axes, gridlines, a palette and a legend; at most 32 KB, checked \
                 with every error's place. Embeds the BIcraft Spec custom visual in the report when it \
                 is missing or older (a PBIR report), turns the visual into one (its first column goes to \
                 the category role, its second one to facet, the small multiples, its measures and \
                 aggregations to values) and stores the spec in its spec.json property. Power BI draws it with the visual's TypeScript; report.render, PDF \
                 export and the app draw the same layout. Returns {visual, visual_type, converted_from, \
                 installed, marks, values_used, fields, dropped, spec_bytes, warnings}",
        run: crate::spec_visual::visual_set_spec,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Visual, "Type", "Chart spec", "chart"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("spec", K::Json),
        ],
    },
    Command {
        id: "visual.spec_template",
        label: "A starting chart spec for the BIcraft Spec visual (bar, line, area, point, scatter, combo, text, rule)",
        params: "{kind? (default bar): bar | line | area | point | scatter | combo | text | rule}: returns \
                 {kind, spec, kinds, visual_type, roles, fields, marks, max_spec_bytes, doc}; read-only. \
                 Pass the spec to visual.set_spec",
        run: |s, p| crate::spec_visual::visual_spec_template(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Chart spec template", "chart"),
        shortcut: None,
        enabled: &[],
        form: &[P::opt("kind", K::Enum(bicraft_render::spec::TEMPLATES))],
    },
    Command {
        id: "visual.set_bicraft_visual",
        label: "Turn a visual into one of BIcraft's own chart visuals: histogram, bullet chart, box plot, dumbbell or slope chart",
        params: "{page, visual, kind: histogram | bullet | box_plot | dumbbell, options?: {object: {property: \
                 value | null}}}: embeds the visual's package (built from BIcraft's TypeScript by its own \
                 bundler, docs/formats/bicraft-visuals.md) in the report when it is missing or older (a PBIR \
                 report), turns the visual into it (columns go to its grouping roles, measures and \
                 aggregations to its measure roles, in order while they have room; the rest is `dropped`) and \
                 sets its format options, each checked (histogram: bins.count 1-200, bins.size, bins.cumulative, \
                 bins.density, bins.curve, colors.fill, colors.curve, colors.grid, labels.show, axis.start, axis.end, \
                 axis.gridlines, axis.title; bullet: bands.first/second/third as % of the target, bands.color (default the \
                 value colour), bands.opacity 0-100 (the lowest band's, each next one lighter; default 30), \
                 bar.thickness 5-100 (% of the bands' thickness), target.width 1-12 px, target.length 10-100 \
                 (% of the bands' thickness), colors.value (a colour, or {measure: \"[Colour]\"}: a measure \
                 whose text sets each row's colour, the format pane's fx), colors.target, labels.show (the \
                 Style card's style.card switches the card off; a hidden value axis, valueAxis.show false, \
                 takes no room; targets that are all 1 make a percent scale); box_plot: box.mean, box.outliers, box.horizontal, box.notch, box.violin, \
                 box.shape boxes | ranges (lowest to highest on one scale) | values (each value under the density), \
                 box.center median | mean and box.key (the last two shapes), colors.fill, colors.median, colors.mean, \
                 colors.outliers, colors.low/middle/high (the ranges' scale), colors.grid, axis.start, axis.end, axis.gridlines, axis.title; dumbbell: \
                 style.slope, colors.start, colors.end (each also a {measure}), colors.line, colors.grid, labels.show, \
                 axis.start, axis.end, axis.gridlines; null removes one; the app's Format pane has a card row for \
                 each). Roles: histogram values (column), frequency; bullet category, value, target, bands (up to \
                 4), maximum, tooltips (up to 5); box_plot category, sample (the items), value; dumbbell \
                 category, start, end, tooltips (up to 5). Power \
                 BI draws it with the visual's script; report.render, PDF export and the app draw the same \
                 layout. Returns {visual, kind, visual_type, display_name, converted_from, installed, fields, \
                 dropped, options, warnings}",
        run: crate::bvis::visual_set_bicraft_visual,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Visual, "Type", "BIcraft chart", "chart"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("kind", K::Enum(bicraft_render::bvis::KINDS)),
            P::opt("options", K::Json),
        ],
    },
    Command {
        id: "report.validate",
        label: "Validate the report: PBIR schemas, structure, data roles, report measures, and every field against the model",
        params: "{values?: bool (default false)}: returns {valid, error_count, warning_count, checked_against_model, schema_issues, \
                 issues}; unknown tables, columns and measures in visuals and filters are errors; data \
                 roles are checked per built-in visual type (unknown role, measure in a column-only role, \
                 too many fields: errors; nothing to draw: warning); report-level measures' DAX is \
                 validated; visuals sticking out of their page and overlapping visible visuals are warnings; \
                 data labels inside their bars with less than 4.5:1 of contrast are a warning per series \
                 (`series`, `ratio`; `labels_not_checked`: the charts whose values could not be evaluated in time); \
                 a visual whose values give an error, one that shows nothing although its tables have rows (its \
                 filters keep none) and a field that filters none of the visual's values are warnings, said of \
                 the visuals evaluated already, and of all of them with `values` (`values_not_checked`: the \
                 others); actions, tooltip pages, pictures, themes and custom visuals the file does not hold, a \
                 visual without a field, a sum over a text are warnings; texts under 8 pt are a warning; `next?` names the command that repairs what was found; \
                 a field projected under its queryRef and that queryRef plus a digit suffix (`Sum(T.C)`, `Sum(T.C)1`) is an error that \
                 report.repair fixes",
        run: |s, p| report::report_validate(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::pane("Problems pane", "Validate report", "validate"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::flag("values", false)],
    },
    Command {
        id: "report.contrast",
        label: "Check the contrast of the report's colours, or of a theme's: text on its background, shapes and series on what surrounds them",
        params: "{page?: string | number (a page name, display name or 0-based index; default every page), \
                 include_theme?: bool (default false: the report's theme too), theme?: object (or JSON text) | \
                 builtin?: string (a built-in theme id): that theme alone, no report needed, min_text?: \
                 number (default 4.5), min_large_text?: number (default 3: 18 pt, or 14 pt in bold), \
                 min_shapes?: number (default 3), min_series?: number (default 3), failures_only?: bool \
                 (default false)}: returns {passed, failures, checked, omitted, limits: {text, large_text, \
                 shapes, series}, pairs: [{check: text|large_text|shapes|series, part (title, label, table, \
                 card, button, slicer, text box, shape, series, or the theme's property), color, background, \
                 ratio, min, passes, page?, page_name?, visual?, visual_type?, text?, count?}], notes (what was \
                 not judged)}. Pages are judged as bicraft draws them, without the viewer's slicers and \
                 selections; ratios are WCAG 2.1's. The `contrast` rule of project.test runs the same check",
        run: |s, p| crate::contrast::report_contrast(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Check contrast", "contrast"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::opt("page", K::Name(Obj::Page)),
            P::flag("include_theme", false),
            P::opt("theme", K::Json),
            P::opt("builtin", K::Text),
            P::opt("min_text", K::Number),
            P::opt("min_large_text", K::Number),
            P::opt("min_shapes", K::Number),
            P::opt("min_series", K::Number),
            P::flag("failures_only", false),
        ],
    },
    Command {
        id: "report.repair",
        label: "Repair report defects Power BI Desktop cannot open that report.validate reports as fixable",
        params: "{page?, visual? (needs page)}: default every visual. Points every projection of a \
                 field projected under its queryRef plus a digit suffix (a query saved by an older bicraft) at its first \
                 queryRef, so the query selects the field once (legacy layouts lose the duplicate \
                 select item on save), and puts the visuals of a group saved by bicraft 0.9.0 or before back \
                 in it (with visual: that one's group), and gives another internal name to the second of two pages, or visuals of \
                 a page, that macOS or Windows takes for one folder, which no save writes; returns {count, fixed: [{page, visual, kind: \
                 duplicate_query_ref, kept, replaced} | {page, visual (the group), kind: shifted_group, moved} | \
                 {page, visual?, kind: one_folder, renamed: {from, to}}]}",
        run: crate::report_repair::report_repair,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Analyze, "Validate", "Repair report", "settings"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::opt("page", K::Name(Obj::Page)),
            P::opt("visual", K::Name(Obj::Visual)),
        ],
    },
    Command {
        id: "report.rebind",
        label: "Re-bind every report reference to a field (one the model lacks, or replaced) to another field",
        params: "{from: \"Table[Name]\" (a column or measure the model does not have, or \"[Measure]\"), to: field \
                 (a column or measure of the model), replace?: bool (default false; true: also a \
                 `from` the model has, to show another field in its place everywhere in the report)}, or two hierarchy levels as \
                 Table[Hierarchy].[Level]: every reference of that kind (as `to`'s) \
                 in visual roles, sorts, filters, drillthrough and tooltip bindings, formatting, \
                 bookmarks and properties is pointed at `to`, with the queryRefs and selectors \
                 that name it, as a rename with update_report does; refused when `from` is in the \
                 model without `replace`, nothing refers to it, or a reference goes through a query alias shared \
                 with other fields. Returns {from, to, kind, affected_bindings, \
                 affected_binding_count, other_references, other_reference_count, query_refs_updated?} \
                 (levels: {from, to, kind, reference_count, query_refs_updated})",
        run: crate::report_fix::report_rebind,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Re-bind field", "link"),
        shortcut: None,
        enabled: &[Need::Report, Need::Model],
        form: &[
            P::req("from", K::Text),
            P::req("to", K::Field),
            P::flag("replace", false),
        ],
    },
    Command {
        id: "report.remove_reference",
        label: "Remove what refers to a field at one place: a drillthrough or tooltip field, conditional formatting, a bookmark's state",
        params: "{place, field? (column, measure or Table[Hierarchy].[Level]; every place but selector \
                 and interaction), page?, visual?, bookmark?, query_ref?}. Places: drillthrough {page} \
                 removes the page's drillthrough (or \
                 tooltip) filter cards on the field and their binding parameters; formatting {page, \
                 visual}, {page} or {} (the report) \
                 removes the formatted properties naming the field (an entry whose selector names \
                 it goes whole, and an entry or object left empty); bookmark {bookmark} removes each entry \
                 of the bookmark's lists (filters, sorts, formatting) naming it; sort {page, visual} the \
                 visual's sorts on it; filter {page, visual}, {page} or {} the filter cards naming it; \
                 property {page, visual}, {page} or {} the entries of any other saved list naming it (a \
                 matrix's expanded rows); selector {page, visual, query_ref} the formatting keyed to a \
                 queryRef no field of the visual has; interaction {page, visual} the interactions with \
                 a visual that is not on the page. Refused, changing \
                 nothing, when nothing there names the field or a reference would remain. \
                 Returns {field | query_ref | visual, place, at, removed}",
        run: crate::report_fix::report_remove_reference,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Clear reference", "minus"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::opt("field", K::Text),
            P::req(
                "place",
                K::Enum(&[
                    "drillthrough",
                    "formatting",
                    "bookmark",
                    "sort",
                    "filter",
                    "property",
                    "selector",
                    "interaction",
                ]),
            ),
            P::opt("page", K::Name(Obj::Page)),
            P::opt("visual", K::Name(Obj::Visual)),
            P::opt("bookmark", K::Text),
            P::opt("query_ref", K::Text),
        ],
    },
    Command {
        id: "visual.fix_query_refs",
        label: "Give a visual's projections whose queryRef names another field their own queryRef",
        params: "{page, visual}: each projection of the visual's query whose queryRef names \
                 another field (REPORT_STALE_QUERYREF) takes the field's own (`Sales.Total`, \
                 `Sum(Sales.Amount)`) unless another projection of the visual has it; formatting \
                 selectors, expansion states, the visual's state in bookmarks and the phone \
                 layout follow. Returns {renamed: [{role, field, from, to}], kept, references_updated}",
        run: crate::report_fix::visual_fix_query_refs,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Fix queryRefs", "settings"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
        ],
    },
    Command {
        id: "report_measure.list",
        label: "List the report-level measures (reportExtensions.json / legacy modelExtensions), validated against the model",
        params: "{}: returns {count, measures: [{table, name, expression, data_type, format_string, \
                 description, display_folder, hidden, store, valid?, diagnostics?}], store}",
        run: |s, p| crate::report_measures::report_measure_list(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Report measures", "list"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[],
    },
    Command {
        id: "report_measure.add",
        label: "Add a report-level measure (PBIR reportExtensions.json); its DAX is validated against the model",
        params: "{table, name, expression, format_string?, data_type? (default: the expression's type), \
                 description?, display_folder?, hidden?, force?: keep invalid DAX}: visuals bind it as \
                 [name] or table[name]; on a legacy layout, only one that has report measures, without \
                 description or display_folder",
        run: crate::report_measures::report_measure_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Model, "Report measures", "New report measure", "measure"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("name", K::Text),
            P::req("expression", K::Dax),
            P::opt("format_string", K::Text),
            P::opt("data_type", K::Text),
            P::opt("description", K::Text),
            P::opt("display_folder", K::Text),
            P::flag("hidden", false),
            P::flag("force", false),
        ],
    },
    Command {
        id: "report_measure.set",
        label: "Change a report-level measure's expression or properties",
        params: "{name, table?, expression?, format_string?, data_type?, description?, display_folder?, \
                 hidden?, force?}: null or \"\" removes format_string, description, display_folder; on a \
                 legacy layout neither description nor display_folder",
        run: crate::report_measures::report_measure_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Model, "Report measures", "Edit report measure", "edit"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("name", K::Name(Obj::ReportMeasure)),
            P::opt("table", K::Name(Obj::Table)),
            P::opt("expression", K::Dax),
            P::opt("format_string", K::Text),
            P::opt("data_type", K::Text),
            P::opt("description", K::Text),
            P::opt("display_folder", K::Text),
            P::opt("hidden", K::Bool),
            P::flag("force", false),
        ],
    },
    Command {
        id: "report_measure.remove",
        label: "Remove a report-level measure",
        params: "{name, table?}: warns about visuals, filters and report measures still using it",
        run: crate::report_measures::report_measure_remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Model, "Report measures", "Delete report measure", "delete"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("name", K::Name(Obj::ReportMeasure)),
            P::opt("table", K::Name(Obj::Table)),
        ],
    },
    Command {
        id: "report.apply",
        label: "Make the report match a declarative spec (pages and visuals); re-applying is a no-op",
        params: "{spec: {pages: [{key | name, display_name?, width?, height?, display_option?, hidden?, \
                 direction?, layout?, visuals?: [{key | name, type, x?, y?, width?, height?, z?, place?, \
                 hidden?, direction?, fields?: [{role, field} | {role, raw}], props?}]}], active_page?, turn_for_desktop?}, prune?: \
                 true|\"visuals\"|\"all\", dry_run?: bool, force?: bool}: creates what is missing, \
                 updates what differs, leaves the rest. A `key` (any string) always maps to the same \
                 20-hex name, so re-runs never duplicate; `name` matches an existing object. Omitted \
                 properties are left alone; `fields` replaces the visual's bindings. A visual without \
                 x/y/width/height (or with `place`) is placed by the page `layout`. prune: true removes \
                 unlisted visuals of listed pages, \"all\" also unlisted pages. Everything is checked \
                 first: any error changes nothing. A `type` may be one of BIcraft's visuals by name or \
                 guid, as with visual.add: its roles are checked and its package embedded on first use \
                 (`installed`); a new Spec visual without a spec starts with visual.spec_template's. \
                 Returns {change_count, changes, summary, warnings, ids, installed}",
        run: crate::report_apply::report_apply,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Apply spec", "check"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("spec", K::Json),
            P::opt("prune", K::Json),
            P::flag("dry_run", false),
            P::flag("force", false),
        ],
    },
    Command {
        id: "report.check",
        label: "Compare the report with a declarative spec: the changes report.apply would make, and its errors",
        params: "{spec, prune?, force?}: as report.apply, but changes nothing; returns {valid, in_sync, \
                 change_count, changes: [{action: create|update|remove|reorder|set_active, kind, page, \
                 visual?, key?, properties?}], errors: [{at, message}], warnings, ids}",
        run: |s, p| crate::report_apply::report_check(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::File, "Export", "Compare with spec", "compare"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("spec", K::Json),
            P::opt("prune", K::Json),
            P::flag("force", false),
        ],
    },
    Command {
        id: "report.extract",
        label: "The report as a declarative spec (pages and visuals by name) that report.apply accepts",
        params: "{page? (name or display name: only that page)}: applying the result to the same \
                 report changes nothing; edit it and apply it to change the report",
        run: |s, p| crate::report_apply::report_extract(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::File, "Export", "Extract spec", "export"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::opt("page", K::Name(Obj::Page))],
    },
    Command {
        id: "page.add",
        label: "Add a report page",
        params: "{display_name, width? (default 1280), height? (default 720), display_option?: \
                 FitToPage|FitToWidth|ActualSize (default FitToPage), index? (default: last), key?}: returns the \
                 generated page name (20 hex digits, as Desktop); with `key`, the name report.apply \
                 gives that key",
        run: report::page_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Insert, "Pages", "New page", "page"),
        shortcut: Some("Ctrl+M"),
        enabled: &[Need::Report],
        form: &[
            P::req("display_name", K::Text),
            P::opt("width", K::Integer),
            P::opt("height", K::Integer),
            P::opt(
                "display_option",
                K::Enum(&["FitToPage", "FitToWidth", "ActualSize"]),
            ),
            P::opt("index", K::Integer),
            P::opt("key", K::Text),
        ],
    },
    Command {
        id: "page.remove",
        label: "Remove a report page with its visuals",
        params: "{page (name or display name)}: the last page cannot be removed",
        run: report::page_remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::Page, "Delete page", "delete"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::req("page", K::Name(Obj::Page))],
    },
    Command {
        id: "page.rename",
        label: "Change a page's display name",
        params: "{page (name or display name), display_name}",
        run: report::page_rename,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::Page, "Rename page", "rename"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("display_name", K::Text),
        ],
    },
    Command {
        id: "page.move",
        label: "Move a page to another position",
        params: "{page (name or display name), index: 0-based position}",
        run: report::page_move,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::Page, "Move page", "chevron-right"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::req("page", K::Name(Obj::Page)), P::req("index", K::Integer)],
    },
    Command {
        id: "page.set_active",
        label: "Make a page the one the report opens on",
        params: "{page (name or display name)}",
        run: report::page_set_active,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::Page, "Open on this page", "pin"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::req("page", K::Name(Obj::Page))],
    },
    Command {
        id: "page.set_landing",
        label: "Make a page the landing page, which the report always opens on for every reader, or clear it",
        params: "{page?: name or display name, clear?: bool}: written as pages.json `landingPageName` \
                 (PBIR pagesMetadata 1.1.0), which takes precedence over the page the report opens \
                 on (page.set_active); `clear` removes it. A legacy layout (Report/Layout) has no \
                 such setting and is refused. Removing the page clears it. Returns {landing_page, \
                 display_name, previous, changed}",
        run: report::page_set_landing,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::Page, "Set as landing page", "home"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::opt("page", K::Name(Obj::Page)), P::flag("clear", false)],
    },
    Command {
        id: "page.set_display_option",
        label: "Set how a page is scaled: fit to page, fit to width or actual size (View › Page view)",
        params: "{page (name or display name), display_option: FitToPage|FitToWidth|ActualSize}: \
                 written as the page's displayOption. Returns {page, display_option, previous, changed}",
        run: report::page_set_display_option,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::View, "Page view", "Page view", "fit-width"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("display_option", K::Enum(report::DISPLAY_OPTIONS)),
        ],
    },
    Command {
        id: "visual.add",
        label: "Add a visual to a page, optionally with fields",
        params: "{page, visual_type (e.g. card, clusteredColumnChart, tableEx (table), pivotTable (matrix), \
                 slicer, lineChart; everyday names such as matrix or column chart are understood), x, y, \
                 width, height, z?, title?: string, fields?: [{role, field} | {role, hierarchy, table?}], force?: bool}: \
                 `hierarchy` binds every level of a hierarchy, after the role's other fields; a field is \
                 \"Table[Column]\", \"[Measure]\" or \"Sum(Table[Column])\" (Sum, Avg, Count, Min, Max, CountNonNull, Median, \
                 StandardDeviation, Variance), resolved against the model (unknown fields are rejected \
                 unless force); roles are the visual's data roles (Values, Category, Y, Legend, Rows...). \
                 One of BIcraft's visuals (`bicraftSpec`; report.custom_visuals `bicraft` lists them) is \
                 named or given by its guid: the visual carries the guid, its roles are checked and its \
                 package is embedded on first use (a missing or older build replaced, `installed`; PBIR \
                 reports only); a Spec visual starts with visual.spec_template's bar spec, which draws \
                 each value bound as its own series (`spec_template`). Returns the generated visual name; with \
                 `key?`, the name report.apply gives that key on that page",
        run: report::visual_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Insert, "Visuals", "New visual", "chart"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual_type", K::Name(Obj::VisualType)),
            P::req("x", K::Number),
            P::req("y", K::Number),
            P::req("width", K::Number),
            P::req("height", K::Number),
            P::opt("z", K::Integer),
            P::opt("title", K::Text),
            P::opt("fields", K::List),
            P::flag("force", false),
            P::opt("key", K::Text),
        ],
    },
    Command {
        id: "page.set_direction",
        label: "Set the reading direction of a page or of visuals: left to right, right to left, the language's",
        params: "{page, direction: none|auto|ltr|rtl, visual? | visuals?: [names]}: without visuals, \
                 the page's direction, which its visuals follow; with them, their own, which wins over \
                 the page's. By default none is set: a page is drawn from left to right whatever the \
                 model's language, as Power BI Desktop shows it, and a visual as its page; `none` \
                 removes a direction. `auto` follows the report's language (the model's culture). \
                 BIcraft draws a right-to-left visual with its first \
                 column, axis and legend at the right; the visuals keep their place on the page. Kept \
                 as the page's or visual's `BIcraft_Direction` annotation (PBIR reports only). Power BI \
                 Desktop shows such a report from left to right: `note` says so here, and `warnings` when it is \
                 saved. Returns {page, direction, right_to_left (the page), changed, visuals?: \
                 [{visual, right_to_left}], note?}",
        run: crate::direction::page_set_direction,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Format pane", "Reading direction", "align"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("direction", K::Enum(crate::direction::DIRECTIONS)),
            P::opt("visual", K::Name(Obj::Visual)),
            P::opt("visuals", K::List),
        ],
    },
    Command {
        id: "report.turn_for_desktop",
        label: "Write the file so that Power BI Desktop shows the report from right to left too",
        params: "{on?: bool}: an option of the report, off by default; without `on`, only what it is. On, \
                 a save writes the visuals and pages that read from right to left (page.set_direction) turned \
                 with the settings Power BI Desktop has: a table's fields in the opposite order, alignments, \
                 the sides of axes and legends, sorts, the places on the page, texts that start in Arabic or \
                 Hebrew. The session, every command and BIcraft's own drawing keep the author's order: \
                 opening the file turns it back, with the changes made in Desktop. PBIR reports only. What \
                 Desktop has no setting for (a matrix's row headers, a classic slicer or card) stays from \
                 left to right, is never replaced and is listed here and by every save. Returns {on, \
                 changed, right_to_left (how many visuals), not_turned: [{page, visual, type, title?, \
                 whole (its body or an order in it, not a small part), stays: [what], instead? (a visual that turns)}], note?}",
        run: crate::turn::report_turn_for_desktop,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Format pane", "Turn for Power BI Desktop", "align"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::opt("on", K::Bool)],
    },
    Command {
        id: "visual.set_position",
        label: "Move or resize a visual",
        params: "{page, visual, x?, y?, z?, width?, height?}: only the given values change",
        run: |s, p| crate::heat_grid::following(s, p, report::visual_set_position),
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Format pane", "Position and size", "fit-small"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("x", K::Number),
            P::opt("y", K::Number),
            P::opt("z", K::Integer),
            P::opt("width", K::Number),
            P::opt("height", K::Number),
        ],
    },
    Command {
        id: "visual.place",
        label: "Put a visual on a grid cell of its page",
        params: "{page, visual, col, row (0-based), col_span? (default 1), row_span? (default 1), \
                 grid?: {columns? (12), rows? (8), margin? (16), gutter? (16)}}: sets x, y, width and \
                 height to whole pixels (a group's members move with it); returns the position and \
                 overlap `warnings`",
        run: |s, p| crate::heat_grid::following(s, p, crate::layout::visual_place),
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Format, "Arrange", "Align to grid", "grid"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("col", K::Integer),
            P::req("row", K::Integer),
            P::opt("col_span", K::Integer),
            P::opt("row_span", K::Integer),
            P::opt("grid", K::Json),
        ],
    },
    Command {
        id: "page.arrange",
        label: "Lay out a page's visuals on shelves or a grid",
        params: "{page, layout?: \"shelf\" (default) | \"grid\" | {shelf: {margin?, gutter?}} | \
                 {grid: {columns?, rows?, margin?, gutter?}}, visuals?: [name | {visual, place?}], \
                 dry_run?: bool}: without `visuals`, every visible top-level visual in reading order. \
                 `place`: null (default size by visual type), {width?, height?} (px or \"50%\"), \
                 {col, row, col_span?, row_span?} or {col_span?, row_span?} (grid), or {x, y, width, \
                 height}. Fails, naming the visual and the missing room, when something does not fit. \
                 Returns `arranged` [{visual, position, previous}] and overlap `warnings`; `dry_run` \
                 changes nothing",
        run: |s, p| crate::heat_grid::following(s, p, crate::layout::page_arrange),
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Format, "Arrange", "Arrange visuals", "grid"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::opt("layout", K::Json),
            P::opt("visuals", K::List),
            P::flag("dry_run", false),
        ],
    },
    Command {
        id: "visual.bind",
        label: "Bind a field to a visual's data role",
        params: "{page, visual, role, field: \"Table[Column]\"|\"[Measure]\"|\"Sum(Table[Column])\", \
                 index? (position in the role, default last), replace?: bool (when the role has no room, \
                 take the place of the field at index, or of the last: `replaced` names it), force?: bool}",
        run: crate::slicer_sync::visual_bind,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Visualizations pane", "Add field", "plus"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("role", K::Name(Obj::DataRole)),
            P::req("field", K::Field),
            P::opt("index", K::Integer),
            P::flag("replace", false),
            P::flag("force", false),
        ],
    },
    Command {
        id: "visual.unbind",
        label: "Remove a field (or every field) from a visual's data role",
        params: "{page, visual, role, field? | index? (its position in the role; default: every \
                 field of the role)}",
        run: crate::slicer_sync::visual_unbind,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Visualizations pane", "Remove field", "minus"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("role", K::Name(Obj::DataRole)),
            P::opt("field", K::Field),
            P::opt("index", K::Integer),
        ],
    },
    Command {
        id: "visual.move_field",
        label: "Move a field of a visual inside its data role, or to another role",
        params: "{page, visual, role, field | index (its position in the role), to_role? (default: \
                 the same role), to_index? (position in the target role, default last), \
                 replace?: bool (as visual.bind), force?: bool}: one step, as dragging a field in the Build pane",
        run: crate::slicer_sync::visual_move_field,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Visualizations pane", "Move field", "sort"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("role", K::Name(Obj::DataRole)),
            P::opt("field", K::Field),
            P::opt("index", K::Integer),
            P::opt("to_role", K::Name(Obj::DataRole)),
            P::opt("to_index", K::Integer),
            P::flag("replace", false),
            P::flag("force", false),
        ],
    },
    Command {
        id: "visual.group_dates",
        label: "Show the dates of a visual's field by year, month, day or hour",
        params: "{page, visual, role, field | index (its position in the role), unit: \"year\"|\"month\"|\"day\"|\
                 \"hour\", name? (of the new column, default \"<column> (<unit>)\")}: a date column with its time has \
                 a point a minute on an axis. Adds the bins column of that unit (as column.group), or takes the one \
                 the table has, and puts it in the place of the field. One undo step. Returns {table, column, unit, \
                 added, replaced, fields, warnings}",
        run: crate::date_axis::visual_group_dates,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Visualizations pane", "Show dates by", "calendar"),
        shortcut: None,
        enabled: &[Need::Report, Need::Model],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("role", K::Name(Obj::DataRole)),
            P::opt("field", K::Field),
            P::opt("index", K::Integer),
            P::req("unit", K::Enum(crate::date_axis::UNITS)),
            P::opt("name", K::Text),
        ],
    },
    Command {
        id: "visual.set_aggregation",
        label: "Summarize a column field of a visual (Sum, Average, Count…) or show it as is",
        params: "{page, visual, role, field | index (its position in the role), aggregation: Sum | \
                 Avg | Count | Min | Max | CountNonNull | Median | StandardDeviation | Variance | \
                 null (don't summarize), force?: bool}",
        run: crate::visual_fields::visual_set_aggregation,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Visualizations pane", "Summarize", "measure"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("role", K::Name(Obj::DataRole)),
            P::opt("field", K::Field),
            P::opt("index", K::Integer),
            P::req("aggregation", K::Enum(AGGREGATION_NAMES)),
            P::flag("force", false),
        ],
    },
    Command {
        id: "visual.set_type",
        label: "Change a visual's type; its fields move to the new type's data roles",
        params: "{page, visual, visual_type}: each field keeps its role when the new type has it, \
                 else goes to the first role that takes it and has room; fields no role takes are \
                 dropped (`dropped`); formatting is kept. One of BIcraft's visuals (by name or guid) \
                 takes its own roles and is embedded on first use, as with visual.add (`installed`); \
                 a custom visual the report embeds takes the roles its package declares; \
                 a Spec visual without a spec starts with visual.spec_template's (`spec_template`). \
                 Returns {fields, moved, dropped, warnings}",
        run: crate::visual_fields::visual_set_type,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Visual, "Type", "Change type", "chart"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("visual_type", K::Name(Obj::VisualType)),
        ],
    },
    Command {
        id: "visual.rename_field",
        label: "Rename a field for one visual (its display name in titles, axes and headers)",
        params: "{page, visual, role, field? | index?, name: text | null}: the binding is named by its \
                 field text or its position in the role; name null or \"\" restores the field's own \
                 name. Written as the projection's displayName. Returns {fields, renamed}",
        run: crate::visual_fields::visual_rename_field,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Rename for this visual", "rename"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("role", K::Name(Obj::DataRole)),
            P::opt("field", K::Field),
            P::opt("index", K::Integer),
            P::req("name", K::Text),
        ],
    },
    Command {
        id: "visual.show_value_as",
        label: "Show a visual's value field as a percentage of the grand total, or of its matrix column or row total",
        params: "{page, visual, role, field? | index?, as: none | percent_of_grand_total | \
                 percent_of_column_total | percent_of_row_total}: the field is a measure or a \
                 summarized column; column and row totals need a matrix with a column or a \
                 hierarchy level in Columns / Rows. Written as the projection's Arithmetic(field / ScopedEval(field, scope)), the scope the Columns or Rows role (RoleRef). \
                 Returns {fields, as}",
        run: crate::visual_fields::visual_show_value_as,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Show value as", "measure"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("role", K::Name(Obj::DataRole)),
            P::opt("field", K::Field),
            P::opt("index", K::Integer),
            P::req("as", K::Enum(crate::visual_fields::SHOW_VALUE_AS)),
        ],
    },
    Command {
        id: "visual.show_items_no_data",
        label: "Show or hide the items with no data of a visual's category role",
        params: "{page, visual, role, show: bool}: with show, the role's category values are listed \
                 even where every value is blank (Desktop's \"Show items with no data\"). Written as \
                 the role's showAll in the visual's query. Returns {role, show}",
        run: crate::visual_fields::visual_show_items_no_data,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Show items with no data", "list"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("role", K::Name(Obj::DataRole)),
            P::req("show", K::Bool),
        ],
    },
    Command {
        id: "visual.set_data_format",
        label: "Set a field's data format for one visual (Format pane › General › Data format), without changing the model",
        params: "{page, visual, role, field? | index?, type?: auto | general | whole | decimal | \
                 percentage | currency | scientific | date | custom, format?: custom format string \
                 | null, decimals? (0-15, default 2), thousands? (default true, false for a \
                 percentage), currency_symbol? (default $), date_format? (default Short Date; \
                 Short Date, Long Date, General Date, Long Time, Short Time are written d, D, G, \
                 T, t)}: written as the projection's visual-scoped `format` (public PBIR schema) \
                 in the strings Power BI Desktop's card writes (G, 0.00E+000, a three-section $ or \
                 € currency); auto or null removes it and the model's format applies again. The visual's values are displayed with it. Returns \
                 {field, format, fields}",
        run: crate::sparklines::visual_set_data_format,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Format pane", "Data format", "format"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("role", K::Name(Obj::DataRole)),
            P::opt("field", K::Field),
            P::opt("index", K::Integer),
            P::opt("type", K::Enum(crate::sparklines::FORMAT_TYPES)),
            P::opt("format", K::Text),
            P::opt("decimals", K::Integer),
            P::opt("thousands", K::Bool),
            P::opt("currency_symbol", K::Text),
            P::opt("date_format", K::Text),
        ],
    },
    Command {
        id: "visual.add_sparkline",
        label: "Add a sparkline to a table or matrix: a small line or column chart of a measure over a column, in each row",
        params: "{page, visual, y: measure or column, summarization? (a column's: Sum by default, \
                 Average, Min, Max, Count, CountNonNull, Median…), x: Table[Column] (typically a \
                 date), apply_calculation_group_to?: point (default, as Desktop's Add dialog) | \
                 sparkline | null, chart_type?: line | column, color?, width?, markers?: [all, \
                 highest, lowest, first, last, negative, isolated] (none given: isolated points \
                 only), marker_color?, \
                 marker_shape?, marker_size?}: tables and matrices take up to 5 sparklines of up to \
                 52 points. Written as a SparklineData projection in Values and an \
                 objects.sparklines entry selected by its queryRef. Returns {index, query_ref, \
                 fields, warnings}",
        run: crate::sparklines::visual_add_sparkline,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Insert, "Sparklines", "Add a sparkline", "chart"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("y", K::Field),
            P::opt("summarization", K::Enum(crate::sparklines::SUMMARIZATIONS)),
            P::req("x", K::Field),
            P::opt("apply_calculation_group_to", K::Enum(&["point", "sparkline"])),
            P::opt("chart_type", K::Enum(crate::sparklines::CHART_TYPES)),
            P::opt("color", K::Color),
            P::opt("width", K::Number),
            P::opt("markers", K::List),
            P::opt("marker_color", K::Color),
            P::opt("marker_shape", K::Enum(crate::sparklines::MARKER_SHAPES)),
            P::opt("marker_size", K::Number),
        ],
    },
    Command {
        id: "visual.edit_sparkline",
        label: "Edit a sparkline of a table or matrix: its Y axis, summarization, X axis, chart type, colour, width and markers",
        params: "{page, visual, index? (among the visual's sparklines; needed when it has several), y?, \
                 summarization?, x?, apply_calculation_group_to?, chart_type?, color?, width?, \
                 markers?, marker_color?, marker_shape?, marker_size?}: the sparkline keeps its \
                 queryRef (its look stays with it); null removes a look property. Remove a \
                 sparkline with visual.unbind. Returns {index, query_ref, changes, fields}",
        run: crate::sparklines::visual_edit_sparkline,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Edit sparkline", "chart"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("index", K::Integer),
            P::opt("y", K::Field),
            P::opt("summarization", K::Enum(crate::sparklines::SUMMARIZATIONS)),
            P::opt("x", K::Field),
            P::opt("apply_calculation_group_to", K::Enum(&["point", "sparkline"])),
            P::opt("chart_type", K::Enum(crate::sparklines::CHART_TYPES)),
            P::opt("color", K::Color),
            P::opt("width", K::Number),
            P::opt("markers", K::List),
            P::opt("marker_color", K::Color),
            P::opt("marker_shape", K::Enum(crate::sparklines::MARKER_SHAPES)),
            P::opt("marker_size", K::Number),
        ],
    },
    Command {
        id: "visual.calculation.add",
        label: "Add a visual calculation to a visual: a DAX expression over the visual matrix (RUNNINGSUM, MOVINGAVERAGE, PREVIOUS, COLLAPSE…)",
        params: "{page, visual, expression, name? (default Calculation, Calculation 2…), role? (default the \
                 visual's value role), hidden?, force?, preview?}: the expression refers to the visual's \
                 fields by name in brackets ([Sum of Amount]) and to its axes (ROWS, COLUMNS, ROWPAGES, \
                 ROWS COLUMNS); it is bound against them first (force keeps an invalid one, its \
                 diagnostics in warnings). Written as a NativeVisualCalculation projection. Returns \
                 {name, expression, role, hidden, fields, warnings}; preview changes nothing and adds \
                 the data the visual would show with the calculation (data)",
        run: crate::visual_calcs::add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::Visual, "New calculation", "calculator"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("expression", K::Dax),
            P::opt("name", K::Text),
            P::opt("role", K::Name(Obj::DataRole)),
            P::flag("hidden", false),
            P::flag("force", false),
            P::flag("preview", false),
        ],
    },
    Command {
        id: "visual.calculation.set",
        label: "Change a visual calculation's expression or name, or hide or show any field of a visual",
        params: "{page, visual, name, expression?, new_name?, hidden?, force?, preview?}: name is a visual \
                 calculation's name or the name of a field of the visual; expression and new_name apply to \
                 calculations only (a calculation others refer to keeps its name); hidden keeps the field \
                 in the visual matrix but not on the visual (the projection's hidden). Returns {name, \
                 expression, role, hidden, fields, warnings}; preview changes nothing and adds the data \
                 the visual would show with the change (data)",
        run: crate::visual_calcs::set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Edit visual calculation", "calculator"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("name", K::Text),
            P::opt("expression", K::Dax),
            P::opt("new_name", K::Text),
            P::opt("hidden", K::Bool),
            P::flag("force", false),
            P::flag("preview", false),
        ],
    },
    Command {
        id: "visual.calculation.remove",
        label: "Remove a visual calculation from a visual",
        params: "{page, visual, name, force?}: refused while another calculation of the visual refers to it \
                 (force removes it anyway). Returns {removed, fields}",
        run: crate::visual_calcs::remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Delete visual calculation", "delete"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("name", K::Text),
            P::flag("force", false),
        ],
    },
    Command {
        id: "visual.bind_hierarchy",
        label: "Bind a whole hierarchy to a visual's role, one projection per level",
        params: "{page, visual, role, hierarchy, table?, levels?: [level names] (default all, in \
                 order), index?, replace?: bool (as visual.bind), force?}: each level becomes a HierarchyLevel projection (queryRef \
                 Table.Hierarchy.Level, as Desktop writes it); in a drill role (chart axes, matrix \
                 rows) the first level is active. The role must take columns. Returns {fields, \
                 levels, warnings}",
        run: crate::slicer_sync::visual_bind_hierarchy,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Add hierarchy", "hierarchy"),
        shortcut: None,
        enabled: &[Need::Report, Need::Model],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("role", K::Name(Obj::DataRole)),
            P::req("hierarchy", K::Name(Obj::Hierarchy)),
            P::opt("table", K::Name(Obj::Table)),
            P::opt("levels", K::List),
            P::opt("index", K::Integer),
            P::flag("replace", false),
            P::flag("force", false),
        ],
    },
    Command {
        id: "textbox.add",
        label: "Insert a text box (Insert › Text box)",
        params: "{page, x?, y?, width?, height? (default 280 x 110, centred), paragraphs? | text?}: \
                 paragraphs as textbox.set; text is plain text, one paragraph per line. Returns \
                 {page, visual, position, warnings}",
        run: crate::rich::textbox_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Insert, "Elements", "Text box", "text-box"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::opt("x", K::Number),
            P::opt("y", K::Number),
            P::opt("width", K::Number),
            P::opt("height", K::Number),
            P::opt("paragraphs", K::Json),
            P::opt("text", K::Text),
        ],
    },
    Command {
        id: "textbox.set",
        label: "Set a text box's rich text: paragraphs of runs with fonts, colours, links and dynamic values",
        params: "{page, visual, paragraphs: [{align?: left|center|right, list?: bullet|number|none, \
                 runs: [{text | value: \"[Measure]\" | \"Sum(Table[Column])\", bold?, italic?, \
                 underline?, font_family?, font_size? (points), color? (#RRGGBB), url? (http, https, \
                 mailto)}]}] | text: plain text}: written as Desktop's paragraphs / textRuns, a value \
                 as a dynamic value (objects.values). Replaces the whole text. Returns {visual, \
                 paragraphs, values, changed, warnings}",
        run: crate::rich::textbox_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::Visual, "Edit text", "edit"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("paragraphs", K::Json),
            P::opt("text", K::Text),
        ],
    },
    Command {
        id: "image.add",
        label: "Insert an image stored in the report (Insert › Image)",
        params: "{page, path | data (base64 or a data: URL), name?, x?, y?, width?, height?, scaling?: \
                 normal|fit|fill}: PNG, JPEG, GIF, WebP, BMP or SVG by content, at most 16 MB, decoded \
                 before it is stored; it becomes a RegisteredResources item (StaticResources/\
                 RegisteredResources/<name><digits>.<ext>) the image visual names. Default size: \
                 the natural size within half the page, centred. Returns {page, visual, resource, \
                 mime, image_size, position, warnings}",
        run: crate::rich::image_add,
        server: ServerPolicy::paths(&[PathParam::one("path")]),
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Insert, "Elements", "Image", "image"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::opt("path", K::Path),
            P::opt("data", K::Text),
            P::opt("name", K::Text),
            P::opt("x", K::Number),
            P::opt("y", K::Number),
            P::opt("width", K::Number),
            P::opt("height", K::Number),
            P::opt("scaling", K::Enum(&["normal", "fit", "fill"])),
        ],
    },
    Command {
        id: "image.set",
        label: "Replace an image visual's picture, a button's or the one in a chart's plot area, or change its scaling",
        params: "{page, visual, path? | data?, name?, scaling?: normal|fit|fill, part?: fill|icon|plot_area, \
                 state?: default|hover|press|disabled, transparency? (0-100), mosaic?, remove?}: a new picture is \
                 checked and stored as for image.add; the old one is dropped when nothing else shows \
                 it. `part` is for a button, and needed there: the picture behind its text or its \
                 icon, in `state` (default: the default one); `remove` takes it away. `plot_area`: the picture under the gridlines of a bar, \
                 column, line, area, combo, ribbon, waterfall or scatter chart of Power BI's (scaling fit by \
                 default), with its `transparency`; `mosaic` ({size?, unit?, repeat?, gap?, turn?, ink?, \
                 opacity?}, as page.format's background_mosaic) repeats it over the plot. Returns \
                 {visual, resource, changed, warnings}",
        run: crate::rich::image_set,
        server: ServerPolicy::paths(&[PathParam::one("path")]),
        replay: Replay::Exact,
        place: Place::palette("Change image", "image"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("path", K::Path),
            P::opt("data", K::Text),
            P::opt("name", K::Text),
            P::opt("scaling", K::Enum(&["normal", "fit", "fill"])),
            P::opt("part", K::Enum(crate::rich::IMAGE_PARTS)),
            P::opt("state", K::Enum(crate::rich::BUTTON_STATES)),
            P::opt("transparency", K::Number),
            P::opt("mosaic", K::Json),
            P::opt("remove", K::Bool),
        ],
    },
    Command {
        id: "shape_map.set_map",
        label: "Add a custom map to a shape map or a BIcraft Map (Format › Map settings › Add a map type)",
        params: "{page, visual, path? | data? (the TopoJSON or GeoJSON text, base64 or a data: URL) | \
                 builtin? (`world_countries`: BIcraft's built-in map of Natural Earth's countries, \
                 without Antarctica, keyed by id = ISO alpha-3 and the properties name, iso_a2, iso_a3, \
                 name_long, admin, formal_en, name_fr; `country_regions`: the regions, states or provinces \
                 of `country` (a name or ISO code), keyed by id = ISO 3166-2 code and the properties \
                 name, iso_3166_2, name_en, name_fr, postal, `level` 1 the regions that group others \
                 (default where there are some), 2 the others; both written into the report as an \
                 ordinary custom TopoJSON map), key? (the property of the areas that locations \
                 match, `id` or one of `properties`: the map is stored with that one only; default \
                 any of them), name? (the file name shown), remove?: bool}: the map is checked (at most 16 MB, \
                 10,000 shapes, 2 million points; polygons and multipolygons) and stored as a \
                 ShapeMap item of the RegisteredResources package; the visual's `shape` object names \
                 it (`map.geoJson`, `datasourceType` file_upload). remove: true drops the custom map. \
                 A BIcraft Map keeps the outer outlines among its own settings (`map.outlines`), made lighter \
                 until they have at most 60,000 points (`precision_degrees` says how much), and draws them in place of \
                 countries and regions. Locations match a shape's id or any of its property values, ignoring case \
                 (docs/formats/maps.md). Returns {visual, resource, shapes, points, keys (the first \
                 key of the first 50 shapes), properties: [{name, areas, values, samples}] (what \
                 `key` can be), matching: {locations, matched, unmatched, areas, areas_with_data, \
                 repeated_keys} (the visual's locations against the areas, 20 names per list; null \
                 without a location or data), changed}",
        run: crate::shape_maps::set_map,
        server: ServerPolicy::paths(&[PathParam::one("path")]),
        replay: Replay::Exact,
        place: Place::palette("Add a map type", "image"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("path", K::Path),
            P::opt("data", K::Text),
            P::opt("builtin", K::Enum(crate::shape_maps::BUILTINS)),
            P::opt("country", K::Text),
            P::opt("level", K::Integer),
            P::opt("key", K::Text),
            P::opt("name", K::Text),
            P::opt("remove", K::Bool),
        ],
    },
    Command {
        id: "shape_map.properties",
        label: "What the areas of a shape map's map can be matched by, before the map is added",
        params: "{page, visual, path? | data? | builtin?, country?, level?} (the map, as shape_map.set_map \
                 takes it; none: the custom map the visual has): writes nothing. Returns {areas, locations \
                 (how many distinct ones the visual has; null without a location or data), properties: \
                 [{name (what set_map's `key` takes), areas (how many have it), values (how many it takes), \
                 samples, matched (how many of the visual's locations are one of them, ignoring case; left \
                 out without locations)}]}",
        run: |s, p| crate::shape_maps::map_properties(s, p),
        // only who edits adds a map: a reader names no file of the workspace
        server: ServerPolicy::paths(&[PathParam::one("path")]).read_only_unless(&["path"]),
        replay: Replay::Skip,
        place: Place::palette("Properties of a map", "image"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("path", K::Path),
            P::opt("data", K::Text),
            P::opt("builtin", K::Enum(crate::shape_maps::BUILTINS)),
            P::opt("country", K::Text),
            P::opt("level", K::Integer),
        ],
    },
    Command {
        id: "button.add",
        label: "Insert a button or a navigator (Insert › Buttons)",
        params: "{page, kind: left_arrow|right_arrow|reset|back|information|help|qna|bookmark|blank|\
                 apply_all_slicers|clear_all_slicers|page_navigator|bookmark_navigator, x?, y?, \
                 width?, height?}: an actionButton with the kind's icon (and its action for back, \
                 bookmark, Q&A, apply and clear all slicers), or a pageNavigator / \
                 bookmarkNavigator. Default 100 x 40 (navigators 400 x 60), centred. Returns {page, \
                 visual, kind, action, position, warnings}",
        run: crate::rich::button_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Insert, "Elements", "Buttons", "button"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("kind", K::Enum(crate::rich::BUTTON_KINDS)),
            P::opt("x", K::Number),
            P::opt("y", K::Number),
            P::opt("width", K::Number),
            P::opt("height", K::Number),
        ],
    },
    Command {
        id: "shape.add",
        label: "Insert a shape (Insert › Shapes)",
        params: "{page, shape: rectangle|rectangleRounded|rectangleRoundedByPixel|oval|line|\
                 triangleIsoc|triangleRight|arrow|arrowChevron|arrowPentagon|pentagon|hexagon|\
                 octagon|parallelogram|trapezoid|pill|heart|speechbubbleRectangle|tabCutCorner|\
                 tabCutTopCorners|tabCutTopCornersByPixel|tabRoundCorner|tabRoundTopCorners, x?, \
                 y?, width?, height?}: a shape visual with that tile shape (objects.shape \
                 tileShape); fill, outline and rotation through visual.format. Default 300 x 200 \
                 (a line 300 x 40), centred. Returns {page, visual, shape, position, warnings}",
        run: crate::rich::shape_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Insert, "Elements", "Shapes", "shapes"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("shape", K::Enum(crate::rich::SHAPE_TYPES)),
            P::opt("x", K::Number),
            P::opt("y", K::Number),
            P::opt("width", K::Number),
            P::opt("height", K::Number),
        ],
    },
    Command {
        id: "icon.add",
        label: "Insert an icon (Insert › Icons)",
        params: "{page, icon (a Lucide icon name or former name, see icon.search), color? (#RRGGBB) | \
                 theme_color? (a theme swatch: 0 background, 1 foreground, 2 and up the data \
                 colours; default 1), size? (pixels, default 64), width?, height?, x?, y?, \
                 stroke_width? (0.25 to 6 on the icon's 24-unit grid, default 2), alt_text? \
                 (default the icon's name)}: an image visual showing the icon's SVG in that colour \
                 (registered as an Image item of RegisteredResources, scaled to fit); the colour \
                 is written into the SVG; a `theme_color` follows the theme.* commands. Centred by \
                 default. Returns {page, visual, icon, color, stroke_width, resource, alt_text, \
                 position, warnings}",
        run: crate::icons::icon_add,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Insert, "Elements", "Icons", "icons"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("icon", K::Text),
            P::opt("color", K::Color),
            P::opt("theme_color", K::Integer),
            P::opt("size", K::Number),
            P::opt("width", K::Number),
            P::opt("height", K::Number),
            P::opt("x", K::Number),
            P::opt("y", K::Number),
            P::opt("stroke_width", K::Number),
            P::opt("alt_text", K::Text),
        ],
    },
    Command {
        id: "icon.set",
        label: "Change an inserted icon: another icon, its colour or its line width",
        params: "{page, visual (an image visual icon.add inserted), icon? (a Lucide icon name), color? \
                 (#RRGGBB) | theme_color? (a theme swatch, as icon.add), stroke_width? (0.25 to 6)}: what \
                 is not given stays, as do the visual's place, size and action; an alt text that named \
                 the old icon names the new one. Returns {visual, icon, color, theme_color, stroke_width, \
                 resource, changed}",
        run: crate::icons::icon_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::Visual, "Change icon", "icons"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("icon", K::Text),
            P::opt("color", K::Color),
            P::opt("theme_color", K::Integer),
            P::opt("stroke_width", K::Number),
        ],
    },
    Command {
        id: "icon.search",
        label: "Find icons of the Insert › Icons gallery by words, in English or French",
        params: "{query? (words of the icons' names, tags or categories, English or French, accents \
                 optional; empty lists all), limit? (1 to 5000, default 50)}: the Lucide icons \
                 whose words start with every word of the query, best first (deprecated icons left \
                 out). Returns {release, total, icons: [{name, categories, tags}]}",
        run: |s, p| crate::icons::icon_search(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Find icons", "icons"),
        shortcut: None,
        enabled: &[],
        form: &[P::opt("query", K::Text), P::opt("limit", K::Integer)],
    },
    Command {
        id: "visual.set_action",
        label: "Set the action of a button, image or shape (Format › Action)",
        params: "{page, visual, type: none|back|bookmark|drillthrough|page_navigation|qna|web_url|\
                 apply_all_slicers|clear_all_slicers, destination? (a page; a drillthrough page for \
                 drillthrough), bookmark?, url? (http, https, mailto), tooltip?, destination_field? \
                 (fx: a measure or a column, read through Min, whose value names the page, the \
                 drillthrough page, the bookmark or the URL; instead of destination / bookmark / \
                 url), tooltip_field? (fx tooltip), enabled_tooltip?, disabled_tooltip? (the tooltip \
                 of an enabled or disabled drillthrough button)}: written as \
                 visualContainerObjects.visualLink; none turns the action off. Returns {visual, \
                 type, destination, conditional, changed, warnings}",
        run: crate::rich::visual_set_action,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::Visual, "Action", "link"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("type", K::Enum(crate::rich::ACTION_TYPES)),
            P::opt("destination", K::Name(Obj::Page)),
            P::opt("bookmark", K::Text),
            P::opt("url", K::Text),
            P::opt("tooltip", K::Text),
            P::opt("destination_field", K::Text),
            P::opt("tooltip_field", K::Text),
            P::opt("enabled_tooltip", K::Text),
            P::opt("disabled_tooltip", K::Text),
        ],
    },
    Command {
        id: "page.format",
        label: "Format a page: canvas background, wallpaper, page size, vertical alignment",
        params: "{page, background_color?, background_transparency? (0-100), background_image? \
                 (base64 or data: URL; null removes) | background_image_path?, background_scaling?: \
                 normal|fit|fill, the same as wallpaper_color, wallpaper_transparency, wallpaper_image | \
                 wallpaper_image_path, wallpaper_scaling, size?: 16:9|4:3|letter|tooltip|custom, \
                 width?, height? (custom), vertical_alignment?: top|middle}: written as the page's \
                 objects.background, outspace and displayArea and its width and height; images are \
                 checked and stored as for image.add. background_mosaic?: {size?, unit?: percent|points, \
                 repeat?: side|bricks|mirror|whole|cover, gap?, turn?, ink?: #RRGGBB (a stencil), \
                 opacity?} lays the image given with it over the page and stores that one picture, \
                 since a page of Power BI repeats none. background_motif?: icon|{icon?, size? (28 px), \
                 gap? (56), rows?: bricks|straight, turn?, ink?: auto|white|dark|lighter|darker|own, \
                 color?, strength? (0-100)} repeats a small icon, or the image given with it in one \
                 ink, over the page's colour, in the same way. Returns {page, width, height, images, changed, \
                 warnings}",
        run: crate::rich::page_format,
        server: ServerPolicy::paths(&[
            PathParam::clearable("background_image_path"),
            PathParam::clearable("wallpaper_image_path"),
        ]),
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Design, "Customize page", "Page format", "palette"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::opt("background_color", K::Color),
            P::opt("background_transparency", K::Number),
            P::opt("background_image_path", K::Path),
            P::opt("background_image", K::Text),
            P::opt("background_scaling", K::Enum(&["normal", "fit", "fill"])),
            P::opt("background_mosaic", K::Json),
            P::opt("background_motif", K::Json),
            P::opt("wallpaper_color", K::Color),
            P::opt("wallpaper_transparency", K::Number),
            P::opt("wallpaper_image_path", K::Path),
            P::opt("wallpaper_image", K::Text),
            P::opt("wallpaper_scaling", K::Enum(&["normal", "fit", "fill"])),
            P::opt("size", K::Enum(crate::rich::PAGE_SIZE_NAMES)),
            P::opt("width", K::Number),
            P::opt("height", K::Number),
            P::opt("vertical_alignment", K::Enum(&["top", "middle"])),
        ],
    },
    Command {
        id: "page.format_filter_pane",
        label: "Format a page's Filters pane or its filter cards (Format pane › Filter pane, Filter cards)",
        params: "{page, card?: pane|available|applied (default pane), reset?: bool (removes the \
                 card's properties first), background_color?, transparency? (0-100), \
                 foreground_color? (font and icon colour), font_family?, border?: bool, \
                 border_color?, input_box_color?; the pane only: title_size?, header_size?, \
                 search_text_size? (6-72), checkbox_color? (checkbox and Apply), width? \
                 (100-1000); the cards only: text_size? (6-72)}: colours as #RRGGBB, null removes \
                 one property. Written as the page's objects.outspacePane and objects.filterCard \
                 (selector id Available or Applied); the theme's outspacePane and filterCard are \
                 the defaults. Returns {page, card, changed, changes, format: {pane, available, \
                 applied}}",
        run: crate::filter_pane_format::page_format_filter_pane,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        // the Format pane's page cards (nothing selected) are its place, as in Desktop
        place: Place::palette("Format Filters pane", "palette"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::opt("card", K::Enum(&["pane", "available", "applied"])),
            P::opt("reset", K::Bool),
            P::opt("background_color", K::Color),
            P::opt("transparency", K::Number),
            P::opt("foreground_color", K::Color),
            P::opt("font_family", K::Text),
            P::opt("border", K::Bool),
            P::opt("border_color", K::Color),
            P::opt("input_box_color", K::Color),
            P::opt("title_size", K::Number),
            P::opt("header_size", K::Number),
            P::opt("search_text_size", K::Number),
            P::opt("checkbox_color", K::Color),
            P::opt("width", K::Number),
            P::opt("text_size", K::Number),
        ],
    },
    Command {
        id: "visual.remove",
        label: "Remove a visual (a group is removed with its members)",
        params: "{page, visual, visuals?: [names] (more visuals removed in the same step)}: a group \
                 left without members goes too; a group that keeps some is refitted to them",
        run: report::visual_remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::Visual, "Delete visual", "delete"),
        shortcut: Some("Delete"),
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("visuals", K::List),
        ],
    },
    Command {
        id: "visual.set_title",
        label: "Set, format or remove a visual's title",
        params: "{page, visual, title?, show?, font_size?, color?, alignment?, bold?, italic?, \
                 underline?, wrap? (a title wider than the visual goes on under its first line), font_family?}: title is \"text\" (sets the text and shows it), {text?, \
                 show?, font_size?, color? (#RRGGBB), alignment? (left|center|right), bold?, italic?, \
                 underline?, wrap?, font_family?} (null removes one property), or null (removes the title \
                 formatting); the properties may also be given flat beside it (with a text, the title \
                 is shown unless show says). visuals?: [names] titles those visuals of the page too, \
                 in one step. Returns {changed, changes, props}",
        run: |s, p| visual_props::on_each_visual(s, p, visual_props::visual_set_title),
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        // the Build pane's Format visual tab (General › Title) is its place, as in Desktop
        place: Place::palette("Title", "edit"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            // the text is free text (a JSON field here drew a code box and no title)
            P::opt("title", K::Text),
            P::opt("show", K::Bool),
            P::opt("font_size", K::Number),
            P::opt("color", K::Color),
            P::opt("alignment", K::Enum(&["left", "center", "right"])),
            P::opt("bold", K::Bool),
            P::opt("italic", K::Bool),
            P::opt("underline", K::Bool),
            P::opt("wrap", K::Bool),
            P::opt("font_family", K::Text),
            P::opt("visuals", K::List),
        ],
    },
    Command {
        id: "visual.set_sort",
        label: "Sort a visual by a field, or remove its sort",
        params: "{page, visual, field: \"Table[Column]\"|\"[Measure]\"|\"Sum(Table[Column])\"|null, \
                 direction?: \"asc\"|\"desc\" (default desc for measures and aggregations, asc for \
                 columns), then?: [{field, direction?}] (the fields that order the ties, in turn; 10 \
                 fields at most)}: the field must be bound to the visual or exist in the model; null \
                 removes the sort",
        run: visual_props::visual_set_sort,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::Visual, "Sort", "sort"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("field", K::Field),
            P::opt("direction", K::Enum(&["asc", "desc"])),
            P::opt("then", K::List),
        ],
    },
    Command {
        id: "visual.records",
        label: "See records: the rows behind a data point of a visual",
        params: "{page, visual, point?: [{c, v}] (the data point as view.interact `select` takes it: a data \
                 column of the visual and its value; none: every row), points?: [[{c, v}]] (a mark that \
                 stands for several points, as view.interact `select` takes them: the rows of every one, at \
                 most 100000), measure? (the clicked mark's value: its data column `c`, or a measure's name; \
                 default the visual's first measure), limit? (1-10000, default 1000), sort?: {column, \
                 descending?} (all the records sorted on that column of the answer, ORDER BY, \
                 before the row limit)}: the \
                 rows of the table the visual summarizes (the table that measure reads, else that \
                 measure's home table, else its first aggregated or grouping column's table; the rows \
                 of that measure's detail rows expression when it has one) under the point's values, \
                 through the model's relationships and the report, page and visual filters and the page's slicer selections (the reader's view state included), computed \
                 by bicraft's DAX evaluator (EVALUATE CALCULATETABLE). A filter on a measure keeps the \
                 points it keeps (FILTER over the visual's grouping columns, under the other filters; \
                 on a card, no rows when its value fails the condition); a condition over several tables \
                 reads them through RELATED; a measure condition that also reads a column the visual \
                 does not group by is tested per row, the measure being the row's point's; when \
                 another visual's selection cross-highlights this one, \
                 the rows of the highlighted part. What cannot be applied is listed in not_applied. \
                 Returns {page, visual, table, detail_rows, measure (the measure followed), point: [{table, column, value}] (the first), points (how \
                 many), query, columns: [{name, \
                 data_type}], rows: [[values]], row_count, truncated, filters_applied, filters: [DAX \
                 filter arguments], not_applied: [reasons, each with the condition written out], \
                 cross_highlight (the source visual, or null), sort}",
        run: |s, p| crate::see_records::visual_records(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::menu(Menu::Visual, "See records", "table"),
        shortcut: None,
        enabled: &[Need::Model, Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("point", K::Json),
            P::opt("points", K::Json),
            P::opt("measure", K::Json),
            P::opt("limit", K::Integer),
            P::opt("sort", K::Json),
        ],
    },
    Command {
        id: "visual.rows",
        label: "Read a window of a visual's rows past those the snapshot gives (scrolling a table, matrix, multi-row card or slicer)",
        params: "{page (name, display name or index), visual, offset? (0-2000000000, default 0), limit? (1-1000, \
                 default 1000), search? (a slicer of one field, a table or a multi-row card: the rows whose \
                 first value holds this text, case ignored, at most 200 characters), as_table? (true: any \
                 visual's rows as a table lists them, as Show as a table reads them: one per row of its \
                 result, without its subtotals, totals and highlights), after? ([view.interact actions, at most \
                 200]: slicer_toggle, slicer_select_all, slicer_set, slicer_clear, slicer_range, slicer_text, \
                 slicer_relative, slicer_apply, apply_slicers, clear_slicers, filter, filter_clear: the rows as they \
                 would be once the reader had made these choices, each held to the same rules; the view does not \
                 change), bound? (true: also `bound`, what the measures written in the visual's texts give, under \
                 the snapshot's keys: text, title, button)}: the visual's data as the \
                 snapshot gives it (columns, rows, total_rows, truncated, totals, cell_styles, ...), its rows \
                 from `offset` in the visual's order, under the reader's state (slicer selections, \
                 cross-filters, View as) as the visual shows it. Each window is cut from the visual's whole \
                 result, evaluated once and kept between window reads, so total_rows, truncated and a table's \
                 totals are the whole result's, and visual calculations and \"Show value as\" are computed over \
                 every row, up to 5000000 rows (2000000 when several columns of many values group the \
                 visual). A larger table without them is read up to its row 1000000: a window that \
                 reaches it says so in data.unread {from (the first row not read), why}. What is not \
                 read otherwise answers status `unsupported` with the reason. An offset past the last \
                 row gives no rows; with `search`, total_rows counts the \
                 rows that match and data.search echoes it. A matrix (pivotTable) counts \
                 its body rows instead (members, subtotal rows, leaves, as drawn): its data holds the rows of \
                 the window's members and of the members above its first row, its subtotal levels for them \
                 and its grand total whole, and `body` {rows (every body row), lead (rows above the window \
                 its data also gives), count (the window's body rows), depth (the deepest level shown)}; \
                 truncated: body rows follow; a matrix without row fields answers `unsupported`. Returns {page, visual, offset, limit, data: {status, columns, rows, \
                 offset, total_rows, truncated, body?, cut_short? ([{what, why}]: its order, totals, shares... that \
                 want of time, rows or memory left out), ...}}",
        run: |s, p| crate::visual_rows::visual_rows(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Visual rows (read)", "table"),
        shortcut: None,
        enabled: &[Need::Model, Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("offset", K::Integer),
            P::opt("limit", K::Integer),
            P::opt("search", K::Text),
            P::flag("as_table", false),
            P::opt("after", K::List),
            P::flag("bound", false),
        ],
    },
    Command {
        id: "visual.analyze",
        label: "Analyze a data point: explain its increase or decrease, or find where its distribution is different",
        params: "{page, visual, point: [{c, v}] (the data point as view.interact `select` takes it), \
                 kind?: \"auto\"|\"change\"|\"distribution\" (default auto: change on a date or number \
                 axis, distribution otherwise), fields?: [columns like Product[Color], measures like \
                 [Margin]] (the candidates, at most 40; default every visible column of the model but \
                 the point's and the ones the measure reads, and the visual's other values), measure?: \
                 a measure or Sum(T[C]) to analyze (default the visual's first value), pairs?: bool \
                 (default false: also score the pairs of the 4 best columns), bins?: 0 or 2-20 (default \
                 5: decimal columns, and whole-number columns with more than 100 values, are cut into \
                 that many equal ranges; 0: none), top? (1-100, default 10)}: BIcraft's own ranking of \
                 the model's fields, not Power BI's result (docs/analyze-point.md), under the visual's \
                 filters, the page's slicers and the model's relationships. change: the point against \
                 the previous point of its axis, each field scored by the share of the members' changes \
                 its member moving most in the direction of the total change carries (0-1), a measure \
                 by its own change over the size of its two values (0-1); distribution: the field's \
                 shares under the point against the mean of its shares under the other points, scored \
                 by their total variation distance (0-1), a measure by how far its ratio to the \
                 analyzed measure at the point is from that ratio elsewhere (0-1). Returns {page, \
                 visual, kind, measure, axis, point, change: {axis, current, previous_point, previous, \
                 delta, direction} (change) | value, other_points (distribution), candidates: [{field, \
                 fields, kind: column|binned|pair|measure, score, member (a pair: [a, b]), members, \
                 bins?: {bins, low, high}, member_current, member_previous, member_change, \
                 share_of_change (change) | share_at_point, share_elsewhere (distribution) | \
                 measure_current, measure_previous, measure_change, same_direction | ratio_at_point, \
                 ratio_elsewhere (a measure)}] (best first), found, considered, skipped: [{field, \
                 reason}], bins, pairs, estimate}. A point that cannot be analyzed (no measure, a \
                 change on a categorical axis or on the first point, no other point) is an error",
        run: |s, p| crate::visual_analyze::visual_analyze(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::menu(Menu::Visual, "Analyze this point", "search"),
        shortcut: None,
        enabled: &[Need::Model, Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("point", K::Json),
            P::opt("kind", K::Enum(&["auto", "change", "distribution"])),
            P::opt("fields", K::List),
            P::opt("measure", K::Field),
            P::flag("pairs", false),
            P::opt("bins", K::Integer),
            P::opt("top", K::Integer),
        ],
    },
    Command {
        id: "visual.add_analysis",
        label: "Add the explanation of a data point to the page as a new visual",
        params: "{page, visual, point, kind?, fields?, measure?, pairs?, bins? (as visual.analyze), \
                 rank? (1-100: the explanation to show; default the best one), x?, \
                 y? (default the first free \
                 spot of the page), width?, height? (default 480 x 300)}: runs visual.analyze and adds \
                 its explanation of that rank as a visual on the analyzed visual's page, in one edit \
                 (one edit.undo step). BIcraft's own choice of chart (docs/analyze-point.md): a change \
                 is a clustered column chart of the field by the axis, filtered to the previous point \
                 and the point; a distribution a 100% stacked column chart of the axis with the field \
                 as legend; another measure a clustered column chart of both measures by the axis; a \
                 pair its first field filtered to its second field's member; the point's other columns \
                 filter it to their values. A field grouped into bins is shown through a bin group \
                 column of as many equal ranges between the column's own minimum and maximum \
                 (column.group, named \"<column> (<n> bins)\", added in the same edit unless the table \
                 has it). Returns {page, visual, position, visual_type, title, filters, analyzed, rank, \
                 explanation, bin_column?: {column, grouped_column, bins, added, note}, estimate}",
        run: crate::visual_analyze::visual_add_analysis,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Copy,
        place: Place::menu(Menu::Visual, "Add the explanation as a visual", "chart"),
        shortcut: None,
        enabled: &[Need::Model, Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("point", K::Json),
            P::opt("kind", K::Enum(&["auto", "change", "distribution"])),
            P::opt("fields", K::List),
            P::opt("measure", K::Field),
            P::flag("pairs", false),
            P::opt("bins", K::Integer),
            P::opt("rank", K::Integer),
            P::opt("x", K::Number),
            P::opt("y", K::Number),
            P::opt("width", K::Number),
            P::opt("height", K::Number),
        ],
    },
    Command {
        id: "visual.explain_anomaly",
        label: "Explain an anomaly the line chart's Find anomalies flags: rank the fields that account for it",
        params: "{page, visual, point?: [{c, v}] (the anomaly as view.interact `select` takes it; \
                 default the anomaly furthest outside its expected range), compare?: \
                 \"expected\"|\"previous\" (default expected), fields?: [columns like Product[Color]] \
                 (the candidates, at most 40; default every visible column of the model but the \
                 axis), top? (1-100, default 10)}: BIcraft's own explanation of BIcraft's own \
                 anomaly estimate, not Power BI's result (docs/analyze-point.md), under the visual's \
                 filters, the page's slicers and the model's relationships. expected: each field's \
                 members run through the same detection as the line, the field scored by the share \
                 of the members' deviations from their expected values its member deviating most in \
                 the anomaly's direction carries (0-1); previous: the anomaly against the previous \
                 point, as visual.analyze's change. Returns {page, visual, compare, measure, \
                 anomaly: {axis, at, value, expected, low, high, deviation, direction, \
                 sensitivity}, anomalies (the axis values flagged), candidates: [{field, score, \
                 member, members, member_current, member_expected, member_deviation, \
                 share_of_deviation}] (best first; visual.analyze's change fields with previous), \
                 found, considered, skipped: [{field, reason}], estimate}. A visual without anomaly \
                 detection, a point that is not an anomaly or a line with no anomaly is an error",
        run: |s, p| crate::visual_analyze::visual_explain_anomaly(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::menu(Menu::Visual, "Explain the anomaly", "search"),
        shortcut: None,
        enabled: &[Need::Model, Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("point", K::Json),
            P::opt("compare", K::Enum(&["expected", "previous"])),
            P::opt("fields", K::List),
            P::opt("top", K::Integer),
        ],
    },
    Command {
        id: "visual.filter",
        label: "Add or replace a visual-level filter on a field",
        params: "{page, visual, field, then one of: in: [values] | not_in: [values] (basic, columns) | \
                 op: \"=\"|\"<>\"|\">\"|\">=\"|\"<\"|\"<=\"|\"contains\"|\"not_contains\"|\"starts_with\"|\
                 \"not_starts_with\", value (advanced; value null = blank) | conditions: [{op, value}] \
                 (up to 2), logic?: \"and\"|\"or\" | top: N, by: \"[Measure]\"|\"Sum(T[C])\", \
                 direction?: \"top\"|\"bottom\" (top N) | relative: {range: last|next|this, count?, \
                 unit: days|weeks|months|years|calendar_weeks|calendar_months|calendar_years|minutes|\
                 hours, include_today?} (relative date or time, date columns); hidden?, locked? (in \
                 view mode; without a condition they set the card's lock and eye, the condition kept), \
                 single_select?: bool (the card takes one value at a time)} or \
                 {page, visual, card, hidden?, locked?} (the lock and eye of the card named card, also one \
                 without a field: Include and Exclude). At most 100 filters on a visual, 1000 values in one list: values are \
                 typed by the column's data type; dates as 2024-01-31. Replaces the visual's filter on \
                 the same field; without a condition, an empty filter card on the field \
                 (Filters pane)",
        run: visual_props::visual_filter,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Filters pane", "Filter", "filter"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("field", K::Field),
            P::opt("in", K::List),
            P::opt("not_in", K::List),
            P::opt("op", K::Enum(FILTER_OPS)),
            P::opt("value", K::Json),
            P::opt("conditions", K::List),
            P::opt("logic", K::Enum(&["and", "or"])),
            P::opt("top", K::Integer),
            P::opt("by", K::Field),
            P::opt("direction", K::Enum(&["top", "bottom"])),
            P::opt("relative", K::Json),
            P::opt("hidden", K::Bool),
            P::opt("locked", K::Bool),
            P::opt("single_select", K::Bool),
            P::opt("card", K::Text),
        ],
    },
    Command {
        id: "visual.clear_filters",
        label: "Remove a visual's filters (all, or those on one field)",
        params: "{page, visual, field?, keep_cards?: bool (default false)}: without field, every visual-level filter goes; \
                 automatic filter cards of bound fields stay, without condition; keep_cards keeps every \
                 card and clears its condition (Desktop's Clear filter); card (a card's name) removes that \
                 card, also one without a field (Include and Exclude)",
        run: visual_props::visual_clear_filters,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Filters pane", "Clear filters", "close"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("field", K::Field),
            P::flag("keep_cards", false),
            P::opt("card", K::Text),
        ],
    },
    Command {
        id: "page.filter",
        label: "Add or replace a filter on a page (Filters on this page), or add an empty filter card",
        params: "{page, field: \"Table[Column]\", then one of: in: [values] | not_in: [values] (basic) | \
                 op, value | conditions: [{op, value}] (up to 2), logic?: \"and\"|\"or\" (advanced) | \
                 relative: {range, count?, unit, include_today?} (relative date or time), as \
                 visual.filter; without a condition, an empty filter card on the field (Desktop's \
                 field dropped on the Filters pane); hidden?, locked? (in view mode; without a \
                 condition they set the card's lock and eye), single_select?: bool (one value at a \
                 time)}: columns only (measures and top N are \
                 filtered on a visual, as in Desktop). Replaces the filter on the same field. Returns \
                 {changed, changes, filters: [cards]}",
        run: crate::filter_edit::page_filter,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Filters pane", "Page filter", "filter"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("field", K::Field),
            P::opt("in", K::List),
            P::opt("not_in", K::List),
            P::opt("op", K::Enum(FILTER_OPS)),
            P::opt("value", K::Json),
            P::opt("conditions", K::List),
            P::opt("logic", K::Enum(&["and", "or"])),
            P::opt("relative", K::Json),
            P::opt("hidden", K::Bool),
            P::opt("locked", K::Bool),
            P::opt("single_select", K::Bool),
        ],
    },
    Command {
        id: "page.clear_filters",
        label: "Clear or remove the filters on a page (Filters on this page) (all, or those on one field)",
        params: "{page, field?, keep_cards?: bool (default false)}: keep_cards clears the conditions \
                 and keeps the cards (Desktop's Clear filter); else cards go (Remove filter), automatic \
                 ones stay without condition. Returns {changed, changes, filters: [cards]}",
        run: crate::filter_edit::page_clear_filters,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Filters pane", "Clear page filters", "close"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::opt("field", K::Field),
            P::flag("keep_cards", false),
        ],
    },
    Command {
        id: "report.filter",
        label: "Add or replace a filter on every page (Filters on all pages), or add an empty filter card",
        params: "{field: \"Table[Column]\", then one of: in: [values] | not_in: [values] (basic) | \
                 op, value | conditions: [{op, value}] (up to 2), logic?: \"and\"|\"or\" (advanced) | \
                 relative: {range, count?, unit, include_today?} (relative date or time), as \
                 visual.filter; without a condition, an empty filter card on the field (Desktop's \
                 field dropped on the Filters pane); hidden?, locked? (in view mode; without a \
                 condition they set the card's lock and eye), single_select?: bool (one value at a \
                 time)}: columns only (measures and top N are \
                 filtered on a visual, as in Desktop). Replaces the filter on the same field. Returns \
                 {changed, changes, filters: [cards]}",
        run: crate::filter_edit::report_filter,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Filters pane", "Report filter", "filter"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("field", K::Field),
            P::opt("in", K::List),
            P::opt("not_in", K::List),
            P::opt("op", K::Enum(FILTER_OPS)),
            P::opt("value", K::Json),
            P::opt("conditions", K::List),
            P::opt("logic", K::Enum(&["and", "or"])),
            P::opt("relative", K::Json),
            P::opt("hidden", K::Bool),
            P::opt("locked", K::Bool),
            P::opt("single_select", K::Bool),
        ],
    },
    Command {
        id: "filter.order",
        label: "Order the filter cards of a section of the Filters pane: move a card, or sort A to Z, Z to A or custom",
        params: "{level: visual|page|report, page? (visual and page levels), visual? (visual level), \
                 field? and to? (move the card on that field to that position, 0 first, of the \
                 cards as the pane shows them: the custom order), sort?: ascending|descending|custom}: \
                 written as filterConfig.filterSortOrder (Ascending, Descending, Custom) and, in \
                 custom order, every card's ordinal (0, 1, …), as the public filterConfiguration \
                 schema defines them; without filterSortOrder the pane lists cards A to Z. Returns \
                 {changed, changes, filters: [cards in their new order]}",
        run: crate::filter_edit::filter_order,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        // a card dragged in its section, and each section's sort list, are its place, as in Desktop
        place: Place::palette("Order filter cards", "sort"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("level", K::Enum(&["visual", "page", "report"])),
            P::opt("page", K::Name(Obj::Page)),
            P::opt("visual", K::Name(Obj::Visual)),
            P::opt("field", K::Field),
            P::opt("to", K::Integer),
            P::opt("sort", K::Enum(&["ascending", "descending", "custom"])),
        ],
    },
    Command {
        id: "filter.move",
        label: "Move a filter card to another section of the Filters pane: from a visual to its page, to every page, or back",
        params: "{level: visual|page|report, page?, visual?, field, to_level: visual|page|report, to_page?, \
                 to_visual? (page and visual when not given)}: the card on that field goes with its condition, \
                 lock, eye and single selection; an empty card there gives it its place, a filter there refuses \
                 it. A measure, an aggregation and a top N stay on a visual. The visual's own card of a field \
                 it shows stays, empty. Returns {changed, field, from, to}, each with {changes, filters: \
                 [cards]}. One undo step",
        run: crate::filter_edit::filter_move,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        // a card dragged to another section, and its menu, are its place
        place: Place::palette("Move a filter card", "filter"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("level", K::Enum(&["visual", "page", "report"])),
            P::opt("page", K::Name(Obj::Page)),
            P::opt("visual", K::Name(Obj::Visual)),
            P::req("field", K::Field),
            P::req("to_level", K::Enum(&["visual", "page", "report"])),
            P::opt("to_page", K::Name(Obj::Page)),
            P::opt("to_visual", K::Name(Obj::Visual)),
        ],
    },
    Command {
        id: "report.clear_filters",
        label: "Clear or remove the filters on every page (Filters on all pages) (all, or those on one field)",
        params: "{field?, keep_cards?: bool (default false)}: keep_cards clears the conditions \
                 and keeps the cards (Desktop's Clear filter); else cards go (Remove filter), automatic \
                 ones stay without condition. Returns {changed, changes, filters: [cards]}",
        run: crate::filter_edit::report_clear_filters,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Filters pane", "Clear report filters", "close"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::opt("field", K::Field), P::flag("keep_cards", false)],
    },
    Command {
        id: "visual.format",
        label: "Format a visual: background, border, padding, shadow, header, alt text, subtitle, data labels, legend, axes, or any formatting property",
        params: "{page, visual, background?: bool|{show?, color?, transparency? (0-100)}, border?: \
                 bool|{show?, color?, radius?, width?}, padding?: number|{top?, bottom?, left?, right?}, \
                 shadow?: bool|{show?, color?, transparency?}, header?: bool, alt_text?: string, \
                 subtitle?: string|{text?, show?, font_size?, color?, alignment?}, data_labels?: \
                 bool|{show?, font_size?, color?}, legend?: bool|{show?, position? \
                 (Top|Bottom|Left|Right|TopCenter|…), font_size?}, x_axis? / y_axis?: bool|{show?, \
                 title?: bool, font_size?, color?}, objects?: [{object, property, value, selector?, \
                 state?, target?: \"visual\"|\"container\"}]}: null removes a property (or a whole \
                 group); generic values are bool, number (12D), string ('text'), {color}, {literal: \
                 \"12L\"} or a PBIR {expr}/{solid} value. drawing?: \"auto\"|\"points\"|\"heat\" (a scatter \
                 chart, Power BI's or BIcraft Scatter+: points one by one up to 10,000 and a heat map of \
                 more, or always one of them; kept for Power BI's in an annotation it does not read, while \
                 objects general.dataVolume is how many points Power BI itself shows, 3,500 by default). Stateful objects (new card, new slicers, \
                 buttons, navigators, shapes) go to the `default` state entry (selector {id: \
                 \"default\"}), the one Desktop draws; state: \"hover\"|\"press\"|… targets another \
                 state, \"none\" the entry without selector. visuals?: [names] formats those \
                 visuals of the page too, in one step (all or none). images?: [paths] | image_data?: \
                 [{name, data: base64}] (PNG, JPEG, WebP, SVG): kept in the report, 8 at most, each \
                 named as its file, for idFills.image1 to image4 (idFills.kind: \"image\") and \
                 idGround.image of a BIcraft visual; the answer's `images` says their size there. \
                 A small motif over the colours of a BIcraft visual: idFills.kind \"motif\" and \
                 idFills.motifs, over its ground: idGround.motifs, each an icon's name (icon.search), \
                 {image: name}, a list of up to 4 (one for each colour in order) or {marks, of: \
                 {value: icon}}; motifSize, motifGap, motifRows, motifTurn, motifInk, motifColor, \
                 motifStrength say how it looks",
        run: |s, p| {
            crate::patterns::with_images(s, p, |s, p| {
                visual_props::on_each_visual(s, p, visual_props::visual_format)
            })
        },
        server: ServerPolicy::paths(&[PathParam::many("images")]),
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Visual, "Format", "Format", "format"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("background", K::Json),
            P::opt("border", K::Json),
            P::opt("padding", K::Json),
            P::opt("shadow", K::Json),
            P::opt("header", K::Bool),
            P::opt("alt_text", K::Text),
            P::opt("subtitle", K::Json),
            P::opt("data_labels", K::Json),
            P::opt("legend", K::Json),
            P::opt("x_axis", K::Json),
            P::opt("y_axis", K::Json),
            P::opt("objects", K::List),
            P::opt("visuals", K::List),
            P::opt("images", K::Paths),
            P::opt("image_data", K::List),
        ],
    },
    Command {
        id: "visual.props",
        label: "Read a visual's title, sort, filters and formatting as visual props",
        params: "{page, visual, layout?: \"desktop\"|\"mobile\"}: returns {props}, in the shape \
                 visual.set_title / set_sort / filter / format and report.apply accept; layout \
                 \"mobile\" reads them as the phone layout draws them (the mobile formatting over \
                 the visual's) and lists the formatted objects (mobile_objects)",
        run: |s, p| visual_props::visual_props(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Visual properties (read)", "info"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("layout", K::Enum(&["desktop", "mobile"])),
        ],
    },
    Command {
        id: "visual.axis",
        label: "Format a chart axis: range, log scale, gridlines, title, display units, labels",
        params: "{page, visual, axis: \"x\"|\"y\"|\"y2\", show?, title?: bool|\"text\", title_text?, min?, \
                 max?, min_measure?, max_measure? (a measure such as \"[Axis top]\" for the start or end, evaluated in the visual's filters, instead of min or max), start_at_zero?: true, scale?: \"linear\"|\"log\", gridlines?: bool|{show?, color?, \
                 width?, style?: solid|dashed|dotted}, display_units?: \
                 auto|none|thousands|millions|billions|trillions, precision? (0-15), font_size? (8-60), \
                 color?, invert?, type?: \"categorical\"|\"continuous\" (x), clear?: true}: x is categoryAxis, y valueAxis, y2 the secondary axis \
                 (combo, line and area charts); null removes one setting, clear removes them all; ticks and \
                 label_angle are refused, Desktop has no such setting. \
                 visuals?: [names] formats those visuals' axis too, in one step. Returns {changed, \
                 changes, props}",
        run: |s, p| visual_props::on_each_visual(s, p, crate::visual_extras::visual_axis),
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Axes", "chart"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("axis", K::Enum(&["x", "y", "y2"])),
            P::flag("clear", false),
            P::opt("show", K::Bool),
            P::opt("title", K::Json),
            P::opt("title_text", K::Text),
            P::opt("min", K::Number),
            P::opt("max", K::Number),
            P::opt("min_measure", K::Text),
            P::opt("max_measure", K::Text),
            P::opt("start_at_zero", K::Bool),
            P::opt("scale", K::Enum(&["linear", "log"])),
            P::opt("gridlines", K::Json),
            P::opt(
                "display_units",
                K::Enum(&["auto", "none", "thousands", "millions", "billions", "trillions"]),
            ),
            P::opt("precision", K::Integer),
            P::opt("font_size", K::Number),
            P::opt("color", K::Color),
            P::opt("invert", K::Bool),
            P::opt("type", K::Enum(&["categorical", "continuous"])),
            P::opt("visuals", K::List),
        ],
    },
    Command {
        id: "visual.analytics",
        label: "Set a chart's analytics: constant, average, min, max, median, percentile, trend and forecast lines, error bars, a line chart's anomalies, a scatter's ratio line and symmetry shading",
        params: "{page, visual, lines: [{kind: constant|average|min|max|median|percentile|trend|forecast|\
                 ratio_line, value? (constant: a number), value_measure? (constant: a measure such as \"[Goal]\", \
                 evaluated in the visual's filters, instead of value), axis?: \"x\"|\"y\" (constant, default y), measure? (statistical \
                 lines and forecast: the series, default the first measure in Y), percentile? (0-100), label?, \
                 color?, style?: solid|dashed|dotted, width?, transparency? (0-100), position?: front|back, \
                 data_label?: bool, show?, length?, ignore_last?, confidence? (0-1), seasonality? (forecast)} | \
                 {kind: error_bars, measure?, upper?, lower? (a measure or an aggregation; one at least), \
                 relative?: bool, show?, bar?, color?, match_series?, width?, marker?, marker_shape?, marker_size?, band?, \
                 band_style?: fill|line|fillLine, band_color?, transparency?, data_label?, \
                 label_format?, tooltip_format?: absolute|relativeNumeric|relativePercentage|range, \
                 label_color?, tooltip?} | \
                 {kind: symmetry_shading, show?, label?, upper_color?, lower_color?, transparency?} | \
                 {kind: anomaly_detection (line charts, one value, no legend), measure?, show?, label?, \
                 sensitivity? (0-100), marker?, marker_shape?: circle|square|diamond|triangle|droplet, \
                 marker_size?, marker_color?, marker_transparency?, band?, band_style?: fill|line|none, \
                 band_color?, transparency?} | \
                 {object, raw}] | null}: the complete list (null or [] removes every line); lines keep their \
                 Desktop ids and unmodelled settings. A forecast and anomalies are BIcraft's own estimates, not Power BI's. \
                 Returns {changed, changes, props, limits?: [{kind, code, drawn, text}]}: what the visual \
                 as set up does not show, and why; the snapshot's data.analytics_limits adds what its \
                 data shows",
        run: crate::visual_extras::visual_analytics,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Visual, "Format", "Analytics lines", "chart"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("lines", K::List),
        ],
    },
    Command {
        id: "visual.small_multiples",
        label: "Split a chart into small multiples by a column, with grid size and headers",
        params: "{page, visual, field?: \"Table[Column]\"|null, rows? (1-6), columns? (1-6), title?: \
                 bool|{show?, font_size?, color?, alignment?, position?: top|bottom}}: the field is bound \
                 to the Rows role; `field: null` alone removes small multiples (field, grid, headers)",
        run: crate::visual_extras::visual_small_multiples,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Format pane", "Small multiples", "grid"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("field", K::Field),
            P::opt("rows", K::Integer),
            P::opt("columns", K::Integer),
            P::opt("title", K::Json),
        ],
    },
    Command {
        id: "visual.tooltip_page",
        label: "Show a report page as a visual's tooltip, or restore / hide the default tooltip",
        params: "{page, visual, tooltip_page: page name or display name | \"default\" | \"none\" | null}: \
                 warns when the page is not a tooltip page (page.set_type); visuals?: [names] sets \
                 it on those visuals of the page too, in one step",
        run: |s, p| visual_props::on_each_visual(s, p, crate::visual_extras::visual_tooltip_page),
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Tooltip page", "page"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("tooltip_page", K::Name(Obj::Page)),
            P::opt("visuals", K::List),
        ],
    },
    Command {
        id: "page.set_type",
        label: "Make a page a tooltip page, a drillthrough page, or a normal report page",
        params: "{page, type: \"report\"|\"tooltip\"|\"drillthrough\", fields?: [\"Table[Column]\" | \
                 \"Sum(Table[Column])\"] (the drillthrough / tooltip fields, complete list), \
                 keep_all_filters?: bool, cross_report?: bool (drillthrough), back_button?: bool \
                 (drillthrough: adds a Back button; false removes it), width?, height?, hidden?: bool}: \
                 a page becoming a tooltip page is sized 320 x 240 unless width/height are given",
        run: crate::visual_extras::page_set_type,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::Page, "Page type", "page"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("type", K::Enum(&["report", "tooltip", "drillthrough"])),
            P::opt("fields", K::List),
            P::opt("keep_all_filters", K::Bool),
            P::opt("cross_report", K::Bool),
            P::opt("back_button", K::Bool),
            P::opt("width", K::Integer),
            P::opt("height", K::Integer),
            P::opt("hidden", K::Bool),
        ],
    },
    Command {
        id: "page.interactions",
        label: "Set how selecting data in one visual affects another (filter, highlight, none)",
        params: "{page, rules: [{source, target, type: \"filter\"|\"highlight\"|\"none\"|\"default\"}], \
                 clear?: bool}: rules merge into the page's interactions (\"default\" removes a rule; \
                 clear starts from none); a visual group as source or target stands for each \
                 visual inside it. Returns the page's interactions",
        run: crate::visual_extras::page_interactions,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Format, "Interactions", "Edit interactions", "link"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("rules", K::List),
            P::flag("clear", false),
        ],
    },
    Command {
        id: "slicer.sync_list",
        label: "List the report's slicers, their sync groups and what each synchronizes",
        params: "{}: the slicers of every page with their label, group and Fields / Filters \
                 options, and the groups they form",
        run: crate::slicer_sync::slicer_sync_list,
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Synchronized slicers", "link"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[],
    },
    Command {
        id: "slicer.set_sync",
        label: "Synchronize slicers across pages: put them in a group or take them out",
        params: "{segments: [{page, visual}] | page and visual, group: a group name or null \
                 (leave the group), field_changes?: bool (default true), filter_changes?: bool \
                 (default true)}: writes the slicers' syncGroup. Returns {segments, group, \
                 field_changes, filter_changes, changed}",
        run: crate::slicer_sync::slicer_set_sync,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Sync slicers", "link"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::opt("segments", K::List),
            P::opt("page", K::Name(Obj::Page)),
            P::opt("visual", K::Name(Obj::Visual)),
            P::req("group", K::Text),
            P::flag("field_changes", true),
            P::flag("filter_changes", true),
        ],
    },
    Command {
        id: "bookmark.list",
        label: "List the report's bookmarks and groups, what each captured",
        params: "{}: the bookmarks in their saved order with their display name, group, Data / \
                 Display / Current page options, the visuals they target, the page and the counts \
                 of hidden visuals and filters they hold",
        run: crate::bookmarks::bookmark_list,
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Bookmarks", "list"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[],
    },
    Command {
        id: "bookmark.capture",
        label: "Capture the current state as a bookmark (Desktop's Add bookmark)",
        params: "{display_name, group?: a group's name or display name, data?: bool (default \
                 true), display?: bool (default true), current_page?: bool (default false), \
                 visuals?: [names of the page shown] (a bookmark of those visuals), key?: string}: \
                 writes definition/bookmarks/<name>.bookmark.json (page, hidden visuals, filters) \
                 and lists it in bookmarks.json. Returns {bookmark, display_name, group, page}",
        run: crate::bookmarks::bookmark_capture,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Bookmarks pane", "Add bookmark", "pin"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("display_name", K::Text),
            P::opt("group", K::Text),
            P::flag("data", true),
            P::flag("display", true),
            P::flag("current_page", false),
            P::opt("visuals", K::List),
            P::opt("key", K::Text),
        ],
    },
    Command {
        id: "bookmark.update",
        label: "Capture the current state into an existing bookmark",
        params: "{bookmark}: rewrites the bookmark's explorationState (page, hidden visuals, \
                 filters), keeping its name, display name and options. Returns {bookmark, changed, \
                 page}",
        run: crate::bookmarks::bookmark_update,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Update bookmark", "reload"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::req("bookmark", K::Text)],
    },
    Command {
        id: "bookmark.set",
        label: "Rename a bookmark, change what it applies or move it",
        params: "{bookmark, display_name?, data?, display?, current_page?, visuals?: [names]|null, \
                 own_page_only?: bool, group?: group name or null (out of its group), index?: 0-based \
                 position}: the document's display name and options, and the bookmark's place in \
                 bookmarks.json. `own_page_only` takes out of it the state of the other pages, which \
                 applying it then leaves alone (BIcraft once saved every page in a bookmark). \
                 Returns {bookmark, changed}",
        run: crate::bookmarks::bookmark_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Edit bookmark", "edit"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("bookmark", K::Text),
            P::opt("display_name", K::Text),
            P::flag("data", true),
            P::flag("display", true),
            P::flag("current_page", false),
            P::opt("visuals", K::List),
            P::flag("own_page_only", false),
            P::opt("group", K::Text),
            P::opt("index", K::Integer),
        ],
    },
    Command {
        id: "bookmark.remove",
        label: "Delete a bookmark, or a group and its bookmarks",
        params: "{bookmark}: a bookmark's name or display name, or a group's (its bookmarks go \
                 with it). Returns {removed, group}",
        run: crate::bookmarks::bookmark_remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Delete bookmark", "delete"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::req("bookmark", K::Text)],
    },
    Command {
        id: "bookmark.group",
        label: "Group bookmarks in the Bookmarks pane",
        params: "{bookmarks: [names or display names], display_name}: a new group, in the place of \
                 the first listed bookmark. Returns {group, display_name, bookmarks}",
        run: crate::bookmarks::bookmark_group,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Group bookmarks", "group"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::req("bookmarks", K::List), P::req("display_name", K::Text)],
    },
    Command {
        id: "bookmark.ungroup",
        label: "Remove a bookmark group, keeping its bookmarks",
        params: "{group: name or display name}: the group goes, its bookmarks take its place. \
                 Returns {group, display_name, bookmarks}",
        run: crate::bookmarks::bookmark_ungroup,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Ungroup bookmarks", "ungroup"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::req("group", K::Text)],
    },
    Command {
        id: "bookmark.rename_group",
        label: "Rename a bookmark group in the Bookmarks pane",
        params: "{group: name or display name, display_name}: the group's caption, its bookmarks \
                 keep their names. Returns {group, display_name, changed}",
        run: crate::bookmarks::bookmark_rename_group,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Rename bookmark group", "edit"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::req("group", K::Text), P::req("display_name", K::Text)],
    },
    Command {
        id: "bookmark.apply",
        label: "Apply a bookmark: its page, hidden visuals and filters (Desktop's View)",
        params: "{bookmark}: restores what the bookmark captured, as its Data / Display / Current \
                 page options allow, in one undo step. Returns {bookmark, changed, active_page, \
                 page_changed, hidden, filters_changed, warnings}",
        run: crate::bookmarks::bookmark_apply,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Bookmarks pane", "View bookmark", "play"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::req("bookmark", K::Text)],
    },
    Command {
        id: "report.settings",
        label: "Set the report's settings: interaction defaults (cross-highlight or cross-filter, drilling filters other visuals), what readers may export, persistent filters, personalize visuals, cross-report drillthrough, the Filters pane's visibility to readers and its search, whether readers may change filter types, the visual header and the other report-level options",
        params: "{default_interaction?: \"highlight\"|\"filter\", drill_filters_other_visuals?: bool, \
                 export_data?: \"AllowSummarized\"|\"AllowSummarizedAndUnderlying\"|\"None\", \
                 persistent_filters?: bool, personalize_visuals?: bool, cross_report_drillthrough?: bool, \
                 filter_pane_visible?: bool, allow_change_filter_types?: bool, hide_visual_header?: \
                 bool, modern_visual_header?: bool, comments?: bool, enhanced_tooltips?: bool, \
                 scaled_tooltips?: bool, filter_pane_search?: bool, filter_pane_hidden_in_edit_mode?: \
                 bool, pages_position?: PagesPane|Bottom, automated_insights?: bool, \
                 default_aggregate_names?: bool, developer_mode?: bool, query_limit?: \
                 None|Shared|Premium|SQLServerAS|AzureAS|Custom|Auto, custom_memory_limit?: string, \
                 custom_timeout_limit?: string, default_perspective?: string, locale?: string, \
                 display_units_none?: bool, field_parameter_skip_levels?: bool}: Desktop's Report settings \
                 of the current file, in report.json settings (docs/formats/pbir.md, Report settings): \
                 \"filter\" is \"Change default visual interaction from cross highlighting to cross \
                 filtering\" (defaultFilterActionIsDataFilter); export_data is the Export data setting \
                 (exportDataMode; a report without one allows summarized data), which visual.export_data \
                 honours; persistent_filters false is \"Don't allow end users to save filters\" \
                 (isPersistentUserStateDisabled); personalize_visuals is allowInlineExploration; \
                 cross_report_drillthrough is useCrossReportDrillthrough; allow_change_filter_types is \
                 allowChangeFilterTypes; filter_pane_visible false hides the Filters pane from readers \
                 (objects.outspacePane visible, the pane's eye); hide_visual_header is \
                 hideVisualContainerHeader (a reader's window then has no visual header); \
                 filter_pane_search false writes disableFilterPaneSearch (the Filters pane has no search \
                 box then); comments false writes isReportAnnotationsDisabled; the others write the \
                 ExplorationSettings key of the same meaning, kept for the Power BI service and Desktop \
                 (modern_visual_header useStylableVisualContainerHeader, enhanced_tooltips \
                 useEnhancedTooltips, scaled_tooltips useScaledTooltips, filter_pane_hidden_in_edit_mode \
                 filterPaneHiddenInEditMode, pages_position pagesPosition, automated_insights \
                 allowAutomatedInsightsNotification, default_aggregate_names \
                 useDefaultAggregateDisplayName, developer_mode enableDeveloperMode, query_limit \
                 queryLimitOption, custom_memory_limit customMemoryLimit, custom_timeout_limit \
                 customTimeoutLimit, default_perspective defaultDataExplorePerspective, locale locale, \
                 display_units_none defaultDisplayUnitsToNone, field_parameter_skip_levels \
                 fieldParameterReportSettings.skipHierarchyLevelPersistence); a text given as null or \
                 \"\" is removed. Without parameters nothing changes. Returns {changed} and every \
                 setting (an absent key's default is inferred, docs/formats/pbir.md)",
        run: crate::report_settings::report_settings,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::File, "Options", "Interaction settings", "settings"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::opt("default_interaction", K::Enum(&["highlight", "filter"])),
            P::opt("drill_filters_other_visuals", K::Bool),
            P::opt(
                "export_data",
                K::Enum(&["AllowSummarized", "AllowSummarizedAndUnderlying", "None"]),
            ),
            P::opt("persistent_filters", K::Bool),
            P::opt("personalize_visuals", K::Bool),
            P::opt("cross_report_drillthrough", K::Bool),
            P::opt("filter_pane_visible", K::Bool),
            P::opt("allow_change_filter_types", K::Bool),
            P::opt("hide_visual_header", K::Bool),
            P::opt("modern_visual_header", K::Bool),
            P::opt("comments", K::Bool),
            P::opt("enhanced_tooltips", K::Bool),
            P::opt("scaled_tooltips", K::Bool),
            P::opt("filter_pane_search", K::Bool),
            P::opt("filter_pane_hidden_in_edit_mode", K::Bool),
            P::opt("pages_position", K::Enum(&["PagesPane", "Bottom"])),
            P::opt("automated_insights", K::Bool),
            P::opt("default_aggregate_names", K::Bool),
            P::opt("developer_mode", K::Bool),
            P::opt(
                "query_limit",
                K::Enum(&[
                    "None",
                    "Shared",
                    "Premium",
                    "SQLServerAS",
                    "AzureAS",
                    "Custom",
                    "Auto",
                ]),
            ),
            P::opt("custom_memory_limit", K::Text),
            P::opt("custom_timeout_limit", K::Text),
            P::opt("default_perspective", K::Text),
            P::opt("locale", K::Text),
            P::opt("display_units_none", K::Bool),
            P::opt("field_parameter_skip_levels", K::Bool),
        ],
    },
    Command {
        id: "report.pause_visuals",
        label: "Pause or resume the report's visual queries (Optimize: Pause visuals)",
        params: "{paused?: bool (default true)}: Desktop's Optimize › Pause visuals: while paused, a visual whose \
                 data would need an evaluation keeps the data it last showed (marked pending) or shows the pending \
                 status, and nothing is evaluated for it until report.refresh_visuals or a resume (paused: false). \
                 Saved with the report (report.json settings.pauseQueries), as Desktop keeps a paused report paused \
                 when reopened. Returns {paused, changed}",
        run: crate::optimize::pause_visuals,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Optimize, "Pause visuals", "Pause visuals", "eye-off"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::flag("paused", true)],
    },
    Command {
        id: "report.refresh_visuals",
        label: "Refresh visuals: evaluate every visual once on the next view, the report staying paused",
        params: "{}: Desktop's Optimize › Refresh visuals: the next view of the report evaluates every visual once; \
                 a paused report stays paused. The report and the model are not changed. Returns {paused, refresh}",
        run: crate::optimize::refresh_visuals,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Optimize, "Pause visuals", "Refresh all visuals", "reload"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[],
    },
    Command {
        id: "visual.refresh",
        label: "Refresh one visual: evaluate it once on the next view, the report's other visuals staying paused",
        params: "{page, visual}: the Refresh of a paused visual's pending-changes banner (Desktop's Optimize › Pause visuals): the next view evaluates that visual once; the report stays paused and its other visuals keep their last state. The report and the model are not changed. Returns {paused, page, visual, refresh}",
        run: crate::optimize::refresh_visual,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::menu(Menu::Visual, "Refresh visual", "reload"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
        ],
    },
    Command {
        id: "report.query_reduction",
        label: "Apply an optimization preset or set the query reduction options (cross-highlighting by default, Apply buttons)",
        params: "{preset?: \"query_reduction\"|\"interactivity\", disable_cross_highlighting?: bool, slicers?: \
                 \"instantly\"|\"apply_button\", filters?: \"instantly\"|\"apply_buttons\"|\"single_button\"}: \
                 Desktop's Optimize › Optimization presets, in report.json slowDataSourceSettings: query_reduction \
                 turns the default cross-highlighting and cross-filtering off (Edit interactions rules still apply) \
                 and adds a single Apply button to the Filters pane, the slicers applying at once (as Power BI \
                 Desktop 2.160 saves the preset); interactivity (Desktop's default) turns them all off; the other \
                 parameters set one option each (Customize) and win over the preset; the four options are \
                 written, those off as false. Returns {changed, preset: query_reduction|interactivity| \
                 customized, disable_cross_highlighting, slicers, filters}",
        run: crate::optimize::query_reduction,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(
            Tab::Optimize,
            "Optimization presets",
            "Optimization presets",
            "settings",
        ),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::opt("preset", K::Enum(&["query_reduction", "interactivity"])),
            P::opt("disable_cross_highlighting", K::Bool),
            P::opt("slicers", K::Enum(&["instantly", "apply_button"])),
            P::opt(
                "filters",
                K::Enum(&["instantly", "apply_buttons", "single_button"]),
            ),
        ],
    },
    Command {
        id: "report.add_apply_all_slicers",
        label: "Insert an Apply all slicers button on a page (Optimize: Apply all slicers)",
        params: "{page, x?, y?, width?, height?}: Desktop's Optimize › Apply all slicers: an Apply all slicers button on the page, as button.add {kind: apply_all_slicers} inserts it (default 100 x 40, centred); the page's slicers' changes then wait until a reader presses it (view.interact button). Returns button.add's answer {page, visual, kind, action, position, warnings}",
        run: crate::optimize::add_apply_all_slicers,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Optimize, "Apply", "Apply all slicers", "check"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::opt("x", K::Number),
            P::opt("y", K::Number),
            P::opt("width", K::Number),
            P::opt("height", K::Number),
        ],
    },
    Command {
        id: "visual.drill_filter",
        label: "Apply a visual's drill down filters to the entire page or to the visual only",
        params: "{page, visual, apply_to: \"page\"|\"visual\"|\"default\"}: Desktop's \"Apply drill down filters to\" (drillFilterOtherVisuals): \"page\" makes drilling into the visual filter the page's other visuals, \"visual\" keeps the drill to the visual, \"default\" removes it (Desktop then keeps the drill to the visual; the report's \"Drilling filters other visuals\" is not read). Returns {visual, changed, apply_to, filters_other_visuals}",
        run: crate::visual_extras::visual_drill_filter,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(
            Tab::Format,
            "Interactions",
            "Apply drill down filters to",
            "hierarchy",
        ),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("apply_to", K::Enum(&["page", "visual", "default"])),
        ],
    },
    Command {
        id: "visual.order",
        label: "Change the layer (and tab) order of visuals",
        params: "{page, visuals: [names, front to back] | visual and/or visuals, to: \"front\"|\"back\"|\
                 \"forward\"|\"backward\"}: visuals of one group (or of the page's top level). Without \
                 `to`, unlisted siblings go behind the listed ones; with `to`, the listed visuals move \
                 together, keeping their order (forward and backward: past the next sibling not \
                 listed). z and tabOrder are redistributed together. Returns {front_to_back, previous}",
        run: crate::visual_extras::visual_order,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Format, "Arrange", "Layer order", "layers"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::opt("visuals", K::List),
            P::opt("visual", K::Name(Obj::Visual)),
            P::opt("to", K::Enum(&["front", "back", "forward", "backward"])),
        ],
    },
    Command {
        id: "visual.set_hidden",
        label: "Show or hide visuals (the Selection pane's eye)",
        params: "{page, visual? | visuals?: [names], hidden: true|false}: `isHidden`, the visuals kept in \
                 the report but not drawn or tabbed to. A group hides its members with it. Returns {page, \
                 hidden, changed, visuals: [{visual, hidden}]}",
        run: crate::visual_extras::visual_set_hidden,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Selection pane", "Show or hide", "eye"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::opt("visual", K::Name(Obj::Visual)),
            P::opt("visuals", K::List),
            P::req("hidden", K::Bool),
        ],
    },
    Command {
        id: "visual.rename_group",
        label: "Rename a visual group (the Selection pane's Rename)",
        params: "{page, group, display_name}: the group's `visualGroup.displayName`, 1 to 200 characters. \
                 Groups only: a visual's layer name follows its title. Returns {page, group, display_name, \
                 changed}",
        run: crate::visual_extras::visual_rename_group,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::Visual, "Rename group", "rename"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("group", K::Name(Obj::Visual)),
            P::req("display_name", K::Text),
        ],
    },
    Command {
        id: "visual.tab_order",
        label: "Set the tab order of visuals",
        params: "{page, visuals: [names, in tab order], layout?: desktop|mobile}: keyboard order (Tab), written \
                 as tabOrder 0, 1000, 2000…; unlisted visuals keep theirs. mobile: the order on the page's \
                 phone layout, whose visuals only it takes. Returns {page, changed, tab_order: [{visual, \
                 tab_order}]}",
        run: crate::visual_extras::visual_tab_order,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Selection pane", "Tab order", "sort"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visuals", K::List),
            P::opt("layout", K::Enum(&["desktop", "mobile"])),
        ],
    },
    Command {
        id: "visual.copy",
        label: "Copy visuals to the clipboard (a JSON document visual.paste takes, in this report or another)",
        params: "{page, visual? | visuals?: [names]}: a group is copied with its members. Returns {page, \
                 count, images, clip, warnings}, where `clip` is {bicraft: \"visuals\", version: 1, page: \
                 {name, display_name, width, height}, visuals: [the visuals' records: position, type, fields, \
                 formatting, filters], fields?: [{field, kind, type?, roles}], images?: [{name, data: base64}] (the report images the visuals show, \
                 at most 4 MB; those left out are named in `warnings`)}; the app puts it on the clipboard as \
                 JSON text; the clip also holds `mobile`, the copied visuals' phone layout documents by \
                 name, when some are on it, and `patterns` the images its fills and grounds name, and \
                 `definitions` the formulas of the measures shown, with those they are made of",
        run: |s, p| crate::canvas_edit::visual_copy(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Home, "Clipboard", "Copy", "copy"),
        shortcut: Some("Ctrl+C"),
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::opt("visual", K::Name(Obj::Visual)),
            P::opt("visuals", K::List),
        ],
    },
    Command {
        id: "visual.cut",
        label: "Cut visuals: copy them to the clipboard and remove them in one step",
        params: "{page, visual? | visuals?: [names]}: what visual.copy returns, then the visuals are \
                 removed as visual.remove removes them (a group with its members; a group left \
                 without members goes too). Returns {page, count, clip, removed}",
        run: crate::canvas_edit::visual_cut,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Home, "Clipboard", "Cut", "cut"),
        shortcut: Some("Ctrl+X"),
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::opt("visual", K::Name(Obj::Visual)),
            P::opt("visuals", K::List),
        ],
    },
    Command {
        id: "visual.paste",
        label: "Paste visuals copied with visual.copy onto a page (of this report or another)",
        params: "{page, clip (visual.copy's `clip`, or its whole answer), x?, y? (the top-left corner; \
                 default: the copied place, moved 20 px right and down while a visual is there)}: the \
                 visuals get new names and go on top of the page, kept on it when they fit; groups keep \
                 their members. Fields the model lacks are kept as broken references and listed in \
                 `warnings`. The clip's images are added to the report (one with the same name and bytes \
                 is reused, another gets a file of its own). The clip is checked (at most 500 visuals, \
                 types, positions, sizes, images as image.add checks them). Returns \
                 {page, visuals, top, selectable, offset, warnings}. mobile?: true (a paste on the phone \
                 canvas) also places them on the page's mobile layout, on top: at the copied phone place \
                 (moved one 18 × 20 grid cell while taken) with the copied mobile formatting, else under \
                 the layout, as wide as the phone at most; groups stay off it. The answer adds \
                 `mobile: [{visual, mobile}]`. fields?: [{from, to}]: the model's own fields in place of \
                 the copied ones, as visual.replace_fields takes them. BIcraft's own visuals bring their \
                 package (`installed`). The answer's `missing`: [{field, kind, type?, roles, suggestion}] \
                 lists the fields shown that the model lacks; one with `definition` can come along: \
                 bring?: true (every such measure) or a list of them ([Total sales]) makes it in this \
                 model, in the table bring_to? (default: the one of the same name, else that of its \
                 first column), with the measures it is made of; `needs` lists the columns its formula \
                 names that the model lacks, chosen in `fields` too. The answer's `brought`: [{measure, \
                 table, expression}]",
        run: crate::canvas_edit::visual_paste,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Home, "Clipboard", "Paste", "paste"),
        shortcut: Some("Ctrl+V"),
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("clip", K::Json),
            P::opt("x", K::Number),
            P::opt("y", K::Number),
            P::opt("mobile", K::Bool),
            P::opt("fields", K::List),
            P::opt("bring", K::Json),
            P::opt("bring_to", K::Name(Obj::Table)),
        ],
    },
    Command {
        id: "visual.replace_fields",
        label: "Show other fields in visuals, their look kept",
        params: "{page, visual? | visuals?: [names], fields: [{from, to}]}: each field `from` the visuals \
                 show (Sales[Region], [Total sales], a level Shop[Places].[Town], a visual calculation \
                 [Running total]) is replaced by `to`, a field of the model, or taken \
                 out (`to`: null). It keeps its place, and the formatting, sorts and lines that name it \
                 follow, in the bookmarks too, as the visual calculations follow the new names; the \
                 filters on it, what a slicer on it has selected and its name in the visual go. A column that groups is replaced \
                 by a column; a value by a measure, an aggregation (Sum(Sales[Amount])) or a column alone, \
                 added up when it holds numbers, else counted. Two fields can be exchanged. \
                 bring?, bring_to?: as at visual.paste, with the definitions? its answer gave. \
                 with_paste?: true makes one undo step with the paste just before. Returns {page, \
                 visuals, replaced: [{from, to, filters_removed?, values? (values of the old field that \
                 a colour or another format names: it shows only where the new one has them), \
                 calculations? (those that computed with a field taken out)}], missing, brought?, \
                 bookmarks? (how many followed)}",
        run: crate::field_swap::visual_replace_fields,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::Visual, "Replace fields", "column"),
        shortcut: None,
        enabled: &[Need::Report, Need::Model],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::opt("visual", K::Name(Obj::Visual)),
            P::opt("visuals", K::List),
            P::opt("fields", K::List),
            P::opt("bring", K::Json),
            P::opt("bring_to", K::Name(Obj::Table)),
            P::opt("definitions", K::Json),
            P::opt("with_paste", K::Bool),
        ],
    },
    Command {
        id: "visual.copy_format",
        label: "Format painter: copy one visual's formatting onto other visuals",
        params: "{page, from, to: name | [names], to_page? (default page)}: in one step, each target \
                 gets the source's formatting objects (visual and container) the target's type has: \
                 the title but its text, data labels but display units and decimal places, axes but \
                 their start and end, the legend but its title text, colours and labels set for one \
                 field's values only when the target binds that field; fields, filters, size, \
                 position, alt text and the visual's action stay the target's. Returns {page, from, \
                 changed, changes: [{visual, objects}]}",
        run: crate::format_painter::visual_copy_format,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Home, "Clipboard", "Format painter", "format"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("from", K::Name(Obj::Visual)),
            P::req("to", K::List),
            P::opt("to_page", K::Name(Obj::Page)),
        ],
    },
    Command {
        id: "visual.duplicate",
        label: "Duplicate visuals on their page",
        params: "{page, visual? | visuals?: [names]}: as visual.copy then visual.paste on the same page, \
                 in one step: the copies are moved 20 px right and down while their place is taken. \
                 Returns visual.paste's answer. mobile?: true places the copies on the mobile layout \
                 too, as visual.paste's `mobile`",
        run: crate::canvas_edit::visual_duplicate,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::Visual, "Duplicate", "duplicate"),
        shortcut: Some("Ctrl+D"),
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::opt("visual", K::Name(Obj::Visual)),
            P::opt("visuals", K::List),
            P::opt("mobile", K::Bool),
        ],
    },
    Command {
        id: "visual.move",
        label: "Move or resize several visuals in one step (a drag on the canvas)",
        params: "{page, visuals: [{visual, x?, y?, width?, height?}], within_page? (false)}: only the \
                 given values change; a group's members move and scale with its rectangle, and the \
                 groups around a moved visual are refitted to their members. A visual and its group \
                 cannot both be listed. A rectangle off the page is a warning, refused with \
                 within_page. Returns {page, changed, moved: [{visual, position, previous}], warnings}",
        run: |s, p| crate::heat_grid::following(s, p, crate::canvas_edit::visual_move),
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Move visuals", "move"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visuals", K::Json),
            P::flag("within_page", false),
        ],
    },
    Command {
        id: "visual.align",
        label: "Align or distribute visuals",
        params: "{page, visual? | visuals?: [names], to: left|center|right|top|middle|bottom|\
                 distribute_horizontal|distribute_vertical}: one visual aligns to the page, several to \
                 the rectangle around them; distributing (three visuals or more) makes the gaps between \
                 them equal, the outer two staying. Groups move with their members. Returns visual.move's \
                 answer",
        run: |s, p| crate::heat_grid::following(s, p, crate::canvas_edit::visual_align),
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Format, "Arrange", "Align", "align"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::opt("visual", K::Name(Obj::Visual)),
            P::opt("visuals", K::List),
            P::req("to", K::Enum(crate::canvas_edit::ALIGN_TO)),
        ],
    },
    Command {
        id: "visual.group",
        label: "Group visuals (a visual group, as Desktop's Group)",
        params: "{page, visual? | visuals?: [names] (two or more, of one group or of the page's top \
                 level), display_name? (default: Group 1, Group 2…)}: a new group around them, in their \
                 group. Returns {page, group, display_name, members}",
        run: crate::canvas_edit::visual_group,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Format, "Arrange", "Group", "group"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::opt("visual", K::Name(Obj::Visual)),
            P::opt("visuals", K::List),
            P::opt("display_name", K::Text),
        ],
    },
    Command {
        id: "visual.ungroup",
        label: "Ungroup a visual group (its members stay where they are)",
        params: "{page, visual (a group, or a visual inside one: its innermost group)}: the members go \
                 to the group's own group or the page's top level. Returns {page, ungrouped, members}",
        run: crate::canvas_edit::visual_ungroup,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Format, "Arrange", "Ungroup", "ungroup"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
        ],
    },
    Command {
        id: "visual.mobile",
        label: "Place a visual on the page's mobile (phone) layout, or remove it from it",
        params: "{page, visual, x, y, width, height} (a new mobile layout needs all four, and goes on \
                 top of the phone canvas's layers; an existing one takes any of them) | {page, \
                 visual, layout: null} (removes it) | {page, visuals: [{visual, x?, y?, width?, \
                 height?, layout?}]} (several at once, one undo step); snap?: true puts x and \
                 width on the 18-pixel columns and y and height on the 20-pixel rows of Power BI \
                 Desktop's 324-wide phone canvas, inside it: written to \
                 visuals/<visual>/mobile.json (a legacy layout: the container's phone layout)",
        run: crate::visual_extras::visual_mobile,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Mobile layout pane", "Place on the phone layout", "mobile"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::opt("visual", K::Name(Obj::Visual)),
            P::opt("x", K::Number),
            P::opt("y", K::Number),
            P::opt("width", K::Number),
            P::opt("height", K::Number),
            P::opt("layout", K::Json),
            P::opt("visuals", K::Json),
            P::opt("snap", K::Bool),
        ],
    },
    Command {
        id: "visual.mobile_format",
        label: "Format a visual on the page's mobile (phone) layout only, or clear its mobile formatting",
        params: "{page, visual, <visual.format's settings>, title?: {…}|null, axes?: {x?, y?, y2?}, \
                 tooltip_page?, paragraphs? (a text box: its words on the phone, as textbox.set)} | \
                 {page, visual, clear: true}: the visual must be on the mobile \
                 layout (visual.mobile); writes the objects and visualContainerObjects of its \
                 mobile.json, which the phone layout draws over the visual's own; clear: true \
                 removes them all (the visual follows its desktop formatting again)",
        run: crate::visual_extras::visual_mobile_format,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Mobile format", "mobile"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("title", K::Json),
            P::opt("background", K::Json),
            P::opt("border", K::Json),
            P::opt("objects", K::Json),
            P::opt("clear", K::Bool),
        ],
    },
    Command {
        id: "visual.mobile_auto",
        label: "Auto-create the page's mobile (phone) layout from its desktop layout",
        params: "{page}: in one step the phone layout is made anew by BIcraft's rule: the shown \
                 visuals in the desktop layout's reading order (top to bottom, then left to right), \
                 stacked from the top of the 324-wide phone canvas with 8 pixels between rows (Power BI \
                 Desktop's gap); each takes the full width, its desktop ratio kept between 120 and 480 \
                 high; two cards or slicers next in that order share a row, 158 wide each with 8 between, \
                 60 to 240 high; a text box keeps its text's height (its desktop height, taller when \
                 its text wraps on the narrower phone, 24 to 240) and two text boxes side by side on \
                 the desktop page share a row (the heights are BIcraft's, not Desktop's). The phone \
                 page ends at 3,600: the rows past it are left off (`left_out`). Layers and tab order \
                 are the desktop layout's. A visual's mobile formatting is kept; hidden visuals are \
                 taken off. Returns {page, changed, visuals: [{visual, mobile}], removed, left_out}",
        run: crate::visual_extras::visual_mobile_auto,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::View, "Mobile layout", "Auto-create", "layers"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::req("page", K::Name(Obj::Page))],
    },
    Command {
        id: "visual.mobile_remove_all",
        label: "Remove every visual from the page's mobile (phone) layout",
        params: "{page}: in one step every visual of the page leaves its phone layout (its mobile.json, \
                 position and mobile formatting, is removed); the visuals stay on the page. Returns \
                 {page, changed, removed: [names]}",
        run: crate::visual_extras::visual_mobile_remove_all,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::View, "Mobile layout", "Remove all", "delete"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::req("page", K::Name(Obj::Page))],
    },
    Command {
        id: "visual.series",
        label: "Format one series or one category value of a visual: data color, data labels, line style, any selector-scoped property",
        params: "{page, visual, target: \"[Measure]\" | \"Table[Column]\" (a bound field) | \
                 \"Table[Column]=value\" | {field, value} | [several of those two: one row of the \
                 categories of a visual], color?: \"#hex\"|null, labels?: \
                 bool|{show?, color?, font_size?, position?, display_units?, precision?}|null, line?: \
                 {show?, width?, style?: solid|dashed|dotted, show_marker?, marker_shape?, \
                 marker_size?}|null, objects?: [{object, property, value}], clear?: bool} or {page, \
                 visual, series?: [items like that], colors?: {\"<target>\": \"#hex\"|null}}: \
                 a patch; null removes; writes selector {metadata: queryRef} or {data: [{scopeId}]}",
        run: crate::visual_series::visual_series,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Series format", "palette"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("target", K::Json),
            P::opt("color", K::Color),
            P::opt("labels", K::Json),
            P::opt("line", K::Json),
            P::opt("objects", K::List),
            P::flag("clear", false),
            P::opt("series", K::List),
            P::opt("colors", K::Json),
        ],
    },
    Command {
        id: "visual.conditional",
        label: "Set or remove a conditional format: color scale, rules, field value, icons, data bars, web URL",
        params: "{page, visual, target?: background|font_color|icon|data_bars|web_url (tables), \
                 font_color|category_color (cards), data_color|label_color|category_axis_color|\
                 category_title_color|value_axis_color|value_title_color|legend_color (charts), \
                 target_color|target_label_color|callout_color (gauges), indicator_color|goal_color|\
                 distance_color|good_color|neutral_color|bad_color (KPIs), \
                 title_text|title_color|title_background|subtitle_text|subtitle_color|\
                 visual_background|border_color (every visual: one value, no series) | {object, \
                 property}, series?: field (the \
                 column or measure formatted; tables need it unless the rule's field is bound), \
                 occurrence?: n (which binding of series when it is bound more than once; 1), \
                 apply_to?: values|values_and_totals|totals, rule: {gradient: {field, min, mid?, max, \
                 empty?: zero|none|#hex}} | {rules: {field, cases: [{op: =|>|>=|<|<=|between, \
                 value|values, color, percent?: bool (the values are percents of the lowest to highest value)}], else?}} | {field_value: {field, as?: color|value}} | {icons: \
                 {field, cases: [{op, value, icon}] | preset + thresholds: [low, high], else?, \
                 position?: before|after|only, align?: top|middle|bottom}} | {icon_url: {field, position?, align?}} \
                 (an icon a field names) | {data_bars: {positive?, \
                 negative?, axis?, reverse?, show_bar_only?, min?, max?}} | {web_url: {field}} | null} \
                 or {page, visual, conditional: [items like that]}: stops are \"#hex\", {color, value} or {color, value: 0-100, percent: true} (a percent of the lowest to highest value)",
        run: crate::visual_conditional::visual_conditional,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Conditional formatting", "palette"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("target", K::Json),
            P::opt("series", K::Field),
            P::opt("occurrence", K::Integer),
            P::opt("apply_to", K::Enum(&["values", "values_and_totals", "totals"])),
            P::opt("rule", K::Json),
            P::opt("conditional", K::List),
        ],
    },
    Command {
        id: "visual.heat_grid",
        label: "Make a heat grid: two columns and a measure as a matrix coloured by its values",
        params: "{page, rows, columns, measure} adds one, {page, visual} turns a visual of two columns and one \
                 value (a table, a matrix, a chart) into one; x?, y?, width?, height?, title?. rows and \
                 columns are \"Table[Column]\", measure \"[Measure]\" or \"Sum(Table[Column])\". \
                 scale?: auto|one|two (auto: two directions around 0 when the cells have both signs, else \
                 one), low?, middle?, high?: #hex, middle_value?: number, figures?: auto|shown|hidden \
                 (auto: shown when they fit in the cells), totals?: bool (false). order?: auto|keep: auto \
                 puts days of the week, months and hours written as texts in calendar order, by a \
                 number column of their table or two hidden calculated columns it adds; week_start?: \
                 auto|monday|sunday|saturday (auto: the culture's). The result is a plain matrix with its own \
                 conditional format, which Power BI Desktop edits as any other; its sizes follow when it is given \
                 another size, until one is set by hand. Returns {page, visual, scale, \
                 scale_reason, colors, figures, contrast, cells, sizes, model_changes: [{message, …}] \
                 (each change made to the model: tell the person), notes}",
        run: crate::heat_grid::visual_heat_grid,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::menu(Menu::Visual, "Turn into a heat grid", "table"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::opt("visual", K::Name(Obj::Visual)),
            P::opt("rows", K::Field),
            P::opt("columns", K::Field),
            P::opt("measure", K::Field),
            P::opt("x", K::Number),
            P::opt("y", K::Number),
            P::opt("width", K::Number),
            P::opt("height", K::Number),
            P::opt("title", K::Text),
            P::opt("scale", K::Enum(crate::heat_grid::SCALES)),
            P::opt("low", K::Color),
            P::opt("middle", K::Color),
            P::opt("high", K::Color),
            P::opt("middle_value", K::Number),
            P::opt("figures", K::Enum(crate::heat_grid::FIGURES)),
            P::flag("totals", false),
            P::opt("order", K::Enum(crate::calendar_order::ORDERS)),
            P::opt("week_start", K::Enum(crate::calendar_order::WEEK_STARTS)),
        ],
    },
    Command {
        id: "visual.options",
        label: "List the formatting options of built-in visual types: objects, properties, types, allowed values, ranges",
        params: "{visual_type?, object?}: without visual_type, the visual types (with data roles) and \
                 the container objects; with it, that type's objects (target visual|container, \
                 selectors) and their properties ({name, type: bool|number|integer|text|color|enum|\
                 font|image|field|other, min?, max?, values?, conditional?}); with object too, that \
                 object with display names and descriptions. visual.format checks values against it",
        run: |s, p| crate::visual_catalog::visual_options(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Formatting options", "help"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::opt("visual_type", K::Name(Obj::VisualType)),
            P::opt("object", K::Text),
        ],
    },
    Command {
        id: "theme.get",
        label: "Read the report theme: the custom theme JSON, the base theme, and the resolved colors and fonts",
        params: "{}: returns {custom: {name, type, report_version_at_import, resource, theme_name, theme, \
                 issues} | null, base: {name, type, report_version_at_import, resource} | null, resolved: \
                 {name, data_colors, background, foreground, table_accent, font_family, font_size} | null, \
                 builtin: [id] (the built-in themes of theme.set), schema_version}",
        run: |s, p| crate::theme_edit::theme_get(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Current theme", "palette"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[],
    },
    Command {
        id: "theme.set",
        label: "Install a custom report theme (theme JSON, or one of BIcraft's built-in themes), replacing the current one",
        params: "{theme: object (or JSON text) | builtin: string (a built-in theme id; theme.get lists \
                 them), force?: bool}: validated against Microsoft's report theme \
                 schema (force installs it anyway, problems in `warnings`); written as \
                 StaticResources/RegisteredResources/<name><digits>.json, registered as a CustomTheme \
                 resource and referenced by themeCollection.customTheme, as Desktop does; the previous \
                 custom theme file is dropped. Re-installing the same theme changes nothing",
        run: crate::theme_edit::theme_set,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Design, "Themes", "Themes", "palette"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::opt("theme", K::Json),
            P::opt("builtin", K::Text),
            P::flag("force", false),
        ],
    },
    Command {
        id: "theme.import",
        label: "Install a custom report theme from a theme JSON file",
        params: "{path: string, force?: bool}: as theme.set, reading the file (at most 4 MB)",
        run: crate::theme_edit::theme_import,
        server: ServerPolicy::paths(&[PathParam::one("path")]),
        replay: Replay::Copy,
        place: Place::ribbon(Tab::Design, "Themes", "Browse for themes", "folder"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::req("path", K::Path), P::flag("force", false)],
    },
    Command {
        id: "theme.export",
        label: "Write the report's custom theme (else its embedded base theme) to a JSON file",
        params: "{path: string, overwrite?: bool}: an existing file is replaced only with overwrite",
        run: crate::theme_edit::theme_export,
        server: ServerPolicy::paths(&[PathParam::one("path")]),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Design, "Themes", "Save current theme", "export"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::req("path", K::Path), P::flag("overwrite", false)],
    },
    Command {
        id: "theme.remove",
        label: "Remove the custom theme (back to the base theme) and its resource file",
        params: "{}: no-op when the report has no custom theme",
        run: crate::theme_edit::theme_remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Design, "Themes", "Reset theme", "reload"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[],
    },
    Command {
        id: "identity.list",
        label: "List the visual identities: the ready ones, those the report keeps, the one it is drawn in",
        params: "{}: returns {current: the report's identity | null, identities: [{name, from: \"report\" | \
                 \"BIcraft\", settings}], settings: [{setting: \"section.key\", name, value: what it takes}]}",
        run: |s, p| crate::identity::identity_list(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Visual identities", "palette"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[],
    },
    Command {
        id: "identity.apply",
        label: "Draw every BIcraft visual of the report in a visual identity, the next ones too",
        params: "{name?: an identity of identity.list (Press, Poster, Soft, Comic, Night, Plain, or one the \
                 report keeps) | settings?: {section: {key: value}} under an optional name, page?, visual?: \
                 that visual alone, others?: bool (default true: the other visuals take what a report theme \
                 has, colours, fonts and ground)}: written in the report's theme (visualStyles of each \
                 BIcraft visual), the visuals' own settings of an identity cleared, their packages brought \
                 to the version that draws it; Plain takes it all back. images?: [paths] | image_data?: \
                 [{name, data: base64}] bring the images the settings name (fills.image1 to image4, \
                 ground.image), as visual.format does. One undo step. Returns {identity, visuals, \
                 updated, fonts_missing: [{font, drawn_with}], warnings, images?}",
        run: crate::identity::identity_apply,
        server: ServerPolicy::paths(&[PathParam::many("images")]),
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Design, "Identity", "Visual identity", "palette"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::opt("name", K::Text),
            P::opt("settings", K::Json),
            P::opt("page", K::Name(Obj::Page)),
            P::opt("visual", K::Name(Obj::Visual)),
            P::flag("others", true),
            P::opt("images", K::Paths),
            P::opt("image_data", K::List),
        ],
    },
    Command {
        id: "identity.save",
        label: "Keep a visual identity in the report under a name",
        params: "{name: string, settings?: {section: {key: value}} | page?, visual?: the identity that \
                 visual is drawn in; without them the report's current one}: replaces the one of that \
                 name. Returns {identity, settings, replaced, ignored}",
        run: crate::identity::identity_save,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Design, "Identity", "Save the identity", "save"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("name", K::Text),
            P::opt("settings", K::Json),
            P::opt("page", K::Name(Obj::Page)),
            P::opt("visual", K::Name(Obj::Visual)),
        ],
    },
    Command {
        id: "identity.delete",
        label: "Delete a visual identity the report keeps",
        params: "{name: string}: a ready identity stays; visuals drawn in it keep their look",
        run: crate::identity::identity_delete,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Delete an identity", "delete"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::req("name", K::Text)],
    },
    Command {
        id: "identity.import",
        label: "Keep in the report the visual identity of a file",
        params: "{path: string, name?: string}: a JSON file of identity.export, at most 64 KB, 1 MB with its images; what is no \
                 setting of an identity is listed in `ignored`. identity.apply then draws in it",
        run: crate::identity::identity_import,
        server: ServerPolicy::paths(&[PathParam::one("path")]),
        replay: Replay::Copy,
        place: Place::ribbon(Tab::Design, "Identity", "Import an identity", "folder"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[P::req("path", K::Path), P::opt("name", K::Text)],
    },
    Command {
        id: "identity.export",
        label: "Write a visual identity to a JSON file",
        params: "{name: string, path: string, overwrite?: bool}: an existing file is replaced only with overwrite",
        run: crate::identity::identity_export,
        server: ServerPolicy::paths(&[PathParam::one("path")]),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Design, "Identity", "Export an identity", "export"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("name", K::Text),
            P::req("path", K::Path),
            P::flag("overwrite", false),
        ],
    },
    Command {
        id: "visual.icons",
        label: "Put icons beside the values of a BIcraft visual: a wind turbine beside Wind, an arrow beside a figure over 50",
        params: "{page, visual, values?: {value: icon | {icon, color?} | {image} | null (none)}, column?: \"Table[Column]\" \
                 (a column that holds the icon's name of each value, read again at each refresh; null: no more), others?: icon | {icon, color?} | null (the \
                 values without one of their own), rules?: [{if: under|over|between|under_target|over_target, \
                 n?, to?, icon, color?}] (the first that is true of a value's figure; [] takes them away), place?: \
                 before|after|instead|figure|inside, size? (60 to 500 % of the text), gap? (0 to 200 % of the \
                 text), ink?: text|mark|own, color?, disc?: bool, disc_color?, repeat? (one icon for so many: a \
                 pictogram; BIcraft Spec's bars and Bullet; 0 none), images?: [paths] | image_data?: \
                 [{name, data (base64)}] (one's own images as icons, named by `image` as in identity.apply), \
                 clear? (true: starts from none)}: the icons \
                 are Lucide's (icon.search; visual.propose_icons proposes some). A value keeps its icon when \
                 the visual is sorted, filtered or refreshed; what is not given stays; null takes a setting \
                 away. BIcraft's visuals only. One undo step. Returns {visual, icons: {of, others, rules}, \
                 unknown (names of the column that are no icon)}",
        run: crate::value_icons::visual_icons,
        server: ServerPolicy::paths(&[PathParam::many("images")]),
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Format, "Style", "Icons of the values", "icons"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("values", K::Json),
            P::opt("column", K::Text),
            P::opt("others", K::Text),
            P::opt("rules", K::List),
            P::opt(
                "place",
                K::Enum(&["before", "after", "instead", "figure", "inside"]),
            ),
            P::opt("size", K::Number),
            P::opt("gap", K::Number),
            P::opt("ink", K::Enum(&["text", "mark", "own"])),
            P::opt("color", K::Color),
            P::flag("disc", false),
            P::opt("disc_color", K::Color),
            P::opt("repeat", K::Number),
            P::opt("images", K::Paths),
            P::opt("image_data", K::List),
            P::flag("clear", false),
        ],
    },
    Command {
        id: "visual.propose_icons",
        label: "Propose icons for the values of a BIcraft visual, from their words in seven languages",
        params: "{page, visual}: changes nothing. Returns {visual, icons: {value: icon} (to give visual.icons as \
                 `values`), without: [the values no icon is proposed for], values: how many there are}",
        run: |s, p| crate::value_icons::visual_propose_icons(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Propose icons", "icons"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
        ],
    },
    Command {
        id: "zones.same",
        label: "Give visuals the zones of another: its title, legend, chart, axes and notice at the same places",
        params: "{page: string, visual: string, visuals?: [string]: the other visuals to place (same page), as: \
                 string: the visual whose zones they take (docs/formats/visual-zones.md; none set: theirs go \
                 back to automatic)}: BIcraft's visuals only. One undo step. Returns {visuals, as, zones}",
        run: crate::zones::same,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Format, "Zones", "Same zones as", "copy"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::opt("visuals", K::List),
            P::req("as", K::Name(Obj::Visual)),
        ],
    },
    Command {
        id: "zones.align",
        label: "Give several visuals one chart zone, so that their axes line up",
        params: "{page: string, visual: string, visuals: [string]: the others (same page)}: each chart takes the \
                 room every one of them has: the same edges on the page where the visuals stand under one \
                 another or side by side, else the same margins; written as each visual's chart zone, in \
                 percent. BIcraft's visuals only. One undo step. Returns {visuals: [{visual, chart: {x, y, \
                 width, height}}]}",
        run: crate::zones::align,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Format, "Zones", "Same chart zone", "align"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::req("visuals", K::List),
        ],
    },
    Command {
        id: "theme.set_colors",
        label: "Set the theme's data colors and named colors (creates the custom theme when missing)",
        params: "{data_colors?: [\"#RRGGBB\", ...], background?, foreground?, table_accent?, good?, \
                 neutral?, bad?, maximum?, center?, minimum?, force?}: colors are #RGB, #RRGGBB or \
                 #RRGGBBAA; null removes the key (the base theme's value applies). A new custom theme \
                 starts from the embedded base theme's colors",
        run: crate::theme_edit::theme_set_colors,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Customize theme window", "Theme colors", "palette"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::opt("data_colors", K::List),
            P::opt("background", K::Color),
            P::opt("foreground", K::Color),
            P::opt("table_accent", K::Color),
            P::opt("good", K::Color),
            P::opt("neutral", K::Color),
            P::opt("bad", K::Color),
            P::opt("maximum", K::Color),
            P::opt("center", K::Color),
            P::opt("minimum", K::Color),
            P::flag("force", false),
        ],
    },
    Command {
        id: "theme.set_text_classes",
        label: "Set the theme's text classes (fonts, sizes, colors of titles, labels, callouts, headers)",
        params: "{callout?, title?, header?, label?, largeTitle?, dataTitle?, boldLabel?, largeLabel?, \
                 largeLightLabel?, lightLabel?, semiboldLabel?, smallLabel?, smallLightLabel?, \
                 smallDataLabel?: {font_face?, font_size? (pt), color?, font_weight?} | null, force?}: \
                 null removes a property or a whole class",
        run: crate::theme_edit::theme_set_text_classes,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Customize theme window", "Text classes", "format"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::opt("callout", K::Json),
            P::opt("title", K::Json),
            P::opt("header", K::Json),
            P::opt("label", K::Json),
            P::opt("largeTitle", K::Json),
            P::opt("dataTitle", K::Json),
            P::opt("boldLabel", K::Json),
            P::opt("largeLabel", K::Json),
            P::opt("largeLightLabel", K::Json),
            P::opt("lightLabel", K::Json),
            P::opt("semiboldLabel", K::Json),
            P::opt("smallLabel", K::Json),
            P::opt("smallLightLabel", K::Json),
            P::opt("smallDataLabel", K::Json),
            P::flag("force", false),
        ],
    },
    Command {
        id: "theme.set_visual_style",
        label: "Set a default formatting property for every visual of a type (theme visualStyles)",
        params: "{visual_type (\"*\" for every visual, or e.g. card, clusteredColumnChart, page), object \
                 (e.g. labels, title, background), property (e.g. fontSize, show, color), value: bool | \
                 number | string | {color: \"#hex\"} | theme JSON value | null (removes it), state? \
                 (the entry's $id, e.g. hover), force?}: checked against the visual catalog when it knows \
                 the type and against the report theme schema",
        run: crate::theme_edit::theme_set_visual_style,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Customize theme window", "Visual styles", "format"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("visual_type", K::Name(Obj::VisualType)),
            P::req("object", K::Text),
            P::req("property", K::Text),
            P::req("value", K::Json),
            P::opt("state", K::Text),
            P::flag("force", false),
        ],
    },
    Command {
        id: "theme.from_visual",
        label: "Make a visual's formatting the theme's for every visual of its type",
        params: "{page, visual, force?: bool}: the formatting the visual sets for itself (not its title's text, its \
                 data colours by value, its axes' ends, its units) goes to the theme's visualStyles of its type, \
                 so the visuals of that type that set nothing else follow; the visual keeps its own. Creates the \
                 custom theme when missing. Returns {visual_type, set: [{object, property, state}], left_out: \
                 [{object, property, state, why}] (a measure's or a rule's value, a picture), changed, \
                 warnings}. One undo step",
        run: crate::theme_edit::theme_from_visual,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Design, "Themes", "Theme from visual", "format"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::req("page", K::Name(Obj::Page)),
            P::req("visual", K::Name(Obj::Visual)),
            P::flag("force", false),
        ],
    },
    Command {
        id: "theme.customize",
        label: "Customize the current theme: its name, colors, text classes and visual styles in one step",
        params: "{name?, data_colors?, background?, foreground?, table_accent?, good?, neutral?, bad?, \
                 maximum?, center?, minimum? (as theme.set_colors), text_classes?: {label?, title?, \
                 callout?, header?, …} (as theme.set_text_classes), styles?: [{visual_type, object, \
                 property, value, state?}] (as theme.set_visual_style, at most 256), force?}: one edit \
                 of the custom theme (created from the base theme when missing), one undo step",
        run: crate::theme_edit::theme_customize,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::ribbon(Tab::Design, "Themes", "Customize current theme", "format"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::opt("name", K::Text),
            P::opt("data_colors", K::List),
            P::opt("background", K::Color),
            P::opt("foreground", K::Color),
            P::opt("table_accent", K::Color),
            P::opt("good", K::Color),
            P::opt("neutral", K::Color),
            P::opt("bad", K::Color),
            P::opt("maximum", K::Color),
            P::opt("center", K::Color),
            P::opt("minimum", K::Color),
            P::opt("text_classes", K::Json),
            P::opt("styles", K::Json),
            P::flag("force", false),
        ],
    },
    Command {
        id: "dax.validate_query",
        label: "Validate a DAX query (DEFINE / EVALUATE / ORDER BY / START AT) against the open model",
        params: "{query: string}: returns {valid, checked_against_model, diagnostics, definitions: \
                 [{kind, name, table?}], evaluate_count}; query MEASURE, COLUMN and TABLE definitions \
                 are checked as if added to the model (nothing is changed)",
        run: |s, p| dax_validate_query(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Check query", "validate"),
        shortcut: None,
        enabled: &[],
        form: &[P::req("query", K::Dax)],
    },
    Command {
        id: "dax.evaluate",
        label: "Run a DAX query (DEFINE / EVALUATE / ORDER BY / START AT) over the open file's stored data and return the rows",
        params: "{query: string, max_rows?: int (rows returned per EVALUATE, default 10000, at most \
                 1000000), timeout_ms?: int (default 30000, at most 600000), as_of?: string (\"YYYY-MM-DD\" or \
                 \"YYYY-MM-DDTHH:MM:SS\": what TODAY()/NOW() return, local time; default the session's clock), \
                 utc_offset_minutes?: int (local time minus UTC, -1080 to 1080, default the process's local \
                 clock: the machine's time zone in the desktop app and the CLI, UTC or --local-offset on a server; \
                 what UTCNOW()/UTCTODAY() subtract from NOW()/TODAY(), as Desktop's machine time zone does), allow_cache_abf?: bool \
                 (default true), cache_abf?: string (PBIP: read this cache.abf instead of the \
                 project's, read-only), detail?: bool (default false: also return the query detail)}: \
                 data comes from a PBIX's DataModel, a PBIP's bicraft data \
                 snapshot (.pbi/bicraft-data.bin, written by model.refresh) or its .pbi/cache.abf, for each table the \
                 newest rows its present query gave (or the session's or the command's cache_abf, \
                 which wins; not read when allow_cache_abf is false), then the tables' partitions (M queries, calculated \
                 tables computed over them). The query is validated first. DEFINE MEASURE/VAR/TABLE/COLUMN/FUNCTION are supported. \
                 Returns {results: [{columns: [{name, type}], rows: [{column: value}], \
                 row_count, truncated, past_currency? ([column]: those with an amount past the largest one Power BI \
                 can hold, shown exactly here)}] (one per EVALUATE), data_source, older_rows? ([table]: those it may read \
                 whose rows are older than the model, said in warnings too, until a refresh), elapsed_ms, detail?, \
                 aggregations? (the user-defined aggregation tables that answered the query, or why none did)}: with \
                 detail: true, detail is {total_ms, storage_ms (BIcraft's column-store requests), \
                 evaluation_ms (the rest of its evaluation), storage_requests, cache_hits, rows_scanned, \
                 rows_materialized, work_units (steps of its evaluator), rows_one_by_one (rows it took one \
                 at a time), requests: [{kind, function?, table, columns, group_by, filters, \
                 rows_scanned, rows_returned, ms, cache (none, miss, hit, derived, aggregation), level, \
                 answered}], requests_dropped}, BIcraft's own timings of its own engine. Model columns are \
                 named Table[Column], others [Name]; dates are ISO text, blanks null. A function or \
                 construct bicraft's evaluator does not support is an error naming it; nothing is changed",
        run: crate::cache_abf::dax_evaluate,
        server: ServerPolicy::paths(&[PathParam::clearable("cache_abf")]).read_only(),
        replay: Replay::Skip,
        place: Place::pane("DAX query view", "Run DAX query", "play"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("query", K::Dax),
            P::opt("max_rows", K::Integer),
            P::opt("timeout_ms", K::Integer),
            P::opt("as_of", K::Text),
            P::opt("utc_offset_minutes", K::Integer),
            P::flag("allow_cache_abf", true),
            P::opt("cache_abf", K::Path),
            P::flag("detail", false),
        ],
    },
    Command {
        id: "dax.apply_define",
        label: "Update the model from a DAX query's DEFINE MEASURE and DEFINE FUNCTION blocks (add new measures and functions, overwrite changed ones)",
        params: "{query: string, measures?: [string], functions?: [string] (the names to apply; without \
                 either list every DEFINE MEASURE and DEFINE FUNCTION, with one or both only those \
                 named), force?: bool}: each `MEASURE Table[Name] = expression` of the query's DEFINE \
                 block is added to Table when the model has no measure of that name, or replaces the \
                 expression of the measure of that name in Table (a measure of that name in another \
                 table, an unknown table or a query that does not parse is an error); each `FUNCTION \
                 Name = ( params ) => body` is added as a user-defined function (the compatibility \
                 level raised to 1702) or replaces the definition of the function of that name. One \
                 edit, one undo step; the expressions are validated against the model with every \
                 change made (`force` applies invalid DAX anyway). Returns {changes: [{table, measure, \
                 action} | {function, action}] (action added|updated|unchanged), added, updated, \
                 unchanged, changed, diagnostics?, warnings?}",
        run: crate::dax_define::dax_apply_define,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("DAX query view", "Update model", "measure"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("query", K::Dax),
            P::opt("measures", K::List),
            P::opt("functions", K::List),
            P::flag("force", false),
        ],
    },
    Command {
        id: "dax.format",
        label: "Format a DAX query or expression: one clause per line, long calls broken, comments kept",
        params: "{query: string (a DAX query starting with DEFINE or EVALUATE, or a DAX expression), max_width?: int (20 to 1000, default 100), indent?: int (spaces per level, 0 to 16, default 4), style?: query (default) | formula (the formula bar's Format DAX: BIcraft's style after the DAX formatting conventions SQLBI describes publicly: function names and keywords in upper case, `SUM ( T[C] )`, the expression after RETURN on its own line one level in)}: returns {query (the formatted text), changed}. Except the formula style's upper case, only white space changes: tokens, comments, texts and names stay as written, and the result is checked to hold the same tokens and comments. DEFINE, EVALUATE, ORDER BY and START AT start a line, each definition one level in; a call or {…} that does not fit, or holds VAR or a line comment, gets one argument per line. Idempotent: formatting the result changes nothing. Text that does not parse is an error; nothing is changed",
        run: |s, p| crate::dax_queries::dax_format(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Format query", "format"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::req("query", K::Dax),
            P::opt("max_width", K::Integer),
            P::opt("indent", K::Integer),
            P::opt("style", K::Enum(&["query", "formula"])),
        ],
    },
    Command {
        id: "dax.define_query",
        label: "Write a DAX query that defines a table's measures, or a measure and the measures it references",
        params: "{table?: string, measure?: string, references?: bool (default false)}: give `table` \
                 (every measure of that table) or `measure` (that measure). With `references`, every \
                 measure they reference is defined too, transitively, after the binder's dependency \
                 graph, each before the measures that use it. Returns {query (`DEFINE` with one \
                 `MEASURE 'Table'[Name] = expression` per measure, the expressions as the model has \
                 them, then `EVALUATE ROW(\"Name\", [Name], …)` of the measures asked for), measures \
                 (the names defined, in order), evaluated}. The DAX query view's Define all measures \
                 and Define with references quick queries; nothing is changed",
        run: |s, p| crate::dax_define::dax_define_query(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Define measures query", "measure"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("table", K::Name(Obj::Table)),
            P::opt("measure", K::Name(Obj::Measure)),
            P::flag("references", false),
        ],
    },
    Command {
        id: "daxq.quick_query",
        label: "Write a quick query of the DAX query view's Data pane: a table's first rows, a column's distinct values, a measure's value, measures defined",
        params: "{kind: \"top_rows\" (table: its first 100 rows) | \"distinct_values\" (table and column: \
                 its distinct values, in order) | \"evaluate_measure\" (measure: its value) | \
                 \"define_measures\" (table: every measure of it defined, as dax.define_query) | \
                 \"define_with_references\" (measure: it and the measures it references, transitively) | \
                 \"evaluate_function\" | \"define_function\" (its definition, then a call) | \
                 \"define_function_with_references\" (the functions it calls too, transitively) \
                 (function: a user-defined function, called with an example argument for each \
                 parameter without a default) | \"define_functions\" (every function of the model) | \
                 \"define_new_function\" (a function to fill in), \
                 table?, column?, measure?, function?}: the query the view's menu puts in a new tab and runs, written \
                 from the model; run it with dax.evaluate. Returns {kind, query}; nothing is changed",
        run: |s, p| crate::dax_quick::quick_query(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Quick query", "measure"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("kind", K::Enum(crate::dax_quick::KINDS)),
            P::opt("table", K::Name(Obj::Table)),
            P::opt("column", K::Name(Obj::Column)),
            P::opt("measure", K::Name(Obj::Measure)),
            P::opt("function", K::Text),
        ],
    },
    Command {
        id: "daxq.column_statistics",
        label: "Write the DAX query of a column's statistics (rows, distinct values, blanks, smallest, largest, average)",
        params: "{table, column}: one EVALUATE ROW of the column's figures: Rows, Distinct values and \
                 Blank rows, Min and Max for a number or date column, Average and Standard deviation \
                 (population) for a number column. The DAX query view's Column statistics, written from \
                 the model; run it with dax.evaluate. Returns {table, column, statistics (the figures' \
                 names, in order), query}; nothing is changed",
        run: |s, p| crate::dax_quick::column_statistics(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Column statistics", "table"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::req("table", K::Name(Obj::Table)),
            P::req("column", K::Name(Obj::Column)),
        ],
    },
    Command {
        id: "dax.cancel",
        label: "Cancel the running DAX queries of this session",
        params: "{}: every dax.evaluate of this session that started before this call stops at its next budget check and fails with \"cancelled by the client\"; returns {running} (how many were running). Read-only: a server runs it beside the query it stops. Nothing else is changed",
        run: |s, p| crate::dax_queries::dax_cancel(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Cancel query", "close"),
        shortcut: None,
        enabled: &[],
        form: &[],
    },
    Command {
        id: "dax.queries",
        label: "The DAX query view's tabs of the open file",
        params: "{}: returns {tabs: [{name, text}], default_tab, saved_in: project|session, dirty, generation, error}: what file.open read from a PBIP project's DAXQueries folder (its report's when it has no semantic model; one .dax file per tab, .pbi/daxQueries.json for the order and the tab shown; docs/formats/dax-queries.md), as dax.set_queries changed it. `saved_in` is session for a PBIX, PBIT or model.bim (the tabs are not written into those); `generation` changes with every file.open",
        run: |s, p| crate::dax_queries::dax_queries(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("DAX query tabs", "list"),
        shortcut: None,
        enabled: &[],
        form: &[],
    },
    Command {
        id: "dax.set_queries",
        label: "Set the DAX query view's tabs that the next save writes into the project",
        params: "{tabs: [{name: string, text?: string}], default_tab?: string}: replaces the open file's DAX query tabs (at most 1000; each name a valid file name on Windows and Linux, unique ignoring case, at most 200 characters; each text at most 16 MiB). An unsaved change (`dirty.queries` of the snapshot), not a model edit and no undo step: file.save writes them into a PBIP project's DAXQueries folder (one `<name>.dax` file per tab, removing the files of closed tabs, and .pbi/daxQueries.json), file.save_as and project.new into the new project; a PBIX, PBIT or model.bim keeps them for the session. Returns {tabs, changed, dirty, saved_in}",
        run: crate::dax_queries::dax_set_queries,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::palette("Keep DAX query tabs", "save"),
        shortcut: None,
        enabled: &[],
        form: &[P::req("tabs", K::Json), P::opt("default_tab", K::Text)],
    },
    Command {
        id: "dax.clear_cache",
        label: "Drop what DAX queries and the viewer keep between them, keeping the open data and its decoded columns",
        params: "{}: clears the storage engine's cache (grouped scans, lookup tables, kept tables and iterator results), what it computed from the rows of each column (rows per code) and the viewer's cached results, as Analysis Services' ClearCache leaves the data and its dictionaries in memory and the caches empty; the next query runs cold, under the roles of a reader too. The questions being answered go on, and nobody waits for them. Returns {columns, results}: the columns cleared and the results dropped",
        run: crate::preview::clear_cache,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Optimize, "DAX engine", "Clear cache", "reload"),
        shortcut: None,
        enabled: &[],
        form: &[],
    },
    Command {
        id: "dax.aggregations",
        label: "Report-derived aggregations: what the report's visuals need, the aggregations chosen and built in memory, on or off for the session",
        params: "{enabled?: bool (on or off for this session; default: on unless the environment variable \
                 BICRAFT_AGGREGATIONS is 0), build?: bool (derive and build them now for every fact the report \
                 needs; otherwise they are built on the first query over a fact of at least 100,000 rows)}: \
                 aggregations are derived from the report (visual fields, filters, slicers, measures and the \
                 columns their DAX reads), kept in memory and, between sessions, in this user's cache folder (view.kept), answer the storage \
                 engine's scans only when they give exactly the fact's result, and follow every data, model and \
                 report change. Returns {enabled, visuals: [{page, visual, grain, values, facts}], facts: \
                 [{table, rows, visuals, uncovered, notes, build_ms, aggregations: [{name, grain: [{column, by, \
                 classes}], values, rows, estimate, bytes, covers, from, build_ms}]}], total_rows, total_bytes, \
                 build_ms, hits, misses}",
        run: |s, p| crate::preview::dax_aggregations(s, p),
        server: ServerPolicy::ALLOWED.read_only_unless(&["enabled", "build"]),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Optimize, "DAX engine", "Aggregations", "chart"),
        shortcut: None,
        enabled: &[],
        form: &[P::opt("enabled", K::Bool), P::flag("build", false)],
    },
    Command {
        id: "dax.memory",
        label: "Memory budget for the data DAX queries keep: set it for the session and report what is held",
        params: "{budget?: int | string | null (bytes, or text with a binary K, M, G or T suffix such as \
                 \"300M\"; 0 or \"unlimited\": no budget; null: back to the environment variable \
                 BICRAFT_MEMORY_BUDGET, else half the process' memory limit), query_budget?: int | string | null (the cap of one \
                 query's formula-engine memory, same forms; null: back to BICRAFT_QUERY_BUDGET, else the memory \
                 budget)}: a query whose tables, groupings, scan states, sort keys and answer rows would exceed \
                 its cap is refused with an error naming the part and the cap (a TOPN over a large grouping, or \
                 an ORDER BY cut by max_rows, is selected block by block instead); under a budget the stored data's decompressed \
                 backup is moved to a temporary file (BICRAFT_SPILL_DIR, else the system's temporary folder) \
                 and read from it, the storage engine's caches take at most a quarter of the budget and are \
                 dropped first, then the least recently used decoded columns not in use by a query are \
                 dropped (read again when needed, with the same results); a column over half the budget is read \
                 segment by segment from the temporary file through a segment cache of at most half the budget; \
                 a column whose values, or one of whose segments, cannot fit is refused with an error naming it. \
                 Without a budget the DataModel of a large file stays compressed in memory and only what queries \
                 read is decompressed (backup.where: memory, compressed or file). \
                 A budget set before file.open leaves the DataModel in the package file and decompresses it as a \
                 stream to the temporary file. Returns {budget, budget_source, counted_bytes, \
                 peak_counted_bytes, columns, column_bytes, largest_column_bytes, columns_held_elsewhere, storage_cache_bytes, \
                 backup: {where, bytes}, spill_dir, spill_error, evictions, plain_dropped, values_dropped, cache_drops, refused, \
                 lazy_columns, lazy_reads, column_reads, segment_cache: {bytes, protected_bytes, cap, segments, \
                 loads, hits, shared, evictions}, \
                 segment_load_failures, query: {cap, cap_source, last_peak_bytes, peak_bytes, refused}, limit: {limit, \
                 reserved_bytes, peak_reserved_bytes, by_class: {kept, query, background, io}, refused, evictions, \
                 running_queries, session_reserved_bytes, process_peak_bytes}}. Under the process' memory limit \
                 (BICRAFT_MEMORY_LIMIT, else three quarters of the memory the machine or its container gives, where \
                 the system says it) there is always a budget (half of it unless set), and every large allocation \
                 is reserved against the limit first: what does not fit frees what sessions keep, then is refused \
                 with an error naming it; running queries share the limit fairly",
        run: |s, p| crate::preview::dax_memory(s, p),
        server: ServerPolicy::ALLOWED.read_only_unless(&["budget", "query_budget"]),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Optimize, "DAX engine", "Memory budget", "settings"),
        shortcut: None,
        enabled: &[],
        form: &[P::opt("budget", K::Text), P::opt("query_budget", K::Text)],
    },
    // The Performance analyzer (perf.rs): BIcraft's own times only. The recording is the shared
    // session's diagnostics state, so on a server every perf command is for editors only.
    Command {
        id: "perf.results",
        label: "The Performance analyzer's recording: BIcraft's evaluation and render time and DAX query text of each visual evaluated",
        params: "{requests?: bool (default false: each event's detail gives its totals and the five \
                 slowest storage requests; true: every request)}: returns {recording, elapsed_ms, events: [{seq, at_ms, page, visual, visual_type, \
                 cause: \"refresh\"|\"view\"|\"highlight\" (the part a selection highlights, beside the whole)|\"window\" (`visual.rows`' whole result), evaluation_ms, render_ms|null, total_ms, status, reason?, rows, \
                 query|null, query_notes, detail? (as dax.evaluate {detail: true}, requests_omitted)}], dropped, clock: \"monotonic\", measured_by: \"BIcraft\"}. Times are \
                 BIcraft's own (its evaluator, its renderer), in milliseconds from a monotonic clock",
        run: crate::perf::perf_results,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Optimize, "Performance", "Performance analyzer", "chart"),
        shortcut: None,
        enabled: &[],
        form: &[P::flag("requests", false)],
    },
    Command {
        id: "perf.start",
        label: "Start recording BIcraft's evaluation time of each visual (Performance analyzer)",
        params: "{}: while recording, every visual the viewer computes for the page it shows (not answered \
                 from the result cache) is recorded, and perf.refresh evaluates a page afresh; returns \
                 {recording, events}. The model, the report and the file are not changed",
        run: crate::perf::perf_start,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::palette("Start recording", "play"),
        shortcut: None,
        enabled: &[],
        form: &[],
    },
    Command {
        id: "perf.refresh",
        label: "Refresh visuals: evaluate every visual of a page afresh (without the result cache), each timed and recorded",
        params: "{page?: string (name or display name; default the page shown), visual?: string (only this \
                 visual), requests?: bool (as perf.results)}: needs a recording (perf.start); the visuals are evaluated under the viewer's slicer \
                 selections and cross-filters, decoded columns staying cached; returns {page, visuals: [events \
                 as perf.results lists them]}",
        run: crate::perf::perf_refresh,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::palette("Refresh visuals", "reload"),
        shortcut: None,
        enabled: &[Need::Report],
        form: &[
            P::opt("page", K::Name(Obj::Page)),
            P::opt("visual", K::Name(Obj::Visual)),
            P::flag("requests", false),
        ],
    },
    Command {
        id: "perf.measures",
        label: "Time the measures: each measure evaluated alone, the slowest first, with why it is slow and what to write instead",
        params: "{table?: string (only its measures), measure?: string (only this one), top?: integer (measures \
                 listed, default 20), timeout_ms?: integer (for each, default 2000)}: no recording needed; each \
                 measure is evaluated at its grand total, those no visual shows too, for 30 s in all at most; \
                 returns {measures: [{table, measure, evaluation_ms, visuals (how many show it), status, reason?, \
                 advice?: [{measure (whose formula holds it), kind, found, instead?, message}]}], evaluated, \
                 not_evaluated}; store what `instead` says with model.replace_dax {find, replace}",
        run: crate::perf::perf_measures,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::palette("Time the measures", "measure"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("table", K::Name(Obj::Table)),
            P::opt("measure", K::Name(Obj::Measure)),
            P::opt("top", K::Integer),
            P::opt("timeout_ms", K::Integer),
        ],
    },
    Command {
        id: "perf.stop",
        label: "Stop recording (Performance analyzer); the events are kept",
        params: "{}: returns {recording, events}",
        run: crate::perf::perf_stop,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::palette("Stop recording", "close"),
        shortcut: None,
        enabled: &[],
        form: &[],
    },
    Command {
        id: "perf.clear",
        label: "Clear the Performance analyzer's events (a running recording goes on)",
        params: "{}: returns {recording, cleared}",
        run: crate::perf::perf_clear,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::palette("Clear recording", "delete"),
        shortcut: None,
        enabled: &[],
        form: &[],
    },
    Command {
        id: "perf.render",
        label: "Hand back the render time the app measured for visuals of a page (Performance analyzer)",
        params: "{page: string, times: {visual: milliseconds (0 to 3600000)}}: each time goes to the latest \
                 recorded event of that visual of the page that has none yet; returns {updated}",
        run: crate::perf::perf_render,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::palette("Record render times", "info"),
        shortcut: None,
        enabled: &[],
        form: &[P::req("page", K::Name(Obj::Page)), P::req("times", K::Json)],
    },
    Command {
        id: "perf.export",
        label: "Export the Performance analyzer's recording as a JSON file of BIcraft's own times",
        params: "{out: string (the .json file)}: writes what perf.results returns; returns {path, bytes, events}",
        run: crate::perf::perf_export,
        server: ServerPolicy::paths(&[PathParam::one("out")]),
        replay: Replay::Skip,
        place: Place::palette("Export recording", "export"),
        shortcut: None,
        enabled: &[],
        form: &[P::req("out", K::Path)],
    },
    Command {
        id: "model.refresh",
        label: "Refresh the open PBIX file's or PBIP project's import tables with bicraft (Power Query evaluator, explicitly allowed connectors such as Databricks): into the PBIX's DataModel, or the project's own data snapshot",
        params: "{tables?: [string] (default: every table whose Include in report refresh is on; a \
                 table left out, excludeFromModelRefresh, is listed in `skipped`), schema?: bool (default \
                 false: data only, the rows loaded into the columns the model has; true: schema and data, \
                 each table's columns first follow its query's, as model.refresh_schema does, then the rows \
                 load; the result's `schema` lists the column changes), allow_connectors?: [\"databricks\" | \"snowflake\" | \"sqlserver\" | \"synapse\" | \"postgresql\" | \"mysql\" | \"mariadb\" | \"vertica\" | \"datavirtuality\" | \"db2\" | \"informix\" | \"saphana\" | \"clickhouse\" | \"kusto\" | \"analysisservices\" | \"atscale\" | \"azurestorage\" | \"cosmosdb\" | \"resourcegraph\" | \"costmanagement\" | \"activedirectory\" | \"amazons3\" | \"amazonathena\" | \"deltasharing\" | \"fhir\" | \"exasol\" | \"netezza\" | \"oracle\" | \"bigquery\" | \"salesforce\" | \"starburst\" | \"opensearch\" | \"elasticsearch\" | \"spark\" | \"impala\" | \"hivellap\" | \"azurehivellap\" | \"web\" | \"odata\" | \"sharepoint\" | \"hdfs\" | \"googlesheets\" | \"googleanalytics\" | \"smartsheet\" | \"sdmx\"] (default none: a \
                 query that reads an external source fails, as before), external_links?: bool (Databricks: \
                 results over 25 MB come through the workspace's cloud storage, by links that hold a few minutes, \
                 fetched without the token; false: network only to the workspace host the query names, larger \
                 results fail; default the workspace's own setting, source.credentials {external_links}, else true \
                 on this computer and false in server mode), data_root?: \
                 string (the folder file functions may read, kept for the session), force?: bool (PBIX, default false: refused while the model has unsaved edits; true: \
                 the file's saved model is refreshed and the edits stay unsaved), backup?: bool (PBIX, \
                 default false: true keeps the previous file as <name>.bak), utc_offset_minutes?: int \
                 (local time minus UTC, -1080 to 1080, default the process's local clock, as in \
                 dax.evaluate: what DateTime.LocalNow() adds to the refresh time and what NOW()/TODAY() \
                 in calculated tables and columns add to UTCNOW()/UTCTODAY()), full?: bool (default false: an \
                 import table whose query, the queries and parameters it references, the refresh's \
                 options and every local file or folder it read (size and modification time) are the \
                 same as at the last refresh keeps its rows, listed in `reused`; a query that reads a \
                 connector or the clock always runs; true: every query runs again), apply_refresh_policy?: bool \
                 (default: a table's incremental refresh policy is applied once an earlier refresh applied it; true: \
                 applied, as the Power BI service does: the table's partitions become the policy's periods \
                 (2026, 2027Q1, 2027Q204, 2027Q20415), those of the refresh period are read, all or those whose \
                 detect-changes value moved, the archive is read once and kept, periods out of it go; false: \
                 no partition changes, all are read), effective_date?: yyyy-MM-dd (the policy's current date, \
                 default the refresh's local date), partitions?: [names] (with one table in `tables`: \
                 these ranges of its policy are read again whole, the others kept), hold?: bool (default false; a project or a PBIX: \
                 the rows of tables it has none of are held in memory, where questions read them at once, and file.save writes them)}. \
                 A model in no file always holds the rows of its databases so (`held: true`), and a save writes them. A table read by a policy \
                 has `policy: {effective_date, partitions: [{name, start, end, granularity, rows, \
                 refreshed_at, read: [[start, end]]}], removed}` in its `tables` entry; one with the latest data in real \
                 time has the rows after its periods in a last partition, read at each refresh. \
                 `policy_not_applied` lists the tables whose policy was left aside. On a PBIX the new rows are \
                 written into its DataModel as Power BI Desktop's Refresh writes them (VertiPaq storage, \
                 partitions Ready with the refresh time): every import and calculated table, or the \
                 `tables` named plus the calculated tables and columns that read them (a table whose \
                 calculated columns read them keeps its stored rows and gets those columns recomputed, \
                 origin `stored`); the other tables keep their storage byte for byte. Nothing is written \
                 unless every table loads; the file is written to a temporary sibling, reopened with \
                 bicraft's reader, then replaced atomically; the rows are reserved against the memory \
                 limit (BICRAFT_MEMORY_LIMIT) as they load. A PBIX returns {path, format: pbix, \
                 refreshed_at, tables: [{table, origin (m|dax|stored), rows, columns, partitions, ms}], \
                 kept, reused (tables whose storage was kept, their sources unchanged since this \
                 session's last refresh of the file), written (false: every table was reused, the \
                 file is left as it was), skipped, \
                 stale: [{table, column, reason}], connectors, statements, bytes, \
                 previous_bytes, backup, verified, phases_ms: {load, encode, write_verify}, elapsed_ms, \
                 warnings}. On a PBIP project: M partitions run in bicraft's Power Query evaluator (column selections, simple \
                 row filters and row limits fold into the source query; DateTimeZone.UtcNow() is the \
                 refresh time), then calculated tables and columns in its DAX evaluator. A Snowflake or \
                 Databricks token source.credentials keeps for the query's host is used first; else the \
                 Databricks token is read from the environment variable BICRAFT_DATABRICKS_TOKEN (the CLI asks for \
                 it, masked, when unset), the Snowflake programmatic access token from \
                 BICRAFT_SNOWFLAKE_TOKEN or the file BICRAFT_SNOWFLAKE_TOKEN_FILE names (the CLI also asks), \
                 when the first request is made; a token is never written, logged or \
                 returned. SQL Server credentials come from source.credentials (this session, in memory) or \
                 BICRAFT_SQLSERVER_USER / BICRAFT_SQLSERVER_PASSWORD, read when a connection opens, never \
                 written, logged or returned. PostgreSQL credentials likewise come from \
                 source.credentials {kind: postgresql} or BICRAFT_POSTGRESQL_USER / BICRAFT_POSTGRESQL_PASSWORD. MySQL credentials from \
                 source.credentials {kind: mysql} or BICRAFT_MYSQL_USER / BICRAFT_MYSQL_PASSWORD. MariaDB credentials from \
                 source.credentials {kind: mariadb} or BICRAFT_MARIADB_USER / BICRAFT_MARIADB_PASSWORD. Vertica credentials from \
                 source.credentials {kind: vertica} or BICRAFT_VERTICA_USER / BICRAFT_VERTICA_PASSWORD. Data Virtuality credentials from source.credentials {kind: datavirtuality} or BICRAFT_DATAVIRTUALITY_USER / BICRAFT_DATAVIRTUALITY_PASSWORD. Db2 credentials from \
                 source.credentials {kind: db2} or BICRAFT_DB2_USER / BICRAFT_DB2_PASSWORD. Informix credentials from \
                 source.credentials {kind: informix} or BICRAFT_INFORMIX_USER / BICRAFT_INFORMIX_PASSWORD. SAP HANA credentials from \
                 source.credentials {kind: saphana} or BICRAFT_SAPHANA_USER / BICRAFT_SAPHANA_PASSWORD. ClickHouse credentials from \
                 source.credentials {kind: clickhouse} or BICRAFT_CLICKHOUSE_USER / BICRAFT_CLICKHOUSE_PASSWORD. Azure Data Explorer \
                 tokens from source.sign_in or source.credentials {kind: kusto}, else BICRAFT_KUSTO_TOKEN. Azure Storage \
                 credentials from source.credentials or source.sign_in {kind: azurestorage}, else BICRAFT_AZURE_STORAGE_KEY or \
                 BICRAFT_AZURE_STORAGE_TOKEN. Azure Cosmos DB keys from source.credentials {kind: cosmosdb}, else \
                 BICRAFT_COSMOSDB_KEY. Azure Resource Graph tokens from source.sign_in or source.credentials {kind: \
                 resourcegraph}, else BICRAFT_RESOURCE_GRAPH_TOKEN. Active Directory credentials from source.credentials \
                 {kind: activedirectory} or BICRAFT_ACTIVEDIRECTORY_USER / BICRAFT_ACTIVEDIRECTORY_PASSWORD. Amazon S3 access keys from source.credentials \
                 {kind: amazons3}, else BICRAFT_AMAZON_S3_ACCESS_KEY_ID / BICRAFT_AMAZON_S3_SECRET_ACCESS_KEY. Amazon Athena access keys from \
                 source.credentials {kind: amazonathena}, else BICRAFT_AMAZON_ATHENA_ACCESS_KEY_ID / \
                 BICRAFT_AMAZON_ATHENA_SECRET_ACCESS_KEY, else the DSN's. Delta Sharing bearer tokens from source.credentials {kind: deltasharing}, else BICRAFT_DELTA_SHARING_TOKEN or the profile file BICRAFT_DELTA_SHARING_PROFILE. FHIR organizational account tokens from source.credentials {kind: fhir}, else anonymous access. Exasol credentials from \
                 source.credentials {kind: exasol} or BICRAFT_EXASOL_USER / BICRAFT_EXASOL_PASSWORD. IBM Netezza \
                 credentials from source.credentials {kind: netezza} or BICRAFT_NETEZZA_USER / \
                 BICRAFT_NETEZZA_PASSWORD. Oracle credentials from \
                 source.credentials {kind: oracle} or BICRAFT_ORACLE_USER / BICRAFT_ORACLE_PASSWORD. The Google BigQuery \
                 token from source.credentials {kind: bigquery} or BICRAFT_BIGQUERY_TOKEN. The Google Sheets \
                 token from source.credentials {kind: googlesheets} or BICRAFT_GOOGLE_SHEETS_TOKEN. The Google Analytics token from source.credentials {kind: googleanalytics} or BICRAFT_GOOGLE_ANALYTICS_TOKEN. The Smartsheet token from source.credentials {kind: smartsheet} or BICRAFT_SMARTSHEET_TOKEN. Starburst credentials from \
                 source.credentials {kind: starburst} or BICRAFT_STARBURST_USER / BICRAFT_STARBURST_PASSWORD. OpenSearch \
                 credentials from source.credentials {kind: opensearch}, else BICRAFT_OPENSEARCH_*, else anonymous. Spark, \
                 Impala and Hive LLAP credentials from source.credentials {kind: spark | impala | hivellap | \
                 azurehivellap} or BICRAFT_SPARK_USER / _PASSWORD, BICRAFT_IMPALA_USER / _PASSWORD, \
                 BICRAFT_HIVELLAP_USER / _PASSWORD, BICRAFT_AZUREHIVELLAP_USER / _PASSWORD. Writes <Name>.SemanticModel/.pbi/bicraft-data.bin (bicraft's own format; \
                 .pbi/cache.abf is never written or copied) only when every import table loads; \
                 with `tables`, the other tables of the previous snapshot are kept. dax.evaluate, \
                 report.render and the viewer then show, for each table, the newest rows of that file and of \
                 the project's cache.abf, unless an explicit cache_abf is set. Returns {path, refreshed_at, \
                 bytes, tables: [{table, origin (m|dax), rows, columns, ms, statements: [{host, sql, rows, \
                 ms}], reused}], kept, reused (tables whose rows were read back from the previous \
                 snapshot, their sources unchanged), new_tables (tables loaded for the first time: not in \
                 the previous snapshot), written (false: every table in scope was reused \
                 and nothing is computed over them, the snapshot is left as it was), skipped, not_computed: [{table, column, reason}], connectors, elapsed_ms, \
                 warnings, \
                 source_relationships?: {added, removed, updated: [{before, after}], passed: [{table, \
                 to_table?, reason}]} (with model.set {relationship_import: true} and new tables, or \
                 {relationship_refresh: true} and relationships imported before: the sources' foreign keys \
                 applied in the same undo step, the imported ones recorded in the snapshot)}. A project's \
                 import tables load in parallel, at most model.set {parallel_loading} at once (one at a \
                 time while a Databricks or Snowflake connector logs its statements); the results and \
                 errors keep the model's table order",
        run: crate::refresh::model_refresh,
        server: ServerPolicy::network(&[PathParam::clearable("data_root")]),
        replay: Replay::Copy,
        place: Place::ribbon(Tab::Home, "Queries", "Refresh", "reload"),
        shortcut: Some("F5"),
        enabled: &[Need::Refreshable],
        form: &[
            P::opt("tables", K::List),
            P::flag("schema", false),
            P::opt("allow_connectors", K::List),
            P::opt("external_links", K::Bool),
            P::opt("data_root", K::Path),
            P::flag("force", false),
            P::flag("backup", false),
            P::opt("utc_offset_minutes", K::Integer),
            P::flag("full", false),
            P::opt("apply_refresh_policy", K::Bool),
            P::opt("effective_date", K::Text),
            P::opt("partitions", K::List),
            P::flag("hold", false),
        ],
    },
    Command {
        id: "model.refresh_schema",
        label: "Refresh schema only: each Power Query table's columns and types follow its query, no rows loaded",
        params: "{tables?: [string] (default: every table whose Include in report refresh is on), \
                 data_root?: string, allow_connectors?: [string] (as model.refresh)}: each query is read \
                 for its columns only (Table.Schema of Table.FirstN(query, 0), a row limit a source \
                 folds); a data column the query gives is added (text when the query gives no type), \
                 one it no longer gives is removed (refused while a relationship uses it), a typed \
                 column whose type changed takes the new type; calculated columns, measures and the \
                 columns' other properties stay. Nothing changes unless every query gives its columns. \
                 One edit.undo step; no rows are loaded (a table whose columns changed gets its rows at \
                 the next model.refresh; on a PBIX, file.save reads the new columns' values from the \
                 queries). Calculated tables are skipped. Returns {tables: [{table, added, removed, \
                 retyped: [{column, from, to}]}], unchanged, skipped: [{table, reason}], rows_loaded: \
                 false, warnings}",
        run: crate::refresh_scope::model_refresh_schema,
        server: ServerPolicy::network(&[PathParam::clearable("data_root")]),
        replay: Replay::Copy,
        place: Place::ribbon(Tab::Home, "Queries", "Refresh schema", "column"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[
            P::opt("tables", K::List),
            P::opt("data_root", K::Path),
            P::opt("allow_connectors", K::List),
        ],
    },
    Command {
        id: "model.data_state",
        label: "Kept data: when the open project's tables were read from their sources, and what makes them stale",
        params: "{}: what the open PBIP project keeps from its last model.refresh (.pbi/bicraft-data.bin). Returns \
                 {from: \"bicraft-data\" | \"cache.abf\" (Desktop's data is newer, or a cache_abf is set) | null, path, \
                 read_at (ISO-8601 UTC), bytes, git: ignored | not_ignored | tracked | null (whether git would take the \
                 file), tables: [{table, state, read_at, connectors}], stale: [table], missing: [table], connectors: the \
                 allow_connectors a refresh needs, files: whether it needs a data_root too (none is set and a table \
                 reads local files), sources: [{kind, source}]}. state: kept | older (its rows are shown from \
                 .pbi/cache.abf though its query, a parameter or its columns changed since, and its query cannot run \
                 here: refresh) | query_changed (its query, a \
                 parameter, a source option such as a role, or its columns changed since: its rows are not shown) | \
                 other_sign_in (its rows were read under another user name than this session's for the same source) | \
                 not_kept (a table over a database, the web, or local files without a data_root, that no refresh \
                 loaded) | unknown (a file written before \
                 0.15). With a data_root, a query over local files is listed once a refresh kept it. Under model roles (server mode) only \
                 read_at. Read-only",
        run: |s, p| crate::kept_data::model_data_state(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Kept data", "info"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[],
    },
    Command {
        id: "model.forget_data",
        label: "Remove the rows the open project keeps from its last refresh, or this user's cache of loaded tables",
        params: "{project?: bool (default true, false with cache: true): removes the open PBIP project's \
                 .pbi/bicraft-data.bin; its tables over a database or the web have no rows until the next \
                 model.refresh, cache?: bool (default false): empties this user's folder of tables kept between \
                 sessions (BICRAFT_TABLE_CACHE; refused in server mode, which keeps none)}. Desktop's .pbi/cache.abf \
                 is never touched. Not undone by edit.undo. Returns {project?: {removed, path, bytes}, cache?: \
                 {folder, files, bytes}}",
        run: crate::kept_data::model_forget_data,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::palette("Remove the kept data", "delete"),
        shortcut: None,
        enabled: &[Need::Model],
        form: &[P::flag("project", true), P::flag("cache", false)],
    },
    Command {
        id: "edit.undo",
        label: "Undo the last edits (model and report; files written by saves stay)",
        params: "{steps? (default 1), anyone?: bool}: returns {undone: [{label, commands, at_ms}], can_undo, \
                 can_redo, dirty, report_dirty, warnings?: the tables back without their rows, which could not be \
                 kept}; fails when there is nothing to undo. An atomic batch is one \
                 step; file.open and model.new clear the history. Where several editors share the session \
                 (bicraft-cli serve), it takes back the caller's own last steps and leaves what the others \
                 did since, or fails, changing nothing, when they changed or use the same thing; `anyone`: \
                 the last steps whoever made them",
        run: crate::history::edit_undo,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::title_row("Undo", "undo"),
        shortcut: Some("Ctrl+Z"),
        enabled: &[Need::Undo],
        form: &[P::opt("steps", K::Integer), P::opt("anyone", K::Bool)],
    },
    Command {
        id: "edit.redo",
        label: "Redo edits undone by edit.undo",
        params: "{steps? (default 1), anyone?: bool}: returns {redone: [...], can_undo, can_redo, dirty, \
                 report_dirty}; any new edit clears what its author can redo. The caller's own steps, or \
                 with `anyone` those of every editor of the session, as edit.undo",
        run: crate::history::edit_redo,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::title_row("Redo", "redo"),
        shortcut: Some("Ctrl+Y"),
        enabled: &[Need::Redo],
        form: &[P::opt("steps", K::Integer), P::opt("anyone", K::Bool)],
    },
    Command {
        id: "edit.history",
        label: "List the undo and redo steps",
        params: "{anyone?: bool}: returns {undo: [{label, commands, at_ms}] (next to undo first), redo: \
                 [...] (next to redo first): the caller's own steps, or with `anyone` those of every \
                 editor of the session, each with `yours`; can_undo, can_redo, bytes (estimated snapshot memory), limits: \
                 {max_steps, max_bytes}}",
        run: |s, p| crate::history::edit_history(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::title_row("History", "list"),
        shortcut: None,
        enabled: &[],
        form: &[P::opt("anyone", K::Bool)],
    },
    Command {
        id: "macro.record",
        label: "Record a macro: note every edit made from now on, to play them again on another report",
        params: "{}: until macro.stop, the commands the caller runs (by a button, the CLI or an agent) that a \
                 macro may hold are noted with their parameters: edits of the report, and of the model's \
                 measures, columns, hierarchies and calculation groups. What edit.undo takes back leaves the \
                 recording. Nothing of the open file changes (docs/macros.md)",
        run: crate::macros::record,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::ribbon(Tab::View, "Macros", "Record macro", "record"),
        shortcut: None,
        enabled: &[],
        form: &[],
    },
    Command {
        id: "macro.stop",
        label: "Stop recording and give the macro, kept under a name when one is given",
        params: "{name?: string (keep it under this name), replace?: bool (over the user's macro of that name)}: \
                 the recording made fit for other reports: a visual becomes the selected one, the same change of \
                 several visuals of a type becomes each of them on the page shown, several tables become each \
                 table whose name matches, a table, a column or a measure becomes a question answered by default \
                 with what was recorded. Returns {name, macro (the file), steps: [{step, command, sentence, \
                 details, target, targets (those it can take)}], ask: [{id, kind, default, fits, problem?}], \
                 left_out: [{command, why}], saved, file}. Without a name nothing is kept: pass `macro` to \
                 macro.save, macro.edit, macro.check or macro.run",
        run: crate::macros::stop,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::ribbon(Tab::View, "Macros", "Stop recording", "stop"),
        shortcut: None,
        enabled: &[],
        form: &[P::opt("name", K::Text), P::flag("replace", false)],
    },
    Command {
        id: "macro.list",
        label: "List the user's macros and those given with BIcraft",
        params: "{}: returns {macros: [{name, description, steps, asks, given (comes with BIcraft), file}], \
                 unread: [{file, error}], folder (one JSON file each; on a server the workspace's `macros` \
                 folder), recording: null | {steps, left_out}}",
        run: crate::macros::list,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::ribbon(Tab::View, "Macros", "Macros", "play"),
        shortcut: None,
        enabled: &[],
        form: &[],
    },
    Command {
        id: "macro.get",
        label: "Read a macro: its steps in sentences, what each is run on, its questions",
        params: "{name: string | macro: object}: returns what macro.stop returns; `fits` says whether the open \
                 model has what a question recorded",
        run: crate::macros::get,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::pane("Macros window", "Show macro", "list"),
        shortcut: None,
        enabled: &[],
        form: &[P::opt("name", K::Text), P::opt("macro", K::Json)],
    },
    Command {
        id: "macro.check",
        label: "Say what a macro would change in the open report, and which steps do not apply",
        params: "{name | macro, page?, visuals?, values?, without?}: as macro.run, played on a copy. Returns \
                 {applies, problem, questions: [{id, problem}], steps: [{step, sentence, on: [what it was run on], \
                 count, ok, error?, note?}], changes: [{change, object, id, label}] (the first 200), \
                 change_count, summary}; the open file is not touched",
        run: crate::macros::check,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::pane("Macros window", "Preview macro", "search"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::opt("name", K::Text),
            P::opt("macro", K::Json),
            P::opt("page", K::Name(Obj::Page)),
            P::opt("visuals", K::List),
            P::opt("values", K::Json),
            P::opt("without", K::List),
        ],
    },
    Command {
        id: "macro.run",
        label: "Play a macro on the open report, in one undo step, all or nothing",
        params: "{name: string | macro: object, page?: string (the page shown; default the active one), \
                 visuals?: [string] (the visuals selected on it), values?: {question: answer} (a table's name, \
                 `Table[Column]`, `[Measure]`, a text, a number, a colour; default what was recorded), without?: \
                 [integer] (steps to leave out, from 1)}: when a step does not apply, the error says which and \
                 why, and nothing is changed; macro.check says it of every step. A macro holds only commands of \
                 a closed list (docs/macros.md): it reads and writes no file, opens no connection, refreshes \
                 nothing and changes no role. Returns {name, ran, steps: [{step, sentence, on, count}]}",
        run: crate::macros::run,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Exact,
        place: Place::pane("Macros window", "Run macro", "play"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::opt("name", K::Text),
            P::opt("macro", K::Json),
            P::opt("page", K::Name(Obj::Page)),
            P::opt("visuals", K::List),
            P::opt("values", K::Json),
            P::opt("without", K::List),
        ],
    },
    Command {
        id: "macro.save",
        label: "Keep a macro: one just recorded, or a macro file somebody sent",
        params: "{macro: object | path: string (a macro's JSON file), name?: string (another name), replace?: \
                 bool}: the macro is checked whole before it is kept in the user's folder (macro.list gives it). \
                 Returns what macro.get returns, and `file`",
        run: crate::macros::save,
        server: ServerPolicy::paths(&[PathParam::clearable("path")]),
        replay: Replay::Skip,
        place: Place::pane("Macros window", "Add a macro file", "import"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::opt("macro", K::Json),
            P::opt("path", K::Path),
            P::opt("name", K::Text),
            P::flag("replace", false),
        ],
    },
    Command {
        id: "macro.edit",
        label: "Change a macro: what a step is run on, its place, a question, the name",
        params: "{name: string | macro: object (changed and returned, not kept), step?: integer (from 1) with \
                 target?: object|null (one of its `targets`, a table's or a column's `name` may be a pattern \
                 with * and ?; null: what was recorded), set?: {parameter: value | null} (other \
                 values for its parameters, as `values` lists them; null leaves one out), move_to?: integer \
                 or remove?: bool; question?: string \
                 (its id) with label?, default? or fixed?: bool (ask it no more: what was recorded); new_name?, \
                 description?}: the macro is checked whole before it is kept. Returns what macro.get returns",
        run: crate::macros::edit,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::pane("Macros window", "Edit macro", "edit"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::opt("name", K::Text),
            P::opt("macro", K::Json),
            P::opt("step", K::Integer),
            P::opt("target", K::Json),
            P::opt("set", K::Json),
            P::opt("move_to", K::Integer),
            P::opt("remove", K::Bool),
            P::opt("question", K::Text),
            P::opt("label", K::Text),
            P::opt("default", K::Json),
            P::opt("fixed", K::Bool),
            P::opt("new_name", K::Text),
            P::opt("description", K::Text),
        ],
    },
    Command {
        id: "macro.remove",
        label: "Delete one of the user's macros",
        params: "{name: string}: deletes its file; those given with BIcraft stay",
        run: crate::macros::remove,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Skip,
        place: Place::pane("Macros window", "Delete macro", "delete"),
        shortcut: None,
        enabled: &[],
        form: &[P::req("name", K::Text)],
    },
    Command {
        id: "project.test",
        label: "Run a project's CI quality gates: DAX assertions over its data, model rules (validation, BPA, naming, required properties, forbidden functions), report rules (report.validate, visuals per page, alt text, page size, theme, navigation, contrast, composition) from a declarative test file",
        params: "{path?: string (a .pbip, project folder, .pbix, .pbit or model.bim, opened in a private \
                 session: the open file is left alone; default the open file), tests?: string | object (a \
                 test file, or inline tests; default bicraft.tests.yaml / .yml / .json next to the \
                 project), format?: json|text|junit|sarif or a list of them (default json; one other \
                 format adds `output`, the rendered text; a list adds `outputs: {format: text}`), fail_on?: error|warning (default error), base_dir?: string (paths in \
                 results and SARIF are relative to it; default the project folder)}: returns {passed, \
                 exit_code (0 passed, 1 a failed or errored test reaches fail_on), fail_on, summary: \
                 {tests, passed, failed, errors, skipped, warnings}, suites: [{name, tests: [{id, name, \
                 kind, status: passed|failed|error|skipped, severity, gates, message, findings: [{level, \
                 message, location?: {path, line}}], elapsed_ms, details?}]}], notes}. DAX assertions use \
                 bicraft's own evaluator; without loaded data they are skipped (require_data: true fails \
                 them). An unreadable or invalid test file is an error. Test-file format: docs/agents/ci-tests.md",
        run: crate::citest::project_test,
        server: ServerPolicy::paths(&[
            PathParam::delegated("path"),
            PathParam::many("tests"),
            PathParam::clearable("base_dir"),
        ])
        .read_only(),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::Analyze, "Tests", "Run tests", "check"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::opt("path", K::Path),
            P::opt("tests", K::Paths),
            P::opt("format", K::Json),
            P::opt("fail_on", K::Enum(&["error", "warning"])),
            P::opt("base_dir", K::Path),
        ],
    },
    Command {
        id: "about.licenses",
        label: "BIcraft's licence and the third-party notices compiled into the binary",
        params: "{}: returns {license, third_party_notices (THIRD_PARTY_NOTICES.md), files: [{name, \
                 text}] (each licence file it refers to)}; needs no open file",
        run: |s, p| crate::about::about_licenses(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::File, "About", "Licences", "info"),
        shortcut: None,
        enabled: &[],
        form: &[],
    },
    Command {
        id: "about.diagnostics",
        label: "What to paste in a bug report: BIcraft's version and build, the system it runs on and what is open (never a path or a name)",
        params: "{}: returns {product, version, build: debug|release, os, arch, family, session: \
                 {kind, format, model, report, tables, pages, unsaved}, text (the same as lines to \
                 copy)}; needs no open file. The app copies `text` with its own lines (the shell, \
                 the UI language and theme)",
        run: |s, p| crate::about::about_diagnostics(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::ribbon(Tab::File, "About", "Copy diagnostics", "copy"),
        shortcut: None,
        enabled: &[],
        form: &[],
    },
    Command {
        id: "recovery.list",
        label: "Unsaved edits that auto-recovery kept: this session's journal and those left by other sessions",
        params: "{all?: bool}: returns {enabled, journaled, edits, copy, error, offers: [{id, path, label, \
                 edits, copy, at_ms, created_ms, base: \"same\"|\"changed\"|\"missing\"|\"untitled\", recoverable, why, \
                 data_root, cache_abf, data_missing, stopped: {command, error} | null, \
                 instance: {pid, started_ms, alive: false} | null}], held: [{id, \
                 path, label, base, held: {pid, started_ms, alive: true, this_instance}, recoverable: false, why}]}: \
                 the journals of the open file left by a crash, a closed view or a file opened over unsaved \
                 edits (with `all`, every file's, of the same user). `base` compares the file with what it \
                 was when the edits started; a changed file is recoverable only from a recovery copy. \
                 `data_root` and `cache_abf` are where the edits read their tables' data from; \
                 `data_missing` names those gone (a recovered session cannot get them back). `held` lists the \
                 journals a running session holds, with that instance (process id and start time). \
                 `stopped` is the edit a recovery was refused: `edits` counts that one and those after it. \
                 `enabled` is false when the host keeps no journal (docs/recovery.md)",
        run: |s, p| crate::recovery::recovery_list(s, p),
        server: ServerPolicy::ALLOWED.read_only(),
        replay: Replay::Skip,
        place: Place::palette("Recoverable edits", "list"),
        shortcut: None,
        enabled: &[],
        form: &[P::opt("all", K::Bool)],
    },
    Command {
        id: "recovery.apply",
        label: "Recover unsaved edits: replay a journal of the open file through the normal commands",
        params: "{id?: string (from recovery.list; default: the newest recoverable one), skip?: bool}: the open \
                 file must have no unsaved edits. A recovery copy, when the journal has one, replaces the model and \
                 report first; then each journaled command runs again (each its own undo step), stopping at \
                 the first failure. Returns {id, applied, total, complete, failed: {index, command, error} \
                 | null, copy, base, view: {applied, errors}, data: {restored, kept, errors}}; the journal's \
                 view settings (visual text language, captions' culture, as-of date, page) are put back after \
                 the edits, and its data sources (data_root, cache_abf) where the session has none of its \
                 own (`kept`: the session's stay; a folder or file gone is an error). A model never \
                 saved (`base: \"untitled\"` in recovery.list {all}) is recovered by `id` in any session \
                 without unsaved edits: a new model, its recovery copy, then its lines. The journal is \
                 removed once all of it applied: the recovered edits are journaled again in this session's \
                 own. After a failure it is `kept`, and goes on from the edit refused, in the same session or \
                 once the file is saved; `skip` leaves that edit out",
        run: crate::recovery::recovery_apply,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Base,
        place: Place::palette("Recover unsaved edits", "reload"),
        shortcut: None,
        enabled: &[Need::File],
        form: &[P::opt("id", K::Text), P::opt("skip", K::Bool)],
    },
    Command {
        id: "recovery.discard",
        label: "Discard edits auto-recovery kept: a journal, those of the open file, or all of them",
        params: "{id?: string, all?: bool, current?: bool}: removes journal `id`, else those left for the \
                 open file, or with `all` every journal of the same user (journals of running sessions \
                 stay). `current` also drops this session's own journal (the user closes without saving). \
                 Returns {discarded, offers}",
        run: crate::recovery::recovery_discard,
        server: ServerPolicy::ALLOWED,
        replay: Replay::Base,
        place: Place::palette("Discard recoverable edits", "delete"),
        shortcut: None,
        enabled: &[],
        form: &[
            P::opt("id", K::Text),
            P::opt("all", K::Bool),
            P::opt("current", K::Bool),
        ],
    },
];

pub(crate) fn file_open(s: &mut Session, params: &Value) -> Result<Value, String> {
    let e = match open_file(s, params) {
        Err(e) => e,
        done => return done,
    };
    match params.get("path").and_then(Value::as_str) {
        // a server's caller is told of no other file of its folder
        Some(p) if s.server_config().is_none() || Path::new(p).exists() => {
            Err(crate::file_advice::advised(Path::new(p), e))
        }
        _ => Err(e),
    }
}

fn open_file(s: &mut Session, params: &Value) -> Result<Value, String> {
    allow(params, &["path", "data_root", "cache_abf"])?;
    let data_root = crate::datasrc::data_root_param(params)?.flatten();
    let cache_abf = crate::cache_abf::param(params)?.flatten();
    let mut path = PathBuf::from(str_param(params, "path")?);
    // a save another process could not finish, and what became of it: before anything looks at the
    // folder, which would finish it without a word
    let mut finished = if path.is_dir() {
        bicraft_pbip::finish_interrupted_save(&path).map_err(|e| e.to_string())?
    } else {
        None
    };
    // a Common Data Model folder or a Dataflow's definition: its description (G103)
    if path.is_dir()
        && !bicraft_pbip::locate(&path).is_ok_and(|p| p.semantic_model.is_some() || p.report.is_some())
        && let Some(file) = crate::cdm::definition_in(&path)
    {
        if let Some(server) = s.server_config()
            && !server.contains(&file)
        {
            return Err("server mode: the folder's definition leaves the workspace root".into());
        }
        path = file;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    // VPAX, PBIDS, M, Power Query templates, Dataflows, CDM model.json: a new model (M11.36)
    if crate::readers::kind_of_path(&path).is_some() && !path.is_dir() {
        if cache_abf.is_some() {
            return Err("`cache_abf` applies to a PBIP project only".into());
        }
        return crate::readers::open(s, &path, data_root);
    }
    // the backup decompressed to read a PBIX model: the first query reads the data from it
    let mut backup = None;
    // under a memory budget (`docs/dev/memory-and-files.md`, "The backup under a limit"): the DataModel stays
    // in the file and is
    // decompressed as a stream to a temporary file, from which the model and the data are read
    let mut streamed = None;
    let spills = s.preview.spills();
    // the file as it is before it is read: a save made meanwhile is seen as a change
    let mut seen = None;
    let mut _reading = None;
    if matches!(ext.as_deref(), Some("pbix" | "pbit" | "bim")) && !path.is_dir() {
        bicraft_env::files::remove_left(&path);
        let kind = |path: PathBuf| match ext.as_deref() {
            Some("bim") => Source::Bim { path },
            _ => Source::Package {
                path,
                package: Package::default(),
            },
        };
        seen = crate::disk::Seen::now(&kind(path.clone()));
    }
    // an Excel workbook: its Power Pivot model, imported into a PBIX held in memory
    let mut imported = None;
    let (source, model, report) = match ext.as_deref() {
        Some(e) if crate::workbook_import::EXTENSIONS.contains(&e) => {
            let wb = crate::workbook_import::open(&path)?;
            imported = Some(wb.info);
            (
                Source::Package {
                    path,
                    package: wb.package,
                },
                Ok(wb.model),
                Ok(Some(wb.report)),
            )
        }
        Some("pbix" | "pbit") => {
            let mut package = match spills {
                true => Package::open_deferring(
                    &path,
                    &crate::sandbox::package_limits(),
                    &[bicraft_pbix::DATA_MODEL],
                ),
                false => Package::open_deferring_large(
                    &path,
                    &crate::sandbox::package_limits(),
                    bicraft_pbix::DATA_MODEL,
                    crate::preview::left_in_file_from(),
                ),
            }
            .map_err(|e| format!("{}: {e}", path.display()))?;
            bicraft_env::timings::mark("file.open: package read");
            crate::sandbox::check_package(&package)?;
            let spilled = match package.get(bicraft_pbix::DATA_MODEL) {
                Some(part)
                    if spills
                        && part.is_deferred()
                        && crate::preview::may_hold(part)
                        && package.get(bicraft_pbix::DATA_MODEL_SCHEMA).is_none() =>
                {
                    let mut open = || {
                        part.reader()
                            .map(|r| Box::new(r) as Box<dyn std::io::Read + Send + '_>)
                            .map_err(|e| e.to_string())
                    };
                    crate::preview::open_streamed(&mut open).ok()
                }
                // a large DataModel stays compressed, and what is read from it is decompressed
                Some(part)
                    if (!spills || !crate::preview::may_hold(part))
                        && package.get(bicraft_pbix::DATA_MODEL_SCHEMA).is_none() =>
                {
                    crate::preview::open_ranged(part, Some(&s.kept_home()))
                }
                _ => None,
            };
            // left in the file but not read from there: read whole, as a smaller one
            if spilled.is_none()
                && !spills
                && let Some(part) = package
                    .get(bicraft_pbix::DATA_MODEL)
                    .filter(|p| p.is_deferred() && crate::preview::may_hold(p))
            {
                let bytes = part
                    .bytes()
                    .map_err(|e| format!("{}: {e}", path.display()))?
                    .into_owned();
                package.put(bicraft_pbix::DATA_MODEL, bytes, true);
            }
            let model = match spilled {
                Some((store, sqlitedb)) => {
                    let m = bicraft_pbix::model_from_sqlitedb(&sqlitedb, store.compatibility_level)
                        .map_err(|e| e.to_string());
                    if m.is_ok() {
                        streamed = Some(store);
                    }
                    m
                }
                // a small part, or one not read this way: the usual reader (and its errors)
                None => bicraft_pbix::read_model_keeping(&package, &bicraft_pbix::DataModelLimits::default())
                    .map(|(model, abf)| {
                        backup = abf;
                        model
                    })
                    .map_err(|e| e.to_string()),
            };
            bicraft_env::timings::mark("file.open: model read");
            let report = crate::turn::read_package(&package)
                .map(Some)
                .map_err(|e| e.to_string());
            if let (Some(store), Ok(model), Ok(Some(report))) = (&streamed, &model, &report) {
                crate::preview::read_first_page_ahead(store, model, report);
            }
            (Source::Package { path, package }, model, report)
        }
        Some("bim") => {
            crate::sandbox::check_bim(&path)?;
            let model = bicraft_pbip::read_bim(&path).map_err(|e| e.to_string())?;
            (Source::Bim { path }, Ok(model), Ok(None))
        }
        _ if path.is_dir() || ext.as_deref() == Some("pbip") => {
            // no save of another process in the middle of the reading, until the files beside the model and
            // the report are read too
            let reading = bicraft_pbip::locate_to_read(&path).map_err(|e| e.to_string())?;
            finished = reading.finished.clone().or(finished);
            let project = reading.project.clone();
            _reading = Some(reading);
            bicraft_env::pause::here("the project is found, to be read");
            if let Some(server) = s.server_config() {
                server.check_project(&project)?;
            }
            // what a refresh that was stopped left next to the data it was replacing
            if let Some(dir) = &project.semantic_model {
                let _ = bicraft_env::files::remove_left(&dir.join(".pbi").join(crate::SNAPSHOT_FILE));
            }
            let read = || {
                let model = bicraft_pbip::read_model(&project).map_err(|e| e.to_string());
                let report = crate::turn::read_project(&project)
                    .map(Some)
                    .map_err(|e| e.to_string());
                (model, report)
            };
            let source = Source::Project {
                path,
                project: project.clone(),
            };
            seen = crate::disk::Seen::now(&source);
            let (mut model, mut report) = read();
            // a program that waits for nobody (Git, Power BI Desktop), or whose turn is not seen here (another
            // container), was changing the files: read again, for the model and the report are of one save
            for _ in 0..3 {
                let now = crate::disk::Seen::now(&source);
                if let (Some(before), Some(now)) = (&seen, &now)
                    && before.same_files(now)
                {
                    break;
                }
                seen = now;
                bicraft_env::deadline::sleep(std::time::Duration::from_millis(100));
                (model, report) = read();
            }
            (source, model, report)
        }
        _ => {
            return Err(format!(
                "{}: expected a .pbix, .pbit, .pbip, model.bim, project folder, or an Excel workbook (.xlsx, .xlsm) with a Power Pivot data model (or .vpax, .pbids, .pq, .m, .pqt, model.json)",
                path.display()
            ));
        }
    };
    bicraft_env::timings::mark("file.open: model and report read");
    if cache_abf.is_some() {
        crate::cache_abf::require_project(Some(&source))?;
    }
    let (model, model_error) = match model {
        Ok(m) => (Some(m), None),
        Err(e) => (None, Some(e)),
    };
    // a thin report: its model is published in the Power BI service (docs/gaps.md G12)
    let model_error = match thin_package(Some(&source)) {
        Some(live) if model.is_none() => Some(thin_model_error(live.as_ref())),
        _ => model_error,
    };
    let (report, report_error) = match report {
        Ok(r) => (r, None),
        Err(e) => (None, Some(e)),
    };
    s.source = Some(source);
    if let Some(Source::Package { package, .. }) = s.source.as_ref()
        && let Some(part) = package.get(bicraft_pbix::DATA_MODEL)
    {
        if let Some(abf) = backup {
            s.preview.seed_backup(part, abf);
        } else if let Some(store) = streamed {
            s.preview.seed_store(part, store);
        }
    }
    s.model = model;
    crate::source_settings::forget_confirmation(s);
    s.model_error = model_error;
    s.dirty = false;
    s.report = report;
    s.report_error = report_error;
    s.report_dirty = false;
    bicraft_env::pause::here("the model and the report are read");
    s.diagram_layout = crate::diagram_layout::at_open(s);
    s.editor_settings = crate::editor_settings::at_open(s);
    crate::dax_queries::at_open(s);
    drop(_reading);
    s.data_root = data_root;
    s.cache_abf = cache_abf;
    s.vpax_statistics = None;
    s.disk = seen;
    s.import_notes = crate::disk::shown_note(s, finished.as_ref());
    crate::disk::note_tabs(s);
    crate::interact::cross::remember(s);
    let mut out = file_inspect(s, &Value::Null)?;
    let mut warnings = crate::disk::opened_with(s, finished.as_ref());
    warnings.extend(s.model.iter().flat_map(|m| m.unread.0.iter().cloned()));
    if let Some(o) = out.as_object_mut().filter(|_| !warnings.is_empty()) {
        o.insert("warnings".into(), json!(warnings));
    }
    // a template with parameters: Desktop asks for their values before it loads the data
    if ext.as_deref() == Some("pbit")
        && s.model.is_some()
        && let Ok(list) = crate::param_values::parameter_list(s, &json!({}))
        && let Some(list) = list
            .get("parameters")
            .and_then(Value::as_array)
            .filter(|l| !l.is_empty())
        && let Some(o) = out.as_object_mut()
    {
        o.insert("parameters".into(), json!(list));
        o.insert(
            "notes".into(),
            json!([format!(
                "the template has {} parameters: set their values with parameter.set before loading its data",
                list.len()
            )]),
        );
    }
    if let (Some(info), Some(o)) = (imported, out.as_object_mut()) {
        o.insert("imported".into(), info);
    }
    Ok(out)
}

/// When `source` is a thin report (a package without `DataModel` or `DataModelSchema`): its live
/// connection, `None` inside when its `Connections` part does not read.
pub(crate) fn thin_package(source: Option<&Source>) -> Option<Option<bicraft_pbix::LiveConnection>> {
    match source? {
        Source::Package { package, .. }
            if package.get(bicraft_pbix::DATA_MODEL).is_none()
                && package.get(bicraft_pbix::DATA_MODEL_SCHEMA).is_none() =>
        {
            Some(bicraft_pbix::live_connection(package))
        }
        _ => None,
    }
}

/// The model error of a thin report: where its model is, and that BIcraft does not open it, a
/// known limitation not pursued by the maintainers' decision (docs/gaps.md G12, 2026-11-24).
pub(crate) fn thin_model_error(live: Option<&bicraft_pbix::LiveConnection>) -> String {
    let via = match live {
        Some(c) => {
            let mut parts = Vec::new();
            if let Some(t) = &c.connection_type {
                parts.push(t.clone());
            }
            if let Some(d) = &c.data_source {
                parts.push(format!("to {d}"));
            }
            if let Some(m) = &c.catalog {
                parts.push(format!("model {m}"));
            }
            if parts.is_empty() {
                String::new()
            } else {
                format!(" ({})", parts.join(", "))
            }
        }
        None => " (its Connections part could not be read)".to_string(),
    };
    format!(
        "a thin report: its semantic model is not in the file but published in the Power BI service, \
         reached through a live connection{via}. BIcraft reads and edits the report; it does not sign in \
         to Power BI, so the published model is not opened, queried or refreshed. This is a known \
         limitation, not pursued by the maintainers' decision (docs/gaps.md G12)"
    )
}

pub(crate) fn source_path(source: &Source) -> &Path {
    match source {
        Source::Package { path, .. } | Source::Project { path, .. } | Source::Bim { path } => path,
    }
}

/// `session.revision`.
pub(crate) fn session_revision(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &[])?;
    Ok(json!({"revision": s.revision, "dirty": s.dirty, "report_dirty": s.report_dirty}))
}

pub(crate) fn file_inspect(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &[])?;
    let model = s
        .model
        .as_ref()
        .map(|m| json!({"name": m.name, "tables": m.tables.len()}));
    let report = s.report.as_ref().map(|r| {
        json!({
            "pages": r.pages.len(),
            "visuals": r.pages.iter().map(|p| p.visuals.len()).sum::<usize>(),
        })
    });
    let dirty = s.dirty || s.report_dirty;
    let Some(source) = s.source.as_ref() else {
        return match model {
            Some(model) => Ok(json!({
                "path": null,
                "details": {"type": "new", "note": "not saved yet: use project.new or file.save_as"},
                "model": model,
                "model_error": null,
                "report": report,
                "report_error": s.report_error,
                "dirty": dirty,
                "report_dirty": s.report_dirty,
            })),
            None => Err("no file is open (run file.open or model.new first)".into()),
        };
    };
    let mut ignored = Vec::new();
    let copilot = crate::copilot::summary(&crate::copilot::source_files(s, &mut ignored));
    let details = match source {
        Source::Package { package, .. } => {
            json!({"type": "package", "inventory": bicraft_pbix::inventory(package), "copilot": copilot})
        }
        Source::Project { project, .. } => json!({"type": "project", "project": project, "copilot": copilot}),
        Source::Bim { .. } => json!({"type": "model.bim"}),
    };
    Ok(json!({
        "path": source_path(source).display().to_string(),
        "details": details,
        "model": model,
        "model_error": s.model_error,
        "report": report,
        "report_error": s.report_error,
        "dirty": dirty,
        "report_dirty": s.report_dirty,
        "changed_on_disk": crate::disk::changed(s.disk.as_ref(), source),
        "data_root": s.data_root.as_ref().map(|r| r.display().to_string()),
        "cache_abf": s.cache_abf.as_ref().map(|p| p.display().to_string()),
        "live_connection": thin_package(Some(source)).flatten(),
    }))
}

pub(crate) fn model(s: &Session) -> Result<&bicraft_model::SemanticModel, String> {
    s.model.as_ref().ok_or_else(|| match &s.model_error {
        Some(e) => format!("the open file has no readable model: {e}"),
        None => "no model is open (run file.open or model.new first)".into(),
    })
}

pub(crate) fn model_summary(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["expressions"])?;
    let expressions = crate::params::opt_bool(p, "expressions")?.unwrap_or(false);
    let m = model(s)?;
    let column = |c: &bicraft_model::Column| {
        let mut v = json!({"name": c.name, "data_type": c.data_type, "calculated": c.expression.is_some()});
        if expressions && let Some(e) = &c.expression {
            v["expression"] = json!(e);
        }
        v
    };
    let measure = |x: &bicraft_model::Measure| {
        if expressions {
            json!({"name": x.name, "expression": x.expression})
        } else {
            json!(x.name)
        }
    };
    Ok(json!({
        "name": m.name,
        "compatibility_level": m.compatibility_level,
        "culture": m.culture,
        "tables": m.tables.iter().map(|t| json!({
            "name": t.name,
            "hidden": t.is_hidden,
            "columns": t.columns.iter().filter(|c| !c.is_row_number()).map(column).collect::<Vec<_>>(),
            "measures": t.measures.iter().map(measure).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "relationships": m.relationships,
        "roles": m.roles.iter().map(|r| json!({
            "name": r.name,
            "model_permission": r.model_permission,
            "row_filters": r.table_permissions.iter()
                .filter_map(|tp| tp.filter_expression.as_ref().map(|f| json!({"table": tp.table, "filter_expression": f})))
                .collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    }))
}

pub(crate) fn dax_validate(s: &Session, params: &Value) -> Result<Value, String> {
    allow(params, &["expression", "table", "kind"])?;
    let expression = str_param(params, "expression")?;
    let table = crate::params::opt_str(params, "table")?;
    let kind = match crate::params::opt_str(params, "kind")? {
        None => ExprKind::Expression,
        Some("measure") => ExprKind::Measure,
        Some("calculated_column") => ExprKind::CalculatedColumn,
        Some("calculated_table") => ExprKind::CalculatedTable,
        Some(other) => {
            return Err(format!(
                "unknown kind `{other}`: measure, calculated_column or calculated_table"
            ));
        }
    };
    let ctx = Context {
        model: s.model.as_ref(),
        table,
    };
    let v = bicraft_dax::validate_as(expression, &ctx, kind);
    Ok(json!({"valid": v.valid, "checked_against_model": s.model.is_some(), "diagnostics": v.diagnostics}))
}

/// The words of DAX expressions that are not functions (the formula bar's autocomplete).
const DAX_KEYWORDS: &[&str] = &["VAR", "RETURN", "IN", "NOT", "ASC", "DESC"];

/// The `category` of the model's user-defined functions in `dax.functions`.
const USER_DEFINED: &str = "User-defined";

/// `dax.functions`: the catalog with each signature as text.
/// The model's user-defined functions come after it.
pub(crate) fn dax_functions(s: &Session, params: &Value) -> Result<Value, String> {
    allow(params, &["query"])?;
    let query = crate::params::opt_str(params, "query")?.map(str::to_uppercase);
    let mut functions: Vec<Value> = bicraft_dax::all_functions()
        .iter()
        .filter(|f| query.as_deref().is_none_or(|q| f.name.contains(q)))
        .map(|f| {
            let params: Vec<Value> = f
                .params
                .iter()
                .map(|p| {
                    let mut v = json!({"name": p.name, "optional": p.optional, "repeating": p.repeating});
                    use bicraft_dax::types::ParamKind as K;
                    match p.kind {
                        K::ColumnRef | K::Dates => v["takes"] = json!("column"),
                        K::TableOrColumnRef | K::TableOrColumn => v["takes"] = json!("table_or_column"),
                        _ => {}
                    }
                    v
                })
                .collect();
            let (en, fr) = bicraft_dax::function_description(f.name).unwrap_or_default();
            json!({
                "name": f.name,
                "category": f.category,
                "signature": bicraft_dax::signature_text(f),
                "params": params,
                "deprecated": f.deprecated,
                "description": en,
                "description_fr": fr,
            })
        })
        .collect();
    let own = s.model.as_ref().and_then(|m| m.extra.get("functions"));
    for f in own.and_then(Value::as_array).into_iter().flatten() {
        let Some(name) = f.get("name").and_then(Value::as_str) else {
            continue;
        };
        if !query.as_deref().is_none_or(|q| name.to_uppercase().contains(q)) {
            continue;
        }
        let text = |k: &str| {
            f.get(k)
                .and_then(bicraft_dax::udf::expression_text)
                .unwrap_or_default()
        };
        let d = bicraft_daxlang::user_function(name, &text("expression"), &text("description"));
        let params: Vec<Value> = d
            .params
            .iter()
            .map(|(n, optional, repeating)| json!({"name": n, "optional": optional, "repeating": repeating}))
            .collect();
        functions.push(json!({
            "name": d.name,
            "category": USER_DEFINED,
            "signature": d.signature,
            "params": params,
            "deprecated": false,
            "description": d.description.0,
            "description_fr": d.description.1,
        }));
    }
    Ok(json!({"functions": functions, "keywords": DAX_KEYWORDS}))
}

/// One DAX object of the model, as `model.validate` reports it.
pub(crate) struct DaxObject<'m> {
    /// `measure`, `calculated column`, `calculated table` or `row filter`.
    pub label: &'static str,
    kind: ExprKind,
    pub table: &'m str,
    /// Object name (the role's name for a row filter).
    pub name: &'m str,
    pub expression: &'m str,
    /// Home table for binding (`None` for calculated tables).
    home: Option<&'m str>,
    id: ObjectRef,
}

pub(crate) fn dax_objects(m: &bicraft_model::SemanticModel) -> Vec<DaxObject<'_>> {
    let mut out = Vec::new();
    for t in &m.tables {
        for x in &t.measures {
            out.push(DaxObject {
                label: "measure",
                kind: ExprKind::Measure,
                table: &t.name,
                name: &x.name,
                expression: &x.expression,
                home: Some(&t.name),
                id: ObjectRef::Measure {
                    table: t.name.clone(),
                    name: x.name.clone(),
                },
            });
        }
        // what a measure or a table holds beside its own expression
        let own = |x: &'_ bicraft_model::Measure| ObjectRef::Measure {
            table: t.name.clone(),
            name: x.name.clone(),
        };
        for x in &t.measures {
            let at = |path: &str| {
                x.extra
                    .get(path.split('/').next()?)?
                    .pointer(path.get(path.find('/')?..)?)?
                    .as_str()
            };
            for (label, kind, path) in [
                (
                    "measure format string",
                    ExprKind::Measure,
                    "formatStringDefinition/expression",
                ),
                (
                    "detail rows",
                    ExprKind::CalculatedTable,
                    "detailRowsDefinition/expression",
                ),
                ("KPI target", ExprKind::Measure, "kpi/targetExpression"),
                ("KPI status", ExprKind::Measure, "kpi/statusExpression"),
                ("KPI trend", ExprKind::Measure, "kpi/trendExpression"),
            ] {
                if let Some(expression) = at(path) {
                    out.push(DaxObject {
                        label,
                        kind,
                        table: &t.name,
                        name: &x.name,
                        expression,
                        home: Some(&t.name),
                        id: own(x),
                    });
                }
            }
        }
        if let Some(expression) = t
            .extra
            .get("defaultDetailRowsDefinition")
            .and_then(|d| d.get("expression")?.as_str())
        {
            out.push(DaxObject {
                label: "detail rows",
                kind: ExprKind::CalculatedTable,
                table: &t.name,
                name: &t.name,
                expression,
                home: Some(&t.name),
                id: ObjectRef::Table { name: t.name.clone() },
            });
        }
        for c in &t.columns {
            let Some(expression) = c.expression.as_deref() else {
                continue;
            };
            out.push(DaxObject {
                label: "calculated column",
                kind: ExprKind::CalculatedColumn,
                table: &t.name,
                name: &c.name,
                expression,
                home: Some(&t.name),
                id: ObjectRef::Column {
                    table: t.name.clone(),
                    name: c.name.clone(),
                },
            });
        }
        if let Some(expression) = deps::calculated_table_expression(t) {
            out.push(DaxObject {
                label: "calculated table",
                kind: ExprKind::CalculatedTable,
                table: &t.name,
                name: &t.name,
                expression,
                home: None,
                id: ObjectRef::Table { name: t.name.clone() },
            });
        }
        // Calculation items (and their format strings), validated like measures of the group.
        let items = t
            .extra
            .get("calculationGroup")
            .and_then(|g| g.get("calculationItems"))
            .and_then(Value::as_array);
        for item in items.into_iter().flatten() {
            let name = item.get("name").and_then(Value::as_str).unwrap_or_default();
            let format = item
                .get("formatStringDefinition")
                .and_then(|f| f.get("expression"))
                .and_then(Value::as_str);
            let exprs = [
                ("calculation item", item.get("expression").and_then(Value::as_str)),
                ("calculation item format string", format),
            ];
            for (label, expression) in exprs {
                let Some(expression) = expression else {
                    continue;
                };
                out.push(DaxObject {
                    label,
                    kind: ExprKind::Measure,
                    table: &t.name,
                    name,
                    expression,
                    home: Some(&t.name),
                    id: ObjectRef::Table { name: t.name.clone() },
                });
            }
        }
    }
    for r in &m.roles {
        for tp in &r.table_permissions {
            let Some(expression) = tp.filter_expression.as_deref() else {
                continue;
            };
            out.push(DaxObject {
                label: "row filter",
                kind: ExprKind::RowFilter,
                table: &tp.table,
                name: &r.name,
                expression,
                home: Some(&tp.table),
                id: ObjectRef::RowFilter {
                    role: r.name.clone(),
                    table: tp.table.clone(),
                },
            });
        }
    }
    out
}

pub(crate) fn model_validate(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["values"])?;
    model_checked(s, opt_bool(p, "values")?.unwrap_or(false))
}

/// Every check of `model.validate`; with `values`, each measure is evaluated too.
pub(crate) fn model_checked(s: &Session, values: bool) -> Result<Value, String> {
    let mut out = model_validation(s)?;
    if !values {
        return Ok(out);
    }
    let alone = crate::visual_data::measures_alone(s);
    if s.is_cancelled() {
        return Err(crate::CANCELLED.to_string());
    }
    let failing: Vec<Value> = alone
        .failing
        .iter()
        .map(|(table, name, why)| {
            json!({"kind": "measure_fails", "table": table, "measure": name,
                   "message": format!("{} gives an error on its own: {why}", crate::edit::dax_measure(name))})
        })
        .collect();
    out["measures_evaluated"] = json!(alone.evaluated);
    out["measures_not_evaluated"] = json!(alone.unchecked);
    if !failing.is_empty() {
        let mut all = out["warnings"].as_array().cloned().unwrap_or_default();
        all.extend(failing);
        out["warnings"] = json!(all);
    }
    Ok(out)
}

/// `model.validate` on a shared borrow (also used by [`Session::snapshot`]).
pub(crate) fn model_validation(s: &Session) -> Result<Value, String> {
    let m = model(s)?;
    let graph = deps::dependencies(m);
    let cycles = deps::cycles_of(&graph);
    // Each object is in at most one cycle; keyed so the pass stays linear in big cycles.
    let mut cycle_diags: HashMap<ObjectRef, Vec<bicraft_dax::Diagnostic>> = HashMap::new();
    for (id, d) in deps::cycle_diagnostics_of(&graph) {
        cycle_diags.entry(id).or_default().push(d);
    }
    let mut results = Vec::new();
    let mut invalid = 0usize;
    let mut checked = 0usize;
    // some DAX names an object the model lacks
    let mut unknown = false;
    // One name index and type cache for the whole pass (linear in the model, gap G5).
    let mut validator = Validator::new(m);
    for o in dax_objects(m) {
        checked += 1;
        let v = validator.validate_as(o.expression, o.home, o.kind);
        let mut diagnostics = v.diagnostics;
        let mut valid = v.valid;
        if let Some(ds) = cycle_diags.remove(&o.id) {
            valid &= ds.is_empty();
            diagnostics.extend(ds);
        }
        if !valid {
            invalid += 1;
        }
        unknown |= diagnostics.iter().any(|d| d.code.starts_with("unknown-"));
        if !diagnostics.is_empty() {
            let mut entry = json!({"table": o.table, "kind": o.label, "name": o.name, "valid": valid,
                "diagnostics": diagnostics, "result_type": v.result_type});
            if o.kind == ExprKind::RowFilter {
                entry["role"] = json!(o.name);
            }
            results.push(entry);
        }
    }
    // user-defined functions: a definition that stopped validating after a model change (a
    // renamed column, a removed table) is listed like any other DAX object
    let functions = m.extra.get("functions").and_then(Value::as_array);
    for f in functions.into_iter().flatten() {
        let Some(name) = f.get("name").and_then(Value::as_str) else {
            continue;
        };
        let expression = f
            .get("expression")
            .and_then(bicraft_dax::udf::expression_text)
            .unwrap_or_default();
        checked += 1;
        let v = bicraft_dax::udf::validate_function(name, &expression, Some(m));
        if !v.valid {
            invalid += 1;
        }
        if !v.diagnostics.is_empty() {
            results.push(
                json!({"table": "", "kind": "function", "name": name, "valid": v.valid,
                "diagnostics": v.diagnostics, "result_type": v.result_type}),
            );
        }
    }
    let (m_checked, m_invalid, m_results) = crate::mquery::model_m_validation(m);
    let relationships = crate::relationship_set::relationship_problems(m);
    let references = crate::model_structure::problems(m);
    let broken = references
        .iter()
        .any(|p| p.get("severity") == Some(&json!("error")));
    let format_strings = minute_format_warnings(s.report.as_ref());
    let mut out = json!({
        "format_strings": format_strings,
        "valid": invalid == 0 && m_invalid == 0 && relationships.is_empty() && !broken,
        "relationships": {
            "valid": relationships.is_empty(),
            "checked_count": m.relationships.len(),
            "invalid": relationships,
        },
        "invalid_count": invalid,
        "checked_count": checked,
        "references": {"valid": !broken, "invalid": references},
        "objects_with_diagnostics": results,
        "cycles": cycles,
        "m": {
            "valid": m_invalid == 0,
            "checked_count": m_checked,
            "invalid_count": m_invalid,
            "objects_with_diagnostics": m_results,
        },
    });
    if let Some(o) = out.as_object_mut() {
        let mut warnings = crate::repair_hints::model_warnings(m);
        warnings.extend(crate::relationship_match::unmatched(s));
        let unread = m.unread.0.iter();
        warnings.extend(unread.map(|said| json!({"kind": "unread", "message": said})));
        if !warnings.is_empty() {
            o.insert("warnings".into(), json!(warnings));
        }
        if unknown {
            o.insert("next".into(), json!(crate::repair_hints::MISSING_NAMES));
        }
    }
    Ok(out)
}

/// The visuals' own date formats for a field (`queryState.<role>.projections[].format`, the
/// Format pane's Data format) with a lowercase `m` meant as the month: Power BI Desktop
/// 2.160.1151.0's visuals read it as minutes there ("31 000 26" for `d mmm yy`), while the same
/// string as the model's format string keeps the month (docs/formats/locales.md, "Visuals: a
/// field's own date format"). Warnings: the model stays valid.
fn minute_format_warnings(r: Option<&bicraft_report::Report>) -> Vec<Value> {
    const MAX: usize = 1000;
    // 31 October 2026 at midnight: its month and its minute differ
    const PROBE: f64 = 46_326.0;
    let loc = bicraft_locale::Locale::get("en-US");
    let bad = |f: &str| {
        bicraft_locale::vb::is_date_format(f) && {
            let visual = bicraft_render::visual_date_format(f);
            visual != f
                && bicraft_locale::vb::format_date(PROBE, f, loc)
                    != bicraft_locale::vb::format_date(PROBE, &visual, loc)
        }
    };
    let message = |f: &str| {
        format!(
            "the visual's data format `{f}`: Power BI's visuals read a lowercase m in a field's own \
             format as minutes; write M for the month"
        )
    };
    let mut out = Vec::new();
    for page in r.map(|r| r.pages.as_slice()).unwrap_or_default() {
        for v in &page.visuals {
            let Some(state) = v
                .visual_extra
                .get("query")
                .and_then(|q| q.get("queryState"))
                .and_then(Value::as_object)
            else {
                continue;
            };
            for (role, x) in state {
                let projections = x.get("projections").and_then(Value::as_array);
                for p in projections.into_iter().flatten() {
                    if let Some(f) = p.get("format").and_then(Value::as_str).filter(|f| bad(f))
                        && out.len() < MAX
                    {
                        out.push(
                            json!({"severity": "warning", "kind": "visual field", "page": page.display_name,
                            "visual": v.name, "role": role, "field": p.get("queryRef"), "format": f,
                            "message": message(f)}),
                        );
                    }
                }
            }
        }
    }
    out
}

pub(crate) fn dax_validate_query(s: &Session, params: &Value) -> Result<Value, String> {
    allow(params, &["query"])?;
    let query = str_param(params, "query")?;
    let ctx = Context {
        model: s.model.as_ref(),
        table: None,
    };
    let (v, parsed) = bicraft_dax::validate_query_parsed(query, &ctx);
    let definitions: Vec<Value> = parsed
        .as_ref()
        .map(|q| {
            q.defines
                .iter()
                .map(|d| match d {
                    bicraft_dax::ast::Define::Measure { table, name, .. }
                    | bicraft_dax::ast::Define::Column { table, name, .. } => {
                        json!({"kind": d.kind(), "table": table, "name": name})
                    }
                    _ => json!({"kind": d.kind(), "name": d.name()}),
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(json!({
        "valid": v.valid,
        "checked_against_model": s.model.is_some(),
        "diagnostics": v.diagnostics,
        "definitions": definitions,
        "evaluate_count": parsed.as_ref().map_or(0, |q| q.statements.len()),
    }))
}
