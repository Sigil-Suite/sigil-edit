// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Renaming and recolouring a structure of an RT Structure Set
//! (requirement 5.5), each as one command.
//!
//! - [`Workspace::rename_structure`] sets the structure's ROI Name
//!   (3006,0026) and, where its RT ROI Observations item's ROI Observation
//!   Label (3006,0085) is exactly the old name, that label too: one
//!   [`CommandKind::RenameStructure`] command. A label holds at most 16
//!   characters (SH), so a longer name leaves the label as it is
//!   ([`label_follows`]).
//!   A rename that leaves a label that was the old name says so in words
//!   ([`label_kept`]).
//! - [`Workspace::recolor_structure`] sets the ROI Display Color
//!   (3006,002A) of the structure's ROI Contour item: one
//!   [`CommandKind::RecolorStructure`] command. When the item has no ROI
//!   Display Color, the command adds it there, holding the colour: the
//!   element the user asked to set, and its title says it is added.
//!
//! The elements are found by [`crate::rt::structures::edit_targets`], and
//! no other element changes: RTPLAN, RTDOSE and the other sequences refer
//! to a structure by its ROI Number. No other missing element is added.
//!
//! The checks the dialogs show, [`check_name`], [`duplicate_warning`] and
//! [`check_color`], are the builders' own, so a dialog refuses what the
//! command refuses. Every check is made before any edit, so a refusal
//! makes no command. The builders take no UI type, so the structure set
//! view's dialogs and, later, an agent's tool both call them. The commands
//! do nothing to a plan, so they never flag a dose. Nothing is written to
//! disk.

use std::fmt;

use sigiledit_dicom::{Element, HeaderForm, Length, Value, Vr};

use crate::commands::{ApplyError, Command, CommandKind, Edit, Source};
use crate::rt::structures::{EditTargets, ROI_DISPLAY_COLOR, Structure, edit_targets, structures};
use crate::rt::{RtKind, kind};
use crate::text::charset_of;
use crate::workspace::{FileId, Workspace};

/// The most characters a ROI Name (LO) holds.
pub const NAME_MAX: usize = 64;
/// The most characters a ROI Observation Label (SH) holds.
pub const LABEL_MAX: usize = 16;

/// The three channels of a colour, as the dialog and its messages name
/// them.
pub const CHANNELS: [&str; 3] = ["red", "green", "blue"];

/// Why a structure cannot be renamed or recoloured as asked. Nothing
/// changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StructureEditError {
    /// The file is not open.
    NotOpen,
    /// The file is not an RT Structure Set.
    NotStructureSet,
    /// No structure has the ROI Number given.
    NoStructure(String),
    /// The structure's Structure Set ROI item has no ROI Name element.
    NoNameElement,
    /// The name is empty once trimmed.
    EmptyName,
    /// The name has more than [`NAME_MAX`] characters: how many.
    NameTooLong(usize),
    /// The name holds a backslash, which separates values.
    Backslash,
    /// The structure set's character set cannot hold a character of the
    /// name: why.
    Unencodable(String),
    /// The name is the structure's own.
    SameName,
    /// The structure has no ROI Contour item to hold a colour.
    NoContourItem,
    /// The channel named (an index into [`CHANNELS`]) is not a whole number
    /// from 0 to 255.
    BadColor(usize),
    /// The colour is the structure's own.
    SameColor,
    /// The command layer refused the edits.
    Apply(ApplyError),
}

