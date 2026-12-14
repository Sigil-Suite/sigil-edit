# De-identify

**File › De-identify…** writes de-identified copies of a patient's files,
following the DICOM PS3.15 Annex E Basic Profile. The originals are only
read: there is no way to de-identify in place. The web build has no
De-identify.

![De-identify, for the head-and-neck patient](images/de-identify.png)

1. **Scope.** *Whole patient*, the current patient; or the files selected in
   the patient tree. A selection that spans patients de-identifies each
   patient on its own, each with its own pseudonym.
2. **Options.** Seven of the profile's options, all off at first.
   *Keep structure names (not part of the Basic profile)* is on: it keeps
   ROI Name (3006,0026), which the Basic Profile would empty. The dialog says
   so. *Clean Descriptors* wins over it.
3. **Replacement values.** Patient Name and Patient ID start as a pseudonym,
   such as `ANON-0001`. Patient's Birth Date, the **date offset** in whole
   days and the other replaced attributes can be typed. *Save these values
   for this patient* keeps them for the next time.
4. **UIDs.** *Regenerate UIDs, and update every reference to them in the
   copies* gives the copies new UIDs, consistently.
5. **Output folder** and the **dry run**, worked out again after every
   change, with its warnings.

**Write N de-identified copies** writes the copies as
`‹Patient ID›/Study n/Series n ‹Modality›/…`, and a change report beside the
output folder, `‹output›-report.json` and `‹output›-report.csv`, listing for
each file every tag removed, replaced, emptied or shifted and every UID
replaced. A file that cannot be fully de-identified is not written, and the
dialog says why. A run is all or nothing: if it fails or is cancelled,
nothing is left behind.

> [!WARNING]
> De-identification has limits. Sigil Edit never changes pixel data, so text
> burned into an image stays: files whose Burned In Annotation is YES, and
> secondary capture, ultrasound and RT image files, are named in the dialog
> and still written. Private elements are always removed. Structure names
> are kept unless you choose otherwise, and may identify a patient. Check
> the copies and the report before you share them.
