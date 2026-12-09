# Bundled DICOM Standard data

These files are compiled into `sigiledit-standard`. They are extracted from
one pinned edition of the DICOM Standard's DocBook XML by the
`standard-extract` tool (`tools/standard-extract`), and are not edited by
hand.

They hold structured data only: tags, keywords, names, VRs, VMs, Types,
modules and IODs with their usage, enumerated values and defined terms,
UIDs, context group codes and meanings, and table and section labels. Text
quoted from the Standard, or from the IHE-RO Technical Framework, is kept
in `../text`, beside this folder, keyed by the same ids, and compiled in
only with the crate's `standard-text` feature, which is off by default in
every build. NEMA holds the copyright in the Standard's text and IHE
International in the Technical Framework's; until they give permission to
reproduce it, the text folder is left out of the public repository
(`PUBLIC-EXCLUDE` at the repository root lists it) and out of every build
that ships. Without it the app shows where the text is in the Standard (a
citation such as *PS3.3 C.7.1.1, Table C.7-1*, which links to that page on
dicom.nema.org) in its place. See [The Standard's text](#the-standards-text).

| File | Holds | From |
| --- | --- | --- |
| `edition.json` | The edition (2026c), its DocBook address, and a SHA-256 of each XML part used | — |
| `elements.json` | Tag, keyword, name, VR (one or more), VM, retired flag and note | PS3.6 Tables 6-1, 7-1, 8-1 and 9-1 |
| `uids.json` | UID, name, keyword, kind (`sop_class`, `transfer_syntax`, `other`), Table A-1 type, retired flag | PS3.6 Table A-1 |
| `iods.json` | Each IOD's modules and functional group macros: IE, module, the module's table and usage (`M`, `C`, `U`); the text after the usage is in `../text/iod_conditions.json` | PS3.3 Annex A IOD module tables and functional group macro tables |
| `modules.json` | Every row of every module and macro table: attribute (depth, path, tag, name, Type, first CID) or include (the included table, its Baseline CID) | PS3.3 Annex C, and every table its tables include, from Sections 8 and 10 and elsewhere |
| `values.json` | Enumerated values and defined terms per attribute row, each marked `enumerated` or `defined`, with the value position it applies to | The value lists of the PS3.3 module and macro tables |
| `sop_classes.json` | Storage SOP Class UID, name, IOD (its PS3.3 module table) and the modality the IOD fixes | PS3.4 Table B.5-1, with PS3.3 for IOD and modality |
| `deid.json` | Attribute name, tag, Retired and In Std. Comp. IOD flags, the Basic Profile's action code and the code of each of the ten option columns | PS3.15 Table E.1-1 |
| `sections.json` | The label of the section that holds each table of `modules` and `iods`, and the table's `xml:id`, so an attribute is cited as *PS3.3 C.7.1.1, Table C.7-1* and linked to | The sections of PS3.3 |
| `context_groups.json` | Each coded value (coding scheme designator, code value, code meaning) of each context group the RT IODs' modules reference, with the group's name and whether it is extensible; includes of other groups; groups that list no codes | PS3.16 Annex B context group tables |
| `worklist_1c2c.json` | Every 1C and 2C attribute of the IODs whose conditions are hand-coded, at each place it can be: IOD, module, path of tags, Type, and the `xml_id` of the attribute's `modules` row, whose description in `../text/descriptions.json` holds the condition | `iods`, `modules` and `descriptions` of the same run |
| `edition-diff.md` | The edition diff report: what changed in `elements`, `modules` and `deid` since the previous edition, and the rules to re-review, each linked to the text it cites in each edition; it quotes no text, and is never compiled in | `standard-extract diff`, from the dataset files of two editions |
| `../text/descriptions.json` | Quoted text: the definition text of each attribute row of `modules`, as plain paragraphs, keyed as that row; compiled in only with `standard-text` | The Attribute Description cells of the PS3.3 module and macro tables |
| `../text/iod_conditions.json` | Quoted text: the text after the usage letter of each `iods` row that has any, keyed as that row; compiled in only with `standard-text` | The Usage cells of the PS3.3 IOD module tables |
| `../text/sources.json` | Quoted text: the Standard's text at each `xml:id` the hand-coded rules cite, with the rules citing it; never compiled in, read only by the edition diff and the tests with `standard-text` | The table rows of PS3.3 and PS3.5 that `../rules` cites |
| `../rules/vr.json` | Hand-coded: each VR's length, repertoire and format | PS3.5 Table 6.2-1 |
| `../rules/charsets.json` | Hand-coded: each Specific Character Set Defined Term and its character sets | PS3.3 Tables C.12-2 to C.12-5 |
| `../rules/conditions.json` | Hand-coded: the condition of each 1C and 2C attribute row, as an expression or marked not checkable; the sentences it codes are in `../text/rule_conditions.json` | The Attribute Description cells of the PS3.3 module and macro tables |
| `../rules/references.json` | Hand-curated: the reference map, each place in the scoped IODs where an attribute holds the UID of another SOP Instance, Series, Study or Frame of Reference: IOD, module, path of tags, tag, keyword, target, retired flag | The PS3.3 module and macro tables of the scoped IODs |
| `../rules/reference_exclusions.json` | Hand-curated: the reference map's candidates left out of it, each attribute row with the reason | The PS3.3 module and macro tables of the scoped IODs |

The files in `../rules` are written by hand, not by the extractor, and
each row cites its source in the same way; `extract` checks those citations
against the pinned XML. See `../rules/README.md`.

Every row is stamped with the `edition`, its source `table` and the `xml_id`
of its first cell in the DocBook XML (for `values`, of the value's own
entry; for `descriptions`, of the description cell), so each fact links back
to the Standard. A dataset file has the
fields `dataset`, `edition`, `part`, `tables` and `rows`, with one row per
line.

## Modules, IODs and values

A table is named by its label as the Standard prints it, such as `C.8-50`
(the RT Beams Module) or `A.20.3-1` (the RT Plan IOD's module table), never
by its `table_…` `xml:id`, which does not always follow the label.

- **`modules`** keeps each `Include Table …` row as a row of its own, with
  `kind: "include"` and the included table's label; every included table is
  in the dataset. Rows are keyed by table and path of tags:
  `C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)` for Gantry Angle,
  `C.7-1|(0010,2293)|include:8.8-1` for an include, and `#2`, `#3` … for a
  row that repeats a key in its table. `path` holds the enclosing sequences
  within the table, so a row inside an included macro is found by expanding
  the include: `expand_module` and `locate` in the crate do that, placing
  the macro's rows under the sequence the include sits in, and listing a
  recursive include (the SR content tree) once. Rows after an include may
  go on inside the last top-level sequence of the included macro, as in
  Table C.18.5-1.
- A few rows of module tables are free text rather than an attribute or an
  include, and are skipped by name (`FREE_TEXT_ROWS` in the extractor:
  "Any Attribute …" placeholders, headings inside Table 8.8-1, and the
  "Include … Functional Group Macros" rows that `iods` covers). Any other
  row the extractor cannot read fails the extraction.
- **`iods`** has one row per module of each IOD module table, keyed by IOD
  and module table, and one per functional group macro of a multi-frame
  IOD (`kind: "functional_group"`, with no IE, from the IOD's functional
  group macro table). The text after the usage letter, the condition of a
  `C` module or a restriction on an `M` or `U` one, is quoted text, so it is
  in `../text/iod_conditions.json`, keyed as the row (`A.20.3-1|C.8-50`),
  for the rows that have any; `extract` fails if a `C` module has none. 1C
  and 2C conditions of attributes are not here either; they are in the
  attribute's description, at the row's `xml_id`.
- **`values`** reads the lists titled `Enumerated Values` and `Defined Terms`
  in an attribute's description, with `for Value n` giving the position. If
  the description has none, it reads the lists of the section the
  description links to when that section is named after the attribute (the
  General Series Module's Modality and C.7.3.1.1.1), but not of its
  subsections. Lists with a condition in their title ("Enumerated Values if
  …"), retired terms and other lists are not read; `extract` lists them.
  Their terms are not in `values`. On 2026c `extract` reports 84 lists not
  read, under 45 titles; 36 of them have a condition in their title
  ("Enumerated Values if Segmentation Type (0062,0001) is BINARY:",
  "Enumerated Values when Dose Type (3004,0004) = ERROR:"), and the rest
  are qualified otherwise ("Defined Terms for CT:", "Enumerated Values for
  Bit 0 (lsb):"), retired, or not value lists. 28 of the 84, in 13
  attribute rows, are in the attribute descriptions themselves (27 of them
  conditional); the others are in sections the descriptions link to. A
  unit test of the extractor
  (`the_value_lists_values_does_not_read_are_counted`, run with
  `standard-text`) counts those 28 in the bundled `descriptions`.
- **`sop_classes`** takes each class's IOD from the PS3.3 section Table
  B.5-1 links to. The modality is the one enumerated value of Modality
  (0008,0060) in the IOD's Series modules. Where those allow several, as the
  RT Series Module does, `MODALITY_OVERRIDES` in the extractor gives it by
  hand, each citing the RT Series entry for its value: RTPLAN for RT Plan
  and RT Ion Plan, RTDOSE, RTSTRUCT, RTIMAGE, and RTRECORD for the RT
  treatment records. Every other IOD without exactly one value has an empty
  modality, and `extract` lists them.

## Sections

**`sections`** gives, for each table of `modules` and of `iods`, the label of
the nearest section that holds it (`C.7.1.1` for Table C.7-1, `10.15` for
Table 10-18, `A.20.3` for Table A.20.3-1) and the table's own `xml:id`, in
the order of `modules`' tables, then `iods`' tables, each once. It is how
the app cites an attribute in place of text it does not bundle: by part,
section and table, *PS3.3 C.8.8.14, Table C.8-50*, with a link to the table
on the edition's PS3.3 page (`citation_of` in the crate). A table's
attribute is cited by the table that defines it, so an attribute of a
macro, wherever it is included, is cited by the macro's table.

## Descriptions

**`descriptions`** (`../text/descriptions.json`, quoted text) has one row
per attribute row of `modules`, under the
same key (`C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)` for Gantry Angle),
so every `modules` attribute row finds its text. That covers Annex C and the
macro tables it includes from Sections 8 and 10. Include rows have none:
their second cell names a Baseline CID rather than defining anything. A
macro's attribute is described once, in the macro's own table, which is the
row an expanded include points to.

The text is plain, one entry of `paragraphs` per paragraph:

- each `para` is a paragraph, and text around a list nested in one is a
  paragraph of its own;
- an item of a bulleted list starts `- `, of a numbered list `1. `, `2. ` …;
- a value list gives its title (`Enumerated Values:`), then `TERM: text` per
  entry, or just `TERM`;
- a note gives `Note`, then its paragraphs or numbered items;
- a cross-reference is the text the Standard prints for it, such as
  `Section C.8.8.14.13`, `CID 7458`, `Note 5` (an item of a section's
  notes) or a glossary term; subscripts and superscripts are plain text.

The file is in the text folder, and `sigiledit-standard` compiles it in
only with its `standard-text` feature, which is off by default: NEMA's
permission to reproduce the Standard's text is not settled. Without it,
`has_text()` is false and `description` finds nothing, and the app cites
the attribute's table instead (see [Sections](#sections)). The extractor
always writes the file.

## Context groups

**`context_groups`** holds the PS3.16 context groups the RT IODs reference,
and the groups those include. The RT IODs are `RT_IODS` in
`src/schema.rs`: RT Image, RT Dose, RT Structure Set, RT Plan, RT Ion Plan
and the four RT treatment records, not the second-generation RT IODs. A
group is referenced when any cell of any row of those IODs' module tables,
or of a macro table they include, links to it or names it as `CID n` in
its text: a description that names several groups counts each, and an
include row counts its Baseline CID. On 2026c that is 62 groups, one of
them (CID 9545, in Table C.36.2.2.19-1) named without a link, and 108 with
the groups they include.
`extract` prints how many groups that gives and how many their includes add.

Each group is read from its section `sect_CID_n`:

- `group` is the section's title, and `extensible` its `Type:` entry,
  `Extensible` (`true`) or `Non-Extensible` (`false`) in any case. A group
  with codes and no `Type:` fails the extraction.
- The codes come from the first table of the section with the columns
  Coding Scheme Designator, Code Value and Code Meaning, found by header;
  other columns, such as SNOMED-RT ID, are ignored. `table` is the table's
  label, such as `CID 9583`.
- A row is a code (`kind: "code"`, keyed `cid|scheme|value`), or an
  `Include CID n` row (`kind: "include"`, keyed `cid|include:n`), whose group
  is read in turn. Empty cells after the last column are dropped and listed.
  Any other row fails the extraction.
- A group whose section has no table, such as CID 82 (all of UCUM) or
  CID 5001 (countries), is one row of `kind: "unlisted"`, keyed
  `cid|unlisted`, with the section's label and `xml:id`, so a reference to it
  still resolves. Some of these give no `Type:`; their row has no
  `extensible` field, so "not stated" is not read as Non-Extensible, and
  `extract` lists them.
- A code a group lists twice under different meanings, such as SCT 46862004
  in CID 4, is kept, keyed `#2`, and listed.

`context_group_codes` in the crate expands includes, each group once.

## Worklist of 1C and 2C conditions

**`worklist_1c2c`** lists every attribute of Type 1C or 2C in the IODs whose
conditions requirement 8.7 hand-codes: `CONDITION_IODS` in `src/schema.rs`,
which are RT Plan, RT Structure Set, RT Dose, CT Image, MR Image, Enhanced
MR Image, Positron Emission Tomography Image and Nuclear Medicine Image, as
`iods` names them. `extract` builds it from the `iods`, `modules` and
`descriptions` it has just built, without reading PS3.3 again:

- Each module and functional group macro of each IOD is expanded as
  `expand_module` does, and each 1C or 2C attribute is a row, so a macro
  row included at several places is a row per place.
- A row is keyed `iod|module|path`, such as
  `A.20.3-1|C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)` for Gantry Angle in
  the RT Plan, with `#n` when the attribute's `modules` row is a repeat.
  `path` runs from the module's top level through every include. For a
  functional group macro (`kind: "functional_group"`), it runs from the
  functional group item, inside the Shared or Per-Frame Functional Groups
  Sequence.
- `table` and `xml_id` are those of the attribute's own `modules` row, in
  the macro it comes from, so every place of one attribute cites the same
  row. That row is what a rule of `../rules/conditions.json` codes.
- The worklist holds no text. A row's condition text is the attribute's
  whole description, found through its `xml_id` (`worklist_condition` in the
  crate, with `standard-text`), in which the condition is a sentence or two
  among the definition, value lists and notes. It is not cut down to the
  condition sentences because they cannot be told apart reliably: a
  condition may span several sentences, end in a list, be qualified by a
  note, or sit between definition sentences. The condition sentences picked
  by hand for the rules of `../rules/conditions.json` are in
  `../text/rule_conditions.json`.

`extract` fails, rather than leave a row out, if a scoped IOD is not in
`iods` or a 1C or 2C attribute has no description, and prints the counts.
The first run, on 2026c:

| IOD | Rows |
| --- | ---: |
| RT Plan | 2112 |
| RT Structure Set | 2043 |
| RT Dose | 2139 |
| CT Image | 3330 |
| MR Image | 2676 |
| Enhanced MR Image | 3039 |
| Positron Emission Tomography Image | 2842 |
| Nuclear Medicine Image | 2702 |
| **Total** | **20883** |

Many rows are one attribute at many places: the RT Plan's 2112 rows come
from 189 attribute rows; each 1C row of the Code Sequence Macro is at 198
places.

## De-identification

**`deid`** has one row per row of PS3.15 Table E.1-1, keyed by the tag as
the table writes it: `(60xx,3000)` and `(50xx,xxxx)` for repeating groups,
and `(gggg,eeee) where gggg is odd` for the row of private attributes.
Every cell is kept as written:

- the action codes are those of Table E.1-1a, compound ones included, such
  as `X/Z/D` and `X/Z/U*`; any other code fails the extraction;
- an option cell the table leaves blank stays blank (`""`): it means the
  Basic Profile's action applies. The data does not fill it in; applying
  the profile and its options is the de-identification engine's job;
- `retired` and `in_std_comp_iod` are `Y` or `N`, as written.

The extractor checks the table's 15 column headers exactly, so a column
added or renamed in a later edition fails the extraction rather than
shifting codes into the wrong option. It reads every body row, so `deid`
has as many rows as the table.

The schema is the row types in `src/schema.rs`: a file with a missing or
unknown field does not load, and `Dataset::violations` checks formats,
allowed values and uniqueness. The extractor refuses to write a dataset that
breaks the schema, and the crate's unit tests check the bundled files
against it, along with row counts and spot checks such as Gantry Angle
(300A,011E): DS, VM 1, and Type 1C in the Control Point Sequence of the RT
Beams Module.

## Rebuilding the data

The XML is not kept in the repository. Download the pinned parts into a
folder laid out as the Standard publishes it:

```sh
for part in 03 04 05 06 15 16; do
  mkdir -p docbook/part$part
  curl -o docbook/part$part/part$part.xml \
    https://dicom.nema.org/medical/dicom/2026c/source/docbook/part$part/part$part.xml
done
cargo run --release -p standard-extract -- extract docbook
```

`extract` first checks the hand-coded rules' citations against PS3.3 and
PS3.5, then prints what it skipped or could not read (free-text rows, value
lists, IODs without a modality) before it writes, and writes nothing unless
the rules match and every dataset passes its schema.

`extract` refuses a part whose SHA-256 differs from `edition.json` or whose
title names another edition, so the datasets always match the pin.

`extract` also writes the text folder, `../text`, and creates it if it is
missing, as it is in the public repository: `descriptions.json`,
`iod_conditions.json` and `sources.json` from the XML on every run. The two
files kept by hand, `rule_conditions.json` and `ihe_ro.json`, it writes
with no rows only where they are missing, so the crate still builds with
`standard-text`; it never changes one that is there. See
[The Standard's text](#the-standards-text).

To move to a new edition, in the pull request that changes the pin:

1. Pin it: `cargo run -p standard-extract -- pin docbook 2027a`.
2. Re-stamp the citations of the files in `../rules` with the new edition,
   and fix each `xml:id` that `extract` reports as gone or moved (see
   `../rules/README.md`).
3. Extract: `cargo run --release -p standard-extract -- extract docbook`.
4. Get the base branch's data and text, offline from git:

   ```sh
   mkdir -p "$TMPDIR/base"
   git archive <base-branch> crates/sigiledit-standard/data crates/sigiledit-standard/text \
     | tar -x -C "$TMPDIR/base"
   ```

5. Write the edition diff:

   ```sh
   cargo run -p standard-extract -- diff \
     "$TMPDIR/base/crates/sigiledit-standard/data" crates/sigiledit-standard/data
   ```

6. Commit `edition-diff.md` with the datasets.
7. Re-review, in that pull request, every rule the report lists under
   "Hand-coded rules to re-review".

## Edition diff

`edition-diff.md` says what changed since the previous edition.
`standard-extract diff <old-data-dir> <new-data-dir>` writes it into the new
data folder from the dataset files alone, so it runs offline, with no
DocBook XML. It reads each data folder's `sources.json` from the text folder
beside it, so it needs both editions' text folders. It refuses two folders
of the same edition, or a dataset whose edition is not its folder's pin.
The report quotes no text from the Standard: for each rule to re-review it
gives the `xml:id` it cited and the one it is matched to, each linked to
that edition's page of the part on dicom.nema.org, whose HTML keeps the
`xml:id`s as anchors. So it is kept in the data folder, which the public
repository has.

- **`elements`**, **`modules`** and **`deid`**: rows are matched by key, the
  tag, the table and path of tags (with `#n` for a repeat and `include:` for
  an include), and the tag as written. The report lists the rows added and
  removed, with their content, and for each changed row each field that
  differs, old → new. `edition` and `xml_id` are not compared: the edition
  always differs, and a new `xml:id` alone is not a change of content.
- **Hand-coded rules**: `sources.json` holds, for each `xml:id` a rule cites,
  the text of its table row as the Standard prints it, cells joined with
  ` | `, one entry per row where a cell spans rows (the character-set terms).
  A rule is matched by the `xml:id` it cited and listed if the text there
  changed. If the `xml:id` is gone, the rule is listed in any case, with the
  row it is matched to: a row of the new `sources.json` that lists the same
  rule (its VR, its term, its attribute row, or its IOD, module and path),
  else a row at the same table and location (the key of the cited `modules`
  row), else none. If the `xml:id` is still there but no longer lists the
  rule, and another row of the new `sources.json` does, the rule was
  re-cited: it is listed with that row, even when the old text is unchanged.

The report is informational: a changed rule does not fail the build. What
the gate checks is that the report is there: the crate's unit test
`the_edition_diff_report_is_for_the_pinned_edition` fails unless the
report's first line names the edition of `edition.json`. A pull request that
changes the pin therefore cannot pass without a new report, and the gate
runs nothing but its usual tests. With `standard-text`, a unit test also
fails if the report holds any text quoted in the text folder. With only one
edition pinned (2026c), `standard-extract diff --first
crates/sigiledit-standard/data` wrote a report that says there is no earlier
edition.

`sources.json` lists every citation of `../rules`, which a unit test of the
extractor checks with `standard-text`: after a rule is added, removed or
re-cited, run `extract` again to write it.

## Reference map

The reference map, `../rules/references.json`, is **curated by hand**. The
extractor never writes or overwrites it, nor its exclusions
(`../rules/reference_exclusions.json`). It lists, for the IODs of
`REFERENCE_IODS` in `src/schema.rs` (CT Image, MR Image, Positron Emission
Tomography Image, Nuclear Medicine Image, RT Structure Set, RT Plan, RT
Dose, Spatial Registration and Deformable Spatial Registration), every place
where an attribute holds the UID of another object's SOP Instance, or of a
Series, Study or Frame of Reference. Requirements 5.4, 6.1, 6.3 and 6.4 read
it; UID regeneration (6.1) depends on it being complete.

A row is one attribute at one place, keyed as a `worklist_1c2c` row is:
`iod|module|path`, such as `A.20.3-1|C.8-46|(300C,0060)/(0008,1155)` for the
RT Plan's Referenced Structure Set Sequence › Referenced SOP Instance UID.
`path` runs from the top-level data set through every include, attribute
last. `target` is `sop_instance`, `series`, `study` or `frame_of_reference`.
`retired` is PS3.6's flag for the tag. `table` and `source` cite the
attribute's own `modules` row, in the macro it comes from, by edition, PS3.3
and `xml_id`, as condition rules do; `extract` checks each citation against
the pinned PS3.3.

### Candidates

`standard-extract candidates` lists the candidates from `iods.json`,
`modules.json` and `elements.json`, offline, by expanding every module of
every scoped IOD. An attribute is a candidate when PS3.6 gives it VR UI and
either

- (a) its name starts with `Referenced`, at any depth: the story's rule; or
- (b) its name ends with `Study Instance UID`, `Series Instance UID`,
  `SOP Instance UID` or `Frame of Reference UID`, unless it is the object's
  own SOP Instance, Study Instance, Series Instance or Frame of Reference
  UID at the top level. This catches what (a) misses, such as Frame of
  Reference UID inside Referenced Frame of Reference Sequence (3006,0010)
  and Registration Sequence (0070,0308), Series Instance UID inside RT
  Referenced Series Sequence (3006,0014), and Source Frame of Reference UID.

A unit test (`every_candidate_is_mapped_or_excluded` in the extractor)
fails if a candidate is neither in the map nor excluded, if it is both, if a
row of the map is no candidate, or if an exclusion matches no candidate.

### Decisions

- **Exclusions are per attribute row.** An exclusion names a `modules` row
  by its key (`id`) and cites it; it covers every place the row is included.
  A row of the map is one place. So a macro row is either a reference
  wherever it is included, or excluded everywhere; only its target can
  differ by place.
- **Excluded:** the Referenced SOP Class UID (0008,1150) rows, since a class
  UID names a kind of object and regeneration never changes it; UIDs that
  identify something inside an object rather than one of the four targets
  (Referenced Dose Reference UID, Referenced Fiducial UID, Referenced
  Conceptual Volume UID, Referenced Assertion UID); Synchronization Frame of
  Reference UID (0020,0200), the object's own temporal frame, often the
  well-known UTC UID; and Equipment Frame of Reference UID (300A,0675), the
  treatment delivery device's frame, which the device fixes.
- **Study, not instance:** Referenced SOP Instance UID inside RT Referenced
  Study Sequence (3006,0012) holds the referenced Study Instance UID
  (PS3.3 C.8.8.5), so its target is `study`.
- **Instances that are not files** are kept as `sop_instance`: Referenced
  Performed Procedure Step Sequence (MPPS), Referenced Study Sequence and
  Referenced Patient Sequence (Study and Patient Management SOP instances),
  HL7 Structured Document Reference Sequence. Regeneration must still see
  them; a checker of broken references can tell them apart by the
  Referenced SOP Class UID beside them.
- **Retired references** are in the map only where a 2026c PS3.3 table
  still lists them. None of the scoped IODs' tables does, so `retired` is
  false on every row; retired attributes such as Related Frame of Reference
  UID (3006,00C2) have no PS3.3 place to cite.

On 2026c the candidates are 596 places: 330 rows of the map and 266 places
of the 10 excluded rows (245 of them the Referenced SOP Class UID of Table
10-11). The rows of the map, per IOD and target, which a unit test checks:

| IOD | SOP Instance | Series | Study | Frame of Reference |
| --- | ---: | ---: | ---: | ---: |
| CT Image | 35 | 4 | 4 | 0 |
| MR Image | 29 | 4 | 4 | 0 |
| Positron Emission Tomography Image | 31 | 4 | 4 | 0 |
| Nuclear Medicine Image | 28 | 4 | 4 | 0 |
| RT Structure Set | 26 | 6 | 4 | 2 |
| RT Plan | 35 | 3 | 3 | 0 |
| RT Dose | 28 | 3 | 3 | 0 |
| Spatial Registration | 23 | 4 | 4 | 1 |
| Deformable Spatial Registration | 21 | 4 | 4 | 1 |
| **Total** | **256** | **36** | **34** | **4** |

### Listing the candidates again for a new edition

1. Pin the new edition (`pin`) and update the citations of the files in
   `../rules` to it, as for the other rules.
2. Run `extract`, which checks every citation, the map's and its
   exclusions' included, against the new PS3.3, and writes `iods`,
   `modules` and `elements`.
3. List the candidates:

   ```sh
   cargo run -p standard-extract -- candidates
   ```

   Each candidate is printed as `mapped`, `excluded` or `new`, then the
   counts per IOD and target, then a draft row for each `new` one with the
   target its name suggests (or a draft exclusion where the name suggests
   none), then every gap. It writes nothing, and fails while there is a gap.
4. Check each `new` candidate against its PS3.3 table: add its row to
   `references.json` with the right target, or add its attribute row to
   `reference_exclusions.json` with a reason. Delete the rows the command
   reports as no candidate and the exclusions that match none.
5. Update the counts above and in `the_references_have_their_counts`, and
   run the unit tests.

## Cross-check

The [Innolitics dicom-standard](https://github.com/innolitics/dicom-standard)
JSON is a sanity check only and is never shipped. It follows an older
edition than the pin, so its row counts are not expected to match:
`elements` has attributes added since, and Innolitics may lack some.
With its `standard/attributes.json` and `standard/sops.json` downloaded:

```sh
cargo run -p standard-extract -- check attributes.json sops.json
```

compares them tag by tag, without regard to the case of the tag
(`(60xx,3000)` and `(60XX,3000)` are one tag), and lists the tags each side
lacks. It passes when:

- every Innolitics tag is in `elements`, with the same VM;
- every Innolitics SOP Class UID is in `uids` as a SOP class.

Keyword differences are listed but do not fail it, since the Standard
renames keywords, and nor do tags only `elements` has.

Run by hand on 5 Dec 2026 against `innolitics/dicom-standard` master,
before Table 9-1 was added: every Innolitics tag but (0006,0001) was in
`elements` (now added, from Table 9-1) with the same VM; the only keyword
differences were the renamed (003A,0320) and (003A,0325); the only VR
differences were the item and delimitation tags of group FFFE, which have
none; the 268 tags only `elements` had were attributes added since and
repeating-group tags written in another case; and all 175 Innolitics SOP
classes were in `uids`.

## The Standard's text

`../text` holds every string quoted from the DICOM Standard or the IHE-RO
Technical Framework, and nothing else does. Each file keys its text by the
id of the row it belongs to:

| File | Text | Keyed by | Written by |
| --- | --- | --- | --- |
| `descriptions.json` | Each attribute's definition, which also holds each 1C or 2C condition | The `modules` row's key | `extract` |
| `iod_conditions.json` | The text after an IOD module's usage letter | The `iods` row's key | `extract` |
| `sources.json` | The table row at each `xml:id` a hand-coded rule cites | `part\|xml_id` | `extract` |
| `rule_conditions.json` | The sentence each rule of `../rules/conditions.json` codes | The rule's key, its `xml:id` | Hand; `extract` writes it with no rows where it is missing |
| `ihe_ro.json` | Each IHE-RO requirement as the Technical Framework words it | The rule's id in `../rules/ihe_ro.json` | Hand; `extract` writes it with no rows where it is missing |

Each file is a dataset (`dataset`, `edition`, `part`, `tables`, `rows`, a
row per line), checked by the crate's schema like the others; the rows of
`iod_conditions.json`, `rule_conditions.json` and `ihe_ro.json` are
`QuotedText`: `key`, `text`, `edition` and `table`.

`sigiledit-standard` compiles the folder in only with its `standard-text`
feature (`has_text()`), off by default in every crate and every build, the
release and web builds included, since a binary that carries the text
reproduces it as much as the repository does. `sigiledit`,
`sigiledit-model` and `standard-extract` forward the feature. Without it
each lookup (`description_of`, `worklist_condition`, `iod_condition`,
`rule_condition`, `profile_text`) gives `None`, and the app shows a citation
in its place. `PUBLIC-EXCLUDE`, at the repository root, lists the folder,
so the public copy of the repository leaves it out; the public tree builds
and passes every test tier without it, which the pull-request pipeline
proves by deleting it first. `tools/repo-rules` fails a file outside the
folder that reads it without `#[cfg(feature = "standard-text")]`, and a
unit test of the crate, run with the feature, fails if a structured file
holds a string of more than 80 characters quoted in the folder. A unit
test of `standard-extract` fails unless the files of the folder the crate
reads, its tests included, are the files `extract` writes or writes with no
rows: so a tree without the folder can always make it again and build with
`standard-text`. See
*Getting the standards text back* in the root `README.md`.

To build or test with the text, where the folder is present:

```sh
cargo test --workspace --features sigiledit/standard-text,standard-extract/standard-text
cargo run -p sigiledit --features standard-text
```