impl fmt::Display for StructureEditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StructureEditError::NotOpen => f.write_str("The structure set is not open."),
            StructureEditError::NotStructureSet => {
                f.write_str("Only a structure of an RT Structure Set can be renamed or recoloured.")
            }
            StructureEditError::NoStructure(number) => {
                write!(
                    f,
                    "The structure set has no structure with ROI Number {number}."
                )
            }
            StructureEditError::NoNameElement => f.write_str(
                "This structure has no ROI Name (3006,0026) to change. Add it in the tag tree.",
            ),
            StructureEditError::EmptyName => f.write_str("Enter a name: it cannot be empty."),
            StructureEditError::NameTooLong(count) => write!(
                f,
                "A name holds at most {NAME_MAX} characters; this one has {count}."
            ),
            StructureEditError::Backslash => {
                f.write_str("A name cannot hold a backslash (\\), which separates values.")
            }
            StructureEditError::Unencodable(why) => write!(f, "{why}."),
            StructureEditError::SameName => f.write_str("Enter a name other than the current one."),
            StructureEditError::NoContourItem => {
                f.write_str("This structure has no contour item to hold a colour.")
            }
            StructureEditError::BadColor(channel) => write!(
                f,
                "Enter a whole number from 0 to 255 for {}.",
                CHANNELS.get(*channel).copied().unwrap_or("each channel")
            ),
            StructureEditError::SameColor => {
                f.write_str("Choose a colour other than the current one.")
            }
            StructureEditError::Apply(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for StructureEditError {}

/// `name` as a ROI Name: trimmed of spaces at both ends. Refused when it is
/// then empty, has more than [`NAME_MAX`] characters, or holds a backslash.
pub fn check_name(name: &str) -> Result<String, StructureEditError> {
    let name = name.trim_matches(' ');
    if name.is_empty() {
        return Err(StructureEditError::EmptyName);
    }
    let count = name.chars().count();
    if count > NAME_MAX {
        return Err(StructureEditError::NameTooLong(count));
    }
    if name.contains('\\') {
        return Err(StructureEditError::Backslash);
    }
    Ok(name.to_owned())
}

/// The warning for a name `name`, as [`check_name`] gives it, that another
/// structure of `set` than the one numbered `roi_number` already has:
/// allowed, but said. `None` when no other has it. Names compare exactly.
pub fn duplicate_warning(name: &str, set: &[Structure], roi_number: &str) -> Option<String> {
    set.iter()
        .filter(|structure| structure.roi_number != roi_number)
        .any(|structure| structure.name.as_deref() == Some(name))
        .then(|| format!("Another structure in this set is already named \"{name}\"."))
}

/// A colour from the text of its three fields, red, green and blue: each,
/// trimmed of spaces, a whole number from 0 to 255. Refused, naming the
/// first channel that is not.
pub fn check_color(entries: [&str; 3]) -> Result<[u8; 3], StructureEditError> {
    let mut color = [0u8; 3];
    for (channel, entry) in entries.iter().enumerate() {
        let entry = entry.trim_matches(' ');
        let valid = !entry.is_empty() && entry.bytes().all(|b| b.is_ascii_digit());
        color[channel] = valid
            .then(|| entry.parse().ok())
            .flatten()
            .ok_or(StructureEditError::BadColor(channel))?;
    }
    Ok(color)
}

/// A colour as ROI Display Color (IS, three values) holds it: `r\g\b`.
pub fn color_text(color: [u8; 3]) -> String {
    let [r, g, b] = color;
    format!("{r}\\{g}\\{b}")
}

/// Whether a rename to `name` also sets the ROI Observation Label of
/// `targets`: the label is exactly the old name, and `name` fits in it.
pub fn label_follows(targets: &EditTargets, name: &str) -> bool {
    targets.label.is_some() && name.chars().count() <= LABEL_MAX
}

/// What a rename to `name` says when the ROI Observation Label of
/// `targets`, the old name, does not follow it because `name` does not fit
/// in a label: [`label_kept_note`] of the old name. `None` when the label
/// follows, or the structure has no label that is its name.
pub fn label_kept(targets: &EditTargets, name: &str) -> Option<String> {
    let name = check_name(name).ok()?;
    let old = targets.structure.name.as_deref()?;
    (targets.label.is_some() && !label_follows(targets, &name)).then(|| label_kept_note(old))
}

/// The sentence for a ROI Observation Label left as `label` by a rename to
/// a name over [`LABEL_MAX`] characters: *ROI Observation Label keeps
/// "PTV": a label holds at most 16 characters*.
pub fn label_kept_note(label: &str) -> String {
    format!("ROI Observation Label keeps \"{label}\": a label holds at most {LABEL_MAX} characters")
}

/// The ROI Display Color element a recolour adds to a ROI Contour item
/// without one: IS, holding `color`, padded to even length, with the
/// header the file writes (`explicit_vr`).
fn color_element(color: [u8; 3], explicit_vr: bool) -> Element {
    let mut bytes = color_text(color).into_bytes();
    if bytes.len() % 2 == 1 {
        bytes.push(b' ');
    }
    Element {
        tag: ROI_DISPLAY_COLOR,
        vr: Vr(*b"IS"),
        form: if explicit_vr {
            HeaderForm::Explicit16
        } else {
            HeaderForm::Implicit
        },
        length: Length::Defined(bytes.len() as u32),
        value: Value::Bytes(bytes),
        private_creator: None,
        offset: 0,
    }
}

/// How a title names a structure: its name, or *ROI ‹number›* without one.
pub fn structure_label(structure: &Structure) -> String {
    structure
        .name
        .clone()
        .unwrap_or_else(|| format!("ROI {}", structure.roi_number))
}

/// The title of a [`CommandKind::RenameStructure`] command: *Rename
/// structure "PTV" to "PTV_7000"*.
pub fn rename_structure_title(old: &str, new: &str) -> String {
    format!("Rename structure \"{old}\" to \"{new}\"")
}

/// The title of a [`CommandKind::RecolorStructure`] command: *Recolor
/// structure "PTV" to (0, 128, 255)*; with *, adding ROI Display Color*
/// after it when the command adds the element (`added`).
pub fn recolor_structure_title(name: &str, color: [u8; 3], added: bool) -> String {
    let [r, g, b] = color;
    let adding = if added {
        ", adding ROI Display Color"
    } else {
        ""
    };
    format!("Recolor structure \"{name}\" to ({r}, {g}, {b}){adding}")
}

/// What the rename and colour dialogs show of one structure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StructureEditView {
    /// The elements a rename or recolour changes, and the structure.
    pub targets: EditTargets,
    /// Every structure of the set, the one edited included, for
    /// [`duplicate_warning`].
    pub set: Vec<Structure>,
}

