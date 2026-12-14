<!-- The known limitations of this version of SigilEdit, one bullet each, for
  the reader of the Instructions for Use. The IFU's Known limitations section
  is generated from this file (`cargo run -p ifu -- update`), and the release
  note quotes it. Plain words, no internals. -->

- SigilEdit is not a medical device. Verify every object it edited in your
  clinical system before you use it clinically.
- SigilEdit never changes pixel data. De-identify cannot remove text burned
  into images: it names the files that may hold such text, and still writes
  them.
- De-identify always removes private elements, and keeps structure names
  unless you untick *Keep structure names*. Check the copies and the change
  report before you share them.
- When a UID changes, only references in the files that are open are
  updated. References in files that are not open still point at the old UID.
- Saving clears the undo history. After Write Copies, the pending edits are
  dropped and the open files show as they are on disk.
- Write Copies never writes a DICOMDIR. Files opened from a zip archive can
  only be written as copies.
- Menu items for features that are not built yet are shown but disabled.
  The menu list in this document marks them *not yet available*.
- On macOS, opening a file from Finder or dropping it on the Dock icon
  starts SigilEdit without opening the file. Use File › Open, or drop the
  file onto the window.
- Graphics and the beam's-eye view need a graphics adapter. On a computer
  with none, not even a software one, the views stay black; tags can still
  be edited.
- The web build runs in Chrome and Edge only. It keeps no settings, no
  recovery file and no change log, shows the statement at every start, and
  has no De-identify, agent access, job history, exports or links to the
  DICOM Standard.
- The tag info card shows a citation of the DICOM Standard, with a link,
  instead of the Standard's own wording of each definition.
- The Windows installer and the macOS disk image do not include
  `sigiledit-mcp`, the program an agent's MCP client starts for agent
  access; it is built from the Sigil Edit sources.
- The app and this document are in English only.
- Early signed releases for Windows may show a Microsoft Defender
  SmartScreen warning until the signing identity has built up reputation.
