# Compare

**View › Compare Files…**, or **Compare…** in the patient tree's row menu,
compares two files tag by tag.

- **Two files.** Select exactly two files in the patient tree (Ctrl + click
  the second). The first selected is on the left.
- **Before and after.** With one file selected that has pending edits, it
  compares the file on disk with the file as the edits leave it.

![Comparing two slices of the CT](images/compare.png)

Each row shows the element on both sides, marked as the same, different, or
only on one side. *Differences only*, ticked at first, hides the rows that
are the same. Pixel Data is shown as **Not compared** when both files were
read header-first: its bytes were not read, so it may differ even where its
length and frames match. Comparing changes nothing.
