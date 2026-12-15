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
- **View › Reference Graph** (Ctrl+5) goes to the Reference graph tab, the
  fifth view tab, after Compliance. It is always there and cannot be closed.
  It draws the open objects and their references as a graph, an arrow from
  each object to what it refers to.

The graph groups the objects that share a Frame of Reference. With two or
more patients open, it draws one labelled section per patient, with the
patient's name and Patient ID as the patient tree shows them and that
patient's broken references, in the patient tree's order. No arrow is drawn
from one patient's objects to another's. An object that is not open is
drawn with a dashed red border in the group of the object that refers to
it, beside that object; one referred to from two patients is drawn in each.
The summary under the graph has a line per patient.

![The reference graph with two patients, the second patient's plan referring to a structure set that is not open](images/reference-graph.png)

References in files that are not open are never updated.
