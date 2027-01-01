# Recovery and automatic saving

BIcraft notes each edit as you make it, so a crash, a closed window or a power cut does not lose your work. It can also
save a project by itself.

## After a crash

1. Start BIcraft. **File › Home** lists the files that have edits you had not saved.
2. Open the file. A window says how many edits were kept, and when.
3. Choose **Recover** to have them back, **Discard** to forget them, or **Later**.

If one edit cannot be made again (another version of BIcraft made it, or the file changed), the others are not lost: a
window names it, and **Leave it out and go on** brings back those after it. You can also save first and go on later.

The edits come back unsaved: look, then save. Undo takes them back one by one. A report you never saved is listed as
**New model, never saved**, and opens in a tab of its own.

At the bottom of the window, **Recovery: 12 edits** says how many edits are noted at this moment. If it says
**Recovery journal: error**, the edits are not being noted: save now.

Closing a tab with **Close without saving** forgets its edits.

## Save automatically

**File › Info › Save automatically** saves every few minutes, or a few seconds after your last edit. It is off at
first, and it is for projects (`.pbip`): a `.pbix` is written whole each time, so it is left to you.

## If a save is interrupted

The file on the disk is the old one or the new one, never half of each. A project is made of many files: if the
program stops in the middle, the next opening finishes the save or takes it back, and says so. If a file cannot be
written (disk full, file in use), nothing changes and the message names it.

If another program changed the file since you opened it, the save does not overwrite it
([one file, several programs](several-programs.md)).

## Settings

| Setting | Where | At first |
|---|---|---|
| Save automatically | **File › Info**, or **Options › Save and recover** | off; every N minutes, or 5 seconds to 1 hour after the last edit |
| Folder of the noted edits | the variable `BICRAFT_RECOVERY_DIR` | see below |
| On a server, note the edits | `bicraft-cli serve --recovery-dir DIR` | off |
| On a server, let people save automatically | `bicraft-cli serve --allow-autosave` | off |

| System | Folder |
|---|---|
| Windows | `%LOCALAPPDATA%\bicraft\recovery` |
| macOS | `~/Library/Application Support/BIcraft/recovery` |
| Linux | `~/.local/state/bicraft/recovery` |

These files hold your formulas, names and typed values. They stay on your computer (or on the server) and are sent
nowhere. Deleting the folder forgets every edit that was not saved.

## Limits

- The app and a server given a folder note edits. `bicraft-cli` and an agent over `bicraft-cli mcp` do not.
- When the file changed after the edits were made, they are made again on the file as it is now, so nothing that
  somebody else saved is lost. An edit that no longer fits is named, and left out if you say so.
- A folder of data files that has moved cannot come back with the edits: the tables that read it stay empty until
  you refresh.

What is written, how it is played back and what it costs: [recovery, for developers](dev/recovery.md).