impl Workspace {
    /// The structure `roi_number` of the open RT Structure Set `file`, as
    /// a rename or recolour reads it with its pending edits; or why there
    /// is none.
    pub fn structure_edit_view(
        &self,
        file: FileId,
        roi_number: &str,
    ) -> Result<StructureEditView, StructureEditError> {
        let open = self.get(file).ok_or(StructureEditError::NotOpen)?;
        if kind(&open.file) != Some(RtKind::StructureSet) {
            return Err(StructureEditError::NotStructureSet);
        }
        let targets = edit_targets(&open.file, roi_number)
            .ok_or_else(|| StructureEditError::NoStructure(roi_number.trim().to_owned()))?;
        Ok(StructureEditView {
            targets,
            set: structures(&open.file).structures,
        })
    }

    /// Renames the structure `roi_number` of the open RT Structure Set
    /// `file` to `name`, as one [`CommandKind::RenameStructure`] command
    /// asked for by `source`: see the module documentation. Refused, with
    /// no command made, by [`Workspace::structure_edit_view`] and
    /// [`check_name`]; when the structure has no ROI Name element; when the
    /// name is its own; and when the structure set's character set cannot
    /// hold the name. A name another structure has is allowed.
    pub fn rename_structure(
        &mut self,
        file: FileId,
        roi_number: &str,
        name: &str,
        source: Source,
    ) -> Result<&Command, StructureEditError> {
        let view = self.structure_edit_view(file, roi_number)?;
        let name = check_name(name)?;
        let targets = &view.targets;
        let path = targets
            .name
            .clone()
            .ok_or(StructureEditError::NoNameElement)?;
        if targets.structure.name.as_deref() == Some(name.as_str()) {
            return Err(StructureEditError::SameName);
        }
        let charset = charset_of(&self.get(file).ok_or(StructureEditError::NotOpen)?.file);
        let encode = |vr: &str| {
            charset
                .encode(vr, &name)
                .map_err(|error| StructureEditError::Unencodable(error.to_string()))
        };
        let mut edits = vec![Edit::set_value(file, path, encode("LO")?)];
        if label_follows(targets, &name)
            && let Some(label) = targets.label.clone()
        {
            edits.push(Edit::set_value(file, label, encode("SH")?));
        }
        let title = rename_structure_title(&structure_label(&targets.structure), &name);
        self.apply_titled(CommandKind::RenameStructure, edits, source, Some(title))
            .map_err(StructureEditError::Apply)
    }

