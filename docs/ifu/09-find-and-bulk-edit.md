# Find and bulk edit

## Find in all files

**Edit › Find in All Files…** (Ctrl+Shift+F) searches every open file. Type
the text and press Enter.

![Find in All Files, searching every file for "IMRT"](images/find-in-all-files.png)

- **Match options:** *Aa* matches case, *ab* matches whole words, *.\**
  reads the text as a regular expression.
- **Match in** chooses where to look: *Tag numbers*, *Keywords*, *Values*
  and *Private tags*.
- **Group by** groups the matches by *Value*, *Series* or *File*, and the
  filters narrow them; **Clear filters** shows them all again.
- Tick a group or a file to select its matches. **Edit N selected values…**
  sets them all to one value, in the bulk edit dialog. **Select in tree**
  selects their files in the patient tree, and **Export CSV** writes the
  matches to a file (on the desktop).

Searching changes nothing.

## Bulk edit

**Edit › Bulk Edit Selection…**, or **Bulk Edit Series…**, **Study…** or
**Patient…** in the patient tree's row menu, sets one element in every file
in scope. Type the element's keyword or tag, and the value.

![Bulk edit, setting Institution Name in every file of the CT series](images/bulk-edit.png)

The preview says what will change, which files lack the element and are
skipped, and which values cannot be stored and stay as they are. The button
names how many files change, such as *Set in 176 files*. The whole bulk edit
is one pending edit, undone as one.

## Find and replace

**Edit › Find and Replace…** (Ctrl+H) replaces text in values, in every open
file. Choose **Preview** first: it shows how many values in how many files
change, and which cannot. **Replace** is enabled only once a preview has run,
and any change to the fields clears the preview, so nothing is replaced that
you have not previewed. Private tags are left alone unless you include them.
