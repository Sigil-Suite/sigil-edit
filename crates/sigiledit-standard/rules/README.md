# Hand-coded rules

These files are compiled into `sigiledit-standard`, like the datasets in
`../data`, but they are written by hand: the Standard states these rules in
prose and tables that are not worth extracting. They are not written by
`standard-extract`. Each file has the same shape as a dataset (`dataset`,
`edition`, `part`, `tables`, `rows`, one row per line), and its rows follow
the schema in `src/schema.rs`.

They hold no text quoted from the DICOM Standard or the IHE-RO Technical
Framework: our own summaries, reasons and expressions, with citations. The
sentence each condition rule codes is in `../text/rule_conditions.json`,
and each IHE-RO requirement as the Technical Framework words it in
`../text/ihe_ro.json`, both written by hand and keyed by the rule's key.
That folder is left out of the public repository and compiled in only with
the crate's `standard-text` feature, until NEMA and IHE International give
permission to reproduce the text; see "The Standard's text" in
`../data/README.md`. Without it, a warning of an IHE-RO rule gives the
rule's citation and `summary`, and the app links the citation to the
document.

| File | Holds | From | Used by |
| --- | --- | --- | --- |
| `vr.json` | For each of the 34 VRs: maximum length and its unit, character repertoire, format, unit size of a binary value, whether it takes several values, padding | PS3.5 Table 6.2-1 | `vr` |
| `charsets.json` | Each Specific Character Set Defined Term, and the default repertoire (term `""`, key `(default)`): description, whether it has code extensions, and each character set it designates with its code element, ISO registration, escape sequence and codec | PS3.3 Tables C.12-2 to C.12-5 | `charset` |
| `conditions.json` | The condition of each 1C and 2C attribute row of the modules and macros of the eight IODs of `CONDITION_IODS`, functional group macros included: an expression or the reason it is not checkable (its sentence is in `../text/rule_conditions.json`) | The Attribute Description cells of PS3.3 module and macro tables | `condition` |
| `references.json` | The reference map: each place in the scoped IODs where an attribute holds the UID of another SOP Instance, Series, Study or Frame of Reference, and which | PS3.3 module and macro tables | `references` |
| `reference_exclusions.json` | The reference map's candidates left out of it: each attribute row, with the reason | PS3.3 module and macro tables | `reference_exclusions` |
| `ihe_ro.json` | Each content requirement the IHE-RO profiles BRTO-II, MMRO-III and TPPC place on a DICOM object: its profile, IODs, attribute, section and summary, and an expression or the reason it is not checkable (its wording is in `../text/ihe_ro.json`) | IHE-RO Technical Framework Rev. 3.0, see [IHE-RO rules](#ihe-ro-rules) | `profile` |

## Citations

Every row has a `source` of `edition`, `part` and `xml_id`:

- a VR rule cites the paragraph of its VR in the first column of Table
  6.2-1, such as the `DS` of the `DS Decimal String` cell;
- a character-set term cites the paragraph of its Defined Term cell; the
  default repertoire cites the `none` of Table C.12-2's first row;
- a condition rule cites the attribute's row: the `xml_id` of its `modules`
  row (the first cell of the row), in the table that defines it, which is
  also the `xml_id` of its rows in `../data/worklist_1c2c.json`. Its `id` is
  that `modules` row's key, such as
  `C.8-50|(300A,00B0)/(300A,0111)/(300A,011E)`.
- a row of the reference map, and a reference exclusion, cite their
  attribute's row in the same way: the `xml_id` of its `modules` row in the
  table that defines it. A map row is one place of that attribute, so every
  place of one macro row cites the same `xml_id`; an exclusion's `id` is the
  `modules` row's key, such as `10-11|(0008,1150)`, and covers every place.

`standard-extract extract` checks the rules before it writes anything, and
refuses to run if:

- a citation names another edition, or an `xml:id` that is not in the cited
  part, or not in the row's `table`;
- the VRs of `vr.json` are not those of Table 6.2-1, in its order (FL comes
  before FD there), each citing its own cell;
- the terms of `charsets.json` are not those of Tables C.12-2 to C.12-5, in
  their order, each with its table's code elements, ISO registrations and
  escape sequences.

The crate's unit tests check the files against their schema. How the
reference map is curated, and listed again for a new edition, is in
`../data/README.md`.

`extract` also writes `../text/sources.json`, the text at every `xml:id`
these files cite, and a unit test (with `standard-text`) fails if it does
not list every citation:
after adding, removing or re-citing a rule, run `extract` again. When the pin
moves to a new edition, follow "To move to a new edition" and "Edition diff"
in `../data/README.md`: a citation the new edition no longer has fails
`extract` and is fixed here by hand, and the edition diff lists every rule
whose source text changed, to be re-reviewed in that pull request.

## Choices where PS3.5 leaves room

- **Lengths** are counted in the unit Table 6.2-1 states: characters for LO,
  LT, PN, SH and ST, bytes for the others (UC, UR and UT included, whose
  limit is 2³²−2 bytes). PN's 64 characters apply to each component group.
- **Several values.** All the VRs but LT, ST, UT, UR, SQ and the binary
  OB, OD, OF, OL, OV, OW and UN take values separated by `\`.
- **Padding** is a trailing space, or NUL for UI, and is not part of the
  value. Empty values pass: whether a value may be empty is the element's
  rule (its Type and VM), not the VR's.
- **Typed binary values.** US, SS, UL, SL, UV and SV are typed as decimal
  integers in their range, FL and FD as finite decimal numbers (not `NaN` or
  `inf`), and AT as `(gggg,eeee)`, `gggg,eeee` or `ggggeeee`.
- **UR** is checked for the characters of RFC 3986 Section 2, not parsed as
  a full URI.

## Character sets

- **Codecs.** Each set names the code that reads and writes it. The
  single-byte sets are tables in `src/charset/single_byte.rs`, following the
  ISO-IR registrations of Table C.12-2: ISO-IR 126 (Greek) and ISO-IR 138
  (Hebrew) as first registered, without the characters ISO 8859-7:2003 and
  ISO 8859-8:1999 added (which ISO-IR 227 and 198 register); ISO-IR 166
  (Thai) with A0H, as Table C.12-2's count of 88 includes it.
- **JIS X 0201 Roman (ISO-IR 14)**, the G0 set of `ISO_IR 13`, has ¥ at 5CH
  and ‾ at 7EH. It is read and written as ASCII: PS3.5 keeps 5CH as the
  value delimiter whatever G0 holds, and other toolkits read these bytes as
  `\` and `~`, so existing text reads the same.
- **Strictness.** An unknown term, or a term without code extensions given
  with other values, is an error, and no decoder is guessed. An empty value
  1 followed by other values is `ISO 2022 IR 6`.
- **Multi-byte sets** use the `encoding_rs` crate, in `src/charset/multi_byte.rs`.
  - Each 94×94 set (`jis_x0208`, `jis_x0212`, `ks_x1001`, `gb2312`) is a
    table read once from EUC-JP, EUC-KR or GBK. It is limited to its
    national standard: the rows that standard uses, with private-use
    characters and the cells GBK and GB 18030 add to GB 2312 left out. The
    tests check the sizes: JIS X 0208 6879, JIS X 0212 6067, GB 2312 7445,
    and KS X 1001 8224 plus the € and ® that KS X 1001:1998 added.
  - Six JIS X 0208 cells in rows 1 and 2 read as JIS maps them (for
    example 〜 U+301C), not as Windows code page 932 does (～ U+FF5E). Only
    the JIS characters are written: the six Windows characters are reported
    as not encodable, so no value reads back as other characters than were
    written. GB 2312 keeps
    the characters GB 18030 maps (· U+00B7 and — U+2014), so Chinese text
    reads the same under `ISO 2022 IR 58`, `GBK` and `GB18030`.
  - `gb18030` and `gbk` are read and written whole, with the calls that
    report an error rather than put in a replacement character. GBK is
    checked to be two-byte GBK first, because `encoding_rs` reads GBK as
    GB 18030. € is not encodable in `gbk`: `encoding_rs` would write it as
    code page 936's single byte 80H, which two-byte GBK does not have. It is
    A2E3H in `gb18030`.

## Condition rules

`conditions.json` has one rule per 1C or 2C attribute row (one per cited
`xml_id`), wherever its table is included, and a rule for every row of
`../data/worklist_1c2c.json`: 491 rules, 372 coded and 119 not checkable.
SE-11 wrote the 189 of the RT Plan IOD (`A.20.3-1`), its shared modules and
their macros included: 111 coded and 78 not checkable. SE-12 wrote the 302
that RT Structure Set, RT Dose, CT Image, MR Image, Enhanced MR Image, PET
Image and NM Image add, functional group macros included: 261 coded and 41
not checkable. An IOD reuses the rule of every row it shares with another.
A unit test fails if a worklist row has no rule, and checks these counts.
A rule has:

- `id`, `table` and `source`: the attribute's row, as above;
- its sentence or sentences of the description that state the condition,
  copied as `descriptions` gives them, are not in the rule but in
  `../text/rule_conditions.json`, keyed by the rule's key (its `xml_id`); a
  unit test, with `standard-text`, fails unless every rule has one and it is
  in the worklist row's description;
- `status`: `coded` or `not_checkable`;
- `expr`: the expression, or `null` when not checkable. The field is always
  written;
- `reason`: why the rule is not checkable, naming the part of the condition
  that is not; empty when coded.

A rule with a missing or unknown field, an unknown operation, `compare` or
status does not load, and `Dataset::violations` refuses a coded rule
without an expression or with a reason, a rule that is not checkable with
an expression or without a reason, a malformed path, and two rules citing
one `xml_id`. The pull request's review is the second person's check of
each rule against its sentence; nothing about it is stored on the rule.

### Expressions

An expression is an object whose `op` is one of:

| `op` | Fields | True when |
| --- | --- | --- |
| `present` | `path` | the attribute is there, with or without a value |
| `equals` | `path`, `value`, `position` | a value is `value` (0: any value; n: Value n) |
| `value_count` | `path`, `compare` (`at_least`, `at_most`, `exactly`), `count` | the number of values, or of items of a sequence, compares so with `count`; an absent attribute has 0 |
| `any_item` | `path`, `expr` | some item of the sequence makes `expr` true |
| `and`, `or` | `exprs`, two or more | every one, or at least one, is true |
| `not` | `expr` | `expr` is false |

A `path` is anchors then exactly one tag. With no anchor the tag is in the
item that holds the conditional attribute (the top-level data set for a
top-level attribute); each `".."` goes one item up; a single leading `"/"`
starts from the top-level data set. A path never goes down through a
sequence: `any_item` does, and the paths of its `expr` start from each item
it tries. A path whose `..` go above the top-level data set finds nothing,
and a unit test checks that no rule's `..` reach above the shallowest place
its attribute is found.

`equals` compares each value with leading spaces and trailing spaces and
NULs removed, as numbers when both sides read as one (`"2.0"` equals `"2"`),
otherwise as text, case and all. A sequence equals nothing. `any_item` is
false for an absent sequence or one with no items.

### Conventions

- A rule is coded only when its expression decides the whole condition. If
  any part cannot be judged from the file, or cannot be written with these
  operations, the rule is not checkable and its reason names that part.
  Among them: "if known" or "if available", what a referenced Instance
  holds, "if the value changes during the Beam" (which compares Control
  Points), "required by the treatment delivery device", "the last Item",
  membership of a context group, and conditions stated in another section.
- Only the condition under which the attribute is required is coded. "May
  be present otherwise" and "shall not be present otherwise" are not.
- "X is greater than zero" and "X is non-zero", for a count that cannot be
  negative, are written as `X` having a value that is not 0:
  `and(value_count(X) at_least 1, not(equals(X, "0")))`.
- "X has a Value", "is non-null" and "non-zero length" are
  `value_count(X) at_least 1`; "is zero-length" (or "zero length") is
  `and(present(X), value_count(X) exactly 0)`.
- "X is absent" or "not present" is `not(present(X))`. "Present and
  equals V" is just `equals(X, V)`.
- "Sequence S is (code)" or "contains (code)" is
  `any_item(S, and(equals((0008,0100), value), equals((0008,0102), scheme)))`.
- "Required for the first Item of sequence S" would use S's Type 1 index
  attribute where the Standard defines one, such as Control Point Index
  (300A,0112) = 0. No rule needs it on its own: every such condition also
  says "or if … changes during Beam" and is not checkable.
- "Module M is present" would be written as `present` of a Type 1 top-level
  attribute only M has, named here. No rule needs it yet.
- "X equals other than V" or "is other than V" is `X` having a value that
  is none of them: `and(value_count(X) at_least 1, not(equals(X, V)), …)`.
  "X is not V" is just `not(equals(X, V))`, true when `X` is absent.
- "X is greater than 1", for an unsigned integer such as Samples per Pixel
  (0028,0002) or Number of Frames (0028,0008), is `X` having a value that is
  neither 0 nor 1.
- "Value n is V" is `equals(X, V, n)`; "X contains V" or "includes V", for a
  multi-valued `X`, is `equals(X, V, 0)`. "Sequence S has more than one
  Item" is `value_count(S) at_least 2`.
- An attribute of the image, such as SOP Class UID (0008,0016), Image Type
  (0008,0008) or Pixel Data (7FE0,0010), is read from the top level (`"/"`)
  by a rule whose attribute is in a sequence. "SOP Class UID is not one of
  U1, U2 …" is `and(not(equals(/ SOP Class UID, U1)), …)`.
- A value of an AT attribute, such as Frame Increment Pointer (0028,0009)
  or Dimension Index Pointer (0020,9165), is compared as the tag it holds
  written `(gggg,eeee)` with upper-case hexadecimal digits: "Frame Increment
  Pointer includes the Tag for Detector Vector (0054,0020)" is
  `equals(/ (0028,0009), "(0054,0020)", 0)`. An `AttributeTree` gives AT
  values in that form. "Used as a dimension index" is an item of Dimension
  Index Sequence (0020,9222) whose Dimension Index Pointer is the
  attribute's tag.
- "The attribute's own Value is V", such as "Required if the Value is not
  TIME" or "if Lossy Compression has been performed", is not checkable:
  only the attribute itself would record it.

#### Functional groups

The macros of a functional group sit in an item of the Shared Functional
Groups Sequence (5200,9229) or of the Per-Frame Functional Groups Sequence
(5200,9230). The worklist's `path` of a functional group row starts inside
that item, so a `..` from the attribute's item reaches it after one `..` per
sequence of the `path`, and the attribute is one item deeper than its `path`
says.

- "X of this Frame", where `X` is in another macro's sequence `S` (Frame
  Type (0008,9007) is in MR Image Frame Type Sequence (0018,9226), the frame
  type macro of Enhanced MR, the only scoped IOD with functional groups),
  is the `or` of:
  - `any_item(.. … S, …)`: `S` in the same functional group item;
  - `any_item(/ (5200,9229), any_item(S, …))`: `S` in the Shared group,
    which applies to every Frame;
  - when `S` is in neither, `any_item(/ (5200,9230), any_item(S, …))`: the
    attribute is then in the Shared group, so it applies to every Frame and
    is required if any Frame meets the condition.
- "Frame Type … of this Frame" for an attribute outside the functional
  groups, as in the CT macros of the CT Image IOD's Multi-energy CT
  Acquisition Sequence (0018,9362), is any Frame's, through CT Image Frame
  Type Sequence (0018,9329) in either group: the attribute applies to every
  Frame. A CT Image has no Frame Type, so its Image Type decides.
- "Functional Group Sequence S is present", not "of this Frame", is `S` in
  any item of either group.
- A condition that names an attribute without saying "of this Frame", such
  as Volumetric Properties (0008,9206) for Pixel Spacing, reads it at the
  top level, where the image's own value is.
- Whether a macro is in the Shared or the Per-Frame group, whether a Frame
  has Per-Frame Functional Groups, and what the attribute a pointer names is
  or where it is, are not checkable.

### Fixtures

Each coded rule has one fixture where its condition holds and one where it
does not, in `src/condition/fixtures.json`, which only the unit tests read.
A fixture gives the rule's `id`, `at` (the sequences and item indices from
the top-level data set to the item that holds the attribute, at one of the
places the worklist gives) and two data sets, `holds` and `fails`: objects
from a tag to an array of strings (values) or of objects (items). For a
functional group macro, `at` starts with the functional group item, such as
`["(5200,9230)",0]`, then follows the macro's sequence. The test fails if a
coded rule of any scoped IOD has no fixture, or two, if a fixture names a
rule that is not coded or is not at one of its attribute's places, or if
the rule does not give `true` on `holds` and `false` on `fails`.

The compliance checks (SE-40, `sigiledit-model`'s `compliance` module)
evaluate these rules on real files. The synthetic corpus does not get one
file per fixture: it has one known-bad file whose 1C condition holds,
`broken/missing_type1c/rtplan.dcm` (Final Cumulative Meterset Weight
removed from a beam), and its known-good files meet every coded rule whose
condition holds in them.

## IHE-RO rules

`ihe_ro.json` holds the content checks of requirement 13.1: one rule for
each requirement the IHE-RO profiles BRTO-II, MMRO-III and TPPC place on a
DICOM object. It is not drawn from the DICOM Standard, so it does not cite
an `xml_id` and `standard-extract` neither reads nor checks it; its rules
cite a section of the IHE-RO Technical Framework instead. It reuses the
expressions, statuses and conventions of the condition rules above, but an
expression states what must hold, not when an attribute is required.

### Pinned source

The rules come from the three volumes of the IHE Radiation Oncology (RO)
Technical Framework, Revision 3.0, Final Text, published 5 September 2025,
and from nothing else: no Trial Implementation supplement or other
revision. BRTO-II is chapter 3 of Volume 1, MMRO-III chapter 4 and TPPC
chapter 5; Volumes 2 and 3 hold the transactions and content they cite. The
documents are not committed. Each is at
`https://www.ihe.net/uploadedFiles/Documents/Radiation_Oncology/` under its
file name.

| Document | Title | Revision | Date | File | Pages | SHA-256 |
| --- | --- | --- | --- | --- | --- | --- |
| RO TF-1 | IHE Radiation Oncology (RO) Technical Framework, Volume 1 (IHE RO TF-1): Profiles | 3.0 Final Text | 2025-09-05 | `IHE_RO_TF_Rev3-0_Vol1_FT_2025-09-05.pdf` | 67 | `0049e006e4a90899b6f211ac8d99b8066fb73aed437cae6f700e117f8f0b82e4` |
| RO TF-2 | IHE Radiation Oncology (RO) Technical Framework, Volume 2 (IHE RO TF-2): Transactions | 3.0 Final Text | 2025-09-05 | `IHE_RO_TF_Rev3-0_Vol2_FT_2025-09-05.pdf` | 130 | `14ebd13c4125535fa49a50491f70006d7c7016ca91a62eff90e73150991fd7b1` |
| RO TF-3 | IHE Radiation Oncology (RO) Technical Framework, Volume 3 (IHE RO TF-3): Content Modules | 3.0 Final Text | 2025-09-05 | `IHE_RO_TF_Rev3-0_Vol3_FT_2025-09-05.pdf` | 106 | `d658f3a376712b5799a54b9338fa45a9b9dace2bcf54a662538ffcbf57a57b06` |

*Pages* is the `/Count` of each file's page tree, which is also the number
printed on its last page; every page, read one at a time, has text and
prints its own number (checked again on 8 December 2026). A unit test
checks that this table names the three documents the rules cite, each with
a SHA-256. To move to a new revision, pin its files here and
review every rule against it.

### What a rule holds

- `id`: the profile and the rule's number in it, such as `TPPC:042`. Each
  profile's rules are numbered from 1 in the order of the documents
  (Volume 1, 2, 3, then by section).
- `profile`: `BRTO-II`, `MMRO-III` or `TPPC`.
- `iods`: the PS3.3 IODs the requirement applies to, by the label of their
  module table in `../data/iods.json`, such as `A.20.3-1` for RT Plan. One
  rule names every IOD a section sets the requirement on.
- `path`: the attribute the requirement is about, as the tags of its
  sequences from the top-level data set and then its own.
- `table` and `section`: the document (`RO TF-1`, `RO TF-2` or `RO TF-3`)
  and its section, such as `7.4.4.1.2`; a warning cites them as
  *IHE-RO TPPC · RO TF-3 § 7.4.4.1.2*.
- the requirement as the document writes it, its sentence or its table row
  written as attribute, tag, requirement type and note, is not in the rule
  but in `../text/ihe_ro.json`, keyed by the rule's `id`. Only breaks of
  line and of word that the PDF layout adds are mended. A unit test, with
  `standard-text`, fails unless every rule has one.
- `summary`: the requirement in one line, in our own words, as a warning
  names it, and as the app shows it where the wording is not bundled.
- `status`, `expr` and `reason`, as for a condition rule.

The dataset's `edition` is the DICOM edition whose IOD labels and tags the
rules use, and every row is stamped with it. A rule with a missing or
unknown field, an unknown profile, operation, `compare` or status does not
load, and `Dataset::violations` refuses a rule without an IOD, attribute or
section, an id of another profile, and the coded and not-checkable rules a
condition rule's checks refuse. A unit test checks that every IOD is in
`../data/iods.json` and holds the rule's attribute.

### Which requirements are rules

A profile's requirements are those of the RO TF-1 chapter on it, the RO
TF-2 transactions its actors take part in, and the RO TF-3 IOD and module
sections those cite:

| Profile | RO TF-1 | RO TF-2 | RO TF-3 IODs | RO TF-3 modules |
| --- | --- | --- | --- | --- |
| BRTO-II | 3 | 3.1 to 3.13 | 7.3.2.2.1, 7.3.2.2.4 and 7.3.2.2.5 (RT Plan and RT Ion Plan), 7.3.3.2.3 (CT Image), 7.3.4.1.1 (RT Structure Set), 7.3.5.1.1 (RT Dose) | 7.4.1.1.1, 7.4.1.2.1, 7.4.1.3.1 to 7.4.1.3.3, 7.4.1.4.1, 7.4.1.5.1, 7.4.1.7.1, 7.4.3.1.1, 7.4.3.2.1, 7.4.3.3.2, 7.4.3.3.4, 7.4.3.4.1 to 7.4.3.4.4, 7.4.4.4.1, 7.4.6.2.1, 7.4.6.2.2, 7.4.8.1.1, 7.4.8.2.1, 7.4.8.2.2, 7.4.8.3.1, 7.4.13.1.1 to 7.4.13.4.1 |
| MMRO-III | 4 | 3.14 to 3.18 | 7.3.4.1.2 (RT Structure Set), 7.3.10.1.1 (Spatial Registration) | 7.4.1.1.1, 7.4.1.2.1, 7.4.1.4.1, 7.4.1.5.1, 7.4.1.7.1, 7.4.8.1.1, 7.4.8.3.1, 7.4.8.3.2, 7.4.10.1.1 |
| TPPC | 5 | 3.19 to 3.46 | 7.3.2.1.1 (RT Plan) | 7.4.1.1.1, 7.4.1.2.1, 7.4.1.4.1, 7.4.1.5.1, 7.4.1.6.1, 7.4.1.7.1, 7.4.3.1.1, 7.4.3.2.1, 7.4.3.3.2, 7.4.4.1.1 to 7.4.4.1.14, 7.4.4.2.1, 7.4.4.3.1 to 7.4.4.3.4 |

- Many of RO TF-3's references are broken ("Error! Reference source not
  found." or "See Section 0"). A broken reference is read as citing its
  module's content section when the module has only one, or when the row
  names the option the section is titled after (Feet First, Decubitus). So
  TPPC's RT Plan cites the base content of Patient, General Study, RT
  Series, Frame of Reference, General Equipment, RT General Plan and SOP
  Common, and the RT Structure Sets cite 7.4.8.1.1. A broken reference to a
  module with several sections cites none: MMRO-III's ROI Contour, and
  TPPC's RT Patient Setup, which cites the section 7.4.5.3.1 that does not
  exist. 7.4.8.3.1 applies to BRTO-II because it names the BRTO Profile, and
  to MMRO-III because 7.4.8.3.2 extends it; 7.4.3.3.4 applies to BRTO-II
  because it names it. BRTO-II's Geometric Plan IOD gives its RT Patient
  Setup Module as "See below" with nothing below; it is read as the same
  options as the Dosimetric Plan's.
- A requirement is one constraint on the object. A table row of a module
  gives one for its requirement type when that is an IHE extension (`R+`,
  `R+*`, `RC+`), that the attribute is present with a value, and one for
  each constraint its note adds (a value, a number of items, absence, a
  match with another object). An IOD table gives one for each module whose
  IHE-RO usage is stronger than DICOM's. A sentence of RO TF-1 or RO TF-2
  that places a requirement on an object gives one; a sentence that repeats
  a requirement a section of RO TF-3 already gives the profile does not.
- Left out, because they are not requirements on an object: rows marked
  `-` (no IHE extension), `O` or `D` (display only); clauses addressed to an
  actor ("shall be handled safely", "may not be ignored", "must not rely
  on", "must accept", "shall be supported"); recommendations ("should");
  and notes that only explain. RO TF-3 7.2's general definitions (copying
  patient, study and Frame of Reference data) are given by the module rules
  that say the same.
- Alternatives. Some sections give alternative tables for one object, of
  which it meets one and does not record which: the fourteen TPPC beam
  techniques (RO TF-3 7.4.4.1.1 to 7.4.4.1.14), the patient orientation
  options of General Series (7.4.1.3), RT Patient Setup (7.4.3.4) and Image
  Plane (7.4.6.2), on-slice and off-slice contouring (7.4.8.2), and
  BRTO-II's Dosimetric and Geometric RT Plans (7.3.2.2). A requirement
  every alternative states alike is one rule, cited to the section that
  holds the alternatives, and is checked whichever applies. A requirement
  of one alternative is a rule of its own, cited to it, and is not
  checkable. So most of TPPC's beam rules are not checkable: the plan does
  not say which technique a beam follows.
- BRTO-II's RT Prescription and RT Fraction Scheme rows (RO TF-3 7.4.3.2.1
  and 7.4.3.3.2) apply to a Dosimetric RT Plan (7.3.2.2.1) and to the RT Ion
  Plan (7.3.2.2.4), which has no Geometric alternative. So each row is two
  rules: one for RT Plan, not checkable, as an RT Plan does not record
  whether it is Dosimetric or Geometric, and one for RT Ion Plan, coded as
  TPPC codes the same row. A row that compares values across the two
  modules (Target Prescription Dose and Beam Dose Type, Referenced Dose
  Reference UID and Dose Reference UID) is one rule for both IODs, not
  checkable for that reason.