    /// Sets the display colour of the structure `roi_number` of the open
    /// RT Structure Set `file` to `color` (red, green, blue), as one
    /// [`CommandKind::RecolorStructure`] command asked for by `source`. A
    /// ROI Contour item with no ROI Display Color is given one, holding the
    /// colour, in the same command. Refused, with no command made, by
    /// [`Workspace::structure_edit_view`]; when the structure has no ROI
    /// Contour item; and when the colour is its own.
    pub fn recolor_structure(
        &mut self,
        file: FileId,
        roi_number: &str,
        color: [u8; 3],
        source: Source,
    ) -> Result<&Command, StructureEditError> {
        let view = self.structure_edit_view(file, roi_number)?;
        let targets = &view.targets;
        let path = targets
            .color
            .clone()
            .ok_or(StructureEditError::NoContourItem)?;
        if targets.structure.color == Some(color) {
            return Err(StructureEditError::SameColor);
        }
        let edit = if targets.color_held {
            Edit::set_value(file, path, color_text(color))
        } else {
            let open = self.get(file).ok_or(StructureEditError::NotOpen)?;
            Edit::InsertElement {
                file,
                path,
                element: color_element(color, open.file.transfer_syntax.explicit_vr),
            }
        };
        let edits = vec![edit];
        let title = recolor_structure_title(
            &structure_label(&targets.structure),
            color,
            !targets.color_held,
        );
        self.apply_titled(CommandKind::RecolorStructure, edits, source, Some(title))
            .map_err(StructureEditError::Apply)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::commands::PlanEffect;
    use crate::references::tests::workspace;
    use crate::rt::structures::{ROI_DISPLAY_COLOR, ROI_NAME, ROI_OBSERVATION_LABEL};
    use crate::rt::tests::file_of;
    use crate::tags::path::element_at;
    use crate::tags::path::tests::{sq, text};
    use sigiledit_dicom::{DicomFile, Element, ElementPath, PathStep, Value};

    fn padded(tag: u32, vr: &[u8; 2], value: &[u8]) -> Element {
        let mut bytes = value.to_vec();
        if bytes.len() % 2 == 1 {
            bytes.push(b' ');
        }
        text(tag, vr, &bytes)
    }

    /// One structure: its ROI Number, its name, its colour where given and
    /// its observation label where given. `None` for the colour leaves out
    /// its ROI Contour item.
    pub(crate) struct Roi<'a> {
        pub number: &'a str,
        pub name: &'a str,
        pub color: Option<&'a str>,
        pub label: Option<&'a str>,
    }

    /// An RT Structure Set, with SOP Instance UID `sop`, of `rois`.
    pub(crate) fn structure_set(sop: &str, rois: &[Roi]) -> DicomFile {
        let mut uid = sop.as_bytes().to_vec();
        if uid.len() % 2 == 1 {
            uid.push(0);
        }
        file_of(vec![
            text(0x0008_0005, b"CS", b"ISO_IR 100"),
            text(0x0008_0016, b"UI", b"1.2.840.10008.5.1.4.1.1.481.3\0"),
            text(0x0008_0018, b"UI", &uid),
            sq(
                0x3006_0020,
                rois.iter()
                    .map(|roi| {
                        vec![
                            padded(0x3006_0022, b"IS", roi.number.as_bytes()),
                            padded(ROI_NAME, b"LO", roi.name.as_bytes()),
                        ]
                    })
                    .collect(),
            ),
            sq(
                0x3006_0039,
                rois.iter()
                    .filter_map(|roi| {
                        Some(vec![
                            padded(ROI_DISPLAY_COLOR, b"IS", roi.color?.as_bytes()),
                            padded(0x3006_0084, b"IS", roi.number.as_bytes()),
                        ])
                    })
                    .collect(),
            ),
            sq(
                0x3006_0080,
                rois.iter()
                    .map(|roi| {
                        let mut item = vec![
                            padded(0x3006_0082, b"IS", roi.number.as_bytes()),
                            padded(0x3006_0084, b"IS", roi.number.as_bytes()),
                        ];
                        if let Some(label) = roi.label {
                            item.push(padded(ROI_OBSERVATION_LABEL, b"SH", label.as_bytes()));
                        }
                        item
                    })
                    .collect(),
            ),
        ])
    }

