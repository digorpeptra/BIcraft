//! The subcommands of `bicraft-cli`: what each takes, in the notation its help prints, a note and
//! an example. The help, the argument check ([`crate::cli_args`]) and the shell completions
//! ([`crate::completions`]) all read this table, so an option is written once.
//! Role: describe command parameter (cli)
//!
//! The notation: `[…]` optional, `(… | …)` and `[… | …]` one of them, `…...` repeatable,
//! `-o|--out FILE` two names of one option, a lower-case `a|b` value one of those words. Two things
//! are for the check only and never printed: `--git!` is an option without a value although a
//! word follows it, and [`Sub::hidden`] holds options the help does not show.

/// One subcommand, or an action of one (`sources rebase`).
pub(crate) struct Sub {
    /// The words after `bicraft-cli`.
    pub name: &'static str,
    /// What follows the name, one entry per form.
    pub forms: &'static [&'static str],
    /// What it does, in a sentence or two.
    pub note: &'static str,
    /// Options accepted but not shown, in the same notation.
    pub hidden: &'static str,
    /// A command line that works (`tests/misuse/examples.rs` runs each).
    pub example: &'static str,
    /// Whether the last of a repeated option counts, as for the servers: their charts append
    /// `extraArgs` to the arguments they write (docs/server/kubernetes.md).
    pub last_wins: bool,
    /// Whether the arguments are git's, never options of ours.
    pub raw: bool,
}

const fn sub(
    name: &'static str,
    forms: &'static [&'static str],
    note: &'static str,
    example: &'static str,
) -> Sub {
    Sub {
        name,
        forms,
        note,
        hidden: "",
        example,
        last_wins: false,
        raw: false,
    }
}

/// The authentication flags `serve` and `controller` share (docs/server/auth.md).
macro_rules! auth_flags {
    () => {
        "[--auth-config FILE] [--public-url URL] [--allow-host HOST]... \
         [--oidc-issuer URL]... [--oidc-audience AUD]... [--oidc-scope SCOPE]... \
         [--api-tokens FILE] [--trusted-proxy CIDR]... [--proxy-user-header H] \
         [--proxy-email-header H] [--proxy-groups-header H] [--proxy-cert-header H] \
         [--require-bound-tokens] [--grant SUBJECT=WORKSPACES]... \
         [--reader-grant SUBJECT=WORKSPACES[:ROLES]]... [--owner-grant SUBJECT=WORKSPACES]... \
         [--embed-origin ORIGIN]... [--embed-secret-file FILE]"
    };
}

