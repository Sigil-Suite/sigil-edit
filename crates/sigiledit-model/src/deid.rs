// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The de-identification engine (requirements 7.1 and 7.4): the PS3.15
//! Annex E Basic Application Level Confidentiality Profile and its options,
//! applied attribute by attribute from the bundled `deid` dataset (Table
//! E.1-1), with dates shifted by a fixed whole number of days.
//!
//! [`deidentify`] is a pure function. It takes in-memory files and returns
//! de-identified copies and a list of every change made, each with the
//! file, the element's path and the action applied, never a value. It reads
//! no file, writes none, and changes neither its inputs nor the workspace
//! they came from. The dialog (SE-57) and writing the copies and the change
//! report (SE-58) build on it.
//!
//! # Which action an element gets
//!
//! An element's row is [`sigiledit_standard::deid_row`]'s, which covers the
//! repeating groups such as `(60xx,3000)`; every private element (odd
//! group), Private Creators included, takes the table's one row of private
//! attributes. An element with no row is never changed (no automatic change
//! to another element, rule 4.1), except that a sequence with no row is
//! still entered, so the rows of what it holds apply.
//!
//! 1. **The cell.** The first chosen option, in the table's column order
//!    ([`DeidOption::ALL`]), whose cell in the row is not blank gives the
//!    code. Without one, the Basic Profile's code applies: a blank cell
//!    means Basic, and with no option chosen only Basic applies. Since Full
//!    Dates comes before Modified Dates in that order, *Retain Longitudinal
//!    Temporal Information with Full Dates* wins when both are chosen.
//! 2. **Compound codes** are resolved by the element's Type where it is
//!    ([`AttributeType`]), as Table E.1-1a reads them: keep the element
//!    only when the IOD needs it, and change it as little as it needs.
//!
//!    | Code     | Type 1 | Type 2 | Type 3 |
//!    | -------- | ------ | ------ | ------ |
//!    | `Z/D`    | D      | Z      | Z      |
//!    | `X/Z`    | Z      | Z      | X      |
//!    | `X/D`    | D      | D      | X      |
//!    | `X/Z/D`  | D      | Z      | X      |
//!    | `X/Z/U*` | U      | Z      | X      |
//!
//!    The Type is the strictest (1 before 2 before 3, 1C counting as 1 and
//!    2C as 2) of every place the file's IOD, found by its SOP Class UID,
//!    defines the attribute at that path. An attribute the IOD does not
//!    define there is Type 3. For a file whose SOP Class the bundled
//!    standard does not know, it is the strictest Type of the attribute in
//!    any module.
//! 3. **What each code does.**
//!    - `K` keeps the value.
//!    - `X` removes the element; a sequence goes with all it holds.
//!    - `Z` empties the value; a sequence loses its items.
//!    - `D` puts a dummy value of the VR ([`dummy_for`]); a UID gets a new
//!      one, as `U`.
//!    - `U` gives each UID a new one under `2.25` ([`crate::uids`]),
//!      consistently for the whole run: one old UID gets one new UID in
//!      every file, so Media Storage SOP Instance UID (0002,0003) follows
//!      the SOP Instance UID and references within the copies still match.
//!      Other references are SE-57's, through [`crate::references`].
//!    - `C` (clean) under *Retain Longitudinal Temporal Information with
//!      Modified Dates* shifts a DA or DT by the offset ([`shift_da`],
//!      [`shift_dt`]) and keeps a TM, since a whole-day shift leaves the
//!      time of day as it was. The engine cannot clean free text safely, so
//!      every other `C` empties the value, or removes the element when it is
//!      Type 3. Each such change has [`Code::C`] in its [`Resolved`], so the
//!      dialog can show it. With *Retain Safe Private* this removes private
//!      elements, which have no Type.
//!    - A sequence whose code is not `X` or `Z` is kept, and its items are
//!      entered: each element in them gets its own row's action.
//! 4. **Structure names.** With [`DeidOptions::keep_structure_names`], ROI
//!    Name (3006,0026) is kept ([`ROI_NAME`]), unless *Clean Descriptors*
//!    is chosen, whose `C` then applies. This is not part of PS3.15: Table
//!    E.1-1 gives ROI Name `Z` in the Basic Profile and `C` under Clean
//!    Descriptors, and no option keeps it. SigilEdit offers it because
//!    structure names are rarely identifying and are what makes RT data
//!    usable once de-identified. ROI Description, ROI Generation
//!    Description and ROI Observation Label keep the profile's action. The
//!    kept name has [`Resolved::column`] `None` and cell `K`.
//! 5. **Typed values.** A value in the [`Replacements`] map, by tag,
//!    replaces the profile's value wherever the profile would replace the
//!    element's value (`Z`, `D`, `U`, a shift, or a `C` that empties). It is
//!    stored as given, padded to even length; checking it is the dialog's
//!    job. Where the profile keeps or removes the element it is not used.
//!
//! # Date shifting
//!
//! The offset is a whole number of days, negative or positive. It applies
//! only with *Retain Longitudinal Temporal Information with Modified Dates*
//! chosen, and not with *Full Dates*, which keeps dates as they are. With
//! neither, dates get the Basic Profile's action and the offset is unused.
//! A value that cannot be shifted is listed as [`DeidAction::Failed`] and
//! left as it was; an empty date is listed as kept.
//!
//! # What is never changed
//!
//! Pixel Data (7FE0,0010), Float and Double Float Pixel Data, a value not
//! loaded and encapsulated data, at any depth, are never touched: a file's
//! top-level Pixel Data is byte-identical in its copy. Clean Pixel Data is
//! not an option ([`DeidOption`] has no such column). In a file loaded
//! header-first, what comes after Pixel Data is not in the model, so the
//! engine cannot see it: whoever writes the copy must not take it unchanged
//! from the source.
//!
//! # Failures
//!
//! An element the profile changes but the engine cannot (a deflated file,
//! whose body cannot be edited; a second element with the same tag in one
//! data set; a value that would not fit its length field; a sequence kept as
//! raw bytes, which can be neither entered nor removed) is listed as
//! [`DeidAction::Failed`] and left as it was, never skipped silently. A copy
//! with a failure still holds that element's original value. A second
//! sequence with one tag in a data set cannot be entered either: when it has
//! a row it is listed as failed, and one with no row is left as it was.

pub mod burned_in;
mod dates;
pub mod offset;

use std::collections::HashMap;
use std::sync::OnceLock;

use sigiledit_dicom::{DataSet, DicomFile, EditError, ElementPath, PathStep, Value, Vr};
use sigiledit_standard::schema::DEID_PRIVATE_TAG;
use sigiledit_standard::{DeidOption, DeidRow, TagPattern};

pub use burned_in::{BurnedIn, burned_in};
pub use dates::{shift_da, shift_dt};
pub use offset::{OffsetError, offset_text, parse_offset, random_offset};

use crate::rt::plain;
use crate::uids::{new_uid, random_u128};

/// The no-guarantee statement, word for word as the De-identify dialog
/// shows it (requirement 7). The change report repeats it.
pub const NO_GUARANTEE: &str = "De-identification follows the profile but cannot guarantee that every identifier is removed. Review the output before sharing it.";

/// (3006,0026) ROI Name: what [`DeidOptions::keep_structure_names`] keeps.
pub const ROI_NAME: u32 = 0x3006_0026;
/// ROI Name's tag as Table E.1-1 writes it.
const ROI_NAME_TEXT: &str = "(3006,0026)";

/// (0008,0016) SOP Class UID.
const SOP_CLASS_UID: u32 = 0x0008_0016;
/// Pixel Data, Float Pixel Data and Double Float Pixel Data.
const PIXEL_TAGS: [u32; 3] = [0x7FE0_0010, 0x7FE0_0008, 0x7FE0_0009];

/// Values typed by the user, by tag (group in the high 16 bits), each as the
/// bytes to store. A typed value overrides the profile's wherever the
/// profile replaces the value; see the [module documentation](self).
pub type Replacements = HashMap<u32, Vec<u8>>;

/// The options of a run: one per column of PS3.15 Table E.1-1, all off by
/// default, which is the Basic Profile alone. There is no Clean Pixel Data:
/// SigilEdit never changes pixel data (7.6).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeidOptions {
    /// Retain Safe Private Option.
    pub retain_safe_private: bool,
    /// Retain UIDs Option.
    pub retain_uids: bool,
    /// Retain Device Identity Option.
    pub retain_device_identity: bool,
    /// Retain Institution Identity Option.
    pub retain_institution_identity: bool,
    /// Retain Patient Characteristics Option.
    pub retain_patient_characteristics: bool,
    /// Retain Longitudinal Temporal Information with Full Dates Option.
    pub retain_longitudinal_full_dates: bool,
    /// Retain Longitudinal Temporal Information with Modified Dates Option:
    /// dates are shifted by the run's offset.
    pub retain_longitudinal_modified_dates: bool,
    /// Clean Descriptors Option.
    pub clean_descriptors: bool,
    /// Clean Structured Content Option.
    pub clean_structured_content: bool,
    /// Clean Graphics Option.
    pub clean_graphics: bool,
    /// Whether ROI Name (3006,0026) is kept, though the Basic Profile
    /// empties it: SigilEdit's own choice, not a PS3.15 option (see the
    /// [module documentation](self)). *Clean Descriptors* wins over it.
    /// Off by default, which is the profile as the standard has it.
    pub keep_structure_names: bool,
    /// Whether the run regenerates UIDs and rewrites every reference to them
    /// (SE-57's choice, 7.7). The engine does not act on it; it only refuses
    /// it together with *Retain UIDs* ([`DeidOptions::validate`]).
    pub regenerate_uids: bool,
}

impl DeidOptions {
    /// The options with each of `chosen` on.
    pub fn with(chosen: &[DeidOption]) -> Self {
        let mut options = Self::default();
        for &option in chosen {
            options.set(option, true);
        }
        options
    }

