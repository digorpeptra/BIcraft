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
| Data sources: [a file somebody sent you](guide/files.md), [signing in](guide/sign-in.md), [a company's proxy](guide/proxy.md), [test and production](guide/sources-env.md) | How do I reach my data? |
| [What it does](FEATURES.md) and [what is not finished](limits.md) | Can it do what I need? |
| [How long it takes](benchmarks.md), and [beside other engines](comparison/README.md) | How long do I wait to open, filter, save and reload a report? |

## I put it on a server

A preview: read [the limits](limits.md) first.

| Page | Answers |
|---|---|
| [Share a report](guide/share.md) | How do I let someone read a report, in five minutes? |
| [The server](server/README.md) | What is it, and how is it started in five minutes? |
| [Running the server](server/web-deployment.md) | How is it put on the network, watched and stopped? |
| [Signing in and rights](server/auth.md) | Who may open what? With [which provider](server/identity-providers.md), with [which certificates](server/certificates.md)? |
| [What a session may reach](server/server-mode.md) | Which files, commands and networks does the server allow, and for how long? |
| [Embedding](server/embedding.md) | How do I show a report inside my own site? |
| [Kubernetes](server/kubernetes.md) | How do I install the image and the chart, or [the controller](server/controller.md)? With [which values](server/kubernetes-values.md)? |
| [Watching the server](server/monitoring.md) | What do its log and its figures say? |
| [Every setting](server/settings.md) | What does this option do, and what does it protect? |

## I drive it from an agent or a script

| Page | Answers |
|---|---|
| [The command line](agents/cli.md) | What does `bicraft-cli` do, and what do its exit codes mean? |
| [MCP server](agents/mcp.md) | How does an AI agent open, edit and check a report? |
| [Every command](agents/commands.md) | Which commands exist, and what do they take? Where is [the button of each](agents/commands-ui.md)? |
| [Tests in a pipeline](agents/ci-tests.md) | How do I stop a wrong measure before it is merged? |
| [Editor support](agents/lsp.md) | How do I get checks and completion in my text editor? |
| [Skills](../skills/) | What do I give a coding agent to read? |

## I work on its code

| Page | Answers |
|---|---|
| [Contributing](../CONTRIBUTING.md) | How do I build, check and send a change? |
| [Architecture](dev/architecture.md) | Which part does what? |
| [The code, in order](dev/README.md) | How do the engine, the memory, the interface, the drawing and the checks work? Ten facts to know first. |
| [`formats/`](formats/) | What is in each file format and data source? |
| [Roadmap](../ROADMAP.md), [our own ideas](own-ideas.md), [where BIcraft stands](standing.md) and [known gaps](gaps.md), [each in full](gaps-open.md) | What comes next, how near is Power BI Desktop, and what is missing? |
| [Translating](dev/translating.md) | How do I correct or add a language? |
| [Changelog](../CHANGELOG.md) and [`history/`](history/) | What changed, and when? |