    /// PTV (1), red, labelled PTV; BLADDER (2), yellow, labelled Bladder;
    /// RING (3), with no ROI Contour item.
    pub(crate) fn three() -> DicomFile {
        structure_set(
            "2.1",
            &[
                Roi {
                    number: "1",
                    name: "PTV",
                    color: Some("255\\0\\0"),
                    label: Some("PTV"),
                },
                Roi {
                    number: "2",
                    name: "BLADDER",
                    color: Some("255\\255\\0"),
                    label: Some("Bladder"),
                },
                Roi {
                    number: "3",
                    name: "RING",
                    color: None,
                    label: None,
                },
            ],
        )
    }

    fn at(sequence: u32, item: usize, tag: u32) -> ElementPath {
        ElementPath::nested(vec![PathStep { sequence, item }], tag)
    }

    /// The text at `path` of the first file, without padding.
    fn value(ws: &Workspace, path: &ElementPath) -> Option<String> {
        match &element_at(&ws.files()[0].file, path)?.value {
            Value::Bytes(bytes) => Some(
                String::from_utf8_lossy(bytes)
                    .trim_end_matches([' ', '\0'])
                    .to_owned(),
            ),
            other => panic!("not a value: {other:?}"),
        }
    }

    #[test]
    fn a_name_is_trimmed_and_checked() {
        assert_eq!(check_name("  PTV_7000 ").as_deref(), Ok("PTV_7000"));
        assert_eq!(check_name("Rectum wall").as_deref(), Ok("Rectum wall"));
        assert_eq!(check_name(""), Err(StructureEditError::EmptyName));
        assert_eq!(check_name("    "), Err(StructureEditError::EmptyName));
        let sixty_four = "A".repeat(64);
        assert_eq!(check_name(&sixty_four), Ok(sixty_four.clone()));
        // Characters, not bytes, are counted.
        assert!(check_name(&"ü".repeat(64)).is_ok());
        assert_eq!(
            check_name(&"A".repeat(65)),
            Err(StructureEditError::NameTooLong(65))
        );
        // Trimmed before it is counted.
        assert!(check_name(&format!(" {sixty_four} ")).is_ok());
        assert_eq!(check_name("PTV\\2"), Err(StructureEditError::Backslash));
        // Each refusal says why.
        assert_eq!(
            StructureEditError::EmptyName.to_string(),
            "Enter a name: it cannot be empty."
        );
        assert_eq!(
            StructureEditError::NameTooLong(65).to_string(),
            "A name holds at most 64 characters; this one has 65."
        );
        assert_eq!(
            StructureEditError::Backslash.to_string(),
            "A name cannot hold a backslash (\\), which separates values."
        );
    }

    #[test]
    fn a_name_another_structure_has_is_warned_about() {
        let set = crate::rt::structures::structures(&three()).structures;
        assert_eq!(
            duplicate_warning("BLADDER", &set, "1").as_deref(),
            Some("Another structure in this set is already named \"BLADDER\".")
        );
        // Its own name, another case, or a new name: no warning.
        assert_eq!(duplicate_warning("BLADDER", &set, "2"), None);
        assert_eq!(duplicate_warning("Bladder", &set, "1"), None);
        assert_eq!(duplicate_warning("CTV", &set, "1"), None);
    }

    #[test]
    fn a_colour_is_three_whole_numbers_from_0_to_255() {
        assert_eq!(check_color(["0", "128", "255"]), Ok([0, 128, 255]));
        assert_eq!(check_color([" 7", "08 ", "0"]), Ok([7, 8, 0]));
        let cases: [([&str; 3], usize); 9] = [
            (["-1", "0", "0"], 0),
            (["256", "0", "0"], 0),
            (["0", "1.5", "0"], 1),
            (["0", "", "0"], 1),
            (["0", "0", " "], 2),
            (["0", "0", "abc"], 2),
            (["0", "0", "+5"], 2),
            (["0", "0", "1e2"], 2),
            (["0", "99999999999999999999", "0"], 1),
        ];
        for (entries, channel) in cases {
            assert_eq!(
                check_color(entries),
                Err(StructureEditError::BadColor(channel)),
                "{entries:?}"
            );
        }
        assert_eq!(
            StructureEditError::BadColor(1).to_string(),
            "Enter a whole number from 0 to 255 for green."
        );
        assert_eq!(color_text([0, 128, 255]), "0\\128\\255");
    }