    fn slot(&mut self, option: DeidOption) -> &mut bool {
        match option {
            DeidOption::RetainSafePrivate => &mut self.retain_safe_private,
            DeidOption::RetainUids => &mut self.retain_uids,
            DeidOption::RetainDeviceIdentity => &mut self.retain_device_identity,
            DeidOption::RetainInstitutionIdentity => &mut self.retain_institution_identity,
            DeidOption::RetainPatientCharacteristics => &mut self.retain_patient_characteristics,
            DeidOption::RetainLongitudinalFullDates => &mut self.retain_longitudinal_full_dates,
            DeidOption::RetainLongitudinalModifiedDates => {
                &mut self.retain_longitudinal_modified_dates
            }
            DeidOption::CleanDescriptors => &mut self.clean_descriptors,
            DeidOption::CleanStructuredContent => &mut self.clean_structured_content,
            DeidOption::CleanGraphics => &mut self.clean_graphics,
        }
    }

    /// Whether `option` is chosen.
    pub fn is_on(&self, option: DeidOption) -> bool {
        let mut copy = *self;
        *copy.slot(option)
    }

    /// Chooses `option`, or not.
    pub fn set(&mut self, option: DeidOption, on: bool) {
        *self.slot(option) = on;
    }

    /// The chosen options, in the table's column order.
    pub fn chosen(&self) -> Vec<DeidOption> {
        DeidOption::ALL
            .into_iter()
            .filter(|&option| self.is_on(option))
            .collect()
    }

    /// Whether dates are shifted by the offset: *Modified Dates* is chosen
    /// and *Full Dates*, which wins, is not.
    pub fn shifts_dates(&self) -> bool {
        self.retain_longitudinal_modified_dates && !self.retain_longitudinal_full_dates
    }

    /// Whether ROI Name is kept: [`Self::keep_structure_names`] is chosen
    /// and *Clean Descriptors*, which wins, is not.
    pub fn keeps_structure_names(&self) -> bool {
        self.keep_structure_names && !self.clean_descriptors
    }

    /// Refuses options that contradict each other: *Retain UIDs* with
    /// UID regeneration.
    pub fn validate(&self) -> Result<(), DeidError> {
        if self.retain_uids && self.regenerate_uids {
            return Err(DeidError::RetainAndRegenerateUids);
        }
        Ok(())
    }
}

/// Why a run did not start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeidError {
    /// *Retain UIDs* and UID regeneration were both chosen.
    RetainAndRegenerateUids,
}

impl std::fmt::Display for DeidError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            DeidError::RetainAndRegenerateUids => {
                "Retain UIDs and Regenerate UIDs cannot both be chosen"
            }
        })
    }
}

impl std::error::Error for DeidError {}

/// An attribute's Type where it is in a file (PS3.5 7.4), as compound codes
/// read it: 1C counts as 1 and 2C as 2.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AttributeType {
    /// Type 1 or 1C: present with a value.
    One,
    /// Type 2 or 2C: present, maybe empty.
    Two,
    /// Type 3, or not defined there: optional.
    Three,
}

impl AttributeType {
    /// The Type a module row writes (`1`, `1C`, `2`, `2C`, `3`); `None` for
    /// a blank.
    fn parse(text: &str) -> Option<Self> {
        match text {
            "1" | "1C" => Some(Self::One),
            "2" | "2C" => Some(Self::Two),
            "3" => Some(Self::Three),
            _ => None,
        }
    }
}

/// One action code of Table E.1-1a, after a compound code is resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Code {
    /// Replace with a dummy value.
    D,
    /// Replace with an empty value.
    Z,
    /// Remove.
    X,
    /// Keep.
    K,
    /// Clean.
    C,
    /// Replace the UID.
    U,
}

/// What the engine does to an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Rule {
    /// Keep the value; for a sequence, keep it and enter its items.
    Keep,
    /// Remove the element.
    Remove,
    /// Empty the value; for a sequence, remove its items.
    Empty,
    /// Put a dummy value ([`dummy_for`]); a UID gets a new one.
    Dummy,
    /// Give each UID a new one.
    NewUid,
    /// Shift the date by the offset.
    Shift,
}

/// The action an element gets, and where it came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Resolved {
    /// The option whose column gave the code; `None` for the Basic Profile.
    pub column: Option<DeidOption>,
    /// The code as the table writes it, such as `X/Z/D`.
    pub cell: &'static str,
    /// The code the cell resolves to for this element.
    pub code: Code,
    /// What is done.
    pub rule: Rule,
}

/// Why an element the profile changes was left as it was. It carries no
/// value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeidFailure {
    /// The date is not a real `YYYYMMDD` calendar date, or a DT is not
    /// well-formed.
    InvalidDate,
    /// A DT gives only a year, or a year and month: it has no day to shift.
    PartialDate,
    /// The shifted date would fall outside the years 0001 to 9999.
    OutOfRange,
    /// The VR has no dummy value.
    NoDummy,
    /// Another element with the same tag comes first in the data set, so
    /// the element cannot be addressed.
    Duplicate,
    /// The file refused the edit: see [`EditError`] (a deflated body, a
    /// value too long for its length field, and so on).
    Edit(EditError),
}

/// What was done to an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeidAction {
    /// Removed, with all it held.
    Removed,
    /// Emptied; a sequence's items removed.
    Emptied,
    /// Given a dummy value, or the value the user typed.
    Replaced,
    /// Each UID given a new one.
    NewUid,
    /// The date shifted by the offset.
    Shifted,
    /// Kept as it was.
    Kept,
    /// Left as it was although the profile changes it.
    Failed(DeidFailure),
}

/// One element of one file the profile has a row for, and what was done to
/// it. It holds no value, old or new.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeidChange {
    /// The file: its index in the files given to [`deidentify`].
    pub file: usize,
    /// Where the element is in the file as given.
    pub path: ElementPath,
    /// The action the table gives it.
    pub resolved: Resolved,
    /// What was done.
    pub action: DeidAction,
}

impl DeidChange {
    /// The element's tag.
    pub fn tag(&self) -> u32 {
        self.path.tag
    }
}

/// The copies and the list of changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeidResult {
    /// The de-identified copies, in the order the files were given.
    pub files: Vec<DicomFile>,
    /// Every element with a row in each file, and what was done to it, file
    /// by file in order, each file's elements in the order met.
    pub changes: Vec<DeidChange>,
}

impl DeidResult {
    /// The changes of file `file`.
    pub fn changes_for(&self, file: usize) -> impl Iterator<Item = &DeidChange> {
        self.changes
            .iter()
            .filter(move |change| change.file == file)
    }

    /// The changes that failed.
    pub fn failures(&self) -> impl Iterator<Item = &DeidChange> {
        self.changes
            .iter()
            .filter(|change| matches!(change.action, DeidAction::Failed(_)))
    }
}

/// The table's row of private attributes.
fn private_row() -> &'static DeidRow {
    static ROW: OnceLock<&'static DeidRow> = OnceLock::new();
    ROW.get_or_init(|| {
        sigiledit_standard::deid()
            .iter()
            .find(|row| row.tag == DEID_PRIVATE_TAG)
            .expect("Table E.1-1 has a row of private attributes")
    })
}

/// The Table E.1-1 row of `tag`: its own, its repeating group's, or for a
/// private tag the row of private attributes.
pub fn row_for(tag: u32) -> Option<&'static DeidRow> {
    if sigiledit_standard::tag::is_private(tag) {
        return Some(private_row());
    }
    sigiledit_standard::deid_row(tag)
}

/// The cell that applies in `row` under `options`, and its column: the
/// first chosen option's non-blank cell in column order, or else Basic.
pub fn cell(row: &'static DeidRow, options: &DeidOptions) -> (Option<DeidOption>, &'static str) {
    DeidOption::ALL
        .into_iter()
        .filter(|&option| options.is_on(option))
        .find_map(|option| {
            let code = row.option(option);
            (!code.is_empty()).then_some((Some(option), code))
        })
        .unwrap_or((None, row.basic.as_str()))
}

/// The single code `cell` resolves to for an element of Type `ty`; `None`
/// for a code Table E.1-1a does not have. See the [module
/// documentation](self) for the table.
pub fn resolve_code(cell: &str, ty: AttributeType) -> Option<Code> {
    use AttributeType::{One, Three, Two};
    Some(match (cell, ty) {
        ("D", _) => Code::D,
        ("Z", _) => Code::Z,
        ("X", _) => Code::X,
        ("K", _) => Code::K,
        ("C", _) => Code::C,
        ("U", _) => Code::U,
        ("Z/D", One) => Code::D,
        ("Z/D", Two | Three) => Code::Z,
        ("X/Z", One | Two) => Code::Z,
        ("X/Z", Three) => Code::X,
        ("X/D", One | Two) => Code::D,
        ("X/D", Three) => Code::X,
        ("X/Z/D", One) => Code::D,
        ("X/Z/D", Two) => Code::Z,
        ("X/Z/D", Three) => Code::X,
        ("X/Z/U*", One) => Code::U,
        ("X/Z/U*", Two) => Code::Z,
        ("X/Z/U*", Three) => Code::X,
        _ => return None,
    })
}

/// The action an element with row `row`, Type `ty` and VR `vr` gets under
/// `options`. A code the engine does not know removes the element. ROI
/// Name is kept when [`DeidOptions::keeps_structure_names`].
pub fn resolve(
    row: &'static DeidRow,
    options: &DeidOptions,
    ty: AttributeType,
    vr: Vr,
) -> Resolved {
    if options.keeps_structure_names() && row.tag == ROI_NAME_TEXT {
        return Resolved {
            column: None,
            cell: "K",
            code: Code::K,
            rule: Rule::Keep,
        };
    }
    let (column, cell) = cell(row, options);
    let code = resolve_code(cell, ty).unwrap_or(Code::X);
    let sequence = vr == Vr::SQ;
    let rule = match code {
        Code::X => Rule::Remove,
        Code::Z => Rule::Empty,
        Code::K => Rule::Keep,
        _ if sequence => Rule::Keep,
        Code::D => Rule::Dummy,
        Code::U => Rule::NewUid,
        Code::C if column == Some(DeidOption::RetainLongitudinalModifiedDates) => match &vr.0 {
            b"DA" | b"DT" => Rule::Shift,
            b"TM" => Rule::Keep,
            _ => clean(ty),
        },
        Code::C => clean(ty),
    };
    Resolved {
        column,
        cell,
        code,
        rule,
    }
}

