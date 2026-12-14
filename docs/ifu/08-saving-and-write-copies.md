# Saving and write copies

Nothing is written to a DICOM file until you save. **Pending changes**, in
the inspector, lists every edit; **Review & save…** there opens the save
dialog, and **Discard** drops them.

## Save in place

**File › Save** (Ctrl+S) opens *Save changes*. It says how many files in how
many folders will be overwritten, before anything is written.

![Save changes, saving in place](images/save-dialog.png)

- **Backups.** *Keep backups of the originals* is on by default, and always
  on when more than one file changes. Backups go in
  `.sigiledit-backups/<date>` in the folder the saved files share, or in a
  folder you choose. Sigil Edit never deletes a backup.
- **All or nothing.** Each file is written to a temporary file beside it and
  read back to check it, the originals are backed up, and only then are the
  new files swapped in. If any step fails, no file changes.
- **Changed on disk.** A file changed by another program since it was opened
  is not overwritten until you choose *Reload and re-apply edits* or
  *Overwrite anyway*.
- **UIDs.** *Keep existing UIDs* is chosen each time. *New SOP Instance UIDs
  for edited files* gives each edited file a new SOP Instance UID and updates
  the references to it in the open files.
- **DICOMDIR.** When an edit changes a UID while a DICOMDIR is open, the
  dialog warns that it will no longer match; *Rebuild DICOMDIR* writes it
  again with the save.
- **Dry run.** The *Dry run* column shows exactly what will be written: each
  file, each tag, and the change log. **File › Dry Run…** opens the dialog
  at it.

Saving clears the undo history. Every save writes a **change log**, one row
per changed tag, with its old and new value and whether you or an agent made
it. With *Also export it as CSV and JSON* ticked, it is written next to the
backups too. **File › Export Change Log…** writes the last save's log to a
folder you pick.

## Write copies

**File › Write Copies…** (Ctrl+Shift+S) opens the same dialog in *Write
copies* mode, which leaves the opened files as they are.

![Save changes, writing copies](images/write-copies.png)

- **Output folder**, where the copies go.
- **Folder layout:** *Patient / Study / Series*, each file named by the *File
  names* pattern such as `{Modality}_{SOPInstanceUID}.dcm`, or *Mirror
  source*, each file at its own path.
- **If a file exists:** rename, skip or overwrite.
- **Also copy the N unedited files**, off by default.
- With files selected in the patient tree, only those are copied.

The copies are written and checked in a hidden folder first, then moved in;
if any step fails, the output folder is left as it was. Write Copies never
writes a DICOMDIR. Files opened from a zip archive can only be written as
copies.

## After a crash

On the desktop, Sigil Edit keeps the list of pending edits (never a copy of
a file) in a recovery file while edits are pending. After a crash, the next
start offers them back in *Recover unsaved edits*. A save that was
interrupted is finished, or rolled back from its backups, at the next start,
which says which in *Interrupted save*.