    #[test]
    fn the_titles_name_the_structure_and_the_new_value() {
        assert_eq!(
            rename_structure_title("PTV", "PTV_7000"),
            "Rename structure \"PTV\" to \"PTV_7000\""
        );
        assert_eq!(
            recolor_structure_title("PTV", [0, 128, 255], false),
            "Recolor structure \"PTV\" to (0, 128, 255)"
        );
        assert_eq!(
            recolor_structure_title("PTV", [0, 128, 255], true),
            "Recolor structure \"PTV\" to (0, 128, 255), adding ROI Display Color"
        );
    }

    // @req-5.5 @unit: neither command does anything to a plan.
    #[test]
    fn neither_kind_has_a_plan_effect() {
        assert_eq!(CommandKind::RenameStructure.plan_effect(), PlanEffect::None);
        assert_eq!(
            CommandKind::RecolorStructure.plan_effect(),
            PlanEffect::None
        );
    }

    // @req-5.5 @unit: a rename sets the ROI Name and the label that is the
    // old name, as one command; one undo puts both back.
    #[test]
    fn a_rename_sets_the_name_and_its_label_as_one_command() {
        let mut ws = workspace(vec![three()]);
        let file = ws.files()[0].id;
        let before = ws.files()[0].file.clone();
        let command = ws
            .rename_structure(file, "1", "  PTV_7000 ", Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::RenameStructure);
        assert_eq!(command.source, Source::User);
        assert_eq!(
            command.description.title,
            "Rename structure \"PTV\" to \"PTV_7000\""
        );
        let name = at(0x3006_0020, 0, ROI_NAME);
        let label = at(0x3006_0080, 0, ROI_OBSERVATION_LABEL);
        let paths: Vec<&ElementPath> = command.changes.iter().map(|c| c.path()).collect();
        assert_eq!(paths, [&name, &label]);
        assert_eq!(value(&ws, &name).as_deref(), Some("PTV_7000"));
        assert_eq!(value(&ws, &label).as_deref(), Some("PTV_7000"));
        let mut expected = before.clone();
        expected.set_value(&name, b"PTV_7000".to_vec()).unwrap();
        expected.set_value(&label, b"PTV_7000".to_vec()).unwrap();
        assert_eq!(ws.files()[0].file, expected, "nothing else changed");
        assert_eq!(ws.pending().len(), 1);
        ws.undo().unwrap();
        assert_eq!(ws.files()[0].file, before);
        ws.redo().unwrap();
        assert_eq!(ws.files()[0].file, expected);

        // A label that is not the old name is left alone; a name another
        // structure has is allowed.
        let mut ws = workspace(vec![three()]);
        let command = ws
            .rename_structure(file, "2", "PTV", Source::Agent)
            .unwrap()
            .clone();
        assert_eq!(command.source, Source::Agent);
        assert_eq!(command.changes.len(), 1);
        assert_eq!(
            value(&ws, &at(0x3006_0080, 1, ROI_OBSERVATION_LABEL)).as_deref(),
            Some("Bladder")
        );
    }

    // @req-5.5 @unit: a label holds 16 characters, so a longer name leaves
    // it as it is.
    #[test]
    fn a_name_too_long_for_the_label_leaves_the_label() {
        let mut ws = workspace(vec![three()]);
        let file = ws.files()[0].id;
        let long = "PTV_HIGH_RISK_70GY";
        let command = ws
            .rename_structure(file, "1", long, Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.changes.len(), 1);
        assert_eq!(
            value(&ws, &at(0x3006_0080, 0, ROI_OBSERVATION_LABEL)).as_deref(),
            Some("PTV")
        );
        let targets = ws.structure_edit_view(file, "2").unwrap().targets;
        assert!(!label_follows(&targets, "BLADDER"), "its label differs");
        let targets = edit_targets(&three(), "1").unwrap();
        assert!(label_follows(&targets, &"A".repeat(16)));
        assert!(!label_follows(&targets, &"A".repeat(17)));
    }

