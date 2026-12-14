# Tag tree and editing

## Reading tags

The Tag Tree tab (Ctrl+1) shows the file selected in the patient tree.
**Edit › Search Tags** (Ctrl+F) filters the rows by tag, name or value.
**View › Expand All Sequences** and **Collapse All Sequences** open or close
every sequence. Click a row to open its **tag info card**, with the
attribute's definition from the bundled DICOM Standard, where it is defined,
and any warning about its value; **View › Auto-open Tag Info** turns that
off. A warning that has an obvious fix offers **Fix**.

## Editing a value

Select a row and press Enter, or double-click its value, and type. Under the
field, Sigil Edit shows the VR, its length limit and the count as you type,
or why the value cannot be stored. Press Enter to keep it, Esc to cancel.

![Editing the plan's Series Description in place](images/edit-value.png)

- A value that breaks its VR is blocked. Where the Standard allows it,
  **Write invalid value anyway…** keeps it as typed, after you confirm; the
  change log records that it was written against a warning.
- A value the file's character set cannot hold offers **Switch file to
  UTF-8 (ISO_IR 192)…**.
- Changing Transfer Syntax UID (0002,0010) shows a warning first.

Nothing is written to the file yet: the edit is **pending**. Its row shows
the old and new value, its series in the patient tree has a dot, and it is
listed under **Pending changes** in the inspector. **Edit › Undo** (Ctrl+Z)
and **Redo** (Ctrl+Y) step through the edits.

## Adding and removing

- **Edit › Add Element…** (Ins) adds an element: type a name, keyword or tag
  and pick it from the dictionary. One already present is dimmed, a retired
  one is marked. **Private element…** adds a private element under a
  creator, new or existing.
- **Edit › Add Missing Attributes…** lists the required attributes the file
  lacks, to add them in one step.
- **Edit › Delete Element** (Del) removes the element selected.
- In a sequence, **Add Item** (Ctrl+Shift+Ins), **Remove Item**
  (Ctrl+Shift+Del), **Move Item Up** (Alt+Up) and **Move Item Down**
  (Alt+Down) change its items.
- **Copy** (Ctrl+C) and **Paste** (Ctrl+V) copy elements between files.

![Edit › Add Element…, searching the dictionary](images/add-element.png)

## RT views in the inspector

For an RT Plan the inspector lists its beams with their angles and MU, for
an RT Structure Set its structures, and for an RT Dose its grid. Selecting a
row there selects its item in the tag table. The plan view changes beam
angles, the isocentre and MU, and the structure set view renames and
recolours structures, each as one pending edit. A change to a plan's
geometry or MU marks its doses as no longer matching it.
