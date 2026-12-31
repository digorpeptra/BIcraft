# BIcraft's documentation

Four doors. Take the one that says what you came to do.

## I use BIcraft

| Page | Answers |
|---|---|
| [Installing](install.md) | Which file do I download, and why does my system warn me? |
| [User guide](guide/README.md) | How do I make a first report, load a workbook, add a date table, share the result? One short page a task. |
| [The app](desktop.md) | Where is each thing in the window, and which keys and settings are there? |
| [Templates](templates.md) and [Inspiration](inspiration.md) | Which finished reports and charts can I start from? |
| [BIcraft's visuals](visuals.md) | What do its own visuals show, and how do I add them to Power BI? |
| [Pictures and PDF](images-and-pdf.md) | How do I print a report or make a PDF, by hand or in a script? |
| [In a browser and on a phone](browser.md) | How do I read a report without the app? |
| [Macros](macros.md) and [bulk editing](bulk-editing.md) | How do I do the same thing many times at once? |
| [Compare and merge](diff.md) | What changed between two versions of a report? |
| [Explain a figure](analyze-point.md) | Why did this figure go up? |
| [Recovery](recovery.md) and [one file, several programs](several-programs.md) | Is my work safe after a crash, or when another program saves the same file? |
| Data sources: [signing in](guide/sign-in.md), [a company's proxy](guide/proxy.md), [test and production](guide/sources-env.md) | How do I reach my data? |
| [What it does](FEATURES.md) and [what is not finished](limits.md) | Can it do what I need? |
| [How fast it is](comparison/README.md) | How long does a report take to open, filter and reload? |

## I put it on a server

A preview: read [the limits](limits.md) first.

| Page | Answers |
|---|---|
| [Share a report](guide/share.md) | How do I let someone read a report, in five minutes? |
| [Running the server](server/web-deployment.md) | How is it started, watched and stopped? |
| [What a session may reach](server/server-mode.md) | Which files, commands and networks does the server allow? |
| [Signing in and rights](server/auth.md) | Who may open what? |
| [Embedding](server/embedding.md) | How do I show a report inside my own site? |
| [Kubernetes](server/kubernetes.md) | How do I install the image, the charts and the controller? |

## I drive it from an agent or a script

| Page | Answers |
|---|---|
| [The command line](agents/cli.md) | What does `bicraft-cli` do, and what do its exit codes mean? |
| [MCP server](agents/mcp.md) | How does an AI agent open, edit and check a report? |
| [Every command](agents/commands-ui.md) | Which commands exist, and where is the button of each? |
| [Tests in a pipeline](agents/ci-tests.md) | How do I stop a wrong measure before it is merged? |
| [Editor support](agents/lsp.md) | How do I get checks and completion in my text editor? |
| [Skills](../skills/) | What do I give a coding agent to read? |

## I work on its code

| Page | Answers |
|---|---|
| [Contributing](../CONTRIBUTING.md) | How do I build, check and send a change? |
| [Architecture](dev/architecture.md) | Which part does what? |
| [`dev/`](dev/) | How do the engine, the drawing, the interface and the checks work? |
| [`formats/`](formats/) | What is in each file format and data source? |
| [Roadmap](../ROADMAP.md) and [known gaps](gaps.md) | What comes next, and what is missing? |
| [Translating](dev/translating.md) | How do I correct or add a language? |
| [Changelog](../CHANGELOG.md) and [`history/`](history/) | What changed, and when? |
