# The app

`bicraft` opens, edits and saves Power BI reports and their models on Windows, Linux and macOS. It opens `.pbix`,
`.pbit` and `.pbip` files, a project's folder, a `model.bim`, or a report on a BIcraft server.

New to it? [Make your first report](guide/first-report.md) shows the window by using it. This page says where each
thing is.

- [The window](#the-window)
- [Do the usual things](#do-the-usual-things)
- [Read a report](#read-a-report)
- [Keys](#keys)
- [Settings](#settings)
- [Start it from a command line](#start-it-from-a-command-line)
- [Each system](#each-system)
- [Limits](#limits)

## The window

![The app: the ribbon at the top, the views at the left edge, the page in the middle, the panes at the right](images/bicraft-app-light.png)

| Where | What is there |
|---|---|
| Title row | Save, Undo and Redo; the file, with an amber dot while something is not saved; light, dark or high contrast; Settings; the search of commands |
| Tabs under it | one for each open file, eight at most |
| Ribbon | **File**, **Home**, **Insert**, **Modeling**, **Design**, **Analyze**, **View**, **Optimize**. More tabs come with what is selected: **Format** and **Visual** for a visual, **Table** for a table, **Measure** for a measure |
| Left edge | the views: Report, Data, Model, DAX query, TMDL |
| Right edge | the panes; a closed pane is an icon there |
| Bottom | the pages; under them the zoom, what the app is doing, and the problems it found |

A greyed button says why when the pointer rests on it. A double click on a tab folds the ribbon, and
another click brings it back.

**Every command is in one list**: press Ctrl+Shift+P and type a word of what you want.

## Do the usual things

| To | Do |
|---|---|
| Open a file | Ctrl+O, or drop it on the window |
| Start a report | **File › Home**: a blank report, a [template](templates.md), or a `.pbit` file |
| Load data | **Home › Get data** (type in **Search sources** to find one), or drop a CSV, Excel or Parquet file on an open report |
| Prepare data | **Home › Transform data** opens the Power Query editor; nothing changes in the report before Close & Apply. [Combine files, split, types of another country](guide/files.md) |
| Read the data again | **Home › Refresh**, or F5 |
| Have a page read its live tables again by itself | **View › Live refresh**: the seconds between two readings, and the page; without a page, how old the live values of the report may be |
| Add a visual | click a type in the **Visualizations** pane with nothing selected, then drag fields into it |
| Change a visual | select it, then the brush (**Format visual**) at the top of the same pane |
| Move and size | drag it or its handles; Alt drags freely, the arrows move it by a pixel, Shift and the arrows by ten |
| Write a measure | **Home › New measure**; Enter keeps it, Shift+Enter adds a line |
| Relate two tables | drag a column onto another in the Model view, or **Modeling › Manage relationships** |
| Filter a page | drag a field into the **Filters** pane |
| Change the colours | **Design › Themes** ([your company's colours](guide/theme.md)) |
| Lay out a page for a phone | **View › Mobile layout** ([how](guide/phone.md)) |
| Find mistakes | the problems button at the bottom; a click on a line goes to the object |
| Find what is slow | **Optimize › Performance analyzer** |
| Save | Ctrl+S; Ctrl+Shift+S under another name |
| Change the format | **File › Export**: a copy as PBIX, PBIT or PBIP |
| Send a file for help | **File › Export › Redact a copy**: without its queries and connections and, if you ask, without the texts and pictures it shows. Read what it lists before you send it |
| Make a PDF, print | **File › Export › Export to PDF**, or **Print** ([images and PDF](images-and-pdf.md)) |
| Copy a visual to another report | Ctrl+C, then Ctrl+V in the other file; if a field is missing there, the app asks which one takes its place |
| Stop something long | **Stop**, at the bottom: the file and the data stay as they were |

**The first refresh of a file you were given** asks which folder its data files are in. BIcraft reads no file of your
computer for a report before you allow it, and the permission ends when the report is closed. If the report reads a
database too, the same question names it. A report whose data was never read says **Data not loaded** at the bottom of the
window: click it.

**The data files moved?** **Home › Change sources** takes the old folder and the new one. A `.pbix` reads its
files again from there at once, or changes nothing if one is missing.

**Pages** are the tabs at the bottom: `+` adds one, a right click renames, copies, hides or deletes it, a drag moves
it.

**The Model view** draws the tables and their relationships. **The Data view** shows the rows of a table, and sorts and
filters them without changing the report. **The DAX query view** runs a query with Ctrl+Enter. **The TMDL view** edits
the model as text.

## Change a report and its model

- **Fields.** Drag a field onto a visual, or onto an empty part of the page to make one; a whole hierarchy gives a table
  of its levels. On a box that is full, such as a card's, the field takes the place of the one there. In a model that asks for measures only, a column dropped where a value goes is refused, and the message says why.
- **Dates with a time.** On an axis they make a point a minute. **Month** and **Day**, offered under the field, show them by month or by day;
  **Show dates by** in the field's menu has the year and the hour too.
- **Filters.** Drag a card by its header to another section of the pane, or take **Move to…** in its menu. **Require
  single selection** leaves one value at a time.
- **Formulas.** The chevron beside a block folds it. A right click on **Format DAX** has *Format each formula when it is
  saved*.
- **The diagram.** Ctrl+click selects several relationships, which are then changed or deleted together. The menu of a
  table selects its columns or its measures, and adds its neighbours to the layout.
- **Roles.** What you typed for a role waits while you look at another; **Duplicate** starts a role from one that exists.
- **The theme.** Give a visual the look you want, then **Design › Theme from visual**: the others of its type follow.
- **The phone.** With **View › Mobile layout** on, Ctrl+X takes a visual off the phone only and Ctrl+V puts it back. The
  Selection pane then sets the order of the Tab key on the phone, and the formats you choose are the phone's.

## Read a report

- A click on a bar, a slice or a row filters the other visuals; Ctrl+click adds another. Escape lets go.
- The arrows at the top of a visual go down into the detail and back up.
- **Focus mode**, at the top right of a visual, shows it alone. Its `⋯` menu has **Show as a table**, **Sort axis**,
  **Spotlight** and **Export data** (150,000 rows in `.xlsx`, 30,000 in `.csv`). In the table, a right click on a row has
  the menu of that value, and **One column per series** lays a legend out in columns.
- A right click on a value shows the records behind it, or [explains it](analyze-point.md).
- **Modeling › View as** shows the report as the members of a role see it.
- **View › Play pages** (Ctrl+Shift+F) turns the pages by themselves, for a screen on a wall: 20 seconds each, or
  from 5 seconds to an hour. A click, a key or a touch pauses; Space, or a minute without
  anything, goes on with the report's own filters. Escape ends.

A report opened again shows at once the figures it last showed, with **Updating data…** at the bottom until the new
ones are there.

To read a report from a server, take **File › Home › Connect to server** and give its address, the workspace and your
token ([share a report](guide/share.md)). Your slicers and filters there are yours alone. The same app also runs
[in a browser and on a phone](browser.md).

## Keys

On a Mac, Cmd takes the place of Ctrl. **Shift+?** lists every key, with a search.

| Keys | Do |
|---|---|
| Ctrl+Shift+P | find and run a command |
| Ctrl+Z, Ctrl+Y | undo, redo |
| Ctrl+C, Ctrl+X, Ctrl+V, Ctrl+D | copy, cut, paste, duplicate the visuals selected |
| Delete | remove the visuals selected |
| Ctrl+A | select every visual of the page |
| Ctrl+Tab | the next open file |
| Ctrl+M | a new page |

The whole window works without a mouse:

| Keys | Do |
|---|---|
| Ctrl+F6, Ctrl+Shift+F6 | go to the next, the previous part of the window |
| Tab, the arrows | move inside that part |
| Alt or F10 | show a letter on each tab and button; type it to press the button |
| Shift+F10, or the Menu key | open the menu of a right click |
| Shift+F10 on a field of a visual, **Move to** | put it in another well |
| Tab to a table of the Model view, then the arrows | move it; faster with Shift |
| Ctrl+Right, then the arrows | go through the points of a visual, in focus mode too; Enter selects one |
| Ctrl+Shift+[ and Ctrl+Shift+] in a formula | fold the block the cursor is in, unfold it |

Screen readers get a name for every control. The app was heard with Orca on Linux, not yet with Narrator, NVDA,
JAWS or VoiceOver.

## Settings

**File › Options and settings › Options**, or the gear at the top. The pages under **GLOBAL** are yours and hold for
every file; those under **CURRENT FILE** are saved in the report. The box at the top searches all of them, and
nothing changes before **OK**.

| Setting | Page | At first |
|---|---|---|
| Language of the window | Global › Regional settings | the system's; English when there is no translation |
| Save automatically, for `.pbip` projects | Global › Save and recover | off |
| Proxy | Global › Network | the system's ([a company's proxy](guide/proxy.md)) |
| What is kept to open faster, how to remove it, and what else is on the disk | Global › Kept on this computer | on |
| Style of the logo | Global › Appearance | Modern |
| Relationships found by themselves, date tables | Current file › Data load | as the file says |
| Privacy between sources | Current file › Privacy | as the file says |
| Fewer queries while filtering | Current file › Query reduction | as the file says |
| Formulas laid out as they are saved | Global › Report settings | off |
| What readers may export | Current file › Report settings | as the file says |

An option of Power BI Desktop that BIcraft does not apply is listed as a note on its page, with the reason.

Passwords and accounts of data sources are in **File › Options and settings › Data source settings**
([signing in](guide/sign-in.md)).

### Where settings live

| | Settings | Unsaved work kept for a crash | Kept to open faster |
|---|---|---|---|
| Windows | `%APPDATA%\BIcraft` | `%LOCALAPPDATA%\bicraft` | `%LOCALAPPDATA%\bicraft` |
| macOS | `~/Library/Application Support/BIcraft` | the same | `~/Library/Caches/BIcraft` |
| Linux | `~/.config/bicraft` | `~/.local/state/bicraft` | `~/.cache/bicraft` |
| Portable | `data/config` | `data/state` | `data/cache` |

`bicraft-cli folders` prints the folders in use.

**Memory.** BIcraft takes at most three quarters of the memory your computer has left. A question, a save or a refresh that
needs more is refused with a message, and your work stays open: close other programs, filter the question, or leave out
columns of many values. To choose another limit, set the environment variable `BICRAFT_MEMORY_LIMIT` before you start
BIcraft (`2G`, `512M`).

**Portable copy.** An empty file named `portable` beside the program keeps everything in a `data` folder there, as the
`-portable.zip` download does. Accounts are the exception: they stay with your user on the computer.

## Start it from a command line

```sh needs-app
bicraft Sales.pbix                                   # open a file
bicraft Sales.pbip --lang fr                         # in French
bicraft --server https://bi.example.com --workspace sales
bicraft Sales.pbix --play 20s                        # full screen, the pages turning
bicraft Sales.pbix --render window.png --size 1440x900   # a picture of the window, without opening it
```

| Option | Does |
|---|---|
| `--lang TAG` | the language of this window |
| `--server URL --workspace NAME` | opens a workspace of a server; the token is read from `BICRAFT_SERVER_TOKEN` |
| `--play TIME` | turns the pages by themselves (`20s`, `2m`, `1h`) |
| `--render FILE.png` | draws the window into a picture; with `--size WxH`, `--scale N` |
| `--renderer gl` | draws with OpenGL, for a graphics card that shows a blank or broken window |
| `--control PORT` | lets a script or an agent drive the window ([how](dev/interface.md#the-control-channel)) |
| `--register`, `--unregister` | Windows: adds or removes the Start menu entry and "Open with" |

## Each system

- **Windows 10 or later.** `bicraft --register`, run once from the folder where the program stays, adds it to the Start
  menu and to "Open with". It never replaces Power BI Desktop as the program that opens `.pbix` files.
- **Linux**, with glibc 2.34 or later: Ubuntu 22.04 and newer, Debian 13, Fedora 45, Arch and Rocky Linux 9 were tried. `install.sh`,
  in the archive, adds the menu entry and the file types. If the AppImage does not start for want of FUSE, give it
  `--appimage-extract-and-run`. A minimal system may lack a few
  [packages](dev/interface.md#what-each-distribution-needs), which the app then names.
- **macOS 11 or later.** The first start has to be [allowed once](install.md). A double click on a report in Finder does not open it in BIcraft: drop it on the window, or use File › Open.

## Limits

- On a server, the app signs in with a token only; signing in with a company account works in the browser.
- **Save automatically** is for `.pbip` projects: a `.pbix` is written whole each time.
- There is no version for Linux without glibc (Alpine).
- What differs from Power BI Desktop is in [what is not finished](limits.md).

How the app is built, each pane in detail and its automation: [the app, for developers](dev/interface.md#one-interface-two-shells).
