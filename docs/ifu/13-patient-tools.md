# Patient tools

The Tools menu changes which patient files belong to, and their UIDs. Each
is one pending edit, written only when you save.

- **Tools › Merge Patients…** gives the files of several open patients one
  identity: tick the patients to merge and choose the one to keep.
- **Tools › Split Patient…** gives the files selected in the patient tree a
  new Patient ID, and the name, issuer and birth date you type. An ID that is
  already open offers *Move instead*.
- **Tools › Move Files to Patient…** moves the files selected to another open
  patient.

Each shows a preview of every element that changes in each patient's files,
with its current and new value. A difference in Patient's Sex is shown but
not changed, and values that cannot be stored block the command.

![Split Patient, for the plan's files](images/patient-tools.png)

## UIDs and references

- **Tools › Regenerate UIDs…** gives the files selected new SOP Instance,
  Series, Study or Frame of Reference UIDs, and updates every reference to
  them in the open files. Its dry run lists each change first.
- **Tools › Rebuild DICOMDIR…** writes each DICOMDIR opened again with the
  next save in place, listing the files of its folder as saved.
- **Tools › Check References…** lists every open object that refers to a
  file that is not open.
- **View › Reference Graph** (Ctrl+5) draws the open objects and their
  references as a graph.

References in files that are not open are never updated.