- A Beam Modifier table's own count row is checked where the table limits
  it. TPPC's Compensator table (RO TF-3 7.4.4.3.3) applies when Number of
  Compensators (300A,00E0) is 1, and its row "Shall be 1" is checked on any
  beam whose count is greater than zero, so that a beam with two
  compensators fails it; the rows below it apply only when the count is 1.
- MMRO-III's rules read no registration's geometry (requirement 13.1). The
  rows of RO TF-3 7.4.10.1.1 on the Matrix Registration Sequence
  (0070,0309), and the sentences on a registration's transformation, are
  rules that are not checkable, about the Registration Sequence
  (0070,0308). A unit test fails if any rule's `path` or expression reads
  an attribute of the Matrix Registration Sequence (0070,0309) or the
  Deformable Registration Sequence (0064,0002), or nested in them.
- No rule names the Deformable Spatial Registration IOD, and none is
  missing: RO TF-1 4.1 says MMRO-III handles rigid registration only, and
  that deformable registration will be addressed by a separate profile;
  RO TF-2 and RO TF-3 place no requirement on deformable registration.

### Conventions

The condition rules' conventions apply, and also:

- An expression is evaluated at each item that holds, or would hold, the
  rule's attribute: each item reached through the sequences of `path`, the
  top-level data set for a top-level attribute.