/// The safe fallback for `C`: empty, or remove a Type 3 element.
fn clean(ty: AttributeType) -> Rule {
    if ty == AttributeType::Three {
        Rule::Remove
    } else {
        Rule::Empty
    }
}

/// The dummy value `D` puts for an element of VR `vr`: a non-empty value
/// valid for the VR. `None` for UI, which gets a new UID instead, for SQ,
/// and for an unknown VR.
pub fn dummy_for(vr: Vr) -> Option<Vec<u8>> {
    let text = |s: &str| Some(s.as_bytes().to_vec());
    match &vr.0 {
        b"AE" | b"CS" | b"LO" | b"LT" | b"PN" | b"SH" | b"ST" | b"UC" | b"UR" | b"UT" => {
            text("ANONYMIZED")
        }
        b"DA" => text("00010101"),
        b"DT" => text("00010101000000"),
        b"TM" => text("000000"),
        b"DS" | b"IS" => text("0"),
        b"AS" => text("000D"),
        b"US" | b"SS" | b"OB" | b"OW" | b"UN" => Some(vec![0; 2]),
        b"UL" | b"SL" | b"FL" | b"AT" | b"OF" | b"OL" => Some(vec![0; 4]),
        b"FD" | b"SV" | b"UV" | b"OD" | b"OV" => Some(vec![0; 8]),
        _ => None,
    }
}

/// The VR the rules read: the element's own, or the dictionary's for an
/// element written as UN.
fn effective_vr(tag: u32, vr: Vr) -> Vr {
    if vr != Vr::UN {
        return vr;
    }
    sigiledit_standard::element(tag)
        .and_then(|element| element.vr.first())
        .and_then(|text| <[u8; 2]>::try_from(text.as_bytes()).ok())
        .map_or(vr, Vr)
}

/// The IOD table of `file`, by its SOP Class UID.
fn iod_of(file: &DicomFile) -> Option<&'static str> {
    let class = plain(&file.body, SOP_CLASS_UID)?;
    sigiledit_standard::sop_class(&class).map(|class| class.iod.as_str())
}

/// The strictest Type of each attribute in any module, by tag as written.
fn strictest_anywhere() -> &'static HashMap<&'static str, AttributeType> {
    static TYPES: OnceLock<HashMap<&'static str, AttributeType>> = OnceLock::new();
    TYPES.get_or_init(|| {
        let mut types: HashMap<&'static str, AttributeType> = HashMap::new();
        for row in sigiledit_standard::modules() {
            if let Some(ty) = AttributeType::parse(&row.attribute_type) {
                types
                    .entry(row.tag.as_str())
                    .and_modify(|t| *t = (*t).min(ty))
                    .or_insert(ty);
            }
        }
        types
    })
}

/// The Type of the attribute at `tags` (the enclosing sequences' tags, then
/// its own) in an instance of `iod`; see the [module documentation](self).
pub fn attribute_type(iod: Option<&str>, tags: &[u32]) -> AttributeType {
    let Some(&tag) = tags.last() else {
        return AttributeType::Three;
    };
    if sigiledit_standard::tag::is_private(tag) {
        return AttributeType::Three;
    }
    match iod {
        Some(iod) => sigiledit_standard::locate(iod, tags)
            .iter()
            .filter_map(|(_, location)| AttributeType::parse(&location.row.attribute_type))
            .min()
            .unwrap_or(AttributeType::Three),
        None => {
            let types = strictest_anywhere();
            let exact = format!("({:04X},{:04X})", tag >> 16, tag & 0xFFFF);
            types.get(exact.as_str()).copied().unwrap_or_else(|| {
                // A repeating tag, such as (60xx,3000), as the modules write it.
                types
                    .iter()
                    .filter(|(text, _)| {
                        TagPattern::parse(text).is_some_and(|pattern| pattern.matches(tag))
                    })
                    .map(|(_, &ty)| ty)
                    .min()
                    .unwrap_or(AttributeType::Three)
            })
        }
    }
}

/// The action the element at `path` of `file`, of VR `vr`, gets under
/// `options`, as [`deidentify`] gives it; `None` when Table E.1-1 has no row
/// for it. An element parsed as a sequence counts as SQ whatever its VR.
pub fn resolve_at(
    file: &DicomFile,
    path: &ElementPath,
    vr: Vr,
    options: &DeidOptions,
) -> Option<Resolved> {
    let row = row_for(path.tag)?;
    let mut tags: Vec<u32> = path.steps.iter().map(|step| step.sequence).collect();
    tags.push(path.tag);
    let ty = attribute_type(iod_of(file), &tags);
    let sequence = crate::tags::path::element_at(file, path)
        .is_some_and(|element| matches!(element.value, Value::Sequence(_)));
    let vr = if sequence {
        Vr::SQ
    } else {
        effective_vr(path.tag, vr)
    };
    Some(resolve(row, options, ty, vr))
}

/// De-identifies copies of `files` with the profile and `options`, dates
/// shifted by `offset_days` when *Modified Dates* applies, and `typed`
/// values where the profile replaces a value. See the [module
/// documentation](self).
///
/// Refuses options that [`DeidOptions::validate`] refuses.
pub fn deidentify(
    files: &[DicomFile],
    options: &DeidOptions,
    offset_days: i32,
    typed: &Replacements,
) -> Result<DeidResult, DeidError> {
    deidentify_with(files, options, offset_days, typed, &mut random_u128)
}

/// [`deidentify`], with new UIDs made from the numbers `rng` gives.
pub fn deidentify_with(
    files: &[DicomFile],
    options: &DeidOptions,
    offset_days: i32,
    typed: &Replacements,
    rng: &mut impl FnMut() -> u128,
) -> Result<DeidResult, DeidError> {
    options.validate()?;
    let mut run = Run {
        options,
        offset: offset_days,
        typed,
        rng,
        uids: HashMap::new(),
        types: HashMap::new(),
        changes: Vec::new(),
    };
    let mut copies = Vec::with_capacity(files.len());
    for (index, original) in files.iter().enumerate() {
        let mut copy = original.clone();
        let iod = iod_of(original);
        // The body first, so the meta group's UIDs follow the body's.
        run.data_set(index, &mut copy, iod, false, &[]);
        run.data_set(index, &mut copy, iod, true, &[]);
        copies.push(copy);
    }
    Ok(DeidResult {
        files: copies,
        changes: run.changes,
    })
}

/// What an element is, as the walker treats it.
enum Shape {
    /// A plain value (or raw bytes).
    Value,
    /// A parsed sequence, with its item count.
    Sequence(usize),
    /// Pixel Data, a value not loaded, or encapsulated data: never touched.
    Untouched,
}

/// One run's state.
struct Run<'a, R> {
    options: &'a DeidOptions,
    offset: i32,
    typed: &'a Replacements,
    rng: &'a mut R,
    /// Each old UID's new one, for the whole run.
    uids: HashMap<String, String>,
    /// Types found, by IOD and tag path.
    types: HashMap<(Option<&'static str>, Vec<u32>), AttributeType>,
    changes: Vec<DeidChange>,
}

/// The data set of `file` that `steps` lead to: the meta group when
/// `meta`, else the body.
fn data_set<'f>(file: &'f DicomFile, meta: bool, steps: &[PathStep]) -> Option<&'f DataSet> {
    let mut set = if meta { &file.meta } else { &file.body };
    for step in steps {
        let Value::Sequence(sequence) = &set.get(step.sequence)?.value else {
            return None;
        };
        set = &sequence.items.get(step.item)?.data_set;
    }
    Some(set)
}

/// The value of `tag` in `set`, when it is plain bytes.
fn bytes_of(set: &DataSet, tag: u32) -> Option<Vec<u8>> {
    match &set.get(tag)?.value {
        Value::Bytes(bytes) => Some(bytes.clone()),
        _ => None,
    }
}

