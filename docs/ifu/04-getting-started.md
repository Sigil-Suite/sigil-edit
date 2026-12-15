# Getting started

## The first start

The first time Sigil Edit starts, it shows the "Not for clinical use"
statement. Tick **I understand that SigilEdit is not for clinical use** and
choose **Accept and continue**, or **Quit**. You are asked again only when a
new major version is installed. The web build asks at every start. The
statement links to these instructions.

![The first-launch statement](images/first-launch.png)

## Opening files

- **File › Open File…** (Ctrl+O) opens DICOM files or zip archives.
- **File › Open Folder…** (Ctrl+Shift+O) opens every DICOM file in a folder
  and the folders inside it.
- **File › Open DICOMDIR…** opens the files a DICOMDIR lists.
- On the desktop you can also drop files or folders onto the window.

Opening reads only each file's header, so a large folder opens quickly.
Pixel data is read only when Graphics shows it. Files that are not DICOM are
skipped, and a dialog lists them.

## The workspace

![The workspace, labelled: 1 menu bar, 2 patient panel, 3 view tabs, 4 tag panel, 5 inspector, 6 status bar](images/workspace.png)

1. **The menu bar.** On Windows and in the web build it is part of the
   window, drawn in the app's theme; on macOS it is the system's menu bar,
   and shortcuts use Cmd for Ctrl.
2. **The patient panel.** The open files as a tree: patient, study, series
   and file. Click a row to select it, Shift + click to select a range, and
   Ctrl + click (Cmd + click on macOS) to add or remove one row. Right-click
   a row, or press the Menu key or Shift+F10, for its menu.
3. **The view tabs.** Tag Tree (Ctrl+1), Graphics (Ctrl+2), Beam's-Eye View
   (Ctrl+3), Compliance (Ctrl+4) and Reference Graph (Ctrl+5), always in
   this order. No tab can be closed, so the shortcuts never change.
4. **The tag panel.** The tags of the file selected, one row each, with its
   tag, name, VR, VM, length and value. Sequences open and close with their
   caret.
5. **The inspector.** For an RT Plan, RT Structure Set or RT Dose, a summary
   view of it; and **Pending changes**, every edit not yet saved.
6. **The status bar.** What is open and selected, the frame-of-reference
   check, and the agent access status.

View › Patient Panel (Ctrl+B) and View › Inspector Panel (Ctrl+I) hide and
show the side panels. Drag their edges to resize them; Window › Reset Panel
Layout puts them back.

## The row menu

The patient tree's right-click menu acts on every file the selection
covers: bulk edit, Regenerate UIDs…, Close, De-identify…, Check compliance…,
Compare… (with two files selected) and Show in folder (on the desktop).

![The patient tree's right-click menu on a series](images/tree-menu.png)

## Theme

View › Dark Theme, Light Theme and Match System Theme choose the theme, as
does the moon and sun switch at the top right. Sigil Edit remembers the
choice in its settings file (see [Troubleshooting](#troubleshooting)), and
the first-launch statement uses it too.

## Closing and quitting

**File › Close Patient** (Ctrl+W), or **Close** in the row menu, closes the
patients, studies and series selected. If they have pending edits, Sigil
Edit asks first: **Discard** closes them and drops the edits, **Cancel**
keeps everything open, and **Save…** is offered when those are all the
edits pending. **File › Exit** (Alt+F4) quits, and asks first in the same
way while edits are pending. The web build has no Exit: close the tab.
Closing writes nothing.

## Help

- **Help › Instructions for Use** opens this document: in your browser on
  the desktop, in a new tab in the web build. It needs no network.
- **Help › Not for Clinical Use Statement** shows the statement.
- **Help › About SigilEdit** shows the version, the statement, the licence,
  the *Made with Slint* attribution and *Built by Sigil Factory*, which
  links to the Sigil Factory site.
