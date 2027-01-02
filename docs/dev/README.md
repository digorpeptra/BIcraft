# The code, in the order you need it

For people who change BIcraft, and for the agents that help them. The rules that bind everyone are in [AGENTS.md](../../AGENTS.md); how a change is sent is in
[CONTRIBUTING.md](../../CONTRIBUTING.md). The pages here say how the program works today. What it was before, and the measures, are in [the history](../history/).

## Ten facts to know first

1. **Everything is a command.** What a user can do is a command of `crates/engine/src/commands.rs`. The window, the command line and agents all run the same ones, so a feature written in a panel alone is not
   done ([architecture](architecture.md#principles)).
2. **A crate depends on lower layers only.** `cargo xtask layers` refuses the rest. Formats never call each other: a conversion goes through `crates/model`.
3. **Every file is hostile, and the program never panics.** No `unwrap`, no index that can fail, no size taken from a file without a limit ([security](security.md)).
4. **One interface for two programs.** The desktop window and the browser app run `crates/ui`, which opens no file and holds no engine: it reads a snapshot and sends commands
   ([interface](interface.md)).
5. **A question is answered by a plan, over whole columns.** Nothing else evaluates DAX in the programs; a second evaluator judges the plan in the tests, and is not to be made faster ([engine](engine.md#the-judge-of-the-tests)).
6. **An answer never depends on the machine.** The same on one thread or twenty, just after an import or later, with little memory or much; or a clear error, never a figure that is nearly right.
7. **A visual asks for its totals, it does not add up its rows.** Adding up is wrong for a distinct count, an average or a ratio.
8. **Pages are drawn by one renderer**, `crates/render`: the window, the browser, a picture and a PDF show the same ([drawing](render.md)).
9. **Power BI is looked at from the outside only.** Its files, its public documents, its answers; never its programs, and never a figure of its speed ([interoperability](interoperability.md)).
10. **`cargo xtask ci` is the gate**, and a correction comes with a test that was seen to fail without it. `cargo xtask map` lists the functions there are: look before writing one ([checks](checks.md)).

## The pages to read first

| Page | Answers |
|---|---|
| [Architecture](architecture.md) | Which crate does what, and which may call which? |
| [Checks](checks.md) | What do I run, where does a new test go, how is the program fuzzed and its speed watched? |
| [Engine](engine.md) | How does a DAX question become rows? How do I add a function? |
| [Column store](column-store.md) | How are columns scanned, grouped and added up? |
| [Kept results](kept-results.md) | What is kept between two questions, under which key, and within which limits? |
| [What a visual asks](visual-queries.md) | Which question are the rows, the totals and the lit parts of a visual the answer to? |
| [Memory and files](memory-and-files.md) | What is held in memory, what happens when there is little, how is a file opened and saved? |
| [Interface](interface.md) | How does the window work? Where does a new button go? |
| [Browser app](browser-app.md) | How is the app built for a browser, served and kept small, and what differs on a phone? |
| [Snapshot and viewer server](viewer.md) | What does the engine tell of a report, and how do a page and its gestures reach a browser? |
| [Drawing](render.md) | How does a page become a picture, and what is left out when there is no room? |
| [Charts of many points](many-points.md) | How does a scatter chart show a million rows, and answer in time? |
| [Security](security.md) | Whom does BIcraft guard against, and with which test? |
| [What stays as it is](kept-limits.md) | Is this small limit known, and kept on purpose? |

## When you touch one of these

| Subject | Pages |
|---|---|
| Commands and agents | [commands and the MCP server](mcp.md), [tests in a pipeline](ci-tests.md), [language server](lsp.md) |
| The server | [server mode](server-mode.md), [sign-in and rights](auth.md), [embedding](embedding.md), [on the web](web-deployment.md), [Kubernetes](kubernetes.md) |
| Data sources | [signing in](sign-in.md), [proxy](proxy.md), [test and production](sources-env.md), [what visuals ask of a live database](directquery-visuals.md) |
| Files and edits | [recovery](recovery.md), [one file, several programs](several-programs.md), [compare and merge](diff.md), [bulk editing](../bulk-editing.md) |
| Visuals | [BIcraft's own](community-visuals.md), [how fast they draw](visuals-speed.md), [key influencers](key-influencers.md), [explain a figure](analyze-point.md), [right to left](right-to-left.md) |
| Templates | [templates](templates.md), [the Inspiration report](inspiration.md) |
| Words | [translating](translating.md), [the order and equality of texts](text-order.md) |
| File formats | one note a format in [`formats/`](../formats/) |

## Comparing with others

| Page | Answers |
|---|---|
| [DAX answers](dax-oracle.md) | How are answers compared with Microsoft's engine? |
| [A page and SQL](page-sql.md) | Do the figures of a page equal those of a database? |
| [Gestures](interaction-oracle.md), [the Desktop session](desktop-session.md) | What is tried in Power BI Desktop, and how? |
| [Corpus](corpus.md) | Which files of our own are opened at each change? |
| [The benches](benches.md) | How is BIcraft's engine compared with the other open source engines? |
| [Method](method.md) | What is taken from the Crafting Apps, and what differs? |

## Where the work stands

[Where BIcraft stands](../standing.md), [what it does, in detail](FEATURES.md), [known gaps](../gaps.md), [our own ideas](../own-ideas.md), [roadmap](../../ROADMAP.md), [releasing](releasing.md).