impl<R: FnMut() -> u128> Run<'_, R> {
    fn record(&mut self, file: usize, path: ElementPath, resolved: Resolved, action: DeidAction) {
        self.changes.push(DeidChange {
            file,
            path,
            resolved,
            action,
        });
    }

    fn type_of(&mut self, iod: Option<&'static str>, tags: Vec<u32>) -> AttributeType {
        *self
            .types
            .entry((iod, tags))
            .or_insert_with_key(|(iod, tags)| attribute_type(*iod, tags))
    }

    /// Walks the data set `steps` lead to in `file`, the meta group when
    /// `meta`, applying each element's action.
    fn data_set(
        &mut self,
        index: usize,
        file: &mut DicomFile,
        iod: Option<&'static str>,
        meta: bool,
        steps: &[PathStep],
    ) {
        let Some(set) = data_set(file, meta, steps) else {
            return;
        };
        let snapshot: Vec<(u32, Vr, Shape)> = set
            .elements
            .iter()
            .map(|element| {
                let shape = match &element.value {
                    _ if PIXEL_TAGS.contains(&element.tag) => Shape::Untouched,
                    Value::Bytes(_) => Shape::Value,
                    Value::Sequence(sequence) => Shape::Sequence(sequence.items.len()),
                    Value::Encapsulated { .. } | Value::NotLoaded => Shape::Untouched,
                };
                (element.tag, element.vr, shape)
            })
            .collect();
        // For each tag met, whether the element now first with it is one not
        // yet handled: true after the first, or the one before it, was
        // removed.
        let mut first: HashMap<u32, bool> = HashMap::new();
        for (tag, vr, shape) in snapshot {
            if matches!(shape, Shape::Untouched) {
                continue;
            }
            let addressable = *first.entry(tag).or_insert(true)
                // A group 0002 element in the body cannot be addressed: its
                // path means the meta group.
                && (meta || !steps.is_empty() || tag >> 16 != 0x0002);
            first.insert(tag, false);
            let path = ElementPath::nested(steps.to_vec(), tag);
            let mut tags: Vec<u32> = steps.iter().map(|step| step.sequence).collect();
            tags.push(tag);
            let vr = if matches!(shape, Shape::Sequence(_)) {
                Vr::SQ
            } else {
                effective_vr(tag, vr)
            };
            let resolved = match row_for(tag) {
                Some(row) => {
                    let ty = self.type_of(iod, tags);
                    Some(resolve(row, self.options, ty, vr))
                }
                None => None,
            };
            if !addressable {
                if let Some(resolved) = resolved {
                    let action =
                        if resolved.rule == Rule::Keep && !matches!(shape, Shape::Sequence(_)) {
                            DeidAction::Kept
                        } else {
                            DeidAction::Failed(DeidFailure::Duplicate)
                        };
                    self.record(index, path, resolved, action);
                }
                continue;
            }
            match shape {
                Shape::Sequence(items) => {
                    let rule = resolved.map_or(Rule::Keep, |r| r.rule);
                    match rule {
                        Rule::Remove => {
                            let action = self.remove(file, &path);
                            if action == DeidAction::Removed {
                                first.insert(tag, true);
                            }
                            self.record(index, path, resolved.expect("a row"), action);
                        }
                        Rule::Empty => {
                            let mut action = DeidAction::Emptied;
                            for _ in 0..items {
                                if let Err(e) = file.remove_item(&path, 0) {
                                    action = DeidAction::Failed(DeidFailure::Edit(e));
                                    break;
                                }
                            }
                            self.record(index, path, resolved.expect("a row"), action);
                        }
                        _ => {
                            if let Some(resolved) = resolved {
                                self.record(index, path, resolved, DeidAction::Kept);
                            }
                            for item in 0..items {
                                let mut inner = steps.to_vec();
                                inner.push(PathStep {
                                    sequence: tag,
                                    item,
                                });
                                self.data_set(index, file, iod, false, &inner);
                            }
                        }
                    }
                }
                Shape::Value => {
                    let Some(resolved) = resolved else {
                        continue;
                    };
                    let action = if vr == Vr::SQ
                        && resolved.code != Code::K
                        && resolved.rule == Rule::Keep
                    {
                        // A sequence kept as raw bytes cannot be entered, so
                        // what it holds cannot get its rows' actions.
                        DeidAction::Failed(DeidFailure::Edit(EditError::NotAValue))
                    } else {
                        self.value(file, meta, steps, &path, vr, resolved.rule)
                    };
                    if action == DeidAction::Removed {
                        first.insert(tag, true);
                    }
                    self.record(index, path, resolved, action);
                }
                Shape::Untouched => unreachable!("skipped above"),
            }
        }
    }

    fn remove(&mut self, file: &mut DicomFile, path: &ElementPath) -> DeidAction {
        match file.remove_element(path) {
            Ok(_) => DeidAction::Removed,
            Err(e) => DeidAction::Failed(DeidFailure::Edit(e)),
        }
    }

    fn set(
        file: &mut DicomFile,
        path: &ElementPath,
        value: Vec<u8>,
        done: DeidAction,
    ) -> DeidAction {
        match file.set_value(path, value) {
            Ok(()) => done,
            Err(e) => DeidAction::Failed(DeidFailure::Edit(e)),
        }
    }

    /// Applies `rule` to the plain value at `path`.
    fn value(
        &mut self,
        file: &mut DicomFile,
        meta: bool,
        steps: &[PathStep],
        path: &ElementPath,
        vr: Vr,
        rule: Rule,
    ) -> DeidAction {
        let old = data_set(file, meta, steps)
            .and_then(|set| bytes_of(set, path.tag))
            .unwrap_or_default();
        if rule != Rule::Keep
            && rule != Rule::Remove
            && let Some(value) = self.typed.get(&path.tag)
        {
            if rule == Rule::NewUid || vr.0 == *b"UI" {
                let (old, new) = (trimmed(&old), trimmed(value));
                if !old.is_empty() && !new.is_empty() {
                    self.uids.entry(old).or_insert(new);
                }
            }
            return Self::set(file, path, value.clone(), DeidAction::Replaced);
        }
        match rule {
            Rule::Keep => DeidAction::Kept,
            Rule::Remove => self.remove(file, path),
            Rule::Empty => Self::set(file, path, Vec::new(), DeidAction::Emptied),
            Rule::Dummy if vr.0 == *b"UI" => match self.new_uids(&old) {
                Some(value) => Self::set(file, path, value, DeidAction::Replaced),
                None => Self::set(file, path, self.fresh(""), DeidAction::Replaced),
            },
            Rule::Dummy => match dummy_for(vr) {
                Some(value) => Self::set(file, path, value, DeidAction::Replaced),
                None => DeidAction::Failed(DeidFailure::NoDummy),
            },
            Rule::NewUid => match self.new_uids(&old) {
                Some(value) => Self::set(file, path, value, DeidAction::NewUid),
                None => DeidAction::Kept,
            },
            Rule::Shift => {
                if trimmed(&old).is_empty() {
                    return DeidAction::Kept;
                }
                let shifted = if vr.0 == *b"DT" {
                    shift_dt(&old, self.offset)
                } else {
                    shift_da(&old, self.offset)
                };
                match shifted {
                    Ok(value) => Self::set(file, path, value, DeidAction::Shifted),
                    Err(failure) => DeidAction::Failed(failure),
                }
            }
        }
    }

    /// A new UID, not `old`.
    fn fresh(&mut self, old: &str) -> Vec<u8> {
        new_uid(old, &mut *self.rng).into_bytes()
    }

    /// Each UID of `old` (`\`-separated) mapped to its new one for the run;
    /// `None` when `old` holds none.
    fn new_uids(&mut self, old: &[u8]) -> Option<Vec<u8>> {
        let text = trimmed(old);
        if text.is_empty() {
            return None;
        }
        let mut out = Vec::new();
        for (i, uid) in text.split('\\').enumerate() {
            if i > 0 {
                out.push(b'\\');
            }
            let uid = uid.trim_matches(|c| c == '\0' || c == ' ');
            if uid.is_empty() {
                continue;
            }
            let new = match self.uids.get(uid) {
                Some(new) => new.clone(),
                None => {
                    let new = new_uid(uid, &mut *self.rng);
                    self.uids.insert(uid.to_owned(), new.clone());
                    new
                }
            };
            out.extend_from_slice(new.as_bytes());
        }
        Some(out)
    }
}

