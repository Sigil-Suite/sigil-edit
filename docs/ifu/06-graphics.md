# Graphics

**View › Graphics** (Ctrl+2) shows the image series selected, or the first,
in four views: axial, coronal and sagittal, and 3D. Choose another series in
the Layers panel's select. Pixel data is read when the tab first shows a
series, so the first look can take a few seconds.

![Graphics with the head-and-neck CT, its 49 structures and its dose](images/graphics.png)

- **Moving around.** Scroll or drag the slider to change slice, drag to
  move the crosshair, and use the toolbar or the keys on each view's
  shortcut card (**?**) to zoom, pan and set the window and level, which the
  2D views share.
- **Structures.** The RT Structure Set on the series is drawn in its colours.
  Each row's box shows or hides it; **Show all** and **Hide all** act on
  every row. Click a name to select it, Shift + click for a range, Ctrl +
  click (Cmd + click) for one more.
- **Dose.** The RT Dose is drawn as isodose lines, a colour wash, or both,
  in % or Gy. **Edit levels…** changes the levels.
- **Plan.** The plan's beams are drawn where they cross each view. The
  stepper steps the selected beam through its control points.
- **Frame of reference.** Structures, dose and plan are drawn only on a
  series that shares their Frame of Reference. The Layers panel and the
  status bar say when one does not.
- **3D view.** The volume is drawn as a slab projection, MIP, MinIP or
  Average, through the whole volume (**Full**) or a slab of 5 to 50 mm, with
  the box, the slice shown and the structures, dose and beams. Shift + drag
  sets its own window and level. When the volume cannot be drawn, a note at
  the top of the view says why, starting *Volume not drawn*: for example
  when the graphics device refuses it. The rest of the view still draws.
- **Linked selection.** Clicking a contour or isodose line selects its tags
  in the tag table, and the Linked tags panel shows them.

Drawing never changes a tag. Pixel data is decoded for display only, and is
never written.