pub(crate) const SUBS: &[Sub] = &[
    sub(
        "commands",
        &["[FILTER] [--detail]"],
        "The engine's commands (JSON), those whose id or text contains FILTER: ids and labels, with the \
         parameters of those FILTER finds as far as they stay short. --detail: everything of each.",
        "bicraft-cli commands measure --detail",
    ),
    sub(
        "describe",
        &["COMMAND"],
        "One engine command and its parameters (JSON).",
        "bicraft-cli describe measure.add",
    ),
    Sub {
        hidden: "[--cmd-file COMMANDS.json]...",
        ..sub(
            "run",
            &["[--open PATH] [--cmd 'ID[={JSON}]']... [--file COMMANDS.json]... [--save] [--no-atomic]"],
            "Runs engine commands in order (JSON). --file: a JSON array of {command, params}, - for \
             standard input; --save runs file.save at the end; all or nothing unless --no-atomic.",
            "bicraft-cli run --open sales.pbip --cmd model.validate --cmd 'measure.get={\"name\": \"Total\"}'",
        )
    },
    sub(
        "dax-query",
        &[
            "PATH (QUERY | --file QUERY.dax) [--max-rows N] [--timeout-ms N] [--no-cache-abf] \
           [--as-of YYYY-MM-DD[THH:MM:SS]] [--cache-abf CACHE.abf] [--detail]",
        ],
        "Evaluates a DAX query over the file's data (JSON).",
        "bicraft-cli dax-query sales.pbip 'EVALUATE ROW(\"Answer\", 6 * 7)'",
    ),
    Sub {
        // the parser says why a token is never an argument
        hidden: "[--token!]",
        ..sub(
            "refresh",
            &[
                "PATH [--allow-connector databricks]... [--table TABLE]... [--external-links | --no-external-links] \
               [--data-root DIR] [--backup] [--full] [--apply-refresh-policy] \
               [--effective-date YYYY-MM-DD] [--partition NAME]...",
            ],
            "Loads the data again. PBIX: writes the new rows into the file's DataModel; PBIP: into \
             .pbi/bicraft-data.bin. A query whose M, parameters and local files did not change keeps its \
             rows unless --full. The Databricks token comes from BICRAFT_DATABRICKS_TOKEN, the Snowflake \
             token from BICRAFT_SNOWFLAKE_TOKEN or BICRAFT_SNOWFLAKE_TOKEN_FILE, else a masked prompt, \
             never an argument. --apply-refresh-policy gives a table with an incremental refresh policy its \
             partitions, and the next refreshes follow it.",
            "bicraft-cli refresh sales.pbip --data-root data",
        )
    },
    sub(
        "new-project",
        &["DIR NAME [--format tmdl|tmsl] [--open PATH]"],
        "Creates a PBIP project, from PATH's model with --open.",
        "bicraft-cli new-project projects Budget --format tmdl",
    ),
    sub(
        "inspect",
        &["PATH"],
        "What a file or project holds (JSON).",
        "bicraft-cli inspect sales.pbip",
    ),
    sub(
        "rdl",
        &["PATH"],
        "The outline of a paginated report file, .rdl; read only.",
        "bicraft-cli rdl invoice.rdl",
    ),
    sub(
        "convert",
        &[
            "IN OUT [--format pbix|pbit|pbip-tmdl|pbip-tmsl|bim] [--report-format keep|pbir] \
           [--no-cache] [--empty-tables] [--data-root DIR] [--overwrite] [--strict]",
        ],
        "Converts between PBIX, PBIT, PBIP and model.bim. IN may be an Excel .xlsx/.xlsm workbook with a \
         Power Pivot data model.",
        "bicraft-cli convert sales.pbip sales-model.bim",
    ),
    sub(
        "diff",
        &[
            "A B [--json|--markdown|--text] [--model-only|--report-only] [--ignore-formatting] \
             [--ignore-positions] [--ignore-whitespace] [--exit-code]",
            "--git! REV1 [REV2] PATH [diff options]",
            "--textconv! FILE",
            "PATH OLD-FILE OLD-HEX OLD-MODE NEW-FILE NEW-HEX NEW-MODE",
        ],
        "Semantic diff of PBIX/PBIT/PBIP/model.bim, metadata only (docs/diff.md). --exit-code: exit 1 when \
         the files differ; --git without REV2: the working tree; the last form is git's external diff.",
        "bicraft-cli diff model.bim model-new.bim --markdown",
    ),
    sub(
        "merge",
        &[
            "BASE OURS THEIRS [-o|--out OUT] [--on-conflict markers|ours|theirs] [--report FILE] \
             [--path NAME] [--json]",
            "--git! OURS THEIRS PATH [merge options]",
        ],
        "3-way merge by object of three project folders or .pbip files, or of three versions of one .tmdl, \
         model.bim or project JSON file (docs/diff.md, Merging branches). The merged project is read and its \
         references checked. Without --out a project is only tried, and a file goes to standard output. --git: \
         the project at PATH in two branches and in their common ancestor; the repository is only read. \
         --on-conflict: where both sides changed one value, both between markers (default) or one side's; \
         --report: the conflicts and problems as JSON in FILE; --json: the whole answer as JSON. Exit 1 when \
         conflicts or broken references are left.",
        "bicraft-cli merge base.bim ours.bim theirs.bim --on-conflict ours --out merged.bim",
    ),
    Sub {
        raw: true,
        ..sub(
            "merge-driver",
            &["%O %A %B [%P]"],
            "The same merge as a git merge driver: the result goes into %A (docs/diff.md).",
            "bicraft-cli merge-driver base.bim ours.bim theirs.bim model.bim",
        )
    },
    sub(
        "import",
        &[
            "SOURCE TARGET [--measure SEL]... [--table SEL]... [--column TABLE[COLUMN]]... \
           [--calculation-group SEL]... [--function SEL]... [--expression SEL]... [--role SEL]... \
           [--page SEL]... [--visual PAGE/VISUAL]... [--target-page PAGE] [--bookmark SEL]... [--theme] \
           [--on-conflict fail|skip|replace|rename] [--rename-suffix S] [--into-table TABLE] \
           [--no-dependencies] [--no-relationships] [--allow-broken] [--dry-run] [--no-backup] [--json]",
        ],
        "Copies objects from SOURCE into TARGET with what they use, then saves TARGET. Selectors are names, \
         Table[Name] or * ? patterns (docs/agents/mcp.md, Importing objects).",
        "bicraft-cli import model-new.bim sales.pbip --measure Profit --dry-run",
    ),
    sub(
        "validate-dax",
        &["EXPRESSION [--model PATH] [--table TABLE]"],
        "Checks a DAX expression, against PATH's model with --model; exit 1 when invalid. -- before an \
         EXPRESSION that starts with --.",
        "bicraft-cli validate-dax 'SUM ( Sales[Amount] )' --model sales.pbip",
    ),
    sub(
        "validate-dax-query",
        &["(QUERY | --file PATH) [--model PATH]"],
        "Checks a DAX query; exit 1 when invalid.",
        "bicraft-cli validate-dax-query 'EVALUATE Sales' --model sales.pbip",
    ),
    sub(
        "validate-m",
        &["(EXPRESSION | --file PATH) [--model PATH]"],
        "Checks an M expression: syntax and undefined names, nothing evaluated; exit 1 when invalid.",
        "bicraft-cli validate-m 'let a = 1 in a + 1'",
    ),
    sub(
        "validate-model",
        &["PATH"],
        "Checks every expression and reference of the model; exit 1 when invalid.",
        "bicraft-cli validate-model sales.pbip",
    ),
    sub(
        "analyze",
        &[
            "PATH [--rules FILE]... [--no-default-rules] [--no-report-rules] [--no-model-rules] \
           [--rule-id ID]... [--severity-min 1-5|info|warning|error] [--max-findings N]",
        ],
        "Best-practice rules over the model and the report; exit 1 when a rule of severity error fires.",
        "bicraft-cli analyze sales.pbip --severity-min error",
    ),
    sub(
        "usage",
        &["PATH [OBJECT] [--kind table|column|measure|expression] [--report PATH]... [--no-graph]"],
        "Where OBJECT is used: DAX, RLS, relationships, the report; every object without it.",
        "bicraft-cli usage sales.pbip 'Sales[Amount]'",
    ),
    sub(
        "unused",
        &[
            "PATH [--report PATH]... [--allow PATTERN]... [--ignore-metadata] \
           [--remove [--object OBJECT]... [--dry-run | --save] [--force]]",
        ],
        "Unused measures, columns, calculated tables and M expressions; exit 1 when some are. \
         --ignore-metadata: perspectives, translations and Q&A keep nothing; --remove removes them in one \
         edit, --save writes the file.",
        "bicraft-cli unused sales.pbip --remove --dry-run",
    ),
    sub(
        "validate-report",
        &["PATH [--values]"],
        "Checks the report's fields against the model; exit 1 when invalid. --values: also evaluates the \
         visuals and warns of those that give an error or show nothing.",
        "bicraft-cli validate-report sales.pbip",
    ),
    sub(
        "test",
        &[
            "[PATH] [--tests FILE] [--format text|json|junit|sarif] [-o|--output FILE] \
           [--fail-on error|warning]",
        ],
        "CI quality gates from bicraft.tests.yaml (docs/agents/ci-tests.md); exit 0 passed, 1 a test failed, 2 \
         usage error, invalid test file or unreadable project. PATH: a .pbip, project folder, .pbix, .pbit \
         or model.bim (default: the current folder); --tests: the test file (default: bicraft.tests.yaml, \
         .yml or .json next to the project); --output: write the report to FILE, the text summary still \
         goes to stdout; --fail-on: the lowest severity of a failed test that fails the run (default error). \
         Paths in reports are relative to the current folder.",
        "bicraft-cli test sales.pbip --format junit --output results.xml",
    ),
    sub(
        "sources",
        &["PATH"],
        "The M data sources (JSON): files, folders, databases, Databricks, web (docs/guide/sources-env.md).",
        "bicraft-cli sources sales.pbip",
    ),
    sub(
        "sources rebase",
        &[
            "PATH [--from ROOT] [--to ROOT] [--param NAME] [--server OLD=NEW]... [--database OLD=NEW]... \
           [--host OLD=NEW]... [--http-path OLD=NEW]... [--url OLD=NEW]... [--dry-run]",
        ],
        "Moves file paths from ROOT to ROOT (or makes them relative to the text parameter NAME, added when \
         missing), maps servers, databases, hosts and URL prefixes; only literals are rewritten. Saves \
         unless --dry-run; exit 1 when the edit or the save failed.",
        "bicraft-cli sources rebase sales.pbip --server dev-sql=prod-sql --dry-run",
    ),
    sub(
        "env apply",
        &["PATH PROFILE [--env-file FILE] [--dry-run]"],
        "Sets the parameters of a profile of bicraft.env.yaml and maps its paths, servers, hosts and URLs in \
         one edit. Saves unless --dry-run; exit 1 when the edit or the save failed. --env-file: the profile \
         file (default: bicraft.env.yaml, .yml or .json next to the project).",
        "bicraft-cli env apply sales.pbip prod --dry-run",
    ),
    sub(
        "env check",
        &["PATH PROFILE [--env-file FILE]"],
        "What the profile does not cover and what would change (read-only); exit 1 when it leaves gaps.",
        "bicraft-cli env check sales.pbip prod",
    ),
    sub(
        "mcp",
        &["[--view] [--view-port N] [--open] [--lang TAG] [--no-open-button] [--read-only] [--ui html|egui]"],
        "The MCP server on standard input and output (docs/agents/mcp.md). --view, or any other option here: the \
         live viewer too.",
        "bicraft-cli mcp",
    ),
    sub(
        "lsp",
        &["[--model PATH]"],
        "The language server on standard input and output for .tmdl, .dax and .m files (docs/agents/lsp.md).",
        "bicraft-cli lsp --model sales.pbip",
    ),
    Sub {
        last_wins: true,
        ..sub(
            "serve",
            &[concat!(
                "--root DIR [--listen 127.0.0.1:7878] [--allow-network] [--connect-near IP:PORT]... \
                 [--proxy URL [--no-proxy HOSTS]] [--proxy-resolves] [--allow-origin ORIGIN]... [--max-body-bytes N] [--queue N] [--max-connections N] [--max-connections-per-address N] ",
                auth_flags!(),
                " [--tls-cert FILE --tls-key FILE] [--tls-client-ca FILE] [--tls-client-crl FILE]... \
                 [--tls-client-ocsp off|prefer|require] [--tls-require-client-cert] \
                 [--metrics-listen IP:PORT] [--metrics-tls] [--metrics-workspace-label] \
                 [--log-format text|json] [--max-upload-bytes N] [--shutdown-grace SECS] [--idle-timeout SECS] \
                 [--ready-memory-percent P] [--memory-limit SIZE] [--max-dax-timeout SECS] [--max-batch N] \
                 [--max-command-time SECS] [--max-refresh-time SECS] [--workspace-quota SIZE] \
                 [--rate-limit PER-MINUTE[:BURST]] [--auth-failure-limit PER-MINUTE[:BURST]] \
                 [--drain-on-stdin-close] [--no-viewer | --ui html|egui] [--lang TAG] [--viewer-copies N] \
                 [--max-viewers N] [--viewer-logins-dir DIR] [--font-dir DIR]... [--max-concurrent-reads N] \
                 [--max-waiting-reads N] [--max-views-per-user N] [--max-views N] [--view-idle SECS] [--recovery-dir DIR] \
                 [--allow-autosave] [--read-only] [--viewer-control] [--viewer-control-file FILE] \
                 [--local-offset ±HH:MM|MIN|ZONE|UTC|machine]"
            )],
            "MCP over Streamable HTTP, revision 2026-07-28, at /w/<WORKSPACE>/mcp, one workspace per subfolder \
             of DIR, tool paths confined to it; loopback only unless an authentication mode is configured \
             (docs/server/auth.md). Files at /w/<WORKSPACE>/files/, the live viewer at /w/<WORKSPACE>/view/ (private \
             views; readers see saved files; --ui html: the HTML page the app replaced, for this version \
             only). --lang: the language of the words in a report's visuals for a reader whose browser, page or \
             embed token gives none. --connect-near, with --allow-network: an address of this machine or its link the \
             connectors may reach. --proxy: the network's proxy for web requests (else HTTPS_PROXY, HTTP_PROXY, \
             ALL_PROXY and NO_PROXY; its sign-in in BICRAFT_PROXY_USER and BICRAFT_PROXY_PASSWORD; docs/guide/proxy.md). \
             --viewer-control: the UI control channel relayed to editors' app pages; --read-only: every \
             caller a reader, nothing written (read replicas of one folder). Probes /healthz and /readyz, \
             graceful drain on SIGTERM or Ctrl+C, exit 3 when it cut requests or dropped unsaved changes \
             (docs/server/web-deployment.md). An option given twice counts as given last.",
            "bicraft-cli serve --root workspaces",
        )
    },
    sub(
        "serve token create",
        &["--name NAME [--role ROLE]... [--group GROUP]..."],
        "A new API token, shown once, and its entry for the tokens file (docs/server/auth.md).",
        "bicraft-cli serve token create --name ci --role agent",
    ),
    sub(
        "serve token hash",
        &["--name NAME [--role ROLE]... [--group GROUP]..."],
        "Reads a token on standard input and prints its tokens-file entry.",
        "openssl rand -hex 32 | bicraft-cli serve token hash --name ci",
    ),
    sub(
        "serve token embed",
        &[
            "--secret-file FILE --workspace ID --file PATH [--ttl SECS] [--role ROLE]... [--user NAME] \
           [--custom-data TEXT] [--allow-export pdf|data]... [--lang TAG]",
        ],
        "A short-lived embed token for one report, reader access (docs/server/embedding.md).",
        "bicraft-cli serve token embed --secret-file embed.key --workspace sales --file sales.pbip",
    ),
    sub(
        "serve token embed-secret",
        &[""],
        "A new random secret for --embed-secret-file.",
        "bicraft-cli serve token embed-secret",
    ),
    Sub {
        last_wins: true,
        ..sub(
            "controller",
            &[concat!(
                "--config FILE [--listen 127.0.0.1:7979] [--kube-api URL] [--namespace NS] \
                 [--admin SUBJECT]... [--interval SECS] [--shutdown-grace SECS] [--lease NAME] \
                 [--sign-outs NAME] [--max-connections N] [--max-connections-per-address N] [--metrics-listen IP:PORT] ",
                auth_flags!()
            )],
            "The Kubernetes workspace controller: reconciles BicraftWorkspace resources, gateway with wake on \
             request and idle scale to zero, admin API (docs/server/kubernetes.md). --lease: one of several \
             controllers, of which the one that holds the Kubernetes Lease NAME acts and the others stand by. \
             --sign-outs: the Kubernetes Secret NAME keeps the sessions ended at their identity provider, so a \
             restart still refuses them. --max-connections (512), --max-connections-per-address (64): what the \
             gateway serves at once; the event streams of the open pages do not count for their address. \
             --metrics-listen: figures for Prometheus, on a port of their own without sign-in \
             (docs/server/monitoring.md). \
             Exit 3 when the end of the grace period cut connections, 4 when another controller took the \
             lease. An option given twice counts as given last.",
            "bicraft-cli controller --config controller.json --kube-api http://127.0.0.1:8001 --api-tokens tokens.json --admin token:ci",
        )
    },
    sub(
        "vpax",
        &["PATH OUT.vpax [--overwrite] [--no-model-bim] [--cache-abf CACHE.abf]"],
        "The model's statistics as a .vpax file.",
        "bicraft-cli vpax sales.pbix sales.vpax",
    ),
    sub(
        "redact",
        &[
            "PATH OUT [--data] [--texts] [--pictures] [--overwrite]",
            "PATH --dry-run [--data] [--texts] [--pictures]",
        ],
        "A copy of a PBIX, PBIT or PBIP for bug reports, without its queries, comments and descriptions; \
         addresses, accounts and credentials found elsewhere become placeholders. Names, stored rows and the \
         texts of the report stay, and are listed: read check.unchecked before you share the copy. --data: \
         the stored text values go too, numbers and dates kept; --texts, --pictures: the texts that the report \
         shows and its pictures become plain ones of their size; --dry-run: what would go, and where.",
        "bicraft-cli redact sales.pbix sales-redacted.pbix",
    ),
    sub(
        "visual new",
        &[
            "DIR NAME [--display-name N] [--guid G] [--author A] [--overwrite] \
           [--role NAME:Grouping|Measure|GroupingOrMeasure]... \
           [--format OBJECT.PROP:bool|color|numeric|text]...",
        ],
        "A new custom visual project in DIR.",
        "bicraft-cli visual new bullet bullet --role Category:Grouping --role Value:Measure",
    ),
    sub(
        "visual build",
        &["DIR [--out FILE.js] [--minify] [--source-map]"],
        "The project's TypeScript compiled and bundled with swc, no Node. --minify: a smaller script; \
         --source-map: the script ends with its source map.",
        "bicraft-cli visual build bullet --out bullet.js",
    ),
    sub(
        "visual pack",
        &["DIR [--out FILE.pbiviz] [--minify] [--source-map]"],
        "Builds and writes the .pbiviz that visual.import_custom reads (docs/formats/pbiviz.md).",
        "bicraft-cli visual pack bullet --out bullet.pbiviz",
    ),
    sub(
        "visual export",
        &["(NAME... | --all) [--out FILE.pbiviz|DIR]"],
        "BIcraft's own visuals as .pbiviz files for Desktop's Import a visual from a file and \
         organizational visuals. Default --out: the current folder, each file named GUID.VERSION.pbiviz; \
         several names or --all write into a folder.",
        "bicraft-cli visual export bicraftHistogram --out histogram.pbiviz",
    ),
    sub(
        "view",
        &[
            "PATH [--port N] [--open] [--data-root DIR] [--lang TAG] [--culture NAME] \
           [--as-of YYYY-MM-DD] [--cache-abf CACHE.abf] [--no-open-button] [--read-only] \
           [--ui html|egui] [--control] [--control-file FILE] [--font-dir DIR]... [--play TIME]",
        ],
        "The desktop app's UI in the browser at /app/, read again when the file changes (docs/dev/browser-app.md). \
         --ui html: the HTML page it replaced, removed in 0.17.0; --control: the UI control channel \
         relayed to that page, its token in an owner-only file; --play: the pages one after the other in a \
         loop, TIME each (20s, 2m, 1h).",
        "bicraft-cli view sales.pbip --port 8080",
    ),
    sub(
        "ui",
        &[
            "[--control FILE | --view | --serve] [--url URL] [--workspace ID] [--view-id V] \
           METHOD [PARAMS-JSON] [--out FILE.png]",
        ],
        "Drives a running app through its control channel: bicraft --control, bicraft-cli view --control, \
         bicraft-cli serve --viewer-control (credential: BICRAFT_SERVER_TOKEN). `bicraft-cli ui methods` \
         lists the methods; `ui command ID [PARAMS-JSON]` runs an engine command (docs/dev/interface.md).",
        "bicraft-cli ui ui.screenshot --out shot.png",
    ),
    sub(
        "render",
        &[
            "PATH [--page NAME|INDEX] [-o|--out FILE.png|DIR] [--scale N] [--font-dir DIR]... \
           [--no-system-fonts] [--no-badges] [--data-root DIR] [--lang TAG] [--culture NAME] \
           [--format-culture NAME] [--text-json] [--lcd-text] [--high-contrast] [--as-of YYYY-MM-DD] \
           [--cache-abf CACHE.abf] [--fail-on-empty] [--key-influencers placeholder|estimate]",
        ],
        "The report's pages as PNG files. --fail-on-empty: exit 1 when a visual has no data (docs/dev/render.md).",
        "bicraft-cli render sales.pbip --out pages",
    ),
    sub(
        "export-pdf",
        &[
            "PATH [-o|--out FILE.pdf] [--pages all|current|2-4|NAME,NAME] [--hidden] [--title TEXT] \
           [--scale N] [--font-dir DIR]... [--no-system-fonts] [--data-root DIR] [--lang TAG] \
           [--format-culture NAME] [--as-of DATE] [--high-contrast]",
        ],
        "The report's pages as one PDF.",
        "bicraft-cli export-pdf sales.pbip --out sales.pdf",
    ),
    Sub {
        hidden: "[--uninstall] [--platform windows|linux|macos] [--project-dir DIR] [--command PATH] \
                 [--config-root DIR]",
        ..sub(
            "setup",
            &["[--client ID]... [--all-detected] [--scope user|project] [--dry-run] [-y|--yes] [--json]"],
            "Registers `bicraft-cli mcp` with agent clients; `bicraft-cli setup --help` has every option.",
            "bicraft-cli setup --client claude_code --dry-run",
        )
    },
    Sub {
        hidden: "[--platform windows|linux|macos] [--project-dir DIR] [--command PATH] [--config-root DIR] \
                 [--uninstall]",
        ..sub(
            "setup uninstall",
            &["[--client ID]... [--all-detected] [--scope user|project] [--dry-run] [-y|--yes] [--json]"],
            "Removes the registration, and nothing else.",
            "bicraft-cli setup uninstall --client claude_code --dry-run",
        )
    },
    Sub {
        hidden: "[--platform windows|linux|macos] [--project-dir DIR] [--command PATH] [--config-root DIR] \
                 [--all-detected] [--dry-run] [-y|--yes] [--uninstall]",
        ..sub(
            "setup doctor",
            &["[--client ID]... [--scope user|project] [--json]"],
            "Starts the MCP server once and checks the registrations; exit 1 when something is wrong.",
            "bicraft-cli setup doctor --client claude_code",
        )
    },
    sub(
        "completions",
        &["bash|zsh|fish|powershell"],
        "A completion script for the shell (docs/agents/cli.md, Shell completions).",
        "bicraft-cli completions bash",
    ),
    sub(
        "licenses",
        &[""],
        "Licence and third-party notices, plain text.",
        "bicraft-cli licenses",
    ),
    sub(
        "build-info",
        &[""],
        "Version, commit, whether the browser app is embedded (JSON).",
        "bicraft-cli build-info",
    ),
    sub(
        "folders",
        &[""],
        "Where settings, state and cache live; portable mode (JSON).",
        "bicraft-cli folders",
    ),
    sub(
        "version",
        &[""],
        "The version and the commit; also --version and -V.",
        "bicraft-cli version",
    ),
    sub(
        "help",
        &["[SUBCOMMAND]"],
        "This help, or a subcommand's; also `bicraft-cli SUBCOMMAND --help`.",
        "bicraft-cli help convert",
    ),
];

/// What the help says after the subcommands.
pub(crate) const SHARED: &str = "\
  --cache-abf: a PBIP's data is read from CACHE.abf (read-only, never written) instead of its
      own .pbi/cache.abf, e.g. from a throwaway copy of a project
  render and view languages: --lang TAG = generated text (auto titles, (Blank), Total);
      --format-culture NAME = numbers and dates (default: the model's culture);
      --culture NAME = the model translation whose captions name fields (one without
      translations, or the model's own, shows the stored names and a warning)";

pub(crate) const EXIT_CODES: &str =
    "Exit codes: 0 success/valid, 1 invalid or a command failed, 2 usage or I/O error (docs/agents/cli.md).";