- "Present", for `R+`, `R+*` and `RC+`, means present with a value (Type 1):
  `value_count(X) at_least 1`; for a sequence, at least one item.
- A constraint on the value passes when the attribute has no value, which
  its presence rule reports: "Shall be MU" is
  `or(value_count(X) exactly 0, equals(X, "MU"))`. "Zero" compares as a
  number, so `0.0` is zero.
- A module "R" or "M" in an IOD table is checked as the presence of a Type 1
  attribute only it has, named in the rule's `path`, and "Absent" as its
  absence. A module with no Type 1 attribute, such as RT Prescription, is
  not checkable.
- An attribute of a control point that DICOM requires in the first control
  point (Type 1C or 2C, "required for first item"), or that IHE-RO says is
  constant, is required in the item whose Control Point Index (300A,0112)
  is 0. Cumulative Meterset Weight and Referenced Dose Reference Sequence
  are required in every control point.
- A Beam Modifier table (RO TF-3 7.4.4.3) applies to a beam its condition
  holds for, such as Number of Boli greater than zero, read from the beam
  with `..`. Its hard wedge is the wedge whose Wedge Type is STANDARD.
- Not checkable, besides the condition rules' cases: a requirement that
  compares the object with another (a study's other objects, the images a
  structure set or dose is based on, the object it was made from); one that
  needs a tolerance or a numeric bound (">= 1", "within 0.001 radians");
  one that compares values across control points, beams or items ("shall
  be constant", "unique"); one that depends on what the object does not
  record (which beam technique, profile option or kind of RT Plan applies);
  and one about a registration's matrix.
- Where RO TF-3 prints a wrong tag or name, the rule's `path` uses the
  attribute its row means and its text in `../text/ihe_ro.json` keeps the
  print: Referenced SOP
  Class UID printed (0008,1155) is (0008,1150), Referenced Bolus Sequence
  printed (300A,00B0) is (300C,00B0), Pixel Representation printed
  (0016,0103) in RO TF-2 3.16 is (0028,0103), and the third Table Top
  Longitudinal Setup Displacement of 7.4.3.4 is (300A,01D6), Table Top
  Lateral Setup Displacement. Wedge Sequence and its attributes are in each
  beam, as DICOM nests them.
- Three attributes RO TF-3 names are retired, and gone from their IODs, in
  the pinned DICOM edition: Beam Dose Specification Point (300A,0082),
  Contour Offset Vector (3006,0045) and Attached Contours (3006,0049). Their
  rules stay, since an object may still hold them, and the unit test
  accepts them when their sequence is in the IOD.

### Counts

| Profile | Rules | Coded | Not checkable |
| --- | --- | --- | --- |
| BRTO-II | 246 | 109 | 137 |
| MMRO-III | 99 | 37 | 62 |
| TPPC | 407 | 114 | 293 |
| **Total** | **752** | **260** | **492** |

A unit test checks these counts against the file.

### Fixtures

Each coded rule has one fixture in `../src/profile/fixtures.json`, which
only the unit tests read, in the form of the condition fixtures: the rule's
`id`, `at` (the sequences of its `path`, each with item index 0) and two
data sets, `passes`, where the object meets the requirement, and `fails`,
where it does not. The test fails if a coded rule has no fixture, or two,
if a fixture names a rule that is not coded or whose path `at` does not
follow, or if the rule does not give `true` on `passes` and `false` on
`fails`. A rule that is not checkable has no fixture.