    // @req-5.5 @req-12.5 @unit: a rename that leaves the label says so,
    // in these words; a label that follows, or none, says nothing.
    #[test]
    fn a_label_left_as_it_was_is_said_in_words() {
        assert_eq!(
            label_kept_note("PTV"),
            "ROI Observation Label keeps \"PTV\": a label holds at most 16 characters"
        );
        let targets = edit_targets(&three(), "1").unwrap();
        assert_eq!(
            label_kept(&targets, "PTV_HIGH_RISK_70GY").as_deref(),
            Some("ROI Observation Label keeps \"PTV\": a label holds at most 16 characters")
        );
        assert_eq!(label_kept(&targets, "PTV_7000"), None);
        // Trimmed before it is counted, as the rename trims it.
        assert_eq!(label_kept(&targets, &format!(" {} ", "A".repeat(16))), None);
        let bladder = edit_targets(&three(), "2").unwrap();
        assert_eq!(label_kept(&bladder, &"A".repeat(20)), None, "not its name");
    }

    // @req-5.5 @unit: a ROI Contour item with no ROI Display Color is
    // given one, holding the colour, in one command whose title says it is
    // added; one undo takes it away again.
    #[test]
    fn a_recolour_adds_a_missing_display_colour() {
        let mut file = three();
        let Value::Sequence(contours) = &mut file.body.elements[4].value else {
            panic!("the ROI Contour Sequence");
        };
        contours.items[0]
            .data_set
            .elements
            .retain(|e| e.tag != ROI_DISPLAY_COLOR);
        let mut ws = workspace(vec![file]);
        let id = ws.files()[0].id;
        let before = ws.files()[0].file.clone();
        let command = ws
            .recolor_structure(id, "1", [0, 128, 255], Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::RecolorStructure);
        assert_eq!(
            command.description.title,
            "Recolor structure \"PTV\" to (0, 128, 255), adding ROI Display Color"
        );
        let color = at(0x3006_0039, 0, ROI_DISPLAY_COLOR);
        assert_eq!(command.changes.len(), 1);
        assert!(matches!(
            &command.changes[0],
            crate::commands::Change::InsertElement { path, .. } if *path == color
        ));
        assert_eq!(command.description.lines[0].old, crate::diff::ABSENT);
        assert_eq!(value(&ws, &color).as_deref(), Some("0\\128\\255"));
        let set = crate::rt::structures::structures(&ws.files()[0].file);
        assert_eq!(set.structures[0].color, Some([0, 128, 255]));
        assert_eq!(ws.pending().len(), 1);
        ws.undo().unwrap();
        assert_eq!(ws.files()[0].file, before);
        assert!(ws.pending().is_empty());
        ws.redo().unwrap();
        assert_eq!(value(&ws, &color).as_deref(), Some("0\\128\\255"));
    }