/// A value as text without its padding.
fn trimmed(value: &[u8]) -> String {
    String::from_utf8_lossy(value)
        .trim_matches(|c| c == '\0' || c == ' ')
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::path::tests::{sq, text};
    use sigiledit_dicom::{Element, LoadMode, TransferSyntax, parse_bytes};
    use sigiledit_standard::schema::DEID_ACTIONS;

    const CT_IMAGE_STORAGE: &[u8] = b"1.2.840.10008.5.1.4.1.1.2\0";
    const PATIENT_NAME: u32 = 0x0010_0010;
    const PATIENT_ID: u32 = 0x0010_0020;
    const STUDY_DATE: u32 = 0x0008_0020;
    const SERIES_DATE: u32 = 0x0008_0021;
    const ACQUISITION_DATE: u32 = 0x0008_0022;
    const CONTENT_DATE: u32 = 0x0008_0023;
    const ACQUISITION_DATETIME: u32 = 0x0008_002A;
    const STUDY_TIME: u32 = 0x0008_0030;
    const STATION_NAME: u32 = 0x0008_1010;
    const DEVICE_SERIAL: u32 = 0x0018_1000;
    const STUDY_UID: u32 = 0x0020_000D;
    const SOP_INSTANCE_UID: u32 = 0x0008_0018;
    const MEDIA_STORAGE: u32 = 0x0002_0003;
    /// (0008,1140) Referenced Image Sequence: `X/Z/U*`.
    const REFERENCED_IMAGES: u32 = 0x0008_1140;
    /// (0008,1155) Referenced SOP Instance UID: `U`.
    const REFERENCED_SOP: u32 = 0x0008_1155;
    /// (0008,1150) Referenced SOP Class UID: no row.
    const REFERENCED_CLASS: u32 = 0x0008_1150;
    /// (0010,1002) Other Patient IDs Sequence: `X`.
    const OTHER_PATIENT_IDS: u32 = 0x0010_1002;
    /// (0040,0275) Request Attributes Sequence: `X`.
    const REQUEST_ATTRIBUTES: u32 = 0x0040_0275;
    /// (0040,0513) Issuer of the Container Identifier Sequence: `Z`.
    const ISSUER_SEQUENCE: u32 = 0x0040_0513;

    fn options(chosen: &[DeidOption]) -> DeidOptions {
        DeidOptions::with(chosen)
    }

    fn row(tag: u32) -> &'static DeidRow {
        row_for(tag).unwrap_or_else(|| panic!("{tag:08X} has a row"))
    }

    fn vr(text: &str) -> Vr {
        Vr(<[u8; 2]>::try_from(text.as_bytes()).unwrap())
    }

    /// A CT file with the meta group and `body` after its SOP Class and SOP
    /// Instance UIDs.
    fn ct(body: Vec<Element>) -> DicomFile {
        let mut elements = vec![
            text(SOP_CLASS_UID, b"UI", CT_IMAGE_STORAGE),
            text(SOP_INSTANCE_UID, b"UI", b"1.2.3.4\0"),
        ];
        elements.extend(body);
        elements.sort_by_key(|e| e.tag);
        DicomFile {
            preamble: [0; 128],
            meta: DataSet {
                elements: vec![
                    text(MEDIA_STORAGE, b"UI", b"1.2.3.4\0"),
                    text(0x0002_0010, b"UI", b"1.2.840.10008.1.2.1\0"),
                ],
            },
            transfer_syntax: TransferSyntax::from_uid("1.2.840.10008.1.2.1"),
            body: DataSet { elements },
            pixel_data: None,
            source_len: 0,
            deflated_body: None,
            mode: LoadMode::Full,
        }
    }

    fn counter() -> impl FnMut() -> u128 {
        let mut next = 1000;
        move || {
            next += 1;
            next
        }
    }

    fn run(files: &[DicomFile], options: &DeidOptions, offset: i32) -> DeidResult {
        deidentify_with(files, options, offset, &Replacements::new(), &mut counter()).unwrap()
    }

    fn value(file: &DicomFile, path: &ElementPath) -> Option<String> {
        match &crate::tags::path::element_at(file, path)?.value {
            Value::Bytes(bytes) => Some(trimmed(bytes)),
            _ => None,
        }
    }

    fn top(file: &DicomFile, tag: u32) -> Option<String> {
        value(file, &ElementPath::top(tag))
    }

    fn action(result: &DeidResult, path: &ElementPath) -> DeidAction {
        let found: Vec<_> = result.changes.iter().filter(|c| c.path == *path).collect();
        assert_eq!(found.len(), 1, "{path:?}");
        found[0].action
    }

    fn corpus_file(name: &str, mode: LoadMode) -> DicomFile {
        let corpus = test_corpus::generate(test_corpus::DEFAULT_SEED);
        let file = corpus.files.iter().find(|f| f.name == name).unwrap();
        parse_bytes(&file.bytes, mode).unwrap()
    }

    // @req-7.1 @unit: each simple code is itself, whatever the Type.
    #[test]
    fn simple_codes_resolve_to_themselves() {
        use AttributeType::*;
        for ty in [One, Two, Three] {
            assert_eq!(resolve_code("D", ty), Some(Code::D));
            assert_eq!(resolve_code("Z", ty), Some(Code::Z));
            assert_eq!(resolve_code("X", ty), Some(Code::X));
            assert_eq!(resolve_code("K", ty), Some(Code::K));
            assert_eq!(resolve_code("C", ty), Some(Code::C));
            assert_eq!(resolve_code("U", ty), Some(Code::U));
        }
    }

    // @req-7.1 @unit: Z/D is D only where the IOD needs a value.
    #[test]
    fn z_or_d_resolves_by_type() {
        use AttributeType::*;
        assert_eq!(resolve_code("Z/D", One), Some(Code::D));
        assert_eq!(resolve_code("Z/D", Two), Some(Code::Z));
        assert_eq!(resolve_code("Z/D", Three), Some(Code::Z));
    }

    // @req-7.1 @unit: X/Z removes only what the IOD does not need.
    #[test]
    fn x_or_z_resolves_by_type() {
        use AttributeType::*;
        assert_eq!(resolve_code("X/Z", One), Some(Code::Z));
        assert_eq!(resolve_code("X/Z", Two), Some(Code::Z));
        assert_eq!(resolve_code("X/Z", Three), Some(Code::X));
    }

    // @req-7.1 @unit: X/D removes only what the IOD does not need.
    #[test]
    fn x_or_d_resolves_by_type() {
        use AttributeType::*;
        assert_eq!(resolve_code("X/D", One), Some(Code::D));
        assert_eq!(resolve_code("X/D", Two), Some(Code::D));
        assert_eq!(resolve_code("X/D", Three), Some(Code::X));
    }

    // @req-7.1 @unit: X/Z/D gives D, Z or X for Type 1, 2 or 3.
    #[test]
    fn x_z_or_d_resolves_by_type() {
        use AttributeType::*;
        assert_eq!(resolve_code("X/Z/D", One), Some(Code::D));
        assert_eq!(resolve_code("X/Z/D", Two), Some(Code::Z));
        assert_eq!(resolve_code("X/Z/D", Three), Some(Code::X));
    }

    // @req-7.1 @unit: X/Z/U* gives U, Z or X for Type 1, 2 or 3.
    #[test]
    fn x_z_or_u_resolves_by_type() {
        use AttributeType::*;
        assert_eq!(resolve_code("X/Z/U*", One), Some(Code::U));
        assert_eq!(resolve_code("X/Z/U*", Two), Some(Code::Z));
        assert_eq!(resolve_code("X/Z/U*", Three), Some(Code::X));
    }

    // @req-7.1 @unit: every code the table allows, and every cell of every
    // row, resolves for every Type; a new code fails here.
    #[test]
    fn every_code_in_the_table_resolves() {
        use AttributeType::*;
        for code in DEID_ACTIONS {
            for ty in [One, Two, Three] {
                assert!(resolve_code(code, ty).is_some(), "{code}");
            }
        }
        assert_eq!(resolve_code("Q", One), None);
        for row in sigiledit_standard::deid() {
            let cells = std::iter::once(row.basic.as_str())
                .chain(DeidOption::ALL.into_iter().map(|o| row.option(o)))
                .filter(|cell| !cell.is_empty());
            for cell in cells {
                for ty in [One, Two, Three] {
                    assert!(resolve_code(cell, ty).is_some(), "{} {cell}", row.tag);
                }
            }
        }
    }

    // @req-7.1 @unit: each code does what Table E.1-1a says; a sequence not
    // removed or emptied is kept and entered.
    #[test]
    fn codes_become_rules() {
        let basic = DeidOptions::default();
        let three = AttributeType::Three;
        let rule = |tag, ty, v| resolve(row(tag), &basic, ty, vr(v)).rule;
        assert_eq!(rule(PATIENT_NAME, three, "PN"), Rule::Empty);
        assert_eq!(rule(STUDY_UID, three, "UI"), Rule::NewUid);
        assert_eq!(rule(0x0010_1000, three, "LO"), Rule::Remove);
        // (0008,0050) Accession Number: Z.
        assert_eq!(rule(0x0008_0050, three, "SH"), Rule::Empty);
        // (0040,A730) Content Sequence: D, kept and entered.
        assert_eq!(rule(0x0040_A730, three, "SQ"), Rule::Keep);
        assert_eq!(
            rule(REFERENCED_IMAGES, AttributeType::One, "SQ"),
            Rule::Keep
        );
        assert_eq!(
            rule(REFERENCED_IMAGES, AttributeType::Two, "SQ"),
            Rule::Empty
        );
        assert_eq!(rule(REFERENCED_IMAGES, three, "SQ"), Rule::Remove);
        assert_eq!(rule(DEVICE_SERIAL, AttributeType::One, "LO"), Rule::Dummy);
    }

    // @req-7.1 @unit: with no option chosen only the Basic Profile applies.
    #[test]
    fn with_no_option_only_basic_applies() {
        let basic = DeidOptions::default();
        assert!(basic.chosen().is_empty());
        for row in sigiledit_standard::deid() {
            assert_eq!(cell(row, &basic), (None, row.basic.as_str()), "{}", row.tag);
        }
        let name = resolve(row(PATIENT_NAME), &basic, AttributeType::Two, vr("PN"));
        assert_eq!((name.column, name.cell, name.code), (None, "Z", Code::Z));
    }

    // @req-7.1 @unit: a blank option cell means the Basic Profile's code.
    #[test]
    fn a_blank_option_cell_falls_back_to_basic() {
        let all = options(&DeidOption::ALL);
        assert_eq!(row(PATIENT_NAME).option(DeidOption::RetainUids), "");
        assert_eq!(
            cell(row(PATIENT_NAME), &options(&[DeidOption::RetainUids])),
            (None, "Z")
        );
        // Every option chosen: Patient Name has no option cell at all.
        assert_eq!(cell(row(PATIENT_NAME), &all), (None, "Z"));
    }

    // @req-7.1 @unit: Retain Longitudinal Full Dates keeps study, series and
    // content dates, which Basic does not.
    #[test]
    fn full_dates_keep_study_series_and_content_dates() {
        let basic = DeidOptions::default();
        let full = options(&[DeidOption::RetainLongitudinalFullDates]);
        let study = resolve(row(STUDY_DATE), &basic, AttributeType::Two, vr("DA"));
        assert_eq!((study.code, study.rule), (Code::Z, Rule::Empty));
        for tag in [STUDY_DATE, SERIES_DATE, CONTENT_DATE, ACQUISITION_DATETIME] {
            let kept = resolve(row(tag), &full, AttributeType::Two, vr("DA"));
            assert_eq!(kept.column, Some(DeidOption::RetainLongitudinalFullDates));
            assert_eq!((kept.code, kept.rule), (Code::K, Rule::Keep), "{tag:08X}");
        }
    }

    // @req-7.1 @unit: Retain Device Identity keeps the device serial number
    // and the station name.
    #[test]
    fn device_identity_keeps_serial_number_and_station() {
        let basic = DeidOptions::default();
        let device = options(&[DeidOption::RetainDeviceIdentity]);
        for tag in [DEVICE_SERIAL, STATION_NAME] {
            assert_eq!(row(tag).basic, "X/Z/D");
            assert_ne!(
                resolve(row(tag), &basic, AttributeType::Two, vr("LO")).rule,
                Rule::Keep
            );
            let kept = resolve(row(tag), &device, AttributeType::Two, vr("LO"));
            assert_eq!((kept.code, kept.rule), (Code::K, Rule::Keep), "{tag:08X}");
        }
    }

    // @req-7.1 @unit: Retain UIDs keeps the Study Instance UID.
    #[test]
    fn retain_uids_keeps_the_study_uid() {
        let basic = DeidOptions::default();
        let uids = options(&[DeidOption::RetainUids]);
        let three = AttributeType::One;
        assert_eq!(
            resolve(row(STUDY_UID), &basic, three, vr("UI")).rule,
            Rule::NewUid
        );
        assert_eq!(
            resolve(row(STUDY_UID), &uids, three, vr("UI")).rule,
            Rule::Keep
        );
    }

    // @req-7.4 @unit: Modified Dates shifts DA and DT, keeps TM, and Full
    // Dates wins when both are chosen.
    #[test]
    fn modified_dates_shift_and_full_dates_win() {
        let modified = options(&[DeidOption::RetainLongitudinalModifiedDates]);
        assert!(modified.shifts_dates());
        let both = options(&[
            DeidOption::RetainLongitudinalModifiedDates,
            DeidOption::RetainLongitudinalFullDates,
        ]);
        assert!(!both.shifts_dates());
        let two = AttributeType::Two;
        assert_eq!(
            resolve(row(STUDY_DATE), &modified, two, vr("DA")).rule,
            Rule::Shift
        );
        assert_eq!(
            resolve(row(ACQUISITION_DATETIME), &modified, two, vr("DT")).rule,
            Rule::Shift
        );
        assert_eq!(
            resolve(row(STUDY_TIME), &modified, two, vr("TM")).rule,
            Rule::Keep
        );
        let won = resolve(row(STUDY_DATE), &both, two, vr("DA"));
        assert_eq!(won.column, Some(DeidOption::RetainLongitudinalFullDates));
        assert_eq!(won.rule, Rule::Keep);
        // Patient's Birth Date is not a longitudinal date: still emptied.
        assert_eq!(
            resolve(row(0x0010_0030), &modified, two, vr("DA")).rule,
            Rule::Empty
        );
    }

    // @req-7.1 @unit: a C the engine cannot clean empties, or removes a
    // Type 3 element, and is flagged as C.
    #[test]
    fn clean_falls_back_to_empty_or_remove() {
        let descriptors = options(&[DeidOption::CleanDescriptors]);
        // (0008,1030) Study Description: X basic, C with Clean Descriptors.
        let description = row(0x0008_1030);
        assert_eq!(description.option(DeidOption::CleanDescriptors), "C");
        let two = resolve(description, &descriptors, AttributeType::Two, vr("LO"));
        assert_eq!((two.code, two.rule), (Code::C, Rule::Empty));
        let three = resolve(description, &descriptors, AttributeType::Three, vr("LO"));
        assert_eq!((three.code, three.rule), (Code::C, Rule::Remove));
        // Retain Safe Private: private elements have no Type, so removed.
        let private = resolve(
            row(0x0019_1001),
            &options(&[DeidOption::RetainSafePrivate]),
            attribute_type(None, &[0x0019_1001]),
            vr("LO"),
        );
        assert_eq!((private.code, private.rule), (Code::C, Rule::Remove));
    }

    // @req-7.1 @unit: ROI Name is emptied by the Basic Profile, as Table
    // E.1-1 has it, unless structure names are kept; Clean Descriptors wins
    // over keeping them, and the other structure text keeps its action.
    #[test]
    fn structure_names_are_kept_only_when_asked_and_not_cleaned() {
        let name = row(ROI_NAME);
        assert_eq!(name.basic, "Z");
        assert_eq!(name.option(DeidOption::CleanDescriptors), "C");
        let two = AttributeType::Two;
        assert!(
            !DeidOptions::default().keep_structure_names,
            "off by default"
        );
        assert_eq!(
            resolve(name, &DeidOptions::default(), two, vr("LO")).rule,
            Rule::Empty
        );

        let keep = DeidOptions {
            keep_structure_names: true,
            ..DeidOptions::default()
        };
        assert!(keep.keeps_structure_names());
        let kept = resolve(name, &keep, two, vr("LO"));
        assert_eq!(
            kept,
            Resolved {
                column: None,
                cell: "K",
                code: Code::K,
                rule: Rule::Keep
            }
        );
        // With Modified Dates too, still kept.
        let mut dated = keep;
        dated.retain_longitudinal_modified_dates = true;
        assert_eq!(resolve(name, &dated, two, vr("LO")).rule, Rule::Keep);

        let mut cleaned = keep;
        cleaned.clean_descriptors = true;
        assert!(!cleaned.keeps_structure_names());
        let won = resolve(name, &cleaned, two, vr("LO"));
        assert_eq!((won.code, won.rule), (Code::C, Rule::Empty));

        // ROI Description, ROI Generation Description and ROI Observation
        // Label are not structure names: removed as the profile says.
        for tag in [0x3006_0028, 0x3006_0038, 0x3006_0085] {
            assert_eq!(
                resolve(row(tag), &keep, AttributeType::Three, vr("LO")).rule,
                Rule::Remove,
                "{tag:08X}"
            );
        }

        // Through the walker, in a Structure Set ROI Sequence item.
        let file = ct(vec![sq(
            0x3006_0020,
            vec![vec![
                text(ROI_NAME, b"LO", b"PTV_70"),
                text(0x3006_0028, b"ST", b"BOOST"),
            ]],
        )]);
        let path = ElementPath::nested(
            vec![PathStep {
                sequence: 0x3006_0020,
                item: 0,
            }],
            ROI_NAME,
        );
        let description = ElementPath::nested(path.steps.clone(), 0x3006_0028);
        let result = run(std::slice::from_ref(&file), &keep, 0);
        assert_eq!(value(&result.files[0], &path).as_deref(), Some("PTV_70"));
        assert_eq!(action(&result, &path), DeidAction::Kept);
        assert_eq!(value(&result.files[0], &description), None);
        let result = run(std::slice::from_ref(&file), &DeidOptions::default(), 0);
        assert_eq!(value(&result.files[0], &path).as_deref(), Some(""));
        // Cleaned: a Type 3 element in a CT, so removed.
        let result = run(std::slice::from_ref(&file), &cleaned, 0);
        assert_eq!(value(&result.files[0], &path), None);
    }

    // @req-7.1 @unit: Retain UIDs and UID regeneration cannot both be chosen.
    #[test]
    fn retain_and_regenerate_uids_are_refused_together() {
        let mut both = options(&[DeidOption::RetainUids]);
        assert_eq!(both.validate(), Ok(()));
        both.regenerate_uids = true;
        assert_eq!(both.validate(), Err(DeidError::RetainAndRegenerateUids));
        assert_eq!(
            deidentify(&[ct(Vec::new())], &both, 0, &Replacements::new()),
            Err(DeidError::RetainAndRegenerateUids)
        );
        let regenerate = DeidOptions {
            regenerate_uids: true,
            ..DeidOptions::default()
        };
        assert_eq!(regenerate.validate(), Ok(()));
    }

    // @req-7.1 @unit: options set, read and list in column order.
    #[test]
    fn options_are_set_and_listed_in_column_order() {
        let mut chosen = DeidOptions::default();
        for option in DeidOption::ALL {
            assert!(!chosen.is_on(option));
        }
        chosen.set(DeidOption::CleanGraphics, true);
        chosen.set(DeidOption::RetainSafePrivate, true);
        assert_eq!(
            chosen.chosen(),
            [DeidOption::RetainSafePrivate, DeidOption::CleanGraphics]
        );
        assert_eq!(options(&DeidOption::ALL).chosen(), DeidOption::ALL);
        chosen.set(DeidOption::CleanGraphics, false);
        assert!(!chosen.is_on(DeidOption::CleanGraphics));
    }

    // @req-7.6 @unit: no option cleans pixel data.
    #[test]
    fn clean_pixel_data_is_not_an_option() {
        assert_eq!(DeidOption::ALL.len(), 10);
        for option in DeidOption::ALL {
            assert!(!option.header().contains("Pix"), "{}", option.header());
        }
    }

    // @req-7.1 @unit: the Type is read from the file's IOD where the
    // attribute is, from every module without one, and private is Type 3.
    #[test]
    fn types_come_from_the_iod() {
        let ct = Some("A.3-1");
        // Patient's Name is Type 2 in the Patient Module.
        assert_eq!(attribute_type(ct, &[PATIENT_NAME]), AttributeType::Two);
        // SOP Instance UID is Type 1 in SOP Common.
        assert_eq!(attribute_type(ct, &[SOP_INSTANCE_UID]), AttributeType::One);
        // Device Serial Number is Type 3 in General Equipment.
        assert_eq!(attribute_type(ct, &[DEVICE_SERIAL]), AttributeType::Three);
        // Not in the IOD at that place: Type 3.
        assert_eq!(
            attribute_type(ct, &[REFERENCED_IMAGES, PATIENT_NAME]),
            AttributeType::Three
        );
        assert_eq!(
            attribute_type(None, &[SOP_INSTANCE_UID]),
            AttributeType::One
        );
        assert_eq!(attribute_type(None, &[0x0019_1001]), AttributeType::Three);
        assert_eq!(attribute_type(None, &[]), AttributeType::Three);
    }

    // @req-7.1 @unit: private elements, creators included, take the private
    // row; repeating groups take theirs.
    #[test]
    fn rows_cover_private_and_repeating_tags() {
        assert_eq!(row(0x0019_0010).tag, DEID_PRIVATE_TAG);
        assert_eq!(row(0x0019_1001).tag, DEID_PRIVATE_TAG);
        assert_eq!(row(0x6002_3000).tag, "(60xx,3000)");
        assert_eq!(row(PATIENT_NAME).tag, "(0010,0010)");
        // (0008,1150) Referenced SOP Class UID has none.
        assert!(row_for(REFERENCED_CLASS).is_none());
    }

    // @req-7.1 @unit: each VR's dummy value is non-empty and valid for it.
    #[test]
    fn dummy_values_suit_their_vr() {
        for v in ["AE", "CS", "LO", "LT", "PN", "SH", "ST", "UC", "UR", "UT"] {
            assert_eq!(dummy_for(vr(v)).unwrap(), b"ANONYMIZED", "{v}");
        }
        assert_eq!(dummy_for(vr("DA")).unwrap(), b"00010101");
        assert_eq!(dummy_for(vr("DT")).unwrap(), b"00010101000000");
        assert_eq!(dummy_for(vr("TM")).unwrap(), b"000000");
        assert_eq!(dummy_for(vr("DS")).unwrap(), b"0");
        assert_eq!(dummy_for(vr("AS")).unwrap(), b"000D");
        assert_eq!(dummy_for(vr("US")).unwrap(), [0, 0]);
        assert_eq!(dummy_for(vr("FD")).unwrap(), [0; 8]);
        assert_eq!(dummy_for(vr("UI")), None);
        assert_eq!(dummy_for(Vr::SQ), None);
    }

    // @req-7.1 @unit: the walker applies each row at the top level and in
    // nested items, removes and empties sequences, and leaves what has no
    // row.
    #[test]
    fn the_walker_applies_rows_at_every_depth() {
        let file = ct(vec![
            text(PATIENT_NAME, b"PN", b"DOE^JANE"),
            text(PATIENT_ID, b"LO", b"PID-1234"),
            text(0x0010_1000, b"LO", b"OLD-ID"),
            sq(
                0x0040_A730,
                vec![vec![
                    text(REFERENCED_CLASS, b"UI", CT_IMAGE_STORAGE),
                    sq(
                        0x0040_A730,
                        vec![vec![text(PATIENT_NAME, b"PN", b"DOE^JANE")]],
                    ),
                ]],
            ),
            sq(
                REFERENCED_IMAGES,
                vec![vec![text(REFERENCED_SOP, b"UI", b"1.2.3.4\0")]],
            ),
            sq(
                OTHER_PATIENT_IDS,
                vec![vec![text(PATIENT_ID, b"LO", b"PID-1234")]],
            ),
            sq(
                ISSUER_SEQUENCE,
                vec![vec![text(0x0040_0032, b"UT", b"ISSUER")]],
            ),
            text(0x6002_3000, b"OW", &[1, 2, 3, 4]),
        ]);
        let result = run(std::slice::from_ref(&file), &DeidOptions::default(), 0);
        let out = &result.files[0];
        let step = |sequence, item| PathStep { sequence, item };
        let content = vec![step(0x0040_A730, 0)];
        let inner = ElementPath::nested(
            vec![step(0x0040_A730, 0), step(0x0040_A730, 0)],
            PATIENT_NAME,
        );
        assert_eq!(top(out, PATIENT_NAME).as_deref(), Some(""));
        assert_eq!(top(out, PATIENT_ID).as_deref(), Some(""));
        assert_eq!(top(out, 0x0010_1000), None);
        // Content Sequence (D) is kept and entered, at every depth.
        assert_eq!(
            action(&result, &ElementPath::top(0x0040_A730)),
            DeidAction::Kept
        );
        assert_eq!(value(out, &inner).as_deref(), Some(""));
        assert_eq!(action(&result, &inner), DeidAction::Emptied);
        // An element with no row is kept as it was and not listed.
        let class = ElementPath::nested(content, REFERENCED_CLASS);
        assert_eq!(value(out, &class), value(&file, &class));
        assert!(result.changes.iter().all(|c| c.tag() != REFERENCED_CLASS));
        // Referenced Image Sequence (Type 3 in CT) and an X sequence are
        // removed whole, with what they hold.
        assert!(out.body.get(REFERENCED_IMAGES).is_none());
        assert!(out.body.get(OTHER_PATIENT_IDS).is_none());
        assert_eq!(
            action(&result, &ElementPath::top(OTHER_PATIENT_IDS)),
            DeidAction::Removed
        );
        assert!(result.changes.iter().all(|c| c.tag() != REFERENCED_SOP));
        // A Z sequence loses its items.
        let Value::Sequence(issuer) = &out.body.get(ISSUER_SEQUENCE).unwrap().value else {
            panic!("a sequence");
        };
        assert!(issuer.items.is_empty());
        assert_eq!(
            action(&result, &ElementPath::top(ISSUER_SEQUENCE)),
            DeidAction::Emptied
        );
        // A repeating-group row: Overlay Data (60xx,3000), X.
        assert!(out.body.get(0x6002_3000).is_none());
        assert_eq!(
            action(&result, &ElementPath::top(0x6002_3000)),
            DeidAction::Removed
        );
        // Nothing but the table's elements changed: SOP Class kept.
        assert_eq!(out.body.get(SOP_CLASS_UID), file.body.get(SOP_CLASS_UID));
    }

    // @req-7.1 @unit: a sequence kept by X/Z/U* is entered and its UIDs are
    // replaced, consistently with the files' own.
    #[test]
    fn kept_sequences_are_entered_and_uids_stay_consistent() {
        // Without a known SOP Class, the strictest Type of Referenced Image
        // Sequence in any module, 1, keeps it.
        let mut file = ct(vec![sq(
            REFERENCED_IMAGES,
            vec![vec![
                text(REFERENCED_CLASS, b"UI", CT_IMAGE_STORAGE),
                text(REFERENCED_SOP, b"UI", b"1.2.3.4\0"),
            ]],
        )]);
        file.body.elements.retain(|e| e.tag != SOP_CLASS_UID);
        let result = run(&[file], &DeidOptions::default(), 0);
        let out = &result.files[0];
        let reference = ElementPath::nested(
            vec![PathStep {
                sequence: REFERENCED_IMAGES,
                item: 0,
            }],
            REFERENCED_SOP,
        );
        let own = top(out, SOP_INSTANCE_UID).unwrap();
        assert_eq!(own, "2.25.1001");
        assert_eq!(value(out, &reference).unwrap(), own);
        assert_eq!(action(&result, &reference), DeidAction::NewUid);
        assert_eq!(
            action(&result, &ElementPath::top(REFERENCED_IMAGES)),
            DeidAction::Kept
        );
    }

    // @req-7.1 @unit: Media Storage SOP Instance UID follows the new SOP
    // Instance UID, and Retain UIDs keeps both.
    #[test]
    fn media_storage_follows_the_sop_instance_uid() {
        let files = [ct(vec![text(STUDY_UID, b"UI", b"1.2.9\0")])];
        let result = run(&files, &DeidOptions::default(), 0);
        let out = &result.files[0];
        let new = top(out, SOP_INSTANCE_UID).unwrap();
        assert_ne!(new, "1.2.3.4");
        assert_eq!(top(out, MEDIA_STORAGE).unwrap(), new);
        assert_eq!(
            action(&result, &ElementPath::top(MEDIA_STORAGE)),
            DeidAction::NewUid
        );
        assert_ne!(top(out, STUDY_UID).unwrap(), "1.2.9");
        let kept = run(&files, &options(&[DeidOption::RetainUids]), 0);
        assert_eq!(top(&kept.files[0], SOP_INSTANCE_UID).unwrap(), "1.2.3.4");
        assert_eq!(top(&kept.files[0], MEDIA_STORAGE).unwrap(), "1.2.3.4");
        assert_eq!(top(&kept.files[0], STUDY_UID).unwrap(), "1.2.9");
    }

    // @req-7.1 @unit: one old UID gets one new UID in every file of a run.
    #[test]
    fn uids_are_consistent_across_files() {
        let a = ct(vec![text(STUDY_UID, b"UI", b"1.2.9\0")]);
        let mut b = a.clone();
        b.body.elements[1] = text(SOP_INSTANCE_UID, b"UI", b"1.2.3.5\0");
        let result = run(&[a, b], &DeidOptions::default(), 0);
        let study = |i: usize| top(&result.files[i], STUDY_UID).unwrap();
        assert_eq!(study(0), study(1));
        assert_ne!(
            top(&result.files[0], SOP_INSTANCE_UID),
            top(&result.files[1], SOP_INSTANCE_UID)
        );
        assert_eq!(result.changes_for(1).count(), result.changes_for(0).count());
    }

    // @req-7.1 @unit: private elements and their creators are removed, and
    // Retain Device Identity keeps device serial number and station name.
    #[test]
    fn private_elements_go_and_device_identity_stays() {
        let file = ct(vec![
            text(0x0019_0010, b"LO", b"ACME 1.0"),
            text(0x0019_1001, b"LO", b"SECRET"),
            text(DEVICE_SERIAL, b"LO", b"SN-0001 "),
            text(STATION_NAME, b"SH", b"CT01"),
        ]);
        let basic = run(std::slice::from_ref(&file), &DeidOptions::default(), 0);
        let out = &basic.files[0];
        assert!(out.body.get(0x0019_0010).is_none());
        assert!(out.body.get(0x0019_1001).is_none());
        // Type 3 in CT: X/Z/D removes them.
        assert!(out.body.get(DEVICE_SERIAL).is_none());
        assert!(out.body.get(STATION_NAME).is_none());
        let device = run(&[file], &options(&[DeidOption::RetainDeviceIdentity]), 0);
        assert_eq!(
            top(&device.files[0], DEVICE_SERIAL).as_deref(),
            Some("SN-0001")
        );
        assert_eq!(top(&device.files[0], STATION_NAME).as_deref(), Some("CT01"));
        assert_eq!(
            action(&device, &ElementPath::top(STATION_NAME)),
            DeidAction::Kept
        );
    }

    /// A CT file with dates and times in every form 7.4 covers.
    fn dated() -> DicomFile {
        ct(vec![
            text(STUDY_DATE, b"DA", b"20240115"),
            text(SERIES_DATE, b"DA", b"20240116"),
            text(ACQUISITION_DATE, b"DA", b"20240301"),
            text(CONTENT_DATE, b"DA", b"20240101"),
            text(ACQUISITION_DATETIME, b"DT", b"20240301093000.5+0100 "),
            text(STUDY_TIME, b"TM", b"093000"),
            text(0x0010_0030, b"DA", b"19700101"),
            sq(
                REQUEST_ATTRIBUTES,
                vec![vec![text(0x0040_0244, b"DA", b"20240110")]],
            ),
        ])
    }

    // @req-7.4 @unit: -30 days moves every date the profile shifts, keeps
    // time of day and the intervals between dates.
    #[test]
    fn dates_shift_by_the_offset_with_modified_dates() {
        let modified = options(&[DeidOption::RetainLongitudinalModifiedDates]);
        let result = run(&[dated()], &modified, -30);
        let out = &result.files[0];
        assert_eq!(top(out, STUDY_DATE).unwrap(), "20231216");
        assert_eq!(top(out, SERIES_DATE).unwrap(), "20231217");
        assert_eq!(top(out, ACQUISITION_DATE).unwrap(), "20240131");
        assert_eq!(top(out, CONTENT_DATE).unwrap(), "20231202");
        assert_eq!(
            top(out, ACQUISITION_DATETIME).unwrap(),
            "20240131093000.5+0100"
        );
        assert_eq!(top(out, STUDY_TIME).unwrap(), "093000");
        // The birth date is emptied, not shifted.
        assert_eq!(top(out, 0x0010_0030).unwrap(), "");
        for tag in [
            STUDY_DATE,
            SERIES_DATE,
            ACQUISITION_DATE,
            CONTENT_DATE,
            ACQUISITION_DATETIME,
        ] {
            assert_eq!(action(&result, &ElementPath::top(tag)), DeidAction::Shifted);
        }
        assert_eq!(
            action(&result, &ElementPath::top(STUDY_TIME)),
            DeidAction::Kept
        );
        // Request Attributes Sequence is X: removed with its dates.
        assert!(out.body.get(REQUEST_ATTRIBUTES).is_none());
    }

    // @req-7.4 @unit: the offset applies only with Modified Dates, and not
    // when Full Dates is chosen too.
    #[test]
    fn the_offset_needs_modified_dates() {
        let basic = run(&[dated()], &DeidOptions::default(), -30);
        assert_eq!(top(&basic.files[0], STUDY_DATE).unwrap(), "");
        assert!(basic.files[0].body.get(SERIES_DATE).is_none());
        let both = options(&[
            DeidOption::RetainLongitudinalModifiedDates,
            DeidOption::RetainLongitudinalFullDates,
        ]);
        let full = run(&[dated()], &both, -30);
        assert_eq!(top(&full.files[0], STUDY_DATE).unwrap(), "20240115");
        assert_eq!(
            top(&full.files[0], ACQUISITION_DATETIME).unwrap(),
            "20240301093000.5+0100"
        );
        assert!(full.changes.iter().all(|c| c.action != DeidAction::Shifted));
    }

    // @req-7.4 @unit: a date that cannot be shifted is a failure and is
    // listed; an empty one is kept.
    #[test]
    fn a_date_that_cannot_shift_fails() {
        let file = ct(vec![
            text(STUDY_DATE, b"DA", b"2024.01."),
            text(ACQUISITION_DATETIME, b"DT", b"2024"),
            text(CONTENT_DATE, b"DA", b""),
        ]);
        let modified = options(&[DeidOption::RetainLongitudinalModifiedDates]);
        let result = run(&[file], &modified, 5);
        assert_eq!(
            action(&result, &ElementPath::top(STUDY_DATE)),
            DeidAction::Failed(DeidFailure::InvalidDate)
        );
        assert_eq!(
            action(&result, &ElementPath::top(ACQUISITION_DATETIME)),
            DeidAction::Failed(DeidFailure::PartialDate)
        );
        assert_eq!(
            action(&result, &ElementPath::top(CONTENT_DATE)),
            DeidAction::Kept
        );
        assert_eq!(result.failures().count(), 2);
    }

    // @req-7.2 @unit: a typed value replaces the profile's where it replaces
    // a value, and is not used where the profile keeps or removes.
    #[test]
    fn typed_values_override_the_profile_where_it_replaces() {
        let file = ct(vec![
            text(PATIENT_NAME, b"PN", b"DOE^JANE"),
            text(0x0010_1000, b"LO", b"OLD-ID"),
            text(STATION_NAME, b"SH", b"CT01"),
            text(0x0008_103E, b"LO", b"SERIES"),
        ]);
        let typed: Replacements = [
            (PATIENT_NAME, b"STUDY01^PT03".to_vec()),
            (0x0010_1000, b"TYPED".to_vec()),
            (STATION_NAME, b"TYPED".to_vec()),
            (REFERENCED_CLASS, b"1.2".to_vec()),
        ]
        .into();
        let device = options(&[DeidOption::RetainDeviceIdentity]);
        let result = deidentify_with(&[file], &device, 0, &typed, &mut counter()).unwrap();
        let out = &result.files[0];
        assert_eq!(top(out, PATIENT_NAME).unwrap(), "STUDY01^PT03");
        assert_eq!(
            action(&result, &ElementPath::top(PATIENT_NAME)),
            DeidAction::Replaced
        );
        // Removed by the profile: the typed value is not used.
        assert!(out.body.get(0x0010_1000).is_none());
        // Kept by the option: not used either.
        assert_eq!(top(out, STATION_NAME).unwrap(), "CT01");
        assert!(out.body.get(REFERENCED_CLASS).is_none());
    }

    // @req-7.1 @unit: the second of two elements with one tag cannot be
    // addressed: listed as failed, unless the first was removed.
    #[test]
    fn repeated_tags_are_handled_or_listed() {
        let file = ct(vec![
            text(PATIENT_NAME, b"PN", b"DOE^JANE"),
            text(PATIENT_NAME, b"PN", b"DOE^JOHN"),
            text(0x0010_1000, b"LO", b"A "),
            text(0x0010_1000, b"LO", b"B "),
        ]);
        let result = run(&[file], &DeidOptions::default(), 0);
        let names: Vec<_> = result
            .changes
            .iter()
            .filter(|c| c.tag() == PATIENT_NAME)
            .map(|c| c.action)
            .collect();
        assert_eq!(
            names,
            [
                DeidAction::Emptied,
                DeidAction::Failed(DeidFailure::Duplicate)
            ]
        );
        assert!(result.files[0].body.get(0x0010_1000).is_none());
    }

    // @req-7.1 @unit: a sequence held as raw bytes can be neither entered
    // nor removed: what the profile does to it is listed as failed, never
    // kept silently.
    #[test]
    fn raw_sequences_that_cannot_be_entered_fail() {
        let raw = |tag| {
            let mut element = text(tag, b"SQ", &[0xFE, 0xFF, 0xDD, 0xE0, 0, 0, 0, 0]);
            element.length = sigiledit_dicom::Length::Undefined;
            element
        };
        let file = ct(vec![raw(0x0040_A730), raw(OTHER_PATIENT_IDS)]);
        let result = run(&[file], &DeidOptions::default(), 0);
        assert_eq!(
            action(&result, &ElementPath::top(0x0040_A730)),
            DeidAction::Failed(DeidFailure::Edit(EditError::NotAValue))
        );
        assert!(matches!(
            action(&result, &ElementPath::top(OTHER_PATIENT_IDS)),
            DeidAction::Failed(DeidFailure::Edit(_))
        ));
        assert_eq!(result.failures().count(), 2);
    }

    // @req-7.1 @unit: the inputs are unchanged by a run.
    #[test]
    fn the_inputs_are_never_changed() {
        let files = [dated(), corpus_file("good/ct-1.dcm", LoadMode::HeaderFirst)];
        let before = files.clone();
        let result = run(
            &files,
            &options(&[DeidOption::RetainLongitudinalModifiedDates]),
            -30,
        );
        assert_eq!(files, before);
        assert_ne!(result.files[1], files[1]);
    }

    // @req-7.6 @unit: Pixel Data is byte-identical in a file loaded in full,
    // and its place unchanged in one loaded header-first.
    #[test]
    fn pixel_data_is_never_changed() {
        for mode in [LoadMode::Full, LoadMode::HeaderFirst] {
            let file = corpus_file("good/ct-1.dcm", mode);
            let result = run(std::slice::from_ref(&file), &DeidOptions::default(), 0);
            let out = &result.files[0];
            assert!(file.body.get(0x7FE0_0010).is_some(), "{mode:?}");
            assert_eq!(
                out.body.get(0x7FE0_0010),
                file.body.get(0x7FE0_0010),
                "{mode:?}"
            );
            assert_eq!(out.pixel_data, file.pixel_data, "{mode:?}");
            assert!(
                result
                    .changes
                    .iter()
                    .all(|c| !PIXEL_TAGS.contains(&c.tag()))
            );
            // And the identifiers did change.
            assert_eq!(top(out, PATIENT_NAME).as_deref(), Some(""));
        }
    }

    // @req-7.1 @unit: a deflated file cannot be edited: every change it
    // needs is listed as failed and the copy is as it was.
    #[test]
    fn a_deflated_file_fails_every_change() {
        let file = corpus_file("variants/reg-deflated.dcm", LoadMode::HeaderFirst);
        assert!(file.transfer_syntax.deflated);
        let result = run(std::slice::from_ref(&file), &DeidOptions::default(), 0);
        assert!(result.failures().count() > 0);
        for change in &result.changes {
            // The meta group is never deflated.
            if change.path.steps.is_empty() && change.tag() >> 16 == 0x0002 {
                continue;
            }
            assert!(
                matches!(
                    change.action,
                    DeidAction::Kept | DeidAction::Failed(DeidFailure::Edit(EditError::Deflated))
                ),
                "{change:?}"
            );
        }
        assert_eq!(result.files[0].body, file.body);
    }

    // @req-7.1 @unit: the statement is the dialog's sentence.
    #[test]
    fn the_no_guarantee_statement_is_the_dialogs() {
        assert!(NO_GUARANTEE.starts_with("De-identification follows the profile"));
        assert!(NO_GUARANTEE.ends_with("Review the output before sharing it."));
    }
}
