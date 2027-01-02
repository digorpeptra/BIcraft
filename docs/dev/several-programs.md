# One file, several programs: how

What a person sees and does: [one file, several programs](../several-programs.md). What this page was before, with the trial of two versions side by side: [the history](../history/several-programs.md).
Code: `crates/engine/src/take_changes.rs`, `disk.rs` and `watch.rs`, `crates/env/src/changes.rs` and `placed.rs`, `crates/ui/src/other_program.rs`.

The rule: **nobody's work is lost without being told, and nobody is asked for nothing.**

## What happens

- **Each program has its own copy.** An open file is read into memory; what the others do shows only once
  they save.
- **A save never goes over a change it has not seen.** `file.save`, and `model.refresh` of a PBIX, compare
  the file with what the session read or wrote last, and refuse ([recovery.md](recovery.md#saves-that-are-cut-short)).
  What it wrote is noted from the files as they were before they took their place (`crates/env/src/placed.rs`), never from
  what is there afterwards. The last look is taken once everything is on the disk, just before the renames, and each file
  of a project once more before its own: one that changed meanwhile stays, and those already replaced are put back.
- **The size and the time of a file are not trusted alone** where they say too little: a file written less than three
  seconds before it was read (some disks count in steps of two seconds), one of a clock ahead, and any PBIX are
  compared by what they hold too, a PBIX by the directory at its end.
- **Programs that share no temporary folder** (two containers on one volume, two users) see on Linux and macOS that a save
  is in progress by a lock on the file it writes (`<name>.bicraft-tmp`), or on `.bicraft-save.held` beside a project, there for the
  time of the save, and wait for it.
- **`file.take_changes` puts both together.** It reads the file as it is now, compares it by object (tables,
  measures, pages, visuals and their properties) with what the session read or saved last, and makes what
  changed in it part of the session. The unsaved edits stay, unsaved. Undo goes on taking back the session's
  own edits and leaves the other program's (`edit.undo {anyone: true}` takes those back too).
- **What both changed is chosen.** `file.take_changes {keep: "mine"}`, `"theirs"`, or `{keep: {"<place>": "mine"}}` for each
  thing, by the place the refusal names it: the rest of the other program's changes comes in.
- **It is refused, and nothing moves,** when both sides changed the same thing and nobody chose, when together they would not
  hold (a measure edited here to use one removed there, a table named here like a query added there), or when the file does not read as it is now. The message names the thing.
- **The rows of a large PBIX stay in its file.** When another program replaced it, the rows the session read are gone with
  it: saving under another name, or over the file, writes the session's model and report with the rows the file has now,
  and says so.
- **The window does it by itself.** The app looks at its files every 150 ms, every second once nothing has moved for a minute, and
  waits until they have been still for 300 ms (`watch.rs`). A project that is being written is waited for longer: 1.5 s once its files were seen
  in two states, or when a change came in less than 5 s before, and 10 s while Git holds its lock (`.git/index.lock`, that of the worktree too). It asks only when it was refused because both changed the same thing. A file that
  does not read is told once, tried again for about a minute, and read at its next change.
- **The window of a server does it too.** `serve` looks each second at the files of the sessions an editor's open page shows
  (`crates/mcp/src/http/outside.rs`), once more before it says anything, and the snapshot then has `view.changed_outside`: the window runs `file.take_changes` itself, once for each change,
  and asks when both changed the same thing. A session that is busy is looked at the next time. Readers are not told: they read the saved file.
- **The files that count** are the project's own. `.pbi` (data kept on this machine), hidden files
  (`.git`, `.DS_Store`, an editor's swap file), `desktop.ini`, `Thumbs.db` and `~$…` are nobody's change.

## The cases

`T` is `crates/engine/tests/files/take_changes_tests.rs`, `W`
`apps/bicraft-desktop/src/tests/other_program_tests.rs` (the window), `D`
`crates/engine/tests/files/disk_tests.rs`, `C` `apps/bicraft-cli/tests/crash.rs` (processes of `bicraft-cli`),
`S` `crates/mcp/tests/http_docviews.rs` (`serve`). `T` and `D` try a project, a PBIX and a `model.bim`.

| Who | What happens | What each sees and is told | On the disk at the end | Test |
|---|---|---|---|---|
| App and command line or agent | They save another measure while the app has an unsaved one | The app shows both, says so, asks nothing | Both, once the app saves | `W` `changes_of_another_program_come_in_beside_the_unsaved_ones`, `T` `both_sides_changes_are_kept_and_saved` |
| App and command line or agent | They save, the app has nothing unsaved | The app shows the file as it is now; Undo still takes back the app's earlier edits | Theirs | `T` `without_unsaved_edits_the_file_is_read_again_and_undo_stays` |
| App and command line or agent | Both changed the same measure | The app keeps its own, names the measure and asks | Theirs, until the app is told to write over it | `W` `both_changed_the_same_measure_and_the_window_asks`, `T` `a_change_of_the_same_thing_is_refused_and_nothing_moves` |
| App and command line or agent | One removes a measure the other's edit uses | Refused, with the broken formula named | Theirs | `T` `an_edit_of_what_the_other_program_removed_is_refused` |
| App and command line or agent | One changes pages, the other measures | Both are there | Both | `T` `the_pages_of_one_and_the_measures_of_the_other_come_together` |
| App and command line or agent | Both changed the DAX query or TMDL script tabs | One side's come in; both sides': refused | Theirs | `T` `the_query_tabs_come_in_or_stay` |
| App and command line | A PBIX's rows are replaced by the other | The app's visuals read the new rows | The new rows and the app's edits | `T` `new_rows_of_a_pbix_come_in` |
| App and command line | A project is refreshed by the other | The app's visuals read the new rows; a save is not refused | The new rows | `T` `the_rows_of_a_project_refreshed_elsewhere_come_in` |
| Two apps | Each edits, then they save in turn | The second takes the first's in, then saves; the first takes the second's in | Both | `W` `two_windows_end_with_both_edits` |
| Two agents over MCP | They save without having looked | The second save is refused; `file.take_changes`, then save | Every change either was told is saved | `C` `two_programs_taking_each_others_changes_end_with_all_of_them`, `two_programs_saving_one_project_never_lose_a_save` |
| Two of BIcraft's programs on a project | One opens it, takes its changes in or saves it at the moment the other saves | It waits for the other's save, then reads it whole; of two saves the second is told that the file changed | One save, whole | `crates/engine/tests/files/while_saving_tests.rs` |
| Git, Power BI Desktop or a synchronising client, and BIcraft | It takes a folder of the project away while BIcraft lists it | An opening reads the project again (three times, 0.1 s apart); a save is told that the file changed | Theirs | the same file |
| Two tabs on `serve`, and a program beside the server | The second tab saves; then a program changes the file on the server's disk | Refused (`file_conflict`, then the changed file), taken in, saved | All three | `S` `a_second_save_goes_through_once_the_others_changes_are_in` |
| An editor's page on `serve`, and a program beside the server | The program saves while the page has unsaved edits | The page brings its changes in and says so, before any save | Both, once the page saves | `S` `an_editor_hears_that_another_program_changed_the_file`, `crates/ui/src/tests/reading_ui_tests.rs` `a_file_changed_beside_the_server_is_brought_in` |
| Git | A checkout writes a project in several moments | Nothing until it has ended, then the whole of it | The branch's | `watch.rs` `a_checkout_is_waited_for`, `a_project_written_slowly_comes_in_whole` |
| Readers on `serve` | Any of them saves | The saved file, whole, at their next request | – | `crates/mcp/tests/http_roles.rs` `read_only_servers_share_a_folder_and_write_nothing` |
| Synchronised folder | The same file is fetched again, or the system writes files of its own beside it | Nothing: no question, no refused save | The app's edits, once saved | `T` `a_file_that_holds_what_it_held_asks_nothing` |
| Synchronised folder | The file is there half-written for a moment | The error, and what the app had; then both, by itself | Both, once saved | `W` `a_file_that_does_not_read_for_a_moment_costs_nothing`, `T` `a_file_that_does_not_read_leaves_the_session_as_it_was` |
| Synchronised folder | It keeps the copy of a conflict (`page-LAPTOP.json`, `pages (Ana's conflicted copy).json`) in the project | At each opening, which files they are, since somebody's work may be in them. A table's copy makes the model unreadable, and the error names both files | The copies stay; a save never removes them | `T` `the_copies_of_a_conflict_are_said_and_kept` |
| Synchronised folder | The file is removed or renamed | The app keeps what it had. A PBIX or `model.bim` is written again at the next save, with a warning; a project is refused | The file again, or nothing | `D` `a_file_moved_away_is_written_again_and_a_project_is_not_half_made` |
| Git | A checkout takes the project away, then brings another version | The error, and what the app had; then the other version with the app's edits | The branch's, and the edits once saved | `W` `a_checkout_takes_the_project_away_and_brings_another` |
| Git | A merge leaves its conflict markers in a file | The file does not read: as above, until the conflict is settled | Git's | `T` `a_file_that_does_not_read_leaves_the_session_as_it_was` |
| Any that waits for nobody | It saves while BIcraft writes, between two of its files, or just after | Told at that save, or at the next one | Its work, whole | `crates/engine/tests/files/lost_saves_tests.rs`, `crates/env/src/changes.rs` |
| Two of BIcraft's programs and Git | Drawn orders of edits, saves and checkouts, each program stopped at drawn steps | Every refusal says why; what was typed is offered back | All that was ever saved | `crates/engine/tests/files/two_programs_tests.rs` |
| Any | The app stops after the changes came in | The next start offers its edits, on the file as the other left it | The other's | `T` `a_crash_after_it_offers_the_edits_beside_the_other_programs` |
| Any | A save of a project is cut short | The next opening finishes it or takes it back, and says so | One save, whole | [recovery.md](recovery.md#saves-that-are-cut-short) |

People who edit one workspace of `serve` together share one session, which is another matter:
[web-deployment.md](web-deployment.md#concurrency-on-one-workspace).

## What is assumed or left

- **Windows** with Power BI Desktop holding the file was not tried. Assumed there: a file another program holds open without sharing refuses to be read or
  replaced; reading is tried again as above, a replacement for one second, after which the save fails with nothing
  changed. Power BI Desktop is expected to hold an open PBIX, so that BIcraft can neither replace it nor
  see it change until Desktop has saved.
- **A model imported from another kind of file** (`.xlsx`, `.pbids`, M text, a `.vpax`) is a new model: the app
  reads the file again only as long as nothing was done in it.
- **What only the programs themselves can settle** (Desktop with the project open, a cloud folder, two machines on a
  shared folder) is in [gaps-open.md](../gaps-open.md#g684-one-file-several-programs-at-once-what-is-left-2026-12-24).
