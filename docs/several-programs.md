# One file, several programs

A report open in BIcraft can be changed by something else: another window, an agent, the command line, Power BI
Desktop, Git, a folder kept in step by a cloud service. Nobody's work is lost without being told.

## What you see

- **The other program saved, you changed nothing**: the window shows the new version by itself, and says so at the
  bottom.
- **You both changed different things**: its changes come in beside yours. Yours are still unsaved; saving keeps both.
  Undo takes back your edits, not the other program's.
- **You both changed the same thing**, such as one measure: the window names it and asks. **Keep mine** or
  **Take theirs** settles it, and the other program's other changes come in; **Save as** keeps yours under another name;
  **Later** decides nothing.
- **The file cannot be read for a moment** (Git is changing branch, a cloud folder is copying): the window keeps what
  it had, says so, and tries again.

It is the same in the app and in the browser on a server, for who edits. What another program does shows once it has saved, and
a project once Git or the cloud folder has finished writing it. BIcraft does not lock a file while it is open.

## From the command line or an agent

A save is refused when the file changed since it was read. Three ways on:

| Do | With |
|---|---|
| Bring the other changes in, then save | `file.take_changes`, then `file.save` |
| The same, when both changed one thing | `file.take_changes {"keep": "mine"}` or `"theirs"` |
| Replace the file | `file.save {"overwrite": true}` |
| Keep both files | `file.save_as {"path": "Other.pbip"}` |

`file.inspect` answers `changed_on_disk` when the file is no longer what was read.

## Good to know

- In a cloud folder, a conflict may leave a copy such as `page-LAPTOP.json` in a project. BIcraft names these files
  when it opens the project and never removes them: somebody's work may be in them.
- A `.pbix` that was moved or deleted is written again at the next save, with a warning. A project is not: save it
  under another name.
- After a Git merge that left conflict markers, the project opens again once they are settled
  ([merging](diff.md#merge-two-branches)).

## Limits

- This was tried on Linux; not yet on Windows with Power BI Desktop holding the file, with a real cloud folder, nor
  from two computers on a shared folder.
- A model imported from a workbook or from a `.vpax` file is followed only until you change something in it.

People who edit one workspace of a server share one session: see
[working at the same time](server/web-deployment.md#people-working-at-the-same-time). Every case and its test:
[several programs, for developers](dev/several-programs.md).