    // @req-5.5 @unit: a recolour sets the ROI Display Color alone, as one
    // command.
    #[test]
    fn a_recolour_sets_the_display_colour_as_one_command() {
        let mut ws = workspace(vec![three()]);
        let file = ws.files()[0].id;
        let before = ws.files()[0].file.clone();
        let command = ws
            .recolor_structure(file, "2", [0, 128, 255], Source::User)
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::RecolorStructure);
        assert_eq!(command.source, Source::User);
        assert_eq!(
            command.description.title,
            "Recolor structure \"BLADDER\" to (0, 128, 255)"
        );
        let color = at(0x3006_0039, 1, ROI_DISPLAY_COLOR);
        assert_eq!(command.changes.len(), 1);
        assert_eq!(command.changes[0].path(), &color);
        // Written so that the view reads it back.
        assert_eq!(value(&ws, &color).as_deref(), Some("0\\128\\255"));
        let set = crate::rt::structures::structures(&ws.files()[0].file);
        assert_eq!(set.structures[1].color, Some([0, 128, 255]));
        let mut expected = before.clone();
        expected
            .set_value(&color, b"0\\128\\255 ".to_vec())
            .unwrap();
        assert_eq!(ws.files()[0].file, expected, "nothing else changed");
        ws.undo().unwrap();
        assert_eq!(ws.files()[0].file, before);
        assert!(ws.pending().is_empty());
    }

    // @req-5.5 @unit: every refusal leaves nothing pending and the file as
    // it was.
    #[test]
    fn every_refusal_makes_no_command() {
        let unnamed = {
            let mut file = three();
            let Value::Sequence(rois) = &mut file.body.elements[3].value else {
                panic!("the Structure Set ROI Sequence");
            };
            rois.items[0]
                .data_set
                .elements
                .retain(|e| e.tag != ROI_NAME);
            file
        };
        let plan = file_of(vec![text(
            0x0008_0016,
            b"UI",
            b"1.2.840.10008.5.1.4.1.1.481.5\0",
        )]);
        type Attempt = fn(&mut Workspace, FileId) -> Result<(), StructureEditError>;
        let cases: Vec<(DicomFile, Attempt, StructureEditError)> = vec![
            (
                plan,
                |ws, f| ws.rename_structure(f, "1", "A", Source::User).map(|_| ()),
                StructureEditError::NotStructureSet,
            ),
            (
                three(),
                |ws, f| ws.rename_structure(f, "9", "A", Source::User).map(|_| ()),
                StructureEditError::NoStructure("9".to_owned()),
            ),
            (
                three(),
                |ws, f| ws.rename_structure(f, "1", "  ", Source::User).map(|_| ()),
                StructureEditError::EmptyName,
            ),
            (
                three(),
                |ws, f| {
                    ws.rename_structure(f, "1", "A\\B", Source::User)
                        .map(|_| ())
                },
                StructureEditError::Backslash,
            ),
            (
                three(),
                |ws, f| {
                    ws.rename_structure(f, "1", " PTV ", Source::User)
                        .map(|_| ())
                },
                StructureEditError::SameName,
            ),
            (
                three(),
                |ws, f| {
                    ws.rename_structure(f, "1", "山田", Source::User)
                        .map(|_| ())
                },
                StructureEditError::Unencodable(String::new()),
            ),
            (
                unnamed,
                |ws, f| ws.rename_structure(f, "1", "A", Source::User).map(|_| ()),
                StructureEditError::NoNameElement,
            ),
            (
                three(),
                |ws, f| {
                    ws.recolor_structure(f, "3", [1, 2, 3], Source::User)
                        .map(|_| ())
                },
                StructureEditError::NoContourItem,
            ),
            (
                three(),
                |ws, f| {
                    ws.recolor_structure(f, "1", [255, 0, 0], Source::User)
                        .map(|_| ())
                },
                StructureEditError::SameColor,
            ),
        ];
        for (file, attempt, expected) in cases {
            let mut ws = workspace(vec![file]);
            let before = ws.files()[0].file.clone();
            let id = ws.files()[0].id;
            let error = attempt(&mut ws, id).unwrap_err();
            match (&error, &expected) {
                (StructureEditError::Unencodable(why), StructureEditError::Unencodable(_)) => {
                    assert!(why.contains('山'), "{why}");
                }
                _ => assert_eq!(error, expected),
            }
            assert!(ws.pending().is_empty(), "{expected}");
            assert!(!ws.can_undo());
            assert_eq!(ws.files()[0].file, before);
        }
        let mut ws = workspace(vec![three()]);
        assert_eq!(
            ws.rename_structure(FileId(99), "1", "A", Source::User)
                .unwrap_err(),
            StructureEditError::NotOpen
        );
        assert!(ws.pending().is_empty());
    }

    // @req-5.5 @req-5.7 @unit: neither command flags a dose.
    #[test]
    fn neither_command_flags_a_dose() {
        use crate::stale::stale_doses;
        use crate::stale::tests::dose;
        let mut ws = workspace(vec![three(), dose("4.1", &["3.1"])]);
        let file = ws.files()[0].id;
        ws.rename_structure(file, "1", "PTV_7000", Source::User)
            .unwrap();
        ws.recolor_structure(file, "1", [1, 2, 3], Source::User)
            .unwrap();
        assert_eq!(ws.pending().len(), 2);
        assert!(stale_doses(&ws).is_empty());
    }
}
