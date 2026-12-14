# Warnings and precautions

> [!WARNING]
> Sigil Edit is not for clinical use. Verify every object you edited with it
> in your clinical system before it is used clinically.

## What is never sent anywhere

- Sigil Edit makes no network request of its own. Your files are read and
  written on your computer only.
- Links, such as the tag info card's links to the DICOM Standard, open in
  your browser only when you click one.
- The web build loads only its own files, and no request carries file
  content.
- The one way data leaves your computer through Sigil Edit is **agent
  access**: values an agent reads go to its model provider. It is off until
  you turn it on, and identifying values are masked unless you unmask them.

## De-identification limits

- Pixel data is never changed: text burned into images stays.
- Private elements are always removed; structure names are kept unless you
  choose otherwise.
- A site's UID root can still say where the data came from.
- Check the copies and the change report before you share them.

## Undo and recovery

- Every edit is pending until you save, and **Edit › Undo** (Ctrl+Z) takes
  it back. Saving clears the undo history.
- A save is all or nothing, and keeps backups of the originals by default.
  Sigil Edit never deletes backups or change logs: delete them yourself when
  you no longer need them.
- After a crash, the next start offers the pending edits back, and finishes
  or rolls back an interrupted save.

## Your data on your computer

The recovery file, the save journal, change logs, de-identification reports
and saved replacement values hold patient data. They are kept in your own
user account's data folder, readable only by you. A compliance report or
change log you export holds what you exported: check it before you share
it.

## Edits that need care

- **Write invalid value anyway…** writes a value that breaks the Standard.
- Changing a UID breaks references in files that are not open, and a
  DICOMDIR that is not rebuilt.
- Changing a plan's angles, isocentre or MU makes its doses stale; the
  inspector and the save dialog say so.
- Changing Transfer Syntax UID (0002,0010) changes how a file is read.
