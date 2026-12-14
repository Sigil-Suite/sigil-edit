# Compliance

**View › Compliance** (Ctrl+4) checks the files against the DICOM Standard
and the IHE-RO profiles you choose. **Tools › Check Compliance…** (F7) runs
the checks again.

![The Compliance view on the head-and-neck patient](images/compliance.png)

- **Scope:** all open files, the files selected in the patient tree, a
  patient, a study or a series.
- **Profiles:** **Tools › Compliance Profiles** ticks BRTO-II, MMRO-III and
  TPPC, each on its own; none is ticked at first. The bundled DICOM edition
  is always checked.
- **Results:** one row per rule per file, *Passed*, *Failed* or *Not
  checked*, with the rule, a link to the section of the Standard or the
  IHE-RO Technical Framework that states it, the attribute, and **Go to
  tag**. The results follow your pending edits.
- **Warnings** say first what is wrong with the value, then the rule it
  breaks, then where the rule is stated.

## The report

**Export report…** writes the report as `compliance-report.html` and
`compliance-report.csv` to a folder you pick, each stating the DICOM
edition, the profiles and the date. It warns first that a report can contain
patient identifiers, and offers **Leave out patient identifiers**, on by
default: the report then names each object by a label such as *RT Plan 1*,
with no name, ID, birth date, UID, file name or value. No file is replaced.
The web build shows the view, but cannot export.

![Exporting the compliance report, patient identifiers left out](images/compliance-report.png)
